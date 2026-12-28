//! Sections (`w:sectPr`): page size and orientation, margins, columns, and which headers and
//! footers a stretch of the document uses. A document's last section's properties end its body;
//! each earlier section's end a paragraph.

use office_core::formats::docx::val;
use office_core::units::Emu;
use office_core::xml::{ns, Element, Node};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Section {
    pub page_width: Emu,
    pub page_height: Emu,
    pub landscape: bool,
    pub margin_top: Emu,
    pub margin_right: Emu,
    pub margin_bottom: Emu,
    pub margin_left: Emu,
    /// From the page's edge to the header and the footer.
    pub header: Emu,
    pub footer: Emu,
    /// How many columns of text (`w:cols`).
    pub columns: u32,
    /// The space between columns of equal width.
    #[serde(default = "column_space")]
    pub column_space: Emu,
    /// Each column's width and the space after it, when the file sets them one by one
    /// (`w:equalWidth="0"`); empty for columns of equal width.
    #[serde(default)]
    pub column_widths: Vec<(Emu, Emu)>,
    /// A line between the columns (`w:sep`).
    #[serde(default)]
    pub column_line: bool,
    /// Its columns go from right to left (`w:bidi`).
    #[serde(default)]
    pub rtl: bool,
    /// Its footnotes go across the page in this many columns (`w15:footnoteColumns`), whatever its text
    /// does; 0 for each under its column of text.
    #[serde(default)]
    pub note_columns: u32,
    /// A different header and footer on the section's first page.
    pub title_page: bool,
    /// How the section starts: `nextPage`, `continuous`, `evenPage`, `oddPage`, `nextColumn`.
    pub start: String,
    /// The section's headers and footers: (`default`, `first` or `even`; the relationship id).
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub footers: Vec<(String, String)>,
    /// The lines around its pages (`w:pgBorders`), as the file has them.
    #[serde(skip)]
    pub page_borders: Option<Box<Element>>,
    /// Numbers beside its lines (`w:lnNumType`).
    #[serde(skip)]
    pub line_numbers: Option<LineNumbers>,
    /// How far apart the lines of the section's grid are, for text to sit on (`w:docGrid`, in
    /// Chinese, Japanese and Korean documents).
    #[serde(default)]
    pub line_pitch: Option<Emu>,
    /// The number the section's first page has, when it doesn't go on from the page before.
    #[serde(default)]
    pub page_start: Option<u32>,
    /// How its page numbers are written: Word's name for the format.
    #[serde(default)]
    pub page_format: Option<String>,
    /// The heading level whose number, the chapter's, goes in front of them (`w:chapStyle`), and
    /// what goes between the two.
    #[serde(default)]
    pub page_chapter: Option<(u8, char)>,
}

impl Default for Section {
    /// A4 with Word's one-inch margins.
    fn default() -> Section {
        let inch = Emu::from_inches(1.0);
        Section {
            page_width: Emu::from_twips(11_906),
            page_height: Emu::from_twips(16_838),
            landscape: false,
            margin_top: inch,
            margin_right: inch,
            margin_bottom: inch,
            margin_left: inch,
            header: Emu::from_twips(708),
            footer: Emu::from_twips(708),
            columns: 1,
            column_space: column_space(),
            column_widths: Vec::new(),
            column_line: false,
            rtl: false,
            note_columns: 0,
            title_page: false,
            start: "nextPage".into(),
            headers: Vec::new(),
            footers: Vec::new(),
            page_borders: None,
            line_numbers: None,
            line_pitch: None,
            page_start: None,
            page_format: None,
            page_chapter: None,
        }
    }
}

/// A change to pages' size, direction and margins, in twips. What's not in it stays.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PagePatch {
    pub width_twips: Option<i64>,
    pub height_twips: Option<i64>,
    pub landscape: Option<bool>,
    pub top: Option<i64>,
    pub bottom: Option<i64>,
    pub left: Option<i64>,
    pub right: Option<i64>,
}

