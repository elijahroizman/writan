//! What shapes and frames look like and where they are, as DrawingML: fills, lines, shadows, places.
//!
//! A picture in a fill is written as `r:embed="media/image1.png"`, and whoever writes the part gives it
//! its relationship (`Relations::embed`).

use std::fmt::Write;

use office_legacy::geometry::angle;

use super::media::Media;
use super::{color, emu, path, percent, points, Element, Styles};

/// A shape's properties, from the style's own to the family's default.
#[derive(Clone, Default)]
pub struct Look<'a>(Vec<&'a Element>);

impl<'a> Look<'a> {
    /// The properties in `group` (`style:graphic-properties`) of a style and those it's based on.
    pub fn of(styles: &Styles<'a>, family: &str, name: Option<&str>, group: &str) -> Look<'a> {
        let chain = name.map(|n| styles.chain(family, n)).unwrap_or_default();
        Look(chain.into_iter().chain(styles.family_default(family)).filter_map(|s| s.child(group)).collect())
    }

    pub fn get(&self, name: &str) -> Option<&'a str> {
        self.0.iter().find_map(|e| e.attr(name))
    }

    /// This, then `other`.
    pub fn or(mut self, other: Look<'a>) -> Look<'a> {
        self.0.extend(other.0);
        self
    }

    pub fn is(&self, name: &str, value: &str) -> bool {
        self.get(name) == Some(value)
    }

    pub fn emu(&self, name: &str) -> Option<i64> {
        self.get(name).and_then(emu)
    }

    /// The nearest style's child of this name, such as a list style of its own.
    pub fn child(&self, name: &str) -> Option<&'a Element> {
        self.0.iter().find_map(|e| e.child(name))
    }

    /// Top, left, bottom and right, where a side of its own counts before the one for all, style by style.
    pub fn sides(&self, name: &str) -> [Option<&'a str>; 4] {
        ["top", "left", "bottom", "right"].map(|side| {
            let own = format!("{name}-{side}");
            self.0.iter().find_map(|e| e.attr(&own).or_else(|| e.attr(name)))
        })
    }
}

/// Where a shape is, in EMU: its box before it's turned about its middle and mirrored.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Placed {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// Degrees, clockwise.
    pub turn: f64,
    pub flip: (bool, bool),
}

/// How deep groups may nest. Office's own files stay far under it.
pub const DEEPEST_GROUP: usize = 48;

/// The farthest anything can be, or as large.
const FAR: f64 = 2e8;

fn length(e: &Element, name: &str) -> Option<f64> {
    e.attr(name).and_then(points).map(|p| (p * 12_700.0).clamp(-FAR, FAR))
}

impl Placed {
    pub fn of(e: &Element) -> Placed {
        let get = |name| length(e, name).unwrap_or(0.0);
        if e.attr("svg:x1").is_some() || e.attr("svg:x2").is_some() {
            let ((x1, y1), (x2, y2)) = ((get("svg:x1"), get("svg:y1")), (get("svg:x2"), get("svg:y2")));
            let flip = (x2 < x1, y2 < y1);
            return Placed { x: x1.min(x2), y: y1.min(y2), w: (x2 - x1).abs(), h: (y2 - y1).abs(), turn: 0.0, flip };
        }
        let mut out =
            Placed { x: get("svg:x"), y: get("svg:y"), w: get("svg:width").abs(), h: get("svg:height").abs(), ..Placed::default() };
        if let Some(r) = length(e, "svg:r") {
            (out.w, out.h) = (r * 2.0, r * 2.0);
        }
        if out.w == 0.0 && e.attr("svg:cx").is_some() {
            (out.x, out.y) = (get("svg:cx") - out.w / 2.0, get("svg:cy") - out.h / 2.0);
        }
        if let Some(geometry) = e.child("draw:enhanced-geometry") {
            out.flip = (geometry.attr("draw:mirror-horizontal") == Some("true"), geometry.attr("draw:mirror-vertical") == Some("true"));
        }
        if let Some(steps) = e.attr("draw:transform") {
            out.transform(steps);
        }
        out
    }

