//! Shadows and glows (`a:effectLst`), drawn as layers behind the shapes of other documents
//! ([`super::draw::paint_shape`]).

use office_core::drawing::{Color, Rgba};
use office_core::units::parse_bool;
use office_core::xml::{ns, Element};
use office_engine::display::{r, Item, Layer};

use super::fills::{percent, theme_look, themed, Area};
use super::text::Paint;

/// Office's blur reaches as far as this many standard deviations of a Gaussian one, measured in the PDFs
/// PowerPoint makes.
const DEVIATIONS: f64 = 3.0;

/// A copy of a shape drawn behind it in one color.
#[derive(Clone, Debug, PartialEq)]
pub struct Cast {
    pub color: Rgba,
    /// The blur's standard deviation, in pixels.
    pub blur: f64,
    /// How it's laid over the shape, in the shape's own coordinates: a matrix.
    pub m: [f64; 6],
    /// How much further out than the shape it goes.
    pub grow: f64,
}

/// The shadow and the glow a shape has, from its own effects or its theme's.
pub fn casts(paint: &Paint, shape: &Element, a: &Area) -> Vec<Cast> {
    let own = shape.child(ns::P, "spPr").and_then(|p| p.child(ns::A, "effectLst"));
    let (list, with) = match own {
        Some(list) => (list, None),
        None => {
            let Some(reference) = shape.child(ns::P, "style").and_then(|s| s.child(ns::A, "effectRef")) else { return Vec::new() };
            let style = reference.attr("idx").and_then(|i| i.parse().ok()).and_then(|i| theme_look(paint, "effectStyleLst", i));
            let Some(list) = style.and_then(|s| s.child(ns::A, "effectLst")) else { return Vec::new() };
            (list, Color::in_drawingml(reference))
        }
    };
    let color = |e: &Element| Some(paint.color(&themed(Color::in_drawingml(e)?, with.as_ref())));
    let shadow = list.child(ns::A, "outerShdw").or_else(|| list.child(ns::A, "prstShdw"));
    let shadow = shadow.and_then(|e| Some(Cast { color: color(e)?, blur: px(e, "blurRad") / DEVIATIONS, m: matrix(e, a), grow: 0.0 }));
    // Half of the way out a glow is half as strong, and gone at the end.
    let glow = list.child(ns::A, "glow").filter(|e| px(e, "rad") > 0.0).and_then(|e| {
        let reach = px(e, "rad");
        Some(Cast { color: color(e)?, blur: reach / 4.0, m: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], grow: reach / 2.0 })
    });
    shadow.into_iter().chain(glow).collect()
}

/// How a shadow is laid over its shape: moved, scaled and slanted about the point of it that stays, and
/// the same way on the page however the shape is turned, unless it turns along.
fn matrix(el: &Element, a: &Area) -> [f64; 6] {
    let share = |k: &str| el.attr(k).and_then(percent).unwrap_or(1.0);
    let angle = |k: &str| el.attr(k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0) / 60_000.0;
    let align = el.attr("algn").unwrap_or("b");
    let along = |near: char, far: char| match align {
        "ctr" => 0.5,
        a if a.contains(near) => 0.0,
        a if a.contains(far) => 1.0,
        _ => 0.5,
    };
    let turns = el.attr("rotWithShape").and_then(parse_bool).unwrap_or(true);
    let turn = if turns { 0.0 } else { a.rot.to_radians() };
    let (s, c) = turn.sin_cos();
    let (fx, fy) = (if a.flip_h { -1.0 } else { 1.0 }, if a.flip_v { -1.0 } else { 1.0 });
    let out = [c * fx, s * fx, -s * fy, c * fy, 0.0, 0.0];
    let back = [c * fx, -s * fy, s * fx, c * fy, 0.0, 0.0];
    let (w, h) = ((a.w * c).abs() + (a.h * s).abs(), (a.w * s).abs() + (a.h * c).abs());
    let (px0, py0) = ((along('l', 'r') - 0.5) * w, (along('t', 'b') - 0.5) * h);
    let (dy, dx) = angle("dir").to_radians().sin_cos();
    let away = px(el, "dist");
    let slant = |k: &str| angle(k).clamp(-89.0, 89.0).to_radians().tan();
    let (sx, sy) = (share("sx"), share("sy"));
    let about = [sx, slant("ky") * sx, slant("kx") * sy, sy];
    let laid = [
        about[0],
        about[1],
        about[2],
        about[3],
        away * dx + px0 - about[0] * px0 - about[2] * py0,
        away * dy + py0 - about[1] * px0 - about[3] * py0,
    ];
    let (mx, my) = (a.w / 2.0, a.h / 2.0);
    let m = times(times(times(times([1.0, 0.0, 0.0, 1.0, mx, my], back), laid), out), [1.0, 0.0, 0.0, 1.0, -mx, -my]);
    m.map(|v| (v * 1e4).round() / 1e4 + 0.0)
}

fn times(a: [f64; 6], b: [f64; 6]) -> [f64; 6] {
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

fn px(el: &Element, k: &str) -> f64 {
    let v = el.attr(k).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite()).unwrap_or(0.0) / 9525.0;
    v.clamp(0.0, 1e4)
}

impl Cast {
    /// What's drawn in the cast's color, as a layer in a box this big.
    pub fn layer(&self, items: Vec<Item>, w: f64, h: f64) -> Item {
        let moves = self.m != [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        Item::Layer(Box::new(Layer {
            w: r(w),
            h: r(h),
            alpha: (self.color.alpha < 1.0).then(|| r(self.color.alpha)),
            blur: r(self.blur),
            m: moves.then_some(self.m),
            items,
            ..Default::default()
        }))
    }

    /// The cast of a shape's outlines, which are filled when `filled` says so.
    pub fn of(&self, shape: &[Item], filled: bool, w: f64, h: f64) -> Option<Item> {
        let color = Rgba { alpha: 1.0, ..self.color }.css();
        let mut out = Vec::new();
        for item in shape {
            let Item::Path { x, y, d, fill, stroke, sw, dash, .. } = item else { continue };
            let inside = (filled && fill.is_some()).then(|| color.clone());
            // (Half of a line around what's filled is all it adds, and a dark page draws lines light.)
            let line = stroke.is_some() && (inside.is_none() || self.grow > 0.0);
            let width = if line { *sw } else { 0.0 } + 2.0 * self.grow;
            let line = (width > 0.0).then(|| color.clone());
            if inside.is_some() || line.is_some() {
                out.push(Item::Path { x: *x, y: *y, d: d.clone(), fill: inside, stroke: line, sw: r(width), dash, ink: false });
            }
        }
        (!out.is_empty()).then(|| self.layer(out, w, h))
    }
}