impl PagePatch {
    pub(crate) fn apply(&self, s: &mut Section) {
        let room = s.text_width().0;
        s.set_paper(self.width_twips.map(Emu::from_twips), self.height_twips.map(Emu::from_twips), self.landscape);
        let sides = [
            (&mut s.margin_top, self.top),
            (&mut s.margin_bottom, self.bottom),
            (&mut s.margin_left, self.left),
            (&mut s.margin_right, self.right),
        ];
        for (margin, to) in sides {
            *margin = to.map_or(*margin, Emu::from_twips);
        }
        // Columns with widths of their own fill the page as they did.
        let now = s.text_width().0;
        if now != room && now > 0 && room > 0 {
            let scaled = |v: Emu| Emu::from_twips((v.twips() as f64 * now as f64 / room as f64).round() as i64);
            s.column_widths.iter_mut().for_each(|(w, space)| (*w, *space) = (scaled(*w), scaled(*space)));
        }
    }
}

/// The order of a section's properties.
pub(crate) const ORDER: &[&[&str]] = &[
    &["headerReference", "footerReference"],
    &["footnotePr"],
    &["endnotePr"],
    &["type"],
    &["pgSz"],
    &["pgMar"],
    &["paperSrc"],
    &["pgBorders"],
    &["lnNumType"],
    &["pgNumType"],
    &["cols"],
    &["formProt"],
    &["vAlign"],
    &["noEndnote"],
    &["titlePg"],
    &["textDirection"],
    &["bidi"],
    &["rtlGutter"],
    &["docGrid"],
    &["printerSettings"],
    &["sectPrChange"],
];

const W15: &str = "http://schemas.microsoft.com/office/word/2012/wordml";

/// What a property goes by: its name, and for a header or footer which pages it's for.
pub(crate) fn slot(e: &Element) -> (&str, &str) {
    let kind = if e.local.ends_with("Reference") { e.attr_ns(ns::W, "type").unwrap_or("default") } else { "" };
    (&e.local, kind)
}

pub(crate) fn find<'a>(sect: &'a Element, key: (&str, &str)) -> Option<&'a Element> {
    sect.elements().find(|e| slot(e) == key)
}

/// Puts a property in its place, or with `None` takes it out. Every header and footer has the same place, so those go
/// beside the others.
pub(crate) fn put(sect: &mut Element, key: (&str, &str), el: Option<Element>) {
    let at = sect.children.iter().position(|n| matches!(n, Node::Element(e) if slot(e) == key));
    match (at, el) {
        (Some(i), Some(el)) => sect.children[i] = Node::Element(el),
        (Some(i), None) => drop(sect.children.remove(i)),
        (None, Some(el)) if key.0.ends_with("Reference") => {
            let after = sect.children.iter().rposition(|n| matches!(n, Node::Element(e) if e.local.ends_with("Reference")));
            sect.children.insert(after.map_or(0, |i| i + 1), Node::Element(el));
        }
        (None, Some(el)) => sect.place(el, ORDER),
        (None, None) => {}
    }
}

/// A section's properties `now` with the change from `from` to `to` made to them. A property that someone else changed
/// since stays as they have it: `None` when that leaves nothing of the change.
pub(crate) fn merge(now: &Element, from: &Element, to: &Element) -> Option<Element> {
    let mut out = now.clone();
    let new = to.elements().map(slot).filter(|key| find(from, *key).is_none());
    let keys: Vec<(&str, &str)> = from.elements().map(slot).chain(new).collect();
    let (mut changed, mut made) = (false, false);
    let same = |a: Option<&Element>, b: Option<&Element>| match (a, b) {
        (Some(a), Some(b)) => a.same_content(b),
        (a, b) => a.is_none() && b.is_none(),
    };
    for key in keys {
        let (was, is) = (find(from, key), find(to, key));
        if same(was, is) {
            continue;
        }
        changed = true;
        let here = find(now, key);
        if same(here, was) || same(here, is) {
            put(&mut out, key, is.cloned());
            made = true;
        }
    }
    (made || !changed).then_some(out)
}

/// Gives a section what the one before it said for it, when the break between them goes: the headers and footers it
/// showed, and as it starts where that one did, how that starts and at which page number.
pub(crate) fn take_over(next: &mut Element, gone: &Element) {
    for r in gone.elements().filter(|e| e.local.ends_with("Reference")) {
        if find(next, slot(r)).is_none() {
            put(next, slot(r), Some(r.clone()));
        }
    }
    // So does what a tracked change to it goes back to, or one to the section that's gone.
    let mut before = gone.clone();
    with_old(&mut before.clone(), |old| before = old.clone());
    let changed = |sect: &Element| sect.elements().find(|e| e.local.ends_with("sectPrChange")).cloned();
    if let (None, Some(mut change)) = (changed(next), changed(gone)) {
        if let Some(old) = change.child_mut(ns::W, "sectPr") {
            *old = next.clone();
            old.children.retain(|n| !matches!(n, Node::Element(e) if e.local.ends_with("Reference")));
        }
        next.push(change);
    }
    with_old(next, |old| start_as(old, &before));
    start_as(next, gone);
}

