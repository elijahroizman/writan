//! The style sheet (`xl/styles.xml`): what each cell's style index means. A cell's `s` points
//! into `cellXfs`, and each of those names a number format, a font, a fill and a border, plus
//! its alignment and protection.
//!
//! Reading resolves an index into a [`CellFormat`]; [`StyleSheet::add`] finds or makes the
//! index for a format, adding only the fonts, fills, borders and formats that aren't there yet,
//! and leaving everything else in the part (cell styles, extensions) as it was.
//! [`StyleSheet::add_dxf`] does the same for the differential formats conditional formatting
//! applies.

use std::hash::{Hash, Hasher};
use std::sync::OnceLock;

use office_core::drawing::Color;
use office_core::formats::xlsx::{read_color, write_color};
use office_core::opc::{content_types::types, rels::kind, Package};
use office_core::units::parse_bool;
use office_core::xml::{ns, Element, Node, XmlDoc};
use office_engine::{FxBuildHasher, FxHashMap, FxHasher};
use serde::{Deserialize, Serialize};

use crate::numfmt::builtin;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Font {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// In points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
    /// `single`, `double`, `singleAccounting`, `doubleAccounting`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underline: Option<String>,
    #[serde(default)]
    pub strike: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    /// `superscript` or `subscript`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vert_align: Option<String>,
    /// `major` or `minor`: the theme's heading or body font, which Excel shows in place of `name`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheme: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fill {
    /// `none`, `solid`, `gray125`, `darkGrid`… `none` for a gradient.
    pub pattern: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fg: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bg: Option<Color>,
    /// A `gradientFill` element, as XML.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gradient: Option<String>,
}