    /// `rotate (0.5) translate (2cm 3cm)`, done one after the other.
    fn transform(&mut self, steps: &str) {
        // x' = a x + c y + e, y' = b x + d y + f
        let mut all = [1.0, 0.0, 0.0, 1.0, self.x, self.y];
        for step in steps.split(')').take(32) {
            let Some((name, values)) = step.split_once('(') else { continue };
            let values: Vec<&str> = values.split([' ', ',']).filter(|v| !v.is_empty()).collect();
            let number = |i: usize| values.get(i).and_then(|v| v.parse::<f64>().ok()).filter(|n| n.is_finite());
            let far = |i: usize| values.get(i).and_then(|v| points(v)).map_or(0.0, |p| (p * 12_700.0).clamp(-FAR, FAR));
            let next = match name.trim().trim_start_matches(',').trim() {
                "rotate" => {
                    // Its angles turn left, in radians.
                    let (sin, cos) = number(0).unwrap_or(0.0).sin_cos();
                    [cos, -sin, sin, cos, 0.0, 0.0]
                }
                "translate" => [1.0, 0.0, 0.0, 1.0, far(0), far(1)],
                "scale" => {
                    let x = number(0).unwrap_or(1.0);
                    [x, 0.0, 0.0, number(1).unwrap_or(x), 0.0, 0.0]
                }
                "matrix" => {
                    let n = |i, or| number(i).unwrap_or(or);
                    [n(0, 1.0), n(1, 0.0), n(2, 0.0), n(3, 1.0), far(4), far(5)]
                }
                // DrawingML has nothing slanted.
                _ => continue,
            };
            let [a, b, c, d, e, f] = next;
            let [p, q, r, s, t, u] = all;
            all = [a * p + c * q, b * p + d * q, a * r + c * s, b * r + d * s, a * t + c * u + e, b * t + d * u + f];
        }
        let [a, b, c, d, e, f] = all;
        let middle = (a * self.w / 2.0 + c * self.h / 2.0 + e, b * self.w / 2.0 + d * self.h / 2.0 + f);
        let (across, down) = (a.hypot(b), c.hypot(d));
        if ![middle.0, middle.1, across, down].iter().all(|v| v.is_finite()) {
            return;
        }
        self.w = (self.w * across).min(FAR);
        self.h = (self.h * down).min(FAR);
        self.x = (middle.0 - self.w / 2.0).clamp(-FAR, FAR);
        self.y = (middle.1 - self.h / 2.0).clamp(-FAR, FAR);
        self.turn = b.atan2(a).to_degrees();
        if a * d - b * c < 0.0 {
            self.flip.1 = !self.flip.1;
        }
        // One that's mirrored one way turns the other way.
        if self.flip.0 != self.flip.1 {
            self.turn = -self.turn;
        }
        if self.turn.abs() < 0.005 {
            self.turn = 0.0;
        }
    }

    /// The box around it as it's turned: left, top, right, bottom.
    pub fn bounds(&self) -> [f64; 4] {
        let (sin, cos) = self.turn.to_radians().sin_cos();
        let (w, h) = ((self.w * cos).abs() + (self.h * sin).abs(), (self.w * sin).abs() + (self.h * cos).abs());
        let (x, y) = (self.x + self.w / 2.0, self.y + self.h / 2.0);
        [x - w / 2.0, y - h / 2.0, x + w / 2.0, y + h / 2.0]
    }

    /// `a:xfrm`, or what `tag` says.
    pub fn write(&self, tag: &str) -> String {
        let mut out = format!("<{tag}");
        let turn = angle(self.turn).round() as i64 % 21_600_000;
        if turn != 0 {
            _ = write!(out, " rot=\"{turn}\"");
        }
        for (name, on) in [("flipH", self.flip.0), ("flipV", self.flip.1)] {
            if on {
                _ = write!(out, " {name}=\"1\"");
            }
        }
        _ = write!(out, "><a:off x=\"{:.0}\" y=\"{:.0}\"/><a:ext cx=\"{:.0}\" cy=\"{:.0}\"/></{tag}>", self.x, self.y, self.w, self.h);
        out
    }
}

/// Whether what's drawn is a line, with no inside to fill.
pub fn is_line(e: &Element) -> bool {
    matches!(e.name.as_str(), "draw:line" | "draw:connector" | "draw:polyline" | "draw:measure")
}

/// A shape's outline. A path that says where it is in its own units can move it (`at`).
pub fn outline(e: &Element, look: &Look, at: &Placed) -> String {
    let (w, h) = (at.w.max(1.0), at.h.max(1.0));
    match e.name.as_str() {
        "draw:custom-shape" => e.child("draw:enhanced-geometry").map_or_else(|| path::preset("rect"), |g| path::enhanced(g, w, h)),
        "draw:ellipse" | "draw:circle" => {
            let turn =
                |name| e.attr(name).and_then(|v| v.trim_end_matches("deg").parse::<f64>().ok()).filter(|n| n.is_finite()).unwrap_or(0.0);
            path::slice(e.attr("draw:kind").unwrap_or("full"), turn("draw:start-angle"), turn("draw:end-angle"))
        }
        "draw:line" | "draw:measure" => path::preset("line"),
        "draw:connector" => connector(e, at),
        "draw:polygon" => path::polygon(e, true, at.w, at.h),
        "draw:polyline" => path::polygon(e, false, at.w, at.h),
        "draw:regular-polygon" => path::regular(e, w, h),
        "draw:path" => path::svg(e, at.w, at.h).unwrap_or_else(|| path::preset("rect")),
        _ => {
            let radius = length(e, "draw:corner-radius").or_else(|| length(e, "svg:rx"));
            path::rectangle(radius.or_else(|| look.emu("draw:corner-radius").map(|r| r as f64)).unwrap_or(0.0), w, h)
        }
    }
}