/// Changes what a tracked change to a section's settings goes back to, if there's one.
pub(crate) fn with_old(sect: &mut Element, f: impl FnOnce(&mut Element)) {
    // (By the end of its name, which it has while another change is accepted or rejected.)
    if let Some(old) = sect.elements_mut().find(|e| e.local.ends_with("sectPrChange")).and_then(|c| c.child_mut(ns::W, "sectPr")) {
        f(old);
    }
}

fn start_as(next: &mut Element, gone: &Element) {
    put(next, ("type", ""), gone.child(ns::W, "type").cloned());
    let first = gone.child(ns::W, "pgNumType").and_then(|n| n.attr_ns(ns::W, "start"));
    if let Some(first) = first {
        let mut numbers = next.child(ns::W, "pgNumType").cloned().unwrap_or_else(|| Element::new(ns::W, "pgNumType"));
        if numbers.attr_ns(ns::W, "start").is_none() {
            numbers.set_attr(ns::W, "start", first);
            put(next, ("pgNumType", ""), Some(numbers));
        }
    }
}

/// Word's space between columns when the file doesn't say: half an inch.
fn column_space() -> Emu {
    Emu::from_twips(720)
}

/// The most columns laid out; Word allows 45, at a width no text fits in.
const MAX_COLUMNS: usize = 16;

/// Where line numbers start again from their first number.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LineRestart {
    Page,
    Section,
    /// They go on through the document.
    Never,
}

/// Numbers beside a section's lines (`w:lnNumType`).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct LineNumbers {
    /// Only multiples of this are shown.
    pub count_by: u32,
    /// The first line's number.
    pub first: u32,
    /// From the text to the numbers; `None` for Word's automatic distance.
    pub distance: Option<Emu>,
    pub restart: LineRestart,
}

impl LineNumbers {
    fn parse(el: &Element) -> Option<LineNumbers> {
        let num = |k: &str| el.attr_ns(ns::W, k).and_then(|v| v.parse::<i64>().ok());
        let count_by = num("countBy").unwrap_or(1);
        if count_by < 1 {
            return None;
        }
        Some(LineNumbers {
            count_by: count_by.min(100) as u32,
            // Word writes one less than the number the numbering starts at.
            first: num("start").unwrap_or(0).clamp(0, 32766) as u32 + 1,
            distance: el.attr_ns(ns::W, "distance").and_then(|v| Emu::parse(v, Emu::PER_TWIP)).filter(|d| d.0 > 0),
            restart: match el.attr_ns(ns::W, "restart") {
                Some("newSection") => LineRestart::Section,
                Some("continuous") => LineRestart::Never,
                _ => LineRestart::Page,
            },
        })
    }
}

impl Section {
    /// Whether its page numbers are worked out here as Word has them. Ones with the chapter's
    /// number in front, or in a format not known here, aren't.
    pub fn pages_followed(&self) -> bool {
        self.page_chapter.is_none() && self.page_format.as_deref().is_none_or(|f| crate::numbering::FORMATS.contains(&f))
    }

