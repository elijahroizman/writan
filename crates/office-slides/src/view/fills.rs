//! Fills that are more than one color. A gradient is worked out for the box it covers and drawn as
//! rectangles with a CSS gradient, which the app's pages, its canvas and its PDF writer all draw;
//! whoever draws a shape shows them through its outline.

use office_core::drawing::{Color, ColorBase, Rgba};
use office_core::xml::{ns, Element};
use office_engine::display::{r, Item, Layer};
use office_engine::geometry::PathFill;

use super::blip::{Found, Owner, Picture};
use super::outline::text;
use super::pattern::Pattern;
use super::text::Paint;

/// A theme's color with the one it's used with in place of `phClr`.
pub fn themed(c: Color, with: Option<&Color>) -> Color {
    match (&c.base, with) {
        (ColorBase::Scheme { name }, Some(with)) if name == "phClr" => {
            let mut out = with.clone();
            out.transforms.extend(c.transforms);
            out
        }
        _ => c,
    }
}

/// An entry of one of the theme's lists of looks (`lnStyleLst`, `fillStyleLst`…), counted from 1.
pub fn theme_look<'a>(paint: &Paint<'a>, list: &str, idx: usize) -> Option<&'a Element> {
    paint.theme()?.format_scheme.as_ref()?.child(ns::A, list)?.elements().nth(idx.checked_sub(1)?)
}

/// The theme's fill a `fillRef` or `bgRef` names: from 1001 it counts its background fills.
pub fn theme_fill<'a>(paint: &Paint<'a>, reference: &Element) -> Option<&'a Element> {
    let idx = reference.attr("idx")?.parse::<usize>().ok()?;
    if idx > 1000 {
        theme_look(paint, "bgFillStyleLst", idx - 1000)
    } else {
        theme_look(paint, "fillStyleLst", idx)
    }
}

/// A color in a gradient, and how far along it is, from 0 to 1.
type Stop = (f64, Rgba);

#[derive(Copy, Clone, Debug, PartialEq)]
enum Shape {
    /// Across, at an angle clockwise from left to right. `scaled` says the angle is a square's, stretched
    /// to the box.
    Linear { angle: f64, scaled: bool },
    /// Out from `to` (the shares of the box to its left, top, right and bottom) to a circle or
    /// rectangle around the box, or to the shape's own outline.
    Path { path: Along, to: [f64; 4] },
}

#[derive(Copy, Clone, Debug, PartialEq)]
enum Along {
    Circle,
    Rect,
    Shape,
}

/// The outline a gradient fills, for the ones that follow it.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Outline {
    Rect,
    Ellipse,
    Other,
}

/// A fill that isn't one color.
#[derive(Clone, Debug, PartialEq)]
pub enum Rich {
    Gradient(Gradient),
    Picture(Picture),
    Pattern(Pattern),
}

impl Rich {
    /// Reads a fill element, if it's one of these. `with` is the color a theme's is used with, and
    /// `owner` says whose pictures it names.
    pub fn parse(paint: &Paint, xml: &Element, with: Option<&Color>, owner: Owner) -> Option<Rich> {
        if !xml.in_ns(ns::A) {
            return None;
        }
        match xml.local.as_str() {
            "gradFill" => Gradient::parse(paint, xml, with).map(Rich::Gradient),
            "pattFill" => Pattern::parse(paint, xml, with).map(Rich::Pattern),
            "blipFill" => Picture::parse(paint, xml, with, owner).map(Rich::Picture),
            _ => None,
        }
    }

    /// Lighter or darker, for a part of a shape that asks for it.
    pub fn shaded(&self, mode: PathFill) -> Rich {
        match self {
            Rich::Gradient(g) => Rich::Gradient(g.shaded(mode)),
            Rich::Picture(p) => Rich::Picture(p.clone()),
            Rich::Pattern(p) => Rich::Pattern(p.shaded(|c| Rgba { rgb: super::draw::shade_rgb(c.rgb, mode), ..c })),
        }
    }

    /// One color for all of it, if it isn't a picture.
    pub fn average(&self) -> Option<Rgba> {
        match self {
            Rich::Gradient(g) => Some(g.average()),
            Rich::Pattern(p) => Some(p.average()),
            Rich::Picture(_) => None,
        }
    }