impl Fill {
    pub fn is_none(&self) -> bool {
        self.gradient.is_none() && matches!(self.pattern.as_str(), "none" | "")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BorderSide {
    /// `thin`, `medium`, `thick`, `dashed`, `double`… `None` is no line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Border {
    #[serde(default)]
    pub left: BorderSide,
    #[serde(default)]
    pub right: BorderSide,
    #[serde(default)]
    pub top: BorderSide,
    #[serde(default)]
    pub bottom: BorderSide,
    #[serde(default)]
    pub diagonal: BorderSide,
    /// Whether `diagonal` goes from the bottom left to the top right.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub diagonal_up: bool,
    /// Whether it goes from the top left to the bottom right.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub diagonal_down: bool,
}

impl Border {
    /// Whether any of its lines shows.
    pub fn shows(&self) -> bool {
        [&self.left, &self.right, &self.top, &self.bottom].iter().any(|side| side.style.is_some())
            || (self.diagonal.style.is_some() && (self.diagonal_up || self.diagonal_down))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Alignment {
    /// `left`, `center`, `right`, `fill`, `justify`, `centerContinuous`, `distributed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizontal: Option<String>,
    /// `top`, `center`, `bottom`, `justify`, `distributed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical: Option<String>,
    #[serde(default)]
    pub wrap: bool,
    #[serde(default)]
    pub indent: u32,
    /// Degrees, 0–180 (91–180 are downward), or 255 for stacked text.
    #[serde(default)]
    pub rotation: u32,
    #[serde(default)]
    pub shrink: bool,
    /// Which way its text reads: 1 left to right, 2 right to left, 0 as its first letter does.
    #[serde(default)]
    pub reading_order: u32,
}

/// Everything a cell's style index says.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CellFormat {
    /// The format code: `General`, `0.00`, `d-mmm-yy`…
    pub number_format: String,
    pub font: Font,
    pub fill: Fill,
    pub border: Border,
    pub alignment: Alignment,
    /// Locked cells can't be edited once the sheet is protected (they're locked unless a format
    /// says not).
    pub locked: bool,
    /// Hidden cells' formulas don't show once the sheet is protected.
    pub hidden: bool,
    /// Whether Excel shows a pivot field's menu button in the cell.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pivot_button: bool,
}

impl Default for CellFormat {
    fn default() -> CellFormat {
        CellFormat {
            number_format: "General".into(),
            // Excel's: Calibri 11 from the theme, in the theme's text color.
            font: Font {
                name: Some("Calibri".into()),
                size: Some(11.0),
                scheme: Some("minor".into()),
                color: Some(Color::scheme("dk1")),
                ..Default::default()
            },
            fill: Fill { pattern: "none".into(), ..Default::default() },
            border: Border::default(),
            alignment: Alignment::default(),
            locked: true,
            hidden: false,
            pivot_button: false,
        }
    }
}

/// One `cellXfs` entry: indexes into the lists, and its own alignment and protection.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Xf {
    num_fmt: u32,
    font: usize,
    fill: usize,
    border: usize,
    alignment: Alignment,
    locked: bool,
    hidden: bool,
    pivot_button: bool,
}

/// Below this many entries, linear scan is faster and avoids hash-map allocation on tiny sheets.
const INDEX_THRESHOLD: usize = 8;

#[derive(Clone, Debug)]
enum IndexSlot {
    One(usize),
    Many(Vec<usize>),
}

/// Lazy hash-bucket deduplication index over a companion `Vec<T>`.
/// Stores only 64-bit hashes and `usize` indices (never cloning keys) while checking exact
/// equality against the companion slice so results match `items.iter().position(|x| x == item)`.
#[derive(Clone, Debug, Default)]
struct DedupIndex {
    buckets: FxHashMap<u64, IndexSlot>,
    built: bool,
}

impl DedupIndex {
    fn ensure_built<T: PartialEq>(&mut self, items: &[T], hash_of: fn(&T) -> Option<u64>) {
        if self.built || items.len() < INDEX_THRESHOLD {
            return;
        }
        self.buckets = FxHashMap::with_capacity_and_hasher(items.len(), FxBuildHasher);
        for (i, item) in items.iter().enumerate() {
            let Some(h) = hash_of(item) else { continue };
            self.insert_unique(items, h, i);
        }
        self.built = true;
    }

    fn insert_unique<T: PartialEq>(&mut self, items: &[T], h: u64, idx: usize) {
        match self.buckets.get_mut(&h) {
            None => {
                self.buckets.insert(h, IndexSlot::One(idx));
            }
            Some(IndexSlot::One(prev)) => {
                if items[*prev] == items[idx] {
                    return;
                }
                let prev_idx = *prev;
                self.buckets.insert(h, IndexSlot::Many(vec![prev_idx, idx]));
            }
            Some(IndexSlot::Many(list)) => {
                if list.iter().any(|&p| items[p] == items[idx]) {
                    return;
                }
                list.push(idx);
            }
        }
    }

    fn find<T: PartialEq>(&self, items: &[T], item: &T, hash: Option<u64>) -> Option<usize> {
        if !self.built {
            return items.iter().position(|x| x == item);
        }
        let h = hash?;
        match self.buckets.get(&h)? {
            IndexSlot::One(i) => (&items[*i] == item).then_some(*i),
            IndexSlot::Many(list) => list.iter().copied().find(|&i| &items[i] == item),
        }
    }

    fn record_new<T: PartialEq>(&mut self, items: &[T], hash_of: fn(&T) -> Option<u64>, new_hash: Option<u64>, new_idx: usize) {
        if self.built {
            if let Some(h) = new_hash {
                self.insert_unique(items, h, new_idx);
            }
        } else if items.len() >= INDEX_THRESHOLD {
            self.ensure_built(items, hash_of);
        }
    }
}

fn fx_hash<T: Hash>(value: &T) -> Option<u64> {
    let mut h = FxHasher::default();
    value.hash(&mut h);
    Some(h.finish())
}

fn hash_str(s: &str) -> u64 {
    let mut h = FxHasher::default();
    s.hash(&mut h);
    h.finish()
}

fn hash_font(f: &Font) -> Option<u64> {
    let size_bits = match f.size {
        None => None,
        Some(s) if s.is_nan() => return None,
        Some(0.0) => Some(0.0f64.to_bits()),
        Some(s) => Some(s.to_bits()),
    };
    let mut h = FxHasher::default();
    f.name.hash(&mut h);
    size_bits.hash(&mut h);
    f.bold.hash(&mut h);
    f.italic.hash(&mut h);
    f.underline.hash(&mut h);
    f.strike.hash(&mut h);
    f.color.hash(&mut h);
    f.vert_align.hash(&mut h);
    f.scheme.hash(&mut h);
    Some(h.finish())
}

fn builtin_id(code: &str) -> Option<u32> {
    static MAP: OnceLock<FxHashMap<&'static str, u32>> = OnceLock::new();
    MAP.get_or_init(|| {
        let mut m = FxHashMap::with_capacity_and_hasher(64, FxBuildHasher);
        // Not the accounting formats, which each computer shows in its own currency.
        for i in (0..164).filter(|i| !(41..=44).contains(i)) {
            if let Some(c) = builtin(i) {
                m.entry(c).or_insert(i);
            }
        }
        m
    })
    .get(code)
    .copied()
}

#[derive(Clone, Debug)]
pub struct StyleSheet {
    /// The part as read (or the default for a new workbook), with what [`StyleSheet::add`] added.
    doc: XmlDoc,
    num_fmts: Vec<(u32, String)>,
    fonts: Vec<Font>,
    fills: Vec<Fill>,
    borders: Vec<Border>,
    xfs: Vec<Xf>,
    /// Differential formats, which conditional formatting applies by index.
    dxfs: Vec<Dxf>,
    /// Fast ID -> index map for custom number formats when `num_fmts.len() >= INDEX_THRESHOLD`.
    num_fmt_by_id: FxHashMap<u32, usize>,
    /// Fast code-hash -> index map for custom number formats (lazy, built on mutation at >= threshold).
    num_fmt_by_code: DedupIndex,
    max_num_fmt_id: u32,
    font_index: DedupIndex,
    fill_index: DedupIndex,
    border_index: DedupIndex,
    xf_index: DedupIndex,
    dxf_index: DedupIndex,
    /// Cached XML child counts per list (`numFmts`, `fonts`, `fills`, `borders`, `cellXfs`, `dxfs`)
    /// so appending styles updates `count="..."` in O(1) instead of rescanning all children.
    xml_counts: [Option<usize>; 6],
    /// Whether anything was added since reading.
    changed: bool,
}

/// The children of `styleSheet`, in schema order.
const STYLE_SHEET: &[&[&str]] = &[
    &["numFmts"],
    &["fonts"],
    &["fills"],
    &["borders"],
    &["cellStyleXfs"],
    &["cellXfs"],
    &["cellStyles"],
    &["dxfs"],
    &["tableStyles"],
    &["colors"],
    &["extLst"],
];

fn val(el: &Element, local: &str) -> Option<String> {
    el.child(ns::X, local).and_then(|e| e.attr("val")).map(str::to_string)
}

/// `<b/>` is on, `<b val="0"/>` off.
fn flag(el: &Element, local: &str) -> bool {
    el.child(ns::X, local).is_some_and(|e| e.attr("val").and_then(parse_bool).unwrap_or(true))
}

fn read_font(el: &Element) -> Font {
    Font {
        name: val(el, "name"),
        size: val(el, "sz").and_then(|s| s.parse::<f64>().ok()).filter(|s| s.is_finite() && *s > 0.0),
        bold: flag(el, "b"),
        italic: flag(el, "i"),
        underline: el.child(ns::X, "u").map(|u| u.attr("val").unwrap_or("single").to_string()),
        strike: flag(el, "strike"),
        color: el.child(ns::X, "color").and_then(read_color),
        vert_align: val(el, "vertAlign").filter(|v| v != "baseline"),
        scheme: val(el, "scheme").filter(|v| v != "none"),
    }
}

fn read_fill(el: &Element) -> Fill {
    let Some(p) = el.child(ns::X, "patternFill") else {
        let gradient = el.child(ns::X, "gradientFill").map(Element::to_xml_string);
        return Fill { pattern: "none".into(), gradient, ..Default::default() };
    };
    Fill {
        // A pattern fill without a type is solid if it has a color, as Excel reads it.
        pattern: p.attr("patternType").map(str::to_string).unwrap_or_else(|| {
            if p.child(ns::X, "fgColor").is_some() {
                "solid".into()
            } else {
                "none".into()
            }
        }),
        fg: p.child(ns::X, "fgColor").and_then(read_color),
        bg: p.child(ns::X, "bgColor").and_then(read_color),
        gradient: None,
    }
}

fn read_border(el: &Element) -> Border {
    let side = |local: &str| {
        el.child(ns::X, local)
            .map(|s| BorderSide {
                style: s.attr("style").filter(|s| *s != "none").map(str::to_string),
                color: s.child(ns::X, "color").and_then(read_color),
            })
            .unwrap_or_default()
    };
    let on = |k: &str| el.attr(k).and_then(parse_bool) == Some(true);
    Border {
        left: side("left"),
        right: side("right"),
        top: side("top"),
        bottom: side("bottom"),
        diagonal: side("diagonal"),
        diagonal_up: on("diagonalUp"),
        diagonal_down: on("diagonalDown"),
    }
}

/// What a differential format changes: only what it sets, laid over a cell's own format.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Dxf {
    pub number_format: Option<String>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub strike: Option<bool>,
    /// `Some(None)` turns underlining off.
    pub underline: Option<Option<String>>,
    pub color: Option<Color>,
    /// The fill color; a differential solid fill keeps it in `bgColor`.
    pub fill: Option<Color>,
    pub border: Border,
}

impl Dxf {
    /// `f` with this format laid over it.
    pub fn apply(&self, f: &mut CellFormat) {
        if let Some(n) = &self.number_format {
            f.number_format = n.clone();
        }
        if let Some(b) = self.bold {
            f.font.bold = b;
        }
        if let Some(i) = self.italic {
            f.font.italic = i;
        }
        if let Some(s) = self.strike {
            f.font.strike = s;
        }
        if let Some(u) = &self.underline {
            f.font.underline = u.clone();
        }
        if let Some(c) = &self.color {
            f.font.color = Some(c.clone());
        }
        if let Some(c) = &self.fill {
            f.fill = Fill { pattern: "solid".into(), fg: Some(c.clone()), ..Default::default() };
        }
        for (to, from) in [
            (&mut f.border.left, &self.border.left),
            (&mut f.border.right, &self.border.right),
            (&mut f.border.top, &self.border.top),
            (&mut f.border.bottom, &self.border.bottom),
        ] {
            if from.style.is_some() {
                *to = from.clone();
            }
        }
    }
}

/// A `numFmt`'s code. Excel 2016 puts one older versions can't read in `formatCode16`, beside the
/// nearest they can.
fn format_code(el: &Element) -> Option<&str> {
    el.attr_ns("http://schemas.microsoft.com/office/spreadsheetml/2015/02/main", "formatCode16").or_else(|| el.attr("formatCode"))
}

/// A `dxf` element, in the main namespace or (inline in an `x14:cfRule`) the 2009 one.
pub fn read_dxf(el: &Element) -> Dxf {
    fn child<'a>(e: &'a Element, local: &str) -> Option<&'a Element> {
        e.elements().find(|c| c.local == local)
    }
    let mut d = Dxf::default();
    if let Some(n) = child(el, "numFmt") {
        d.number_format = format_code(n).map(str::to_string);
    }
    if let Some(font) = child(el, "font") {
        let on = |local: &str| child(font, local).map(|e| e.attr("val").and_then(parse_bool).unwrap_or(true));
        d.bold = on("b");
        d.italic = on("i");
        d.strike = on("strike");
        d.underline = child(font, "u").map(|u| Some(u.attr("val").unwrap_or("single").to_string()).filter(|v| v != "none"));
        d.color = child(font, "color").and_then(read_color);
    }
    if let Some(p) = child(el, "fill").and_then(|f| child(f, "patternFill")) {
        if p.attr("patternType") != Some("none") {
            d.fill = child(p, "bgColor").and_then(read_color).or_else(|| child(p, "fgColor").and_then(read_color));
        }
    }
    if let Some(b) = child(el, "border") {
        let side = |local: &str| {
            child(b, local)
                .map(|s| BorderSide {
                    style: s.attr("style").filter(|s| *s != "none").map(str::to_string),
                    color: child(s, "color").and_then(read_color),
                })
                .unwrap_or_default()
        };
        d.border = Border { left: side("left"), right: side("right"), top: side("top"), bottom: side("bottom"), ..Default::default() };
    }
    d
}