    pub fn parse(sect: &Element) -> Section {
        let d = Section::default();
        let twips = |el: Option<&Element>, k: &str, or: Emu| {
            el.and_then(|e| e.attr_ns(ns::W, k)).and_then(|v| Emu::parse(v, Emu::PER_TWIP)).unwrap_or(or)
        };
        let size = sect.child(ns::W, "pgSz");
        let mar = sect.child(ns::W, "pgMar");
        let refs = |local: &str| {
            sect.children_named(ns::W, local)
                .filter_map(|r| Some((r.attr_ns(ns::W, "type").unwrap_or("default").to_string(), r.attr_ns(ns::R, "id")?.to_string())))
                .collect()
        };
        let numbers = |k: &str| sect.child(ns::W, "pgNumType").and_then(|n| n.attr_ns(ns::W, k));
        let cols = sect.child(ns::W, "cols");
        let on = |k: &str| cols.and_then(|c| c.attr_ns(ns::W, k)).map(|v| !matches!(v, "0" | "false" | "off"));
        // Widths set one by one count unless the file says the columns are equal.
        let column_widths: Vec<(Emu, Emu)> = if on("equalWidth") == Some(true) {
            Vec::new()
        } else {
            cols.map(|c| {
                c.children_named(ns::W, "col").map(|col| (twips(Some(col), "w", Emu(0)), twips(Some(col), "space", Emu(0)))).collect()
            })
            .unwrap_or_default()
        };
        let num = cols.and_then(|c| c.attr_ns(ns::W, "num")).and_then(|n| n.parse().ok());
        Section {
            page_width: twips(size, "w", d.page_width),
            page_height: twips(size, "h", d.page_height),
            landscape: size.and_then(|s| s.attr_ns(ns::W, "orient")) == Some("landscape"),
            margin_top: twips(mar, "top", d.margin_top),
            margin_right: twips(mar, "right", d.margin_right),
            margin_bottom: twips(mar, "bottom", d.margin_bottom),
            margin_left: twips(mar, "left", d.margin_left),
            header: twips(mar, "header", d.header),
            footer: twips(mar, "footer", d.footer),
            columns: num.or_else(|| (column_widths.len() > 1).then_some(column_widths.len() as u32)).unwrap_or(1),
            column_space: twips(cols, "space", d.column_space),
            column_widths,
            column_line: on("sep").unwrap_or(false),
            rtl: office_core::formats::docx::toggle(sect, "bidi").unwrap_or(false),
            note_columns: sect.child(W15, "footnoteColumns").and_then(|c| c.attr_ns(W15, "val")).and_then(|n| n.parse().ok()).unwrap_or(0),
            title_page: office_core::formats::docx::toggle(sect, "titlePg").unwrap_or(false),
            start: sect.child(ns::W, "type").and_then(val).unwrap_or("nextPage").to_string(),
            headers: refs("headerReference"),
            footers: refs("footerReference"),
            page_borders: sect.child(ns::W, "pgBorders").filter(|b| b.elements().next().is_some()).map(|b| Box::new(b.clone())),
            line_numbers: sect.child(ns::W, "lnNumType").and_then(LineNumbers::parse),
            line_pitch: sect
                .child(ns::W, "docGrid")
                .filter(|g| g.attr_ns(ns::W, "type").is_some_and(|t| t != "default"))
                .map(|g| twips(Some(g), "linePitch", Emu(0)))
                .filter(|pitch| pitch.0 > 0),
            page_start: numbers("start").and_then(|n| n.parse().ok()),
            page_format: numbers("fmt").map(str::to_string),
            page_chapter: numbers("chapStyle").and_then(|level| level.parse().ok()).map(|level| {
                let between = match numbers("chapSep") {
                    Some("period") => '.',
                    Some("colon") => ':',
                    Some("emDash") => '—',
                    Some("enDash") => '–',
                    _ => '-',
                };
                (level, between)
            }),
        }
    }

