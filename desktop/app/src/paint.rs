use crate::document::Tab;
use gpui::*;
use office_engine::{
    display::Item,
    measure::{self, Measurer, Metrics},
    style::PaintStyle,
};
use std::rc::Rc;

pub struct Host(pub Rc<WindowTextSystem>);

pub fn face(family: &str, bold: bool, italic: bool) -> Font {
    let name = family
        .split(',')
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches(['"', '\'']);
    let name = match name {
        "Calibri" | "Calibri Light" => "Carlito",
        "Cambria" => "Caladea",
        "Arial" if cfg!(target_os = "linux") => "Liberation Sans",
        "Times New Roman" if cfg!(target_os = "linux") => "Liberation Serif",
        "Courier New" if cfg!(target_os = "linux") => "Liberation Mono",
        "" => "Carlito",
        _ => name,
    };
    let mut f = font(name.to_owned());
    if bold {
        f.weight = FontWeight::BOLD
    }
    if italic {
        f.style = FontStyle::Italic
    }
    f
}

fn shape(sys: &WindowTextSystem, f: Font, size: f64, text: &str, color: Rgba) -> ShapedLine {
    let text: SharedString = text.replace(['\n', '\r'], " ").into();
    let run = TextRun {
        len: text.len(),
        font: f,
        color: color.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    sys.shape_line(text, px(size as f32), &[run], None)
}
impl Measurer for Host {
    fn width(&mut self, f: &measure::Font, text: &str) -> f64 {
        f32::from(
            shape(
                &self.0,
                face(&f.family, f.bold, f.italic),
                f.px(),
                text,
                rgb(0),
            )
            .width,
        ) as f64
    }
    fn metrics(&mut self, f: &measure::Font) -> Metrics {
        let line = shape(
            &self.0,
            face(&f.family, f.bold, f.italic),
            f.px(),
            "Mg",
            rgb(0),
        );
        Metrics {
            ascent: f32::from(line.ascent).round() as f64,
            descent: f32::from(line.descent).abs().round() as f64,
            gap: 0.,
        }
    }
}
fn color(hex: &str) -> Rgba {
    Rgba::try_from(hex).unwrap_or(rgb(0x23252a))
}

pub(crate) struct Painter<'a> {
    pub window: &'a mut Window,
    pub cx: &'a mut App,
    pub origin: Point<Pixels>,
    pub scale: f64,
}
impl Painter<'_> {
    pub fn px(&self, n: f64) -> Pixels {
        px((n * self.scale) as f32)
    }
    pub fn point(&self, x: f64, y: f64) -> Point<Pixels> {
        self.origin + point(self.px(x), self.px(y))
    }
    pub fn rect(&mut self, x: f64, y: f64, w: f64, h: f64, c: Rgba) {
        self.window.paint_quad(fill(
            Bounds::new(self.point(x, y), size(self.px(w), self.px(h))),
            c,
        ))
    }
    // Only the four margins of the paper shadow are visible. Draw strips
    // instead of shading and then covering an entire page on every scroll.
    fn page_shadow(&mut self, w: f64, h: f64) {
        let unit = 1. / self.scale;
        // Alpha samples for the two offset shadows in word/pages.css.
        let side = [19, 11, 7, 5, 4, 3, 3, 2, 2, 1, 1, 1];
        let above = [9, 5, 3, 2, 2, 1, 1, 1, 0, 0, 0, 0];
        let below = [30, 22, 15, 10, 8, 7, 6, 5, 4, 3, 3, 2];
        for (i, alpha) in side.into_iter().enumerate() {
            let d = i as f64 * unit;
            self.rect(-d - unit, 0., unit, h, rgba(alpha));
            self.rect(w + d, 0., unit, h, rgba(alpha));
            if above[i] != 0 {
                self.rect(-d, -d - unit, w + 2. * d, unit, rgba(above[i]));
            }
            self.rect(-d, h + d, w + 2. * d, unit, rgba(below[i]));
        }
    }
    pub fn items(
        &mut self,
        items: &[Item],
        styles: &[PaintStyle],
        doc: &office_core::model::Document,
    ) {
        for item in items {
            match item {
                Item::Text {
                    x,
                    y,
                    s,
                    text,
                    w,
                    ws,
                    rtl,
                    ..
                } => {
                    let Some(style) = styles.get(*s as usize) else {
                        continue;
                    };
                    let Some((spec, family)) = style.font.split_once("px ") else {
                        continue;
                    };
                    let size = spec
                        .split_whitespace()
                        .last()
                        .and_then(|n| n.parse::<f64>().ok())
                        .unwrap_or(14.);
                    let f = face(family, spec.contains("bold"), spec.contains("italic"));
                    let ink = color(&style.color);
                    if let Some(bg) = &style.background {
                        self.rect(*x, y - size, *w, size * 1.2, color(bg));
                    }
                    // The engine supplies extra width for spaces on justified lines.
                    // Shape the full run otherwise, preserving ligatures and kerning.
                    let mut pen = if *rtl { x + w } else { *x };
                    for chunk in text.split_inclusive(|c| *ws != 0. && c == ' ') {
                        let line = shape(
                            self.window.text_system(),
                            f.clone(),
                            size * self.scale,
                            chunk,
                            ink,
                        );
                        let width = f32::from(line.width) as f64 / self.scale;
                        if *rtl {
                            pen -= width;
                        }
                        let mut pos = self.point(pen, *y - style.shift);
                        pos.y -= line.ascent;
                        let _ = line.paint(
                            pos,
                            line.ascent + line.descent,
                            TextAlign::Left,
                            None,
                            self.window,
                            self.cx,
                        );
                        if *rtl {
                            pen -= ws;
                        } else {
                            pen += width + ws;
                        }
                    }
                    if let Some(deco) = &style.decoration {
                        if deco.contains("underline") {
                            self.rect(*x, y + 1., *w, 1., ink);
                        }
                        if deco.contains("line-through") {
                            self.rect(*x, y - size * 0.3, *w, 1., ink);
                        }
                    }
                }
                Item::Rect {
                    x,
                    y,
                    w,
                    h,
                    fill: Some(c),
                } => self.rect(*x, *y, *w, *h, color(c)),
                Item::Line {
                    x1,
                    y1,
                    x2,
                    y2,
                    color: c,
                    w,
                    dash,
                } if matches!(*dash, "" | "solid") && (x1 == x2 || y1 == y2) => {
                    // A solid line along an axis, such as a gridline, is a thin
                    // rectangle. A quad skips the path's tessellation.
                    let (x, y, lw, lh) = if x1 == x2 {
                        (x1 - w / 2., y1.min(*y2), *w, (y2 - y1).abs())
                    } else {
                        (x1.min(*x2), y1 - w / 2., (x2 - x1).abs(), *w)
                    };
                    self.rect(x, y, lw, lh, color(c))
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
                    let mut line = PathBuilder::stroke(self.px(*w));
                    line.move_to(self.point(*x1, *y1));
                    line.line_to(self.point(*x2, *y2));
                    if let Ok(path) = line.build() {
                        self.window.paint_path(path, color(c));
                    }
                }
                Item::Group {
                    x,
                    y,
                    w,
                    h,
                    clip,
                    items,
                    ..
                } => {
                    let origin = self.point(*x, *y);
                    let mask = clip.then(|| ContentMask {
                        bounds: Bounds::new(origin, size(self.px(*w), self.px(*h))),
                    });
                    let scale = self.scale;
                    let cx = &mut *self.cx;
                    self.window.with_content_mask(mask, |window| {
                        Painter {
                            window,
                            cx,
                            origin,
                            scale,
                        }
                        .items(items, styles, doc)
                    });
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
                    let origin = self.point(*x, *y);
                    let k = self.scale;
                    let at =
                        |a: f64, b: f64| origin + point(px((a * k) as f32), px((b * k) as f32));
                    for (c, width) in [(fill, None), (stroke, Some(*sw))] {
                        let Some(c) = c else { continue };
                        let mut path = if let Some(n) = width {
                            PathBuilder::stroke(self.px(n))
                        } else {
                            PathBuilder::fill()
                        };
                        for segment in SimplifyingPathParser::from(d.as_str()) {
                            match segment {
                                Ok(MoveTo { x, y }) => path.move_to(at(x, y)),
                                Ok(LineTo { x, y }) => path.line_to(at(x, y)),
                                Ok(Quadratic { x1, y1, x, y }) => {
                                    path.curve_to(at(x, y), at(x1, y1))
                                }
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
                            self.window.paint_path(path, color(c));
                        }
                    }
                }
                Item::Image {
                    x,
                    y,
                    w,
                    h,
                    media,
                    crop,
                    ..
                } => {
                    let Some(m) = doc.media(media) else { continue };
                    let Ok(bytes) = doc.media_bytes(media) else {
                        continue;
                    };
                    let image = match m.content_type.as_str() {
                        "image/x-emf" | "image/x-wmf" | "image/emf" | "image/wmf" => {
                            let Ok(drawing) = office_images_wasm::convert_metafile_bytes(&bytes)
                            else {
                                continue;
                            };
                            Image::from_bytes(ImageFormat::Svg, drawing.svg)
                        }
                        mime => {
                            let Some(format) = ImageFormat::from_mime_type(mime) else {
                                continue;
                            };
                            Image::from_bytes(format, bytes.to_vec())
                        }
                    };
                    self.image(
                        std::sync::Arc::new(image),
                        *x,
                        *y,
                        *w,
                        *h,
                        crop.unwrap_or_default(),
                    );
                }
                _ => {}
            }
        }
    }
}

