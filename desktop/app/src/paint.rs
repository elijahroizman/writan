use crate::document::Tab;
use gpui::*;
use office_engine::{
    display::Item,
    measure::{self, Measurer, Metrics},
    style::PaintStyle,
};
use std::rc::Rc;

pub struct Host(pub Rc<WindowTextSystem>);

fn face(family: &str, bold: bool, italic: bool) -> Font {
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

struct Painter<'a> {
    window: &'a mut Window,
    cx: &'a mut App,
    origin: Point<Pixels>,
    scale: f64,
}
impl Painter<'_> {
    fn px(&self, n: f64) -> Pixels {
        px((n * self.scale) as f32)
    }
    fn point(&self, x: f64, y: f64) -> Point<Pixels> {
        self.origin + point(self.px(x), self.px(y))
    }
    fn rect(&mut self, x: f64, y: f64, w: f64, h: f64, c: Rgba) {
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
    fn items(&mut self, items: &[Item], styles: &[PaintStyle], doc: &office_core::model::Document) {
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
                    let image = std::sync::Arc::new(image);
                    if let Some(data) = image.use_render_image(self.window, self.cx) {
                        let bounds =
                            Bounds::new(self.point(*x, *y), size(self.px(*w), self.px(*h)));
                        let [l, t, r, b] = crop.unwrap_or_default();
                        let iw = w / (1. - l - r).max(0.01);
                        let ih = h / (1. - t - b).max(0.01);
                        let full = Bounds::new(
                            self.point(x - l * iw, y - t * ih),
                            size(self.px(iw), self.px(ih)),
                        );
                        let _ = self.window.paint_image(
                            bounds,
                            full,
                            Default::default(),
                            data,
                            0,
                            false,
                        );
                    }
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

fn index_at(n: u32, at: f64, edge: impl Fn(u32) -> f64) -> u32 {
    let (mut lo, mut hi) = (0, n);
    while lo + 1 < hi {
        let mid = lo + (hi - lo) / 2;
        if edge(mid) <= at { lo = mid } else { hi = mid }
    }
    lo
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
    fn outline(&mut self, x: f64, y: f64, w: f64, h: f64) {
        let d = 1.5 / self.scale;
        for (x, y, w, h) in [
            (x, y, w, d),
            (x, y, d, h),
            (x + w, y, d, h),
            (x, y + h, w + d, d),
        ] {
            self.rect(x, y, w, h, rgb(0x316ada))
        }
    }
    fn label(&mut self, x: f64, y: f64, text: &str) {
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
use office_core::model::Range as Cells;

#[derive(Clone, Copy)]
pub enum SheetDrag {
    Fill {
        source: Cells,
        target: Cells,
    },
    Row {
        index: u32,
        edge: f64,
    },
    Column {
        index: u32,
        edge: f64,
    },
    Rows(u32),
    Columns(u32),
    Chart {
        index: usize,
        dx: f64,
        dy: f64,
        width: f64,
        height: f64,
        x: f64,
        y: f64,
        resize: bool,
    },
}

pub(crate) fn fill_target(source: Cells, (row, col): (u32, u32)) -> Cells {
    let mut target = source;
    let dr = source
        .start
        .row
        .saturating_sub(row)
        .max(row.saturating_sub(source.end.row));
    let dc = source
        .start
        .col
        .saturating_sub(col)
        .max(col.saturating_sub(source.end.col));
    if dr >= dc {
        target.start.row = target.start.row.min(row);
        target.end.row = target.end.row.max(row);
    } else {
        target.start.col = target.start.col.min(col);
        target.end.col = target.end.col.max(col);
    }
    target
}

impl Native {
    pub fn reveal_cell(&mut self, viewport: Size<Pixels>) {
        let Model::Sheet(s) = &mut self.model else {
            return;
        };
        let sel = s.selection();
        let (r, c) = sel.focus;
        let g = s.grid(sel.sheet);
        let width = (f32::from(viewport.width) as f64 - 46.) / self.zoom;
        let height = (f32::from(viewport.height) as f64 - 24.) / self.zoom;
        self.offset.0 = self.offset.0.max(g.x(c + 1) - width).min(g.x(c)).max(0.);
        self.offset.1 = self.offset.1.max(g.y(r + 1) - height).min(g.y(r)).max(0.);
    }
    // Commit once on release, so dragging a resize handle is a single undo.
    pub fn finish_sheet_drag(&mut self) -> bool {
        let Some(drag) = self.sheet_drag.take() else {
            return false;
        };
        let Model::Sheet(v) = &mut self.model else {
            return false;
        };
        let sheet = v.selection().sheet;
        match drag {
            SheetDrag::Fill { source, target } => {
                if source != target {
                    v.autofill(sheet, source, target);
                }
            }
            SheetDrag::Column { index, edge } => {
                let width = (edge - v.grid(sheet).x(index)).clamp(4., 1800.);
                if (width - v.grid(sheet).width(index)).abs() > 0.01 {
                    v.set_column_width(sheet, index, Some(width));
                }
            }
            SheetDrag::Row { index, edge } => {
                let height = (edge - v.grid(sheet).y(index)).clamp(4., 545.);
                if (height - v.grid(sheet).height(index)).abs() > 0.01 {
                    v.set_row_height(sheet, index, Some(height));
                }
            }
            SheetDrag::Chart {
                index,
                x,
                y,
                width,
                height,
                ..
            } => {
                if let Some(anchor) = v.sheets()[sheet].charts.get(index).map(|c| c.anchor)
                    && v.grid(sheet).chart_rect(&anchor) != (x, y, width, height)
                {
                    v.move_chart(sheet, index, x, y, width, height);
                }
            }
            _ => {}
        }
        true
    }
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
        match &mut self.model {
            Model::Sheet(s) => {
                let sel = s.selection();
                let g = s.grid(sel.sheet);
                let next = (
                    index_at(g.rows, y, |i| g.y(i)),
                    index_at(g.cols, x, |i| g.x(i)),
                );
                let (rows, cols) = (g.rows, g.cols);
                if down.is_none()
                    && let Some(drag) = &mut self.sheet_drag
                {
                    match drag {
                        SheetDrag::Fill { source, target } => *target = fill_target(*source, next),
                        SheetDrag::Column { edge, .. } => *edge = x,
                        SheetDrag::Row { edge, .. } => *edge = y,
                        SheetDrag::Rows(start) => {
                            s.select(sel.sheet, (*start, 0), (next.0, cols.saturating_sub(1)))
                        }
                        SheetDrag::Columns(start) => {
                            s.select(sel.sheet, (0, *start), (rows.saturating_sub(1), next.1))
                        }
                        SheetDrag::Chart {
                            x: a,
                            y: b,
                            dx,
                            dy,
                            resize,
                            width,
                            height,
                            ..
                        } => {
                            if *resize {
                                *width = (x - *a).max(48.);
                                *height = (y - *b).max(32.)
                            } else {
                                *a = (x - *dx).max(0.);
                                *b = (y - *dy).max(0.)
                            }
                        }
                    }
                    return false;
                }
                if down.is_some() {
                    self.sheet_drag = None;
                    self.chart = None;
                    let margin = 4. / self.zoom;
                    let row_header = x < self.offset.0;
                    let col_header = y < self.offset.1;
                    if row_header && col_header {
                        s.select(
                            sel.sheet,
                            (0, 0),
                            (rows.saturating_sub(1), cols.saturating_sub(1)),
                        );
                        return false;
                    }
                    if col_header {
                        let edge = if (x - g.x(next.1)).abs() < margin && next.1 > 0 {
                            next.1
                        } else {
                            next.1 + 1
                        };
                        if (x - g.x(edge)).abs() < margin {
                            if double {
                                s.set_column_width(sel.sheet, edge - 1, None)
                            } else {
                                self.sheet_drag = Some(SheetDrag::Column {
                                    index: edge - 1,
                                    edge: g.x(edge),
                                })
                            }
                        } else {
                            let start = if extend { sel.anchor.1 } else { next.1 };
                            self.sheet_drag = Some(SheetDrag::Columns(start));
                            s.select(sel.sheet, (0, start), (rows.saturating_sub(1), next.1))
                        }
                        return false;
                    }
                    if row_header {
                        let edge = if (y - g.y(next.0)).abs() < margin && next.0 > 0 {
                            next.0
                        } else {
                            next.0 + 1
                        };
                        if (y - g.y(edge)).abs() < margin {
                            if double {
                                s.set_row_height(sel.sheet, edge - 1, None)
                            } else {
                                self.sheet_drag = Some(SheetDrag::Row {
                                    index: edge - 1,
                                    edge: g.y(edge),
                                })
                            }
                        } else {
                            let start = if extend { sel.anchor.0 } else { next.0 };
                            self.sheet_drag = Some(SheetDrag::Rows(start));
                            s.select(sel.sheet, (start, 0), (next.0, cols.saturating_sub(1)))
                        }
                        return false;
                    }
                    let source = sel.range();
                    if (g.x(source.end.col + 1) - x).abs() <= margin
                        && (g.y(source.end.row + 1) - y).abs() <= margin
                    {
                        if double {
                            s.autofill_double_click(sel.sheet, source);
                        } else {
                            self.sheet_drag = Some(SheetDrag::Fill {
                                source,
                                target: source,
                            })
                        }
                        return false;
                    }
                    for index in (0..s.sheets()[sel.sheet].charts.len()).rev() {
                        let anchor = s.sheets()[sel.sheet].charts[index].anchor;
                        let (a, b, width, height) = s.grid(sel.sheet).chart_rect(&anchor);
                        if (a..=a + width).contains(&x) && (b..=b + height).contains(&y) {
                            self.chart = Some(index);
                            self.sheet_drag = Some(SheetDrag::Chart {
                                index,
                                dx: x - a,
                                dy: y - b,
                                width,
                                height,
                                x: a,
                                y: b,
                                resize: x > a + width - 12. / self.zoom
                                    && y > b + height - 12. / self.zoom,
                            });
                            return false;
                        }
                    }
                }
                s.select(sel.sheet, if extend { sel.anchor } else { next }, next);
                return double;
            }
            Model::Slides(v) => {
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
            _ => {}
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
        match &mut self.model {
            Model::Sheet(s) => {
                let sel = s.selection();
                let sheet = sel.sheet;
                let g = s.grid(sheet);
                let z = self.zoom;
                let (w, h) = ((width - 46.) / z, (height - 24.) / z);
                let x = self.offset.0.clamp(0., (g.x(g.cols) - w).max(0.));
                let y = self.offset.1.clamp(0., (g.y(g.rows) - h).max(0.));
                self.offset = (x, y);
                let c0 = index_at(g.cols, x, |i| g.x(i));
                let c1 = index_at(g.cols, x + w, |i| g.x(i)) + 1;
                let r0 = index_at(g.rows, y, |i| g.y(i));
                let r1 = index_at(g.rows, y + h, |i| g.y(i)) + 1;
                self.origin = p.point(46. / z - x, 24. / z - y);
                p.origin = self.origin;
                let scene = s.paint(&mut host, sheet, r0, r1, c0, c1);
                self.styles.extend(s.new_styles());
                p.items(&scene.items, &self.styles, s.doc());
                let range = sel.range();
                let g = s.grid(sheet);
                let (a, b) = (g.x(range.start.col), g.y(range.start.row));
                let (sw, sh) = (g.x(range.end.col + 1) - a, g.y(range.end.row + 1) - b);
                p.rect(a, b, sw, sh, rgba(0x4084ed18));
                p.outline(a, b, sw, sh);
                let handle = 7. / z;
                p.rect(
                    a + sw - handle / 2.,
                    b + sh - handle / 2.,
                    handle,
                    handle,
                    rgb(0x316ada),
                );
                if let Some(SheetDrag::Fill { target, .. }) = self.sheet_drag {
                    let (a, b) = (g.x(target.start.col), g.y(target.start.row));
                    p.outline(
                        a,
                        b,
                        g.x(target.end.col + 1) - a,
                        g.y(target.end.row + 1) - b,
                    )
                }
                for index in 0..s.sheets()[sheet].charts.len() {
                    let anchor = s.sheets()[sheet].charts[index].anchor;
                    let (a, b, cw, ch) = match self.sheet_drag {
                        Some(SheetDrag::Chart {
                            index: j,
                            x,
                            y,
                            width,
                            height,
                            ..
                        }) if j == index => (x, y, width, height),
                        _ => s.grid(sheet).chart_rect(&anchor),
                    };
                    if a + cw < x || a > x + w || b + ch < y || b > y + h {
                        continue;
                    }
                    p.rect(a, b, cw, ch, rgb(0xffffff));
                    if let Some((item, styles)) = office_slides::view::paint_sheet_chart(
                        &mut host,
                        s.doc(),
                        s.sheets(),
                        &s.sheets()[sheet].charts[index],
                        cw,
                        ch,
                    ) {
                        p.origin = p.point(a, b);
                        p.items(&[item], &styles, s.doc());
                        p.origin = self.origin;
                    } else {
                        p.label(a + cw / 2., b + ch / 2., "Chart preview unavailable")
                    }
                    if self.chart == Some(index) {
                        p.rect(
                            a + cw - handle,
                            b + ch - handle,
                            handle,
                            handle,
                            rgb(0x316ada),
                        );
                        p.outline(a, b, cw, ch)
                    }
                }
                let g = s.grid(sheet);
                let bg = rgb(0xffffff);
                let line = rgb(0xe4e5e8);
                let chosen = rgb(0xe9f0ff);
                p.rect(x - 46. / z, y - 24. / z, width / z, 24. / z, bg);
                for i in c0..c1 {
                    if g.width(i) > 0. {
                        if (range.start.col..=range.end.col).contains(&i) {
                            p.rect(g.x(i), y - 24. / z, g.width(i), 24. / z, chosen)
                        }
                        p.rect(g.x(i + 1), y - 24. / z, 1. / z, 24. / z, line);
                        p.label(
                            g.x(i) + g.width(i) / 2.,
                            y - 12. / z,
                            &office_core::model::CellRef::column_name(i),
                        )
                    }
                }
                p.rect(x - 46. / z, y - 24. / z, 46. / z, height / z, bg);
                for i in r0..r1 {
                    if g.height(i) > 0. {
                        if (range.start.row..=range.end.row).contains(&i) {
                            p.rect(x - 46. / z, g.y(i), 46. / z, g.height(i), chosen)
                        }
                        p.rect(x - 46. / z, g.y(i + 1), 46. / z, 1. / z, line);
                        p.label(x - 23. / z, g.y(i) + g.height(i) / 2., &(i + 1).to_string())
                    }
                }
                p.rect(x - 46. / z, y, width / z, 1. / z, line);
                p.rect(x, y - 24. / z, 1. / z, height / z, line);
                match self.sheet_drag {
                    Some(SheetDrag::Column { edge, .. }) => {
                        p.rect(edge, y - 24. / z, 1.5 / z, height / z, rgb(0x316ada))
                    }
                    Some(SheetDrag::Row { edge, .. }) => {
                        p.rect(x - 46. / z, edge, width / z, 1.5 / z, rgb(0x316ada))
                    }
                    _ => {}
                }
            }
            Model::Slides(v) => {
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
            _ => {}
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
