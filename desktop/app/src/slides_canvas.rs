// The slide canvas: painting, selection handles and pointer gestures. Main's
// SlideCanvas.tsx is the reference: one selected object gets eight resize
// handles and a rotate handle, Shift keeps the aspect ratio (pictures always
// keep it), Shift snaps rotation to 15°, and a drag on empty space selects
// with a marquee. A whole drag is one undo step.
use super::*;
use crate::slides::{SlideCmd, SlideMenu};
use crate::ui::slides_ui::Popup;
use office_engine::measure::Measurer;
use office_slides::view::{Boxed, SlidesView, TextOverlay};

/// Handle size and rotate-handle distance, in screen pixels.
const HANDLE: f64 = 8.;
const ROTATE: f64 = 24.;

#[derive(Clone, Debug, PartialEq)]
pub enum Gesture {
    Move {
        last: (f64, f64),
    },
    Resize {
        id: u32,
        handle: (i8, i8),
        start: Boxed,
        from: (f64, f64),
        aspect: bool,
    },
    Rotate {
        id: u32,
        start: Boxed,
    },
    Marquee {
        from: (f64, f64),
        to: (f64, f64),
        additive: bool,
    },
    Text,
}

fn rotate((x, y): (f64, f64), deg: f64) -> (f64, f64) {
    let (s, c) = deg.to_radians().sin_cos();
    (x * c - y * s, x * s + y * c)
}
fn center(b: &Boxed) -> (f64, f64) {
    (b.x + b.w / 2., b.y + b.h / 2.)
}
/// A point on the box, in slide coordinates. `hx` and `hy` run from -1 to 1.
fn on_box(b: &Boxed, hx: f64, hy: f64) -> (f64, f64) {
    let (cx, cy) = center(b);
    let (dx, dy) = rotate((hx * b.w / 2., hy * b.h / 2.), b.rot);
    (cx + dx, cy + dy)
}
pub const HANDLES: [(i8, i8); 8] = [
    (-1, -1),
    (0, -1),
    (1, -1),
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
];
fn rotate_handle(b: &Boxed, zoom: f64) -> (f64, f64) {
    let (cx, cy) = center(b);
    let (dx, dy) = rotate((0., -b.h / 2. - ROTATE / zoom), b.rot);
    (cx + dx, cy + dy)
}

/// The handle under a point of the only selected object.
pub fn handle_at(b: &Boxed, x: f64, y: f64, zoom: f64) -> Option<Option<(i8, i8)>> {
    let near =
        |(hx, hy): (f64, f64)| (hx - x).abs() <= HANDLE / zoom && (hy - y).abs() <= HANDLE / zoom;
    if near(rotate_handle(b, zoom)) {
        return Some(None);
    }
    HANDLES
        .into_iter()
        .find(|&(hx, hy)| near(on_box(b, hx.into(), hy.into())))
        .map(Some)
}

/// The box a resize drag gives. The opposite edge or corner stays put.
pub fn resized(
    start: &Boxed,
    handle: (i8, i8),
    from: (f64, f64),
    to: (f64, f64),
    aspect: bool,
) -> Boxed {
    let (hx, hy) = (f64::from(handle.0), f64::from(handle.1));
    let (dx, dy) = rotate((to.0 - from.0, to.1 - from.1), -start.rot);
    let mut w = if hx == 0. {
        start.w
    } else {
        (start.w + hx * dx).max(1.)
    };
    let mut h = if hy == 0. {
        start.h
    } else {
        (start.h + hy * dy).max(1.)
    };
    if aspect && start.w > 0. && start.h > 0. {
        let scale = if hx == 0. {
            h / start.h
        } else if hy == 0. {
            w / start.w
        } else {
            (w / start.w).max(h / start.h)
        };
        w = (start.w * scale).max(1.);
        h = (start.h * scale).max(1.);
    }
    // Keep the anchor fixed: the centre moves by half the growth towards the handle.
    let shift = rotate(
        (
            if hx == 0. && !aspect {
                0.
            } else {
                hx * (w - start.w) / 2.
            },
            if hy == 0. && !aspect {
                0.
            } else {
                hy * (h - start.h) / 2.
            },
        ),
        start.rot,
    );
    let (cx, cy) = center(start);
    let (cx, cy) = (cx + shift.0, cy + shift.1);
    Boxed {
        x: cx - w / 2.,
        y: cy - h / 2.,
        w,
        h,
        ..*start
    }
}
/// The rotation a rotate drag gives, in degrees from 0 to 360.
pub fn rotated(start: &Boxed, to: (f64, f64), snap: bool) -> f64 {
    let (cx, cy) = center(start);
    let mut deg = (to.1 - cy).atan2(to.0 - cx).to_degrees() + 90.;
    if snap {
        deg = (deg / 15.).round() * 15.
    }
    deg.rem_euclid(360.)
}