/// A `dxf` element that says what `d` sets: font, then fill, then border, in schema order.
/// Its number format isn't written; the inspector never makes one.
pub(crate) fn write_dxf(d: &Dxf) -> Element {
    let mut el = x("dxf");
    let mut font = x("font");
    let flag = |local: &str, on: bool| if on { x(local) } else { with_val(local, "0") };
    if let Some(b) = d.bold {
        font.push(flag("b", b));
    }
    if let Some(i) = d.italic {
        font.push(flag("i", i));
    }
    if let Some(s) = d.strike {
        font.push(flag("strike", s));
    }
    if let Some(u) = &d.underline {
        font.push(match u.as_deref() {
            Some("single") => x("u"),
            Some(v) => with_val("u", v),
            None => with_val("u", "none"),
        });
    }
    if let Some(c) = &d.color {
        font.push(write_color(c));
    }
    if font.elements().next().is_some() {
        el.push(font);
    }
    if let Some(c) = &d.fill {
        let mut bg = write_color(c);
        bg.local = "bgColor".into();
        el.push(x("fill").with_child(x("patternFill").with_child(bg)));
    }
    let b = &d.border;
    if [&b.left, &b.right, &b.top, &b.bottom].iter().any(|s| s.style.is_some()) {
        let mut border = write_border(b);
        border.remove_children(ns::X, "diagonal");
        el.push(border);
    }
    el
}

fn read_xf(el: &Element) -> Xf {
    let n = |k: &str| el.attr(k).and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
    let a = el.child(ns::X, "alignment");
    let p = el.child(ns::X, "protection");
    Xf {
        num_fmt: n("numFmtId") as u32,
        font: n("fontId"),
        fill: n("fillId"),
        border: n("borderId"),
        alignment: a
            .map(|a| Alignment {
                horizontal: a.attr("horizontal").filter(|h| *h != "general").map(str::to_string),
                vertical: a.attr("vertical").filter(|v| *v != "bottom").map(str::to_string),
                wrap: a.attr("wrapText").and_then(parse_bool).unwrap_or(false),
                indent: a.attr("indent").and_then(|v| v.parse().ok()).unwrap_or(0),
                rotation: a.attr("textRotation").and_then(|v| v.parse().ok()).unwrap_or(0),
                shrink: a.attr("shrinkToFit").and_then(parse_bool).unwrap_or(false),
                reading_order: a.attr("readingOrder").and_then(|v| v.parse().ok()).unwrap_or(0),
            })
            .unwrap_or_default(),
        locked: p.and_then(|p| p.attr("locked")).and_then(parse_bool).unwrap_or(true),
        hidden: p.and_then(|p| p.attr("hidden")).and_then(parse_bool).unwrap_or(false),
        pivot_button: el.attr("pivotButton").and_then(parse_bool).unwrap_or(false),
    }
}

