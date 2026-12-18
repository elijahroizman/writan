use crate::document::Tab;
use gpui::*;
use office_engine::{
    display::Item,
    measure::{self, Measurer, Metrics},
    style::PaintStyle,
};
use std::rc::Rc;

#[path = "word_dark.rs"]
pub mod dark;
use dark::Role;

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
    Rgba::try_from(hex)
        .ok()
        .or_else(|| css_rgba(hex))
        .unwrap_or(rgb(0x23252a))
}

/// `rgb(r, g, b)` and `rgba(r, g, b, a)`, as the engines write colors that are see-through.
fn css_rgba(s: &str) -> Option<Rgba> {
    let s = s.trim();
    let inner = s
        .strip_prefix("rgba(")
        .or_else(|| s.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let parts = inner
        .split(',')
        .map(|p| p.trim().parse::<f32>().ok())
        .collect::<Option<Vec<_>>>()?;
    let [r, g, b] = [*parts.first()?, *parts.get(1)?, *parts.get(2)?];
    Some(Rgba {
        r: r / 255.,
        g: g / 255.,
        b: b / 255.,
        a: parts.get(3).copied().unwrap_or(1.),
    })
}

/// A two-color `linear-gradient(90deg, #a 0%, #b 100%)`, as the sheet engine fills data bars.
fn gradient(s: &str) -> Option<Background> {
    let inner = s
        .trim()
        .strip_prefix("linear-gradient(")?
        .strip_suffix(')')?;
    // Split on the commas between arguments, not those inside rgba().
    let (mut args, mut depth, mut from) = (vec![], 0, 0);
    for (i, ch) in inner.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                args.push(inner[from..i].trim());
                from = i + 1
            }
            _ => {}
        }
    }
    args.push(inner[from..].trim());
    let [angle, a, b] = args[..] else {
        return None;
    };
    let angle = angle.strip_suffix("deg")?.trim().parse::<f32>().ok()?;
    let stop = |arg: &str| {
        let (c, at) = arg.rsplit_once(' ')?;
        let at = at.strip_suffix('%')?.parse::<f32>().ok()? / 100.;
        let c = Rgba::try_from(c.trim()).ok().or_else(|| css_rgba(c))?;
        Some(linear_color_stop(c, at))
    };
    Some(linear_gradient(angle, stop(a)?, stop(b)?))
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
        self.items_on(items, styles, doc, false)
    }
    /// `items`, with their colors mapped for a dark page when `dark`.
    pub fn items_on(
        &mut self,
        items: &[Item],
        styles: &[PaintStyle],
        doc: &office_core::model::Document,
        dark: bool,
    ) {
        let tint = |c: Rgba, role| if dark { dark::map(c, role) } else { c };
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
                    let ink = tint(color(&style.color), Role::Ink);
                    if let Some(bg) = &style.background {
                        self.rect(*x, y - size, *w, size * 1.2, tint(color(bg), Role::Fill));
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
                } => match c.starts_with("linear-gradient(").then(|| gradient(c)) {
                    Some(Some(g)) => self.window.paint_quad(fill(
                        Bounds::new(self.point(*x, *y), size(self.px(*w), self.px(*h))),
                        g,
                    )),
                    _ => self.rect(*x, *y, *w, *h, tint(color(c), Role::Fill)),
                },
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
                    self.rect(x, y, lw, lh, tint(color(c), Role::Ink))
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
                        self.window.paint_path(path, tint(color(c), Role::Ink));
                    }
                }
                Item::Group { rot, fh, fv, .. } if *rot != 0. || *fh || *fv => {
                    // Flattening loses which items are a chart's, so a group
                    // with a chart in it has its other shapes mapped first.
                    if dark && dark::has_chart(item) {
                        let mut mapped = item.clone();
                        dark::recolor(std::slice::from_mut(&mut mapped));
                        let flat = crate::paint_transform::flatten_group(&mapped);
                        self.items(&flat, styles, doc)
                    } else {
                        let flat = crate::paint_transform::flatten_group(item);
                        self.items_on(&flat, styles, doc, dark)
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
                    // A chart keeps its real colors.
                    let dark = dark && !dark::chart(item);
                    self.window.with_content_mask(mask, |window| {
                        Painter {
                            window,
                            cx,
                            origin,
                            scale,
                        }
                        .items_on(items, styles, doc, dark)
                    });
                }
                Item::Path {
                    x,
                    y,
                    d,
                    fill,
                    stroke,
                    sw,
                    ink,
                    ..
                } => {
                    use svgtypes::{SimplePathSegment::*, SimplifyingPathParser};
                    let origin = self.point(*x, *y);
                    let k = self.scale;
                    let at =
                        |a: f64, b: f64| origin + point(px((a * k) as f32), px((b * k) as f32));
                    // An equation's glyphs are text.
                    let fill_role = if *ink { Role::Ink } else { Role::Fill };
                    for (c, width, role) in
                        [(fill, None, fill_role), (stroke, Some(*sw), Role::Ink)]
                    {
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
                            self.window.paint_path(path, tint(color(c), role));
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
    /// Draws the pages on screen, dark in dark mode unless `real_pages`.
    pub fn paint(
        &mut self,
        b: Bounds<Pixels>,
        real_pages: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        let dark = dark::on(window.appearance(), real_pages);
        dark::follow_appearance(window);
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
        // On a dark page, as main draws them: the selection is the accent at
        // 38%, the caret the page's ink and focus mode's veil the page at 70%.
        let (paper, select, caret, veil_color) = if dark {
            (
                dark::rgba(dark::PAGE, 1.),
                rgba(0x4f8cff61),
                dark::rgba(dark::INK, 1.),
                dark::rgba(dark::PAGE, 0.7),
            )
        } else {
            (
                rgb(0xffffff),
                rgba(0x4184ed50),
                rgb(0x2462cd),
                rgba(crate::ui::word_focus::VEIL),
            )
        };
        // Workspace lays out the active Word document before painting.
        self.caret_rect = None;
        self.refresh_comment_marks();
        let active_comment = self.active_comment.clone();
        let blink_on = self.caret_visible();
        let frame = self.image_frame(&mut host, width * z);
        // Everyone else's carets and selections while the document is shared, as on main.
        let places: Vec<(u32, String, serde_json::Value)> = self
            .sharing
            .as_ref()
            .map(|l| {
                l.places()
                    .into_iter()
                    .map(|p| (p.color, p.name.to_owned(), p.at.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let v = &mut self.doc;
        let remote: Vec<_> = places
            .into_iter()
            .map(|(color, name, at)| (color, name, v.remote_overlay(&mut host, &at)))
            .collect();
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
        let (low, high) = crate::ui::word_focus::scroll_range(total, height, self.focus.typewriter);
        self.scroll = self.scroll.clamp(low, high);
        let veil = self.focus.veil;
        let mut top = 24. / z - self.scroll;
        for (i, (w, h)) in sizes.into_iter().enumerate() {
            if top > height {
                break;
            }
            if top + h > 0. {
                p.origin =
                    b.origin + point(p.px(((width - w) / 2.).max(24. / z) - self.left), p.px(top));
                p.page_shadow(w, h);
                p.rect(0., 0., w, h, paper);
                let page = v.paint(&mut host, i);
                self.styles.extend(v.new_styles());
                p.items_on(&page.items, &self.styles, &v.doc, dark);
                if veil {
                    for (x, y, vw, vh) in crate::ui::word_focus::veils(i, w, h, &overlay) {
                        p.rect(x, y, vw, vh, veil_color);
                    }
                }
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
                for (color, name, o) in &remote {
                    for &(page, x, y, w, h) in &o.rects {
                        if page == i {
                            p.rect(x, y, w, h, rgba(color << 8 | 0x38));
                        }
                    }
                    if let Some((page, x, y, h)) = o.caret
                        && page == i
                    {
                        p.rect(x - 1. / z, y, 2. / z, h, rgb(*color));
                        p.peer_label(x, y, name, *color);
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
        if let Some(crop) = &self.crop
            && let Some((ox, oy)) = self.page_origin(crop.page, width * z)
        {
            p.origin = b.origin + point(px(ox as f32), px(oy as f32));
            p.scale = z;
            crate::word_crop::paint(&mut p, crop, &self.styles, &self.doc.doc);
        } else if let Some((_, x, y, w, h)) = frame {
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
    /// A shared document's peer name over their caret, in their color.
    pub fn peer_label(&mut self, x: f64, y: f64, name: &str, color: u32) {
        let line = shape(
            self.window.text_system(),
            font("Inter"),
            11.,
            name,
            rgb(0xffffff),
        );
        let (w, h) = (line.width + px(8.), line.ascent + line.descent + px(2.));
        let at = self.point(x, y) - point(px(1.), h);
        self.window
            .paint_quad(fill(Bounds::new(at, size(w, h)), rgb(color)).corner_radii(px(3.)));
        let _ = line.paint(
            at + point(px(4.), px(1.)),
            line.ascent + line.descent,
            TextAlign::Left,
            None,
            self.window,
            self.cx,
        );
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
#[cfg(test)]
mod color_tests {
    #[test]
    fn data_bar_gradients_and_see_through_colors_parse() {
        let c = super::color("rgba(255, 0, 0, 0.5)");
        assert_eq!((c.r, c.g, c.b, c.a), (1., 0., 0., 0.5));
        assert_eq!(super::color("rgb(0, 255, 0)").g, 1.);
        // As crates/office-sheets fills a data bar.
        assert!(super::gradient("linear-gradient(90deg, #638ec6 0%, #e7eef6 100%)").is_some());
        assert!(
            super::gradient("linear-gradient(90deg, rgba(1, 2, 3, 0.5) 0%, #fff 100%)").is_some()
        );
        assert!(super::gradient("linear-gradient(red, blue)").is_none());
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