fn picture(v: &SlidesView, id: u32) -> bool {
    v.frame(id)
        .is_some_and(|f| matches!(f.content, office_core::model::FrameContent::Picture { .. }))
}

/// Starts a gesture at a press on the slide.
pub fn press(
    v: &mut SlidesView,
    host: &mut dyn Measurer,
    (x, y): (f64, f64),
    zoom: f64,
    shift: bool,
    additive: bool,
    clicks: usize,
) -> Option<Gesture> {
    if v.selection().editing.is_none()
        && let [(id, b)] = v.selected_boxes(host).as_slice()
        && let Some(handle) = handle_at(b, x, y, zoom)
    {
        let (id, start) = (*id, *b);
        v.begin_group();
        return Some(match handle {
            None => Gesture::Rotate { id, start },
            Some(handle) => Gesture::Resize {
                id,
                handle,
                start,
                from: (x, y),
                aspect: shift || picture(v, id),
            },
        });
    }
    let hit = v.press(host, x, y, additive);
    match hit {
        Some(_) if v.selection().editing.is_some() => {
            v.text_click(host, x, y, shift, clicks as u32);
            Some(Gesture::Text)
        }
        Some(id) if clicks > 1 => {
            v.begin_edit(host, id, Some((x, y)));
            Some(Gesture::Text)
        }
        Some(_) => {
            v.begin_group();
            Some(Gesture::Move { last: (x, y) })
        }
        None => Some(Gesture::Marquee {
            from: (x, y),
            to: (x, y),
            additive,
        }),
    }
}

/// Continues a gesture while the pointer moves with the button down.
pub fn drag(
    v: &mut SlidesView,
    host: &mut dyn Measurer,
    g: &mut Gesture,
    (x, y): (f64, f64),
    shift: bool,
) {
    match g {
        Gesture::Move { last } => {
            let ids = v.selection().frames.clone();
            v.move_frames(host, &ids, x - last.0, y - last.1);
            *last = (x, y);
        }
        Gesture::Resize {
            id,
            handle,
            start,
            from,
            aspect,
        } => {
            let b = resized(start, *handle, *from, (x, y), *aspect || shift);
            v.set_box(host, *id, b)
        }
        Gesture::Rotate { id, start } => {
            let b = Boxed {
                rot: rotated(start, (x, y), shift),
                ..*start
            };
            v.set_box(host, *id, b)
        }
        Gesture::Marquee { to, .. } => *to = (x, y),
        Gesture::Text => v.text_click(host, x, y, true, 1),
    }
}

/// Ends a gesture when the button is released.
pub fn release(v: &mut SlidesView, host: &mut dyn Measurer, g: Gesture) {
    match g {
        Gesture::Move { .. } | Gesture::Resize { .. } | Gesture::Rotate { .. } => v.end_group(),
        Gesture::Marquee { from, to, additive } => {
            if (from.0 - to.0).abs() > 2. || (from.1 - to.1).abs() > 2. {
                v.select_in(host, from.0, from.1, to.0, to.1, additive)
            }
        }
        Gesture::Text => {}
    }
}

impl Native {
    fn slide_point(&self, position: Point<Pixels>) -> (f64, f64) {
        let pos = position - self.origin;
        (
            f32::from(pos.x) as f64 / self.zoom,
            f32::from(pos.y) as f64 / self.zoom,
        )
    }

