//! What a cell is filled with: a color, one of Excel's patterns or a gradient. The app's pages, its
//! canvas and its PDF writer all draw what this makes, which is what a slide's fills are made of.

use std::fmt::Write;

use office_core::drawing::{look, Color, ColorBase, Rgb, Rgba};
use office_core::formats::xlsx::{read_color, write_color};
use office_core::model::Document;
use office_core::xml::{ns, parse_element, Element};
use office_engine::display::{r, Item, Layer};
use serde::{Deserialize, Serialize};

use super::repeat::clip;
use crate::{CellFormat, Fill};

/// Excel's patterns, a byte for each row and its highest bit at the left. How much of each is dots
/// agrees with the shares LibreOffice's import mixes their two colors by (`stylesbuffer.cxx`).
const PATTERNS: [(&str, [u8; 8]); 17] = [
    ("darkDown", [0xcc, 0x66, 0x33, 0x99, 0xcc, 0x66, 0x33, 0x99]),
    ("darkGray", [0x77, 0xdd, 0x77, 0xdd, 0x77, 0xdd, 0x77, 0xdd]),
    ("darkGrid", [0xcc, 0xcc, 0x33, 0x33, 0xcc, 0xcc, 0x33, 0x33]),
    ("darkHorizontal", [0xff, 0xff, 0x00, 0x00, 0xff, 0xff, 0x00, 0x00]),
    ("darkTrellis", [0xff, 0x66, 0xff, 0x99, 0xff, 0x66, 0xff, 0x99]),
    ("darkUp", [0x33, 0x66, 0xcc, 0x99, 0x33, 0x66, 0xcc, 0x99]),
    ("darkVertical", [0xcc, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc]),
    ("gray0625", [0x80, 0x00, 0x08, 0x00, 0x80, 0x00, 0x08, 0x00]),
    ("gray125", [0x88, 0x00, 0x22, 0x00, 0x88, 0x00, 0x22, 0x00]),
    ("lightDown", [0x88, 0x44, 0x22, 0x11, 0x88, 0x44, 0x22, 0x11]),
    ("lightGray", [0x88, 0x22, 0x88, 0x22, 0x88, 0x22, 0x88, 0x22]),
    ("lightGrid", [0xff, 0x88, 0x88, 0x88, 0xff, 0x88, 0x88, 0x88]),
    ("lightHorizontal", [0xff, 0x00, 0x00, 0x00, 0xff, 0x00, 0x00, 0x00]),
    ("lightTrellis", [0x88, 0x55, 0x22, 0x55, 0x88, 0x55, 0x22, 0x55]),
    ("lightUp", [0x11, 0x22, 0x44, 0x88, 0x11, 0x22, 0x44, 0x88]),
    ("lightVertical", [0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88]),
    ("mediumGray", [0xaa, 0x55, 0xaa, 0x55, 0xaa, 0x55, 0xaa, 0x55]),
];

/// A pattern's size in pixels: a dot is one.
const TILE: f64 = 8.0;

type Stop = (f64, String);

pub(super) enum CellFill {
    Color(String),
    /// The dots' outline, and the colors in front and behind.
    Pattern(String, String, String),
    /// Across at an angle, as CSS counts it.
    Linear(String),
    /// Out from a box in the cell (its left, top, right and bottom, as shares of the cell).
    Path(Vec<Stop>, [f64; 4]),
}

/// What the format fills a cell with, if it's anything.
pub(super) fn read(doc: &Document, f: &CellFormat) -> Option<CellFill> {
    if f.fill.is_none() {
        return None;
    }
    let css = |c: &Color| c.resolve(&|n| doc.theme.as_ref()?.scheme_color(n)).css();
    let (front, back) = (f.fill.fg.as_ref(), f.fill.bg.as_ref());
    if let Some(xml) = &f.fill.gradient {
        return gradient(xml, css);
    }
    if let Ok(i) = PATTERNS.binary_search_by_key(&f.fill.pattern.as_str(), |p| p.0) {
        let or = |c: Option<&Color>, or: Rgb| c.map_or_else(|| Rgba { rgb: or, alpha: 1.0 }.css(), css);
        return Some(CellFill::Pattern(outline(PATTERNS[i].1), or(front, Rgb::BLACK), or(back, Rgb(255, 255, 255))));
    }
    front.or(back).map(|c| CellFill::Color(css(c)))
}

