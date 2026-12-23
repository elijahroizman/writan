//! Shadows, glows, soft edges and reflections (`a:effectLst`), drawn as layers behind, over and under the
//! shapes of other documents ([`super::draw::paint_shape`]).

use office_core::drawing::{Color, Rgba};
use office_core::units::parse_bool;
use office_core::xml::{ns, Element};
use office_engine::display::{r, Item, Layer};

use super::fills::{percent, theme_look, themed, through, Area};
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

/// A shape's effects.
#[derive(Default)]
pub struct Effects {
    /// Its shadow and its glow, behind it.
    pub casts: Vec<Cast>,
    /// The shadow of its edge on it.
    inner: Option<Cast>,
    /// How far in its edges fade.
    soft: f64,
    pub reflection: Option<Element>,
}

/// The effects a shape has, its own or its theme's.
pub fn effects(paint: &Paint, shape: &Element, a: &Area) -> Effects {
    let own = shape.child(ns::P, "spPr").and_then(|p| p.child(ns::A, "effectLst"));
    let (list, with) = match own {
        Some(list) => (list, None),
        None => {
            let Some(reference) = shape.child(ns::P, "style").and_then(|s| s.child(ns::A, "effectRef")) else { return Effects::default() };
            let style = reference.attr("idx").and_then(|i| i.parse().ok()).and_then(|i| theme_look(paint, "effectStyleLst", i));
            let Some(list) = style.and_then(|s| s.child(ns::A, "effectLst")) else { return Effects::default() };
            (list, Color::in_drawingml(reference))
        }
    };
    let color = |e: &Element| Some(paint.color(&themed(Color::in_drawingml(e)?, with.as_ref())));
    let cast = |e: &Element| Some(Cast { color: color(e)?, blur: px(e, "blurRad") / DEVIATIONS, m: matrix(e, a), grow: 0.0 });
    let shadow = list.child(ns::A, "outerShdw").or_else(|| list.child(ns::A, "prstShdw")).and_then(cast);
    // Half of the way out a glow is half as strong, and gone at the end.
    let glow = list.child(ns::A, "glow").filter(|e| px(e, "rad") > 0.0).and_then(|e| {
        let reach = px(e, "rad");
        Some(Cast { color: color(e)?, blur: reach / 4.0, m: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], grow: reach / 2.0 })
    });
    Effects {
        casts: shadow.into_iter().chain(glow).collect(),
        inner: list.child(ns::A, "innerShdw").and_then(cast),
        soft: list.child(ns::A, "softEdge").map_or(0.0, |e| px(e, "rad")),
        reflection: list.child(ns::A, "reflection").cloned(),
    }
}

impl Effects {
    /// What a shape draws with its soft edges and the shadow on it. `covered` is the outline of its fill.
    pub fn finish(&self, mut items: Vec<Item>, covered: &str, w: f64, h: f64) -> Vec<Item> {
        if covered.is_empty() {
            return items;
        }
        if let Some(cast) = &self.inner {
            // What's around the shape casts it: a big box with the shape as a hole in it, which has to be
            // drawn the other way round.
            let past = cast.m[4].hypot(cast.m[5]) + cast.blur * DEVIATIONS + 8.0;
            let (l, t, rr, b) = (r(-past), r(-past), r(w + past), r(h + past));
            let around = if clockwise(covered) { format!("M{l} {t}V{b}H{rr}V{t}Z") } else { format!("M{l} {t}H{rr}V{b}H{l}Z") };
            let color = Some(Rgba { alpha: 1.0, ..cast.color }.css());
            let hole = Item::Path { x: 0.0, y: 0.0, d: around + covered, fill: color, stroke: None, sw: 0.0, dash: "solid", ink: false };
            let shadow = cast.layer(vec![hole], w, h);
            // Over the fill, and under the outline.
            let mut lines = Vec::new();
            for item in &mut items {
                let Item::Path { x, y, d, fill, stroke, sw, dash, .. } = item else { continue };
                if stroke.is_some() && fill.is_some() {
                    lines.push(Item::Path { x: *x, y: *y, d: d.clone(), fill: None, stroke: stroke.take(), sw: *sw, dash, ink: false });
                    *sw = 0.0;
                }
            }
            let at = items.iter().position(|i| matches!(i, Item::Path { stroke: Some(_), .. })).unwrap_or(items.len());
            items.insert(at, through(covered.to_string(), w, h, vec![shadow]));
            items.append(&mut lines);
        }
        if self.soft > 0.0 {
            let soft = Layer { w: r(w), h: r(h), path: Some(covered.to_string()), soft: r(self.soft), items, ..Default::default() };
            items = vec![Item::Layer(Box::new(soft))];
        }
        items
    }
}

