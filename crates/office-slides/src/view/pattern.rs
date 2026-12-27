//! Pattern fills: two colors in an 8 by 8 pattern, repeated.

use office_core::drawing::{Color, Rgba};
use office_core::xml::{ns, Element};
use office_engine::display::{r, Item, Layer};

use super::fills::{themed, Area};
use super::outline::text;
use super::text::Paint;

/// The patterns there are.
pub(super) fn names() -> impl Iterator<Item = &'static str> {
    PATTERNS.iter().map(|(name, _)| *name)
}

/// DrawingML's patterns, a byte for each row and its highest bit at the left. They're the hatches of
/// Windows' GDI+, which Office draws them with, as gowemf (MIT, Miguel Eduardo Gil Biraud,
/// https://github.com/mgilbir/gowemf) measured them there.
const PATTERNS: [(&str, [u8; 8]); 54] = [
    ("cross", [0xff, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80]),
    ("dashDnDiag", [0x00, 0x00, 0x88, 0x44, 0x22, 0x11, 0x00, 0x00]),
    ("dashHorz", [0xf0, 0x00, 0x00, 0x00, 0x0f, 0x00, 0x00, 0x00]),
    ("dashUpDiag", [0x00, 0x00, 0x11, 0x22, 0x44, 0x88, 0x00, 0x00]),
    ("dashVert", [0x80, 0x80, 0x80, 0x80, 0x08, 0x08, 0x08, 0x08]),
    ("diagBrick", [0x01, 0x02, 0x04, 0x08, 0x18, 0x24, 0x42, 0x81]),
    ("diagCross", [0x81, 0x42, 0x24, 0x18, 0x18, 0x24, 0x42, 0x81]),
    ("divot", [0x00, 0x10, 0x08, 0x10, 0x00, 0x80, 0x01, 0x80]),
    ("dkDnDiag", [0xcc, 0x66, 0x33, 0x99, 0xcc, 0x66, 0x33, 0x99]),
    ("dkHorz", [0xff, 0xff, 0x00, 0x00, 0xff, 0xff, 0x00, 0x00]),
    ("dkUpDiag", [0x33, 0x66, 0xcc, 0x99, 0x33, 0x66, 0xcc, 0x99]),
    ("dkVert", [0xcc, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc]),
    ("dnDiag", [0x80, 0x40, 0x20, 0x10, 0x08, 0x04, 0x02, 0x01]),
    ("dotDmnd", [0x80, 0x00, 0x22, 0x00, 0x08, 0x00, 0x22, 0x00]),
    ("dotGrid", [0xaa, 0x00, 0x80, 0x00, 0x80, 0x00, 0x80, 0x00]),
    ("horz", [0xff, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]),
    ("horzBrick", [0xff, 0x80, 0x80, 0x80, 0xff, 0x08, 0x08, 0x08]),
    ("lgCheck", [0xf0, 0xf0, 0xf0, 0xf0, 0x0f, 0x0f, 0x0f, 0x0f]),
    ("lgConfetti", [0xb1, 0x30, 0x03, 0x1b, 0xd8, 0xc0, 0x0c, 0x8d]),
    ("lgGrid", [0xff, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80]),
    ("ltDnDiag", [0x88, 0x44, 0x22, 0x11, 0x88, 0x44, 0x22, 0x11]),
    ("ltHorz", [0xff, 0x00, 0x00, 0x00, 0xff, 0x00, 0x00, 0x00]),
    ("ltUpDiag", [0x11, 0x22, 0x44, 0x88, 0x11, 0x22, 0x44, 0x88]),
    ("ltVert", [0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88]),
    ("narHorz", [0xff, 0x00, 0xff, 0x00, 0xff, 0x00, 0xff, 0x00]),
    ("narVert", [0x55, 0x55, 0x55, 0x55, 0x55, 0x55, 0x55, 0x55]),
    ("openDmnd", [0x82, 0x44, 0x28, 0x10, 0x28, 0x44, 0x82, 0x01]),
    ("pct10", [0x80, 0x00, 0x08, 0x00, 0x80, 0x00, 0x08, 0x00]),
    ("pct20", [0x88, 0x00, 0x22, 0x00, 0x88, 0x00, 0x22, 0x00]),
    ("pct25", [0x88, 0x22, 0x88, 0x22, 0x88, 0x22, 0x88, 0x22]),
    ("pct30", [0xaa, 0x44, 0xaa, 0x11, 0xaa, 0x44, 0xaa, 0x11]),
    ("pct40", [0xaa, 0x55, 0xaa, 0x51, 0xaa, 0x55, 0xaa, 0x15]),
    ("pct5", [0x80, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00]),
    ("pct50", [0xaa, 0x55, 0xaa, 0x55, 0xaa, 0x55, 0xaa, 0x55]),
    ("pct60", [0xee, 0x55, 0xbb, 0x55, 0xee, 0x55, 0xbb, 0x55]),
    ("pct70", [0x77, 0xdd, 0x77, 0xdd, 0x77, 0xdd, 0x77, 0xdd]),
    ("pct75", [0x77, 0xff, 0xdd, 0xff, 0x77, 0xff, 0xdd, 0xff]),
    ("pct80", [0xef, 0xff, 0xfe, 0xff, 0xef, 0xff, 0xfe, 0xff]),
    ("pct90", [0xff, 0xff, 0xff, 0xf7, 0xff, 0xff, 0xff, 0x7f]),
    ("plaid", [0xaa, 0x55, 0xaa, 0x55, 0xf0, 0xf0, 0xf0, 0xf0]),
    ("shingle", [0x03, 0x84, 0x48, 0x30, 0x0c, 0x02, 0x01, 0x01]),
    ("smCheck", [0x99, 0x66, 0x66, 0x99, 0x99, 0x66, 0x66, 0x99]),
    ("smConfetti", [0x80, 0x08, 0x40, 0x02, 0x10, 0x01, 0x20, 0x04]),
    ("smGrid", [0xff, 0x88, 0x88, 0x88, 0xff, 0x88, 0x88, 0x88]),
    ("solidDmnd", [0x10, 0x38, 0x7c, 0xfe, 0x7c, 0x38, 0x10, 0x00]),
    ("sphere", [0x77, 0x89, 0x8f, 0x8f, 0x77, 0x98, 0xf8, 0xf8]),
    ("trellis", [0xff, 0x66, 0xff, 0x99, 0xff, 0x66, 0xff, 0x99]),
    ("upDiag", [0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80]),
    ("vert", [0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80]),
    ("wave", [0x00, 0x18, 0x25, 0xc0, 0x00, 0x18, 0x25, 0xc0]),
    ("wdDnDiag", [0xc1, 0xe0, 0x70, 0x38, 0x1c, 0x0e, 0x07, 0x83]),
    ("wdUpDiag", [0x83, 0x07, 0x0e, 0x1c, 0x38, 0x70, 0xe0, 0xc1]),
    ("weave", [0x88, 0x54, 0x22, 0x45, 0x88, 0x14, 0x22, 0x51]),
    ("zigZag", [0x81, 0x42, 0x24, 0x18, 0x81, 0x42, 0x24, 0x18]),
];