fn gradient(xml: &str, css: impl Fn(&Color) -> String) -> Option<CellFill> {
    let el = parse_element(xml).ok()?;
    let mut stops: Vec<Stop> = el
        .children_named(ns::X, "stop")
        // More than Excel writes.
        .take(256)
        .filter_map(|s| Some((s.attr("position")?.parse::<f64>().ok()?.clamp(0.0, 1.0), css(&read_color(s.child(ns::X, "color")?)?))))
        .collect();
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    if stops.len() < 2 {
        return stops.pop().map(|s| CellFill::Color(s.1));
    }
    if el.attr("type") != Some("path") {
        return Some(CellFill::Linear(linear(number(&el, "degree") + 90.0, stops.iter().map(|s| (s.0, s.1.as_str())))));
    }
    let [l, t, rr, b] = ["left", "top", "right", "bottom"].map(|k| number(&el, k).clamp(0.0, 1.0));
    Some(CellFill::Path(stops, [l, t, rr.max(l), b.max(t)]))
}

fn linear<'a>(angle: f64, stops: impl Iterator<Item = (f64, &'a str)>) -> String {
    let mut out = format!("linear-gradient({}deg", r(angle.rem_euclid(360.0)));
    for (at, color) in stops {
        let _ = write!(out, ", {color} {}%", r(at * 100.0));
    }
    out + ")"
}

/// A pattern's dots as an outline.
fn outline(dots: [u8; 8]) -> String {
    let mut out = String::new();
    for (y, row) in dots.into_iter().enumerate() {
        let on = |x: usize| x < 8 && row & (0x80 >> x) != 0;
        let mut x = 0;
        while x < 8 {
            let from = x;
            while on(x) {
                x += 1;
            }
            if x > from {
                let _ = write!(out, "M{from} {y}H{x}V{}H{from}Z", y + 1);
            }
            x += 1;
        }
    }
    out
}

impl CellFill {
    /// Fills the cell at (`x`, `y`), `w` by `h`.
    pub fn paint(&self, (x, y, w, h): (f64, f64, f64, f64), out: &mut Vec<Item>) {
        let rect = |x: f64, y: f64, w: f64, h: f64, fill: &str| Item::Rect { x: r(x), y: r(y), w: r(w), h: r(h), fill: Some(fill.into()) };
        match self {
            CellFill::Color(css) | CellFill::Linear(css) => out.push(rect(x, y, w, h, css)),
            CellFill::Pattern(dots, front, back) => {
                // It starts at the sheet's corner, so it goes on from one cell to the next.
                let (dx, dy) = (x % TILE, y % TILE);
                let front = Layer {
                    x: r(-dx),
                    y: r(-dy),
                    w: r(w + dx),
                    h: r(h + dy),
                    path: Some(dots.clone()),
                    tile: TILE,
                    items: vec![rect(0.0, 0.0, w + dx, h + dy, front)],
                    ..Default::default()
                };
                out.push(clip((x, y, w, h), vec![rect(0.0, 0.0, w, h, back), Item::Layer(Box::new(front))]));
            }
            CellFill::Path(stops, [left, top, right, bottom]) => {
                // Across for the sides, then over it down from the top and up from the bottom. They meet
                // along the diagonals.
                let sides = |angle: f64, lo: f64, hi: f64| {
                    let before = stops.iter().rev().map(move |s| (lo * (1.0 - s.0), s.1.as_str()));
                    linear(angle, before.chain(stops.iter().map(move |s| (hi + (1.0 - hi) * s.0, s.1.as_str()))))
                };
                let (x0, x1, y0, y1) = (r(w * left), r(w * right), r(h * top), r(h * bottom));
                let (w, h) = (r(w), r(h));
                out.push(rect(x, y, w, h, &sides(90.0, *left, *right)));
                out.push(Item::Layer(Box::new(Layer {
                    x: r(x),
                    y: r(y),
                    w,
                    h,
                    path: Some(format!("M0 0H{w}L{x1} {y0}H{x0}ZM0 {h}H{w}L{x1} {y1}H{x0}Z")),
                    items: vec![rect(0.0, 0.0, w, h, &sides(180.0, *top, *bottom))],
                    ..Default::default()
                })));
            }
        }
    }
}

