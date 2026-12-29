//! How a sheet goes on paper: its paper, margins, scale, page breaks and repeated rows and columns,
//! as Excel's Page Setup has them, and its headers and footers.
//!
//! Where a sheet's pages start and end is worked out in the page (`src/engine/sheets/pages.ts`), for
//! printing and PDFs alike.

use std::collections::BTreeMap;
use std::sync::Arc;

use office_core::drawing::Color;
use office_core::formats::xlsx::header_pictures;
use office_core::formats::xlsx::props::{escape, read_color, unescape};
use office_core::model::{Document, Kind, Origin, Range, Sheet};
use office_core::units::parse_bool;
use office_core::xml::{ns, Element, Node};
use office_engine::display::{self, Item, NoObjects, Sink};
use office_engine::flow::{BlockBox, FlowLayout, Keep, ParaBox};
use office_engine::measure::Measurer;
use office_engine::para::{self, Ctx, ParaSpec};
use office_engine::pos::Path;
use serde::{Deserialize, Serialize};

use super::print::parse_areas;
use super::{style_of, CStep, SheetsView};
use crate::rules::WORKSHEET;
use crate::{CellFormat, DefinedName, Font, MAX_COLS, MAX_ROWS};

/// Excel's own names for what a sheet prints and repeats on each page.
pub(super) const PRINT_AREA: &str = "Print_Area";
const PRINT_TITLES: &str = "Print_Titles";
/// The longest a header or footer can be, and the most breaks a sheet can have each way.
const MAX_TEXT: usize = 255;
const MAX_BREAKS: usize = 1026;
const INCH: f64 = 72.0;
const MM: f64 = INCH / 25.4;
/// Left, right, top, bottom, header and footer, in inches, as Excel has them in a new sheet.
const MARGINS: [(&str, f64); 6] = [("left", 0.7), ("right", 0.7), ("top", 0.75), ("bottom", 0.75), ("header", 0.3), ("footer", 0.3)];

/// What prints for a formula's error.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ErrorsAs {
    #[default]
    Shown,
    Blank,
    Dashes,
    NotAvailable,
}

impl ErrorsAs {
    /// As the file says it.
    const NAMES: [(ErrorsAs, &str); 4] =
        [(ErrorsAs::Shown, "displayed"), (ErrorsAs::Blank, "blank"), (ErrorsAs::Dashes, "dash"), (ErrorsAs::NotAvailable, "NA")];

    /// What's in the cell instead. None for the error itself.
    pub(super) fn text(self) -> Option<&'static str> {
        match self {
            ErrorsAs::Shown => None,
            ErrorsAs::Blank => Some(""),
            ErrorsAs::Dashes => Some("--"),
            ErrorsAs::NotAvailable => Some("#N/A"),
        }
    }
}

/// Where a sheet's comments print.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CommentsAs {
    #[default]
    None,
    /// On pages of their own, after the sheet's.
    AtEnd,
    /// The notes that always show, where they are.
    OnSheet,
}

impl CommentsAs {
    const NAMES: [(CommentsAs, &str); 3] = [(CommentsAs::None, "none"), (CommentsAs::AtEnd, "atEnd"), (CommentsAs::OnSheet, "asDisplayed")];
}

/// What a file's name for something stands for, and the other way round.
fn named<T: Copy + Default>(names: &[(T, &str)], name: Option<&str>) -> T {
    names.iter().find(|n| Some(n.1) == name).map(|n| n.0).unwrap_or_default()
}

fn name_of<T: Copy + Default + PartialEq>(names: &[(T, &'static str)], value: T) -> Option<String> {
    names.iter().find(|n| n.0 == value).filter(|_| value != T::default()).map(|n| n.1.to_string())
}

/// How a sheet goes on paper. Lengths are in points.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageSetup {
    /// Whether the sheet says what size its pages are drawn at. When it doesn't, all that matters is
    /// that it can be read.
    pub own: bool,
    /// The paper's number in Excel's list, when it has one.
    pub paper_code: Option<u32>,
    /// The paper's width and height, upright. None for the usual paper of where the computer is.
    pub paper: Option<[f64; 2]>,
    pub landscape: bool,
    /// In percent.
    pub scale: f64,
    /// The most pages across and down it shrinks to fit on, each 0 for as many as it takes.
    pub fit: Option<[u32; 2]>,
    /// Pages go across before they go down.
    pub over_then_down: bool,
    /// The first page's number, when that isn't the one after the last sheet's.
    pub first_page: Option<i32>,
    /// Left, right, top, bottom, and from the paper's edge to the header and to the footer.
    pub margins: [f64; 6],
    /// Centered across the page, and down it.
    pub centered: [bool; 2],
    pub gridlines: bool,
    /// The column letters and row numbers.
    pub headings: bool,
    pub black_and_white: bool,
    /// Without pictures and charts.
    pub draft: bool,
    pub errors: ErrorsAs,
    pub comments: CommentsAs,
    /// The sheet shows where its pages end of themselves.
    pub show_breaks: bool,
    /// The rows and columns repeated on each page, the end excluded.
    pub title_rows: Option<[u32; 2]>,
    pub title_cols: Option<[u32; 2]>,
    /// The rows and columns a page starts with because someone said so.
    pub row_breaks: Vec<u32>,
    pub col_breaks: Vec<u32>,
    /// The cells to print, as someone would type them, or empty for all there are.
    pub area: String,
    pub texts: HeaderTexts,
}

/// A change to a sheet's page setup: what's in it changes.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct PagePatch {
    /// The paper's number in Excel's list.
    pub paper: Option<u32>,
    pub landscape: Option<bool>,
    /// In percent, instead of fitting to pages.
    pub scale: Option<f64>,
    /// The most pages across and down, each 0 for as many as it takes.
    pub fit: Option<[u32; 2]>,
    pub over_then_down: Option<bool>,
    /// The first page's number, or 0 to go on from the sheet before.
    pub first_page: Option<i32>,
    /// In inches, by the names in [`MARGINS`].
    pub margins: BTreeMap<String, f64>,
    /// Centered across the page, and down it.
    pub center_across: Option<bool>,
    pub center_down: Option<bool>,
    pub gridlines: Option<bool>,
    pub headings: Option<bool>,
    pub black_and_white: Option<bool>,
    pub draft: Option<bool>,
    pub errors: Option<ErrorsAs>,
    pub comments: Option<CommentsAs>,
    pub show_breaks: Option<bool>,
    /// Ranges such as `A1:F40, H1:H9`, rows such as `1:2` and columns such as `A:B`. Empty for none.
    pub area: Option<String>,
    pub title_rows: Option<String>,
    pub title_cols: Option<String>,
    /// Rows and columns to start a page with, or not to any more.
    pub row_breaks: Vec<(u32, bool)>,
    pub col_breaks: Vec<(u32, bool)>,
    /// Takes out every break someone made, before adding those.
    pub no_breaks: bool,
    /// Headers and footers by their names in the file (`oddHeader`), in Excel's codes.
    pub texts: BTreeMap<String, String>,
    /// Pictures in them, by their places. None for none.
    pub pictures: BTreeMap<String, Option<HeaderPicture>>,
    pub different_first: Option<bool>,
    pub different_even: Option<bool>,
}

/// Headers and footers, each a pair, in Excel's codes (`&LLeft&CPage &P`).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeaderTexts {
    pub usual: [String; 2],
    /// Those of the first page, and of even ones, where they have their own.
    pub first: Option<[String; 2]>,
    pub even: Option<[String; 2]>,
    /// The first page's and even pages' as the file has them, on or not.
    pub kept: [[String; 2]; 2],
    /// The pictures in them, by the place each is in: `LH` for the usual header's left, `CFEVEN` for the middle of
    /// even pages' footer.
    pub pictures: BTreeMap<String, HeaderPicture>,
    /// They don't shrink with the sheet, or don't line up with its margins.
    pub own_size: bool,
    pub own_margins: bool,
}

/// What a header's codes stand for on a page.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct PageFields {
    pub page: i64,
    pub pages: i64,
    pub date: String,
    pub time: String,
    pub file: String,
    pub path: String,
    pub sheet: String,
}

/// A page's header or footer, from its top left.
#[derive(Clone, Debug, Default, Serialize)]
pub struct HeaderPaint {
    pub height: f64,
    pub items: Vec<Item>,
}