    pub fn paint_slide(
        &mut self,
        b: Bounds<Pixels>,
        real_pages: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        let mut host = Host(window.text_system().clone());
        let (width, height) = (
            f32::from(b.size.width) as f64,
            f32::from(b.size.height) as f64,
        );
        let Model::Slides(v) = &mut self.model else {
            return;
        };
        let mut p = crate::paint::Painter {
            window,
            cx,
            origin: b.origin,
            scale: self.zoom,
        };
        let (w, h) = v.size();
        let fit = ((width - 72.) / w).min((height - 80.) / h).clamp(0.05, 4.);
        if self.fit {
            self.zoom = fit
        }
        self.slides.fit_zoom = fit;
        self.slides.view = (width, height);
        let z = self.zoom;
        p.scale = z;
        let dx = ((width / z - w) / 2.).max(0.);
        let dy = ((height / z - h) / 2.).max(0.);
        self.offset.0 = self.offset.0.clamp(0., (w - width / z).max(0.));
        self.offset.1 = self.offset.1.clamp(0., (h - height / z).max(0.));
        self.origin = p.point(dx - self.offset.0, dy - self.offset.1);
        p.origin = self.origin;
        p.window.paint_drop_shadows(
            Bounds::new(p.origin, size(p.px(w), p.px(h))),
            Corners::default(),
            &[
                BoxShadow::new(px(0.), px(2.), rgba(0x0000001f).into()).blur_radius(px(6.)),
                BoxShadow::new(px(0.), px(14.), rgba(0x0000002e).into()).blur_radius(px(36.)),
            ],
        );
        let scene = v.paint(&mut host, v.selection().active);
        self.styles.extend(v.new_styles());
        // A light slide is drawn dark in dark mode, as main's slidePaper.
        let dark = crate::paint::dark::on(crate::theme::c().dark, real_pages)
            && crate::paint::dark::light_slide(&scene.items);
        p.rect(
            0.,
            0.,
            w,
            h,
            if dark {
                crate::paint::dark::rgba(crate::paint::dark::page(), 1.)
            } else {
                rgb(0xffffff)
            },
        );
        p.items_on(&scene.items, &self.styles, &v.doc, dark);
        // Misspelled words, hidden while objects move, resize or turn.
        let moving = matches!(
            self.slides.gesture,
            Some(Gesture::Move { .. } | Gesture::Resize { .. } | Gesture::Rotate { .. })
        );
        if !moving
            && let Some(shown) = &self.slides.spelling.shown
            && shown.slide == v.selection().active
        {
            shown.paint(&mut p)
        }
        if let Some(crop) = &self.slides.crop {
            crop.paint(&mut p);
            return;
        }
        // Everyone else's picked frames, text selection and caret while shared, in their color
        // with their name (main's PeerBox and PeerCaret).
        let places: Vec<(u32, String, serde_json::Value)> = self
            .sharing
            .as_ref()
            .filter(|l| l.on())
            .map(|l| {
                l.places()
                    .into_iter()
                    .map(|p| (p.color, p.name.to_owned(), p.at.clone()))
                    .collect()
            })
            .unwrap_or_default();
        for (color, name, at) in places {
            let o = v.remote_overlay(&mut host, &at);
            for fb in &o.boxes {
                let b = Boxed {
                    x: fb.x,
                    y: fb.y,
                    w: fb.w,
                    h: fb.h,
                    rot: fb.rot,
                    ..Default::default()
                };
                let corners = [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.), (-1., -1.)]
                    .map(|(hx, hy)| on_box(&b, hx, hy));
                polyline(&mut p, &corners, rgb(color), 2.);
            }
            if let Some(t) = &o.text {
                for &(x, y, w, h) in &t.rects {
                    overlay_quad(&mut p, t, (x, y, w, h), rgba(color << 8 | 0x38))
                }
                if let Some((x, y, h)) = t.caret {
                    overlay_quad(&mut p, t, (x, y, 2. / z, h), rgb(color));
                    let (a, b) = to_slide(t, x, y);
                    p.peer_label(a, b, &name, color);
                    continue;
                }
            }
            if let Some(fb) = o.boxes.first() {
                let (a, b) = on_box(
                    &Boxed {
                        x: fb.x,
                        y: fb.y,
                        w: fb.w,
                        h: fb.h,
                        rot: fb.rot,
                        ..Default::default()
                    },
                    -1.,
                    -1.,
                );
                p.peer_label(a, b, &name, color);
            }
        }
        let boxes = v.selected_boxes(&mut host);
        let blue = rgb(0x316ada);
        for (_, b) in &boxes {
            let corners = [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.), (-1., -1.)]
                .map(|(hx, hy)| on_box(b, hx, hy));
            polyline(&mut p, &corners, blue, 1.5);
        }
        let editing = v.selection().editing.is_some();
        if let [(_, b)] = boxes.as_slice()
            && !editing
        {
            let top = on_box(b, 0., -1.);
            let knob = rotate_handle(b, z);
            polyline(&mut p, &[top, knob], blue, 1.);
            let r = HANDLE / 2. / z;
            for (hx, hy) in HANDLES {
                let (x, y) = on_box(b, hx.into(), hy.into());
                p.rect(x - r, y - r, 2. * r, 2. * r, blue);
                let i = 1. / z;
                p.rect(
                    x - r + i,
                    y - r + i,
                    2. * (r - i),
                    2. * (r - i),
                    rgb(0xffffff),
                );
            }
            p.rect(knob.0 - r, knob.1 - r, 2. * r, 2. * r, blue);
        }
        // The overlay is in the frame's own coordinates, inside its turned box.
        self.slides.caret = None;
        if let Some(t) = v.text_overlay(&mut host) {
            for &(x, y, w, h) in &t.rects {
                overlay_quad(&mut p, &t, (x, y, w, h), rgba(0x4184ed50))
            }
            if let Some((x, y, h)) = t.caret {
                overlay_quad(&mut p, &t, (x, y, 1.5 / z, h), rgb(0x2462cd));
                let (a, b) = to_slide(&t, x, y + h);
                let at = p.point(a, b);
                self.slides.caret = Some(Bounds::new(
                    at - point(px(0.), p.px(h)),
                    size(px(1.), p.px(h)),
                ));
            }
        }
        if let Some(Gesture::Marquee { from, to, .. }) = &self.slides.gesture {
            let (x, y) = (from.0.min(to.0), from.1.min(to.1));
            let (w, h) = ((from.0 - to.0).abs(), (from.1 - to.1).abs());
            p.rect(x, y, w, h, rgba(0x316ada18));
            p.outline_color(x, y, w, h, blue);
        }
    }

    pub fn slide_preview(
        &mut self,
        index: usize,
        b: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Model::Slides(deck) = &mut self.model else {
            return;
        };
        if index >= deck.slides().len() {
            return;
        }
        let mut host = Host(window.text_system().clone());
        let scene = deck.paint(&mut host, index);
        self.styles.extend(deck.new_styles());
        let scale = (f32::from(b.size.width) as f64 / scene.width)
            .min(f32::from(b.size.height) as f64 / scene.height);
        let origin = b.center()
            - point(
                px((scene.width * scale / 2.) as f32),
                px((scene.height * scale / 2.) as f32),
            );
        let mut painter = crate::paint::Painter {
            window,
            cx,
            origin,
            scale,
        };
        let dark =
            crate::paint::dark::pages_dark() && crate::paint::dark::light_slide(&scene.items);
        painter.rect(
            0.,
            0.,
            scene.width,
            scene.height,
            if dark {
                crate::paint::dark::rgba(crate::paint::dark::page(), 1.)
            } else {
                rgb(0xffffff)
            },
        );
        painter.items_on(&scene.items, &self.styles, &deck.doc, dark);
    }
}