/// A gradient as the inspector shows and gives it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CellGradient {
    /// How far along each color is, in percent, and the color.
    pub stops: Vec<(f64, String)>,
    /// Clockwise from left to right.
    pub angle: f64,
    /// What it goes out from in place of that: `center`, or a corner (`tl`, `tr`, `bl`, `br`).
    pub from: Option<String>,
}

/// A color someone picked: `RRGGBB`, or one of the theme's with its name (`8FAADC@accent1+40`).
/// `None` for the automatic one.
pub(super) fn picked(text: &str) -> Option<Color> {
    let mut color = look::said(text)?;
    // A cell's colors are never clear.
    color.transforms.retain(|t| !t.kind.starts_with("alpha"));
    if let ColorBase::Scheme { name } = &mut color.base {
        // As they're called when they're read.
        let own = match name.as_str() {
            "tx1" => "dk1",
            "bg1" => "lt1",
            "tx2" => "dk2",
            "bg2" => "lt2",
            _ => return Some(color),
        };
        *name = own.into();
    }
    Some(color)
}

/// What [`picked`] reads as this color. Excel's tints are a hair off the whole percents it offers
/// (0.39997558519241921).
pub(super) fn say(doc: &Document, color: &Color) -> String {
    let shown = color.resolve(&|n| doc.theme.as_ref()?.scheme_color(n));
    let mut color = color.clone();
    for t in color.transforms.iter_mut().filter(|t| t.kind.starts_with("lum")) {
        t.value = (t.value + 500) / 1000 * 1000;
    }
    look::say(&color, shown)
}

/// A pattern's name and its colors in front and behind, for a cell filled with one.
pub(super) fn pattern_of(doc: &Document, fill: &Fill) -> Option<(String, String, String)> {
    PATTERNS.binary_search_by_key(&fill.pattern.as_str(), |p| p.0).ok()?;
    let or = |c: &Option<Color>, or: &str| c.as_ref().map_or_else(|| or.to_string(), |c| say(doc, c));
    Some((fill.pattern.clone(), or(&fill.fg, "#000000"), or(&fill.bg, "#FFFFFF")))
}

pub(super) fn set_pattern(fill: &mut Fill, (name, front, back): &(String, String, String)) {
    if PATTERNS.binary_search_by_key(&name.as_str(), |p| p.0).is_ok() {
        *fill = Fill { pattern: name.clone(), fg: picked(front), bg: picked(back), gradient: None };
    }
}

const SIDES: [&str; 4] = ["left", "right", "top", "bottom"];

/// Where each start is, as shares of the cell from its left and its top. A file can have any other,
/// which goes for the nearest.
const STARTS: [(&str, f64, f64); 5] = [("center", 0.5, 0.5), ("tl", 0.0, 0.0), ("tr", 1.0, 0.0), ("bl", 0.0, 1.0), ("br", 1.0, 1.0)];

fn number(el: &Element, k: &str) -> f64 {
    el.attr(k).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite()).unwrap_or(0.0)
}

fn start_of(el: &Element) -> Option<&'static str> {
    if el.attr("type") != Some("path") {
        return None;
    }
    let [left, right, top, bottom] = SIDES.map(|k| number(el, k));
    let far = |s: &(&str, f64, f64)| ((left + right) / 2.0 - s.1).abs() + ((top + bottom) / 2.0 - s.2).abs();
    STARTS.iter().min_by(|a, b| far(a).total_cmp(&far(b))).map(|s| s.0)
}

