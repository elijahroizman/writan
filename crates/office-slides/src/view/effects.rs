//! Shadows, glows, soft edges and reflections (`a:effectLst`), drawn as layers behind, over and under
//! what a frame draws.

use office_core::drawing::{Color, Rgba};
use office_core::units::parse_bool;
use office_core::xml::{ns, Element};
use office_engine::display::{r, Item, Layer};

use super::draw::{through, Boxed};
use super::fills::{boxed, percent, themed};
use super::outline::{self, Run};
use super::text::Paint;

#[derive(Clone, Debug, PartialEq)]
struct Shadow {
    color: Rgba,
    /// The blur's standard deviation, in pixels.
    blur: f64,
    /// How far it falls, and which way, clockwise from the right in degrees.
    away: f64,
    angle: f64,
    /// Its size across and down, and its slant, about the point of the shape it stays at.
    scale: [f64; 2],
    skew: [f64; 2],
    align: [f64; 2],
    /// It turns with the shape, or falls the same way on the slide however the shape is turned.
    turns: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Reflection {
    /// What it's like: an upside-down shadow of the shape itself.
    shape: Shadow,
    /// How solid it is where it starts and where it ends, and where those are, from the edge it
    /// starts at.
    from: [f64; 2],
    to: [f64; 2],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Effects {
    shadow: Option<Shadow>,
    inner: Option<Shadow>,
    glow: Option<(Rgba, f64)>,
    soft: Option<f64>,
    reflection: Option<Reflection>,
}

/// PowerPoint's blur reaches as far as this many standard deviations of a Gaussian one, measured in
/// the PDFs it makes.
const DEVIATIONS: f64 = 3.0;

impl Shadow {
    fn parse(paint: &Paint, el: &Element, with: Option<&Color>) -> Option<Shadow> {
        let color = paint.color(&themed(Color::in_drawingml(el)?, with));
        Some(Shadow { color, ..Shadow::shape(el) })
    }

    fn shape(el: &Element) -> Shadow {
        let share = |k: &str, none: f64| el.attr(k).and_then(percent).unwrap_or(none);
        let angle = |k: &str| el.attr(k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0) / 60_000.0;
        let align = el.attr("algn").unwrap_or("b");
        let along = |near: char, far: char| match align {
            "ctr" => 0.5,
            a if a.contains(near) => 0.0,
            a if a.contains(far) => 1.0,
            _ => 0.5,
        };
        Shadow {
            color: Rgba { rgb: office_core::drawing::Rgb::BLACK, alpha: 1.0 },
            blur: px(el, "blurRad") / DEVIATIONS,
            away: px(el, "dist"),
            angle: angle("dir"),
            scale: [share("sx", 1.0), share("sy", 1.0)],
            skew: [angle("kx"), angle("ky")],
            align: [along('l', 'r'), along('t', 'b')],
            turns: el.attr("rotWithShape").and_then(parse_bool).unwrap_or(true),
        }
    }

    /// How it's laid over the shape, in the shape's own coordinates: `a b c d e f` of a matrix.
    fn matrix(&self, b: &Boxed) -> [f64; 6] {
        // The slide as the shape's coordinates see it, about its middle. The shadow isn't turned over
        // with a shape that is.
        let turn = if self.turns { 0.0 } else { b.rot.to_radians() };
        let (s, c) = turn.sin_cos();
        let (fx, fy) = (if b.flip_h { -1.0 } else { 1.0 }, if b.flip_v { -1.0 } else { 1.0 });
        let out = [c * fx, s * fx, -s * fy, c * fy, 0.0, 0.0];
        let back = [c * fx, -s * fy, s * fx, c * fy, 0.0, 0.0];
        let (w, h) = ((b.w * c).abs() + (b.h * s).abs(), (b.w * s).abs() + (b.h * c).abs());
        let (px, py) = ((self.align[0] - 0.5) * w, (self.align[1] - 0.5) * h);
        let (dy, dx) = self.angle.to_radians().sin_cos();
        let slant = |deg: f64| deg.clamp(-89.0, 89.0).to_radians().tan();
        let about = [self.scale[0], slant(self.skew[1]) * self.scale[0], slant(self.skew[0]) * self.scale[1], self.scale[1]];
        let laid = [
            about[0],
            about[1],
            about[2],
            about[3],
            self.away * dx + px - about[0] * px - about[2] * py,
            self.away * dy + py - about[1] * px - about[3] * py,
        ];
        let (mx, my) = (b.w / 2.0, b.h / 2.0);
        let m = times(times(times(times([1.0, 0.0, 0.0, 1.0, mx, my], back), laid), out), [1.0, 0.0, 0.0, 1.0, -mx, -my]);
        m.map(|v| (v * 1e4).round() / 1e4 + 0.0)
    }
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
    // More than any slide is big, and small enough to draw.
    v.clamp(0.0, 1e5)
}

/// What a frame draws, for its effects.
pub struct Drawn {
    /// Its fill, line or picture, and its text.
    pub shape: Vec<Item>,
    pub text: Vec<Item>,
    /// Whether the shape is filled, so its text is over its own shadow and has none.
    pub filled: bool,
    /// Its text is groups that the slideshow shows one at a time, each with its shadow in it.
    pub builds: bool,
}

impl Effects {
    /// Reads an `a:effectLst`. `with` is the color a theme's is used with.
    pub fn parse(paint: &Paint, list: &Element, with: Option<&Color>) -> Effects {
        // An `effectDag`, which PowerPoint doesn't write, isn't read: it's effects this can't draw.
        let get = |name: &str| list.child(ns::A, name).filter(|_| list.local.as_str() == "effectLst");
        let color = |e: &Element| Some(paint.color(&themed(Color::in_drawingml(e)?, with)));
        Effects {
            // An old preset one is close to a plain one that isn't blurred.
            shadow: get("outerShdw").or_else(|| get("prstShdw")).and_then(|e| Shadow::parse(paint, e, with)),
            inner: get("innerShdw").and_then(|e| Shadow::parse(paint, e, with)),
            glow: get("glow").and_then(|e| Some((color(e)?, px(e, "rad")))).filter(|g| g.1 > 0.0),
            soft: get("softEdge").map(|e| px(e, "rad")).filter(|v| *v > 0.0),
            reflection: get("reflection").map(|e| {
                let share = |k: &str, none: f64| e.attr(k).and_then(percent).unwrap_or(none).clamp(0.0, 1.0);
                Reflection {
                    shape: Shadow::shape(e),
                    from: [share("stPos", 0.0), share("stA", 1.0)],
                    to: [share("endPos", 1.0), share("endA", 0.0)],
                }
            }),
        }
    }

    pub fn none(&self) -> bool {
        *self == Effects::default()
    }

    /// What a frame in the box `b` draws with its effects. `size` gives a text style's size in pixels.
    pub fn draw<const BUILDS: bool>(&self, drawn: Drawn, b: &Boxed, size: &dyn Fn(u32) -> f64) -> Vec<Item> {
        let Drawn { shape, mut text, filled, builds } = drawn;
        // SmartArt's text comes in all at once, and Word's engine goes without the code for the rest.
        let builds = BUILDS && builds;
        let mut out = Vec::new();
        if BUILDS && builds && !filled {
            let around = Effects { shadow: self.shadow.clone(), glow: self.glow, ..Default::default() };
            for build in &mut text {
                let Item::Group { x, y, items, .. } = build else { continue };
                let (x, y) = (*x, *y);
                let mut lines = std::mem::take(items);
                lines.iter_mut().for_each(|i| super::draw::shift(i, x, y));
                lines = around.draw::<false>(Drawn { shape: Vec::new(), text: lines, filled, builds: false }, b, size);
                lines.iter_mut().for_each(|i| super::draw::shift(i, -x, -y));
                *items = lines;
            }
        }
        // A shadow, and a glow over it: half of the way out it's half as strong, and gone at the end.
        let shadow = self.shadow.as_ref().map(|s| {
            let alpha = s.color.alpha * if filled { solidity(&shape) } else { 1.0 };
            (Rgba { alpha, ..s.color }, s.blur, plain(s.matrix(b)), 0.0)
        });
        let glow = self.glow.map(|(color, reach)| (color, reach / 4.0, None, reach / 2.0));
        for (color, blur, m, grow) in [shadow, glow].into_iter().flatten() {
            let mut items = silhouette(&shape, grow);
            if !filled && !builds {
                items.extend(silhouette(&letters(&text), grow));
            }
            let (within, round) = rounded(&items).unzip();
            let look = Layer { tint: Some(hex(color)), blur: r(blur), alpha: solid(color.alpha), m, round, ..Default::default() };
            out.extend(within.or_else(|| extent(&items, size)).map(|within| layer_in(within, items, look)));
        }
        let covered = if self.soft.is_some() || self.inner.is_some() { covering(&shape) } else { String::new() };
        let mut body = match self.soft.filter(|_| !covered.is_empty()) {
            Some(soft) => {
                layer(shape, size, Layer { path: Some(covered.clone()), soft: r(soft), ..Default::default() }).into_iter().collect()
            }
            None => shape,
        };
        if let Some(s) = self.inner.as_ref().filter(|_| filled && !covered.is_empty()) {
            // Over the fill, and under the outline.
            let mut lines = Vec::new();
            for item in &mut body {
                let Item::Path { x, y, d, fill: Some(_), stroke, sw, dash, ink } = item else { continue };
                if let Some(stroke) = stroke.take() {
                    let line = Item::Path { x: *x, y: *y, d: d.clone(), fill: None, stroke: Some(stroke), sw: *sw, dash, ink: *ink };
                    lines.push(line);
                    *sw = 0.0;
                }
            }
            let at = body.iter().position(|i| matches!(i, Item::Path { fill: None, stroke: Some(_), .. })).unwrap_or(body.len());
            body.splice(at..at, inner_shadow(s, &covered, b));
            body.append(&mut lines);
        }
        let still = body.len();
        body.extend(text);
        if let Some(f) = &self.reflection {
            // It fades away from the edge it starts at, which is up in the picture being turned over.
            let up = if f.shape.turns { 0.0 } else { -b.rot };
            let up = if b.flip_h != b.flip_v && !f.shape.turns { -up } else { up };
            let up = if b.flip_v { up + 180.0 } else { up };
            let fade = [r(up.rem_euclid(360.0)), r(f.from[0]), r(f.from[1]), r(f.to[0].max(f.from[0] + 0.001)), r(f.to[1])];
            // Text that comes in later isn't in it, as it would show from the start.
            let items = quiet(if builds { &body[..still] } else { &body });
            let m = Some(f.shape.matrix(b));
            out.extend(layer(items, size, Layer { blur: r(f.shape.blur), m, fade: Some(fade), ..Default::default() }));
        }
        out.extend(body);
        out
    }
}

/// The shadow each run of text says it has, behind what it's drawn in (`items`): `cast` gives a text
/// style's shadow.
pub fn text_shadows(items: &[Item], cast: &dyn Fn(u32) -> Option<office_engine::style::Shadow>, size: &dyn Fn(u32) -> f64) -> Vec<Item> {
    let mut found: Vec<(office_engine::style::Shadow, Vec<Item>)> = Vec::new();
    for item in items {
        let Item::Text { s, .. } = item else { continue };
        let Some(shadow) = cast(*s) else { continue };
        let at = found.iter().position(|(other, _)| *other == shadow).unwrap_or_else(|| {
            found.push((shadow, Vec::new()));
            found.len() - 1
        });
        found[at].1.extend(silhouette(std::slice::from_ref(item), 0.0));
    }
    found
        .into_iter()
        .filter_map(|(s, items)| {
            let look = Layer { tint: Some(hex(s.color)), blur: r(s.blur), alpha: solid(s.color.alpha), ..Default::default() };
            let mut item = layer(items, size, look)?;
            super::draw::shift(&mut item, s.dx, s.dy);
            Some(item)
        })
        .collect()
}

/// A run's shadow, from the `effectLst` in its `a:rPr`: which way and how far it falls, but not a
/// slanted or stretched one's shape.
pub fn of_text(paint: &Paint, rpr: &Element) -> Option<office_engine::style::Shadow> {
    let s = Effects::parse(paint, rpr.child(ns::A, "effectLst")?, None).shadow?;
    let (dy, dx) = s.angle.to_radians().sin_cos();
    Some(office_engine::style::Shadow { dx: r(s.away * dx), dy: r(s.away * dy), blur: r(s.blur), color: s.color })
}

fn hex(c: Rgba) -> String {
    Rgba { alpha: 1.0, ..c }.css()
}

fn solid(alpha: f64) -> Option<f64> {
    (alpha < 1.0).then(|| r(alpha))
}

fn plain(m: [f64; 6]) -> Option<[f64; 6]> {
    (m != [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]).then_some(m)
}

/// Items in a layer just big enough for them.
fn layer(items: Vec<Item>, size: &dyn Fn(u32) -> f64, look: Layer) -> Option<Item> {
    Some(layer_in(extent(&items, size)?, items, look))
}

/// Items in a layer that's `within` (their [`extent`]).
fn layer_in([x0, y0, x1, y1]: [f64; 4], mut items: Vec<Item>, look: Layer) -> Item {
    for item in &mut items {
        super::draw::shift(item, -x0, -y0);
    }
    let moved = |d: String| outline::write(&outline::parse(&d), -x0, -y0);
    // The matrix is about the frame's corner, and the layer's is about its own.
    let m = look.m.map(|m| {
        let m = times(times([1.0, 0.0, 0.0, 1.0, -x0, -y0], m), [1.0, 0.0, 0.0, 1.0, x0, y0]);
        [m[0], m[1], m[2], m[3], r(m[4]), r(m[5])]
    });
    // One that's only moved is put there, as browsers draw a `transform` apart from the rest.
    let (m, [dx, dy]) = match m {
        Some([1.0, 0.0, 0.0, 1.0, dx, dy]) => (None, [dx, dy]),
        m => (m, [0.0; 2]),
    };
    Item::Layer(Box::new(Layer {
        x: r(x0 + dx),
        y: r(y0 + dy),
        w: r(x1 - x0),
        h: r(y1 - y0),
        path: look.path.map(moved),
        items,
        m,
        ..look
    }))
}

/// The box around everything items draw (left, top, right, bottom).
fn extent(items: &[Item], size: &dyn Fn(u32) -> f64) -> Option<[f64; 4]> {
    let mut out: Option<[f64; 4]> = None;
    let mut add = |[a, b, c, d]: [f64; 4]| {
        out = Some(out.map_or([a, b, c, d], |o| [o[0].min(a), o[1].min(b), o[2].max(c), o[3].max(d)]));
    };
    for item in items {
        match item {
            Item::Text { x, y, w, s, .. } => {
                // Room for tall letters and overhangs.
                let em = size(*s);
                add([x - em * 0.3, y - em * 1.2, x + w + em * 0.3, y + em * 0.5]);
            }
            Item::Rect { x, y, w, h, .. } | Item::Image { x, y, w, h, .. } | Item::Tile { x, y, w, h, .. } => add([*x, *y, x + w, y + h]),
            Item::Line { x1, y1, x2, y2, w, .. } => {
                add([x1.min(*x2) - w, y1.min(*y2) - w, x1.max(*x2) + w, y1.max(*y2) + w]);
            }
            Item::Path { x, y, d, stroke, sw, .. } => {
                let past = if stroke.is_some() { *sw } else { 0.0 };
                if let Some([a, b, c, e]) = outline::bounds(&outline::parse(d)) {
                    add([x + a - past, y + b - past, x + c + past, y + e + past]);
                }
            }
            Item::Group { x, y, w, h, rot, items, .. } => {
                let inner = extent(items, size).unwrap_or([0.0, 0.0, *w, *h]);
                if *rot == 0.0 {
                    // Turned over, it could reach as far on the other side.
                    let (l, t) = (inner[0].min(w - inner[2]), inner[1].min(h - inner[3]));
                    add([x + l, y + t, x + w - l, y + h - t]);
                } else {
                    let far = |i: usize, j: usize| (inner[i] - w / 2.0).hypot(inner[j] - h / 2.0);
                    let reach = far(0, 1).max(far(2, 1)).max(far(0, 3)).max(far(2, 3));
                    add([x + w / 2.0 - reach, y + h / 2.0 - reach, x + w / 2.0 + reach, y + h / 2.0 + reach]);
                }
            }
            Item::Layer(l) => {
                let past = l.blur * DEVIATIONS;
                let clip = l.path.as_deref().filter(|_| l.sw == 0.0 && l.tile == 0.0).and_then(|d| outline::bounds(&outline::parse(d)));
                let [a, b, c, d] = clip.unwrap_or([0.0, 0.0, l.w, l.h]);
                let corners = [[a - past, b - past], [c + past, b - past], [a - past, d + past], [c + past, d + past]];
                for [px, py] in corners {
                    let m = l.m.unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
                    let (px, py) = (l.x + m[0] * px + m[2] * py + m[4], l.y + m[1] * px + m[3] * py + m[5]);
                    add([px, py, px, py]);
                }
            }
        }
    }
    out.filter(|b| b.iter().all(|v| v.is_finite()) && b[2] > b[0] && b[3] > b[1])
}

/// Text without the highlights behind it, which cast nothing.
fn letters(text: &[Item]) -> Vec<Item> {
    let mut out = Vec::with_capacity(text.len());
    for item in text {
        match item {
            Item::Rect { .. } => {}
            Item::Group { items, .. } => {
                let mut group = item.clone();
                if let Item::Group { items: inside, .. } = &mut group {
                    *inside = letters(items);
                }
                out.push(group);
            }
            _ => out.push(item.clone()),
        }
    }
    out
}

/// What casts a shadow: the items' shapes, `grow` pixels bigger all around. They're drawn in one
/// color, so theirs don't matter.
fn silhouette(items: &[Item], grow: f64) -> Vec<Item> {
    let path = |x: f64, y: f64, d: String, filled: bool, sw: f64, dash: &'static str| Item::Path {
        x,
        y,
        d,
        fill: filled.then(|| INK.into()),
        stroke: (sw + grow > 0.0).then(|| INK.into()),
        sw: r(sw + 2.0 * grow),
        // Dashes grow with the line, so a wider one's wouldn't be under its own. The gaps mostly close anyway.
        dash: if grow > 0.0 { "solid" } else { dash },
        ink: false,
    };
    let mut out = Vec::new();
    for item in items {
        match item {
            Item::Path { x, y, d, fill, stroke, sw, dash, .. } => {
                out.push(path(*x, *y, d.clone(), fill.is_some(), if stroke.is_some() { *sw } else { 0.0 }, dash));
            }
            // A photo has no clear parts. Any other picture might, which its shadow has too.
            Item::Image { x, y, w, h, media, .. } if grow > 0.0 || is_photo(media) => {
                out.push(path(0.0, 0.0, boxed([*x, *y, x + w, y + h]), true, 0.0, "solid"));
            }
            Item::Rect { x, y, w, h, .. } | Item::Tile { x, y, w, h, .. } => {
                out.push(path(0.0, 0.0, boxed([*x, *y, x + w, y + h]), true, 0.0, "solid"));
            }
            // A pattern's dots, over its other color.
            Item::Layer(l) if l.tile > 0.0 => {}
            Item::Layer(l) if l.tint.is_none() && l.fade.is_none() => match &l.path {
                Some(d) if l.sw > 0.0 => out.push(path(l.x, l.y, d.clone(), false, l.sw, l.dash)),
                Some(d) if grow > 0.0 || l.line || !l.items.iter().any(|i| matches!(i, Item::Image { media, .. } if !is_photo(media))) => {
                    out.push(path(l.x, l.y, d.clone(), true, 0.0, "solid"));
                }
                _ => {
                    let mut only = Layer { ink: None, ..(**l).clone() };
                    only.items = silhouette(&l.items, grow);
                    out.push(Item::Layer(Box::new(only)));
                }
            },
            Item::Layer(_) => {}
            Item::Group { items, x, y, w, h, rot, fh, fv, clip, .. } => {
                let items = silhouette(items, grow);
                out.push(Item::Group { x: *x, y: *y, w: *w, h: *h, rot: *rot, fh: *fh, fv: *fv, clip: *clip, id: None, items });
            }
            Item::Text { .. } | Item::Line { .. } | Item::Image { .. } => out.extend(quiet(std::slice::from_ref(item))),
        }
    }
    out
}

/// For a silhouette that's a box, maybe with its corners rounded or an ellipse: its [`extent`], and
/// how far it is inside that and its corners' radii.
fn rounded(items: &[Item]) -> Option<([f64; 4], [f64; 3])> {
    let (mut solid, mut past, mut first) = (false, 0.0_f64, None);
    let mut read = None;
    for item in items {
        let Item::Path { x, y, d, fill, stroke, sw, dash: "solid", .. } = item else { return None };
        solid |= fill.is_some();
        if stroke.is_some() {
            past = past.max(sw / 2.0);
        }
        // A shape's fill and line have the same outline.
        if read.replace((x, y, d)) == Some((x, y, d)) {
            continue;
        }
        let runs = outline::parse(d);
        let [a, b, c, e] = outline::bounds(&runs)?;
        if !(c > a && e > b) {
            return None;
        }
        let mut arcs = d.split('A').skip(1).map(|arc| {
            let mut n = arc.split(',').map(|v| v.parse::<f64>().unwrap_or(0.0));
            [n.next().unwrap_or(0.0), n.next().unwrap_or(0.0)]
        });
        let [rx, ry] = arcs.next().unwrap_or_default();
        // Only a box covers as much of the space it takes up, less what round corners cut off. The
        // area is worked out in short lines, a little inside the arcs.
        let (whole, corners) = ((c - a) * (e - b), rx * ry);
        let short = whole - (4.0 - std::f64::consts::PI) * corners - outline::area(&runs).abs();
        if runs.len() != 1 || arcs.any(|r| r != [rx, ry]) || short.abs() > 0.03 * corners + 0.001 * whole {
            return None;
        }
        let this = [x + a, y + b, x + c, y + e, rx, ry];
        if first.get_or_insert(this).iter().zip(&this).any(|(p, q)| (p - q).abs() > 0.1) {
            return None;
        }
    }
    let [x0, y0, x1, y1, rx, ry] = first.filter(|_| solid)?;
    // The extent has room for a line's whole width, and half of it is outside the outline.
    let line = 2.0 * past;
    Some(([x0 - line, y0 - line, x1 + line, y1 + line], [r(past), r(rx + past), r(ry + past)]))
}

const INK: &str = "#000000";

fn is_photo(media: &str) -> bool {
    let name = media.to_ascii_lowercase();
    name.ends_with(".jpg") || name.ends_with(".jpeg")
}

/// A copy of items that can't be picked, followed or animated.
fn quiet(items: &[Item]) -> Vec<Item> {
    let mut items = items.to_vec();
    for item in &mut items {
        match item {
            Item::Text { link, .. } => *link = None,
            Item::Image { id, .. } => *id = None,
            Item::Group { id, items, .. } => {
                *id = None;
                *items = quiet(items);
            }
            Item::Layer(l) => l.items = quiet(&l.items),
            _ => {}
        }
    }
    items
}

/// How solid a shape's fill is: a clear one casts as clear a shadow.
fn solidity(items: &[Item]) -> f64 {
    let of = |css: &str| {
        css.strip_prefix("rgba(").and_then(|v| v.strip_suffix(')')?.rsplit(',').next()?.trim().parse::<f64>().ok()).unwrap_or(1.0)
    };
    items
        .iter()
        .find_map(|i| match i {
            Item::Path { fill: Some(fill), .. } | Item::Rect { fill: Some(fill), .. } => Some(of(fill)),
            Item::Layer(l) => l.alpha,
            _ => None,
        })
        .unwrap_or(1.0)
}

/// The outlines of everything filled.
fn covering(items: &[Item]) -> String {
    items
        .iter()
        .filter_map(|i| match i {
            Item::Path { d, fill: Some(_), ink: false, .. } => Some(d.clone()),
            Item::Rect { x, y, w, h, .. } | Item::Image { x, y, w, h, .. } | Item::Tile { x, y, w, h, .. } => {
                Some(boxed([*x, *y, x + w, y + h]))
            }
            Item::Layer(l) if !l.line && l.tile == 0.0 => match &l.path {
                Some(d) => Some(outline::write(&outline::parse(d), l.x, l.y)),
                None => Some(boxed([l.x, l.y, l.x + l.w, l.y + l.h])),
            },
            _ => None,
        })
        .collect()
}

/// A shadow inside the shape `d`: of everything around it, falling in.
fn inner_shadow(s: &Shadow, d: &str, b: &Boxed) -> Option<Item> {
    let runs = outline::parse(d);
    let [x0, y0, x1, y1] = outline::bounds(&runs)?;
    let m = Shadow { scale: [1.0; 2], skew: [0.0; 2], ..s.clone() }.matrix(b);
    let past = s.away + s.blur * DEVIATIONS + 8.0;
    let around = [x0 - past, y0 - past, x1 + past, y1 + past];
    // Wound the other way, so the shape is a hole in it.
    let [l, t, rr, bb] = around;
    let mut corners = [[l, t], [rr, t], [rr, bb], [l, bb]];
    if outline::area(&runs) > 0.0 {
        corners.reverse();
    }
    let sides = corners[1..].iter().map(|p| outline::Seg::Line(*p)).collect();
    let mut hole = vec![Run { start: corners[0], segs: sides, closed: true }];
    hole.extend(runs);
    // Everything's placed from the layer's corner.
    let item = Item::Path {
        x: 0.0,
        y: 0.0,
        d: outline::write(&hole, m[4] - l, m[5] - t),
        fill: Some(INK.into()),
        stroke: None,
        sw: 0.0,
        dash: "solid",
        ink: false,
    };
    let shadow = Layer {
        x: r(l),
        y: r(t),
        w: r(rr - l),
        h: r(bb - t),
        tint: Some(hex(s.color)),
        blur: r(s.blur),
        alpha: solid(s.color.alpha),
        items: vec![item],
        ..Default::default()
    };
    Some(through(d.to_string(), b.w, b.h, vec![Item::Layer(Box::new(shadow))]))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOX: Boxed = Boxed { x: 0.0, y: 0.0, w: 200.0, h: 100.0, rot: 0.0, flip_h: false, flip_v: false, group_mirrors: false };

    fn shadow() -> Shadow {
        Shadow {
            color: Rgba { rgb: office_core::drawing::Rgb::BLACK, alpha: 0.5 },
            blur: 0.0,
            away: 10.0,
            angle: 90.0,
            scale: [1.0; 2],
            skew: [0.0; 2],
            align: [0.5; 2],
            turns: true,
        }
    }

    fn at(m: [f64; 6], x: f64, y: f64) -> (f64, f64) {
        (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
    }

    #[test]
    fn a_shadow_falls_down_the_slide_or_turns_with_its_shape() {
        let turned = Boxed { rot: 90.0, ..BOX };
        assert_eq!(shadow().matrix(&turned), [1.0, 0.0, 0.0, 1.0, 0.0, 10.0]);
        // Down the slide is right in a shape turned a quarter clockwise.
        assert_eq!(Shadow { turns: false, ..shadow() }.matrix(&turned), [1.0, 0.0, 0.0, 1.0, 10.0, 0.0]);
        assert_eq!(shadow().matrix(&Boxed { flip_v: true, ..BOX }), [1.0, 0.0, 0.0, 1.0, 0.0, -10.0], "still down");
    }

    #[test]
    fn a_shadow_is_scaled_about_the_point_it_stays_at() {
        let s = Shadow { away: 0.0, scale: [2.0, 0.5], align: [0.0, 1.0], ..shadow() };
        let m = s.matrix(&BOX);
        assert_eq!((at(m, 0.0, 100.0), at(m, 200.0, 0.0)), ((0.0, 100.0), (400.0, 50.0)));
        // Upside down about its bottom edge, as a reflection is.
        let m = Shadow { away: 0.0, scale: [1.0, -1.0], align: [0.0, 1.0], ..shadow() }.matrix(&BOX);
        assert_eq!((at(m, 30.0, 100.0), at(m, 30.0, 0.0)), ((30.0, 100.0), (30.0, 200.0)));
    }

    #[test]
    fn what_casts_a_shadow_is_the_shape_not_its_colors() {
        let picture = |media: &str| Item::Image { x: 0.0, y: 0.0, w: 10.0, h: 10.0, media: media.into(), crop: None, id: Some("1".into()) };
        let cast = silhouette(&[picture("a.JPG"), picture("a.png")], 0.0);
        assert!(matches!(&cast[..], [Item::Path { fill: Some(_), stroke: None, .. }, Item::Image { id: None, .. }]), "{cast:?}");
        let grown = silhouette(&[picture("a.png")], 3.0);
        assert!(matches!(&grown[..], [Item::Path { sw: 6.0, stroke: Some(_), .. }]), "{grown:?}");
    }
}