/// How big one of a pattern's dots is: a point, as in the PDFs PowerPoint makes (measured by
/// https://github.com/yukiyokotani/office-open-xml-viewer).
const DOT: f64 = 4.0 / 3.0;

/// How many patterns across and down are drawn as one, to be 32 pixels big. WebKit shows lines between
/// tiles that don't end on a whole one.
const TIMES: usize = 3;
const TILE: f64 = (8 * TIMES) as f64 * DOT;

#[derive(Clone, Debug, PartialEq)]
pub struct Pattern {
    dots: [u8; 8],
    front: Rgba,
    back: Rgba,
}

impl Pattern {
    /// Reads an `a:pattFill`. `with` is the color a theme's is used with.
    pub fn parse(paint: &Paint, xml: &Element, with: Option<&Color>) -> Option<Pattern> {
        let name = xml.attr("prst")?;
        let dots = PATTERNS[PATTERNS.binary_search_by_key(&name, |(n, _)| n).ok()?].1;
        let color = |which: &str, none: &str| {
            let own = xml
                .child(ns::A, which)
                .and_then(Color::in_drawingml)
                .unwrap_or_else(|| Color::rgb(office_core::drawing::Rgb::parse(none).unwrap()));
            paint.color(&themed(own, with))
        };
        Some(Pattern { dots, front: color("fgClr", "000000"), back: color("bgClr", "FFFFFF") })
    }

