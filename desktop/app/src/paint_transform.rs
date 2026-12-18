// GPUI paints quads, paths, text and images without a transform. A display
// group that is turned or flipped is painted here through an affine map from
// its own coordinates to the window, as main's CSS `rotate() scale()` does:
// shapes, lines and outlines turn as paths, glyphs turn with GPUI's sprite
// transformation (writan-gpui's `paint_glyph_transformed`), and a turned or
// flipped picture is drawn once into a raster of its own on the CPU and kept
// in a small cache. The slideshow paints whole slides through the same map to
// squeeze, turn and zoom them for transitions and effects.
use gpui::*;
use office_engine::display::Item;
use office_engine::style::PaintStyle;
use std::cell::RefCell;
use std::sync::Arc;

/// Maps `(x, y)` to `(a x + c y + e, b x + d y + f)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Affine {
    pub const IDENTITY: Affine = Affine {
        a: 1.,
        b: 0.,
        c: 0.,
        d: 1.,
        e: 0.,
        f: 0.,
    };
    pub fn translate(x: f64, y: f64) -> Affine {
        Affine {
            e: x,
            f: y,
            ..Self::IDENTITY
        }
    }
    pub fn scale(sx: f64, sy: f64) -> Affine {
        Affine {
            a: sx,
            d: sy,
            ..Self::IDENTITY
        }
    }
    pub fn rotate(deg: f64) -> Affine {
        let (s, c) = deg.to_radians().sin_cos();
        Affine {
            a: c,
            b: s,
            c: -s,
            d: c,
            ..Self::IDENTITY
        }
    }
    /// `self` first, then `outer`.
    pub fn then(self, o: Affine) -> Affine {
        Affine {
            a: o.a * self.a + o.c * self.b,
            b: o.b * self.a + o.d * self.b,
            c: o.a * self.c + o.c * self.d,
            d: o.b * self.c + o.d * self.d,
            e: o.a * self.e + o.c * self.f + o.e,
            f: o.b * self.e + o.d * self.f + o.f,
        }
    }
    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }
    fn det(&self) -> f64 {
        self.a * self.d - self.b * self.c
    }
    /// The size a unit length becomes, on average.
    fn unit(&self) -> f64 {
        self.det().abs().sqrt()
    }
    fn axis_aligned(&self) -> bool {
        self.b.abs() < 1e-9 && self.c.abs() < 1e-9
    }
    /// An even, upright scale: the plain painter draws it.
    fn plain(&self) -> bool {
        self.axis_aligned() && self.a > 0. && (self.a - self.d).abs() < 1e-9
    }
    /// Turns, then flips, a box `(x, y, w, h)` about its centre, as CSS
    /// `rotate(rot) scale(±1, ±1)` with the box's centre as origin.
    pub fn group(x: f64, y: f64, w: f64, h: f64, rot: f64, fh: bool, fv: bool) -> Affine {
        Affine::translate(-w / 2., -h / 2.)
            .then(Affine::scale(
                if fh { -1. } else { 1. },
                if fv { -1. } else { 1. },
            ))
            .then(Affine::rotate(rot))
            .then(Affine::translate(x + w / 2., y + h / 2.))
    }
}

fn color(hex: &str) -> Rgba {
    Rgba::try_from(hex).unwrap_or(rgb(0x23252a))
}

fn pt(m: &Affine, x: f64, y: f64) -> Point<Pixels> {
    let (a, b) = m.apply(x, y);
    point(px(a as f32), px(b as f32))
}

/// Paints a turned or flipped group from the plain painter.
pub fn paint_group(
    p: &mut crate::paint::Painter,
    group: &Item,
    styles: &[PaintStyle],
    doc: &office_core::model::Document,
) {
    let m = Affine::scale(p.scale, p.scale).then(Affine::translate(
        f32::from(p.origin.x) as f64,
        f32::from(p.origin.y) as f64,
    ));
    paint(p.window, p.cx, m, std::slice::from_ref(group), styles, doc)
}