fn x(local: &str) -> Element {
    Element::new(ns::X, local)
}

fn with_val(local: &str, v: impl Into<String>) -> Element {
    x(local).with_attr("", "val", v)
}

fn write_font(f: &Font) -> Element {
    let mut el = x("font");
    if f.bold {
        el.push(x("b"));
    }
    if f.italic {
        el.push(x("i"));
    }
    if f.strike {
        el.push(x("strike"));
    }
    if let Some(u) = &f.underline {
        el.push(if u == "single" { x("u") } else { with_val("u", u) });
    }
    if let Some(v) = &f.vert_align {
        el.push(with_val("vertAlign", v));
    }
    if let Some(s) = f.size {
        el.push(with_val("sz", office_core::model::format_number(s)));
    }
    if let Some(c) = &f.color {
        el.push(write_color(c));
    }
    if let Some(n) = &f.name {
        el.push(with_val("name", n));
    }
    if let Some(s) = &f.scheme {
        el.push(with_val("scheme", s));
    }
    el
}

fn write_fill(f: &Fill) -> Element {
    if let Some(mut gradient) = f.gradient.as_deref().and_then(|g| office_core::xml::parse_element(g).ok()) {
        gradient.attrs.retain(|a| !a.is_ns_decl());
        return x("fill").with_child(gradient);
    }
    let mut p = x("patternFill").with_attr("", "patternType", &f.pattern);
    let named = |local: &str, c: &Color| {
        let mut e = write_color(c);
        e.local = local.into();
        e
    };
    if let Some(c) = &f.fg {
        p.push(named("fgColor", c));
    }
    if let Some(c) = &f.bg {
        p.push(named("bgColor", c));
    }
    x("fill").with_child(p)
}

fn write_border(b: &Border) -> Element {
    let side = |local: &str, s: &BorderSide| {
        let mut e = x(local);
        if let Some(style) = &s.style {
            e.set_attr("", "style", style);
        }
        if let Some(c) = &s.color {
            e.push(write_color(c));
        }
        e
    };
    let mut el = x("border");
    for (k, on) in [("diagonalUp", b.diagonal_up), ("diagonalDown", b.diagonal_down)] {
        if on {
            el.set_attr("", k, "1");
        }
    }
    el.with_child(side("left", &b.left))
        .with_child(side("right", &b.right))
        .with_child(side("top", &b.top))
        .with_child(side("bottom", &b.bottom))
        .with_child(side("diagonal", &b.diagonal))
}

fn write_xf(xf: &Xf) -> Element {
    let mut el = x("xf")
        .with_attr("", "numFmtId", xf.num_fmt.to_string())
        .with_attr("", "fontId", xf.font.to_string())
        .with_attr("", "fillId", xf.fill.to_string())
        .with_attr("", "borderId", xf.border.to_string())
        .with_attr("", "xfId", "0");
    if xf.pivot_button {
        el.set_attr("", "pivotButton", "1");
    }
    for (k, on) in
        [("applyNumberFormat", xf.num_fmt != 0), ("applyFont", xf.font != 0), ("applyFill", xf.fill != 0), ("applyBorder", xf.border != 0)]
    {
        if on {
            el.set_attr("", k, "1");
        }
    }
    let a = &xf.alignment;
    if a != &Alignment::default() {
        el.set_attr("", "applyAlignment", "1");
        let mut al = x("alignment");
        if let Some(h) = &a.horizontal {
            al.set_attr("", "horizontal", h);
        }
        if let Some(v) = &a.vertical {
            al.set_attr("", "vertical", v);
        }
        if a.rotation != 0 {
            al.set_attr("", "textRotation", a.rotation.to_string());
        }
        if a.wrap {
            al.set_attr("", "wrapText", "1");
        }
        if a.indent != 0 {
            al.set_attr("", "indent", a.indent.to_string());
        }
        if a.shrink {
            al.set_attr("", "shrinkToFit", "1");
        }
        if a.reading_order != 0 {
            al.set_attr("", "readingOrder", a.reading_order.to_string());
        }
        el.push(al);
    }
    if !xf.locked || xf.hidden {
        el.set_attr("", "applyProtection", "1");
        let mut p = x("protection");
        if !xf.locked {
            p.set_attr("", "locked", "0");
        }
        if xf.hidden {
            p.set_attr("", "hidden", "1");
        }
        el.push(p);
    }
    el
}

impl StyleSheet {
    /// The style sheet a workbook relates to, if it has one.
    pub fn read(pkg: &Package) -> office_core::Result<Option<StyleSheet>> {
        let main = pkg.main_part()?;
        let Some((_, part)) = pkg.related(&main, kind::STYLES)?.into_iter().next() else { return Ok(None) };
        if !pkg.has(&part) {
            return Ok(None);
        }
        Ok(Some(StyleSheet::parse(pkg.xml(&part)?)))
    }

