//! Fills that are more than one color, for the shapes of other documents ([`super::draw::paint_shape`]):
//! gradients, pictures and patterns ([`super::pattern`]). A gradient is worked out for the box it covers and drawn as rectangles with a
//! CSS gradient, which the page, its canvas and its PDF all draw, shown through the shape's outline.

use office_core::drawing::{Color, ColorBase, Rgba};
use office_core::units::parse_bool;
use office_core::xml::{ns, Element};
use office_engine::display::{r, Item, Layer};

use super::pattern::pattern;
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

/// An entry of one of the theme's lists of looks (`fillStyleLst`, `effectStyleLst`…), counted from 1.
pub fn theme_look<'a>(paint: &Paint<'a>, list: &str, idx: usize) -> Option<&'a Element> {
    paint.theme()?.format_scheme.as_ref()?.child(ns::A, list)?.elements().nth(idx.checked_sub(1)?)
}

/// A percentage as a share.
pub fn percent(v: &str) -> Option<f64> {
    let v = match v.strip_suffix('%') {
        Some(p) => p.parse::<f64>().ok()? / 100.0,
        None => v.parse::<f64>().ok()? / 100_000.0,
    };
    v.is_finite().then_some(v.clamp(-1e4, 1e4))
}

/// A color in a gradient, and how far along it is, from 0 to 1.
type Stop = (f64, Rgba);

/// Where a fill goes: its box's size, and how the shape it fills is turned and flipped on the page.
#[derive(Copy, Clone, Debug, Default)]
pub struct Area {
    pub w: f64,
    pub h: f64,
    pub rot: f64,
    pub flip_h: bool,
    pub flip_v: bool,
}

/// How big a picture is, in pixels, from its part.
pub type SizeOf<'a> = &'a dyn Fn(&str) -> Option<(f64, f64)>;

/// What the shape with these properties is filled with, over `a`, if that's more than one color.
/// `media` finds a picture by its relationship.
pub fn rich(paint: &Paint, shape: &Element, a: &Area, media: &dyn Fn(&str) -> Option<String>, size: SizeOf) -> Option<Vec<Item>> {
    let props = shape.child(ns::P, "spPr");
    let own = props.and_then(|p| p.elements().find(|e| e.in_ns(ns::A) && (e.local.ends_with("Fill"))));
    let (fill, with) = match own {
        Some(fill) => (fill, None),
        None => {
            let reference = shape.child(ns::P, "style")?.child(ns::A, "fillRef")?;
            (theme_look(paint, "fillStyleLst", reference.attr("idx")?.parse().ok()?)?, Color::in_drawingml(reference))
        }
    };
    match fill.local.as_str() {
        "gradFill" => gradient(paint, fill, with.as_ref(), a),
        "blipFill" => picture(fill, a, media, size),
        "pattFill" => pattern(paint, fill, with.as_ref(), a),
        _ => None,
    }
}

fn sides(e: &Element) -> [f64; 4] {
    ["l", "t", "r", "b"].map(|k| e.attr(k).and_then(percent).unwrap_or(0.0))
}

