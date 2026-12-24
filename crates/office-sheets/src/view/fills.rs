//! What a cell is filled with: a color, one of Excel's patterns or a gradient. The app's pages, its
//! canvas and its PDF writer all draw what this makes, which is what a slide's fills are made of.

use std::fmt::Write;

use office_core::drawing::{Color, Rgb, Rgba};
use office_core::formats::xlsx::read_color;
use office_core::model::Document;
use office_core::xml::{ns, parse_element};
use office_engine::display::{r, Item, Layer};

use crate::CellFormat;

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
    let number = |k: &str| el.attr(k).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite()).unwrap_or(0.0);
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
        return Some(CellFill::Linear(linear(number("degree") + 90.0, stops.iter().map(|s| (s.0, s.1.as_str())))));
    }
    let [l, t, rr, b] = ["left", "top", "right", "bottom"].map(|k| number(k).clamp(0.0, 1.0));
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
                out.push(Item::Group {
                    x: r(x),
                    y: r(y),
                    w: r(w),
                    h: r(h),
                    rot: 0.0,
                    fh: false,
                    fv: false,
                    clip: true,
                    id: None,
                    items: vec![rect(0.0, 0.0, w, h, back), Item::Layer(Box::new(front))],
                });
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