/// A connector: straight, or with corners when its path has them the way Office's do.
fn connector(e: &Element, at: &Placed) -> String {
    let kind = e.attr("draw:type").unwrap_or("standard");
    if kind == "line" || at.w < 1.0 || at.h < 1.0 {
        return path::preset("straightConnector1");
    }
    let steps = e.attr("svg:d").map(path::steps).unwrap_or_default();
    if kind == "curve" {
        return path::preset("curvedConnector3");
    }
    let mut corners: Vec<(f64, f64)> = steps
        .iter()
        .filter_map(|s| match s {
            path::Step::Move(p) | path::Step::Line(p) => Some(*p),
            _ => None,
        })
        .collect();
    corners.dedup();
    match corners[..] {
        // Out sideways, then up or down, then sideways again.
        [a, b, c, d] if a.1 == b.1 && b.0 == c.0 && c.1 == d.1 && a.0 != d.0 => {
            let share = ((b.0 - a.0) / (d.0 - a.0) * 100_000.0).clamp(-1e9, 1e9);
            format!("<a:prstGeom prst=\"bentConnector3\"><a:avLst><a:gd name=\"adj1\" fmla=\"val {share:.0}\"/></a:avLst></a:prstGeom>")
        }
        [] => path::preset("bentConnector3"),
        // Its path is as the shape would be if it wasn't mirrored.
        _ => {
            let side = |f: fn(&(f64, f64)) -> f64| corners.iter().map(f).fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(v), h.max(v)));
            let ((l, r), (t, b)) = (side(|p| p.0), side(|p| p.1));
            // One that goes round outside its ends' box is drawn there, at its own scale.
            let (sx, sy) = (
                at.w / (corners[corners.len() - 1].0 - corners[0].0).abs().max(1e-9),
                at.h / (corners[corners.len() - 1].1 - corners[0].1).abs().max(1e-9),
            );
            if !(sx.is_finite() && sy.is_finite()) || r - l <= 0.0 || b - t <= 0.0 {
                return path::preset("straightConnector1");
            }
            let first = corners[0];
            let mut path = office_legacy::geometry::Path::new(at.w, at.h, (0.0, 0.0));
            path.unfilled = true;
            for (i, p) in corners.iter().take(64).enumerate() {
                // From the first end, the way to the other.
                let to = |v: f64, from: f64, scale: f64, back: bool| (v - from) * scale * if back { -1.0 } else { 1.0 };
                let p = (to(p.0, first.0, sx.min(1e6), at.flip.0), to(p.1, first.1, sy.min(1e6), at.flip.1));
                path.step(if i == 0 { "moveTo" } else { "lnTo" }, &[p]);
            }
            path.end();
            office_legacy::geometry::custom(&path.out, None)
        }
    }
}

// ---- fills ----

fn write_color(out: &mut String, [r, g, b]: [u8; 3], opacity: f64) {
    _ = write!(out, "<a:srgbClr val=\"{r:02X}{g:02X}{b:02X}\"");
    if opacity >= 0.9995 {
        out.push_str("/>");
    } else {
        _ = write!(out, "><a:alpha val=\"{:.0}\"/></a:srgbClr>", opacity.max(0.0) * 100_000.0);
    }
}

pub fn solid(color: [u8; 3], opacity: f64) -> String {
    let mut out = String::from("<a:solidFill>");
    write_color(&mut out, color, opacity);
    out + "</a:solidFill>"
}

fn share(v: Option<&str>) -> Option<f64> {
    v.and_then(percent).map(|p| (p / 100.0).clamp(0.0, 1.0))
}

/// Where a gradient's colors are, from its start to its end.
type Stops = Vec<(f64, [u8; 3])>;

