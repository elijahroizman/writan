//! Shapes in three dimensions (`a:scene3d`, `a:sp3d`): bevels, depth, contours and turned shapes, drawn as flat
//! outlines, so the screen, thumbnails and PDFs get the same.
//!
//! How a surface is lit, and the bevels' profiles, were measured in a PDF PowerPoint made of the twelve bevels
//! (`bevels.ppt.pdf` in the fixtures of https://github.com/paged-media/paged), in its default light and material.
//! Its round bevel is a quarter of a circle, so its shades say how each slope is lit, and the shades of the others
//! say how they slope. The other lights and materials are only like Office's. The order the
//! cameras' angles turn in is the one LibreOffice found Office to use (`oox/source/drawingml/scene3dhelper.cxx`).

use office_core::drawing::look::camera;
use office_core::drawing::{Color, Rgb, Rgba};
use office_core::xml::{ns, Element};
use office_engine::display::{Item, Layer};

use super::draw::{through, Boxed};
use super::effects::{covering, layer, Drawn};
use super::fills::themed;
use super::outline::{self, Pt, Run, Seg};
use super::text::Paint;

/// How far a camera that sees `ANGLE` degrees is from the slide, in pixels at 96 to an inch: 159.76 mm over the tangent
/// of half the angle.
const FROM: f64 = 159.76 / 25.4 * 96.0;
const ANGLE: f64 = 45.0;
/// How long the depth of a shape is that an oblique camera sees.
const SLANT: f64 = 0.3;

/// How light a slope is beside a flat surface, for ones that lean (the sine of how steep they are, from 0 in steps of
/// 0.05) to the right, down, to the left and up, in the light PowerPoint has unless told otherwise, less its shine.
const LIT: [[f64; 20]; 4] = [
    [0.97, 0.97, 0.95, 0.93, 0.89, 0.88, 0.86, 0.84, 0.81, 0.76, 0.74, 0.71, 0.66, 0.60, 0.56, 0.51, 0.41, 0.33, 0.25, 0.19],
    [0.97, 0.97, 0.96, 0.93, 0.91, 0.92, 0.93, 0.93, 0.93, 0.91, 0.89, 0.87, 0.78, 0.66, 0.60, 0.57, 0.59, 0.74, 0.93, 1.07],
    [0.97, 0.98, 1.00, 1.01, 1.02, 1.04, 1.02, 1.02, 1.00, 0.97, 0.94, 0.93, 0.89, 0.85, 0.83, 0.80, 0.74, 0.68, 0.66, 0.63],
    [0.97, 0.97, 0.99, 0.99, 0.98, 1.00, 0.97, 0.97, 1.00, 1.00, 0.97, 1.00, 1.00, 1.00, 1.01, 1.00, 1.00, 0.99, 0.97, 0.93],
];

/// The shine's light: how far it is above the way out of the shape, in degrees, how bright it is, and how far off it
/// can be seen. The light stays with the shape, and only the camera goes around it.
const SHINE: [f64; 3] = [47.2, 0.48, 14.5];

/// How light the back of a shape is.
const BACK: f64 = 0.6;