/// Paints display items through `m`, from their coordinates to window pixels.
pub fn paint(
    window: &mut Window,
    cx: &mut App,
    m: Affine,
    items: &[Item],
    styles: &[PaintStyle],
    doc: &office_core::model::Document,
) {
    for item in items {
        let turned = matches!(item, Item::Group { rot, fh, fv, .. } if *rot != 0. || *fh || *fv);
        if m.plain() && !turned {
            // Upright and evenly scaled: the plain painter draws it, and sends
            // any turned group inside back here.
            crate::paint::Painter {
                window: &mut *window,
                cx: &mut *cx,
                origin: point(px(m.e as f32), px(m.f as f32)),
                scale: m.a,
            }
            .items(std::slice::from_ref(item), styles, doc);
            continue;
        }
        match item {
            Item::Group {
                x,
                y,
                w,
                h,
                rot,
                fh,
                fv,
                clip,
                items,
                ..
            } => {
                let inner = Affine::group(*x, *y, *w, *h, *rot, *fh, *fv).then(m);
                let mask = (*clip && inner.axis_aligned()).then(|| {
                    let (a, b) = inner.apply(0., 0.);
                    let (c, d) = inner.apply(*w, *h);
                    ContentMask {
                        bounds: Bounds::from_corners(
                            point(px(a.min(c) as f32), px(b.min(d) as f32)),
                            point(px(a.max(c) as f32), px(b.max(d) as f32)),
                        ),
                    }
                });
                window
                    .with_content_mask(mask, |window| paint(window, cx, inner, items, styles, doc))
            }
            Item::Rect {
                x,
                y,
                w,
                h,
                fill: Some(fill),
            } => {
                let mut path = PathBuilder::fill();
                path.move_to(pt(&m, *x, *y));
                path.line_to(pt(&m, x + w, *y));
                path.line_to(pt(&m, x + w, y + h));
                path.line_to(pt(&m, *x, y + h));
                path.close();
                if let Ok(path) = path.build() {
                    window.paint_path(path, color(fill));
                }
            }
            Item::Line {
                x1,
                y1,
                x2,
                y2,
                color: c,
                w,
                ..
            } => {
                let mut line = PathBuilder::stroke(px((w * m.unit()) as f32));
                line.move_to(pt(&m, *x1, *y1));
                line.line_to(pt(&m, *x2, *y2));
                if let Ok(path) = line.build() {
                    window.paint_path(path, color(c));
                }
            }
            Item::Path {
                x,
                y,
                d,
                fill,
                stroke,
                sw,
                ..
            } => {
                use svgtypes::{SimplePathSegment::*, SimplifyingPathParser};
                let at = |a: f64, b: f64| pt(&m, x + a, y + b);
                for (c, width) in [(fill, None), (stroke, Some(*sw))] {
                    let Some(c) = c.as_deref().filter(|c| *c != "none") else {
                        continue;
                    };
                    let mut path = match width {
                        Some(n) => PathBuilder::stroke(px((n * m.unit()) as f32)),
                        None => PathBuilder::fill(),
                    };
                    for segment in SimplifyingPathParser::from(d.as_str()) {
                        match segment {
                            Ok(MoveTo { x, y }) => path.move_to(at(x, y)),
                            Ok(LineTo { x, y }) => path.line_to(at(x, y)),
                            Ok(Quadratic { x1, y1, x, y }) => path.curve_to(at(x, y), at(x1, y1)),
                            Ok(CurveTo {
                                x1,
                                y1,
                                x2,
                                y2,
                                x,
                                y,
                            }) => path.cubic_bezier_to(at(x, y), at(x1, y1), at(x2, y2)),
                            Ok(ClosePath) => path.close(),
                            Err(_) => break,
                        }
                    }
                    if let Ok(path) = path.build() {
                        window.paint_path(path, color(c));
                    }
                }
            }
            Item::Text {
                x,
                y,
                w,
                s,
                text,
                ws,
                rtl,
                ..
            } => {
                let Some(style) = styles.get(*s as usize) else {
                    continue;
                };
                text_run(window, &m, (*x, *y, *w, *ws, *rtl), text, style);
            }
            Item::Image {
                x,
                y,
                w,
                h,
                media,
                crop,
                ..
            } => image(
                window,
                cx,
                &m,
                (*x, *y, *w, *h),
                media,
                crop.unwrap_or_default(),
                doc,
            ),
            _ => {}
        }
    }
}