fn gradient_stops(e: &Element) -> Stops {
    let value = |v: Option<&str>| v.and_then(color);
    let mut stops: Stops = e
        .all("loext:gradient-stop")
        .chain(e.all("draw:gradient-stop"))
        .take(64)
        .filter_map(|s| {
            Some((
                s.attr("svg:offset")?.parse::<f64>().ok()?.clamp(0.0, 1.0),
                value(s.attr("loext:color-value").or(s.attr("svg:stop-color")))?,
            ))
        })
        .collect();
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    if stops.len() < 2 {
        let dim = |c: [u8; 3], name| {
            let by = share(e.attr(name)).unwrap_or(1.0);
            c.map(|v| (v as f64 * by).round() as u8)
        };
        stops = vec![
            (0.0, dim(value(e.attr("draw:start-color")).unwrap_or([0; 3]), "draw:start-intensity")),
            (1.0, dim(value(e.attr("draw:end-color")).unwrap_or([255; 3]), "draw:end-intensity")),
        ];
    }
    stops
}

/// Degrees, from tenths of them or as `45deg`.
fn gradient_angle(e: &Element) -> f64 {
    let v = e.attr("draw:angle").unwrap_or("0");
    let number = |v: &str| v.parse::<f64>().ok().filter(|n| n.is_finite()).unwrap_or(0.0);
    match v.strip_suffix("deg") {
        Some(v) => number(v),
        None => match v.strip_suffix("rad") {
            Some(v) => number(v).to_degrees(),
            None => number(v) / 10.0,
        },
    }
}

/// `a:gradFill`. The opacity at each place comes from `opacity`.
fn gradient(e: &Element, stops: Stops, opacity: &dyn Fn(f64) -> f64) -> String {
    let border = share(e.attr("draw:border")).unwrap_or(0.0).min(0.99);
    let kind = e.attr("draw:style").unwrap_or("linear");
    // The color it starts with has the border to itself.
    let mut placed: Vec<(f64, [u8; 3], f64)> = stops.iter().map(|s| (border + s.0 * (1.0 - border), s.1, opacity(s.0))).collect();
    if border > 0.0 {
        placed.insert(0, (0.0, placed[0].1, placed[0].2));
    }
    let linear = matches!(kind, "linear" | "axial");
    if kind == "axial" {
        // From both edges to the middle, where it ends... which is where it starts.
        let half: Vec<_> = placed.iter().map(|s| ((1.0 - s.0) / 2.0, s.1, s.2)).rev().collect();
        let other: Vec<_> = placed.iter().map(|s| (0.5 + s.0 / 2.0, s.1, s.2)).collect();
        placed = half;
        placed.extend(other);
    } else if !linear {
        // Ours start at the edge, and DrawingML's in the middle.
        placed.reverse();
        placed.iter_mut().for_each(|s| s.0 = 1.0 - s.0);
    }
    let mut out = String::from("<a:gradFill rotWithShape=\"1\"><a:gsLst>");
    let mut before = None;
    for (at, color, opacity) in placed {
        let at = (at * 100_000.0).round() as i64;
        if before.replace((at, color)) == Some((at, color)) {
            continue;
        }
        _ = write!(out, "<a:gs pos=\"{at}\">");
        write_color(&mut out, color, opacity);
        out.push_str("</a:gs>");
    }
    // It must have two.
    if out.matches("<a:gs ").count() < 2 {
        out.push_str("<a:gs pos=\"100000\">");
        write_color(&mut out, stops[0].1, opacity(0.0));
        out.push_str("</a:gs>");
    }
    out.push_str("</a:gsLst>");
    if linear {
        _ = write!(out, "<a:lin ang=\"{:.0}\" scaled=\"0\"/>", angle(90.0 - gradient_angle(e)));
    } else {
        let at = |name| (share(e.attr(name)).unwrap_or(0.5) * 100_000.0).round() as i64;
        let (x, y) = (at("draw:cx"), at("draw:cy"));
        let path = if matches!(kind, "radial" | "ellipsoid") { "circle" } else { "rect" };
        _ = write!(out, "<a:path path=\"{path}\"><a:fillToRect l=\"{x}\" t=\"{y}\" r=\"{}\" b=\"{}\"/></a:path>", 100_000 - x, 100_000 - y);
    }
    out + "</a:gradFill>"
}