    pub fn parse(doc: XmlDoc) -> StyleSheet {
        let (num_fmts, fonts, fills, borders, xfs, dxfs) = {
            let root = &doc.root;
            let num_fmts: Vec<(u32, String)> = root
                .child(ns::X, "numFmts")
                .into_iter()
                .flat_map(|l| l.children_named(ns::X, "numFmt"))
                .filter_map(|f| Some((f.attr("numFmtId")?.parse().ok()?, format_code(f)?.to_string())))
                .collect();
            let fonts = root.child(ns::X, "fonts").into_iter().flat_map(|l| l.children_named(ns::X, "font")).map(read_font).collect();
            let fills = root.child(ns::X, "fills").into_iter().flat_map(|l| l.children_named(ns::X, "fill")).map(read_fill).collect();
            let borders =
                root.child(ns::X, "borders").into_iter().flat_map(|l| l.children_named(ns::X, "border")).map(read_border).collect();
            let xfs = root.child(ns::X, "cellXfs").into_iter().flat_map(|l| l.children_named(ns::X, "xf")).map(read_xf).collect();
            let dxfs = root.child(ns::X, "dxfs").into_iter().flat_map(|l| l.children_named(ns::X, "dxf")).map(read_dxf).collect();
            (num_fmts, fonts, fills, borders, xfs, dxfs)
        };
        let max_num_fmt_id = num_fmts.iter().map(|(id, _)| *id).max().unwrap_or(0);
        let mut num_fmt_by_id = FxHashMap::default();
        if num_fmts.len() >= INDEX_THRESHOLD {
            num_fmt_by_id.reserve(num_fmts.len());
            for (i, (id, _)) in num_fmts.iter().enumerate() {
                num_fmt_by_id.entry(*id).or_insert(i);
            }
        }
        StyleSheet {
            num_fmts,
            fonts,
            fills,
            borders,
            xfs,
            dxfs,
            num_fmt_by_id,
            num_fmt_by_code: DedupIndex::default(),
            max_num_fmt_id,
            font_index: DedupIndex::default(),
            fill_index: DedupIndex::default(),
            border_index: DedupIndex::default(),
            xf_index: DedupIndex::default(),
            dxf_index: DedupIndex::default(),
            xml_counts: [None; 6],
            doc,
            changed: false,
        }
    }

    /// The `styleSheet` element, for what the lists here don't hold.
    pub(crate) fn root(&self) -> &Element {
        &self.doc.root
    }

    /// The style sheet a new workbook gets: what the core writes for one, so indexes agree.
    pub fn new_default() -> StyleSheet {
        let d = CellFormat::default();
        let mut root = x("styleSheet");
        root.declare(None, ns::X);
        let gray = Fill { pattern: "gray125".into(), ..Default::default() };
        let xf = Xf {
            num_fmt: 0,
            font: 0,
            fill: 0,
            border: 0,
            alignment: Alignment::default(),
            locked: true,
            hidden: false,
            pivot_button: false,
        };
        let lists = [
            ("fonts", vec![write_font(&d.font)]),
            ("fills", vec![write_fill(&d.fill), write_fill(&gray)]),
            ("borders", vec![write_border(&d.border)]),
            (
                "cellStyleXfs",
                vec![x("xf")
                    .with_attr("", "numFmtId", "0")
                    .with_attr("", "fontId", "0")
                    .with_attr("", "fillId", "0")
                    .with_attr("", "borderId", "0")],
            ),
            ("cellXfs", vec![write_xf(&xf)]),
            ("cellStyles", vec![x("cellStyle").with_attr("", "name", "Normal").with_attr("", "xfId", "0").with_attr("", "builtinId", "0")]),
        ];
        for (name, items) in lists {
            let n = items.len();
            root.push(items.into_iter().fold(x(name), |l, i| l.with_child(i)).with_attr("", "count", n.to_string()));
        }
        let mut s = StyleSheet::parse(XmlDoc::new(root));
        s.changed = true;
        s
    }

    /// How many cell formats there are; style indexes run from 0 to one less.
    pub fn len(&self) -> usize {
        self.xfs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.xfs.is_empty()
    }

    /// The format code for a number format id: the workbook's own, or a built-in.
    /// The workbook's own number formats' codes (not the built-in ones).
    pub fn custom_number_formats(&self) -> impl Iterator<Item = &str> {
        self.num_fmts.iter().map(|(_, code)| code.as_str())
    }

    /// The workbook's own number formats, with the numbers it gives them.
    pub(crate) fn own_formats(&self) -> &[(u32, String)] {
        &self.num_fmts
    }

    pub fn number_format(&self, id: u32) -> &str {
        let custom = if !self.num_fmt_by_id.is_empty() {
            self.num_fmt_by_id.get(&id).map(|&i| self.num_fmts[i].1.as_str())
        } else {
            self.num_fmts.iter().find(|(i, _)| *i == id).map(|(_, c)| c.as_str())
        };
        custom.or_else(|| builtin(id)).unwrap_or("General")
    }

    /// The number of a cell style's number format.
    pub(crate) fn format_id(&self, index: u32) -> u32 {
        self.xfs.get(index as usize).map_or(0, |xf| xf.num_fmt)
    }

    /// The format code of style index `index`: [`StyleSheet::format`]'s, without the rest.
    pub fn format_code(&self, index: u32) -> &str {
        self.xfs.get(index as usize).map_or("General", |xf| self.number_format(xf.num_fmt))
    }

    /// Differential format `index`, as conditional formatting refers to it.
    pub fn dxf(&self, index: usize) -> Option<&Dxf> {
        self.dxfs.get(index)
    }

    /// The index of a differential format that says `d`: one that already does, or a new one.
    pub fn add_dxf(&mut self, d: &Dxf) -> usize {
        find_or_push(
            &mut self.dxfs,
            &mut self.dxf_index,
            d,
            fx_hash,
            &mut self.doc.root,
            "dxfs",
            &mut self.xml_counts[5],
            write_dxf,
            &mut self.changed,
        )
    }

    /// The markup of differential format `index`, with what [`Dxf`] doesn't have too.
    pub(crate) fn dxf_markup(&self, index: usize) -> Option<&Element> {
        self.doc.root.child(ns::X, "dxfs")?.children_named(ns::X, "dxf").nth(index)
    }

    /// The index of a differential format with just this markup: one there is, or a new one.
    pub(crate) fn add_dxf_markup(&mut self, el: &Element) -> usize {
        let mut el = el.clone();
        el.attrs.retain(|a| !a.is_ns_decl());
        let there = |s: &Self, el: &Element| {
            s.doc.root.child(ns::X, "dxfs").and_then(|l| l.children_named(ns::X, "dxf").position(|d| d.same_content(el)))
        };
        if let Some(i) = there(self, &el) {
            return i;
        }
        // Another workbook's number of its number format can be another's here.
        if let Some(code) = el.child(ns::X, "numFmt").and_then(format_code).map(str::to_string) {
            let id = self.find_or_add_num_fmt(&code);
            if let Some(n) = el.child_mut(ns::X, "numFmt") {
                n.set_attr("", "numFmtId", id.to_string());
            }
            if let Some(i) = there(self, &el) {
                return i;
            }
        }
        self.dxfs.push(read_dxf(&el));
        self.dxf_index = DedupIndex::default();
        let l = list_mut(&mut self.doc.root, "dxfs");
        l.children.push(Node::Element(el));
        recount_cached(l, &mut self.xml_counts[5]);
        self.changed = true;
        self.dxfs.len() - 1
    }