    /// The fill over `a`, and whether it reaches past it (an outline has to cut it off). `found` is
    /// its picture; one that isn't there draws nothing.
    pub fn items(&self, a: &Area, outline: Outline, found: Option<&Found>) -> (Vec<Item>, bool) {
        match self {
            Rich::Gradient(g) => g.items(a, outline),
            Rich::Pattern(p) => p.items(a),
            Rich::Picture(p) => found.map_or((Vec::new(), false), |f| p.items(a, f)),
        }
    }
}

/// Where a gradient goes: its box, and how the shape it fills is turned and flipped on the slide.
#[derive(Copy, Clone, Debug, Default)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub rot: f64,
    pub flip_h: bool,
    pub flip_v: bool,
}

impl Area {
    /// Whether the shape is turned or flipped.
    pub fn turned(&self) -> bool {
        self.rot != 0.0 || self.flip_h || self.flip_v
    }

    /// What `draw` draws over the box around the turned shape, turned back to be level on the slide.
    pub fn level(&self, draw: impl FnOnce(&Area) -> Vec<Item>) -> Item {
        let (s, c) = self.rot.to_radians().sin_cos();
        let (w, h) = ((self.w * c).abs() + (self.h * s).abs(), (self.w * s).abs() + (self.h * c).abs());
        Item::Group {
            x: r(self.x + (self.w - w) / 2.0),
            y: r(self.y + (self.h - h) / 2.0),
            w: r(w),
            h: r(h),
            rot: r(if self.flip_h != self.flip_v { self.rot } else { -self.rot }),
            fh: self.flip_h,
            fv: self.flip_v,
            clip: false,
            id: None,
            items: draw(&Area { w, h, ..Default::default() }),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    stops: Vec<Stop>,
    shape: Shape,
    /// It turns with the shape it fills, or stays level on the slide.
    turns: bool,
    /// How far its outer edge is from the box's, as shares of the box: less than 0 is outside.
    tile: [f64; 4],
}

/// The most circles a gradient from off its middle is drawn as.
const MAX_STEPS: f64 = 96.0;

impl Gradient {
    /// Reads an `a:gradFill`. `with` is the color a theme's is used with.
    pub fn parse(paint: &Paint, xml: &Element, with: Option<&Color>) -> Option<Gradient> {
        let share = |e: &Element, k: &str| e.attr(k).and_then(percent).unwrap_or(0.0);
        let sides = |e: &Element| ["l", "t", "r", "b"].map(|k| share(e, k));
        let mut stops: Vec<Stop> = xml
            .child(ns::A, "gsLst")?
            .children_named(ns::A, "gs")
            // More than any app writes: each is drawn, and put in order one by one.
            .take(256)
            .filter_map(|g| Some((share(g, "pos").clamp(0.0, 1.0), paint.color(&themed(Color::in_drawingml(g)?, with)))))
            .collect();
        if stops.is_empty() {
            return None;
        }
        // They're nearly always in order already, and are few.
        for i in 1..stops.len() {
            let mut at = i;
            while at > 0 && stops[at - 1].0 > stops[at].0 {
                stops.swap(at - 1, at);
                at -= 1;
            }
        }
        let shape = match xml.child(ns::A, "path") {
            Some(p) => Shape::Path {
                path: match p.attr("path") {
                    Some("circle") => Along::Circle,
                    Some("rect") => Along::Rect,
                    _ => Along::Shape,
                },
                to: p.child(ns::A, "fillToRect").map(sides).unwrap_or([0.5; 4]),
            },
            None => {
                let lin = xml.child(ns::A, "lin");
                let angle = lin.and_then(|l| l.attr("ang")).and_then(|a| a.parse::<f64>().ok()).unwrap_or(0.0) / 60_000.0;
                let scaled = lin.and_then(|l| l.attr("scaled")).and_then(office_core::units::parse_bool).unwrap_or(false);
                Shape::Linear { angle, scaled }
            }
        };
        let turns = xml.attr("rotWithShape").and_then(office_core::units::parse_bool).unwrap_or(true);
        let tile = xml.child(ns::A, "tileRect").map(sides).unwrap_or_default();
        Some(Gradient { stops: ramp(stops), shape, turns, tile })
    }

    /// Lighter or darker, for a part of a shape that asks for it.
    pub fn shaded(&self, mode: PathFill) -> Gradient {
        let stops = self.stops.iter().map(|&(at, c)| (at, Rgba { rgb: super::draw::shade_rgb(c.rgb, mode), ..c })).collect();
        Gradient { stops, ..self.clone() }
    }

    /// One color for all of it: the average along it.
    pub fn average(&self) -> Rgba {
        let first = self.stops[0];
        let last = self.stops[self.stops.len() - 1];
        let mut sum = [0.0; 4];
        let mut add = |c: Rgba, by: f64| {
            for (s, v) in sum.iter_mut().zip([c.rgb.0 as f64, c.rgb.1 as f64, c.rgb.2 as f64, c.alpha]) {
                *s += v * by;
            }
        };
        add(first.1, first.0);
        add(last.1, 1.0 - last.0);
        for pair in self.stops.windows(2) {
            let half = (pair[1].0 - pair[0].0) / 2.0;
            add(pair[0].1, half);
            add(pair[1].1, half);
        }
        let ch = |v: f64| v.round().clamp(0.0, 255.0) as u8;
        Rgba { rgb: office_core::drawing::Rgb(ch(sum[0]), ch(sum[1]), ch(sum[2])), alpha: sum[3].clamp(0.0, 1.0) }
    }

    fn opaque(&self) -> bool {
        self.stops.iter().all(|s| s.1.alpha >= 1.0)
    }

    /// The one color it is, when all its stops are alike.
    pub fn plain(&self) -> Option<Rgba> {
        let first = self.stops[0].1;
        self.stops.iter().all(|s| s.1 == first).then_some(first)
    }

    /// The gradient over a box `w` by `h` as one CSS value for one that's `past` bigger on every side,
    /// where it goes on as it ends. One that follows the box's edges goes out in circles.
    pub fn css(&self, w: f64, h: f64, past: f64) -> String {
        let (w, h) = (w.max(0.01), h.max(0.01));
        let (wide, high) = (w + 2.0 * past, h + 2.0 * past);
        match self.shape {
            Shape::Linear { angle, scaled } => {
                let angle = if scaled { stretched(angle, w, h) } else { angle };
                let k = reach(w, h, angle) / reach(wide, high, angle).max(1e-6);
                linear(angle, self.stops.iter().map(|s| (0.5 + (s.0 - 0.5) * k, s.1)))
            }
            Shape::Path { to, .. } => {
                let (x, y) = (w * focus(to[0], to[2]).clamp(0.0, 1.0), h * focus(to[1], to[3]).clamp(0.0, 1.0));
                let far = x.max(w - x).hypot(y.max(h - y));
                text("radial-gradient(circle ~px at ~px ~px^)", &[far, x + past, y + past], &[&listed(self.stops.iter().copied())])
            }
        }
    }

    /// The gradient over `a`, and whether it reaches past it (its outline has to cut it off).
    pub fn items(&self, a: &Area, outline: Outline) -> (Vec<Item>, bool) {
        if a.w <= 0.0 || a.h <= 0.0 {
            return (Vec::new(), false);
        }
        match self.shape {
            Shape::Linear { angle, scaled } => {
                let angle = if scaled { stretched(angle, a.w, a.h) } else { angle };
                (vec![fill(a.x, a.y, a.w, a.h, self.level(a, angle))], false)
            }
            Shape::Path { path, to } => {
                let [l, t, rr, b] = self.tile;
                let outer = [a.x + a.w * l, a.y + a.h * t, a.x + a.w * (1.0 - rr), a.y + a.h * (1.0 - b)];
                let outer = if outer[2] - outer[0] > 0.5 && outer[3] - outer[1] > 0.5 { outer } else { [a.x, a.y, a.x + a.w, a.y + a.h] };
                match (path, outline) {
                    (Along::Rect, _) | (Along::Shape, Outline::Rect) => {
                        (self.rect(a, to, outer), outer != [a.x, a.y, a.x + a.w, a.y + a.h])
                    }
                    (Along::Shape, Outline::Ellipse) => self.round(a, to, outer, true),
                    // Office does this for a free-form shape, and for most others.
                    _ => self.round(a, to, outer, false),
                }
            }
        }
    }

    /// A linear gradient that stays level on the slide when the shape turns, if it says to.
    fn level(&self, a: &Area, angle: f64) -> String {
        if self.turns || !a.turned() {
            return linear(angle, self.stops.iter().copied());
        }
        // It covers the box around the turned shape.
        let whole = reach(reach(a.w, a.h, a.rot), reach(a.w, a.h, a.rot + 90.0), angle);
        let mut own = angle - a.rot;
        if a.flip_h {
            own = 180.0 - own;
        }
        if a.flip_v {
            own = -own;
        }
        let k = whole / reach(a.w, a.h, own).max(1e-6);
        linear(own, self.stops.iter().map(|s| (0.5 + (s.0 - 0.5) * k, s.1)))
    }

    /// Out from a rectangle to the one around it: across for the sides, then over it down from the
    /// top and up from the bottom.
    fn rect(&self, a: &Area, to: [f64; 4], [x0, y0, x1, y1]: [f64; 4]) -> Vec<Item> {
        // The inner rectangle, inside out for shares that cross.
        let inner = |from: f64, size: f64, near: f64, far: f64, lo: f64, hi: f64| {
            let (p, q) = (from + size * near, from + size * (1.0 - far));
            let (p, q) = if p > q { ((p + q) / 2.0, (p + q) / 2.0) } else { (p, q) };
            (p.clamp(lo, hi), q.clamp(lo, hi))
        };
        let (fx0, fx1) = inner(a.x, a.w, to[0], to[2], x0, x1);
        let (fy0, fy1) = inner(a.y, a.h, to[1], to[3], y0, y1);
        let (w, h) = (x1 - x0, y1 - y0);
        let sides = |lo: f64, hi: f64| {
            let left = self.stops.iter().rev().map(move |s| (lo * (1.0 - s.0), s.1));
            let right = self.stops.iter().map(move |s| (hi + (1.0 - hi) * s.0, s.1));
            left.chain(right)
        };
        let across = fill(x0, y0, w, h, linear(0.0, sides((fx0 - x0) / w, (fx1 - x0) / w)));
        let down = fill(x0, y0, w, h, linear(90.0, sides((fy0 - y0) / h, (fy1 - y0) / h)));
        let show = |d: String, item: Item| {
            Item::Layer(Box::new(Layer { x: 0.0, y: 0.0, w: r(x1), h: r(y1), path: Some(d), items: vec![item], ..Default::default() }))
        };
        let quad = |p: [f64; 8]| text("M~ ~L~ ~L~ ~L~ ~Z", &p, &[]);
        let above = quad([x0, y0, x1, y0, fx1, fy0, fx0, fy0]) + &quad([x0, y1, x1, y1, fx1, fy1, fx0, fy1]);
        // The colors meet along the diagonals. Solid ones go a little under each other there, so
        // what's behind doesn't show between them.
        let (t, b) = if self.opaque() { (-1.0, 1.0) } else { (0.0, 0.0) };
        let beside = quad([x0, y0 + t, fx0, fy0 + t, fx0, fy1 + b, x0, y1 + b])
            + &quad([fx0, fy0 + t, fx1, fy0 + t, fx1, fy1 + b, fx0, fy1 + b])
            + &quad([fx1, fy0 + t, x1, y0 + t, x1, y1 + b, fx1, fy1 + b]);
        vec![show(beside, across), show(above, down)]
    }

    /// Out from a point to the circle around a box, or to the ellipse in it. Office scales the outer
    /// edge toward the point, so for a point off the middle it isn't a gradient CSS can draw: it's
    /// drawn as circles, each a shade on from the one around it.
    fn round(&self, a: &Area, to: [f64; 4], [x0, y0, x1, y1]: [f64; 4], ellipse: bool) -> (Vec<Item>, bool) {
        let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let (rx, ry) = if ellipse {
            ((x1 - x0) / 2.0, (y1 - y0) / 2.0)
        } else {
            let reach = (x1 - x0).hypot(y1 - y0) / 2.0;
            (reach, reach)
        };
        let (px, py) = (a.x + a.w * focus(to[0], to[2]), a.y + a.h * focus(to[1], to[3]));
        if (px - cx).abs() < 0.5 && (py - cy).abs() < 0.5 {
            let shape = text(if ellipse { "ellipse ~px ~px" } else { "circle ~px" }, &[rx, ry], &[]);
            let css = text("radial-gradient(^ at ~px ~px^)", &[cx - a.x, cy - a.y], &[&shape, &listed(self.stops.iter().copied())]);
            return (vec![fill(a.x, a.y, a.w, a.h, css)], false);
        }
        if !self.opaque() {
            // Clear circles would show through each other: this has the same colors at the point and
            // at the corner furthest from it, and is close between.
            let reach = (px - x0).max(x1 - px).hypot((py - y0).max(y1 - py));
            let css = text("radial-gradient(circle ~px at ~px ~px^)", &[reach, px - a.x, py - a.y], &[&listed(self.stops.iter().copied())]);
            return (vec![fill(a.x, a.y, a.w, a.h, css)], false);
        }
        let last = self.stops[self.stops.len() - 1].1;
        // A step for every few shades, and no finer than can be seen.
        let shades: f64 = self
            .stops
            .windows(2)
            .map(|p| {
                let (a, b) = (p[0].1, p[1].1);
                let d = |x: u8, y: u8| (x as f64 - y as f64).abs();
                d(a.rgb.0, b.rgb.0).max(d(a.rgb.1, b.rgb.1)).max(d(a.rgb.2, b.rgb.2))
            })
            .sum();
        let steps = (shades / 2.0).min(rx.max(ry) / 1.5).clamp(1.0, MAX_STEPS).ceil() as usize;
        let mut out = vec![fill(a.x, a.y, a.w, a.h, last.css())];
        for i in (0..steps).rev() {
            let s = (i + 1) as f64 / steps as f64;
            let (x, y, rx, ry) = (px + s * (cx - px), py + s * (cy - py), s * rx, s * ry);
            let (l, end) = (x - rx, x + rx);
            let d = text("M~ ~A~ ~ 0 0 1 ~ ~A~ ~ 0 0 1 ~ ~Z", &[l, y, rx, ry, end, y, rx, ry, l, y], &[]);
            let color = self.at((i as f64 + 0.5) / steps as f64);
            out.push(Item::Path { x: 0.0, y: 0.0, d, fill: Some(color.css()), stroke: None, sw: 0.0, dash: "solid", ink: false });
        }
        (out, true)
    }

    /// The color at a share of the way along.
    fn at(&self, t: f64) -> Rgba {
        let i = self.stops.partition_point(|s| s.0 <= t);
        if i == 0 {
            return self.stops[0].1;
        }
        let Some(b) = self.stops.get(i) else { return self.stops[i - 1].1 };
        let a = self.stops[i - 1];
        blend(a.1, b.1, |_| (t - a.0) / (b.0 - a.0).max(1e-9), (t - a.0) / (b.0 - a.0).max(1e-9))
    }
}

/// The angle of a gradient made at `angle` for a square and stretched to a box. PowerPoint stretches
/// its bands, not the line across them, as measured in its PDFs by
/// https://github.com/yukiyokotani/office-open-xml-viewer: 45 degrees in a box 226.4 by 48 is 78, where
/// ECMA-376 (20.1.8.41) reads like 12.
fn stretched(angle: f64, w: f64, h: f64) -> f64 {
    let (s, c) = angle.to_radians().sin_cos();
    (s * w).atan2(c * h).to_degrees()
}

/// How far a box reaches along a line at `deg` degrees.
fn reach(w: f64, h: f64, deg: f64) -> f64 {
    let (s, c) = deg.to_radians().sin_cos();
    (w * c).abs() + (h * s).abs()
}

/// A box (left, top, right, bottom) as an outline.
pub fn boxed(b: [f64; 4]) -> String {
    text("M~ ~H~V~H~Z", &[b[0], b[1], b[2], b[3], b[0]], &[])
}

/// A percentage as a share. No slide has one past a million percent, and a PDF can't hold where that
/// would put things.
pub fn percent(v: &str) -> Option<f64> {
    let v = match v.strip_suffix('%') {
        Some(p) => p.parse::<f64>().ok()? / 100.0,
        None => v.parse::<f64>().ok()? / 100_000.0,
    };
    v.is_finite().then_some(v.clamp(-1e4, 1e4))
}

/// The point a gradient goes out from, along one side: the one that stays put when the whole side is
/// scaled into the part between two shares of it.
fn focus(near: f64, far: f64) -> f64 {
    let both = near + far;
    if both.abs() < 1e-6 {
        0.5
    } else {
        near / both
    }
}

fn fill(x: f64, y: f64, w: f64, h: f64, css: String) -> Item {
    Item::Rect { x: r(x), y: r(y), w: r(w), h: r(h), fill: Some(css) }
}

/// A CSS linear gradient. DrawingML's angles start from left to right, CSS's from up.
fn linear(angle: f64, stops: impl Iterator<Item = Stop>) -> String {
    text("linear-gradient(~deg^)", &[(angle + 90.0).rem_euclid(360.0)], &[&listed(stops)])
}

fn listed(stops: impl Iterator<Item = Stop>) -> String {
    let mut stops: Vec<Stop> = stops.collect();
    if let [only] = stops[..] {
        stops.push(only);
    }
    let mut out = String::with_capacity(stops.len() * 15);
    stops.iter().for_each(|(at, c)| office_engine::html::put(&mut out, ",^ ~%", &[at * 100.0], &[&c.css()]));
    out
}

/// Between two colors: `rgb` gives how far each channel is (told whether it gets lighter).
fn blend(a: Rgba, b: Rgba, rgb: impl Fn(bool) -> f64, alpha: f64) -> Rgba {
    let ch = |a: u8, b: u8| (a as f64 + (b as f64 - a as f64) * rgb(b > a)).round().clamp(0.0, 255.0) as u8;
    Rgba {
        rgb: office_core::drawing::Rgb(ch(a.rgb.0, b.rgb.0), ch(a.rgb.1, b.rgb.1), ch(a.rgb.2, b.rgb.2)),
        alpha: a.alpha + (b.alpha - a.alpha) * alpha,
    }
}

/// The stops with the colors between them that Office doesn't put on a straight line. Between two
/// colors, and between three that end as they start, each channel leans to its lighter end
/// (https://learn.microsoft.com/en-us/answers/questions/2248059). Where a color fades as it changes,
/// a few more keep it to Office's colors, as CSS weighs them by how clear they are.
fn ramp(stops: Vec<Stop>) -> Vec<Stop> {
    let ends = stops.first().is_some_and(|s| s.0 <= 0.0) && stops.last().is_some_and(|s| s.0 >= 1.0);
    let bright = ends && (stops.len() == 2 || (stops.len() == 3 && stops[0].1.rgb == stops[2].1.rgb));
    let mut out = vec![stops[0]];
    for (i, pair) in stops.windows(2).enumerate() {
        let ((p, a), (q, b)) = (pair[0], pair[1]);
        let more = if a.rgb == b.rgb {
            1
        } else if bright {
            EIGHTHS
        } else if a.alpha != b.alpha {
            6
        } else {
            1
        };
        for k in 1..more {
            let t = k as f64 / more as f64;
            // Of three colors, the second half is the first the other way round.
            let c = if bright && i == 1 {
                blend(b, a, |up| lean(EIGHTHS - k, up), 1.0 - t)
            } else {
                blend(a, b, |up| if bright { lean(k, up) } else { t }, t)
            };
            out.push((p + (q - p) * t, c));
        }
        out.push((q, b));
    }
    out
}

/// How many steps the curve between two colors is drawn in.
const EIGHTHS: usize = 8;

/// How far a channel is after `k` eighths of the way: each eighth to the power 1.875, worked out
/// ahead because a slide's gradients ask for hundreds.
fn lean(k: usize, lighter: bool) -> f64 {
    const CURVE: [f64; EIGHTHS + 1] = [
        0.0,
        0.020263118041422026,
        0.07432544468767006,
        0.15896760345189917,
        0.2726269331663144,
        0.4142619379621124,
        0.5830957404157936,
        0.7785116203958615,
        1.0,
    ];
    if lighter {
        1.0 - CURVE[EIGHTHS - k]
    } else {
        CURVE[k]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_curve_is_a_power() {
        for k in 0..=EIGHTHS {
            assert!((lean(k, false) - (k as f64 / 8.0).powf(1.875)).abs() < 1e-12);
        }
    }
    use office_core::drawing::Rgb;

    fn solid(r: u8, g: u8, b: u8) -> Rgba {
        Rgba { rgb: Rgb(r, g, b), alpha: 1.0 }
    }

    fn gradient(stops: Vec<Stop>, shape: Shape) -> Gradient {
        Gradient { stops, shape, turns: true, tile: [0.0; 4] }
    }

    const BOX: Area = Area { x: 0.0, y: 0.0, w: 200.0, h: 100.0, rot: 0.0, flip_h: false, flip_v: false };

    #[test]
    fn two_colors_lean_to_the_lighter_one() {
        let up = ramp(vec![(0.0, solid(0, 0, 0)), (1.0, solid(200, 0, 0))]);
        let mid = up.iter().find(|s| s.0 == 0.5).unwrap().1;
        assert_eq!(mid.rgb.0, (200.0 * (1.0 - 0.5f64.powf(1.875))).round() as u8);
        let down = ramp(vec![(0.0, solid(200, 0, 0)), (1.0, solid(0, 0, 0))]);
        assert_eq!(down.iter().find(|s| s.0 == 0.5).unwrap().1, mid, "either way round");
        // There and back is the same on both sides.
        let both = ramp(vec![(0.0, solid(0, 0, 0)), (0.5, solid(200, 0, 0)), (1.0, solid(0, 0, 0))]);
        assert_eq!(both.iter().find(|s| s.0 == 0.25).unwrap().1, mid);
        assert_eq!(both.iter().find(|s| s.0 == 0.75).unwrap().1, mid);
        // Any other gradient is straight.
        let short = ramp(vec![(0.0, solid(0, 0, 0)), (0.9, solid(200, 0, 0))]);
        assert_eq!(short.len(), 2);
    }

    #[test]
    fn a_level_gradient_stays_level_as_its_shape_turns() {
        let stops = vec![(0.0, solid(0, 0, 0)), (1.0, solid(255, 255, 255))];
        let mut g = gradient(stops, Shape::Linear { angle: 90.0, scaled: false });
        let css = |g: &Gradient, a: Area| match &g.items(&a, Outline::Rect).0[0] {
            Item::Rect { fill: Some(f), .. } => f.clone(),
            other => panic!("{other:?}"),
        };
        let turned = Area { rot: 90.0, ..BOX };
        assert_eq!(css(&g, turned), "linear-gradient(180deg,#000000 0%,#ffffff 100%)", "it turns with the shape");
        g.turns = false;
        // Down the slide is along the shape's own left to right, from its left end.
        assert_eq!(css(&g, turned), "linear-gradient(90deg,#000000 0%,#ffffff 100%)");
        assert_eq!(css(&g, Area { flip_v: true, ..BOX }), "linear-gradient(0deg,#000000 0%,#ffffff 100%)");
    }

    #[test]
    fn a_scaled_gradient_is_as_powerpoint_turns_it() {
        for ((w, h), angle, want) in [((226.4, 48.0), 45.0, 78.0), ((377.6, 96.0), 30.0, 66.2), ((4.0, 3.0), 45.0, 53.13)] {
            assert!((stretched(angle, w, h) - want).abs() < 0.05, "{w} by {h}: {}", stretched(angle, w, h));
        }
        for angle in [0.0, 90.0, 180.0, 270.0] {
            let turned = (stretched(angle, 200.0, 50.0) - angle).rem_euclid(360.0);
            assert!(turned.min(360.0 - turned) < 1e-9, "{angle} stays");
        }
    }

    #[test]
    fn a_gradient_in_text_ends_where_its_line_does() {
        let g = gradient(vec![(0.0, solid(0, 0, 0)), (1.0, solid(255, 255, 255))], Shape::Linear { angle: 90.0, scaled: false });
        assert_eq!(g.css(200.0, 30.0, 10.0), "linear-gradient(180deg,#000000 20%,#ffffff 80%)");
        assert_eq!(g.plain(), None);
    }

    #[test]
    fn a_circle_goes_out_to_the_corners_from_its_point() {
        let stops = vec![(0.0, solid(255, 0, 0)), (0.01, solid(255, 255, 0)), (1.0, solid(0, 0x70, 0xc0))];
        let path = |to| Shape::Path { path: Along::Circle, to };
        let middle = gradient(stops.clone(), path([0.5; 4])).items(&BOX, Outline::Rect);
        assert!(!middle.1);
        assert!(
            matches!(&middle.0[..], [Item::Rect { fill: Some(f), .. }] if f.starts_with("radial-gradient(circle 111.8px at 100px 50px,#ff0000 0%,")),
            "{middle:?}"
        );
        // Colors PowerPoint draws for these shares, read from the picture in
        // https://learn.microsoft.com/en-us/answers/questions/2247174.
        let g = gradient(stops, path([0.1, 0.3, 0.8, 0.2]));
        let area = Area { w: 794.0, h: 595.0, ..BOX };
        let (items, past) = g.items(&area, Outline::Rect);
        assert!(past, "its circles have to be cut off");
        let shown = |x: f64, y: f64| {
            items
                .iter()
                .rev()
                .find_map(|i| match i {
                    Item::Path { d, fill, .. } => {
                        let b = crate::view::outline::bounds(&crate::view::outline::parse(d)).unwrap();
                        let (cx, cy, radius) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0, (b[2] - b[0]) / 2.0);
                        ((x - cx).hypot(y - cy) <= radius).then(|| fill.clone().unwrap())
                    }
                    Item::Rect { fill, .. } => fill.clone(),
                    _ => None,
                })
                .unwrap()
        };
        for ((x, y), want) in [((0.5, 0.5), [158, 200, 73]), ((0.97, 0.95), [13, 119, 182]), ((0.35, 0.95), [133, 186, 92])] {
            let got = office_core::drawing::Rgb::parse(&shown(x * 794.0, y * 595.0)[1..]).unwrap();
            for (g, w) in [got.0, got.1, got.2].into_iter().zip(want) {
                assert!((g as i32 - w).abs() <= 4, "({x}, {y}): {got:?} for {want:?}");
            }
        }
    }

    #[test]
    fn a_rectangle_goes_out_to_each_side() {
        let stops = vec![(0.0, solid(255, 0, 0)), (1.0, solid(0, 0, 255))];
        let g = gradient(stops.clone(), Shape::Path { path: Along::Rect, to: [0.1, 0.3, 0.8, 0.2] });
        let (items, past) = g.items(&BOX, Outline::Rect);
        assert!(!past);
        let [Item::Layer(under), Item::Layer(over)] = &items[..] else { panic!("{items:?}") };
        let [Item::Rect { fill: Some(across), .. }] = &under.items[..] else { panic!("{under:?}") };
        assert!(under.path.as_deref().unwrap().starts_with("M0 -1L20 29L20 81L0 101Z"), "it goes under the other: {under:?}");
        assert_eq!(across, "linear-gradient(90deg,#0000ff 0%,#ff0000 10%,#ff0000 20%,#0000ff 100%)");
        assert_eq!(over.path.as_deref(), Some("M0 0L200 0L40 30L20 30ZM0 100L200 100L40 80L20 80Z"));
        assert!(
            matches!(&over.items[..], [Item::Rect { fill: Some(f), .. }] if f == "linear-gradient(180deg,#0000ff 0%,#ff0000 30%,#ff0000 80%,#0000ff 100%)")
        );
        // Clear colors aren't drawn over each other.
        let mut clear = stops;
        clear[1].1.alpha = 0.5;
        let (items, _) = gradient(clear.clone(), Shape::Path { path: Along::Rect, to: [0.1, 0.3, 0.8, 0.2] }).items(&BOX, Outline::Rect);
        assert!(matches!(&items[0], Item::Layer(l) if l.path.as_deref().unwrap().starts_with("M0 0L20 30L20 80L0 100Z")), "{items:?}");
        let (items, _) = gradient(clear, Shape::Path { path: Along::Circle, to: [0.0, 0.0, 1.0, 1.0] }).items(&BOX, Outline::Rect);
        assert!(
            matches!(&items[..], [Item::Rect { fill: Some(f), .. }] if f.starts_with("radial-gradient(circle 223.61px at 0px 0px")),
            "{items:?}"
        );
    }
}