/// A run of text through `m`, glyph by glyph.
fn text_run(
    window: &mut Window,
    m: &Affine,
    (x, y, w, ws, rtl): (f64, f64, f64, f64, bool),
    text: &str,
    style: &PaintStyle,
) {
    let Some((spec, family)) = style.font.split_once("px ") else {
        return;
    };
    let size = spec
        .split_whitespace()
        .last()
        .and_then(|n| n.parse::<f64>().ok())
        .unwrap_or(14.);
    let font = crate::paint::face(family, spec.contains("bold"), spec.contains("italic"));
    let ink = color(&style.color);
    let quad = |window: &mut Window, (qx, qy, qw, qh): (f64, f64, f64, f64), c: Rgba| {
        let mut path = PathBuilder::fill();
        path.move_to(pt(m, qx, qy));
        path.line_to(pt(m, qx + qw, qy));
        path.line_to(pt(m, qx + qw, qy + qh));
        path.line_to(pt(m, qx, qy + qh));
        path.close();
        if let Ok(path) = path.build() {
            window.paint_path(path, c);
        }
    };
    if let Some(bg) = &style.background {
        quad(window, (x, y - size, w, size * 1.2), color(bg));
    }
    let k = m.unit().max(1e-6);
    let sf = window.scale_factor() as f64;
    let rs = [
        [(m.a / k) as f32, (m.c / k) as f32],
        [(m.b / k) as f32, (m.d / k) as f32],
    ];
    let hsla: Hsla = ink.into();
    let baseline = y - style.shift;
    let mut pen = if rtl { x + w } else { x };
    for chunk in text.split_inclusive(|c| ws != 0. && c == ' ') {
        let shown: SharedString = chunk.replace(['\n', '\r'], " ").into();
        let run = TextRun {
            len: shown.len(),
            font: font.clone(),
            color: hsla,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window
            .text_system()
            .shape_line(shown, px((size * k) as f32), &[run], None);
        let width = f32::from(line.width) as f64 / k;
        if rtl {
            pen -= width;
        }
        for run in &line.runs {
            for g in run.glyphs.iter() {
                let gx = pen + f32::from(g.position.x) as f64 / k;
                let (wx, wy) = m.apply(gx, baseline);
                let origin = point(px(wx as f32), px(wy as f32));
                if g.is_emoji {
                    let _ = window.paint_emoji(origin, run.font_id, g.id, px((size * k) as f32));
                    continue;
                }
                let (dx, dy) = ((wx * sf) as f32, (wy * sf) as f32);
                let t = TransformationMatrix {
                    rotation_scale: rs,
                    translation: [
                        dx - (rs[0][0] * dx + rs[0][1] * dy),
                        dy - (rs[1][0] * dx + rs[1][1] * dy),
                    ],
                };
                let _ = window.paint_glyph_transformed(
                    origin,
                    run.font_id,
                    g.id,
                    px((size * k) as f32),
                    hsla,
                    t,
                );
            }
        }
        if rtl {
            pen -= ws;
        } else {
            pen += width + ws;
        }
    }
    if let Some(deco) = &style.decoration {
        let unit = 1. / k;
        if deco.contains("underline") {
            quad(window, (x, y + 1., w, unit), ink);
        }
        if deco.contains("line-through") {
            quad(window, (x, y - size * 0.3, w, unit), ink);
        }
    }
}

/// The pictures drawn turned or flipped, by source, size and map, newest last.
struct Raster {
    key: (u64, [i64; 6], [i64; 4]),
    image: Arc<RenderImage>,
    bytes: usize,
}

/// At most this many bytes of turned pictures are kept.
const MAX_RASTER_BYTES: usize = 32 << 20;
/// The largest side a turned picture is drawn at, in device pixels.
const MAX_SIDE: f64 = 2048.;

thread_local! {
    static RASTERS: RefCell<Vec<Raster>> = const { RefCell::new(Vec::new()) };
}

/// Drops every turned picture kept, when the documents showing them close.
pub fn forget_rasters() {
    RASTERS.with(|r| r.borrow_mut().clear())
}

#[cfg(test)]
fn rasters_kept() -> (usize, usize) {
    RASTERS.with(|r| {
        let r = r.borrow();
        (r.len(), r.iter().map(|e| e.bytes).sum())
    })
}

fn keep(
    key: (u64, [i64; 6], [i64; 4]),
    make: impl FnOnce() -> Option<Arc<RenderImage>>,
) -> Option<Arc<RenderImage>> {
    RASTERS.with(|r| {
        let mut r = r.borrow_mut();
        if let Some(i) = r.iter().position(|e| e.key == key) {
            let e = r.remove(i);
            let image = e.image.clone();
            r.push(e);
            return Some(image);
        }
        let image = make()?;
        let size = image.size(0);
        let bytes = (size.width.0.max(0) as usize) * (size.height.0.max(0) as usize) * 4;
        r.push(Raster {
            key,
            image: image.clone(),
            bytes,
        });
        let mut total: usize = r.iter().map(|e| e.bytes).sum();
        while total > MAX_RASTER_BYTES && r.len() > 1 {
            total -= r.remove(0).bytes;
        }
        Some(image)
    })
}

/// Draws `src` (BGRA, `sw` × `sh`) cropped by `crop`, as its box `(0, 0, w, h)`
/// maps through `m` (box units to device pixels), into a raster that covers
/// where it lands. Answers the raster and its top-left corner.
fn turned_raster(
    src: &[u8],
    (sw, sh): (u32, u32),
    crop: [f64; 4],
    (w, h): (f64, f64),
    m: &Affine,
) -> Option<(image::RgbaImage, (f64, f64))> {
    let corners = [
        m.apply(0., 0.),
        m.apply(w, 0.),
        m.apply(w, h),
        m.apply(0., h),
    ];
    let (x0, y0) = corners
        .iter()
        .fold((f64::MAX, f64::MAX), |a, c| (a.0.min(c.0), a.1.min(c.1)));
    let (x1, y1) = corners
        .iter()
        .fold((f64::MIN, f64::MIN), |a, c| (a.0.max(c.0), a.1.max(c.1)));
    let (bw, bh) = (x1 - x0, y1 - y0);
    if !(bw >= 1. && bh >= 1.) {
        return None;
    }
    // Very large pictures draw at most MAX_SIDE across; the GPU scales them up.
    let shrink = (MAX_SIDE / bw.max(bh)).min(1.);
    let (ow, oh) = (
        (bw * shrink - 1e-6).ceil() as u32,
        (bh * shrink - 1e-6).ceil() as u32,
    );
    let det = m.det();
    if det.abs() < 1e-12 || sw == 0 || sh == 0 {
        return None;
    }
    // From a raster pixel back to the box, then to the source picture.
    let inv = |px: f64, py: f64| {
        let (x, y) = (px / shrink + x0 - m.e, py / shrink + y0 - m.f);
        ((m.d * x - m.c * y) / det, (-m.b * x + m.a * y) / det)
    };
    let [l, t, r, b] = crop;
    let (vw, vh) = ((1. - l - r).max(0.01), (1. - t - b).max(0.01));
    let mut out = image::RgbaImage::new(ow, oh);
    let sample = |x: f64, y: f64| -> [f64; 4] {
        let (x, y) = (x.clamp(0., sw as f64 - 1.), y.clamp(0., sh as f64 - 1.));
        let (ix, iy) = (x.floor() as u32, y.floor() as u32);
        let (fx, fy) = (x - ix as f64, y - iy as f64);
        let at = |cx: u32, cy: u32| {
            let i = ((cy.min(sh - 1) * sw + cx.min(sw - 1)) * 4) as usize;
            [
                src[i] as f64,
                src[i + 1] as f64,
                src[i + 2] as f64,
                src[i + 3] as f64,
            ]
        };
        let (p00, p10, p01, p11) = (
            at(ix, iy),
            at(ix + 1, iy),
            at(ix, iy + 1),
            at(ix + 1, iy + 1),
        );
        let mut c = [0.; 4];
        for k in 0..4 {
            c[k] = (p00[k] * (1. - fx) + p10[k] * fx) * (1. - fy)
                + (p01[k] * (1. - fx) + p11[k] * fx) * fy;
        }
        c
    };
    for (px_, py_, p) in out.enumerate_pixels_mut() {
        let (u, v) = inv(px_ as f64 + 0.5, py_ as f64 + 0.5);
        if u < 0. || v < 0. || u > w || v > h {
            continue;
        }
        let sx = (l + u / w * vw) * sw as f64 - 0.5;
        let sy = (t + v / h * vh) * sh as f64 - 0.5;
        let c = sample(sx, sy);
        // Still BGRA, as GPUI keeps pictures.
        *p = image::Rgba([c[0] as u8, c[1] as u8, c[2] as u8, c[3] as u8]);
    }
    Some((out, (x0, y0)))
}

#[allow(clippy::too_many_arguments)]
fn image(
    window: &mut Window,
    cx: &mut App,
    m: &Affine,
    (x, y, w, h): (f64, f64, f64, f64),
    media: &str,
    crop: [f64; 4],
    doc: &office_core::model::Document,
) {
    let Some(meta) = doc.media(media) else { return };
    let Ok(bytes) = doc.media_bytes(media) else {
        return;
    };
    let picture = match meta.content_type.as_str() {
        "image/x-emf" | "image/x-wmf" | "image/emf" | "image/wmf" => {
            let Ok(drawing) = office_images_wasm::convert_metafile_bytes(&bytes) else {
                return;
            };
            Image::from_bytes(ImageFormat::Svg, drawing.svg)
        }
        mime => {
            let Some(format) = ImageFormat::from_mime_type(mime) else {
                return;
            };
            Image::from_bytes(format, bytes.to_vec())
        }
    };
    let Some(data) = Arc::new(picture).use_render_image(window, cx) else {
        return;
    };
    let box_map = Affine::translate(x, y).then(*m);
    if m.axis_aligned() && m.a > 0. && m.d > 0. {
        // Squeezed or stretched, but upright: GPUI scales it.
        let (ax, ay) = box_map.apply(0., 0.);
        let (bx, by) = box_map.apply(w, h);
        let bounds = Bounds::from_corners(
            point(px(ax as f32), px(ay as f32)),
            point(px(bx as f32), px(by as f32)),
        );
        let [l, t, r, b] = crop;
        let (iw, ih) = (
            (bx - ax) / (1. - l - r).max(0.01),
            (by - ay) / (1. - t - b).max(0.01),
        );
        let full = Bounds::new(
            point(px((ax - l * iw) as f32), px((ay - t * ih) as f32)),
            size(px(iw as f32), px(ih as f32)),
        );
        let _ = window.paint_image(bounds, full, Default::default(), data, 0, false);
        return;
    }
    let sf = window.scale_factor() as f64;
    let device = box_map.then(Affine::scale(sf, sf));
    let size_px = data.size(0);
    let (sw, sh) = (
        size_px.width.0.max(0) as u32,
        size_px.height.0.max(0) as u32,
    );
    let q = |v: f64| (v * 64.).round() as i64;
    // Where the raster lands moves with the map; its shape does not.
    let shape = Affine {
        e: 0.,
        f: 0.,
        ..device
    };
    let id = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        data.id.hash(&mut h);
        h.finish()
    };
    let key = (
        id,
        [q(shape.a), q(shape.b), q(shape.c), q(shape.d), q(w), q(h)],
        crop.map(|c| (c * 1e4).round() as i64),
    );
    let raster = keep(key, || {
        let src = data.as_bytes(0)?;
        let (out, _) = turned_raster(src, (sw, sh), crop, (w, h), &shape)?;
        let frame = image::Frame::new(out);
        Some(Arc::new(RenderImage::new(vec![frame])))
    });
    let Some(raster) = raster else { return };
    // The raster's corner, wherever the map puts the picture now.
    let corners = [
        shape.apply(0., 0.),
        shape.apply(w, 0.),
        shape.apply(w, h),
        shape.apply(0., h),
    ];
    let (cx0, cy0) = corners
        .iter()
        .fold((f64::MAX, f64::MAX), |a, c| (a.0.min(c.0), a.1.min(c.1)));
    let (cx1, cy1) = corners
        .iter()
        .fold((f64::MIN, f64::MIN), |a, c| (a.0.max(c.0), a.1.max(c.1)));
    let (ox, oy) = (device.e + cx0, device.f + cy0);
    let bounds = Bounds::new(
        point(px((ox / sf) as f32), px((oy / sf) as f32)),
        size(px(((cx1 - cx0) / sf) as f32), px(((cy1 - cy0) / sf) as f32)),
    );
    let _ = window.paint_image(bounds, bounds, Default::default(), raster, 0, false);
}