impl Tab {
    pub fn paint(&mut self, b: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let mut host = Host(window.text_system().clone());
        let z = self.zoom;
        let width = f32::from(b.size.width) as f64 / z;
        let height = f32::from(b.size.height) as f64 / z;
        let mut p = Painter {
            window,
            cx,
            origin: b.origin,
            scale: z,
        };
        let select = rgba(0x4184ed50);
        let caret = rgb(0x2462cd);
        // Workspace lays out the active Word document before painting.
        self.caret_rect = None;
        self.refresh_comment_marks();
        let active_comment = self.active_comment.clone();
        let blink_on = self.caret_visible();
        let frame = self.image_frame(&mut host, width * z);
        let v = &mut self.doc;
        let overlay = v.overlay(&mut host);
        // A selected picture shows its frame, not its line's selection band.
        let rects: &[_] = if overlay.image.is_some() {
            &[]
        } else {
            &overlay.rects
        };
        let sizes = v.page_sizes();
        let total = sizes.iter().map(|(_, h)| h + 16. / z).sum::<f64>() + 72. / z;
        self.left = self.left.clamp(
            0.,
            (sizes.iter().map(|s| s.0).fold(0., f64::max) + 48. / z - width).max(0.),
        );
        self.scroll = self.scroll.clamp(0., (total - height).max(0.));
        let mut top = 24. / z - self.scroll;
        for (i, (w, h)) in sizes.into_iter().enumerate() {
            if top > height {
                break;
            }
            if top + h > 0. {
                p.origin =
                    b.origin + point(p.px(((width - w) / 2.).max(24. / z) - self.left), p.px(top));
                p.page_shadow(w, h);
                p.rect(0., 0., w, h, rgb(0xffffff));
                let page = v.paint(&mut host, i);
                self.styles.extend(v.new_styles());
                p.items(&page.items, &self.styles, &v.doc);
                for (page, x, y, w, h, set, id) in &overlay.marks {
                    if *page != i {
                        continue;
                    }
                    if set == crate::word_comments::SET {
                        // Main's comment highlights, stronger for the active thread.
                        let active = active_comment.as_deref() == Some(id.as_str());
                        p.rect(
                            *x,
                            *y,
                            *w,
                            *h,
                            rgba(if active { 0xffa6008c } else { 0xffc4004d }),
                        );
                    } else if set == "search" {
                        p.rect(*x, *y, *w, *h, rgba(0xffd23f8c));
                    } else if set == crate::word_spelling::SET {
                        p.squiggle(*x, *y + *h, *w);
                    }
                }
                for &(page, x, y, w, h) in rects {
                    if page == i {
                        p.rect(x, y, w, h, select);
                    }
                }
                if let Some((page, x, y, h)) = overlay.caret
                    && page == i
                {
                    self.caret_rect = Some(Bounds::new(p.point(x, y), size(px(1.), p.px(h))));
                    // The caret hides while text or a picture is selected.
                    if overlay.rects.is_empty() && overlay.image.is_none() && blink_on {
                        p.rect(x - 0.75 / z, y, 1.5 / z, h, caret);
                    }
                }
            }
            top += h + 16. / z;
        }
        if let Some((_, x, y, w, h)) = frame {
            p.origin = b.origin;
            p.scale = 1.;
            p.outline(x, y, w, h);
            for (cx, cy) in [(x, y), (x + w, y), (x, y + h), (x + w, y + h)] {
                p.rect(cx - 5.25, cy - 5.25, 10.5, 10.5, rgb(0x316ada));
                p.rect(cx - 3.75, cy - 3.75, 7.5, 7.5, rgb(0xffffff));
            }
        }
    }
}
pub fn math_font() -> Vec<u8> {
    let mut data = include_bytes!(concat!(env!("OUT_DIR"), "/math.otf.br")).as_slice();
    let mut font = Vec::new();
    brotli_decompressor::BrotliDecompress(&mut data, &mut font).expect("bundled math font");
    font
}