/// ISO 29500's paper sizes in points, upright, for the numbers printers agree on.
fn paper(code: u32) -> Option<[f64; 2]> {
    let inches = |w: f64, h: f64| [w * INCH, h * INCH];
    let mm = |w: f64, h: f64| [w * MM, h * MM];
    Some(match code {
        1 | 2 | 18 => inches(8.5, 11.0),
        3 | 17 => inches(11.0, 17.0),
        4 => inches(17.0, 11.0),
        5 => inches(8.5, 14.0),
        6 => inches(5.5, 8.5),
        7 => inches(7.25, 10.5),
        8 => mm(297.0, 420.0),
        9 | 10 => mm(210.0, 297.0),
        11 => mm(148.0, 210.0),
        12 => mm(257.0, 364.0),
        13 => mm(182.0, 257.0),
        14 => inches(8.5, 13.0),
        15 => mm(215.0, 275.0),
        16 => inches(10.0, 14.0),
        19 => inches(3.875, 8.875),
        20 => inches(4.125, 9.5),
        21 => inches(4.5, 10.375),
        22 => inches(4.75, 11.0),
        23 => inches(5.0, 11.5),
        24 => inches(17.0, 22.0),
        25 => inches(22.0, 34.0),
        26 => inches(34.0, 44.0),
        27 => mm(110.0, 220.0),
        28 => mm(162.0, 229.0),
        29 => mm(324.0, 458.0),
        30 => mm(229.0, 324.0),
        31 => mm(114.0, 162.0),
        32 => mm(114.0, 229.0),
        33 => mm(250.0, 353.0),
        34 => mm(176.0, 250.0),
        35 => mm(176.0, 125.0),
        36 => mm(110.0, 230.0),
        37 => inches(3.875, 7.5),
        38 => inches(3.625, 6.5),
        39 => inches(14.875, 11.0),
        40 => inches(8.5, 12.0),
        41 => inches(8.5, 13.0),
        42 => mm(250.0, 353.0),
        43 => mm(100.0, 148.0),
        44 => inches(9.0, 11.0),
        45 => inches(10.0, 11.0),
        46 => inches(15.0, 11.0),
        47 => mm(220.0, 220.0),
        50 => inches(9.275, 12.0),
        51 => inches(9.275, 15.0),
        52 => inches(11.69, 18.0),
        53 => mm(236.0, 322.0),
        54 => inches(8.275, 11.0),
        55 => mm(210.0, 297.0),
        56 => inches(9.275, 12.0),
        57 => mm(227.0, 356.0),
        58 => mm(305.0, 487.0),
        59 => inches(8.5, 12.69),
        60 => mm(210.0, 330.0),
        61 => mm(148.0, 210.0),
        62 => mm(182.0, 257.0),
        63 => mm(322.0, 445.0),
        64 => mm(174.0, 235.0),
        65 => mm(201.0, 276.0),
        66 => mm(420.0, 594.0),
        67 => mm(297.0, 420.0),
        68 => mm(322.0, 445.0),
        69 => mm(200.0, 148.0),
        70 => mm(105.0, 148.0),
        _ => return None,
    })
}

/// A length with its unit (`210mm`, `8.5in`), in points.
fn length(text: &str) -> Option<f64> {
    let text = text.trim();
    let at = text.find(|c: char| c.is_ascii_alphabetic())?;
    let n = text[..at].trim().parse::<f64>().ok().filter(|n| n.is_finite() && *n > 0.0)?;
    let unit = match &text[at..] {
        "mm" => MM,
        "cm" => MM * 10.0,
        "in" => INCH,
        "pt" => 1.0,
        "pc" | "pi" => 12.0,
        _ => return None,
    };
    Some(n * unit)
}

/// The manual breaks in `<rowBreaks>` or `<colBreaks>`: `id` counts the rows before one.
pub(super) fn breaks(root: &Element, name: &str, max: u32) -> Vec<u32> {
    let list = root.child(ns::X, name).into_iter().flat_map(|b| b.children_named(ns::X, "brk"));
    let manual = list.filter(|b| b.attr("man").and_then(parse_bool) == Some(true));
    let mut out: Vec<u32> = manual.filter_map(|b| b.attr("id")?.parse().ok()).filter(|&id| id > 0 && id < max).collect();
    out.sort_unstable();
    out.dedup();
    out
}

fn texts(root: &Element) -> HeaderTexts {
    let Some(el) = root.child(ns::X, "headerFooter") else { return HeaderTexts::default() };
    let on = |k: &str| el.attr(k).and_then(parse_bool);
    let pair = |header: &str, footer: &str| [header, footer].map(|k| el.child(ns::X, k).map(|e| unescape(&e.text())).unwrap_or_default());
    HeaderTexts {
        usual: pair("oddHeader", "oddFooter"),
        first: (on("differentFirst") == Some(true)).then(|| pair("firstHeader", "firstFooter")),
        even: (on("differentOddEven") == Some(true)).then(|| pair("evenHeader", "evenFooter")),
        kept: [pair("firstHeader", "firstFooter"), pair("evenHeader", "evenFooter")],
        pictures: pictures(root),
        own_size: on("scaleWithDoc") == Some(false),
        own_margins: on("alignWithMargins") == Some(false),
    }
}

fn is_own_name(n: &DefinedName, name: &str) -> bool {
    n.name.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("_xlnm.")) && n.name[6..].eq_ignore_ascii_case(name)
}

/// Where a sheet's name of Excel's own (`Print_Area`) is among the workbook's. The file says whose each is,
/// whatever became of the cells it stood for; one set since is whose cells it names.
fn own_name(doc: &Document, sheet: usize, name: &str) -> Option<usize> {
    let office_core::model::Body::Workbook { sheets } = &doc.body else { return None };
    let (title, place) = (&sheets.get(sheet)?.name, super::names::places(doc)[sheet]);
    let all = || crate::names(doc).iter().enumerate().filter(|(_, n)| is_own_name(n, name));
    let of_file = all().find(|(_, n)| place.is_some() && n.sheet == place);
    of_file.or_else(|| all().find(|(_, n)| n.sheet.is_none() && names_cells_of(n, title))).map(|(i, _)| i)
}

fn names_cells_of(n: &DefinedName, title: &str) -> bool {
    !parse_areas(&n.formula, title).is_empty()
}

/// Whether what a sheet called `title` prints is still among the names, though there may be no such sheet:
/// a new one must not take it over.
pub(super) fn is_left(n: &str, formula: &str, title: &str) -> bool {
    let n = DefinedName { name: n.into(), sheet: None, formula: formula.into(), hidden: false };
    [PRINT_AREA, PRINT_TITLES].iter().any(|name| is_own_name(&n, name)) && names_cells_of(&n, title)
}

/// Whole rows, or whole columns.
fn lines(rows: bool, from: u32, to: u32) -> Range {
    let at = office_core::model::CellRef::new;
    match rows {
        true => Range { start: at(from, 0), end: at(to, MAX_COLS - 1) },
        false => Range { start: at(0, from), end: at(MAX_ROWS - 1, to) },
    }
}

/// `1:2` or `$3` as rows, `A:B` or `C` as columns. None for nothing.
fn parse_lines(text: &str, rows: bool) -> Result<Option<Range>, String> {
    let text = text.trim().replace('$', "");
    if text.is_empty() {
        return Ok(None);
    }
    let one = |t: &str| {
        let t = t.trim();
        if rows {
            return t.parse::<u32>().ok().and_then(|n| n.checked_sub(1)).filter(|&n| n < MAX_ROWS);
        }
        office_core::model::CellRef::parse(&format!("{}1", t.to_ascii_uppercase()))
            .filter(|c| c.col < MAX_COLS && t.bytes().all(|b| b.is_ascii_alphabetic()))
            .map(|c| c.col)
    };
    let (a, b) = text.split_once(':').unwrap_or((&text, &text));
    match (one(a), one(b)) {
        (Some(a), Some(b)) => Ok(Some(lines(rows, a.min(b), a.max(b)))),
        _ if rows => Err("Type rows like 1:2.".into()),
        _ => Err("Type columns like A:B.".into()),
    }
}

/// Ranges as someone would type them: whole rows and columns without where they start and end.
fn ranges_text(ranges: &[Range]) -> String {
    let c = office_core::model::CellRef::column_name;
    let one = |r: &Range| match (r.start.col == 0 && r.end.col + 1 >= MAX_COLS, r.start.row == 0 && r.end.row + 1 >= MAX_ROWS) {
        (true, false) => format!("{}:{}", r.start.row + 1, r.end.row + 1),
        (_, true) => format!("{}:{}", c(r.start.col), c(r.end.col)),
        _ => r.to_string(),
    };
    ranges.iter().map(one).collect::<Vec<_>>().join(", ")
}

/// Whether a sheet's margins are those it gets when it has none.
pub(super) fn usual_margins(el: &Element) -> bool {
    el.attrs.len() == MARGINS.len() && MARGINS.iter().all(|(name, usual)| el.attr(name).and_then(|v| v.parse().ok()) == Some(*usual))
}

/// Sets an attribute, or takes it away for None. Without any left, the element goes too.
fn set_flags(root: &mut Element, name: &str, attrs: &[(&str, Option<Option<String>>)]) {
    if attrs.iter().all(|(_, v)| v.is_none()) {
        return;
    }
    let mut el = root.child(ns::X, name).cloned().unwrap_or_else(|| Element::new(ns::X, name));
    for (attr, value) in attrs {
        match value {
            Some(Some(v)) => el.set_attr("", attr, v.clone()),
            Some(None) => {
                el.remove_attr("", attr);
            }
            None => {}
        }
    }
    if el.attrs.is_empty() && el.elements().next().is_none() {
        root.remove_children(ns::X, name);
    } else {
        root.place(el, WORKSHEET);
    }
}