/// The fill `draw:fill` and the rest say, on something `w` by `h` EMU. `None` if they say nothing and
/// neither does `usual`, the kind of fill it has then.
pub fn fill(look: &Look, styles: &Styles, media: &mut Media, (w, h): (f64, f64), usual: &str) -> Option<String> {
    let opacity = share(look.get("draw:opacity")).unwrap_or(1.0);
    let front = look.get("draw:fill-color").and_then(color);
    let plain = || Some(solid(front.unwrap_or([0x72, 0x9F, 0xCF]), opacity));
    Some(match look.get("draw:fill").unwrap_or(usual) {
        "" => return None,
        "none" => "<a:noFill/>".into(),
        "gradient" => match look.get("draw:fill-gradient-name").and_then(|n| styles.named("draw:gradient", n)) {
            Some(g) => {
                let see = look.get("draw:opacity-name").and_then(|n| styles.named("draw:opacity", n));
                gradient(g, gradient_stops(g), &|at| see.map_or(opacity, |s| opacity_at(s, at)))
            }
            None => return plain(),
        },
        "hatch" => match look.get("draw:fill-hatch-name").and_then(|n| styles.named("draw:hatch", n)) {
            Some(hatch) => hatched(hatch, look, front),
            None => return plain(),
        },
        "bitmap" => {
            let image = look.get("draw:fill-image-name").and_then(|n| styles.named("draw:fill-image", n));
            let Some(picture) = image.and_then(|i| media.image(i)) else { return plain() };
            let mut out = format!("<a:blipFill dpi=\"0\" rotWithShape=\"1\"><a:blip r:embed=\"media/{}\"", picture.file);
            match opacity {
                0.9995.. => out.push_str("/>"),
                _ => _ = write!(out, "><a:alphaModFix amt=\"{:.0}\"/></a:blip>", opacity * 100_000.0),
            }
            out.push_str("<a:srcRect/>");
            let natural = picture.size.map(|(w, h)| (w * 12_700.0, h * 12_700.0));
            // How large it's drawn: a length, a share of the shape, or as it is.
            let side = |name, whole: f64, own: Option<f64>| {
                match look.get(name) {
                    Some(v) if v.ends_with('%') => percent(v).map(|p| p / 100.0 * whole),
                    Some(v) => emu(v).map(|v| v as f64),
                    None => None,
                }
                .filter(|v| *v > 0.0)
                .or(own)
            };
            let size = side("draw:fill-image-width", w, natural.map(|n| n.0)).zip(side("draw:fill-image-height", h, natural.map(|n| n.1)));
            match (look.get("style:repeat").unwrap_or("repeat"), size, natural) {
                ("repeat", Some(size), Some(natural)) if natural.0 > 0.0 && natural.1 > 0.0 => {
                    let scale = |a: f64, b: f64| (a / b * 100_000.0).round().clamp(1.0, 1e9);
                    _ = write!(
                        out,
                        "<a:tile tx=\"0\" ty=\"0\" sx=\"{:.0}\" sy=\"{:.0}\" flip=\"none\" algn=\"{}\"/>",
                        scale(size.0, natural.0),
                        scale(size.1, natural.1),
                        corner(look)
                    );
                }
                ("no-repeat", Some(size), _) if w > 0.0 && h > 0.0 => {
                    let inset = |whole: f64, part: f64, side: f64| ((1.0 - part / whole) * side * 100_000.0).round().clamp(-1e6, 1e6);
                    let (x, y) = match corner(look) {
                        "tl" => (0.0, 0.0),
                        "t" => (0.5, 0.0),
                        "tr" => (1.0, 0.0),
                        "l" => (0.0, 0.5),
                        "r" => (1.0, 0.5),
                        "bl" => (0.0, 1.0),
                        "b" => (0.5, 1.0),
                        "br" => (1.0, 1.0),
                        _ => (0.5, 0.5),
                    };
                    _ = write!(
                        out,
                        "<a:stretch><a:fillRect l=\"{}\" t=\"{}\" r=\"{}\" b=\"{}\"/></a:stretch>",
                        inset(w, size.0, x),
                        inset(h, size.1, y),
                        inset(w, size.0, 1.0 - x),
                        inset(h, size.1, 1.0 - y)
                    );
                }
                _ => out.push_str("<a:stretch><a:fillRect/></a:stretch>"),
            }
            out + "</a:blipFill>"
        }
        _ => match look.get("draw:opacity-name").and_then(|n| styles.named("draw:opacity", n)) {
            Some(see) => {
                let color = front.unwrap_or([0x72, 0x9F, 0xCF]);
                gradient(see, vec![(0.0, color), (1.0, color)], &|at| opacity_at(see, at))
            }
            None => return plain(),
        },
    })
}

fn opacity_at(e: &Element, at: f64) -> f64 {
    let end = |name, or| share(e.attr(name)).unwrap_or(or);
    let (a, b) = (end("draw:start", 1.0), end("draw:end", 1.0));
    a + (b - a) * at
}

fn corner(look: &Look) -> &'static str {
    match look.get("draw:fill-image-ref-point") {
        Some("top-left") => "tl",
        Some("top") => "t",
        Some("top-right") => "tr",
        Some("left") => "l",
        Some("right") => "r",
        Some("bottom-left") => "bl",
        Some("bottom") => "b",
        Some("bottom-right") => "br",
        _ => "ctr",
    }
}