pub fn add_fonts(cx: &App) {
    let faces: &[&[u8]] = &[
        include_bytes!("../assets/inter-latin-wght-normal.woff2"),
        include_bytes!("../../../src/engine/fonts/Carlito-Regular.woff2"),
        include_bytes!("../../../src/engine/fonts/Carlito-Bold.woff2"),
        include_bytes!("../../../src/engine/fonts/Carlito-Italic.woff2"),
        include_bytes!("../../../src/engine/fonts/Carlito-BoldItalic.woff2"),
        include_bytes!("../../../src/engine/fonts/Caladea-Regular.woff2"),
        include_bytes!("../../../src/engine/fonts/Caladea-Bold.woff2"),
        include_bytes!("../../../src/engine/fonts/Caladea-Italic.woff2"),
        include_bytes!("../../../src/engine/fonts/Caladea-BoldItalic.woff2"),
        #[cfg(target_os = "linux")]
        include_bytes!("../../../src/engine/fonts/LiberationSans-Regular.woff2"),
        #[cfg(target_os = "linux")]
        include_bytes!("../../../src/engine/fonts/LiberationSans-Bold.woff2"),
        #[cfg(target_os = "linux")]
        include_bytes!("../../../src/engine/fonts/LiberationSans-Italic.woff2"),
        #[cfg(target_os = "linux")]
        include_bytes!("../../../src/engine/fonts/LiberationSans-BoldItalic.woff2"),
        #[cfg(target_os = "linux")]
        include_bytes!("../../../src/engine/fonts/LiberationSerif-Regular.woff2"),
        #[cfg(target_os = "linux")]
        include_bytes!("../../../src/engine/fonts/LiberationSerif-Bold.woff2"),
        #[cfg(target_os = "linux")]
        include_bytes!("../../../src/engine/fonts/LiberationSerif-Italic.woff2"),
        #[cfg(target_os = "linux")]
        include_bytes!("../../../src/engine/fonts/LiberationSerif-BoldItalic.woff2"),
        #[cfg(target_os = "linux")]
        include_bytes!("../../../src/engine/fonts/LiberationMono-Regular.woff2"),
        #[cfg(target_os = "linux")]
        include_bytes!("../../../src/engine/fonts/LiberationMono-Bold.woff2"),
        #[cfg(target_os = "linux")]
        include_bytes!("../../../src/engine/fonts/LiberationMono-Italic.woff2"),
        #[cfg(target_os = "linux")]
        include_bytes!("../../../src/engine/fonts/LiberationMono-BoldItalic.woff2"),
    ];
    let fonts = faces
        .iter()
        .map(|b| std::borrow::Cow::Owned(wuff::decompress_woff2(b).expect("bundled font")))
        .collect();
    cx.text_system()
        .add_fonts(fonts)
        .expect("register Office fonts");
}