impl PagePatch {
    /// Makes the change in a sheet's markup.
    pub(super) fn write(&self, root: &mut Element) -> Result<(), String> {
        let on = |v: Option<bool>| v.map(|on| on.then(|| "1".to_string()));
        // `gridLinesSet` can say the lines don't count after all.
        let set = (self.gridlines == Some(true)).then_some(None);
        let options = [
            ("horizontalCentered", on(self.center_across)),
            ("verticalCentered", on(self.center_down)),
            ("headings", on(self.headings)),
            ("gridLines", on(self.gridlines)),
            ("gridLinesSet", set),
        ];
        set_flags(root, "printOptions", &options);
        self.write_margins(root)?;
        self.write_setup(root)?;
        self.write_texts(root)?;
        self.write_breaks(root, "rowBreaks", &self.row_breaks, MAX_ROWS, MAX_COLS)?;
        self.write_breaks(root, "colBreaks", &self.col_breaks, MAX_COLS, MAX_ROWS)
    }

    fn write_margins(&self, root: &mut Element) -> Result<(), String> {
        if self.margins.is_empty() {
            return Ok(());
        }
        let old = root.child(ns::X, "pageMargins").cloned().unwrap_or_else(|| Element::new(ns::X, "pageMargins"));
        let mut el = old.clone();
        // Excel asks for all six.
        for (name, usual) in MARGINS {
            let value = match self.margins.get(name) {
                Some(v) if !(0.0..49.0).contains(v) => return Err("Margins go from 0 to 49 inches.".into()),
                Some(v) => office_core::model::format_number(*v),
                None => old.attr(name).map_or_else(|| usual.to_string(), str::to_string),
            };
            el.set_attr("", name, value);
        }
        root.place(el, WORKSHEET);
        Ok(())
    }

    fn write_setup(&self, root: &mut Element) -> Result<(), String> {
        let fits = self.fit.map(|_| true).or(self.scale.map(|_| false));
        if fits.is_some() || self.show_breaks.is_some() {
            let mut props = root.child(ns::X, "sheetPr").cloned().unwrap_or_else(|| Element::new(ns::X, "sheetPr"));
            let mut setup = props.child(ns::X, "pageSetUpPr").cloned().unwrap_or_else(|| Element::new(ns::X, "pageSetUpPr"));
            // Showing the breaks is usual, and fitting isn't.
            for (name, value) in
                [("fitToPage", fits.map(|on| on.then_some("1"))), ("autoPageBreaks", self.show_breaks.map(|on| (!on).then_some("0")))]
            {
                match value {
                    Some(Some(v)) => setup.set_attr("", name, v),
                    Some(None) => _ = setup.remove_attr("", name),
                    None => {}
                }
            }
            props.remove_children(ns::X, "pageSetUpPr");
            if !setup.attrs.is_empty() {
                props.push(setup);
            }
            if props.attrs.is_empty() && props.elements().next().is_none() {
                root.remove_children(ns::X, "sheetPr");
            } else {
                root.place(props, WORKSHEET);
            }
        }
        let any = self.paper.is_some() || self.landscape.is_some() || self.scale.is_some() || self.fit.is_some();
        let looks = self.black_and_white.is_some() || self.draft.is_some() || self.errors.is_some() || self.comments.is_some();
        if !any && !looks && self.over_then_down.is_none() && self.first_page.is_none() {
            return Ok(());
        }
        let mut el = root.child(ns::X, "pageSetup").cloned().unwrap_or_else(|| Element::new(ns::X, "pageSetup"));
        let mut set = |name: &str, value: Option<String>| match value {
            Some(v) => el.set_attr("", name, v),
            None => {
                el.remove_attr("", name);
            }
        };
        if let Some(code) = self.paper {
            if paper(code).is_none() {
                return Err("Writan doesn’t know that paper.".into());
            }
            set("paperSize", Some(code.to_string()));
            set("paperWidth", None);
            set("paperHeight", None);
        }
        if let Some(landscape) = self.landscape {
            set("orientation", Some(if landscape { "landscape" } else { "portrait" }.into()));
        }
        if let Some(scale) = self.scale {
            if !(10.0..=400.0).contains(&scale) {
                return Err("The scale goes from 10% to 400%.".into());
            }
            // 100% too: without anything about its size, a sheet gets one from Writan.
            set("scale", Some(scale.round().to_string()));
        }
        if let Some(fit) = self.fit {
            for (name, n) in ["fitToWidth", "fitToHeight"].into_iter().zip(fit) {
                if n > 32_767 {
                    return Err("A sheet can fit on up to 32,767 pages each way.".into());
                }
                set(name, (n != 1).then(|| n.to_string()));
            }
        }
        if let Some(over) = self.over_then_down {
            set("pageOrder", over.then(|| "overThenDown".into()));
        }
        if let Some(first) = self.first_page {
            if !(-32_765..=32_767).contains(&first) {
                return Err("Pages are numbered up to 32,767.".into());
            }
            set("firstPageNumber", (first != 0).then(|| first.to_string()));
            set("useFirstPageNumber", (first != 0).then(|| "1".into()));
        }
        for (name, on) in [("blackAndWhite", self.black_and_white), ("draft", self.draft)] {
            if let Some(on) = on {
                set(name, on.then(|| "1".into()));
            }
        }
        if let Some(errors) = self.errors {
            set("errors", name_of(&ErrorsAs::NAMES, errors));
        }
        if let Some(comments) = self.comments {
            set("cellComments", name_of(&CommentsAs::NAMES, comments));
        }
        if self.paper.is_some() || self.landscape.is_some() {
            // The printer's own settings say which paper it had.
            el.remove_attr(ns::R, "id");
        }
        if el.attrs.is_empty() {
            root.remove_children(ns::X, "pageSetup");
        } else {
            root.place(el, WORKSHEET);
        }
        Ok(())
    }

    fn write_texts(&self, root: &mut Element) -> Result<(), String> {
        for (place, picture) in &self.pictures {
            let new = match picture {
                Some(p) if !(p.width > 0.0 && p.height > 0.0 && p.width < 4000.0 && p.height < 4000.0) => {
                    return Err("A picture in a header is up to 55 inches wide or tall.".into());
                }
                Some(p) => {
                    let mut new = header_pictures::picture(place, &p.media, p.width, p.height);
                    // What else the file says about the same picture stays.
                    let old = root.child(ns::X, header_pictures::LIST).into_iter().flat_map(Element::elements);
                    let old =
                        old.filter(|o| o.attr("place").is_some_and(|a| a.eq_ignore_ascii_case(place)) && o.attr("media") == Some(&p.media));
                    if let Some(shape) = old.filter_map(|o| o.attr("shape")).next() {
                        new.set_attr("", "shape", shape);
                    }
                    Some(new)
                }
                None => None,
            };
            header_pictures::set(root, place, new, WORKSHEET);
        }
        if self.texts.is_empty() && self.different_first.is_none() && self.different_even.is_none() {
            return Ok(());
        }
        const ORDER: &[&[&str]] = &[&["oddHeader"], &["oddFooter"], &["evenHeader"], &["evenFooter"], &["firstHeader"], &["firstFooter"]];
        let mut el = root.child(ns::X, "headerFooter").cloned().unwrap_or_else(|| Element::new(ns::X, "headerFooter"));
        for (name, text) in &self.texts {
            let Some(place) = ORDER.iter().find(|p| p[0] == name) else { return Err(format!("No header is called {name}.")) };
            if text.encode_utf16().count() > MAX_TEXT {
                return Err(format!("A header or footer can be up to {MAX_TEXT} characters, with its formatting."));
            }
            el.remove_children(ns::X, name);
            if !text.is_empty() {
                el.place(Element::new(ns::X, place[0]).with_text(escape(text)), ORDER);
            }
        }
        for (name, on) in [("differentFirst", self.different_first), ("differentOddEven", self.different_even)] {
            match on {
                Some(true) => el.set_attr("", name, "1"),
                Some(false) => {
                    el.remove_attr("", name);
                }
                None => {}
            }
        }
        if el.attrs.is_empty() && el.elements().next().is_none() {
            root.remove_children(ns::X, "headerFooter");
        } else {
            root.place(el, WORKSHEET);
        }
        Ok(())
    }