fn gradient(paint: &Paint, xml: &Element, with: Option<&Color>, a: &Area) -> Option<Vec<Item>> {
    let mut stops: Vec<Stop> = xml
        .child(ns::A, "gsLst")?
        .children_named(ns::A, "gs")
        // More than any app writes.
        .take(256)
        .filter_map(|g| {
            let at = g.attr("pos").and_then(percent).unwrap_or(0.0).clamp(0.0, 1.0);
            Some((at, paint.color(&themed(Color::in_drawingml(g)?, with))))
        })
        .collect();
    // They're nearly always in order already, and are few.
    for i in 1..stops.len() {
        let mut at = i;
        while at > 0 && stops[at - 1].0 > stops[at].0 {
            stops.swap(at - 1, at);
            at -= 1;
        }
    }
    let last = *stops.last()?;
    if stops.len() == 1 {
        stops.push(last);
    }
    let turns = xml.attr("rotWithShape").and_then(parse_bool).unwrap_or(true);
    if let Some(path) = xml.child(ns::A, "path") {
        let to = path.child(ns::A, "fillToRect").map(sides).unwrap_or([0.5; 4]);
        return Some(if path.attr("path") == Some("circle") { vec![round(&stops, to, a)] } else { rect(&stops, to, a) });
    }
    let lin = xml.child(ns::A, "lin");
    let mut angle = lin.and_then(|l| l.attr("ang")).and_then(|a| a.parse::<f64>().ok()).unwrap_or(0.0) / 60_000.0;
    if lin.and_then(|l| l.attr("scaled")).and_then(parse_bool).unwrap_or(false) {
        // Turned with the box's shape.
        let (s, c) = angle.to_radians().sin_cos();
        angle = (s * a.h).atan2(c * a.w).to_degrees();
    }
    if !turns {
        // Level on the page, over the box around the turned shape.
        let half = |w: f64, h: f64, deg: f64| {
            let (s, c) = deg.to_radians().sin_cos();
            (w * c).abs() + (h * s).abs()
        };
        let reach = half(half(a.w, a.h, a.rot), half(a.w, a.h, a.rot + 90.0), angle);
        angle -= a.rot;
        if a.flip_h {
            angle = 180.0 - angle;
        }
        if a.flip_v {
            angle = -angle;
        }
        let k = reach / half(a.w, a.h, angle).max(1e-6);
        stops.iter_mut().for_each(|s| s.0 = 0.5 + (s.0 - 0.5) * k);
    }
    Some(vec![fill([0.0, 0.0, a.w, a.h], linear(angle, stops.iter().copied()))])
}

/// The point a gradient goes out from, along one side: the one that stays put when the whole side is
/// scaled into the part between two shares of it.
fn focus(near: f64, far: f64) -> f64 {
    if (near + far).abs() < 1e-6 {
        0.5
    } else {
        (near / (near + far)).clamp(0.0, 1.0)
    }
}

/// Out from a point to the circle around the box.
fn round(stops: &[Stop], to: [f64; 4], a: &Area) -> Item {
    let (x, y) = (a.w * focus(to[0], to[2]), a.h * focus(to[1], to[3]));
    let reach = x.max(a.w - x).hypot(y.max(a.h - y));
    fill([0.0, 0.0, a.w, a.h], format!("radial-gradient(circle {}px at {}px {}px{})", r(reach), r(x), r(y), listed(stops.iter().copied())))
}

/// Out from a rectangle to the box: across for the sides, then over it down from the top and up from
/// the bottom.
fn rect(stops: &[Stop], to: [f64; 4], a: &Area) -> Vec<Item> {
    let inner = |size: f64, near: f64, far: f64| {
        let (p, q) = (size * near, size * (1.0 - far));
        let (p, q) = if p > q { ((p + q) / 2.0, (p + q) / 2.0) } else { (p, q) };
        (p.clamp(0.0, size), q.clamp(0.0, size))
    };
    let (w, h) = (a.w, a.h);
    let ((l, rr), (t, b)) = (inner(w, to[0], to[2]), inner(h, to[1], to[3]));
    let both = |lo: f64, hi: f64| {
        let near = stops.iter().rev().map(move |s| (lo * (1.0 - s.0), s.1));
        near.chain(stops.iter().map(move |s| (hi + (1.0 - hi) * s.0, s.1)))
    };
    let across = fill([0.0, 0.0, w, h], linear(0.0, both(l / w, rr / w)));
    let down = fill([0.0, 0.0, w, h], linear(90.0, both(t / h, b / h)));
    let points = |p: [f64; 8]| {
        let [a, b, c, d, e, f, g, h] = p.map(r);
        format!("M{a} {b}L{c} {d}L{e} {f}L{g} {h}Z")
    };
    let above = points([0.0, 0.0, w, 0.0, rr, t, l, t]) + &points([0.0, h, w, h, rr, b, l, b]);
    vec![across, through(above, w, h, vec![down])]
}

fn fill([x, y, w, h]: [f64; 4], css: String) -> Item {
    Item::Rect { x: r(x), y: r(y), w: r(w), h: r(h), fill: Some(css) }
}