    /// The font of the Normal style, which column widths are measured in. A style sheet that names
    /// no such style has it first.
    pub(crate) fn normal_font(&self) -> Option<&Font> {
        let root = &self.doc.root;
        let n = |e: &Element, name: &str| e.attr(name).and_then(|v| v.parse::<usize>().ok());
        let named = root.child(ns::X, "cellStyles").into_iter().flat_map(|l| l.children_named(ns::X, "cellStyle"));
        let id = named.filter(|s| n(s, "builtinId") == Some(0)).find_map(|s| n(s, "xfId")).unwrap_or(0);
        let xf = root.child(ns::X, "cellStyleXfs").and_then(|l| l.children_named(ns::X, "xf").nth(id));
        self.fonts.get(xf.and_then(|xf| n(xf, "fontId")).unwrap_or(0))
    }

    /// How many differential formats there are.
    pub fn dxf_count(&self) -> usize {
        self.dxfs.len()
    }

    /// Whether style index `index` centers a cell's text across the empty cells after it that do too.
    pub(crate) fn centers_across(&self, index: u32) -> bool {
        self.xfs.get(index as usize).is_some_and(|xf| xf.alignment.horizontal.as_deref() == Some("centerContinuous"))
    }

    /// Whether a protected sheet keeps the cells of a style from changing.
    pub(crate) fn locks(&self, index: u32) -> bool {
        self.xfs.get(index as usize).is_none_or(|xf| xf.locked)
    }

    /// Whether it keeps their formulas from showing.
    pub(crate) fn hides(&self, index: u32) -> bool {
        self.xfs.get(index as usize).is_some_and(|xf| xf.hidden)
    }

    /// What style index `index` says. An index past the end (a broken file) is the default.
    pub fn format(&self, index: u32) -> CellFormat {
        let Some(xf) = self.xfs.get(index as usize) else { return CellFormat::default() };
        CellFormat {
            number_format: self.number_format(xf.num_fmt).to_string(),
            font: self.fonts.get(xf.font).cloned().unwrap_or_default(),
            fill: self.fills.get(xf.fill).cloned().unwrap_or_default(),
            border: self.borders.get(xf.border).cloned().unwrap_or_default(),
            alignment: xf.alignment.clone(),
            locked: xf.locked,
            hidden: xf.hidden,
            pivot_button: xf.pivot_button,
        }
    }

    /// Whether cells with it are formatted as Text.
    pub(crate) fn is_text(&self, index: u32) -> bool {
        self.xfs.get(index as usize).is_some_and(|xf| self.number_format(xf.num_fmt) == "@")
    }

    /// Whether two style indexes look the same, though they're not one.
    pub(crate) fn same_format(&self, a: u32, b: u32) -> bool {
        a == b || self.format(a) == self.format(b)
    }

    /// The style index for `format`: one that already says it, or a new one.
    pub fn add(&mut self, format: &CellFormat) -> u32 {
        let num_fmt = self.find_or_add_num_fmt(&format.number_format);
        let font = find_or_push(
            &mut self.fonts,
            &mut self.font_index,
            &format.font,
            hash_font,
            &mut self.doc.root,
            "fonts",
            &mut self.xml_counts[1],
            write_font,
            &mut self.changed,
        );
        let fill = find_or_push(
            &mut self.fills,
            &mut self.fill_index,
            &format.fill,
            fx_hash,
            &mut self.doc.root,
            "fills",
            &mut self.xml_counts[2],
            write_fill,
            &mut self.changed,
        );
        let border = find_or_push(
            &mut self.borders,
            &mut self.border_index,
            &format.border,
            fx_hash,
            &mut self.doc.root,
            "borders",
            &mut self.xml_counts[3],
            write_border,
            &mut self.changed,
        );
        let xf = Xf {
            num_fmt,
            font,
            fill,
            border,
            alignment: format.alignment.clone(),
            locked: format.locked,
            hidden: format.hidden,
            pivot_button: format.pivot_button,
        };
        find_or_push(
            &mut self.xfs,
            &mut self.xf_index,
            &xf,
            fx_hash,
            &mut self.doc.root,
            "cellXfs",
            &mut self.xml_counts[4],
            write_xf,
            &mut self.changed,
        ) as u32
    }

    /// The number of the number format `code`, for parts that name it by that. `shared`: one that comes
    /// out the same on every copy, which can each have added others since sharing started.
    pub(crate) fn number_format_id(&mut self, code: &str, shared: bool) -> u32 {
        if !shared {
            return self.find_or_add_num_fmt(code);
        }
        if let Some(id) = builtin_id(code).filter(|&id| self.number_format(id) == code) {
            return id;
        }
        let mut id = 10_000 + (hash_str(code) % 50_000) as u32;
        while self.num_fmts.iter().any(|(i, c)| *i == id && c != code) {
            id += 1;
        }
        self.know_number_format(id, code);
        id
    }

    /// Adds a number format under the number another copy gave it, unless that's taken.
    pub(crate) fn know_number_format(&mut self, id: u32, code: &str) {
        if id < 164 || self.num_fmts.iter().any(|(i, _)| *i == id) {
            return;
        }
        self.push_num_fmt(id, code);
    }

    fn find_or_add_num_fmt(&mut self, code: &str) -> u32 {
        self.ensure_num_fmt_code_index();
        if self.num_fmt_by_code.built {
            let h = hash_str(code);
            if let Some(slot) = self.num_fmt_by_code.buckets.get(&h) {
                match slot {
                    IndexSlot::One(i) => {
                        if self.num_fmts[*i].1 == code {
                            return self.num_fmts[*i].0;
                        }
                    }
                    IndexSlot::Many(list) => {
                        if let Some(&i) = list.iter().find(|&&i| self.num_fmts[i].1 == code) {
                            return self.num_fmts[i].0;
                        }
                    }
                }
            }
        } else if let Some((id, _)) = self.num_fmts.iter().find(|(_, c)| c == code) {
            return *id;
        }
        // The workbook can have a format of its own under a built-in number.
        if let Some(id) = builtin_id(code).filter(|&id| self.number_format(id) == code) {
            return id;
        }
        // The workbook's own formats are numbered from 164.
        let id = if self.max_num_fmt_id < u32::MAX {
            self.max_num_fmt_id.max(163) + 1
        } else {
            let candidate = self.num_fmts.iter().filter_map(|(i, _)| i.checked_add(1)).max().unwrap_or(164).max(164);
            if self.num_fmts.iter().any(|(i, _)| *i == candidate) {
                (164..=u32::MAX).find(|cand| !self.num_fmts.iter().any(|(i, _)| i == cand)).unwrap_or(u32::MAX)
            } else {
                candidate
            }
        };
        self.push_num_fmt(id, code);
        id
    }