impl Painter<'_> {
    /// A red wavy line ending at `bottom`, as main draws under misspelled words.
    fn squiggle(&mut self, x: f64, bottom: f64, w: f64) {
        let unit = 1. / self.scale;
        let mut line = PathBuilder::stroke(px(1.));
        let (top, low) = (bottom - 2.5 * unit, bottom - 0.5 * unit);
        line.move_to(self.point(x, low));
        let mut at = x;
        let mut up = true;
        while at < x + w {
            at = (at + 1.5 * unit).min(x + w);
            line.line_to(self.point(at, if up { top } else { low }));
            up = !up;
        }
        if let Ok(path) = line.build() {
            self.window.paint_path(path, rgb(0xe5484d));
        }
    }
    pub fn image(
        &mut self,
        image: std::sync::Arc<Image>,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        crop: [f64; 4],
    ) {
        if let Some(data) = image.use_render_image(self.window, self.cx) {
            let bounds = Bounds::new(self.point(x, y), size(self.px(w), self.px(h)));
            let [l, t, r, b] = crop;
            let iw = w / (1. - l - r).max(0.01);
            let ih = h / (1. - t - b).max(0.01);
            let full = Bounds::new(
                self.point(x - l * iw, y - t * ih),
                size(self.px(iw), self.px(ih)),
            );
            let _ = self
                .window
                .paint_image(bounds, full, Default::default(), data, 0, false);
        }
    }
    pub fn outline(&mut self, x: f64, y: f64, w: f64, h: f64) {
        self.outline_color(x, y, w, h, rgb(0x316ada))
    }
    pub fn outline_color(&mut self, x: f64, y: f64, w: f64, h: f64, c: Rgba) {
        let d = 1.5 / self.scale;
        for (x, y, w, h) in [
            (x, y, w, d),
            (x, y, d, h),
            (x + w, y, d, h),
            (x, y + h, w + d, d),
        ] {
            self.rect(x, y, w, h, c)
        }
    }
    /// A dashed outline, as the fill handle's preview is drawn.
    pub fn dashed(&mut self, x: f64, y: f64, w: f64, h: f64) {
        let (d, dash) = (1. / self.scale, 4. / self.scale);
        let c = rgb(0x316ada);
        let mut i = 0.;
        while i < w {
            let len = dash.min(w - i);
            self.rect(x + i, y, len, d, c);
            self.rect(x + i, y + h, len, d, c);
            i += 2. * dash
        }
        let mut j = 0.;
        while j < h {
            let len = dash.min(h - j);
            self.rect(x, y + j, d, len, c);
            self.rect(x + w, y + j, d, len, c);
            j += 2. * dash
        }
    }
    pub fn label(&mut self, x: f64, y: f64, text: &str) {
        let line = shape(
            self.window.text_system(),
            font("Arial"),
            11.,
            text,
            rgb(0x62646b),
        );
        let size = line.ascent + line.descent;
        let pos = self.point(x, y) - point(line.width / 2., size / 2.);
        let _ = line.paint(pos, size, TextAlign::Center, None, self.window, self.cx);
    }
}
use crate::{Model, Native};