/// SVG path data with every point mapped through `m`, as absolute moves, lines and curves.
pub fn map_path(d: &str, m: &Affine) -> String {
    use std::fmt::Write;
    use svgtypes::{SimplePathSegment::*, SimplifyingPathParser};
    let mut out = String::with_capacity(d.len());
    for segment in SimplifyingPathParser::from(d) {
        let _ = match segment {
            Ok(MoveTo { x, y }) => {
                let p = m.apply(x, y);
                write!(out, "M{} {}", p.0, p.1)
            }
            Ok(LineTo { x, y }) => {
                let p = m.apply(x, y);
                write!(out, "L{} {}", p.0, p.1)
            }
            Ok(Quadratic { x1, y1, x, y }) => {
                let (a, b) = (m.apply(x1, y1), m.apply(x, y));
                write!(out, "Q{} {} {} {}", a.0, a.1, b.0, b.1)
            }
            Ok(CurveTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            }) => {
                let (a, b, c) = (m.apply(x1, y1), m.apply(x2, y2), m.apply(x, y));
                write!(out, "C{} {} {} {} {} {}", a.0, a.1, b.0, b.1, c.0, c.1)
            }
            Ok(ClosePath) => write!(out, "Z"),
            Err(_) => break,
        };
    }
    out
}