/// Main's zoom steps, relative to fitting the slide in the window.
pub const ZOOM_STEPS: [f64; 15] = [
    0.25, 0.33, 0.5, 0.67, 0.75, 0.9, 1., 1.1, 1.25, 1.5, 1.75, 2., 2.5, 3., 4.,
];

/// The zoom relative to fitting the slide, as main's readout shows it.
pub fn relative_zoom(n: &Native) -> f64 {
    if n.fit {
        1.
    } else {
        n.zoom / n.slides.fit_zoom.max(0.01)
    }
}

/// Zooms a step in or out, keeping the middle of the view where it is.
pub fn zoom_step(n: &mut Native, zoom_in: bool) {
    let now = relative_zoom(n);
    let next = if zoom_in {
        ZOOM_STEPS.iter().copied().find(|z| *z > now + 0.001)
    } else {
        ZOOM_STEPS.iter().rev().copied().find(|z| *z < now - 0.001)
    };
    let Some(next) = next else { return };
    let fit = n.slides.fit_zoom.max(0.01);
    let (vw, vh) = n.slides.view;
    let old = n.zoom;
    let new = fit * next;
    // The slide point in the middle of the view stays there.
    let middle = |offset: f64, view: f64| offset + view / old / 2.;
    let (mx, my) = (middle(n.offset.0, vw), middle(n.offset.1, vh));
    n.zoom = new;
    n.fit = (next - 1.).abs() < 1e-9;
    n.offset = ((mx - vw / new / 2.).max(0.), (my - vh / new / 2.).max(0.));
}