    fn push_num_fmt(&mut self, id: u32, code: &str) {
        let new_idx = self.num_fmts.len();
        self.num_fmts.push((id, code.to_string()));
        self.max_num_fmt_id = self.max_num_fmt_id.max(id);
        if !self.num_fmt_by_id.is_empty() {
            self.num_fmt_by_id.entry(id).or_insert(new_idx);
        } else if self.num_fmts.len() >= INDEX_THRESHOLD {
            self.num_fmt_by_id.reserve(self.num_fmts.len());
            for (i, (existing_id, _)) in self.num_fmts.iter().enumerate() {
                self.num_fmt_by_id.entry(*existing_id).or_insert(i);
            }
        }
        if self.num_fmt_by_code.built {
            self.insert_num_fmt_code(hash_str(code), new_idx);
        } else if self.num_fmts.len() >= INDEX_THRESHOLD {
            self.ensure_num_fmt_code_index();
        }
        let list = list_mut(&mut self.doc.root, "numFmts");
        list.push(x("numFmt").with_attr("", "numFmtId", id.to_string()).with_attr("", "formatCode", code));
        recount_cached(list, &mut self.xml_counts[0]);
        self.changed = true;
    }

    fn ensure_num_fmt_code_index(&mut self) {
        if self.num_fmt_by_code.built || self.num_fmts.len() < INDEX_THRESHOLD {
            return;
        }
        self.num_fmt_by_code.buckets = FxHashMap::with_capacity_and_hasher(self.num_fmts.len(), FxBuildHasher);
        for i in 0..self.num_fmts.len() {
            let h = hash_str(&self.num_fmts[i].1);
            self.insert_num_fmt_code(h, i);
        }
        self.num_fmt_by_code.built = true;
    }

    fn insert_num_fmt_code(&mut self, h: u64, idx: usize) {
        match self.num_fmt_by_code.buckets.get_mut(&h) {
            None => {
                self.num_fmt_by_code.buckets.insert(h, IndexSlot::One(idx));
            }
            Some(IndexSlot::One(prev)) => {
                if self.num_fmts[*prev].1 == self.num_fmts[idx].1 {
                    return;
                }
                let prev_idx = *prev;
                self.num_fmt_by_code.buckets.insert(h, IndexSlot::Many(vec![prev_idx, idx]));
            }
            Some(IndexSlot::Many(list)) => {
                if list.iter().any(|&p| self.num_fmts[p].1 == self.num_fmts[idx].1) {
                    return;
                }
                list.push(idx);
            }
        }
    }

    /// Writes the style sheet into `pkg` for the workbook, if anything was added to it.
    pub fn write(&self, pkg: &mut Package) -> office_core::Result<()> {
        if !self.changed {
            return Ok(());
        }
        let main = pkg.main_part()?;
        let part = pkg.related(&main, kind::STYLES)?.into_iter().next().map(|(_, p)| p).unwrap_or_else(|| "xl/styles.xml".to_string());
        pkg.put_xml(&part, &self.doc, types::XLSX_STYLES);
        pkg.relate(&main, kind::STYLES, &part)?;
        Ok(())
    }
}

/// The list element `name` in the style sheet, made in its place if there isn't one.
fn list_mut<'a>(root: &'a mut Element, name: &str) -> &'a mut Element {
    if root.child(ns::X, name).is_none() {
        root.place(x(name).with_attr("", "count", "0"), STYLE_SHEET);
    }
    root.child_mut(ns::X, name).unwrap()
}

fn recount_cached(list: &mut Element, cached: &mut Option<usize>) {
    let n = match cached {
        Some(n) => {
            *n += 1;
            *n
        }
        None => {
            let n = list.elements().count();
            *cached = Some(n);
            n
        }
    };
    list.set_attr("", "count", n.to_string());
}

#[allow(clippy::too_many_arguments)]
fn find_or_push<T: PartialEq + Clone>(
    items: &mut Vec<T>,
    index: &mut DedupIndex,
    item: &T,
    hash_of: fn(&T) -> Option<u64>,
    root: &mut Element,
    list: &str,
    xml_count: &mut Option<usize>,
    write: fn(&T) -> Element,
    changed: &mut bool,
) -> usize {
    index.ensure_built(items, hash_of);
    let h = if index.built { hash_of(item) } else { None };
    if let Some(i) = index.find(items, item, h) {
        return i;
    }
    let new_idx = items.len();
    items.push(item.clone());
    index.record_new(items, hash_of, h, new_idx);
    let l = list_mut(root, list);
    l.children.push(Node::Element(write(item)));
    recount_cached(l, xml_count);
    *changed = true;
    new_idx
}

#[cfg(test)]
mod tests {
    use super::*;
    use office_core::drawing::Rgb;

    #[test]
    fn formats_round_trip_through_the_part() {
        let mut s = StyleSheet::new_default();
        assert_eq!(s.format(0), CellFormat::default());
        let money = CellFormat {
            number_format: "\"$\"#,##0.00".into(),
            font: Font { bold: true, color: Some(Color::rgb(Rgb(0xC0, 0, 0))), ..CellFormat::default().font },
            fill: Fill { pattern: "solid".into(), fg: Some(Color::scheme("accent1")), ..Default::default() },
            border: Border { bottom: BorderSide { style: Some("thin".into()), color: None }, ..Default::default() },
            alignment: Alignment { horizontal: Some("right".into()), wrap: true, ..Default::default() },
            locked: false,
            hidden: false,
            pivot_button: false,
        };
        let i = s.add(&money);
        assert_eq!(i, 1);
        assert_eq!(s.add(&money), 1, "the same format is found, not added again");
        let percent = CellFormat { number_format: "0%".into(), ..CellFormat::default() };
        assert_eq!(s.add(&percent), 2);
        // Read back from the XML it wrote.
        let again = StyleSheet::parse(office_core::xml::parse(&s.doc.to_bytes()).unwrap());
        assert_eq!(again.format(1), money);
        assert_eq!(again.format(2).number_format, "0%");
        assert_eq!(again.num_fmts, vec![(164, "\"$\"#,##0.00".to_string())], "0% is built in");
        assert_eq!(again.format(99), CellFormat::default());
    }