/// Lines across the shape, as the pattern of Office's most like them.
fn hatched(e: &Element, look: &Look, back: Option<[u8; 3]>) -> String {
    let tenths = e.attr("draw:rotation").map_or(0.0, |v| match v.strip_suffix("deg") {
        Some(v) => v.parse::<f64>().unwrap_or(0.0) * 10.0,
        None => v.parse::<f64>().unwrap_or(0.0),
    });
    let turn = ((tenths / 450.0).round() as i64).rem_euclid(4);
    let wide = e.attr("draw:distance").and_then(points).unwrap_or(3.0) > 6.0;
    let name = match (e.attr("draw:style").unwrap_or("single"), turn) {
        ("single", 0) => "ltHorz",
        ("single", 1) if wide => "wdUpDiag",
        ("single", 1) => "ltUpDiag",
        ("single", 2) => "ltVert",
        ("single", _) if wide => "wdDnDiag",
        ("single", _) => "ltDnDiag",
        (_, 0 | 2) if wide => "lgGrid",
        (_, 0 | 2) => "smGrid",
        _ => "openDmnd",
    };
    let mut out = format!("<a:pattFill prst=\"{name}\"><a:fgClr>");
    write_color(&mut out, e.attr("draw:color").and_then(color).unwrap_or([0; 3]), 1.0);
    out.push_str("</a:fgClr><a:bgClr>");
    match back.filter(|_| look.is("draw:fill-hatch-solid", "true")) {
        Some(back) => write_color(&mut out, back, 1.0),
        None => write_color(&mut out, [255; 3], 0.0),
    }
    out + "</a:bgClr></a:pattFill>"
}

// ---- lines and shadows ----

/// `a:ln`. `None` if the shape says nothing about its line and `usual` is empty.
pub fn line(look: &Look, styles: &Styles, usual: &str) -> Option<String> {
    let stroke = look.get("draw:stroke").unwrap_or(usual);
    if stroke.is_empty() {
        return None;
    }
    if stroke == "none" {
        return Some("<a:ln><a:noFill/></a:ln>".into());
    }
    let width = look.emu("svg:stroke-width").unwrap_or(0).clamp(0, 20_116_800);
    let mut out = format!("<a:ln w=\"{width}\"");
    let dash = (stroke == "dash").then(|| look.get("draw:stroke-dash").and_then(|n| styles.named("draw:stroke-dash", n))).flatten();
    match look.get("svg:stroke-linecap") {
        Some("round") => out.push_str(" cap=\"rnd\""),
        Some("square") => out.push_str(" cap=\"sq\""),
        _ if dash.is_some_and(|d| d.attr("draw:style") == Some("round")) => out.push_str(" cap=\"rnd\""),
        _ => {}
    }
    out.push('>');
    let opacity = share(look.get("svg:stroke-opacity")).unwrap_or(1.0);
    out.push_str(&solid(look.get("svg:stroke-color").and_then(color).unwrap_or([0; 3]), opacity));
    if let Some(d) = dash {
        // In the line's own widths. Lengths of a thin line are counted in points.
        let unit = if width > 0 { width as f64 } else { 12_700.0 };
        let get = |name: &str, or: f64| match d.attr(name) {
            Some(v) if v.ends_with('%') => percent(v).map_or(or, |p| p / 100.0),
            Some(v) => emu(v).map_or(or, |v| v as f64 / unit),
            None => or,
        };
        let gap = get("draw:distance", 1.0);
        let mut dashes = Vec::new();
        for (count, length) in [("draw:dots1", "draw:dots1-length"), ("draw:dots2", "draw:dots2-length")] {
            let count = d.attr(count).and_then(|v| v.parse::<usize>().ok()).unwrap_or(0).min(8);
            dashes.extend(std::iter::repeat_n(get(length, 1.0), count));
        }
        if !dashes.is_empty() {
            out.push_str("<a:custDash>");
            for dash in dashes {
                let share = |v: f64| (v.clamp(0.0, 10_000.0) * 100_000.0).round().max(1.0) as i64;
                _ = write!(out, "<a:ds d=\"{}\" sp=\"{}\"/>", share(dash), share(gap));
            }
            out.push_str("</a:custDash>");
        }
    }
    match look.get("draw:stroke-linejoin") {
        Some("bevel") => out.push_str("<a:bevel/>"),
        Some("miter") => out.push_str("<a:miter lim=\"800000\"/>"),
        Some("round") => out.push_str("<a:round/>"),
        _ => {}
    }
    for (tag, end) in [("headEnd", "start"), ("tailEnd", "end")] {
        let Some(name) = look.get(&format!("draw:marker-{end}")).filter(|n| !n.is_empty()) else { continue };
        let name = name.to_ascii_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
        let kind = if has(&["circle", "oval"]) {
            "oval"
        } else if has(&["diamond", "square"]) {
            "diamond"
        } else if has(&["concave", "stealth"]) {
            "stealth"
        } else if has(&["line", "open"]) {
            "arrow"
        } else {
            "triangle"
        };
        // Office's come in three sizes, two, three and five times the line's width.
        let wide = look.emu(&format!("draw:marker-{end}-width")).unwrap_or(38_100) as f64 / (width.max(12_700)) as f64;
        let size = if wide < 2.5 {
            "sm"
        } else if wide < 4.0 {
            "med"
        } else {
            "lg"
        };
        _ = write!(out, "<a:{tag} type=\"{kind}\" w=\"{size}\" len=\"{size}\"/>");
    }
    Some(out + "</a:ln>")
}