/// A CSS linear gradient. DrawingML's angles start from left to right, CSS's from up.
fn linear(angle: f64, stops: impl Iterator<Item = Stop>) -> String {
    format!("linear-gradient({}deg{})", r((angle + 90.0).rem_euclid(360.0)), listed(stops))
}

fn listed(stops: impl Iterator<Item = Stop>) -> String {
    stops.map(|(at, c)| format!(",{} {}%", c.css(), r(at * 100.0) + 0.0)).collect()
}

/// Items shown through an outline.
pub fn through(d: String, w: f64, h: f64, items: Vec<Item>) -> Item {
    Item::Layer(Box::new(Layer { w: r(w), h: r(h), path: Some(d), items, ..Default::default() }))
}

/// The most copies of a picture drawn, for one that's tiled. With more, it's stretched.
const MAX_COPIES: f64 = 600.0;

fn picture(xml: &Element, a: &Area, media: &dyn Fn(&str) -> Option<String>, size: SizeOf) -> Option<Vec<Item>> {
    let blip = xml.child(ns::A, "blip")?;
    let media = media(blip.attr_ns(ns::R, "embed")?)?;
    let crop = xml.child(ns::A, "srcRect").map(sides).filter(|c| c.iter().any(|v| *v != 0.0));
    let one = |x: f64, y: f64, w: f64, h: f64| Item::Image { x: r(x), y: r(y), w: r(w), h: r(h), media: media.clone(), crop, id: None };
    let number = |e: &Element, k: &str| e.attr(k).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite()).unwrap_or(0.0) / 9525.0;
    let tile = xml.child(ns::A, "tile").and_then(|t| {
        let (w, h) = size(&media)?;
        let scale = |k: &str| t.attr(k).and_then(percent).unwrap_or(1.0).abs();
        let (w, h) = (w * scale("sx"), h * scale("sy"));
        let copies = (a.w / w + 2.0) * (a.h / h + 2.0);
        (w >= 1.0 && h >= 1.0 && copies < MAX_COPIES).then_some((t, w, h))
    });
    let items = match tile {
        Some((t, w, h)) => {
            let align = t.attr("algn").unwrap_or("tl");
            let from = |near: char, far: char, room: f64, by: f64, step: f64| {
                let share = if align.contains(near) && align != "ctr" {
                    0.0
                } else if align.contains(far) && align != "ctr" {
                    1.0
                } else {
                    0.5
                };
                ((room - step) * share + by).rem_euclid(step) - step
            };
            let (x0, y0) = (from('l', 'r', a.w, number(t, "tx"), w), from('t', 'b', a.h, number(t, "ty"), h));
            let flip = t.attr("flip").unwrap_or("none");
            let (over_x, over_y) = (flip.contains('x'), flip.contains('y'));
            let mut out = Vec::new();
            for (j, y) in (0..).map(|j| (j, y0 + f64::from(j) * h)).take_while(|(_, y)| *y < a.h) {
                for (i, x) in (0..).map(|i| (i, x0 + f64::from(i) * w)).take_while(|(_, x)| *x < a.w) {
                    // (The one the others are turned over from is the second, as they start before the box.)
                    let (fh, fv) = (over_x && i % 2 == 0, over_y && j % 2 == 0);
                    out.push(if fh || fv {
                        let (x, y, w, h) = (r(x), r(y), r(w), r(h));
                        Item::Group { x, y, w, h, rot: 0.0, fh, fv, clip: false, id: None, items: vec![one(0.0, 0.0, w, h)] }
                    } else {
                        one(x, y, w, h)
                    });
                }
            }
            out
        }
        None => {
            let [l, t, rr, b] = xml.path(ns::A, &["stretch", "fillRect"]).map(sides).unwrap_or_default();
            vec![one(a.w * l, a.h * t, a.w * (1.0 - l - rr), a.h * (1.0 - t - b))]
        }
    };
    let alpha = blip.child(ns::A, "alphaModFix").and_then(|a| a.attr("amt")).and_then(percent).unwrap_or(1.0).clamp(0.0, 1.0);
    Some(if alpha < 1.0 {
        vec![Item::Layer(Box::new(Layer { w: r(a.w), h: r(a.h), alpha: Some(r(alpha)), items, ..Default::default() }))]
    } else {
        items
    })
}