pub(super) fn gradient_of(doc: &Document, fill: &Fill) -> Option<CellGradient> {
    let el = parse_element(fill.gradient.as_ref()?).ok()?;
    let stops = el.children_named(ns::X, "stop").take(256);
    let stop = |s: &Element| Some((r(number(s, "position") * 100.0), say(doc, &read_color(s.child(ns::X, "color")?)?)));
    let mut stops: Vec<_> = stops.filter_map(stop).collect();
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    (stops.len() > 1).then(|| CellGradient {
        stops,
        angle: number(&el, "degree").rem_euclid(360.0),
        from: start_of(&el).map(str::to_string),
    })
}

pub(super) fn set_gradient(fill: &mut Fill, g: &CellGradient) {
    let mut el = Element::new(ns::X, "gradientFill");
    if let Some(from) = &g.from {
        el.set_attr("", "type", "path");
        // One whose colors change keeps the box it starts from.
        let own = fill.gradient.as_ref().and_then(|x| parse_element(x).ok()).filter(|own| start_of(own) == Some(from));
        let start = STARTS.iter().find(|s| s.0 == from).unwrap_or(&STARTS[0]);
        for (k, at) in SIDES.into_iter().zip([start.1, start.1, start.2, start.2]) {
            let at = own.as_ref().map_or_else(|| Some(r(at).to_string()), |o| o.attr(k).map(str::to_string));
            if let Some(at) = at.filter(|v| v != "0") {
                el.set_attr("", k, at);
            }
        }
    } else if g.angle != 0.0 {
        el.set_attr("", "degree", r(g.angle.rem_euclid(360.0)).to_string());
    }
    let mut stops: Vec<_> = g.stops.iter().collect();
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (at, color) in stops {
        let Some(color) = picked(color) else { return };
        let position = office_core::model::format_number((at / 100.0).clamp(0.0, 1.0));
        el.push(Element::new(ns::X, "stop").with_attr("", "position", position).with_child(write_color(&color)));
    }
    if g.stops.len() > 1 {
        *fill = Fill { pattern: "none".into(), gradient: Some(el.to_xml_string()), ..Default::default() };
    }
}

#[cfg(test)]
mod tests {
    use super::super::{FormatPatch, SheetsView};
    use super::*;
    use office_core::model::{CellRef, Range};

    fn view() -> SheetsView {
        let mut v = SheetsView::blank(office_core::model::Kind::Sheets);
        v.set_input(0, CellRef::new(0, 0), "Total");
        v
    }

    const A1: Range = Range { start: CellRef { row: 0, col: 0 }, end: CellRef { row: 0, col: 0 } };

    /// The style sheet as it's saved.
    fn styles(v: &mut SheetsView) -> String {
        let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
        String::from_utf8(pkg.part("xl/styles.xml").unwrap().to_vec()).unwrap()
    }

