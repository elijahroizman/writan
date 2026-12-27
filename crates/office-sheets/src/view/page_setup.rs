//! How a sheet goes on paper: its paper, margins, scale, page breaks and repeated rows and columns,
//! as Excel's Page Setup has them, and its headers and footers.
//!
//! Where a sheet's pages start and end is worked out in the page (`src/engine/sheets/pages.ts`), for
//! printing and PDFs alike.

use std::sync::Arc;

use office_core::drawing::Color;
use office_core::formats::xlsx::drawings::VML;
use office_core::formats::xlsx::props::{read_color, unescape};
use office_core::model::{Kind, Range, Sheet};
use office_core::units::parse_bool;
use office_core::xml::{ns, Element};
use office_engine::display::{self, Item, NoObjects, Sink};
use office_engine::flow::{BlockBox, FlowLayout, Keep, ParaBox};
use office_engine::measure::Measurer;
use office_engine::para::{self, Ctx, ParaSpec};
use office_engine::pos::Path;
use serde::{Deserialize, Serialize};

use super::print::parse_areas;
use super::{style_of, SheetsView};
use crate::{CellFormat, Font};

const VML_OFFICE: &str = "urn:schemas-microsoft-com:office:office";
const INCH: f64 = 72.0;
const MM: f64 = INCH / 25.4;
/// Left, right, top, bottom, header and footer, in inches, as Excel has them in a new sheet.
const MARGINS: [(&str, f64); 6] = [("left", 0.7), ("right", 0.7), ("top", 0.75), ("bottom", 0.75), ("header", 0.3), ("footer", 0.3)];

/// How a sheet goes on paper. Lengths are in points.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageSetup {
    /// Whether the sheet says what size its pages are drawn at. When it doesn't, all that matters is
    /// that it can be read.
    pub own: bool,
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
    /// The rows and columns repeated on each page, the end excluded.
    pub title_rows: Option<[u32; 2]>,
    pub title_cols: Option<[u32; 2]>,
    /// The rows and columns a page starts with because someone said so.
    pub row_breaks: Vec<u32>,
    pub col_breaks: Vec<u32>,
    pub texts: HeaderTexts,
}

/// Headers and footers, each a pair, in Excel's codes (`&LLeft&CPage &P`).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeaderTexts {
    pub usual: [String; 2],
    /// Those of the first page, and of even ones, where they have their own.
    pub first: Option<[String; 2]>,
    pub even: Option<[String; 2]>,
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
fn breaks(root: &Element, name: &str, max: u32) -> Vec<u32> {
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
        own_size: on("scaleWithDoc") == Some(false),
        own_margins: on("alignWithMargins") == Some(false),
    }
}

impl SheetsView {
    /// A sheet's name of Excel's own (`Print_Area`), as the parts of the sheet it stands for.
    pub(super) fn own_ranges(&self, sheet: usize, name: &str) -> Vec<Range> {
        let Some(s) = self.sheets().get(sheet) else { return Vec::new() };
        // By the sheet the area names: a name's own sheet number is where the sheet was when the file was opened.
        let named = crate::names(&self.doc)
            .iter()
            .filter(|n| n.name.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("_xlnm.")) && n.name[6..].eq_ignore_ascii_case(name));
        named.map(|n| parse_areas(&n.formula, &s.name)).find(|areas| !areas.is_empty()).unwrap_or_default()
    }

    /// How a sheet goes on paper.
    pub fn page_setup(&self, sheet: usize) -> PageSetup {
        let empty = Element::new(ns::X, "worksheet");
        let root = self.sheets().get(sheet).and_then(|s: &Sheet| s.origin.get()).unwrap_or(&empty);
        let setup = root.child(ns::X, "pageSetup");
        let text = |k: &str| setup.and_then(|e| e.attr(k));
        let n = |k: &str| text(k).and_then(|v| v.parse::<i64>().ok());
        let fits =
            root.child(ns::X, "sheetPr").and_then(|p| p.child(ns::X, "pageSetUpPr")).and_then(|p| p.attr("fitToPage")).and_then(parse_bool)
                == Some(true);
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
        let titles = self.own_ranges(sheet, "Print_Titles");
        // All of the columns of some rows, or the other way round.
        let rows = titles.iter().find(|r| r.start.col == 0 && r.end.col + 1 >= crate::MAX_COLS);
        let cols = titles.iter().find(|r| r.start.row == 0 && r.end.row + 1 >= crate::MAX_ROWS);
        let row_breaks = breaks(root, "rowBreaks", crate::MAX_ROWS);
        let col_breaks = breaks(root, "colBreaks", crate::MAX_COLS);
        PageSetup {
            own: setup.is_some() || fits || !col_breaks.is_empty(),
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
            title_rows: rows.map(|r| [r.start.row, r.end.row + 1]),
            title_cols: cols.map(|r| [r.start.col, r.end.col + 1]),
            row_breaks,
            col_breaks,
            texts: texts(root),
        }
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
        let texts = self.page_setup(sheet).texts;
        let pair = match which.of {
            HeaderOf::First => texts.first,
            HeaderOf::Even => texts.even,
            HeaderOf::Usual => None,
        };
        let text = &pair.unwrap_or(texts.usual)[usize::from(which.footer)];
        let normal = crate::excel(&self.doc).and_then(|x| x.styles.normal_font()).cloned().unwrap_or_default();
        let pieces = read_codes(text, &normal, fields);
        let pictures = if pieces.iter().flatten().any(|p| p.picture) { self.header_pictures(sheet) } else { Vec::new() };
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

    /// The style of the workbook's normal text.
    pub fn normal_style(&mut self) -> u32 {
        let font = crate::excel(&self.doc).and_then(|x| x.styles.normal_font()).cloned().unwrap_or_default();
        self.style_of(&CellFormat { font, ..CellFormat::default() }).0
    }

    /// The pictures in a sheet's headers and footers, by the place each is in (`CH` for the header's
    /// middle), with their sizes in pixels.
    fn header_pictures(&self, sheet: usize) -> Vec<(String, String, [f64; 2])> {
        let read = || {
            let s = self.sheets().get(sheet)?;
            let (pkg, part) = (self.doc.package.as_ref()?, s.part.as_ref()?);
            let id = s.origin.get()?.child(ns::X, "legacyDrawingHF")?.attr_ns(ns::R, "id")?;
            let (_, drawing) = pkg.related(part, "vmlDrawing").ok()?.into_iter().find(|(r, _)| r.id == id)?;
            let doc = pkg.xml(&drawing).ok()?;
            let images = pkg.related(&drawing, office_core::opc::rels::kind::IMAGE).ok()?;
            let shapes = doc.root.elements().filter(|e| e.is(VML, "shape")).filter_map(|shape| {
                let rel = shape.child(VML, "imagedata")?.attr_ns(VML_OFFICE, "relid")?;
                let media = images.iter().find(|(r, _)| r.id == rel)?.1.clone();
                let size = |k: &str| office_core::formats::xlsx::drawings::style_of(shape, k).and_then(length).map(|pt| pt * 96.0 / 72.0);
                Some((shape.attr("id")?.to_string(), media, [size("width")?, size("height")?]))
            });
            Some(shapes.collect())
        };
        read().unwrap_or_default()
    }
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
    use office_core::xml::{parse_element, Node};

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
}
