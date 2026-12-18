// Edits to a picture, as on main's image viewer: turns, flips, crops and
// marks (highlighter and pen strokes, lines, arrows and boxes). Each edit is
// replayed over the decoded pixels. Marks are drawn with the same rasterizer
// that draws PDF pages, into a buffer the size of the mark only.
use anyhow::{Result, ensure};
use hayro::vello_cpu::{
    self, Pixmap, RenderContext,
    color::{AlphaColor, Srgb},
    kurbo::{Affine, BezPath, Cap, Join, Point, Stroke},
};
use image::{ImageFormat, RgbaImage};

/// main's mark colors: yellow, red, blue, green and black.
pub const COLORS: [(u32, &str); 5] = [
    (0xffd60a, "Yellow"),
    (0xff3b30, "Red"),
    (0x0a84ff, "Blue"),
    (0x30d158, "Green"),
    (0x1c1c1e, "Black"),
];
/// Marks are this many screen pixels wide at the zoom they're drawn at.
pub const HIGHLIGHT_WIDTH: f32 = 18.;
pub const PEN_WIDTH: f32 = 3.;
const HIGHLIGHT_ALPHA: f32 = 0.38;
pub const JPEG_QUALITY: u8 = 92;

#[derive(Clone, Debug, PartialEq)]
pub enum ImageEdit {
    /// A quarter turn, clockwise when true.
    Rotate(bool),
    /// A mirror image, left to right when true.
    Flip(bool),
    /// Left, top, width and height in pixels.
    Crop([u32; 4]),
    Stroke {
        highlight: bool,
        color: u32,
        width: f32,
        points: Vec<[f32; 2]>,
    },
    Line {
        arrow: bool,
        color: u32,
        width: f32,
        from: [f32; 2],
        to: [f32; 2],
    },
    /// Left, top, right and bottom in pixels.
    Box {
        color: u32,
        width: f32,
        rect: [f32; 4],
    },
}