    /// Writes the page setup into `sect`, changing only what differs from what it says. Header
    /// and footer references are left as they are.
    pub fn patch(&self, sect: &mut Element) {
        let old = Section::parse(sect);
        if self == &old {
            return;
        }
        let set = |el: &mut Element, k: &str, v: Emu| el.set_attr(ns::W, k, v.twips().to_string());
        if (self.page_width, self.page_height, self.landscape) != (old.page_width, old.page_height, old.landscape) {
            let mut size = sect.child(ns::W, "pgSz").cloned().unwrap_or_else(|| Element::new(ns::W, "pgSz"));
            set(&mut size, "w", self.page_width);
            set(&mut size, "h", self.page_height);
            if self.landscape {
                size.set_attr(ns::W, "orient", "landscape");
            } else {
                size.remove_attr(ns::W, "orient");
            }
            sect.place(size, ORDER);
        }
        let margins = [self.margin_top, self.margin_right, self.margin_bottom, self.margin_left, self.header, self.footer];
        let before = [old.margin_top, old.margin_right, old.margin_bottom, old.margin_left, old.header, old.footer];
        if margins != before {
            let mut mar =
                sect.child(ns::W, "pgMar").cloned().unwrap_or_else(|| Element::new(ns::W, "pgMar").with_attr(ns::W, "gutter", "0"));
            for (k, v) in ["top", "right", "bottom", "left", "header", "footer"].iter().zip(margins) {
                set(&mut mar, k, v);
            }
            sect.place(mar, ORDER);
        }
        let columns = |s: &Section| (s.columns, s.column_space, s.column_widths.clone(), s.column_line);
        if columns(self) != columns(&old) {
            let mut cols =
                sect.child(ns::W, "cols").cloned().unwrap_or_else(|| Element::new(ns::W, "cols").with_attr(ns::W, "space", "708"));
            if self.columns > 1 {
                cols.set_attr(ns::W, "num", self.columns.to_string());
            } else {
                cols.remove_attr(ns::W, "num");
            }
            if self.column_space != old.column_space {
                set(&mut cols, "space", self.column_space);
            }
            if self.column_line != old.column_line {
                cols.remove_attr(ns::W, "sep");
                if self.column_line {
                    cols.set_attr(ns::W, "sep", "1");
                }
            }
            // A new number of columns makes them equal again, as choosing one in Word does.
            let own = !self.column_widths.is_empty() && self.column_widths.len() == self.columns as usize;
            if !own || self.column_widths != old.column_widths {
                cols.remove_attr(ns::W, "equalWidth");
                cols.clear(ns::W, &["col"]);
            }
            if own && self.column_widths != old.column_widths {
                cols.set_attr(ns::W, "equalWidth", "0");
                for (i, (w, space)) in self.column_widths.iter().enumerate() {
                    let mut col = Element::new(ns::W, "col");
                    set(&mut col, "w", *w);
                    if i + 1 < self.column_widths.len() {
                        set(&mut col, "space", *space);
                    }
                    cols.push(col);
                }
            }
            sect.place(cols, ORDER);
        }
        if self.title_page != old.title_page {
            sect.clear(ns::W, &["titlePg"]);
            if self.title_page {
                sect.place(Element::new(ns::W, "titlePg"), ORDER);
            }
        }
        if self.start != old.start {
            sect.clear(ns::W, &["type"]);
            if self.start != "nextPage" {
                sect.place(Element::new(ns::W, "type").with_attr(ns::W, "val", &self.start), ORDER);
            }
        }
    }

    /// Whether the page is wider than it is tall, or says it's landscape.
    pub fn is_landscape(&self) -> bool {
        self.landscape || self.page_width > self.page_height
    }

    /// Changes the paper, the orientation, or both. A paper's two sides go across or down as the
    /// section's orientation says, so one paper fits portrait and landscape sections alike.
    pub fn set_paper(&mut self, width: Option<Emu>, height: Option<Emu>, landscape: Option<bool>) {
        if width.is_none() && height.is_none() && landscape.is_none() {
            return;
        }
        let (w, h) = (width.unwrap_or(self.page_width), height.unwrap_or(self.page_height));
        let (short, long) = (w.min(h), w.max(h));
        let wide = landscape.unwrap_or_else(|| self.is_landscape());
        (self.page_width, self.page_height) = if wide { (long, short) } else { (short, long) };
        self.landscape = wide;
    }

    /// The width text has between the margins.
    pub fn text_width(&self) -> Emu {
        Emu(self.page_width.0 - self.margin_left.0 - self.margin_right.0)
    }

    /// Each column of text: its left edge from the left margin, and its width. The first is at the
    /// right when they go from right to left.
    pub fn column_boxes(&self) -> Vec<(Emu, Emu)> {
        let mut boxes = self.columns_across();
        if self.rtl {
            let text = self.text_width().0.max(0);
            boxes.iter_mut().for_each(|b| b.0 = Emu(text - b.0 .0 - b.1 .0));
        }
        boxes
    }

    /// Its footnotes' columns when they go across the page, as [`Self::column_boxes`] has them.
    pub fn note_boxes(&self) -> Vec<(Emu, Emu)> {
        let n = self.note_columns;
        if n == 0 {
            Vec::new()
        } else {
            Section { columns: n, column_widths: Vec::new(), ..self.clone() }.column_boxes()
        }
    }