pub fn to_slide(t: &TextOverlay, x: f64, y: f64) -> (f64, f64) {
    let (dx, dy) = rotate((x - t.w / 2., y - t.h / 2.), t.rot);
    (t.x + t.w / 2. + dx, t.y + t.h / 2. + dy)
}
fn overlay_quad(
    p: &mut crate::paint::Painter,
    t: &TextOverlay,
    (x, y, w, h): (f64, f64, f64, f64),
    c: Rgba,
) {
    if t.rot == 0. {
        return p.rect(t.x + x, t.y + y, w, h, c);
    }
    let mut path = PathBuilder::fill();
    for (i, (a, b)) in [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
        .into_iter()
        .enumerate()
    {
        let at = {
            let (sx, sy) = to_slide(t, a, b);
            p.point(sx, sy)
        };
        if i == 0 {
            path.move_to(at)
        } else {
            path.line_to(at)
        }
    }
    path.close();
    if let Ok(path) = path.build() {
        p.window.paint_path(path, c);
    }
}
fn polyline(p: &mut crate::paint::Painter, points: &[(f64, f64)], c: Rgba, width: f32) {
    let mut line = PathBuilder::stroke(px(width));
    for (i, &(x, y)) in points.iter().enumerate() {
        let at = p.point(x, y);
        if i == 0 {
            line.move_to(at)
        } else {
            line.line_to(at)
        }
    }
    if let Ok(path) = line.build() {
        p.window.paint_path(path, c);
    }
}

impl Workspace {
    /// The slide canvas element with its pointer handlers.
    pub fn slide_canvas(&self, cx: &Context<Self>) -> Div {
        let view = cx.entity();
        let bar = self.slide_crop_bar(cx);
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|a, e: &MouseDownEvent, w, cx| {
                    if a.busy {
                        return;
                    }
                    a.focus.focus(w, cx);
                    a.menu.clear();
                    a.dragging = true;
                    if let Some(n) = a.tabs.get_mut(a.active).and_then(File::native) {
                        let at = n.slide_point(e.position);
                        let zoom = n.zoom;
                        n.slides.context = None;
                        n.slides.strip_keys = false;
                        n.slides.spelling.menu = None;
                        // While cropping, a press outside the picture keeps the crop.
                        if let Some(crop) = &mut n.slides.crop {
                            if !crop.press(at, zoom) {
                                return a.slide_cmd(SlideCmd::CropDone, w, cx);
                            }
                            return a.redraw(w, cx);
                        }
                        if let Model::Slides(v) = &mut n.model {
                            let host = &mut Host(w.text_system().clone());
                            let additive =
                                e.modifiers.shift || e.modifiers.control || e.modifiers.platform;
                            n.slides.gesture = press(
                                v,
                                host,
                                at,
                                zoom,
                                e.modifiers.shift,
                                additive,
                                e.click_count,
                            );
                            // Double-clicking an equation opens its LaTeX, as on main.
                            if e.click_count == 2 && crate::slides::selected_math(v).is_some() {
                                n.slides.gesture = None;
                                return a.slide_cmd(
                                    SlideCmd::Dialog(crate::slides::SlideField::Equation),
                                    w,
                                    cx,
                                );
                            }
                            // Double-clicking a video plays it.
                            if e.click_count == 2
                                && v.selection().editing.is_none()
                                && crate::slides::selected_link(v)
                                    .and_then(|l| crate::slides::video_link(&l))
                                    .is_some_and(|l| l.provider != "other")
                            {
                                n.slides.gesture = None;
                                return a.slide_cmd(SlideCmd::PlayVideo, w, cx);
                            }
                            // Double-clicking a picture opens it in the Images editor, as on main.
                            if e.click_count == 2
                                && v.selection().editing.is_none()
                                && crate::word_picture::slide_picture_editable(v, host)
                            {
                                n.slides.gesture = None;
                                return a.slide_cmd(SlideCmd::EditPicture, w, cx);
                            }
                        }
                    }
                    a.text_input_changed(w, cx)
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|a, e: &MouseDownEvent, w, cx| {
                    let Some(n) = a.tabs.get_mut(a.active).and_then(File::native) else {
                        return;
                    };
                    let at = n.slide_point(e.position);
                    if n.slides.crop.is_some() {
                        return;
                    }
                    n.slides.strip_keys = false;
                    a.menu.clear();
                    if a.slide_word_menu(at, e.position, w, cx) {
                        return a.redraw(w, cx);
                    }
                    let Some(n) = a.tabs.get_mut(a.active).and_then(File::native) else {
                        return;
                    };
                    let Model::Slides(v) = &mut n.model else {
                        return;
                    };
                    let host = &mut Host(w.text_system().clone());
                    if v.selection().editing.is_none() {
                        let hit = v.frame_at(host, at.0, at.1);
                        if let Some(id) = hit
                            && !v.selection().frames.contains(&id)
                        {
                            v.select_frames(vec![id]);
                        }
                        if hit.is_none() {
                            v.select_frames(vec![]);
                        }
                    }
                    a.menu.clear();
                    n.slides.context = Some((e.position, Popup::Object));
                    a.focus.focus(w, cx);
                    a.redraw(w, cx)
                }),
            )
            .on_mouse_move(cx.listener(|a, e: &MouseMoveEvent, w, cx| {
                if !a.dragging || !e.dragging() {
                    return;
                }
                if let Some(n) = a.tabs.get_mut(a.active).and_then(File::native) {
                    let at = n.slide_point(e.position);
                    if let Some(crop) = &mut n.slides.crop {
                        crop.drag(at, n.zoom);
                        return a.redraw(w, cx);
                    }
                    if let (Model::Slides(v), Some(g)) = (&mut n.model, &mut n.slides.gesture) {
                        drag(
                            v,
                            &mut Host(w.text_system().clone()),
                            g,
                            at,
                            e.modifiers.shift,
                        );
                        a.redraw(w, cx)
                    }
                }
            }))
            .on_scroll(cx.listener(|a, e: &ScrollEvent, w, cx| {
                if a.tabs
                    .get(a.active)
                    .is_some_and(|t| matches!(t, File::Other(n) if n.slides.crop.is_some()))
                {
                    // Scrolling would move the picture from under the crop: keep it.
                    a.slide_cmd(SlideCmd::CropDone, w, cx);
                }
                if let Some(t) = a.tabs.get_mut(a.active).and_then(File::native) {
                    let delta = e.delta.pixel_delta(px(32.));
                    if e.modifiers.control || e.modifiers.platform {
                        // Pinch or Ctrl-scroll zooms, as main's usePinchZoom does,
                        // from a quarter to four times the fitted size.
                        let step = (-f32::from(delta.y) as f64 / 400.).clamp(-0.25, 0.25);
                        let fit = t.slides.fit_zoom.max(0.01);
                        t.fit = false;
                        t.zoom = (t.zoom * (1. + step)).clamp(fit * 0.25, fit * 4.);
                    } else {
                        t.offset.0 -= f32::from(delta.x) as f64 / t.zoom;
                        t.offset.1 -= f32::from(delta.y) as f64 / t.zoom;
                    }
                    a.redraw(w, cx)
                }
            }))
            .child(
                canvas(
                    |_, _, _| (),
                    move |b, _, w, cx| {
                        view.update(cx, |a, cx| {
                            a.bounds = b;
                            w.handle_input(&a.focus, ElementInputHandler::new(b, cx.entity()), cx);
                            let real = a.prefs.real_pages;
                            if let Some(t) = a.tabs.get_mut(a.active).and_then(File::native) {
                                t.paint_slide(b, real, w, cx)
                            }
                        })
                    },
                )
                .size_full(),
            )
            .when_some(bar, |d, bar| d.child(bar))
    }

    /// Main's crop buttons, under the frame, or above it near the bottom.
    fn slide_crop_bar(&self, cx: &Context<Self>) -> Option<Div> {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return None;
        };
        let crop = n.slides.crop.as_ref()?;
        let z = n.zoom as f32;
        let origin = n.origin - self.bounds.origin;
        let f = crop.frame;
        let x = origin.x + px((f.x + f.w / 2.) as f32 * z) - px(110.);
        let below = origin.y + px((f.y + f.h) as f32 * z) + px(12.);
        let y = if below + px(52.) < self.bounds.size.height {
            below
        } else {
            (origin.y + px(f.y as f32 * z) - px(46.)).max(px(8.))
        };
        let b = |label: &'static str, cmd: Option<SlideCmd>, primary: bool| {
            let base = div()
                .id(label)
                .h(px(30.))
                .px(px(12.))
                .flex()
                .items_center()
                .rounded(px(7.))
                .text_size(px(13.))
                .bg(if primary { tc().accent } else { tc().raised })
                .text_color(if primary { tc().accent_fg } else { tc().fg })
                .shadow_sm()
                .child(label);
            match cmd {
                Some(cmd) => base
                    .cursor_pointer()
                    .on_click(cx.listener(move |a, _, w, cx| a.slide_cmd(cmd.clone(), w, cx))),
                None => base.opacity(0.5),
            }
        };
        Some(
            div()
                .absolute()
                .left(x.max(px(8.)))
                .top(y)
                .flex()
                .gap(px(6.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(b(
                    "Reset",
                    crop.can_reset().then_some(SlideCmd::CropReset),
                    false,
                ))
                .child(b("Cancel", Some(SlideCmd::CropCancel), false))
                .child(b("Done", Some(SlideCmd::CropDone), true)),
        )
    }

    /// Finishes a canvas gesture. Answers whether a slide gesture was open.
    pub fn slide_release(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return false;
        };
        if let Some(crop) = &mut n.slides.crop {
            crop.release();
            self.redraw(w, cx);
            return true;
        }
        let Some(g) = n.slides.gesture.take() else {
            return false;
        };
        if let Model::Slides(v) = &mut n.model {
            release(v, &mut Host(w.text_system().clone()), g);
        }
        self.redraw(w, cx);
        true
    }

    pub fn slide_menu_open(&self) -> Option<SlideMenu> {
        SlideMenu::from_name(&self.menu)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use office_engine::measure::FixedMeasurer;

    fn b(x: f64, y: f64, w: f64, h: f64, rot: f64) -> Boxed {
        Boxed {
            x,
            y,
            w,
            h,
            rot,
            flip_h: false,
            flip_v: false,
        }
    }

    #[::core::prelude::v1::test]
    fn resize_keeps_the_opposite_corner() {
        let start = b(100., 100., 200., 100., 0.);
        let r = resized(&start, (1, 1), (300., 200.), (350., 250.), false);
        assert_eq!((r.x, r.y, r.w, r.h), (100., 100., 250., 150.));
        let r = resized(&start, (-1, 0), (100., 150.), (50., 170.), false);
        assert_eq!((r.x, r.y, r.w, r.h), (50., 100., 250., 100.));
        // Shift on a corner keeps the ratio.
        let r = resized(&start, (1, 1), (300., 200.), (500., 210.), true);
        assert_eq!((r.w, r.h), (400., 200.));
        assert_eq!((r.x, r.y), (100., 100.));
        // A box turned 90° grows along its own width when dragged down.
        let start = b(100., 100., 200., 100., 90.);
        let r = resized(&start, (1, 0), (0., 0.), (0., 40.), false);
        assert!((r.w - 240.).abs() < 1e-9 && (r.h - 100.).abs() < 1e-9);
    }

    #[::core::prelude::v1::test]
    fn rotation_snaps_with_shift() {
        let start = b(0., 0., 100., 100., 0.);
        assert_eq!(rotated(&start, (100., 50.), false), 90.);
        assert_eq!(rotated(&start, (50., -10.), true), 0.);
        assert_eq!(rotated(&start, (103., 47.), true), 90.);
    }

    #[::core::prelude::v1::test]
    fn a_drag_is_one_undo_step_and_handles_resize() {
        let mut v = SlidesView::blank();
        let host = &mut FixedMeasurer::default();
        let id = v.insert_shape("rect");
        v.select_frames(vec![id]);
        let before = v.selected_boxes(host)[0].1;
        let (cx, cy) = center(&before);
        let mut g = press(&mut v, host, (cx, cy), 1., false, false, 1).unwrap();
        for step in 1..=10 {
            drag(&mut v, host, &mut g, (cx + step as f64 * 3., cy), false);
        }
        release(&mut v, host, g);
        let moved = v.selected_boxes(host)[0].1;
        assert!((moved.x - before.x - 30.).abs() < 0.01);
        assert!(v.undo());
        let back = v.selected_boxes(host)[0].1;
        assert!(
            (back.x - before.x).abs() < 0.01,
            "one undo restores the start"
        );

        // The bottom-right handle resizes.
        let corner = on_box(&before, 1., 1.);
        let mut g = press(&mut v, host, corner, 1., false, false, 1).unwrap();
        assert!(matches!(g, Gesture::Resize { handle: (1, 1), .. }));
        drag(
            &mut v,
            host,
            &mut g,
            (corner.0 + 20., corner.1 + 10.),
            false,
        );
        release(&mut v, host, g);
        let r = v.selected_boxes(host)[0].1;
        assert!((r.w - before.w - 20.).abs() < 0.01 && (r.h - before.h - 10.).abs() < 0.01);

        // The rotate handle turns it.
        let knob = rotate_handle(&r, 1.);
        let mut g = press(&mut v, host, knob, 1., false, false, 1).unwrap();
        assert!(matches!(g, Gesture::Rotate { .. }));
        let c = center(&r);
        drag(&mut v, host, &mut g, (c.0 + 200., c.1), true);
        release(&mut v, host, g);
        assert_eq!(v.selected_boxes(host)[0].1.rot.round(), 90.);
    }

    #[::core::prelude::v1::test]
    fn zoom_steps_follow_main_and_fit_is_one_hundred_percent() {
        let mut file = crate::slides::tests::native(SlidesView::blank());
        let n = file.native().unwrap();
        n.slides.fit_zoom = 0.5;
        n.slides.view = (1000., 600.);
        n.fit = true;
        zoom_step(n, true);
        assert!((relative_zoom(n) - 1.1).abs() < 1e-9 && !n.fit);
        zoom_step(n, false);
        assert!(n.fit && relative_zoom(n) == 1.);
        for _ in 0..20 {
            zoom_step(n, false)
        }
        assert!((relative_zoom(n) - 0.25).abs() < 1e-9);
        for _ in 0..20 {
            zoom_step(n, true)
        }
        assert!((relative_zoom(n) - 4.).abs() < 1e-9);
    }

    #[::core::prelude::v1::test]
    fn marquee_selects_objects_inside() {
        let mut v = SlidesView::blank();
        let host = &mut FixedMeasurer::default();
        let a = v.insert_shape("rect");
        v.select_frames(vec![]);
        let g = press(&mut v, host, (1., 1.), 1., false, false, 1).unwrap();
        let Gesture::Marquee { from, .. } = g else {
            panic!("{g:?}")
        };
        let (w, h) = v.size();
        release(
            &mut v,
            host,
            Gesture::Marquee {
                from,
                to: (w - 1., h - 1.),
                additive: false,
            },
        );
        assert!(v.selection().frames.contains(&a));
    }
}