/// Which way round most of an outline goes, from its points alone.
fn clockwise(d: &str) -> bool {
    let (mut area, mut start, mut at) = (0.0, (0.0, 0.0), (0.0, 0.0));
    let mut numbers: Vec<f64> = Vec::new();
    let mut command = ' ';
    let mut turn = |to: (f64, f64), at: &mut (f64, f64)| {
        area += at.0 * to.1 - to.0 * at.1;
        *at = to;
    };
    for part in d.split_inclusive(|c: char| c.is_ascii_alphabetic() && c != 'e') {
        let (values, next) = part.split_at(part.len() - part.chars().next_back().filter(char::is_ascii_alphabetic).map_or(0, |_| 1));
        numbers.clear();
        numbers.extend(values.split([' ', ',']).filter_map(|n| n.parse::<f64>().ok()));
        match (command, numbers.as_slice()) {
            ('H', [.., x]) => turn((*x, at.1), &mut at),
            ('V', [.., y]) => turn((at.0, *y), &mut at),
            ('M', [x, y, ..]) => (start, at) = ((*x, *y), (*x, *y)),
            ('A', [.., x, y]) => turn((*x, *y), &mut at),
            (_, all) => all.as_chunks::<2>().0.iter().for_each(|p| turn((p[0], p[1]), &mut at)),
        }
        command = next.chars().next().unwrap_or(' ');
        if command == 'Z' {
            turn(start, &mut at);
        }
    }
    area > 0.0
}

/// What a shape in a box `a` draws, turned over beside it and fading away from it (`a:reflection`). `past` is
/// how far it draws outside the box.
pub fn reflected(el: &Element, items: &[Item], a: &Area, past: f64) -> Item {
    let share = |k: &str, none: f64| el.attr(k).and_then(percent).unwrap_or(none).clamp(0.0, 1.0);
    let (from, to) = (share("stPos", 0.0), share("endPos", 1.0));
    let turns = el.attr("rotWithShape").and_then(parse_bool).unwrap_or(true);
    // (Upward in the picture that's turned over is away from the edge it starts at.)
    let up = if turns { 0.0 } else { -a.rot } + if a.flip_v { 180.0 } else { 0.0 };
    let (w, h) = (a.w + 2.0 * past, a.h + 2.0 * past);
    let m = times(times([1.0, 0.0, 0.0, 1.0, past, past], matrix(el, a)), [1.0, 0.0, 0.0, 1.0, -past, -past]);
    let inside = Item::Group {
        x: r(past),
        y: r(past),
        w: r(a.w),
        h: r(a.h),
        rot: 0.0,
        fh: false,
        fv: false,
        clip: false,
        id: None,
        items: unnamed(items),
    };
    Item::Layer(Box::new(Layer {
        x: r(-past),
        y: r(-past),
        w: r(w),
        h: r(h),
        blur: r(px(el, "blurRad") / DEVIATIONS),
        m: Some(m.map(|v| (v * 1e4).round() / 1e4 + 0.0)),
        fade: Some([r(up.rem_euclid(360.0)), r(from), r(share("stA", 1.0)), r(to.max(from + 0.01)), r(share("endA", 0.0))]),
        items: vec![inside],
        ..Default::default()
    }))
}

/// A copy of some items that nothing on the page finds by name, or as a link.
fn unnamed(items: &[Item]) -> Vec<Item> {
    let mut out = items.to_vec();
    for item in &mut out {
        match item {
            Item::Group { id, items, .. } => (*id, *items) = (None, unnamed(items)),
            Item::Layer(l) => l.items = unnamed(&l.items),
            Item::Image { id, .. } => *id = None,
            Item::Text { link, .. } => *link = None,
            _ => {}
        }
    }
    out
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