impl ImageEdit {
    /// Turns, flips and crops move the picture's words, so its text must be
    /// read again. Marks leave them where they were.
    pub fn moves(&self) -> bool {
        matches!(self, Self::Rotate(_) | Self::Flip(_) | Self::Crop(_))
    }
    pub fn apply(&self, image: RgbaImage) -> Result<RgbaImage> {
        use image::imageops;
        Ok(match self {
            Self::Rotate(true) => imageops::rotate90(&image),
            Self::Rotate(false) => imageops::rotate270(&image),
            Self::Flip(true) => imageops::flip_horizontal(&image),
            Self::Flip(false) => imageops::flip_vertical(&image),
            Self::Crop([x, y, w, h]) => {
                ensure!(
                    *w > 0 && *h > 0 && x + w <= image.width() && y + h <= image.height(),
                    "Select a part of the picture to crop"
                );
                imageops::crop_imm(&image, *x, *y, *w, *h).to_image()
            }
            _ => {
                let mut image = image;
                self.draw(&mut image)?;
                image
            }
        })
    }
    fn path(&self) -> (BezPath, Option<BezPath>, f32) {
        let pt = |p: [f32; 2]| Point::new(p[0] as f64, p[1] as f64);
        let mut path = BezPath::new();
        match self {
            Self::Stroke { points, width, .. } => {
                if let Some(first) = points.first() {
                    path.move_to(pt(*first));
                    if points.len() == 1 {
                        path.line_to(pt([first[0] + 0.01, first[1]]));
                    }
                    // Through the midpoints, so the line is smooth rather
                    // than a polygon.
                    for i in 1..points.len().saturating_sub(1) {
                        let (a, b) = (points[i], points[i + 1]);
                        path.quad_to(pt(a), pt([(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.]));
                    }
                    if let Some(last) = points.last()
                        && points.len() > 1
                    {
                        path.line_to(pt(*last));
                    }
                }
                (path, None, *width)
            }
            Self::Line {
                arrow,
                width,
                from,
                to,
                ..
            } => {
                let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
                let angle = dy.atan2(dx);
                let length = dx.hypot(dy);
                // The head grows with the line's width but never outgrows a
                // short arrow. The shaft stops inside the head.
                let head = if *arrow {
                    (width * 4.5).min(length * 0.6)
                } else {
                    0.
                };
                let end = [
                    to[0] - angle.cos() * head * 0.7,
                    to[1] - angle.sin() * head * 0.7,
                ];
                path.move_to(pt(*from));
                path.line_to(pt(end));
                let tip = (head > 0.).then(|| {
                    let spread = std::f32::consts::PI / 7.;
                    let mut tip = BezPath::new();
                    tip.move_to(pt(*to));
                    tip.line_to(pt([
                        to[0] - (angle - spread).cos() * head,
                        to[1] - (angle - spread).sin() * head,
                    ]));
                    tip.line_to(pt([
                        to[0] - (angle + spread).cos() * head,
                        to[1] - (angle + spread).sin() * head,
                    ]));
                    tip.close_path();
                    tip
                });
                (path, tip, *width)
            }
            Self::Box { rect, width, .. } => {
                let [l, t, r, b] = *rect;
                path.move_to(pt([l, t]));
                path.line_to(pt([r, t]));
                path.line_to(pt([r, b]));
                path.line_to(pt([l, b]));
                path.close_path();
                (path, None, *width)
            }
            _ => (path, None, 0.),
        }
    }
    fn color(&self) -> (u32, f32) {
        match self {
            Self::Stroke {
                highlight, color, ..
            } => (*color, if *highlight { HIGHLIGHT_ALPHA } else { 1. }),
            Self::Line { color, .. } | Self::Box { color, .. } => (*color, 1.),
            _ => (0, 1.),
        }
    }
    // Draw a mark into a buffer just big enough for it, then lay that over
    // the picture.
    fn draw(&self, image: &mut RgbaImage) -> Result<()> {
        use hayro::kurbo::Shape;
        let (path, tip, width) = self.path();
        ensure!(width.is_finite() && width > 0., "Invalid mark");
        let mut area = path.bounding_box();
        if let Some(tip) = &tip {
            area = area.union(tip.bounding_box());
        }
        let pad = width as f64 + 2.;
        let x0 = (area.x0 - pad).floor().max(0.);
        let y0 = (area.y0 - pad).floor().max(0.);
        let x1 = (area.x1 + pad).ceil().min(image.width() as f64);
        let y1 = (area.y1 + pad).ceil().min(image.height() as f64);
        if !(x1 > x0 && y1 > y0) {
            return Ok(());
        }
        let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
        ensure!(
            w <= u16::MAX as u32 && h <= u16::MAX as u32,
            "This picture is too large to mark"
        );
        let (rgb, alpha) = self.color();
        let [r, g, b] = [16, 8, 0].map(|s| ((rgb >> s) & 0xff) as f32 / 255.);
        let mut ctx = RenderContext::new(w as u16, h as u16);
        ctx.set_transform(Affine::translate((-x0, -y0)));
        ctx.set_paint(AlphaColor::<Srgb>::new([r, g, b, alpha]));
        ctx.set_stroke(
            Stroke::new(width as f64)
                .with_caps(Cap::Round)
                .with_join(Join::Round),
        );
        ctx.stroke_path(&path);
        if let Some(tip) = &tip {
            ctx.fill_path(tip);
            ctx.set_stroke(Stroke::new(width as f64 / 2.).with_join(Join::Round));
            ctx.stroke_path(tip);
        }
        ctx.flush();
        let mut pixmap = Pixmap::new(w as u16, h as u16);
        ctx.render(&mut pixmap, &mut vello_cpu::Resources::new());
        let (ox, oy) = (x0 as u32, y0 as u32);
        let data = pixmap.data_as_u8_slice();
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let sa = data[i + 3] as f32 / 255.;
                if sa <= 0. {
                    continue;
                }
                let dst = image.get_pixel_mut(ox + x, oy + y);
                let da = dst.0[3] as f32 / 255.;
                let out_a = sa + da * (1. - sa);
                for c in 0..3 {
                    // Source is premultiplied; the picture is not.
                    let premul =
                        data[i + c] as f32 / 255. + dst.0[c] as f32 / 255. * da * (1. - sa);
                    dst.0[c] = ((premul / out_a.max(1e-6)) * 255.).round().clamp(0., 255.) as u8;
                }
                dst.0[3] = (out_a * 255.).round() as u8;
            }
        }
        Ok(())
    }
}