    #[test]
    fn theme_colors_are_saved_as_excel_does() {
        let mut v = view();
        let patch = FormatPatch {
            color: Some("FFFFFF@bg1".into()),
            fill: Some("#8FAADC@accent1+40".into()),
            borders: Some("all".into()),
            border_color: Some("7F7F7F@tx1+50".into()),
            ..Default::default()
        };
        v.format(0, A1, &patch);
        let xml = styles(&mut v);
        for part in [r#"<color theme="0"/>"#, r#"<fgColor theme="4" tint="0.4"/>"#, r#"<color theme="1" tint="0.5"/>"#] {
            assert!(xml.contains(part), "{part} in {xml}");
        }
        let info = SheetsView::open(&v.save().unwrap(), "Book.xlsx").unwrap().cell_info(0, A1.start);
        assert!(info.fill.unwrap().ends_with("@accent1+40"));
        assert!(info.border_color.unwrap().ends_with("@dk1+50"));
        // Excel's own tint for the same.
        let excel = read_color(&parse_element(&format!(r#"<color xmlns="{}" theme="4" tint="0.39997558519241921"/>"#, ns::X)).unwrap());
        assert!(say(&v.doc, &excel.unwrap()).ends_with("@accent1+40"));
    }

    #[test]
    fn gradients_and_patterns_go_in_and_come_back() {
        let mut v = view();
        let stops = vec![(0.0, "#FFFFFF".to_string()), (100.0, "#FF0000".to_string())];
        for (angle, from) in [(90.0, None), (0.0, Some("br".to_string())), (0.0, Some("center".to_string()))] {
            let g = CellGradient { stops: stops.clone(), angle, from };
            v.format(0, A1, &FormatPatch { gradient: Some(g.clone()), ..Default::default() });
            let again = SheetsView::open(&v.save().unwrap(), "Book.xlsx").unwrap();
            assert_eq!(again.cell_info(0, A1.start).gradient, Some(g));
        }
        let xml = styles(&mut v);
        let part = r#"<gradientFill type="path" left="0.5" right="0.5" top="0.5" bottom="0.5"><stop position="0"><color rgb="FFFFFFFF"/>"#;
        assert!(xml.contains(part), "{xml}");
        let p = ("lightUp".to_string(), "#FF0000".to_string(), "#FFFF00".to_string());
        v.format(0, A1, &FormatPatch { pattern: Some(p.clone()), ..Default::default() });
        let info = v.cell_info(0, A1.start);
        assert_eq!((info.pattern, info.gradient, info.fill), (Some(p), None, None));
        v.undo();
        assert!(v.cell_info(0, A1.start).gradient.is_some());
    }

    #[test]
    fn a_gradient_keeps_its_box_when_its_colors_change() {
        let xml = format!(
            r#"<gradientFill xmlns="{}" type="path" left="0.2" right="0.8" top="0.3" bottom="0.7"><stop position="0"><color rgb="FFFFFFFF"/></stop><stop position="1"><color rgb="FF000000"/></stop></gradientFill>"#,
            ns::X
        );
        let mut fill = Fill { pattern: "none".into(), gradient: Some(xml), ..Default::default() };
        let mut g = gradient_of(&view().doc, &fill).unwrap();
        assert_eq!(g.from.as_deref(), Some("center"));
        g.stops[1].1 = "#FF0000".into();
        set_gradient(&mut fill, &g);
        let now = fill.gradient.clone().unwrap();
        assert!(now.contains(r#"left="0.2" right="0.8" top="0.3" bottom="0.7""#) && now.contains("FFFF0000"), "{now}");
        g.from = Some("tl".into());
        set_gradient(&mut fill, &g);
        assert!(!fill.gradient.unwrap().contains("left="));
    }

    #[test]
    fn diagonals_and_shrinking_turn_on_and_off() {
        let mut v = view();
        let set = |v: &mut SheetsView, patch: FormatPatch| {
            v.format(0, A1, &patch);
            v.cell_info(0, A1.start)
        };
        set(&mut v, FormatPatch { diagonal_up: Some(true), border_color: Some("FF0000".into()), ..Default::default() });
        let both = set(&mut v, FormatPatch { diagonal_down: Some(true), ..Default::default() });
        assert!(both.diagonal_up && both.diagonal_down && both.border_color.as_deref() == Some("#FF0000"));
        let blue = set(&mut v, FormatPatch { diagonal_down: Some(true), border_color: Some("0000FF".into()), ..Default::default() });
        assert_eq!(blue.border_color.as_deref(), Some("#0000FF"), "a color goes on both");
        assert!(styles(&mut v).contains(r#"<border diagonalUp="1" diagonalDown="1">"#));
        set(&mut v, FormatPatch { diagonal_up: Some(false), ..Default::default() });
        let none = set(&mut v, FormatPatch { diagonal_down: Some(false), ..Default::default() });
        assert!(!none.diagonal_up && !none.diagonal_down && none.border_color.is_none());

        let wrapped = set(&mut v, FormatPatch { wrap: Some(true), ..Default::default() });
        let shrunk = set(&mut v, FormatPatch { shrink: Some(true), ..Default::default() });
        assert!(wrapped.wrap && !shrunk.wrap && shrunk.shrink);
        assert!(!set(&mut v, FormatPatch { wrap: Some(true), ..Default::default() }).shrink);
    }
}