    pub fn shaded(&self, shade: impl Fn(Rgba) -> Rgba) -> Pattern {
        Pattern { dots: self.dots, front: shade(self.front), back: shade(self.back) }
    }

    /// One color for all of it: as it looks from far away.
    pub fn average(&self) -> Rgba {
        let share = self.dots.iter().map(|d| d.count_ones()).sum::<u32>() as f64 / 64.0;
        let mix = |a: f64, b: f64| b + (a - b) * share;
        let ch = |a: u8, b: u8| mix(a as f64, b as f64).round() as u8;
        let (f, b) = (self.front, self.back);
        Rgba {
            rgb: office_core::drawing::Rgb(ch(f.rgb.0, b.rgb.0), ch(f.rgb.1, b.rgb.1), ch(f.rgb.2, b.rgb.2)),
            alpha: mix(f.alpha, b.alpha),
        }
    }

    /// Has `layer` fill the text in it with the pattern, from `past` in from its edges.
    pub fn ink(&self, layer: &mut Layer, past: f64) {
        layer.ink = Some((self.front.css(), past));
        layer.behind = Some(self.back.css());
        layer.path = Some(self.outline());
        layer.tile = TILE;
    }

    /// The pattern over `a`, and whether it reaches past it. It stays level when the shape turns.
    pub fn items(&self, a: &Area) -> (Vec<Item>, bool) {
        if a.turned() {
            (vec![a.level(|a| self.over(a))], true)
        } else {
            (self.over(a), false)
        }
    }

    fn over(&self, a: &Area) -> Vec<Item> {
        let fill = |x: f64, y: f64, c: Rgba| Item::Rect { x: r(x), y: r(y), w: r(a.w), h: r(a.h), fill: Some(c.css()) };
        let front = Layer {
            x: r(a.x),
            y: r(a.y),
            w: r(a.w),
            h: r(a.h),
            path: Some(self.outline()),
            tile: TILE,
            items: vec![fill(0.0, 0.0, self.front)],
            ..Default::default()
        };
        vec![fill(a.x, a.y, self.back), Item::Layer(Box::new(front))]
    }

    /// The dots of a tile as an outline.
    fn outline(&self) -> String {
        let mut out = String::new();
        for y in 0..8 * TIMES {
            let on = |x: usize| x < 8 * TIMES && self.dots[y % 8] & (0x80 >> (x % 8)) != 0;
            let mut x = 0;
            while x < 8 * TIMES {
                let from = x;
                while on(x) {
                    x += 1;
                }
                if x > from {
                    out += &text("M~ ~H~V~H~Z", &[from, y, x, y + 1, from].map(|v| v as f64 * DOT), &[]);
                }
                x += 1;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_can_be_found_by_name() {
        assert!(PATTERNS.windows(2).all(|p| p[0].0 < p[1].0));
        let black = Rgba { rgb: office_core::drawing::Rgb::BLACK, alpha: 1.0 };
        let white = Rgba { rgb: office_core::drawing::Rgb(255, 255, 255), alpha: 1.0 };
        let at = |name: &str| {
            let dots = PATTERNS.iter().find(|p| p.0 == name).unwrap().1;
            Pattern { dots, front: black, back: white }
        };
        assert_eq!(at("horz").outline(), "M0 0H32V1.33H0ZM0 10.67H32V12H0ZM0 21.33H32V22.67H0Z");
        assert!(at("pct5").outline().starts_with("M0 0H1.33V1.33H0ZM10.67 0H12V1.33H10.67Z"));
        assert_eq!(at("pct5").outline().matches('M').count(), 2 * 9);
        assert_eq!(at("pct50").average().rgb.0, 128);
    }
}