    /// The columns from left to right. One column across the text when the section has one, or when its
    /// columns wouldn't fit.
    fn columns_across(&self) -> Vec<(Emu, Emu)> {
        let text = self.text_width().0.max(0);
        let whole = vec![(Emu(0), Emu(text))];
        if !self.column_widths.is_empty() {
            if self.column_widths.len() < 2 {
                return whole;
            }
            let cols = &self.column_widths[..self.column_widths.len().min(MAX_COLUMNS)];
            let last = cols.len() - 1;
            let total: i64 = cols.iter().enumerate().map(|(i, (w, space))| w.0.max(0) + if i < last { space.0.max(0) } else { 0 }).sum();
            if total <= 0 || cols.iter().any(|(w, _)| w.0 <= 0) {
                return whole;
            }
            // Widths that add up to more than the text has are scaled down to fit.
            let scale = if total > text { text as f64 / total as f64 } else { 1.0 };
            let mut x = 0.0_f64;
            return cols
                .iter()
                .map(|(w, space)| {
                    let at = (Emu(x.round() as i64), Emu((w.0 as f64 * scale).round() as i64));
                    x += (w.0 + space.0.max(0)) as f64 * scale;
                    at
                })
                .collect();
        }
        let n = (self.columns as usize).clamp(1, MAX_COLUMNS);
        let space = self.column_space.0.max(0);
        let w = (text - space * (n as i64 - 1)) / n as i64;
        if n == 1 || w <= 0 {
            return whole;
        }
        (0..n as i64).map(|i| (Emu(i * (w + space)), Emu(w))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use office_core::xml::parse_element;

    #[test]
    fn reads_and_patches_page_setup() {
        let mut sect = parse_element(&format!(
            r#"<w:sectPr xmlns:w="{}" xmlns:r="{}"><w:headerReference w:type="default" r:id="rId8"/><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/><w:cols w:space="720"/><w:docGrid w:linePitch="360"/></w:sectPr>"#,
            ns::W,
            ns::R
        ))
        .unwrap();
        let s = Section::parse(&sect);
        assert_eq!(s.page_width, Emu::from_inches(8.5), "US Letter");
        assert_eq!(s.headers, vec![("default".to_string(), "rId8".to_string())]);
        assert_eq!(s.text_width(), Emu::from_inches(6.5));
        let untouched = sect.clone();
        s.patch(&mut sect);
        assert_eq!(sect, untouched);

        let landscape =
            Section { page_width: s.page_height, page_height: s.page_width, landscape: true, columns: 2, title_page: true, ..s.clone() };
        landscape.patch(&mut sect);
        assert_eq!(Section::parse(&sect), landscape);
        let names: Vec<&str> = sect.elements().map(|e| e.local.as_str()).collect();
        assert_eq!(names, ["headerReference", "pgSz", "pgMar", "cols", "titlePg", "docGrid"]);

        // Columns as Word writes them: with a line between, and widths of their own.
        let twips = Emu::from_twips;
        let own =
            Section { column_line: true, column_widths: vec![(twips(2_640), twips(720)), (twips(6_000), Emu(0))], ..landscape.clone() };
        own.patch(&mut sect);
        assert_eq!(Section::parse(&sect), own);
        let cols = sect.child(ns::W, "cols").unwrap().to_xml_string();
        for part in
            [r#" w:num="2""#, r#" w:sep="1""#, r#" w:equalWidth="0""#, r#"><w:col w:w="2640" w:space="720"/><w:col w:w="6000"/></w:cols>"#]
        {
            assert!(cols.contains(part), "{cols}");
        }
        let one = Section { columns: 1, column_line: false, column_widths: Vec::new(), ..own.clone() };
        one.patch(&mut sect);
        assert_eq!(Section::parse(&sect), one);
    }

    #[test]
    fn paper_keeps_each_sections_orientation() {
        let letter = (Some(Emu::from_twips(12_240)), Some(Emu::from_twips(15_840)));
        let a5 = (Some(Emu::from_twips(8_391)), Some(Emu::from_twips(11_906)));
        let portrait = Section { page_width: letter.0.unwrap(), page_height: letter.1.unwrap(), ..Section::default() };
        let mut wide = Section { page_width: letter.1.unwrap(), page_height: letter.0.unwrap(), landscape: true, ..Section::default() };
        let mut tall = portrait.clone();
        tall.set_paper(a5.0, a5.1, None);
        wide.set_paper(a5.0, a5.1, None);
        assert_eq!((tall.page_width.twips(), tall.page_height.twips(), tall.landscape), (8_391, 11_906, false));
        assert_eq!((wide.page_width.twips(), wide.page_height.twips(), wide.landscape), (11_906, 8_391, true));

        let mut same = portrait.clone();
        same.set_paper(None, None, Some(false));
        assert_eq!(same, portrait, "choosing the orientation a page has changes nothing");
        same.set_paper(None, None, Some(true));
        assert_eq!((same.page_width.twips(), same.page_height.twips(), same.landscape), (15_840, 12_240, true));
        same.set_paper(None, None, None);
        assert!(same.landscape);
    }
}