#[cfg(test)]
mod samples {
    use super::*;
    use office_engine::measure::FixedMeasurer;

    // Real and hostile decks from tests/: every object can be selected,
    // dragged, resized and turned, and the deck still saves and reopens.
    #[::core::prelude::v1::test]
    fn gestures_on_every_object_of_the_sample_decks() {
        let root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/stress/samples");
        let mut opened = 0;
        for entry in std::fs::read_dir(root).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "pptx") {
                continue;
            }
            let Ok(mut v) = SlidesView::open(&std::fs::read(&path).unwrap()) else {
                continue;
            };
            opened += 1;
            let host = &mut FixedMeasurer::default();
            for i in 0..v.slides().len().min(8) {
                v.set_active(i);
                let ids: Vec<u32> = v.slides()[i].frames.iter().map(|f| f.id).collect();
                for id in ids {
                    v.select_frames(vec![id]);
                    let Some((_, b)) = v.selected_boxes(host).into_iter().next() else {
                        continue;
                    };
                    for at in [center(&b), on_box(&b, 1., 1.), rotate_handle(&b, 1.)] {
                        v.select_frames(vec![id]);
                        if let Some(mut g) = press(&mut v, host, at, 1., false, false, 1) {
                            drag(&mut v, host, &mut g, (at.0 + 7., at.1 + 5.), true);
                            release(&mut v, host, g);
                        }
                    }
                    v.end_edit();
                }
            }
            let bytes = v
                .save()
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            SlidesView::open(&bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        }
        assert!(opened >= 4, "{opened}");
    }
}