pub fn shadow(look: &Look) -> String {
    let (x, y, color, opacity, blur) = if look.is("draw:shadow", "visible") {
        (
            look.emu("draw:shadow-offset-x").unwrap_or(0),
            look.emu("draw:shadow-offset-y").unwrap_or(0),
            look.get("draw:shadow-color").and_then(color).unwrap_or([128; 3]),
            share(look.get("draw:shadow-opacity")).unwrap_or(1.0),
            look.emu("loext:shadow-blur").unwrap_or(0),
        )
    } else {
        // A text frame's: `#808080 0.1cm 0.1cm`.
        let parts: Vec<&str> = look.get("style:shadow").unwrap_or("none").split_whitespace().collect();
        let (Some(c), [Some(x), Some(y)]) = (parts.iter().find_map(|p| color(p)), [1, 2].map(|i| parts.get(i).and_then(|p| emu(p)))) else {
            return String::new();
        };
        (x, y, c, 1.0, 0)
    };
    let (x, y) = (x.clamp(-10_000_000, 10_000_000) as f64, y.clamp(-10_000_000, 10_000_000) as f64);
    let mut out = format!(
        "<a:effectLst><a:outerShdw blurRad=\"{}\" dist=\"{:.0}\" dir=\"{:.0}\" algn=\"ctr\" rotWithShape=\"0\">",
        blur.clamp(0, 10_000_000),
        x.hypot(y),
        angle(y.atan2(x).to_degrees())
    );
    write_color(&mut out, color, opacity);
    out + "</a:outerShdw></a:effectLst>"
}

/// How much `fo:clip` cuts off a picture this large (points), as thousandths of a percent of it: left,
/// top, right, bottom.
pub fn crop(clip: Option<&str>, size: Option<(f64, f64)>) -> [i32; 4] {
    let inside = clip.and_then(|c| c.trim().strip_prefix("rect(")?.strip_suffix(')'));
    let (Some(inside), Some((w, h))) = (inside, size.filter(|s| s.0 > 0.0 && s.1 > 0.0)) else { return [0; 4] };
    let cut: Vec<f64> = inside.split([',', ' ']).filter(|v| !v.is_empty()).map(|v| points(v).unwrap_or(0.0)).collect();
    let [top, right, bottom, left] = cut[..] else { return [0; 4] };
    let share = |cut: f64, side: f64| (cut / side * 100_000.0).round().clamp(-1e7, 1e7) as i32;
    let out = [share(left, w), share(top, h), share(right, w), share(bottom, h)];
    // Nothing of it would be left.
    if out[0] + out[2] >= 99_999 || out[1] + out[3] >= 99_999 {
        [0; 4]
    } else {
        out
    }
}

/// What changes a picture's colors, inside its `a:blip`.
pub fn recolored(look: &Look) -> String {
    let mut out = String::new();
    match look.get("draw:color-mode") {
        Some("greyscale") => out.push_str("<a:grayscl/>"),
        Some("mono") => out.push_str("<a:biLevel thresh=\"50000\"/>"),
        Some("watermark") => out.push_str("<a:lum bright=\"70000\" contrast=\"-70000\"/>"),
        _ => {}
    }
    let get = |name| look.get(name).and_then(percent).unwrap_or(0.0).clamp(-100.0, 100.0) * 1000.0;
    let (bright, contrast) = (get("draw:luminance"), get("draw:contrast"));
    if bright != 0.0 || contrast != 0.0 {
        _ = write!(out, "<a:lum bright=\"{bright:.0}\" contrast=\"{contrast:.0}\"/>");
    }
    if let Some(opacity) = share(look.get("draw:image-opacity")).filter(|o| *o < 0.9995) {
        _ = write!(out, "<a:alphaModFix amt=\"{:.0}\"/>", opacity * 100_000.0);
    }
    out
}