    fn write_breaks(&self, root: &mut Element, name: &str, changes: &[(u32, bool)], max: u32, across: u32) -> Result<(), String> {
        if changes.is_empty() && !self.no_breaks {
            return Ok(());
        }
        let mut at = if self.no_breaks { Vec::new() } else { breaks(root, name, max) };
        for &(n, on) in changes {
            at.retain(|&b| b != n);
            if on && n > 0 && n < max {
                at.push(n);
            }
        }
        if at.len() > MAX_BREAKS {
            return Err(format!("A sheet can have up to {MAX_BREAKS} page breaks each way."));
        }
        at.sort_unstable();
        let old = root.child(ns::X, name).cloned();
        root.remove_children(ns::X, name);
        if at.is_empty() {
            return Ok(());
        }
        let mut list =
            Element::new(ns::X, name).with_attr("", "count", at.len().to_string()).with_attr("", "manualBreakCount", at.len().to_string());
        for n in at {
            let id = n.to_string();
            // One Excel put there itself is someone's now.
            let same = old.as_ref().and_then(|l| l.children_named(ns::X, "brk").find(|b| b.attr("id") == Some(&id)));
            let same = same.map(|b| b.clone().with_attr("", "man", "1"));
            list.push(same.unwrap_or_else(|| {
                Element::new(ns::X, "brk").with_attr("", "id", id).with_attr("", "max", (across - 1).to_string()).with_attr("", "man", "1")
            }));
        }
        root.place(list, WORKSHEET);
        Ok(())
    }
}

/// Puts the names for what sheets print in the workbook, for those made or changed here: each says which
/// sheet it's for by where the sheet is when the file is written.
pub(crate) fn write_print_names(doc: &Document, workbook: &mut Element) -> bool {
    let office_core::model::Body::Workbook { sheets } = &doc.body else { return false };
    let mut changed = false;
    for (i, s) in sheets.iter().enumerate() {
        for name in [PRINT_AREA, PRINT_TITLES] {
            let Some(own) = own_name(doc, i, name).map(|at| &crate::names(doc)[at]).filter(|n| names_cells_of(n, &s.name)) else {
                continue;
            };
            let place = i.to_string();
            let is =
                |e: &Element| e.attr("name").is_some_and(|n| n.eq_ignore_ascii_case(&own.name)) && e.attr("localSheetId") == Some(&place);
            let names = workbook.child(ns::X, "definedNames");
            if names.is_some_and(|d| d.elements().any(is)) {
                continue;
            }
            let mut names = names.cloned().unwrap_or_else(|| Element::new(ns::X, "definedNames"));
            names.push(
                Element::new(ns::X, "definedName")
                    .with_attr("", "name", format!("_xlnm.{name}"))
                    .with_attr("", "localSheetId", place)
                    .with_text(own.formula.trim_start_matches('=')),
            );
            workbook.place(names, crate::WORKBOOK_ORDER);
            changed = true;
        }
    }
    changed
}

impl SheetsView {
    /// A sheet's name of Excel's own (`Print_Area`), as the parts of the sheet it stands for.
    pub(super) fn own_ranges(&self, sheet: usize, name: &str) -> Vec<Range> {
        let own = own_name(&self.doc, sheet, name).map(|i| &crate::names(&self.doc)[i]);
        own.map(|n| parse_areas(&n.formula, &self.sheets()[sheet].name)).unwrap_or_default()
    }

    /// How a sheet goes on paper.
    pub fn page_setup(&self, sheet: usize) -> PageSetup {
        self.page_setup_inner(sheet)
    }

    pub(super) fn page_setup_inner(&self, sheet: usize) -> PageSetup {
        let empty = Element::new(ns::X, "worksheet");
        let root = self.sheets().get(sheet).and_then(|s: &Sheet| s.origin.get()).unwrap_or(&empty);
        let element = root.child(ns::X, "pageSetup");
        // One that only numbers or orders the pages, or says how things on them look, doesn't say how large they are.
        const NOT_SIZE: [&str; 7] =
            ["pageOrder", "firstPageNumber", "useFirstPageNumber", "blackAndWhite", "draft", "errors", "cellComments"];
        let numbers = |name: &str| NOT_SIZE.contains(&name);
        let setup = element.filter(|e| e.attrs.iter().any(|a| !numbers(&a.local)));
        let text = |k: &str| element.and_then(|e| e.attr(k));
        let n = |k: &str| text(k).and_then(|v| v.parse::<i64>().ok());
        let props = root.child(ns::X, "sheetPr").and_then(|p| p.child(ns::X, "pageSetUpPr"));
        let flag = |k: &str| props.and_then(|p| p.attr(k)).and_then(parse_bool);
        let fits = flag("fitToPage") == Some(true);
        let on = |k: &str| text(k).and_then(parse_bool) == Some(true);
        let pages = |k: &str| n(k).map_or(1, |v| v.clamp(0, 32_767) as u32);
        let size = |k: &str| text(k).and_then(length);
        let margins = root.child(ns::X, "pageMargins");
        let csv = self.kind == Kind::Csv;
        let margin = |(name, usual): (&str, f64)| {
            let own = margins.and_then(|m| m.attr(name)).and_then(|v| v.parse::<f64>().ok());
            own.filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(if csv { 0.4 } else { usual }) * INCH
        };
        let options = root.child(ns::X, "printOptions");
        let option = |k: &str| options.and_then(|o| o.attr(k)).and_then(parse_bool);
        let titles = self.own_ranges(sheet, PRINT_TITLES);
        // All of the columns of some rows, or the other way round.
        let rows = titles.iter().find(|r| r.start.col == 0 && r.end.col + 1 >= crate::MAX_COLS);
        let cols = titles.iter().find(|r| r.start.row == 0 && r.end.row + 1 >= crate::MAX_ROWS);
        let row_breaks = breaks(root, "rowBreaks", crate::MAX_ROWS);
        let col_breaks = breaks(root, "colBreaks", crate::MAX_COLS);
        PageSetup {
            own: setup.is_some() || fits || !col_breaks.is_empty(),
            paper_code: setup.map(|_| n("paperSize").map_or(1, |v| v.clamp(0, 1000) as u32)).filter(|_| size("paperWidth").is_none()),
            // One that names no paper is on Letter. A sheet that says nothing was never set up for any.
            paper: size("paperWidth")
                .zip(size("paperHeight"))
                .map(|(w, h)| [w, h])
                .or_else(|| setup.and_then(|_| paper(n("paperSize").map_or(1, |v| v.clamp(0, 1000) as u32)))),
            landscape: text("orientation") == Some("landscape"),
            scale: n("scale").filter(|v| *v > 0).map_or(100.0, |v| v.clamp(10, 400) as f64),
            fit: fits.then(|| [pages("fitToWidth"), pages("fitToHeight")]),
            over_then_down: text("pageOrder") == Some("overThenDown"),
            first_page: n("firstPageNumber")
                .filter(|_| text("useFirstPageNumber").and_then(parse_bool) == Some(true))
                .map(|v| v.clamp(-32_765, 32_767) as i32),
            margins: MARGINS.map(margin),
            centered: ["horizontalCentered", "verticalCentered"].map(|k| option(k) == Some(true)),
            // A CSV file can't say, and has no borders to tell its cells apart.
            gridlines: csv || option("gridLines") == Some(true) && option("gridLinesSet") != Some(false),
            headings: option("headings") == Some(true),
            black_and_white: on("blackAndWhite"),
            draft: on("draft"),
            errors: named(&ErrorsAs::NAMES, text("errors")),
            comments: named(&CommentsAs::NAMES, text("cellComments")),
            show_breaks: flag("autoPageBreaks") != Some(false),
            title_rows: rows.map(|r| [r.start.row, r.end.row + 1]),
            title_cols: cols.map(|r| [r.start.col, r.end.col + 1]),
            row_breaks,
            col_breaks,
            area: ranges_text(&self.own_ranges(sheet, PRINT_AREA)),
            texts: texts(root),
        }
    }

    /// Changes a sheet's page setup, as one step. Nothing changes when part of it can't.
    pub fn set_page_setup(&mut self, sheet: usize, patch: &PagePatch) -> Result<(), String> {
        self.set_page_setup_inner(sheet, patch)
    }