/// Fills SVG path data mapped through `m` into window pixels.
pub fn fill_path(window: &mut Window, m: &Affine, d: &str, color: Rgba) {
    use svgtypes::{SimplePathSegment::*, SimplifyingPathParser};
    let at = |x: f64, y: f64| pt(m, x, y);
    let mut p = PathBuilder::fill();
    for segment in SimplifyingPathParser::from(d) {
        match segment {
            Ok(MoveTo { x, y }) => p.move_to(at(x, y)),
            Ok(LineTo { x, y }) => p.line_to(at(x, y)),
            Ok(Quadratic { x1, y1, x, y }) => p.curve_to(at(x, y), at(x1, y1)),
            Ok(CurveTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            }) => p.cubic_bezier_to(at(x, y), at(x1, y1), at(x2, y2)),
            Ok(ClosePath) => p.close(),
            Err(_) => break,
        }
    }
    if let Ok(p) = p.build() {
        window.paint_path(p, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[::core::prelude::v1::test]
    fn a_quarter_turn_maps_the_box_about_its_centre() {
        let m = Affine::group(100., 100., 200., 100., 90., false, false);
        // The 200 × 100 box turned about its centre (200, 150) spans 150..250 across.
        let (x, y) = m.apply(0., 0.);
        assert!(close(x, 250.) && close(y, 50.));
        let (x, y) = m.apply(200., 100.);
        assert!(close(x, 150.) && close(y, 250.));
        // The centre stays put.
        let (x, y) = m.apply(100., 50.);
        assert!(close(x, 200.) && close(y, 150.));
    }

    #[::core::prelude::v1::test]
    fn a_flip_mirrors_and_maps_compose() {
        let flip = Affine::group(0., 0., 10., 10., 0., true, false);
        let (x, _) = flip.apply(0., 5.);
        assert!(close(x, 10.));
        // Turned half way and flipped back vertically: the top edge is the top again.
        let inner = Affine::group(0., 0., 10., 10., 180., false, false);
        let outer = Affine::group(0., 0., 10., 10., 0., false, true);
        let both = inner.then(outer);
        let (_, y) = both.apply(3., 0.);
        assert!(close(y, 0.));
        assert!(
            Affine::scale(2., 2.)
                .then(Affine::translate(5., 5.))
                .plain()
        );
        assert!(!Affine::rotate(30.).plain());
    }

    #[::core::prelude::v1::test]
    fn a_turned_picture_lands_inside_its_turned_box_and_the_cache_has_a_limit() {
        // A 4 × 2 picture, red on the left half and blue on the right (BGRA).
        let mut src = Vec::new();
        for _y in 0..2 {
            for x in 0..4 {
                src.extend(if x < 2 {
                    [0, 0, 255, 255]
                } else {
                    [255, 0, 0, 255]
                });
            }
        }
        let m = Affine::group(0., 0., 40., 20., 90., false, false);
        let (out, (x0, y0)) = turned_raster(&src, (4, 2), [0.; 4], (40., 20.), &m).unwrap();
        // Turned a quarter: 20 across and 40 down, red on top.
        assert_eq!((out.width(), out.height()), (20, 40));
        assert!(close(x0, 10.) && close(y0, -10.));
        assert_eq!(out.get_pixel(10, 5).0, [0, 0, 255, 255]);
        assert_eq!(out.get_pixel(10, 35).0, [255, 0, 0, 255]);
        forget_rasters();
        for i in 0..40u64 {
            keep((i, [0; 6], [0; 4]), || {
                let frame = image::Frame::new(image::RgbaImage::new(1024, 1024));
                Some(Arc::new(RenderImage::new(vec![frame])))
            });
        }
        let (n, bytes) = rasters_kept();
        assert!(bytes <= MAX_RASTER_BYTES && n == MAX_RASTER_BYTES / (1024 * 1024 * 4));
        forget_rasters();
        assert_eq!(rasters_kept(), (0, 0));
    }
}