/// Text turned in its shape, as an attribute for `bodyPr`.
pub fn text_turn(e: &Element) -> &'static str {
    let turn = e.child("draw:enhanced-geometry").and_then(|g| g.attr("draw:text-rotate-angle")).and_then(|v| v.parse::<f64>().ok());
    match turn.unwrap_or(0.0).rem_euclid(360.0) as i32 {
        45..135 => "vert=\"vert\" ",
        225..315 => "vert=\"vert270\" ",
        _ => "",
    }
}

/// Text whose lines run down or up the page, as an attribute for `bodyPr`.
pub fn vertical(mode: Option<&str>) -> &'static str {
    match mode {
        Some("tb-rl" | "tb") => "vert=\"eaVert\" ",
        Some("tb-lr") => "vert=\"mongolianVert\" ",
        Some("bt-lr") => "vert=\"vert270\" ",
        Some("tb-rl90") => "vert=\"vert\" ",
        _ => "",
    }
}

/// Fontwork: what bends a shape's text into its form, inside `bodyPr`.
pub fn warp(e: &Element) -> Option<String> {
    let geometry = e.child("draw:enhanced-geometry")?;
    let kind = geometry.attr("draw:type").unwrap_or("");
    if !kind.starts_with("fontwork-") && geometry.attr("draw:text-path") != Some("true") {
        return None;
    }
    let name = match kind.strip_prefix("fontwork-").unwrap_or("") {
        "wave" => "textWave1",
        "inflate" => "textInflate",
        "stop" => "textStop",
        "curve-up" => "textCurveUp",
        "curve-down" => "textCurveDown",
        "triangle-up" => "textTriangle",
        "triangle-down" => "textTriangleInverted",
        "chevron-up" => "textChevron",
        "chevron-down" => "textChevronInverted",
        "slant-up" => "textSlantUp",
        "slant-down" => "textSlantDown",
        "fade-up" => "textFadeUp",
        "fade-down" => "textFadeDown",
        "fade-left" => "textFadeLeft",
        "fade-right" => "textFadeRight",
        "arch-up-curve" | "arch-up-pour" => "textArchUp",
        "arch-down-curve" | "arch-down-pour" => "textArchDown",
        "circle-curve" | "circle-pour" => "textCircle",
        _ => "textPlain",
    };
    Some(format!("<a:prstTxWarp prst=\"{name}\"><a:avLst/></a:prstTxWarp>"))
}

/// A text box's own settings: attributes for `bodyPr`, and what goes in it.
pub fn body(look: &Look) -> (String, String) {
    let sides = look.sides("fo:padding");
    let side = |i: usize| sides[i].and_then(emu).unwrap_or(0).clamp(0, 50_000_000);
    let mut out = String::new();
    out.push_str(vertical(look.get("loext:writing-mode").or_else(|| look.get("style:writing-mode"))));
    // A shape whose width follows its text doesn't wrap it.
    let grows = look.is("draw:auto-grow-width", "true");
    out.push_str(if look.is("fo:wrap-option", "no-wrap") || grows { "wrap=\"none\"" } else { "wrap=\"square\"" });
    _ = write!(out, " lIns=\"{}\" tIns=\"{}\" rIns=\"{}\" bIns=\"{}\"", side(1), side(0), side(3), side(2));
    if let Some(columns) = look.child("style:columns") {
        let count = columns.attr("fo:column-count").and_then(|v| v.parse::<u32>().ok()).unwrap_or(1).min(16);
        if count > 1 {
            let gap = columns.attr("fo:column-gap").and_then(emu).unwrap_or(0).clamp(0, 50_000_000);
            _ = write!(out, " numCol=\"{count}\" spcCol=\"{gap}\"");
        }
    }
    out.push_str(match look.get("draw:textarea-vertical-align") {
        Some("middle") => " anchor=\"ctr\"",
        Some("bottom") => " anchor=\"b\"",
        _ => " anchor=\"t\"",
    });
    let fit = match look.get("draw:fit-to-size") {
        Some("shrink-to-fit") => "<a:normAutofit/>",
        // Newer files say it here, and tell older programs not to stretch the text.
        _ if look.is("style:shrink-to-fit", "true") => "<a:normAutofit/>",
        _ if look.is("draw:auto-grow-height", "true") => "<a:spAutoFit/>",
        _ => "<a:noAutofit/>",
    };
    (out, fit.into())
}