    pub(super) fn set_page_setup_inner(&mut self, sheet: usize, patch: &PagePatch) -> Result<(), String> {
        self.editable_rules()?;
        let Some(s) = self.sheets().get(sheet) else { return Err("That sheet is gone".into()) };
        let name = office_core::model::quote_sheet(&s.name);
        let whole = |r: &Range, rows: bool| {
            let c = |n: u32| office_core::model::CellRef::column_name(n);
            match rows {
                true => format!("{name}!${}:${}", r.start.row + 1, r.end.row + 1),
                false => format!("{name}!${}:${}", c(r.start.col), c(r.end.col)),
            }
        };
        // The names first, as they're what can be typed wrong.
        let area = patch.area.as_deref().map(|text| {
            let abs = |c: office_core::model::CellRef| format!("${}${}", office_core::model::CellRef::column_name(c.col), c.row + 1);
            let one = |part: &str| match (parse_lines(part, true), parse_lines(part, false)) {
                (Ok(Some(rows)), _) if part.contains(':') => Ok(whole(&rows, true)),
                (_, Ok(Some(cols))) if part.contains(':') => Ok(whole(&cols, false)),
                _ => {
                    let ranges = crate::rules::parse_ranges(part).ok_or("Type cells like A1:F40.")?;
                    Ok(ranges.iter().map(|r| format!("{name}!{}:{}", abs(r.start), abs(r.end))).collect::<Vec<_>>().join(","))
                }
            };
            let parts = text.split([',', ';']).filter(|p| !p.trim().is_empty());
            Ok::<_, &str>(parts.map(one).collect::<Result<Vec<_>, &str>>()?.join(","))
        });
        let area = area.transpose()?;
        let mut titles = None;
        if patch.title_rows.is_some() || patch.title_cols.is_some() {
            let now = self.page_setup(sheet);
            let was = |t: Option<[u32; 2]>, rows: bool| t.map(|[a, b]| lines(rows, a, b - 1));
            let part = |new: &Option<String>, was: Option<Range>, rows: bool| match new {
                None => Ok(was),
                Some(text) => parse_lines(text, rows),
            };
            let cols = part(&patch.title_cols, was(now.title_cols, false), false)?;
            let rows = part(&patch.title_rows, was(now.title_rows, true), true)?;
            let parts = [cols.map(|r| whole(&r, false)), rows.map(|r| whole(&r, true))];
            titles = Some(parts.into_iter().flatten().collect::<Vec<_>>().join(","));
        }

        let before_origin = s.origin.clone();
        let size = s.size;
        let mut root = before_origin.get().cloned().unwrap_or_else(super::rules::new_worksheet);
        patch.write(&mut root)?;
        let mut steps = Vec::new();
        let before_sel = self.sel;
        if before_origin.get() != Some(&root) {
            let after_origin = Origin::new(root);
            self.sheets_mut()[sheet].origin = after_origin.clone();
            steps.push(CStep::SheetMeta { sheet, before_origin, after_origin, before_size: size, after_size: size });
        }
        steps.extend(self.set_own_names(sheet, &[(PRINT_AREA, area), (PRINT_TITLES, titles)]));
        if !steps.is_empty() {
            self.changed(Some(sheet));
            self.record(steps, before_sel);
        }
        Ok(())
    }

    /// Gives a sheet names of Excel's own, or takes away those that are empty. [`write_print_names`]
    /// puts new ones in the file.
    fn set_own_names(&mut self, sheet: usize, new: &[(&str, Option<String>)]) -> Option<CStep> {
        let before = (crate::names(&self.doc).to_vec(), self.doc.origin.clone());
        for (name, formula) in new {
            let Some(formula) = formula else { continue };
            let Some(at) = own_name(&self.doc, sheet, name) else {
                if !formula.is_empty() {
                    let own = DefinedName { name: format!("_xlnm.{name}"), sheet: None, formula: formula.clone(), hidden: false };
                    crate::excel_mut(&mut self.doc).names.push(own);
                }
                continue;
            };
            let old = crate::names(&self.doc)[at].clone();
            if old.formula.trim_start_matches('=') == formula {
                continue;
            }
            let names = &mut crate::excel_mut(&mut self.doc).names;
            if formula.is_empty() {
                names.remove(at);
            } else {
                names[at].formula.clone_from(formula);
            }
            // One the file has is changed where it is, with what else the file says about it.
            let (Some(scope), Some(workbook)) = (old.sheet.map(|i| i.to_string()), self.doc.origin.get()) else { continue };
            let mut workbook = workbook.clone();
            let Some(list) = workbook.child_mut(ns::X, "definedNames") else { continue };
            let is = |e: &Element| e.attr("name") == Some(&old.name) && e.attr("localSheetId") == Some(&scope);
            if formula.is_empty() {
                list.children.retain(|n| !matches!(n, Node::Element(e) if is(e)));
            } else {
                list.elements_mut().filter(|e| is(e)).for_each(|e| e.children = vec![Node::Text(formula.clone())]);
            }
            if list.elements().next().is_none() {
                workbook.remove_children(ns::X, "definedNames");
            }
            self.doc.origin = Origin::new(workbook);
        }
        let after = (crate::names(&self.doc).to_vec(), self.doc.origin.clone());
        (after.0 != before.0).then(|| CStep::Names { before: Box::new(before), after: Box::new(after) })
    }

    /// Lays out a header or footer in Excel's codes, `width` across, with its last line at the bottom
    /// for a footer.
    pub fn header_items(
        &mut self,
        host: &mut dyn Measurer,
        sheet: usize,
        which: HeaderPlace,
        fields: &PageFields,
        width: f64,
    ) -> HeaderPaint {
        self.header_items_inner(host, sheet, which, fields, width)
    }

    pub(super) fn header_items_inner(
        &mut self,
        host: &mut dyn Measurer,
        sheet: usize,
        which: HeaderPlace,
        fields: &PageFields,
        width: f64,
    ) -> HeaderPaint {
        let PageSetup { texts, draft, .. } = self.page_setup(sheet);
        let pair = match which.of {
            HeaderOf::First => texts.first,
            HeaderOf::Even => texts.even,
            HeaderOf::Usual => None,
        };
        let text = &pair.unwrap_or(texts.usual)[usize::from(which.footer)];
        let normal = crate::excel(&self.doc).and_then(|x| x.styles.normal_font()).cloned().unwrap_or_default();
        let pieces = read_codes(text, &normal, fields);
        let pictures = if !draft && pieces.iter().flatten().any(|p| p.picture) { self.header_pictures(sheet) } else { Vec::new() };
        let mut placed: Vec<(f64, Vec<Item>)> = Vec::new();
        for (i, section) in pieces.iter().enumerate().filter(|(_, s)| !s.is_empty()) {
            let mut items = Vec::new();
            let mut top = 0.0;
            if section.iter().any(|p| p.picture) {
                let id = which.picture_id(i);
                if let Some((_, media, [w, h])) = pictures.iter().find(|(own, ..)| own.eq_ignore_ascii_case(&id)) {
                    let x = (width - w) * [0.0, 0.5, 1.0][i];
                    items.push(Item::Image { x, y: 0.0, w: *w, h: *h, media: media.clone(), crop: None, id: None });
                    top = *h;
                }
            }
            let plain = CellFormat { font: normal.clone(), ..CellFormat::default() };
            let mut ctx = Ctx { host, measure: &mut self.measure, styles: &mut self.styles };
            let mut spec = ParaSpec::plain("", style_of(&self.doc, ctx.styles, ctx.measure, &plain));
            for piece in section.iter().filter(|p| !p.text.is_empty()) {
                let style = style_of(&self.doc, ctx.styles, ctx.measure, &CellFormat { font: piece.font.clone(), ..CellFormat::default() });
                let start = spec.text.len() as u32;
                spec.text.push_str(&piece.text);
                spec.items.extend(ParaSpec::plain(&piece.text, style).items.into_iter().map(|mut item| {
                    item.start += start;
                    item.end += start;
                    item
                }));
            }
            if !spec.text.is_empty() {
                spec.align = [para::Align::Left, para::Align::Center, para::Align::Right][i];
                spec.line_gap = false;
                let spec = Arc::new(spec);
                let layout = self.cache.layout(&mut ctx, &spec, width);
                let height = layout.height;
                let block = BlockBox::Para(ParaBox { path: Path::top(0), spec, layout, keep: Keep::default(), y: 0.0, around: None });
                let flow = FlowLayout { height, floats: Vec::new(), may_float: false, blocks: vec![block] };
                let links = |_: &Path, _: u32| None;
                let mut sink = Sink { objects: &mut NoObjects, links: &links, out: &mut items };
                display::paint_flow(&mut ctx, &flow, 0.0, top, (f64::MIN, f64::MAX), &mut sink);
                top += height;
            }
            placed.push((top, items));
        }
        let height = placed.iter().fold(0.0, |h: f64, p| h.max(p.0));
        let mut out = HeaderPaint { height, items: Vec::new() };
        for (own, items) in placed {
            let y = if which.footer { height - own } else { 0.0 };
            out.items.push(Item::Group { x: 0.0, y, w: width, h: own, rot: 0.0, fh: false, fv: false, clip: false, id: None, items });
        }
        out
    }

    /// The font of the workbook's normal text, and its size in points.
    pub fn normal_font(&self) -> (String, f64) {
        let font = crate::excel(&self.doc).and_then(|x| x.styles.normal_font());
        (font.and_then(|f| f.name.clone()).unwrap_or_else(|| "Calibri".into()), font.and_then(|f| f.size).unwrap_or(super::DEFAULT_PT))
    }

    /// The style of the workbook's normal text.
    pub fn normal_style(&mut self) -> u32 {
        let font = crate::excel(&self.doc).and_then(|x| x.styles.normal_font()).cloned().unwrap_or_default();
        self.style_of(&CellFormat { font, ..CellFormat::default() }).0
    }

    /// The pictures in a sheet's headers and footers, by the place each is in (`CH` for the header's
    /// middle), with their sizes in pixels.
    fn header_pictures(&self, sheet: usize) -> Vec<(String, String, [f64; 2])> {
        let root = self.sheets().get(sheet).and_then(|s| s.origin.get());
        root.map(pictures)
            .unwrap_or_default()
            .into_iter()
            .map(|(place, p)| (place, p.media, [p.width, p.height].map(|pt| pt * 96.0 / 72.0)))
            .collect()
    }

    /// Adds a picture for a header or footer, and gives the id that says which it is.
    pub fn add_header_picture(&mut self, content_type: &str, bytes: &[u8]) -> String {
        super::on_demand::add_header_picture(self, content_type, bytes)
    }

