// Cropping the selected picture on the slide, as main's CropOverlay does.
// `frame` is the part of the picture that shows and `image` the whole of it
// (larger when it is already cropped), both in slide pixels. Drag an edge or
// corner to crop, or the picture to move it inside the frame. Enter, Done or
// a click elsewhere keeps the crop; Escape or Cancel drops it. A turned or
// flipped picture can't be cropped here, as on main.
use super::*;
use anyhow::{Result, anyhow, ensure};
use office_engine::measure::Measurer;
use office_slides::view::{Boxed, SlidesView};

/// The smallest crop and the reach of a handle, in screen pixels.
const MIN: f64 = 12.;
const REACH: f64 = 10.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    fn right(&self) -> f64 {
        self.x + self.w
    }
    fn bottom(&self) -> f64 {
        self.y + self.h
    }
    fn contains(&self, (x, y): (f64, f64)) -> bool {
        x >= self.x && x <= self.right() && y >= self.y && y <= self.bottom()
    }
    fn same(&self, o: &Rect) -> bool {
        [self.x - o.x, self.y - o.y, self.w - o.w, self.h - o.h]
            .iter()
            .all(|d| d.abs() < 0.01)
    }
}

/// The sides a handle moves: -1 for left or top, 1 for right or bottom.
pub type Edge = (i8, i8);
const EDGES: [Edge; 8] = [
    (-1, -1),
    (0, -1),
    (1, -1),
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Grip {
    Edge(Edge),
    Move,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Drag {
    grip: Grip,
    from: (f64, f64),
    frame: Rect,
    image: Rect,
}

pub struct Crop {
    pub id: u32,
    pub frame: Rect,
    pub image: Rect,
    start: Rect,
    picture: std::sync::Arc<Image>,
    drag: Option<Drag>,
}

fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    v.max(lo).min(hi.max(lo))
}

/// Drags frame edges, staying on the picture and no smaller than `min`.
fn move_edges(f: Rect, i: Rect, (ex, ey): Edge, dx: f64, dy: f64, min: f64) -> Rect {
    let (mut left, mut top, mut right, mut bottom) = (f.x, f.y, f.right(), f.bottom());
    // A picture padded inside its frame (a negative crop) lets the frame stay where it is.
    let (min_x, min_y) = (i.x.min(left), i.y.min(top));
    let (max_x, max_y) = (i.right().max(right), i.bottom().max(bottom));
    if ex < 0 {
        left = clamp(left + dx, min_x, right - min)
    }
    if ex > 0 {
        right = clamp(right + dx, left + min, max_x)
    }
    if ey < 0 {
        top = clamp(top + dy, min_y, bottom - min)
    }
    if ey > 0 {
        bottom = clamp(bottom + dy, top + min, max_y)
    }
    Rect {
        x: left,
        y: top,
        w: right - left,
        h: bottom - top,
    }
}

/// Moves the picture behind the frame, keeping the frame covered.
fn move_image(f: Rect, i: Rect, dx: f64, dy: f64) -> Rect {
    let range = |start: f64, size: f64, picture: f64| {
        let a = start + size - picture;
        (start.min(a), start.max(a))
    };
    let (x0, x1) = range(f.x, f.w, i.w);
    let (y0, y1) = range(f.y, f.h, i.h);
    Rect {
        x: clamp(i.x + dx, x0, x1),
        y: clamp(i.y + dy, y0, y1),
        ..i
    }
}

fn handle(f: &Rect, (ex, ey): Edge) -> (f64, f64) {
    (
        f.x + f.w * (f64::from(ex) + 1.) / 2.,
        f.y + f.h * (f64::from(ey) + 1.) / 2.,
    )
}

/// Whether the one selected object is a picture main lets you crop.
pub fn croppable(v: &mut SlidesView, host: &mut dyn Measurer) -> bool {
    selected_picture(v, host).is_some()
}

fn selected_picture(
    v: &mut SlidesView,
    host: &mut dyn Measurer,
) -> Option<office_slides::view::Element> {
    let &[id] = v.selection().frames.as_slice() else {
        return None;
    };
    v.elements(host, v.selection().active)
        .into_iter()
        .find(|e| e.id == id.to_string())
        .filter(|e| {
            e.kind == "image"
                && e.media.is_some()
                && e.rotation == 0.
                && !e.flip_horizontal
                && !e.flip_vertical
        })
}

impl Crop {
    pub fn start(v: &mut SlidesView, host: &mut dyn Measurer) -> Result<Crop> {
        let e = selected_picture(v, host)
            .ok_or_else(|| anyhow!("Select a picture that isn't turned or flipped"))?;
        let media = e.media.clone().unwrap_or_default();
        let bytes = v
            .media(&media)
            .ok_or_else(|| anyhow!("The picture is missing"))?;
        let format = v
            .media_type(&media)
            .and_then(|t| ImageFormat::from_mime_type(&t))
            .or_else(|| {
                crate::slides::picture(&bytes).and_then(|p| ImageFormat::from_mime_type(p.0))
            })
            .ok_or_else(|| anyhow!("This picture can't be cropped"))?;
        ensure!(e.width > 0. && e.height > 0., "The picture has no size");
        let id = e.id.parse()?;
        let frame = Rect {
            x: e.x,
            y: e.y,
            w: e.width,
            h: e.height,
        };
        let [l, t, r, b] = e.crop.unwrap_or_default();
        let iw = frame.w / (1. - l - r).max(0.01);
        let ih = frame.h / (1. - t - b).max(0.01);
        let image = Rect {
            x: frame.x - l * iw,
            y: frame.y - t * ih,
            w: iw,
            h: ih,
        };
        Ok(Crop {
            id,
            frame,
            image,
            start: frame,
            picture: std::sync::Arc::new(Image::from_bytes(format, bytes.to_vec())),
            drag: None,
        })
    }

    /// The crop shares and the frame's new box, or `None` when nothing changed.
    pub fn result(&self) -> Option<([f64; 4], Boxed)> {
        let (f, i) = (self.frame, self.image);
        let shares = [
            (f.x - i.x) / i.w,
            (f.y - i.y) / i.h,
            (i.right() - f.right()) / i.w,
            (i.bottom() - f.bottom()) / i.h,
        ];
        let before = [
            (self.start.x - i.x) / i.w,
            (self.start.y - i.y) / i.h,
            (i.right() - self.start.right()) / i.w,
            (i.bottom() - self.start.bottom()) / i.h,
        ];
        if f.same(&self.start) && shares.iter().zip(before).all(|(a, b)| (a - b).abs() < 1e-4) {
            return None;
        }
        Some((
            shares,
            Boxed {
                x: f.x,
                y: f.y,
                w: f.w,
                h: f.h,
                rot: 0.,
                flip_h: false,
                flip_v: false,
            },
        ))
    }

    pub fn finish(&self, v: &mut SlidesView) {
        if let Some((shares, to)) = self.result() {
            v.crop_picture(self.id, shares, to)
        }
    }

    /// Reset shows the whole picture.
    pub fn reset(&mut self) {
        self.frame = self.image
    }

    /// A press at a slide point. Answers false when it is outside the crop,
    /// which keeps it.
    pub fn press(&mut self, at: (f64, f64), zoom: f64) -> bool {
        let reach = REACH / zoom;
        let grip = EDGES
            .into_iter()
            .find(|&e| {
                let (x, y) = handle(&self.frame, e);
                (x - at.0).abs() <= reach && (y - at.1).abs() <= reach
            })
            .map(Grip::Edge)
            .or_else(|| (self.frame.contains(at) || self.image.contains(at)).then_some(Grip::Move));
        self.drag = grip.map(|grip| Drag {
            grip,
            from: at,
            frame: self.frame,
            image: self.image,
        });
        self.drag.is_some()
    }

    pub fn drag(&mut self, at: (f64, f64), zoom: f64) {
        let Some(d) = self.drag else { return };
        let (dx, dy) = (at.0 - d.from.0, at.1 - d.from.1);
        match d.grip {
            Grip::Move => self.image = move_image(d.frame, d.image, dx, dy),
            Grip::Edge(e) => self.frame = move_edges(d.frame, d.image, e, dx, dy, MIN / zoom),
        }
    }

    pub fn release(&mut self) {
        self.drag = None
    }

    /// Draws the whole picture, dims what the crop cuts off, and the frame's handles.
    pub fn paint(&self, p: &mut crate::paint::Painter) {
        let (f, i) = (self.frame, self.image);
        p.image(self.picture.clone(), i.x, i.y, i.w, i.h, [0.; 4]);
        let dim = rgba(0x0000_0080);
        p.rect(i.x, i.y, i.w, (f.y - i.y).max(0.), dim);
        p.rect(i.x, f.bottom(), i.w, (i.bottom() - f.bottom()).max(0.), dim);
        p.rect(i.x, f.y, (f.x - i.x).max(0.), f.h, dim);
        p.rect(f.right(), f.y, (i.right() - f.right()).max(0.), f.h, dim);
        p.outline_color(f.x, f.y, f.w, f.h, rgb(0xffffff));
        let r = 5. / p.scale;
        for e in EDGES {
            let (x, y) = handle(&f, e);
            p.rect(x - r, y - r, 2. * r, 2. * r, rgb(0x316ada));
            p.rect(x - r * 0.6, y - r * 0.6, 1.2 * r, 1.2 * r, rgb(0xffffff));
        }
    }

    /// Whether Reset would change anything.
    pub fn can_reset(&self) -> bool {
        !self.frame.same(&self.image)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use office_engine::measure::FixedMeasurer;

    const R: fn(f64, f64, f64, f64) -> Rect = |x, y, w, h| Rect { x, y, w, h };

    #[::core::prelude::v1::test]
    fn edges_stay_on_the_picture_and_the_picture_covers_the_frame() {
        let frame = R(10., 10., 100., 50.);
        let image = R(0., 0., 200., 100.);
        // The left edge can't leave the picture or pass the right edge.
        assert_eq!(move_edges(frame, image, (-1, 0), -50., 0., 12.).x, 0.);
        assert_eq!(
            move_edges(frame, image, (-1, 0), 500., 0., 12.),
            R(98., 10., 12., 50.)
        );
        assert_eq!(
            move_edges(frame, image, (1, 1), 30., 10., 12.),
            R(10., 10., 130., 60.)
        );
        // The picture moves behind the frame and keeps covering it.
        assert_eq!(move_image(frame, image, 50., 50.), R(10., 10., 200., 100.));
        assert_eq!(
            move_image(frame, image, -500., -500.),
            R(-90., -40., 200., 100.)
        );
    }

    #[::core::prelude::v1::test]
    fn a_crop_saves_and_reopens() -> Result<()> {
        let mut v = SlidesView::blank();
        let host = &mut FixedMeasurer::default();
        let poster = {
            use image::ImageEncoder;
            let im = image::RgbImage::from_pixel(40, 20, image::Rgb([200, 10, 10]));
            let mut b = vec![];
            image::codecs::png::PngEncoder::new(&mut b).write_image(
                &im,
                40,
                20,
                image::ExtendedColorType::Rgb8,
            )?;
            b
        };
        let id = v.insert_image(poster, "image/png", 400., 200., "Red");
        v.select_frames(vec![id]);
        let mut c = Crop::start(&mut v, host)?;
        assert!(c.result().is_none());
        let start = c.frame;
        // Drag the right edge in by a quarter.
        assert!(c.press((start.right(), start.y + start.h / 2.), 1.));
        c.drag((start.right() - start.w / 4., start.y), 1.);
        c.release();
        let (shares, to) = c.result().expect("cropped");
        assert!((shares[2] - 0.25).abs() < 1e-6 && shares[0].abs() < 1e-6);
        assert!((to.w - start.w * 0.75).abs() < 1e-6);
        c.finish(&mut v);
        let mut deck = SlidesView::open(&v.save()?)?;
        deck.select_frames(vec![id]);
        let e = deck
            .elements(host, 0)
            .into_iter()
            .find(|e| e.id == id.to_string())
            .unwrap();
        let crop = e.crop.expect("crop saved");
        assert!((crop[2] - 0.25).abs() < 1e-3);
        // Cropping again starts from the whole picture, and Reset brings it all back.
        let mut again = Crop::start(&mut deck, host)?;
        assert!((again.image.w - start.w).abs() < 0.5);
        again.reset();
        assert!(!again.can_reset());
        // A press away from the picture keeps the crop.
        assert!(!again.press((-500., -500.), 1.));
        // A turned picture can't be cropped.
        let mut b = again.frame;
        b.x += 1.;
        let mut turned = deck;
        turned.set_box(
            host,
            id,
            Boxed {
                x: b.x,
                y: b.y,
                w: b.w,
                h: b.h,
                rot: 30.,
                flip_h: false,
                flip_v: false,
            },
        );
        assert!(!croppable(&mut turned, host));
        Ok(())
    }
}