/// The bevels, each as the sine of its slope in hundredths at 24 places from the shape's edge in: up to the flat top, or
/// down where it's less than 0. For one as high as it's wide.
const BEVELS: [(&str, [i8; 24]); 12] = [
    ("angle", [71; 24]),
    ("artDeco", [87, 80, 63, 52, 44, 28, 12, -62, 91, 90, 86, 82, 69, 62, 57, 50, 43, 38, 31, 23, 17, 11, 6, 0]),
    ("circle", [98, 94, 90, 85, 81, 77, 73, 69, 65, 60, 56, 52, 48, 44, 40, 35, 31, 27, 23, 19, 15, 10, 6, 2]),
    ("convex", [72, 62, 11, 17, 30, 34, 38, 46, 55, 57, 60, 63, 66, 75, 76, 78, 80, 83, 85, 88, 90, 92, 94, 95]),
    ("coolSlant", [95, 95, 94, 92, 92, 91, 89, 83, 69, 61, 49, 22, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
    ("cross", [73, 7, 2, 0, 0, 0, 0, 0, 0, 0, 5, 77, 86, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
    ("divot", [95, 95, 95, 90, 86, 79, 72, 65, 59, 54, 50, 27, 5, 0, 0, 0, 0, 0, 0, 0, 56, 59, 7, 3]),
    ("hardEdge", [95, 95, 95, 91, 23, 8, 0, 0, 0, 0, 0, 0, 0, -6, -88, -68, -59, -48, -32, -29, -23, -14, -7, 0]),
    ("relaxedInset", [95, 95, 93, 89, 85, 81, 75, 70, 64, 59, 56, 59, -76, -76, -76, -73, -68, -63, -59, -48, -38, -29, -15, -8]),
    ("riblet", [95, 92, 88, 84, 81, 78, 76, 75, 74, 71, 65, 60, 28, 21, 13, 7, 0, 0, 0, 0, 5, 73, 9, 1]),
    ("slope", [95, 95, 95, 95, 88, 60, 20, 12, 3, 0, 0, -1, -5, -20, -60, -88, -95, -95, -95, -95, -84, -63, -23, -8]),
    ("softRound", [95, 95, 90, 90, -78, -85, -85, -83, -80, -79, -76, -73, -61, -56, -54, -50, -34, -36, -30, -23, -16, -12, -6, 0]),
];

type V3 = [f64; 3];
type Bevel = (&'static [i8; 24], f64, f64);

#[derive(Clone, Debug, PartialEq)]
pub struct Solid {
    /// How it's turned: `[row][column]`, with y down and z out of the slide.
    turned: [V3; 3],
    /// How far away it's seen from, or from so far that nothing looks smaller further away.
    from: Option<f64>,
    /// Where an oblique camera sees what's behind, for each pixel it's behind.
    slant: Pt,
    depth: f64,
    /// How far it's in front of the slide.
    ahead: f64,
    side: Option<Rgba>,
    contour: Option<(Rgba, f64)>,
    /// The profile, width and height of its edge's, and of its back's.
    bevel: Option<Bevel>,
    bottom: Option<Bevel>,
    /// How far the light is turned from the top, in radians, and how much it makes of slopes.
    light: (f64, f64),
    /// How bright highlights are, how dark the shades, and how solid the material is.
    finish: [f64; 3],
    /// -1 across or down for a shape that's flipped. What it draws is flipped after, and the camera and the light aren't.
    flip: Pt,
}

impl Solid {
    /// Reads a shape's scene and 3-D look. `None` for one that's flat. `with` is the color a theme's is used with.
    pub fn parse(paint: &Paint, scene: Option<&Element>, look: Option<&Element>, with: Option<&Color>) -> Option<Solid> {
        let number =
            |e: &Element, k: &str, unit: f64| e.attr(k).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite()).map(|v| v / unit);
        let px = |e: Option<&Element>, k: &str| e.and_then(|e| number(e, k, 9525.0)).unwrap_or(0.0).clamp(-1e4, 1e4);
        let from = scene.and_then(|s| s.child(ns::A, "camera"));
        let name = from.and_then(|c| c.attr("prst")).unwrap_or("orthographicFront");
        let preset = camera(name);
        let angles = |e: &Element| ["lat", "lon", "rev"].map(|k| number(e, k, 60_000.0).unwrap_or(0.0));
        let angles = from.and_then(|c| c.child(ns::A, "rot")).map_or(preset, angles).map(|a| a.rem_euclid(360.0));
        let lens = from.and_then(|c| number(c, "fov", 60_000.0)).unwrap_or(ANGLE).clamp(0.5, 179.5);
        let far = name.contains("erspective") && !(name == "perspectiveFront" && lens < 1.0);
        let slant = if name.contains("blique") {
            let to = |a: &str, b: &str| {
                if name.contains(a) {
                    -1.0
                } else if name.contains(b) {
                    1.0
                } else {
                    0.0
                }
            };
            let (x, y): (f64, f64) = (to("Left", "Right"), to("Top", "Bottom"));
            let long = x.hypot(y).max(1.0);
            [x / long * SLANT, y / long * SLANT]
        } else {
            [0.0; 2]
        };
        let bevel = |name: &str| {
            let b = look?.child(ns::A, name)?;
            let kind = b.attr("prst").unwrap_or("circle");
            let size = |k: &str| number(b, k, 9525.0).unwrap_or(8.0).clamp(0.0, 1e4);
            let profile = &BEVELS.iter().find(|(name, _)| *name == kind)?.1;
            Some((profile, size("w"), size("h"))).filter(|b| b.1 > 0.0 && b.2 > 0.0)
        };
        let color = |name: &str| {
            let color = look?.child(ns::A, name).and_then(Color::in_drawingml)?;
            Some(paint.color(&themed(color, with)))
        };
        let rig = scene.and_then(|s| s.child(ns::A, "lightRig"));
        // Clockwise from the top.
        let toward = match rig.and_then(|r| r.attr("dir")).unwrap_or("t") {
            "tr" => 45.0,
            "r" => 90.0,
            "br" => 135.0,
            "b" => 180.0,
            "bl" => 225.0,
            "l" => 270.0,
            "tl" => 315.0,
            _ => 0.0,
        };
        let more = rig.and_then(|r| r.child(ns::A, "rot")).and_then(|r| number(r, "rev", 60_000.0)).unwrap_or(0.0);
        let strength = match rig.and_then(|r| r.attr("rig")).unwrap_or("threePt") {
            "flat" => 0.4,
            "soft" | "legacyNormal1" | "legacyNormal2" | "legacyNormal3" | "legacyNormal4" => 0.7,
            "balanced" | "morning" | "sunrise" | "sunset" | "glow" | "freezing" => 0.85,
            "harsh" | "contrasting" | "chilly" | "legacyHarsh1" | "legacyHarsh2" | "legacyHarsh3" | "legacyHarsh4" => 1.25,
            _ => 1.0,
        };
        let finish = match look.and_then(|l| l.attr("prstMaterial")).unwrap_or("warmMatte") {
            "matte" | "legacyMatte" => [0.5, 1.0, 1.0],
            "plastic" | "legacyPlastic" => [1.6, 1.0, 1.0],
            "metal" | "legacyMetal" => [1.8, 1.25, 1.0],
            "softmetal" => [1.4, 1.1, 1.0],
            "dkEdge" => [1.0, 1.5, 1.0],
            "softEdge" => [0.8, 0.7, 1.0],
            "flat" => [0.3, 0.6, 1.0],
            "powder" => [0.6, 0.8, 1.0],
            "translucentPowder" => [0.6, 0.8, 0.7],
            "clear" => [1.4, 0.8, 0.5],
            _ => [1.0; 3],
        };
        let contour = color("contourClr").unwrap_or(Rgba { rgb: Rgb::BLACK, alpha: 1.0 });
        let solid = Solid {
            turned: turning(angles),
            from: far.then(|| FROM / (lens / 2.0).to_radians().tan()),
            slant,
            depth: px(look, "extrusionH").max(0.0),
            ahead: px(look, "z"),
            side: color("extrusionClr"),
            contour: Some((contour, px(look, "contourW"))).filter(|c| c.1 > 0.0),
            bevel: bevel("bevelT"),
            bottom: bevel("bevelB"),
            light: ((toward + more).to_radians(), strength),
            finish,
            flip: [1.0; 2],
        };
        let still = angles == [0.0; 3];
        let flat = still && solid.bevel.is_none() && solid.contour.is_none() && finish[2] == 1.0;
        // From straight ahead, depth shows only with perspective or at a slant.
        let level = (solid.depth == 0.0 && solid.ahead == 0.0 && solid.bottom.is_none()) || (solid.from.is_none() && slant == [0.0; 2]);
        (!(flat && level)).then_some(solid)
    }

    /// How light a surface of the shape is that faces this way, beside a flat one seen from straight ahead.
    fn lit(&self, normal: V3) -> f64 {
        let normal = self.flipped(normal);
        let lean = normal[0].hypot(normal[1]);
        let at = if normal[2] <= 0.0 { 19.0 } else { (lean * 20.0).min(19.0) };
        let (i, part) = (at.floor() as usize, at.fract());
        let [right, down, left, up] = LIT.map(|l| l[i] + (l[(i + 1).min(19)] - l[i]) * part);
        // Between the four ways that were measured, a smooth curve through them.
        let way = normal[1].atan2(normal[0]) - self.light.0;
        let mean = (right + down + left + up) / 4.0;
        let light =
            mean + (right - left) / 2.0 * way.cos() + (down - up) / 2.0 * way.sin() + (right + left - down - up) / 4.0 * (2.0 * way).cos();
        // It shines where it faces halfway between the light and the eye.
        let [above, bright, wide] = SHINE;
        let (sin, cos) = above.to_radians().sin_cos();
        let eye = self.turned[2];
        let half = [sin * self.light.0.sin() + eye[0], -sin * self.light.0.cos() + eye[1], cos + eye[2]];
        let long = half.iter().map(|v| v * v).sum::<f64>().sqrt().max(1e-9);
        let off = (half.iter().zip(normal).map(|(h, n)| h * n).sum::<f64>() / long).clamp(-1.0, 1.0).acos().to_degrees();
        let shine = bright * (-(off / wide).powi(2)).exp() * self.finish[0];
        let shade = (light - 1.0) * if light < 1.0 { self.finish[1] } else { 1.0 };
        (1.0 + (shade + shine) * self.light.1).max(0.0)
    }

    fn flipped(&self, [x, y, z]: V3) -> V3 {
        [x * self.flip[0], y * self.flip[1], z]
    }

    fn turn(&self, v: V3) -> V3 {
        self.turned.map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2])
    }

    /// Where a point of the shape, `z` in front of its face, shows in its box, and how near it is.
    fn seen(&self, b: &Boxed, p: Pt, z: f64) -> (Pt, f64) {
        let (cx, cy) = (b.w / 2.0, b.h / 2.0);
        let [x, y, near] = self.turn(self.flipped([p[0] - cx, p[1] - cy, z + self.ahead]));
        let k = self.from.map_or(1.0, |from| from / (from - near).max(from * 0.05));
        let [x, y] = [x * k - near * self.slant[0], y * k - near * self.slant[1]];
        ([cx + x * self.flip[0], cy + y * self.flip[1]], near)
    }

    /// Whether a surface that faces this way shows, from a point on it, `at` across and down from the middle and `z` in front.
    fn shows(&self, normal: V3, at: Pt, z: f64) -> bool {
        let n = self.turn(self.flipped(normal));
        match self.from {
            Some(from) => {
                let p = self.turn(self.flipped([at[0], at[1], z + self.ahead]));
                n[2] * (from - p[2]) - n[0] * p[0] - n[1] * p[1] > 1e-6
            }
            None => n[2] + n[0] * self.slant[0] + n[1] * self.slant[1] > 1e-6,
        }
    }

    /// The face, `z` in front of where the shape's edge is, as a matrix lays it: exact but for perspective, where it's right around the middle.
    fn matrix(&self, b: &Boxed, z: f64) -> [f64; 6] {
        let (cx, cy) = (b.w / 2.0, b.h / 2.0);
        let at = |x: f64, y: f64| self.seen(b, [x, y], z).0;
        let (dx, dy) = ((b.w / 2.0).max(1.0), (b.h / 2.0).max(1.0));
        let (l, rr, t, bb) = (at(cx - dx, cy), at(cx + dx, cy), at(cx, cy - dy), at(cx, cy + dy));
        let (x, y) = ([0, 1].map(|i| (rr[i] - l[i]) / 2.0 / dx), [0, 1].map(|i| (bb[i] - t[i]) / 2.0 / dy));
        let middle = at(cx, cy);
        let m = [x[0], x[1], y[0], y[1], middle[0] - x[0] * cx - y[0] * cy, middle[1] - x[1] * cx - y[1] * cy];
        m.map(|v| (v * 1e4).round() / 1e4 + 0.0)
    }

    /// An outline as it shows, `z` in front of the face.
    fn outline(&self, b: &Boxed, runs: &[Run], z: f64) -> String {
        let at = |p: Pt| self.seen(b, p, z).0;
        let segs = |run: &Run| match self.from {
            // A curve isn't one of the same kind in perspective, but its points are where they should be.
            Some(_) => flat(run, 12).into_iter().skip(1).map(|p| Seg::Line(at(p))).collect(),
            None => run
                .segs
                .iter()
                .map(|s| match *s {
                    Seg::Line(p) => Seg::Line(at(p)),
                    Seg::Cubic(p, q, e) => Seg::Cubic(at(p), at(q), at(e)),
                })
                .collect(),
        };
        let runs: Vec<Run> = runs.iter().map(|run| Run { start: at(run.start), segs: segs(run), closed: run.closed }).collect();
        outline::write(&runs, 0.0, 0.0)
    }

    /// What a frame draws, in three dimensions. `fill` is about the color it's filled with.
    pub fn draw(&self, drawn: Drawn, fill: Option<Rgba>, b: &Boxed, size: &dyn Fn(u32) -> f64) -> Drawn {
        let flip = [b.flip_h, b.flip_v].map(|f| if f { -1.0 } else { 1.0 });
        Solid { flip, ..self.clone() }.drawn(drawn, fill, b, size)
    }

    fn drawn(&self, drawn: Drawn, fill: Option<Rgba>, b: &Boxed, size: &dyn Fn(u32) -> f64) -> Drawn {
        let Drawn { shape, text, filled, builds } = drawn;
        let covered = if filled { covering(&shape) } else { String::new() };
        let runs = outline::parse(&covered);
        let rough = simpler(&runs);
        let facing = self.turn([0.0, 0.0, 1.0]);
        let behind = facing[2] <= 0.0;
        let turned = self.turned != turning([0.0; 3]) || self.from.is_some();
        let base = fill.unwrap_or(Rgba { rgb: Rgb(128, 128, 128), alpha: 1.0 });
        let mut out = Vec::new();
        // How near each side is, its corners and how light it is.
        let mut sides: Vec<(f64, [Pt; 4], i32)> = Vec::new();
        if self.depth > 0.0 {
            for (p, q, out, _) in corners(&rough) {
                let light = self.lit([out[0], out[1], 0.0]);
                let seen = [(p, 0.0), (q, 0.0), (q, -self.depth), (p, -self.depth)].map(|(p, z)| self.seen(b, p, z));
                let middle = [(p[0] + q[0] - b.w) / 2.0, (p[1] + q[1] - b.h) / 2.0];
                if self.shows([out[0], out[1], 0.0], middle, -self.depth / 2.0) {
                    sides.push((seen.iter().map(|c| c.1).sum(), seen.map(|c| c.0), (light * 64.0).round() as i32));
                }
            }
            sides.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        if let Some((color, wide)) = self.contour.filter(|_| !runs.is_empty()) {
            // Around the face, along the far edge of each side, and down where two sides meet.
            let face = rough.iter().flat_map(|run| {
                let points: Vec<Pt> = flat(run, 1).into_iter().map(|p| self.seen(b, p, 0.0).0).collect();
                (0..points.len()).map(|i| (points[i], points[(i + 1) % points.len()])).collect::<Vec<_>>()
            });
            let sides = sides.iter().flat_map(|(_, [near, right, far, back], _)| [(*back, *far), (*near, *back), (*far, *right)]);
            out.push(plain(thick(face.chain(sides), wide), color.css()));
        }
        // The back's bevel goes on from the sides, away from the face.
        let under = self.bottom.filter(|_| turned || self.slant != [0.0; 2]).map(|bevel| Slopes::new(bevel, b, true, points(&rough)));
        let under = under.unwrap_or_default();
        let mut beyond = self.beveled(b, &rough, &under, |light| Some(shaded(base, light).css()), Place::Back);
        if !behind {
            out.append(&mut beyond);
        }
        // Sides beside each other in one shade are one outline.
        let color = self.side.unwrap_or(base);
        let mut shades: Vec<(i32, String)> = Vec::new();
        for (_, corners, shade) in sides {
            match shades.last_mut().filter(|s| s.0 == shade) {
                Some(s) => s.1 += &polygon(&corners),
                None => shades.push((shade, polygon(&corners))),
            }
        }
        out.extend(shades.into_iter().map(|(shade, d)| piece(d, shaded(color, shade as f64 / 64.0).css())));
        let mut words = text;
        if behind {
            // Its back, with nothing on it.
            words.clear();
            let back = match under.steep.len() {
                0 => self.outline(b, &runs, -self.depth),
                steps => self.top(b, &rough, under.across(), -self.depth - under.rise(steps)),
            };
            out.extend(beyond);
            out.push(plain(back, shaded(base, BACK).css()));
        } else {
            // One color can be lit as PowerPoint does it. Light and shade go over anything else.
            let color = fill
                .filter(|c| c.alpha >= 1.0 && !runs.is_empty())
                .filter(|c| shape.iter().all(|i| matches!(i, Item::Path { fill, .. } if fill.as_ref().is_none_or(|f| *f == c.css()))));
            let slopes = self.bevel.map(|bevel| Slopes::new(bevel, b, turned, points(&rough))).unwrap_or_default();
            let top = if color.is_some() && turned { slopes.rise(slopes.steep.len()) } else { 0.0 };
            let level = |items: Vec<Item>| match turned || self.slant != [0.0; 2] || self.ahead != 0.0 {
                true => layer(items, size, Layer { m: Some(self.matrix(b, top)), ..Default::default() }).into_iter().collect(),
                false => items,
            };
            let face = self.lit([0.0, 0.0, 1.0]);
            match color {
                Some(color) => {
                    let line = |item: Item| match item {
                        Item::Path { x, y, d, stroke: Some(stroke), sw, dash, ink, .. } => {
                            let runs = outline::parse(&outline::write(&outline::parse(&d), x, y));
                            Some(Item::Path {
                                x: 0.0,
                                y: 0.0,
                                d: self.outline(b, &runs, 0.0),
                                fill: None,
                                stroke: Some(stroke),
                                sw,
                                dash,
                                ink,
                            })
                        }
                        _ => None,
                    };
                    let wide = slopes.across();
                    let slopes = self.beveled(
                        b,
                        &rough,
                        &slopes,
                        |light| Some(shaded(color, light).css()),
                        if turned { Place::Raised } else { Place::Flat },
                    );
                    if turned && !slopes.is_empty() {
                        out.extend(slopes);
                        out.push(plain(self.top(b, &rough, wide, top), shaded(color, face).css()));
                    } else {
                        let d = self.outline(b, &runs, 0.0);
                        out.push(plain(d.clone(), shaded(color, face).css()));
                        out.extend((!slopes.is_empty()).then(|| through(d, b.w, b.h, slopes)));
                    }
                    out.extend(shape.into_iter().filter_map(line));
                }
                None => {
                    out.extend(level(shape));
                    if !runs.is_empty() {
                        let d = self.outline(b, &runs, 0.0);
                        out.extend(overlay(face).map(|c| plain(d.clone(), c)));
                        let slopes = self.beveled(b, &rough, &slopes, |light| overlay(light / face.max(0.05)), Place::Flat);
                        out.extend((!slopes.is_empty()).then(|| through(d, b.w, b.h, slopes)));
                    }
                }
            }
            words = level(words);
        }
        if self.finish[2] < 1.0 {
            let look = Layer { alpha: Some(self.finish[2]), ..Default::default() };
            out = layer(out, size, look).into_iter().collect();
        }
        Drawn { shape: out, text: words, filled, builds }
    }

    /// A bevel's slopes, each in the color `paint` gives for how light it is.
    fn beveled(&self, b: &Boxed, runs: &[Run], slopes: &Slopes, paint: impl Fn(f64) -> Option<String>, place: Place) -> Vec<Item> {
        if slopes.steep.is_empty() {
            return Vec::new();
        }
        // Outlines of the same shade are one, in 64 shades.
        let mut shades: Vec<(i32, String)> = Vec::new();
        let mut edges = corners(runs);
        let raised = place != Place::Flat;
        let back = place == Place::Back;
        let z = |i: usize| match place {
            Place::Flat => 0.0,
            Place::Raised => slopes.rise(i),
            Place::Back => -self.depth - slopes.rise(i),
        };
        if raised {
            let near = |p: Pt, q: Pt| self.seen(b, [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0], z(0)).1;
            edges.sort_by(|a, b| near(a.0, a.1).total_cmp(&near(b.0, b.1)));
        }
        // Seen from the front, the back's steps go away from the viewer.
        let steps = slopes.steep.len();
        let away = back && self.turned[2][2] > 0.0;
        for (p, q, out, [from, to]) in edges {
            for step in (0..steps).map(|i| if away { steps - 1 - i } else { i }) {
                let steep = slopes.steep[step];
                let long = steep.hypot(1.0);
                let normal = [out[0] * steep / long, out[1] * steep / long, if back { -1.0 } else { 1.0 } / long];
                if raised && !self.shows(normal, [(p[0] + q[0] - b.w) / 2.0, (p[1] + q[1] - b.h) / 2.0], z(step)) {
                    continue;
                }
                let inset = |p: Pt, way: Pt, i: usize| {
                    let by = slopes.wide * i as f64;
                    self.seen(b, [p[0] - way[0] * by, p[1] - way[1] * by], z(i)).0
                };
                let d = polygon(&[inset(p, from, step), inset(q, to, step), inset(q, to, step + 1), inset(p, from, step + 1)]);
                // The back's go from as light as the sides to as light as the back.
                let light = if back { self.lit(normal) * (1.0 + normal[2]) - BACK * normal[2] } else { self.lit(normal) };
                let shade = (light.min(3.0) * 64.0).round() as i32;
                // Raised, a nearer one is drawn over one further away.
                let same = if raised { shades.last_mut().filter(|s| s.0 == shade) } else { shades.iter_mut().find(|s| s.0 == shade) };
                match same {
                    Some(s) => s.1 += &d,
                    None => shades.push((shade, d)),
                }
            }
        }
        let light = |(shade, d): (i32, String)| Some((d, paint(shade as f64 / 64.0)?));
        // Black or white that's partly clear would be there twice.
        shades.into_iter().filter_map(light).map(|(d, c)| if c.starts_with('#') { piece(d, c) } else { plain(d, c) }).collect()
    }

    /// The flat top inside a bevel this `wide`, `z` over the shape's edge.
    fn top(&self, b: &Boxed, runs: &[Run], wide: f64, z: f64) -> String {
        let inside = |run: &Run| {
            let around = std::slice::from_ref(run);
            let same = (outline::area(around) < 0.0) == (outline::area(runs) < 0.0);
            // On its own, a hole's outline would be taken for a shape's.
            let by = if same { wide } else { -wide };
            let points: Vec<Pt> = corners(around).into_iter().map(|(p, _, _, [way, _])| [p[0] - way[0] * by, p[1] - way[1] * by]).collect();
            polygon(&points.iter().map(|p| self.seen(b, *p, z).0).collect::<Vec<_>>())
        };
        runs.iter().filter(|run| flat(run, 1).len() > 2).map(inside).collect()
    }
}

/// Where a bevel's slopes are drawn: on a face seen from straight ahead, or as high as they are over the edge of the
/// face or the back, without the ones that face away.
#[derive(Copy, Clone, PartialEq)]
enum Place {
    Flat,
    Raised,
    Back,
}

/// A bevel's profile on a shape: how steep each step from the edge in is, and how wide a step is.
#[derive(Default)]
struct Slopes {
    steep: Vec<f64>,
    wide: f64,
}

impl Slopes {
    /// `raised` has fewer steps, as each is an outline of its own then, and so does a shape with many `points`.
    fn new((profile, wide, high): (&[i8; 24], f64, f64), b: &Boxed, raised: bool, points: usize) -> Slopes {
        // Not past the middle of the shape, and two steps for each pixel at most.
        let wide = wide.min(b.w.min(b.h) / 2.0).max(0.01);
        let steps = ((wide * 2.0).ceil() as usize).clamp(1, if raised { 12 } else { 48 }.min(8000 / points.max(1)).max(2));
        let steep = |step: usize| {
            // Between the places that were measured, for the ones there are more steps than.
            let at = ((step as f64 + 0.5) * 24.0 / steps as f64 - 0.5).clamp(0.0, 23.0);
            let (a, b) = (profile[at as usize] as f64, profile[(at as usize + 1).min(23)] as f64);
            let sine = if steps > 24 && (a - b).abs() < 30.0 { a + (b - a) * at.fract() } else { profile[(step * 24 + 12) / steps] as f64 }
                / 100.0;
            sine / (1.0 - sine * sine).max(0.01).sqrt() * high / wide
        };
        Slopes { steep: (0..steps).map(steep).collect(), wide: wide / steps as f64 }
    }

    /// How high it is over the edge after this many steps.
    fn rise(&self, steps: usize) -> f64 {
        self.steep[..steps].iter().sum::<f64>() * self.wide
    }

    fn across(&self) -> f64 {
        self.steep.len() as f64 * self.wide
    }
}

/// How the angles about the x, y and z axes turn a shape: about y first, then x, then z.
fn turning([x, y, z]: V3) -> [V3; 3] {
    let [(sx, cx), (sy, cy), (sz, cz)] = [x, y, z].map(|a| a.to_radians().sin_cos());
    let about_x = [[1.0, 0.0, 0.0], [0.0, cx, sx], [0.0, -sx, cx]];
    let about_y = [[cy, 0.0, -sy], [0.0, 1.0, 0.0], [sy, 0.0, cy]];
    let about_z = [[cz, sz, 0.0], [-sz, cz, 0.0], [0.0, 0.0, 1.0]];
    let times = |a: [V3; 3], b: [V3; 3]| a.map(|row| [0, 1, 2].map(|j| row[0] * b[0][j] + row[1] * b[1][j] + row[2] * b[2][j]));
    times(about_z, times(about_x, about_y))
}

/// How much lighter than its color PowerPoint shows a flat surface.
const FLAT: f64 = 1.07;

/// Black or white over what's there, to make it this light.
fn overlay(light: f64) -> Option<String> {
    let (rgb, alpha) = if light < 1.0 { (Rgb::BLACK, 1.0 - light) } else { (Rgb::WHITE, ((light - 1.0) * 0.9).min(0.9)) };
    (alpha > 0.01).then(|| Rgba { rgb, alpha }.css())
}

/// A color as light as this: brighter, and a little whiter too.
fn shaded(c: Rgba, light: f64) -> Rgba {
    let light = light * FLAT;
    let white = ((light - FLAT) * 0.12).max(0.0);
    let to = |v: u8| (v as f64 * light + (255.0 - v as f64) * white).round().clamp(0.0, 255.0) as u8;
    let Rgb(red, green, blue) = c.rgb;
    Rgba { rgb: Rgb(to(red), to(green), to(blue)), alpha: c.alpha }
}

/// A piece of a surface, a little over the ones beside it: what's behind would show between edges that only meet.
fn piece(d: String, fill: String) -> Item {
    Item::Path { x: 0.0, y: 0.0, d, stroke: Some(fill.clone()), fill: Some(fill), sw: 0.75, dash: "solid", ink: false }
}

/// Lines `wide` pixels thick on each side, with round corners.
fn thick(lines: impl Iterator<Item = (Pt, Pt)>, wide: f64) -> String {
    let mut out = String::new();
    for (p, q) in lines {
        let around = (0..12).map(|i| (i as f64 * 30.0).to_radians().sin_cos()).map(|(s, c)| [p[0] + c * wide, p[1] + s * wide]);
        out += &polygon(&around.collect::<Vec<_>>());
        let long = outline::dist(p, q);
        if long > 1e-6 {
            let [x, y] = [-(q[1] - p[1]) / long * wide, (q[0] - p[0]) / long * wide];
            // The same way around as the corners, so where they meet isn't taken for a hole.
            out += &polygon(&[[p[0] - x, p[1] - y], [q[0] - x, q[1] - y], [q[0] + x, q[1] + y], [p[0] + x, p[1] + y]]);
        }
    }
    out
}

fn plain(d: String, fill: String) -> Item {
    Item::Path { x: 0.0, y: 0.0, d, fill: Some(fill), stroke: None, sw: 0.0, dash: "solid", ink: false }
}

fn polygon(points: &[Pt]) -> String {
    let segs = points[1..].iter().map(|p| Seg::Line(*p)).collect();
    outline::write(&[Run { start: points[0], segs, closed: true }], 0.0, 0.0)
}

/// A run's points, with each of its curves as this many short lines.
fn flat(run: &Run, pieces: usize) -> Vec<Pt> {
    let mut out = vec![run.start];
    for seg in &run.segs {
        let from = out[out.len() - 1];
        match seg {
            Seg::Line(p) => out.push(*p),
            curve => out.extend((1..=pieces).map(|i| curve.at(from, i as f64 / pieces as f64))),
        }
    }
    out.dedup_by(|a, b| outline::dist(*a, *b) < 0.01);
    if run.closed && out.len() > 1 && outline::dist(out[0], out[out.len() - 1]) < 0.01 {
        out.pop();
    }
    out
}

/// The most points a shape's sides and bevels are worked out for: more than any preset has.
const MOST: usize = 1000;

fn points(runs: &[Run]) -> usize {
    runs.iter().map(|r| r.segs.len() + 1).sum()
}

/// Outlines as straight lines, with no more than about [`MOST`] points: a file's own can have any number.
fn simpler(runs: &[Run]) -> Vec<Run> {
    let pieces = (MOST / points(runs).max(1)).clamp(1, 12);
    let flat: Vec<_> = runs.iter().map(|run| flat(run, pieces)).collect();
    let every = flat.iter().map(Vec::len).sum::<usize>().div_ceil(MOST).max(1);
    let line = |p: Vec<Pt>| {
        let mut p = p.into_iter().step_by(every);
        Some(Run { start: p.next()?, segs: p.map(Seg::Line).collect(), closed: true }).filter(|run| run.segs.len() > 1)
    };
    flat.into_iter().filter_map(line).collect()
}

/// The straight edges of filled outlines, each with the way out of the shape, by the way the outlines go around as a
/// whole: a hole goes around the other way. And how a corner at each end moves for each pixel the edges go in.
fn corners(runs: &[Run]) -> Vec<(Pt, Pt, Pt, [Pt; 2])> {
    let around = if outline::area(runs) < 0.0 { -1.0 } else { 1.0 };
    let mut found = Vec::new();
    for run in runs {
        let points = flat(run, 1);
        let n = points.len();
        if n < 3 {
            continue;
        }
        let out: Vec<Pt> = (0..n)
            .map(|i| {
                let (p, q) = (points[i], points[(i + 1) % n]);
                let long = outline::dist(p, q).max(1e-9);
                [(q[1] - p[1]) / long * around, -(q[0] - p[0]) / long * around]
            })
            .collect();
        let corner = |i: usize| {
            let (a, b) = (out[(i + n - 1) % n], out[i % n]);
            let k = 1.0 / (1.0 + a[0] * b[0] + a[1] * b[1]).max(0.25);
            [(a[0] + b[0]) * k, (a[1] + b[1]) * k]
        };
        found.extend((0..n).map(|i| (points[i], points[(i + 1) % n], out[i], [corner(i), corner(i + 1)])));
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(angles: V3) -> Solid {
        Solid {
            turned: turning(angles),
            from: None,
            slant: [0.0; 2],
            depth: 0.0,
            ahead: 0.0,
            side: None,
            contour: None,
            bevel: None,
            bottom: None,
            light: (0.0, 1.0),
            finish: [1.0; 3],
            flip: [1.0; 2],
        }
    }

    #[test]
    fn a_shape_leaning_back_is_as_light_as_in_powerpoint() {
        // `perspectiveRelaxed` over 4472C4, whose green goes from 123 to 181 in PowerPoint's PDF.
        let s = solid([309.6, 0.0, 0.0]);
        let light = s.lit([0.0, 0.0, 1.0]);
        assert!((light - 181.0 / 123.0).abs() < 0.05, "{light}");
        // From straight ahead it's as light as it was, and a round bevel shines where it leans up a little.
        let ahead = solid([0.0; 3]);
        assert!((ahead.lit([0.0, 0.0, 1.0]) - 1.0).abs() < 0.02);
        assert!((ahead.lit([0.0, -0.4, 0.917]) - 1.48).abs() < 0.03);
        assert!((ahead.lit([0.95, 0.0, 0.312]) - 0.19).abs() < 0.03);
        assert!(s.seen(&Boxed { w: 100.0, h: 100.0, ..Default::default() }, [50.0, 0.0], 0.0).1 < 0.0, "its top is further away");
    }

    #[test]
    fn a_flipped_shape_is_lit_from_above_and_leans_the_same_way() {
        let b = Boxed { w: 100.0, h: 100.0, ..Default::default() };
        let (plain, over) = (solid([309.6, 20.0, 0.0]), Solid { flip: [1.0, -1.0], ..solid([309.6, 20.0, 0.0]) });
        // The bottom of the one turned over is on top once it's drawn.
        assert_eq!(over.lit([0.0, 0.4, 0.917]), plain.lit([0.0, -0.4, 0.917]));
        let ([x, y], near) = plain.seen(&b, [30.0, 10.0], 5.0);
        let ([u, v], close) = over.seen(&b, [30.0, 90.0], 5.0);
        assert!((x - u).abs() < 1e-9 && (y - (100.0 - v)).abs() < 1e-9 && (near - close).abs() < 1e-9);
    }

    #[test]
    fn an_outline_with_very_many_points_is_drawn_with_few() {
        let circle = |n: usize| {
            let at = |i: usize| (i as f64 / n as f64 * std::f64::consts::TAU).sin_cos();
            (0..n)
                .map(|i| format!("{}{},{}", if i == 0 { "M" } else { "L" }, at(i).1 * 50.0 + 50.0, at(i).0 * 50.0 + 50.0))
                .collect::<String>()
                + "Z"
        };
        let s = Solid {
            depth: 20.0,
            bevel: Some((&BEVELS[2].1, 10.0, 10.0)),
            contour: Some((Rgba { rgb: Rgb::BLACK, alpha: 1.0 }, 2.0)),
            ..solid([35.0, 45.0, 0.0])
        };
        let size = |n: usize| {
            let shape = vec![plain(circle(n), "#4472c4".into())];
            let drawn = Drawn { shape, text: Vec::new(), filled: true, builds: false };
            let fill = Some(Rgba { rgb: Rgb(0x44, 0x72, 0xC4), alpha: 1.0 });
            let out = s.draw(drawn, fill, &Boxed { w: 100.0, h: 100.0, ..Default::default() }, &|_| 0.0);
            format!("{:?}", out.shape).len()
        };
        assert!(size(20_000) < 2_500_000, "{}", size(20_000));
    }

    #[test]
    fn a_backs_bevel_shows_from_behind_and_from_the_side() {
        let square = || Drawn {
            shape: vec![plain("M0,0L100,0L100,100L0,100Z".into(), "#4472c4".into())],
            text: Vec::new(),
            filled: true,
            builds: false,
        };
        let b = Boxed { w: 100.0, h: 100.0, ..Default::default() };
        let fill = Some(Rgba { rgb: Rgb(0x44, 0x72, 0xC4), alpha: 1.0 });
        let paths = |s: &Solid| {
            let of = |i: Item| if let Item::Path { d, .. } = i { d } else { panic!("{i:?}") };
            s.draw(square(), fill, &b, &|_| 0.0).shape.into_iter().map(of).collect::<Vec<_>>()
        };
        let with = |angles: V3| Solid { depth: 10.0, bottom: Some((&BEVELS[0].1, 20.0, 20.0)), ..solid(angles) };
        let plain = |angles: V3| Solid { bottom: None, ..with(angles) };
        assert_eq!(paths(&with([0.0; 3])), paths(&plain([0.0; 3])), "it doesn't from straight ahead");
        // From behind there's a slope on each side, and a smaller flat back.
        let behind = paths(&with([0.0, 180.0, 0.0]));
        let across = |d: &str| outline::bounds(&outline::parse(d)).map(|b| (b[2] - b[0]).round());
        assert_eq!(across(behind.last().unwrap()), Some(60.0));
        assert_eq!(across(paths(&plain([0.0, 180.0, 0.0])).last().unwrap()), Some(100.0));
        // A slope of 45 degrees comes into sight once the shape is turned further than that.
        assert_eq!(paths(&with([0.0, 40.0, 0.0])).len(), paths(&plain([0.0, 40.0, 0.0])).len());
        assert!(paths(&with([0.0, 60.0, 0.0])).len() > paths(&plain([0.0, 60.0, 0.0])).len());
    }

    #[test]
    fn edges_know_which_side_is_out() {
        // A square with a square hole.
        let runs = outline::parse("M0,0L10,0L10,10L0,10ZM3,3L3,7L7,7L7,3Z");
        let out = |p: Pt| corners(&runs).into_iter().find(|e| e.0 == p).unwrap().2;
        assert_eq!(out([0.0, 0.0]), [0.0, -1.0]);
        assert_eq!(out([10.0, 0.0]), [1.0, 0.0]);
        assert_eq!(out([3.0, 3.0]), [1.0, 0.0], "a hole's sides face into it");
    }
}