    #[test]
    fn hash_dedup_matches_linear_ids_and_xml_round_trip() {
        let mut s = StyleSheet::new_default();
        let mut linear_xfs: Vec<CellFormat> = vec![s.format(0)];
        let mut linear_dxfs: Vec<Dxf> = Vec::new();

        // Build 60 distinct + repeated combinations of custom numFmts, fonts (including -0.0/0.0),
        // fills, borders, alignments, and dxfs, well past INDEX_THRESHOLD.
        let mut assigned = Vec::new();
        for round in 0..3 {
            for i in 0..60u32 {
                let fmt = CellFormat {
                    number_format: match i % 15 {
                        0 => "General".into(),
                        1 => "0.00%".into(),
                        k => format!("0.{}0", "0".repeat(k as usize)),
                    },
                    font: Font {
                        name: Some(if i % 3 == 0 { "Arial" } else { "Calibri" }.into()),
                        size: Some(if i == 0 {
                            -0.0
                        } else if i == 1 {
                            0.0
                        } else {
                            8.0 + (i % 12) as f64
                        }),
                        bold: i % 2 == 0,
                        italic: i % 3 == 0,
                        color: Some(Color::rgb(Rgb((i * 17) as u8, (i * 31) as u8, (i * 47) as u8))),
                        ..Default::default()
                    },
                    fill: Fill {
                        pattern: if i % 4 == 0 { "none" } else { "solid" }.into(),
                        fg: (i % 4 != 0).then(|| Color::rgb(Rgb((i * 11) as u8, 0x80, 0xCC))),
                        ..Default::default()
                    },
                    border: Border {
                        bottom: BorderSide {
                            style: (i % 5 == 0).then(|| "thin".into()),
                            color: (i % 5 == 0).then(|| Color::rgb(Rgb(0x33, 0x33, 0x33))),
                        },
                        ..Default::default()
                    },
                    alignment: Alignment { horizontal: (i % 2 == 0).then(|| "right".into()), wrap: i % 7 == 0, ..Default::default() },
                    locked: i % 6 != 0,
                    hidden: i % 11 == 0,
                    pivot_button: false,
                };
                let got = s.add(&fmt);
                let expected = match linear_xfs.iter().position(|x| x == &fmt) {
                    Some(idx) => idx as u32,
                    None => {
                        linear_xfs.push(fmt.clone());
                        (linear_xfs.len() - 1) as u32
                    }
                };
                assert_eq!(got, expected, "style index mismatch at round={round} i={i}");
                if round == 0 {
                    assigned.push((got, fmt));
                }

                let dxf =
                    Dxf { bold: Some(i % 2 == 0), fill: Some(Color::rgb(Rgb((i * 13) as u8, (i * 7) as u8, 0x40))), ..Default::default() };
                let got_dxf = s.add_dxf(&dxf);
                let expected_dxf = match linear_dxfs.iter().position(|x| x == &dxf) {
                    Some(idx) => idx,
                    None => {
                        linear_dxfs.push(dxf.clone());
                        linear_dxfs.len() - 1
                    }
                };
                assert_eq!(got_dxf, expected_dxf, "dxf index mismatch at round={round} i={i}");
            }
        }
        assert!(s.xf_index.built && s.font_index.built && s.fill_index.built && s.dxf_index.built);
        assert!(s.num_fmt_by_code.built && !s.num_fmt_by_id.is_empty());

        // Verify XML count attributes and full parse round-trip.
        let bytes = s.doc.to_bytes();
        let reparsed = StyleSheet::parse(office_core::xml::parse(&bytes).unwrap());
        assert_eq!(reparsed.len(), linear_xfs.len());
        assert_eq!(reparsed.dxf_count(), linear_dxfs.len());
        for (idx, fmt) in &assigned {
            // Note: read_font filters size <= 0.0 to None, so compare against s.format(*idx) for size > 0.
            if fmt.font.size.is_some_and(|sz| sz > 0.0) {
                assert_eq!(reparsed.format(*idx), *fmt, "round-trip mismatch at style {idx}");
            }
        }
        for (idx, dxf) in linear_dxfs.iter().enumerate() {
            assert_eq!(reparsed.dxf(idx), Some(dxf));
        }

        // NaN font size never falsely deduplicates (matching PartialEq where NaN != NaN).
        let nan_fmt = CellFormat { font: Font { size: Some(f64::NAN), ..Default::default() }, ..CellFormat::default() };
        let a = s.add(&nan_fmt);
        let b = s.add(&nan_fmt);
        assert_ne!(a, b);
    }

    #[test]
    fn hash_dedup_returns_first_match_when_xml_has_duplicates() {
        let mut s = StyleSheet::new_default();
        // Force 10 distinct fonts, then duplicate font #2 directly into the vec before building index.
        let mut target = Font::default();
        for i in 1..=10u32 {
            let f = CellFormat {
                font: Font { name: Some(format!("Font{i}")), size: Some(10.0 + i as f64), ..Default::default() },
                ..CellFormat::default()
            };
            if i == 2 {
                target = f.font.clone();
            }
            s.add(&f);
        }
        let xml = s.doc.to_bytes();
        // Inject a duplicate of Font2 at the end of <fonts> and parse fresh.
        let mut parsed_doc = office_core::xml::parse(&xml).unwrap();
        parsed_doc.root.child_mut(ns::X, "fonts").unwrap().children.push(Node::Element(write_font(&target)));
        let mut s2 = StyleSheet::parse(parsed_doc);
        let first_idx = s2.fonts.iter().position(|f| f == &target).unwrap();
        let last_idx = s2.fonts.iter().rposition(|f| f == &target).unwrap();
        assert_ne!(first_idx, last_idx);
        let added = s2.add(&CellFormat { font: target, ..CellFormat::default() });
        assert_eq!(s2.xfs[added as usize].font, first_idx, "must return first matching font index");
    }
}