impl Native {
    pub fn pointer(
        &mut self,
        position: Point<Pixels>,
        down: Option<&MouseDownEvent>,
        host: &mut Host,
    ) -> bool {
        let pos = position - self.origin;
        let (x, y) = (
            f32::from(pos.x) as f64 / self.zoom,
            f32::from(pos.y) as f64 / self.zoom,
        );
        let extend = down.is_none_or(|e| e.modifiers.shift);
        let double = down.is_some_and(|e| e.click_count > 1);
        if let Model::Slides(v) = &mut self.model {
            {
                if let Some(event) = down {
                    self.drag = None;
                    if let Some(id) = v.press(host, x, y, extend) {
                        if v.selection().editing.is_some() {
                            v.text_click(host, x, y, extend, event.click_count as u32)
                        } else if double {
                            v.begin_edit(host, id, Some((x, y)));
                        } else {
                            self.drag = Some((x, y))
                        }
                    }
                } else if v.selection().editing.is_some() {
                    v.text_click(host, x, y, true, 1)
                } else if let Some((a, b)) = self.drag {
                    let ids = v.selection().frames.clone();
                    v.move_frames(host, &ids, x - a, y - b);
                    self.drag = Some((x, y))
                }
            }
        }
        false
    }
    pub fn paint(&mut self, b: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let mut host = Host(window.text_system().clone());
        let (width, height) = (
            f32::from(b.size.width) as f64,
            f32::from(b.size.height) as f64,
        );
        let mut p = Painter {
            window,
            cx,
            origin: b.origin,
            scale: self.zoom,
        };
        if let Model::Slides(v) = &mut self.model {
            {
                let (w, h) = v.size();
                if self.fit {
                    self.zoom = ((width - 72.) / w).min((height - 80.) / h).clamp(0.1, 4.)
                }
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
                        BoxShadow::new(px(0.), px(14.), rgba(0x0000002e).into())
                            .blur_radius(px(36.)),
                    ],
                );
                p.rect(0., 0., w, h, rgb(0xffffff));
                let scene = v.paint(&mut host, v.selection().active);
                self.styles.extend(v.new_styles());
                p.items(&scene.items, &self.styles, &v.doc);
                for (_, b) in v.selected_boxes(&mut host) {
                    p.outline(b.x, b.y, b.w, b.h)
                }
                if let Some(t) = v.text_overlay(&mut host) {
                    for (x, y, w, h) in t.rects {
                        p.rect(x, y, w, h, rgba(0x4184ed50))
                    }
                    if let Some((x, y, h)) = t.caret {
                        p.rect(x, y, 1.5 / z, h, rgb(0x2462cd))
                    }
                }
            }
        }
    }
}

impl Native {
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
        let mut painter = Painter {
            window,
            cx,
            origin,
            scale,
        };
        painter.rect(0., 0., scene.width, scene.height, rgb(0xffffff));
        painter.items(&scene.items, &self.styles, &deck.doc);
    }
}

#[cfg(test)]
mod font_tests {
    #[test]
    fn svg_text_uses_a_real_face_and_supports_mixed_runs() {
        let renderer = gpui::SvgRenderer::new(std::sync::Arc::new(()));
        let font = gpui::SvgTextFont {
            family: "Missing Writan Test Typeface, sans-serif",
            weight: "400",
            size: 16.,
            style: "normal",
        };
        let measure = |text| renderer.measure_text_width(text, &font).unwrap();
        let one = measure("W");
        assert!(one.is_finite() && one > 0.);
        assert!(measure("Word Δ العربية 日本") > one);
        assert_eq!(measure("W"), one);
    }

    #[test]
    fn math_font_is_lossless() {
        assert_eq!(
            blake3::hash(&super::math_font()),
            blake3::hash(include_bytes!(
                "../../../src/engine/fonts/math/latinmodern-math.otf"
            ))
        );
    }
}