/// Encodes pixels as a file. JPEG has no transparency, so see-through parts
/// go on white rather than black.
pub fn encode(image: &RgbaImage, format: ImageFormat) -> Result<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    if format == ImageFormat::Jpeg {
        let mut flat = image::RgbImage::new(image.width(), image.height());
        for (src, dst) in image.pixels().zip(flat.pixels_mut()) {
            let a = src.0[3] as u32;
            for c in 0..3 {
                dst.0[c] = ((src.0[c] as u32 * a + 255 * (255 - a)) / 255) as u8;
            }
        }
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY)
            .encode_image(&flat)?;
    } else {
        image.write_to(&mut out, format)?;
    }
    Ok(out.into_inner())
}

/// Whether every pixel is opaque, so a copy can be a JPEG.
pub fn opaque(image: &RgbaImage) -> bool {
    image.pixels().all(|p| p.0[3] == 255)
}

/// The nearest 45° line through `from`, for Shift while drawing a line.
pub fn snap(from: [f32; 2], to: [f32; 2]) -> [f32; 2] {
    let step = std::f32::consts::FRAC_PI_4;
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    let angle = (dy.atan2(dx) / step).round() * step;
    let length = dx.hypot(dy);
    [
        from[0] + angle.cos() * length,
        from[1] + angle.sin() * length,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    fn white(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_pixel(w, h, image::Rgba([255, 255, 255, 255]))
    }
    #[test]
    fn marks_draw_where_they_are_put() -> Result<()> {
        let pen = ImageEdit::Line {
            arrow: true,
            color: 0xff0000,
            width: 4.,
            from: [10., 50.],
            to: [90., 50.],
        };
        let out = pen.apply(white(100, 100))?;
        assert!(out.get_pixel(40, 50).0[1] < 50);
        assert_eq!(out.get_pixel(40, 10).0, [255, 255, 255, 255]);
        // The arrow's head is wider than its shaft.
        assert!(out.get_pixel(85, 47).0[1] < 128);
        let marker = ImageEdit::Stroke {
            highlight: true,
            color: 0x0000ff,
            width: 10.,
            points: vec![[10., 10.], [50., 10.], [10., 10.]],
        };
        let out = marker.apply(white(60, 30))?;
        let p = out.get_pixel(30, 10).0;
        // See-through, and no darker where the stroke crosses itself.
        assert!(p[0] > 120 && p[0] < 200 && p[2] == 255, "{p:?}");
        let boxed = ImageEdit::Box {
            color: 0,
            width: 2.,
            rect: [10., 10., 30., 30.],
        };
        let out = boxed.apply(white(40, 40))?;
        assert!(out.get_pixel(10, 20).0[0] < 100 && out.get_pixel(20, 20).0[0] == 255);
        Ok(())
    }
    #[test]
    fn crops_turns_and_jpeg_on_white() -> Result<()> {
        let mut im = white(4, 2);
        im.put_pixel(3, 1, image::Rgba([0, 0, 0, 0]));
        let crop = ImageEdit::Crop([2, 0, 2, 2]).apply(im.clone())?;
        assert_eq!(crop.dimensions(), (2, 2));
        assert!(ImageEdit::Crop([3, 0, 2, 2]).apply(im.clone()).is_err());
        assert_eq!(
            ImageEdit::Rotate(true).apply(im.clone())?.dimensions(),
            (2, 4)
        );
        let jpeg = encode(&im, ImageFormat::Jpeg)?;
        let back = image::load_from_memory(&jpeg)?.into_rgb8();
        assert!(back.get_pixel(3, 1).0[0] > 200);
        assert!(!opaque(&im));
        let s = snap([0., 0.], [10., 1.]);
        assert!((s[1]).abs() < 1e-4 && (s[0] - 10.05).abs() < 0.01);
        Ok(())
    }
}
