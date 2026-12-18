// Cropping the selected picture on the page, as main's CropOverlay does.
// `frame` is the part of the picture that shows and `image` the whole of it
// (larger when it is already cropped), both in page pixels. Drag an edge or
// corner to crop, or the picture to move it inside the frame. Enter, Done or
// a click elsewhere keeps the crop; Escape or Cancel drops it.
use crate::document::Tab;
use crate::paint::Painter;
use crate::theme::c as tc;
use gpui::{prelude::FluentBuilder, *};
use office_engine::measure::Measurer;

/// The smallest crop, in window pixels.
const MIN: f64 = 12.;
/// How far from a handle a press still takes it, in window pixels.
const REACH: f64 = 12.;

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
    fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x <= self.right() && y >= self.y && y <= self.bottom()
    }
    fn same(&self, o: &Rect) -> bool {
        [self.x - o.x, self.y - o.y, self.w - o.w, self.h - o.h]
            .iter()
            .all(|d| d.abs() < 0.5)
    }
}

/// The sides an edge or corner handle moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edge {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
}

const fn edge(left: bool, right: bool, top: bool, bottom: bool) -> Edge {
    Edge {
        left,
        right,
        top,
        bottom,
    }
}

/// Main's eight handles: corners, then the middle of each side.
pub const EDGES: [Edge; 8] = [
    edge(true, false, true, false),
    edge(false, true, true, false),
    edge(false, true, false, true),
    edge(true, false, false, true),
    edge(false, false, true, false),
    edge(false, true, false, false),
    edge(false, false, false, true),
    edge(true, false, false, false),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Grip {
    Edge(Edge),
    Move,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Drag {
    grip: Grip,
    x: f64,
    y: f64,
    frame: Rect,
    image: Rect,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Crop {
    /// The picture being cropped, so a crop never lands on another one.
    pub media: String,
    pub page: usize,
    pub frame: Rect,
    pub image: Rect,
    /// What it was cropped to before, in percent of each side.
    start: [f64; 4],
    /// EMUs per page pixel, across and down.
    scale: (f64, f64),
    drag: Option<Drag>,
}

/// Where a handle sits on the frame, in the same units as `f`.
fn handle_point(f: &Rect, e: Edge) -> (f64, f64) {
    let x = if e.left {
        f.x
    } else if e.right {
        f.right()
    } else {
        f.x + f.w / 2.
    };
    let y = if e.top {
        f.y
    } else if e.bottom {
        f.bottom()
    } else {
        f.y + f.h / 2.
    };
    (x, y)
}

/// Drag frame edges, staying on the picture and no smaller than `min`.
pub fn move_edges(f: Rect, i: Rect, e: Edge, dx: f64, dy: f64, min: f64) -> Rect {
    let (mut left, mut top, mut right, mut bottom) = (f.x, f.y, f.right(), f.bottom());
    // A picture padded inside its frame (negative crop) lets the frame stay where it is.
    let (min_x, min_y) = (i.x.min(left), i.y.min(top));
    let (max_x, max_y) = (i.right().max(right), i.bottom().max(bottom));
    if e.left {
        left = (left + dx).clamp(min_x, (right - min).max(min_x));
    }
    if e.right {
        right = (right + dx).clamp((left + min).min(max_x), max_x);
    }
    if e.top {
        top = (top + dy).clamp(min_y, (bottom - min).max(min_y));
    }
    if e.bottom {
        bottom = (bottom + dy).clamp((top + min).min(max_y), max_y);
    }
    Rect {
        x: left,
        y: top,
        w: right - left,
        h: bottom - top,
    }
}

/// Move the picture behind the frame, keeping the frame covered.
pub fn move_image(f: Rect, i: Rect, dx: f64, dy: f64) -> Rect {
    let range = |start: f64, size: f64, picture: f64| {
        let a = start + size - picture;
        (start.min(a), start.max(a))
    };
    let (x0, x1) = range(f.x, f.w, i.w);
    let (y0, y1) = range(f.y, f.h, i.h);
    Rect {
        x: (i.x + dx).clamp(x0, x1),
        y: (i.y + dy).clamp(y0, y1),
        ..i
    }
}

/// The crop `frame` makes of `image`, in percent of each side cut off.
pub fn percents(frame: Rect, image: Rect) -> [f64; 4] {
    let p = |n: f64| (n.clamp(0., 1.) * 100. * 100.).round() / 100.;
    [
        p((frame.x - image.x) / image.w),
        p((frame.y - image.y) / image.h),
        p((image.right() - frame.right()) / image.w),
        p((image.bottom() - frame.bottom()) / image.h),
    ]
}

impl Crop {
    /// The crop for the selected picture, when it can be cropped here.
    pub fn of(tab: &mut Tab, host: &mut dyn Measurer) -> Option<Crop> {
        let state = tab.doc.state();
        let picture = state.image?;
        if !picture.can_crop || picture.rotation_degrees != 0. {
            return None;
        }
        let (page, x, y, w, h) = tab.doc.overlay(host).image?;
        if w <= 0. || h <= 0. {
            return None;
        }
        let c = &picture.crop;
        let width = w / (1. - (c.left + c.right) / 100.).max(0.01);
        let height = h / (1. - (c.top + c.bottom) / 100.).max(0.01);
        Some(Crop {
            media: picture.media,
            page,
            frame: Rect { x, y, w, h },
            image: Rect {
                x: x - c.left / 100. * width,
                y: y - c.top / 100. * height,
                w: width,
                h: height,
            },
            start: [c.left, c.top, c.right, c.bottom],
            scale: (picture.width_emu as f64 / w, picture.height_emu as f64 / h),
            drag: None,
        })
    }

    /// The handle or picture under a point given in page pixels, with
    /// `zoom` window pixels to each.
    pub fn grip_at(&self, x: f64, y: f64, zoom: f64) -> Option<Grip> {
        let reach = REACH / zoom;
        for e in EDGES {
            let (hx, hy) = handle_point(&self.frame, e);
            // The middle handles are 22 pixels long, along their side.
            let along = (11. / zoom).max(reach);
            let (rx, ry) = match (e.left || e.right, e.top || e.bottom) {
                (true, true) => (reach, reach),
                (true, false) => (reach, along),
                _ => (along, reach),
            };
            if (x - hx).abs() <= rx && (y - hy).abs() <= ry {
                return Some(Grip::Edge(e));
            }
        }
        (self.frame.contains(x, y) || self.image.contains(x, y)).then_some(Grip::Move)
    }

    pub fn press(&mut self, grip: Grip, x: f64, y: f64) {
        self.drag = Some(Drag {
            grip,
            x,
            y,
            frame: self.frame,
            image: self.image,
        });
    }

    /// The pointer moved to a point in page pixels.
    pub fn drag_to(&mut self, x: f64, y: f64, zoom: f64) -> bool {
        let Some(d) = self.drag else { return false };
        let (dx, dy) = (x - d.x, y - d.y);
        match d.grip {
            Grip::Move => self.image = move_image(d.frame, d.image, dx, dy),
            Grip::Edge(e) => self.frame = move_edges(d.frame, d.image, e, dx, dy, MIN / zoom),
        }
        true
    }

    pub fn release(&mut self) {
        self.drag = None
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn reset(&mut self) {
        self.frame = self.image
    }

    pub fn is_reset(&self) -> bool {
        self.frame.same(&self.image)
    }

    /// The crop and new size in EMUs, or `None` when nothing changed.
    pub fn result(&self) -> Option<([f64; 4], i64, i64)> {
        let crop = percents(self.frame, self.image);
        if crop
            .iter()
            .zip(self.start)
            .all(|(a, b)| (a - b).abs() < 0.01)
        {
            return None;
        }
        Some((
            crop,
            (self.frame.w * self.scale.0).round() as i64,
            (self.frame.h * self.scale.1).round() as i64,
        ))
    }
}

/// A command from the crop bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CropAction {
    Reset,
    Cancel,
    Done,
}

impl Tab {
    /// Starts cropping the selected picture. Answers whether it could.
    pub fn start_crop(&mut self, host: &mut dyn Measurer) -> bool {
        self.crop = Crop::of(self, host);
        self.crop.is_some()
    }

    /// Ends cropping, keeping the crop or not, in one undoable step.
    pub fn end_crop(&mut self, keep: bool) -> bool {
        let Some(crop) = self.crop.take() else {
            return false;
        };
        if !keep {
            return false;
        }
        // Only the picture the crop started on, if something else got selected since.
        if self.doc.state().image.map(|i| i.media) != Some(crop.media.clone()) {
            return false;
        }
        let Some((sides, w, h)) = crop.result() else {
            return false;
        };
        self.stamp();
        self.doc.crop_image(sides, w, h);
        true
    }

    pub fn crop_action(&mut self, a: CropAction) {
        match a {
            CropAction::Reset => {
                if let Some(c) = &mut self.crop {
                    c.reset()
                }
            }
            CropAction::Cancel => {
                self.end_crop(false);
            }
            CropAction::Done => {
                self.end_crop(true);
            }
        }
    }

    /// A point in window pixels as page pixels on the crop's page.
    fn crop_point(&self, x: f64, y: f64, width: f64) -> Option<(f64, f64)> {
        let page = self.crop.as_ref()?.page;
        let (ox, oy) = self.page_origin(page, width)?;
        Some(((x - ox) / self.zoom, (y - oy) / self.zoom))
    }

    /// A press while cropping. Answers true when the crop took it; a press
    /// elsewhere keeps the crop and goes on to the page.
    pub fn crop_press(&mut self, x: f64, y: f64, width: f64) -> bool {
        let Some((px, py)) = self.crop_point(x, y, width) else {
            return false;
        };
        let zoom = self.zoom;
        let Some(crop) = &mut self.crop else {
            return false;
        };
        match crop.grip_at(px, py, zoom) {
            Some(grip) => {
                crop.press(grip, px, py);
                true
            }
            None => {
                self.end_crop(true);
                false
            }
        }
    }

    pub fn crop_drag(&mut self, x: f64, y: f64, width: f64) -> bool {
        let Some((px, py)) = self.crop_point(x, y, width) else {
            return false;
        };
        let zoom = self.zoom;
        self.crop.as_mut().is_some_and(|c| c.drag_to(px, py, zoom))
    }

    /// Enter keeps the crop and Escape drops it. Other keys do nothing while cropping.
    pub fn crop_key(&mut self, key: &str) {
        match key {
            "enter" => self.crop_action(CropAction::Done),
            "escape" => self.crop_action(CropAction::Cancel),
            _ => {}
        }
    }

    /// The crop's frame in window pixels.
    pub fn crop_frame(&self, width: f64) -> Option<Rect> {
        let c = self.crop.as_ref()?;
        let (ox, oy) = self.page_origin(c.page, width)?;
        let z = self.zoom;
        Some(Rect {
            x: ox + c.frame.x * z,
            y: oy + c.frame.y * z,
            w: c.frame.w * z,
            h: c.frame.h * z,
        })
    }
}

impl crate::Workspace {
    /// Crops the selected picture on the page, from the inspector's Crop button.
    pub fn begin_crop(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.menu.clear();
        self.focus_editor(w, cx);
        if let Some(t) = self
            .tabs
            .get_mut(self.active)
            .and_then(crate::File::word_mut)
        {
            t.start_crop(&mut crate::Host(w.text_system().clone()));
        }
        self.redraw(w, cx)
    }

    /// Reset, Cancel and Done, under the frame or above it near the bottom.
    pub fn crop_bar(&self, t: &Tab, cx: &Context<Self>) -> Option<AnyElement> {
        let crop = t.crop.as_ref()?;
        let size = self.bounds.size;
        let f = t.crop_frame(f32::from(size.width).into())?;
        let height: f64 = f32::from(size.height).into();
        let top = if f.bottom() + 52. < height {
            f.bottom() + 12.
        } else {
            (f.y - 46.).max(8.)
        };
        const WIDTH: f64 = 212.;
        let button = |label: &'static str, act: CropAction, on: bool| {
            div()
                .id(label)
                .h(px(28.))
                .px(px(12.))
                .flex()
                .items_center()
                .rounded(px(7.))
                .text_size(px(13.))
                .map(|d| {
                    if act == CropAction::Done {
                        d.bg(tc().accent).text_color(tc().accent_fg)
                    } else {
                        d.bg(tc().field).text_color(tc().fg)
                    }
                })
                .when(!on, |d| d.opacity(0.4))
                .when(on, |d| {
                    d.cursor_pointer()
                        .on_click(cx.listener(move |ws: &mut Self, _, w, cx| {
                            if let Some(t) =
                                ws.tabs.get_mut(ws.active).and_then(crate::File::word_mut)
                            {
                                t.crop_action(act)
                            }
                            ws.focus_editor(w, cx);
                            ws.redraw(w, cx)
                        }))
                })
                .child(label)
        };
        Some(
            div()
                .absolute()
                .left(px((f.x + f.w / 2. - WIDTH / 2.).max(8.) as f32))
                .top(px(top as f32))
                .w(px(WIDTH as f32))
                .p(px(6.))
                .flex()
                .gap(px(6.))
                .justify_center()
                .rounded(px(10.))
                .bg(tc().raised)
                .shadow_lg()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(button("Reset", CropAction::Reset, !crop.is_reset()))
                .child(button("Cancel", CropAction::Cancel, true))
                .child(button("Done", CropAction::Done, true))
                .into_any_element(),
        )
    }
}

/// Draws the whole picture, dims what the crop cuts off, and the frame with
/// its handles. `p` paints in page pixels on the crop's page.
pub(crate) fn paint(
    p: &mut Painter,
    crop: &Crop,
    styles: &[office_engine::style::PaintStyle],
    doc: &office_core::model::Document,
) {
    let (f, i) = (crop.frame, crop.image);
    p.items(
        &[office_engine::display::Item::Image {
            x: i.x,
            y: i.y,
            w: i.w,
            h: i.h,
            media: crop.media.clone(),
            crop: None,
            id: None,
        }],
        styles,
        doc,
    );
    let dim = rgba(0x00000080);
    // The picture outside the frame, above, below, left and right of it.
    let top = (f.y.max(i.y), f.bottom().min(i.bottom()));
    for (x, y, w, h) in [
        (i.x, i.y, i.w, f.y - i.y),
        (i.x, f.bottom(), i.w, i.bottom() - f.bottom()),
        (i.x, top.0, f.x - i.x, top.1 - top.0),
        (f.right(), top.0, i.right() - f.right(), top.1 - top.0),
    ] {
        if w > 0. && h > 0. {
            p.rect(x, y, w, h, dim);
        }
    }
    let accent = rgb(0x2f66d8);
    p.outline_color(f.x, f.y, f.w, f.h, accent);
    // Main's handles: corner brackets 18 pixels long and bars 22 long, 4 thick,
    // reaching 4 pixels outside the frame.
    let k = 1. / p.scale;
    let (t, long, bar) = (4. * k, 18. * k, 22. * k);
    let (l, r, tp, b) = (f.x - t, f.right() + t, f.y - t, f.bottom() + t);
    let white = rgba(0xffffffcc);
    let mut bars = vec![];
    for e in EDGES {
        let corner = (e.left || e.right) && (e.top || e.bottom);
        let x = if e.left { l } else { r };
        let y = if e.top { tp } else { b };
        if corner {
            let hx = if e.left { x } else { x - long };
            let vy = if e.top { y } else { y - long };
            let hy = if e.top { y } else { y - t };
            let vx = if e.left { x } else { x - t };
            bars.push((hx, hy, long, t));
            bars.push((vx, vy, t, long));
        } else if e.top || e.bottom {
            let y = if e.top { tp } else { f.bottom() };
            bars.push((f.x + f.w / 2. - bar / 2., y, bar, t));
        } else {
            let x = if e.left { l } else { f.right() };
            bars.push((x, f.y + f.h / 2. - bar / 2., t, bar));
        }
    }
    // A thin light edge keeps the handles visible on dark pictures.
    for &(x, y, w, h) in &bars {
        p.rect(x - k, y - k, w + 2. * k, h + 2. * k, white);
    }
    for (x, y, w, h) in bars {
        p.rect(x, y, w, h, accent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // gpui's glob import brings its own `test` attribute; use the standard one.
    use core::prelude::v1::test;
    use office_engine::measure::FixedMeasurer;

    const R: Rect = Rect {
        x: 0.,
        y: 0.,
        w: 100.,
        h: 50.,
    };

    #[test]
    fn edges_stay_on_the_picture_and_keep_a_minimum() {
        let nw = EDGES[0];
        let f = move_edges(R, R, nw, 30., 10., 12.);
        assert_eq!(
            f,
            Rect {
                x: 30.,
                y: 10.,
                w: 70.,
                h: 40.
            }
        );
        // Past the picture's edge stops at it.
        assert_eq!(move_edges(f, R, nw, -100., -100., 12.), R);
        // No smaller than the minimum.
        let se = EDGES[2];
        let small = move_edges(R, R, se, -500., -500., 12.);
        assert_eq!((small.w, small.h), (12., 12.));
    }

    #[test]
    fn the_picture_moves_only_while_it_covers_the_frame() {
        let frame = Rect {
            x: 20.,
            y: 10.,
            w: 40.,
            h: 20.,
        };
        let moved = move_image(frame, R, -15., 5.);
        assert_eq!((moved.x, moved.y), (-15., 5.));
        let far = move_image(frame, R, -500., 500.);
        // Its right edge stops at the frame's, and its top at the frame's top.
        assert_eq!((far.x + far.w, far.y), (60., 10.));
        assert_eq!(percents(frame, R), [20., 20., 40., 40.]);
    }

    #[test]
    fn cropping_on_the_page_is_one_undoable_change_that_survives_save() {
        let mut t = Tab::blank();
        let mut host = FixedMeasurer::default();
        t.doc.layout(&mut host);
        let mut png = vec![];
        image::RgbaImage::new(40, 20)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        t.doc.insert_image(png, "image/png", 400., 200.);
        t.doc.layout(&mut host);
        t.doc.select_all();
        assert!(t.start_crop(&mut host));
        let width = 1200.;
        let f = t.crop_frame(width).expect("frame on screen");
        // Drag the left edge a quarter of the way in.
        assert!(t.crop_press(f.x, f.y + f.h / 2., width));
        assert!(t.crop_drag(f.x + f.w / 4., f.y + f.h / 2., width));
        t.crop.as_mut().unwrap().release();
        assert!(t.end_crop(true));
        t.doc.layout(&mut host);
        let img = t.doc.state().image.expect("still selected");
        assert!((img.crop.left - 25.).abs() < 0.5, "{:?}", img.crop);
        assert!((img.width_emu as f64 - 300. * 9525.).abs() < 9525. * 2.);
        let reopened = office_word::view::WordView::open(&t.doc.save().unwrap()).unwrap();
        assert!(format!("{:?}", reopened.body()).contains("srcRect"));
        assert!(t.doc.undo());
        t.doc.layout(&mut host);
        t.doc.select_all();
        assert_eq!(t.doc.state().image.unwrap().crop.left, 0.);
    }

    #[test]
    fn escape_drops_a_crop_and_a_click_elsewhere_keeps_it() {
        let mut t = Tab::blank();
        let mut host = FixedMeasurer::default();
        t.doc.layout(&mut host);
        let mut png = vec![];
        image::RgbaImage::new(40, 20)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        t.doc.insert_image(png, "image/png", 400., 200.);
        t.doc.layout(&mut host);
        t.doc.select_all();
        let width = 1200.;
        assert!(t.start_crop(&mut host));
        t.crop.as_mut().unwrap().frame.w -= 100.;
        t.crop_key("escape");
        assert!(t.crop.is_none());
        t.doc.layout(&mut host);
        t.doc.select_all();
        assert_eq!(t.doc.state().image.unwrap().crop.right, 0.);
        assert!(t.start_crop(&mut host));
        t.crop.as_mut().unwrap().frame.w -= 100.;
        // Far below the picture.
        assert!(!t.crop_press(5., 880., width));
        assert!(t.crop.is_none());
        t.doc.layout(&mut host);
        t.doc.select_all();
        assert!(t.doc.state().image.unwrap().crop.right > 20.);
    }
}