    pub(super) fn add_header_picture_inner(&mut self, content_type: &str, bytes: &[u8]) -> String {
        let id = header_pictures::id_of(bytes);
        if self.doc.media(&id).is_none() {
            let data = office_core::model::MediaData::Bytes(bytes.into());
            self.doc.push_media(office_core::model::Media { id: id.clone(), content_type: content_type.to_string(), data });
        }
        id
    }
}

/// A picture in a header or footer, its size in points.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HeaderPicture {
    pub media: String,
    pub width: f64,
    pub height: f64,
}

fn pictures(root: &Element) -> BTreeMap<String, HeaderPicture> {
    let list = root.child(ns::X, header_pictures::LIST).into_iter().flat_map(Element::elements);
    list.filter_map(|p| {
        let size = |k: &str| p.attr(k)?.parse::<f64>().ok();
        let picture = HeaderPicture { media: p.attr("media")?.to_string(), width: size("width")?, height: size("height")? };
        Some((p.attr("place")?.to_ascii_uppercase(), picture))
    })
    .collect()
}

/// Which of a sheet's headers and footers.
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct HeaderPlace {
    pub of: HeaderOf,
    pub footer: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HeaderOf {
    Usual,
    First,
    Even,
}

impl HeaderPlace {
    fn picture_id(self, section: usize) -> String {
        let of = match self.of {
            HeaderOf::Usual => "",
            HeaderOf::First => "FIRST",
            HeaderOf::Even => "EVEN",
        };
        format!("{}{}{of}", ["L", "C", "R"][section], if self.footer { "F" } else { "H" })
    }
}

/// Part of a header that looks one way, or its picture.
#[derive(Clone, Debug, Default, PartialEq)]
struct Piece {
    text: String,
    font: Font,
    picture: bool,
}

/// A header's text at the left, in the middle and at the right. What comes before any of their codes
/// is in the middle.
fn read_codes(codes: &str, normal: &Font, fields: &PageFields) -> [Vec<Piece>; 3] {
    let mut out: [Vec<Piece>; 3] = Default::default();
    let mut section = 1;
    let mut font = normal.clone();
    let mut text = String::new();
    let mut rest = codes;
    let mut put = |section: usize, text: &mut String, font: &Font| {
        if !text.is_empty() {
            out[section].push(Piece { text: std::mem::take(text), font: font.clone(), picture: false });
        }
    };
    let mut pictures = [false; 3];
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        if c != '&' {
            // A new line is `\n` in the file, and older ones have `\r\n`.
            if c != '\r' {
                text.push(c);
            }
            continue;
        }
        let Some(code) = rest.chars().next() else { break };
        rest = &rest[code.len_utf8()..];
        let vert = |font: &Font, to: &str| (font.vert_align.as_deref() != Some(to)).then(|| to.to_string());
        let line = |font: &Font, to: &str| (font.underline.as_deref() != Some(to)).then(|| to.to_string());
        match code.to_ascii_uppercase() {
            '&' => text.push('&'),
            'P' | 'N' => {
                let mut n = if code.eq_ignore_ascii_case(&'P') { fields.page } else { fields.pages };
                // `&P+1` and `&P-1`.
                let sign = rest.chars().next().filter(|c| matches!(c, '+' | '-'));
                let digits = rest.get(1..).map_or(0, |r| r.bytes().take_while(u8::is_ascii_digit).count());
                if let (Some(sign), Some(by)) = (sign, rest.get(1..1 + digits).and_then(|d| d.parse::<i64>().ok())) {
                    n = if sign == '+' { n.saturating_add(by) } else { n.saturating_sub(by) };
                    rest = &rest[1 + digits..];
                }
                text.push_str(&n.to_string());
            }
            'D' => text.push_str(&fields.date),
            'T' => text.push_str(&fields.time),
            'F' => text.push_str(&fields.file),
            'Z' => text.push_str(&fields.path),
            'A' => text.push_str(&fields.sheet),
            'G' => pictures[section] = true,
            // The rest say how what's next looks, or where it is.
            style => {
                put(section, &mut text, &font);
                match style {
                    'L' | 'C' | 'R' => {
                        section = [('L', 0), ('C', 1), ('R', 2)].iter().find(|s| s.0 == style).map_or(1, |s| s.1);
                        font = normal.clone();
                    }
                    'B' => font.bold = !font.bold,
                    'I' => font.italic = !font.italic,
                    'U' => font.underline = line(&font, "single"),
                    'E' => font.underline = line(&font, "double"),
                    'S' => font.strike = !font.strike,
                    'X' => font.vert_align = vert(&font, "superscript"),
                    'Y' => font.vert_align = vert(&font, "subscript"),
                    'K' => {
                        // `FF0000`, or a theme's color and how much lighter or darker (`01+034`).
                        let Some(six) = rest.get(..6) else { continue };
                        if let Some(color) = header_color(six) {
                            font.color = Some(color);
                            rest = &rest[6..];
                        }
                    }
                    '"' => {
                        let Some((named, after)) = rest.split_once('"') else { continue };
                        rest = after;
                        let (name, style) = named.split_once(',').unwrap_or((named, ""));
                        if !matches!(name.trim(), "" | "-") {
                            font.name = Some(name.trim().to_string());
                        } else {
                            font.name = normal.name.clone();
                        }
                        let style = style.to_lowercase();
                        font.bold = style.contains("bold");
                        font.italic = style.contains("italic") || style.contains("oblique");
                    }
                    '0'..='9' => {
                        let more = rest.bytes().take(2).take_while(u8::is_ascii_digit).count();
                        let size = format!("{style}{}", &rest[..more]).parse::<f64>().unwrap_or(0.0);
                        rest = &rest[more..];
                        if size > 0.0 {
                            font.size = Some(size.min(409.0));
                        }
                    }
                    // Outlines, shadows and what Excel doesn't know show as nothing.
                    _ => {}
                }
            }
        }
    }
    put(section, &mut text, &font);
    for (section, _) in pictures.iter().enumerate().filter(|(_, on)| **on) {
        out[section].insert(0, Piece { picture: true, ..Piece::default() });
    }
    out
}

fn header_color(six: &str) -> Option<Color> {
    let el = Element::new(ns::X, "color");
    match six.as_bytes()[2] {
        b'+' | b'-' => {
            let theme: u32 = six[..2].parse().ok()?;
            let tint: f64 = six[2..].parse::<f64>().ok()? / 100.0;
            read_color(&el.with_attr("", "theme", theme.to_string()).with_attr("", "tint", tint.to_string()))
        }
        _ => six.bytes().all(|b| b.is_ascii_hexdigit()).then(|| read_color(&el.with_attr("", "rgb", six)))?,
    }
}

#[cfg(test)]
mod tests {
    use office_core::xml::parse_element;

    use super::*;

    fn fields() -> PageFields {
        let text = |s: &str| s.to_string();
        PageFields {
            page: 3,
            pages: 12,
            date: text("1/2/2026"),
            time: text("9:30"),
            file: text("a.xlsx"),
            path: text("/x/"),
            sheet: text("S&P"),
        }
    }

    /// Each section's pieces as text, with `*` before a bold one and its size after `@`.
    fn read(codes: &str) -> [String; 3] {
        let normal = Font { size: Some(11.0), ..Font::default() };
        read_codes(codes, &normal, &fields()).map(|s| {
            let show = |p: &Piece| match p.picture {
                true => "[picture]".to_string(),
                false => format!("{}{}@{}", if p.font.bold { "*" } else { "" }, p.text, p.font.size.unwrap_or(0.0)),
            };
            s.iter().map(show).collect::<Vec<_>>().join("|")
        })
    }

    #[test]
    fn header_codes_say_what_excels_do() {
        assert_eq!(read("Plain"), ["", "Plain@11", ""], "text before a section is in the middle");
        assert_eq!(read("&LPage &P of &N&C&A&R&Z&F"), ["Page 3 of 12@11", "S&P@11", "/x/a.xlsx@11"]);
        assert_eq!(read("&L&B&14Big&B small&C&D &T"), ["*Big@14| small@14", "1/2/2026 9:30@11", ""]);
        assert_eq!(read(r#"&C&"Arial,Bold"A&"-,Regular"B"#), ["", "*A@11|B@11", ""]);
        assert_eq!(read("&P+1 &P-5 &P+ &&P"), ["", "4 -2 3+ &P@11", ""]);
        assert_eq!(read("&L&G&RText&"), ["[picture]", "", "Text@11"]);
        let color = |codes: &str| read_codes(codes, &Font::default(), &fields())[1][0].font.color.clone();
        assert_eq!(color("&KFF0000x"), Some(Color::rgb(office_core::drawing::Rgb(255, 0, 0))));
        assert_eq!(color("&K04-024x"), Some(Color::scheme("accent1").with("lumMod", 76000)));
        assert_eq!(color("&Kéé x"), None, "what isn't a color is text");
    }

    fn with_markup(xml: &str) -> SheetsView {
        let mut view = SheetsView::blank(Kind::Sheets);
        let markup = format!(r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">{xml}</worksheet>"#);
        let new = parse_element(&markup).unwrap();
        view.change_rules(0, |root| {
            root.children.retain(|c| !matches!(c, Node::Element(e) if new.child(ns::X, &e.local).is_some()));
            root.children.extend(new.children);
            Ok(())
        })
        .unwrap();
        view
    }

    #[test]
    fn reads_a_sheets_page_setup() {
        let plain = SheetsView::blank(Kind::Sheets).page_setup(0);
        assert!(!plain.own && plain.paper.is_none() && !plain.gridlines);
        assert!(SheetsView::blank(Kind::Csv).page_setup(0).gridlines, "a CSV file has nothing else to tell cells apart");
        let setup = with_markup(
            r#"<sheetPr><pageSetUpPr fitToPage="1"/></sheetPr><printOptions gridLines="1" horizontalCentered="1"/><pageMargins left="1" right="1" top="0.5" bottom="0.5" header="0.25" footer="0.25"/><pageSetup paperSize="9" orientation="landscape" fitToHeight="0" pageOrder="overThenDown" firstPageNumber="5" useFirstPageNumber="1"/><headerFooter differentFirst="1" scaleWithDoc="0"><oddHeader>&amp;CA_x000a_B</oddHeader></headerFooter><rowBreaks><brk id="20" man="1"/><brk id="30"/></rowBreaks>"#,
        )
        .page_setup(0);
        assert!(setup.own && setup.landscape && setup.over_then_down && setup.gridlines);
        assert_eq!(setup.paper.unwrap().map(f64::round), [595.0, 842.0]);
        assert_eq!((setup.fit, setup.first_page), (Some([1, 0]), Some(5)));
        assert_eq!(setup.margins, [72.0, 72.0, 36.0, 36.0, 18.0, 18.0]);
        assert_eq!(setup.centered, [true, false]);
        assert_eq!(setup.row_breaks, [20], "only the breaks someone made");
        assert_eq!(setup.texts.usual[0], "&CA\nB");
        assert_eq!((setup.texts.first, setup.texts.own_size), (Some(Default::default()), true));
    }

    fn patch(json: &str) -> PagePatch {
        serde_json::from_str(json).unwrap()
    }

    fn saved(view: &mut SheetsView) -> (String, String) {
        let pkg = office_core::opc::Package::read(&view.save().unwrap()).unwrap();
        let part = |name: &str| String::from_utf8(pkg.part(name).unwrap().to_vec()).unwrap();
        (part("xl/worksheets/sheet1.xml"), part("xl/workbook.xml"))
    }

    #[test]
    fn page_setup_is_saved_as_excel_writes_it_and_undone_in_one_step() {
        let mut view = SheetsView::blank(Kind::Sheets);
        view.set_input(0, office_core::model::CellRef::new(0, 0), "x");
        let before = saved(&mut view);
        view.set_page_setup(
            0,
            &patch(
                r#"{"paper":9,"landscape":true,"fit":[1,0],"margins":{"left":0.5},"centerAcross":true,"gridlines":true,"area":"a1:b30, D1:E5","titleRows":"$1:2","titleCols":"A","rowBreaks":[[20,true],[10,true]],"texts":{"oddFooter":"&CPage &P","oddHeader":"&LA & B"},"differentFirst":true}"#,
            ),
        )
        .unwrap();
        let (sheet, workbook) = saved(&mut view);
        for part in [
            r#"<sheetPr><pageSetUpPr fitToPage="1"/></sheetPr>"#,
            r#"<printOptions horizontalCentered="1" gridLines="1"/><pageMargins left="0.5" right="0.7" top="0.75" bottom="0.75" header="0.3" footer="0.3"/><pageSetup paperSize="9" orientation="landscape" fitToHeight="0"/>"#,
            r#"<headerFooter differentFirst="1"><oddHeader>&amp;LA &amp; B</oddHeader><oddFooter>&amp;CPage &amp;P</oddFooter></headerFooter><rowBreaks count="2" manualBreakCount="2"><brk id="10" max="16383" man="1"/><brk id="20" max="16383" man="1"/></rowBreaks>"#,
        ] {
            assert!(sheet.contains(part), "{part}\n{sheet}");
        }
        assert!(
            workbook.contains(r#"<definedNames><definedName name="_xlnm.Print_Area" localSheetId="0">Sheet1!$A$1:$B$30,Sheet1!$D$1:$E$5</definedName><definedName name="_xlnm.Print_Titles" localSheetId="0">Sheet1!$A:$A,Sheet1!$1:$2</definedName></definedNames>"#),
            "{workbook}"
        );
        let setup = view.page_setup(0);
        assert_eq!(SheetsView::open(&view.save().unwrap(), "b.xlsx").unwrap().page_setup(0), setup);
        assert_eq!((setup.area.as_str(), setup.title_rows, setup.title_cols), ("A1:B30, D1:E5", Some([0, 2]), Some([0, 1])));
        view.undo();
        assert_eq!(saved(&mut view), before);
        view.redo();
        assert_eq!(view.page_setup(0), setup);

        // Taking each away leaves nothing of it.
        let off = r#"{"area":"","titleRows":"","titleCols":"","noBreaks":true,"centerAcross":false,"gridlines":false,"scale":100,"texts":{"oddHeader":"","oddFooter":""},"differentFirst":false}"#;
        view.set_page_setup(0, &patch(off)).unwrap();
        let (sheet, workbook) = saved(&mut view);
        for gone in ["printOptions", "headerFooter", "rowBreaks", "fitToPage", "sheetPr"] {
            assert!(!sheet.contains(gone), "{gone} {sheet}");
        }
        assert!(!workbook.contains("definedName"), "{workbook}");
    }

    #[test]
    fn page_setup_that_cant_be_is_refused_whole() {
        let mut view = SheetsView::blank(Kind::Sheets);
        let before = view.page_setup(0);
        for wrong in [
            r#"{"area":"A1:","landscape":true}"#,
            r#"{"titleRows":"A:B","landscape":true}"#,
            r#"{"titleCols":"1:2"}"#,
            r#"{"titleCols":"XFE"}"#,
            r#"{"scale":5}"#,
            r#"{"paper":999}"#,
            r#"{"margins":{"left":-1}}"#,
        ] {
            assert!(view.set_page_setup(0, &patch(wrong)).is_err(), "{wrong}");
        }
        assert!(view
            .set_page_setup(0, &PagePatch { texts: [("oddHeader".to_string(), "x".repeat(256))].into(), ..Default::default() })
            .is_err());
        assert_eq!((view.page_setup(0), view.can_undo()), (before, false));
        assert!(SheetsView::blank(Kind::Csv).set_page_setup(0, &patch(r#"{"scale":50}"#)).is_err());
    }

    #[test]
    fn what_prints_follows_its_sheet_and_rows() {
        let mut view = SheetsView::blank(Kind::Sheets);
        view.add_sheet();
        view.set_page_setup(1, &patch(r#"{"area":"A5:B9","titleRows":"1"}"#)).unwrap();
        view.set_page_setup(0, &patch(r#"{"area":"C1:C2"}"#)).unwrap();
        view.rename_sheet(1, "It's new");
        view.shift_rows(1, 0, 2);
        view.move_sheet(1, 0);
        let mut again = SheetsView::open(&view.save().unwrap(), "b.xlsx").unwrap();
        for v in [&view, &again] {
            assert_eq!((v.page_setup(0).area, v.page_setup(0).title_rows), ("A7:B11".to_string(), Some([2, 3])));
            assert_eq!(v.page_setup(1).area, "C1:C2");
        }
        // One sheet's stays its own when another is given one, or its name is only written another way.
        again.set_page_setup(1, &patch(r#"{"area":"D1"}"#)).unwrap();
        again.rename_sheet(0, "IT'S NEW");
        assert_eq!([again.page_setup(0).area, again.page_setup(1).area], ["A7:B11", "D1"]);
        again.undo();
        // One whose cells are gone is still that sheet's, and gives way to a new one.
        again.shift_rows(0, 0, -20);
        assert_eq!((again.page_setup(0).area, again.page_setup(0).title_rows), (String::new(), None));
        again.set_page_setup(0, &patch(r#"{"area":"B:C, 4:5, A2"}"#)).unwrap();
        let reopened = SheetsView::open(&again.save().unwrap(), "b.xlsx").unwrap();
        assert_eq!(reopened.page_setup(0).area, "B:C, 4:5, A2");
        // A file's own names are changed where they are, not added again.
        again.set_page_setup(0, &patch(r#"{"area":"A1"}"#)).unwrap();
        let (_, workbook) = saved(&mut again);
        assert_eq!(workbook.matches("Print_Area").count(), 2, "{workbook}");
        assert!(workbook.contains(r#"localSheetId="0">'It''s new'!$A$1:$A$1<"#), "{workbook}");
    }

    #[test]
    fn a_new_sheet_doesnt_print_as_a_deleted_one_did() {
        let mut view = SheetsView::blank(Kind::Sheets);
        view.add_sheet();
        view.set_page_setup(1, &patch(r#"{"area":"A1:B2"}"#)).unwrap();
        view.delete_sheet(1);
        view.add_sheet();
        assert_eq!(view.page_setup(1).area, "");
        view.rename_sheet(1, "Sheet2");
        assert_eq!((view.sheets()[1].name.as_str(), view.page_setup(1).area.as_str()), ("Sheet2", ""));
        assert!(!saved(&mut view).1.contains("Print_Area"));
        for _ in 0..3 {
            view.undo();
        }
        assert_eq!(view.page_setup(1).area, "A1:B2", "undoing the deletion brings it back");
    }

    #[test]
    fn page_order_alone_leaves_the_size_to_writan() {
        let mut view = SheetsView::blank(Kind::Sheets);
        view.set_page_setup(0, &patch(r#"{"overThenDown":true,"firstPage":3}"#)).unwrap();
        let setup = view.page_setup(0);
        assert_eq!((setup.own, setup.paper, setup.over_then_down, setup.first_page), (false, None, true, Some(3)));
        view.set_page_setup(0, &patch(r#"{"paper":9}"#)).unwrap();
        assert!(view.page_setup(0).own);
        let mut view = with_markup(r#"<pageSetup scale="80"/>"#);
        view.set_page_setup(0, &patch(r#"{"scale":100}"#)).unwrap();
        assert!(view.page_setup(0).own, "100% is a size too");
    }

    #[test]
    fn a_break_excel_made_becomes_someones() {
        let mut view = with_markup(r#"<rowBreaks count="1"><brk id="40" max="16383"/></rowBreaks>"#);
        view.set_page_setup(0, &patch(r#"{"rowBreaks":[[40,true]]}"#)).unwrap();
        assert_eq!(view.page_setup(0).row_breaks, [40]);
    }

    #[test]
    fn page_breaks_move_with_their_rows() {
        let mut view = with_markup(
            r#"<rowBreaks count="2" manualBreakCount="2"><brk id="10" max="16383" man="1"/><brk id="20" max="16383" man="1"/></rowBreaks><colBreaks count="1" manualBreakCount="1"><brk id="4" max="1048575" man="1"/></colBreaks>"#,
        );
        let rows = |view: &SheetsView| view.page_setup(0).row_breaks;
        view.shift_rows(0, 15, 3);
        assert_eq!(rows(&view), [10, 23]);
        view.shift_rows(0, 5, -8);
        assert_eq!(rows(&view), [5, 15], "a break before a deleted row stays between the rows around it");
        view.undo();
        view.undo();
        assert_eq!(rows(&view), [10, 20]);
        view.shift_cols(0, 0, 2);
        assert_eq!((view.page_setup(0).col_breaks, rows(&view)), (vec![6], vec![10, 20]));
        view.shift_cols(0, 0, -6);
        assert!(view.page_setup(0).col_breaks.is_empty(), "a break before the first column is none");
    }

    /// A picture's smallest bytes that say what it is.
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0";

    fn pkg_of(bytes: &[u8]) -> office_core::opc::Package {
        office_core::opc::Package::read(bytes).unwrap()
    }

    fn put(view: &mut SheetsView, place: &str, picture: Option<HeaderPicture>) {
        let texts = [("oddHeader".to_string(), if picture.is_some() { "&L&G &A".to_string() } else { "&L&A".into() })].into();
        view.set_page_setup(0, &PagePatch { texts, pictures: [(place.to_string(), picture)].into(), ..Default::default() }).unwrap();
    }

    #[test]
    fn header_pictures_go_through_the_file_and_undo() {
        let mut view = SheetsView::blank(Kind::Sheets);
        view.set_input(0, office_core::model::CellRef::new(0, 0), "x");
        let bare = view.save().unwrap();
        let media = view.add_header_picture("image/png", PNG);
        let logo = HeaderPicture { media: media.clone(), width: 90.0, height: 30.5 };
        put(&mut view, "LH", Some(logo.clone()));
        let list = |v: &SheetsView| v.sheets()[0].origin.get().unwrap().child(ns::X, header_pictures::LIST).unwrap().to_xml_string();
        let bytes = view.save().unwrap();
        let mut again = SheetsView::open(&bytes, "b.xlsx").unwrap();
        assert_eq!(again.page_setup(0).texts.pictures, [("LH".to_string(), logo.clone())].into());
        assert_eq!(&*again.media(&media).unwrap().0, PNG);
        assert_eq!(list(&view), list(&again));
        // It's drawn where it says, and one no one touched is written as it was.
        let mut paint = again.header_items(
            &mut office_engine::measure::FixedMeasurer::default(),
            0,
            HeaderPlace { of: HeaderOf::Usual, footer: false },
            &fields(),
            600.0,
        );
        let Some(Item::Group { items, .. }) = paint.items.pop() else { panic!("a section") };
        assert!(matches!(&items[0], Item::Image { w, media: m, .. } if *w == 120.0 && *m == media));
        // Draft quality leaves it out, and the room it takes.
        let height = paint.height;
        again.set_page_setup(0, &patch(r#"{"draft":true}"#)).unwrap();
        let place = HeaderPlace { of: HeaderOf::Usual, footer: false };
        assert!(
            again.header_items(&mut office_engine::measure::FixedMeasurer::default(), 0, place, &fields(), 600.0).height < height - 30.0
        );
        again.undo();
        let vml = |b: &[u8]| pkg_of(b).part("xl/drawings/vmlDrawing1.vml").map(<[u8]>::to_vec).ok();
        again.set_input(0, office_core::model::CellRef::new(1, 0), "y");
        assert_eq!(vml(&again.save().unwrap()), vml(&bytes));
        // Larger, and in a second place: the picture is in the file once.
        put(&mut again, "LH", Some(HeaderPicture { width: 180.0, ..logo.clone() }));
        put(&mut again, "CF", Some(logo));
        let both = again.save().unwrap();
        let pictures = SheetsView::open(&both, "b.xlsx").unwrap().page_setup(0).texts.pictures;
        assert_eq!((pictures["LH"].width, pictures.len()), (180.0, 2));
        assert_eq!(pkg_of(&both).part_names().filter(|p| p.starts_with("xl/media/")).count(), 1);
        put(&mut again, "LH", None);
        put(&mut again, "CF", None);
        let none = pkg_of(&again.save().unwrap());
        assert!(!none.part_names().any(|p| p.contains("vmlDrawing") || p.contains("media")), "{:?}", none.part_names().collect::<Vec<_>>());
        assert!(!String::from_utf8(none.part("xl/worksheets/sheet1.xml").unwrap().to_vec()).unwrap().contains("legacyDrawingHF"));
        view.undo();
        assert_eq!(view.save().unwrap().len(), bare.len());
    }

    /// Changes made after a save are still there after a crash, which goes on from the saved file.
    #[test]
    fn a_crash_after_saving_keeps_what_came_next() {
        use crate::view::CommentOp;
        use office_core::model::CellRef;
        let mut view = SheetsView::blank(Kind::Sheets);
        view.set_input(0, CellRef::new(40, 6), "5");
        view.set_column_width(0, 2, Some(150.0));
        let media = view.add_header_picture("image/png", PNG);
        put(&mut view, "LH", Some(HeaderPicture { media, width: 90.0, height: 30.55 }));
        let id = "{00000000-0000-0000-0000-000000000001}".to_string();
        let date = "2026-12-27T09:00:00.00Z".to_string();
        view.comment(0, &CommentOp::Add { row: 2, col: 1, note: true, id, author: "Cy".into(), date, text: "note".into() }).unwrap();
        view.add_chart(0, Range { start: CellRef::new(40, 6), end: CellRef::new(40, 6) }, office_core::model::ChartKind::Column);
        for round in 0..2u32 {
            let mut crashed = SheetsView::open(&view.save().unwrap(), "b.xlsx").unwrap();
            view.recovery_start();
            view.set_page_setup(0, &patch(&format!(r#"{{"margins":{{"left":{}}}}}"#, round + 2))).unwrap();
            view.set_column_width(0, 3, Some(90.0 + f64::from(round) * 20.0));
            view.hide_lines(0, true, 5 + round * 9..=6 + round * 9, true).unwrap();
            let office_engine::collab::JournalTake::Delta(log) = view.recovery_take() else { panic!("a log") };
            assert!(crashed.recovery_apply(&log));
            assert_eq!(crashed.page_setup(0), view.page_setup(0));
            let mut again = SheetsView::open(&crashed.save().unwrap(), "b.xlsx").unwrap();
            assert_eq!((again.page_setup(0), again.comments(0).len(), again.charts(0).len()), (view.page_setup(0), 1, 1));
            let parts = |bytes: &[u8]| pkg_of(bytes).part_names().map(str::to_string).collect::<Vec<_>>();
            assert_eq!(parts(&crashed.save().unwrap()), parts(&view.save().unwrap()));
            // Then without the picture.
            put(&mut view, "LH", None);
        }
    }
}
