//! Use the same conversion engine as the browser. PDF positions come from
//! the same interpreter and page transform as the on-screen renderer.
use super::{File, Workspace};
use anyhow::{Result, ensure};
use gpui::{Context, Window};
use hayro::{
    hayro_interpret::{
        self as pdf, DrawMode, DrawProps, TransformExt, font::GlyphRun, hayro_cmap::BfString,
    },
    kurbo::{BezPath, Rect},
};
use serde_json::{Value, json};
use std::path::Path;
use writan_services::cli::OpenRequest;

#[derive(Default)]
struct Layout {
    selection: Option<crate::pdf_selection::PageText>,
    fragments: Vec<Value>,
    plain: Option<Plain>,
    rules: Vec<Value>,
    images: Vec<Rect>,
}

#[derive(Default)]
struct Plain {
    text: String,
    // Keep the previous run's end and baseline in page coordinates.
    previous: Option<(f64, f64, f64)>,
}
impl Plain {
    fn append(&mut self, run: &str, x: f64, y: f64, size: f64, angle: f64, end: f64) {
        let radians = angle.to_radians();
        let along = |x: f64, y: f64| x * radians.cos() - y * radians.sin();
        let baseline = x * radians.sin() + y * radians.cos();
        if let Some((last, old, rotation)) = self.previous {
            if (old - baseline).abs() > size * 0.55 || (rotation - angle).abs() > 1. {
                self.text.push('\n');
            } else if along(x, y) - last > size * 0.2
                && !self.text.ends_with(char::is_whitespace)
                && !run.starts_with(char::is_whitespace)
            {
                self.text.push(' ');
            }
        }
        self.previous = Some((end, baseline, angle));
        self.text.push_str(run);
    }
}
impl<'a> pdf::Device<'a> for Layout {
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, mode: &DrawMode) {
        let mut text = String::new();
        let mut start = None;
        let mut end = 0.;
        let mut last_y = 0.;
        let base = self.selection.as_ref().map_or(0, |s| s.glyphs.len());
        for glyph in run.glyphs() {
            let [a, b, c, d, x, y] = (props.transform * glyph.transform()).as_coeffs();
            // The interpreter normalizes font outlines to 1000 units per em.
            let size = (1000. * c.hypot(d)).clamp(1., 1000.);
            let Some(unicode) = glyph.as_unicode() else {
                continue;
            };
            if ![x, y, size].iter().all(|n| n.is_finite()) {
                continue;
            }
            start.get_or_insert((x, y, size, -b.atan2(a).to_degrees()));
            end = x + size * 0.5;
            last_y = y;
            let pos = text.len();
            match unicode {
                BfString::Char(ch) => text.push(ch),
                BfString::String(s) => text.push_str(&s),
            }
            if let Some(s) = &mut self.selection
                && pos < text.len()
                && a.is_finite()
                && b.is_finite()
            {
                s.glyphs.push(crate::pdf_selection::Glyph::new(
                    pos..text.len(),
                    [a, b, c, d, x, y],
                    (match &**glyph {
                        pdf::font::Glyph::Outline(g) => g.advance_width(),
                        pdf::font::Glyph::Type3(g) => g.advance_width(),
                    })
                    .unwrap_or(500.) as f64,
                ));
            }
        }
        let Some((x, baseline, size, angle)) = start else {
            return;
        };
        if let Some(plain) = self.plain.as_mut() {
            let a = angle.to_radians();
            let along_end = (end - size * 0.5) * a.cos() - last_y * a.sin() + size * 0.5;
            plain.append(&text, x, baseline, size, angle, along_end);
            if let Some(s) = &mut self.selection {
                let offset = plain.text.len() - text.len();
                for g in &mut s.glyphs[base..] {
                    g.bytes.start += offset;
                    g.bytes.end += offset;
                }
            }
            return;
        }
        if text.trim().is_empty() {
            return;
        }
        let fragment = json!({
            "x": x.min(end), "y": baseline - size * 0.8,
            "w": (end-x).abs().max(1.), "h": size, "size": size, "baseline": baseline,
            "angle": angle, "ocr": matches!(mode, DrawMode::Invisible),
            "spans": [{"text": text, "size": size}]
        });
        if self.fragments.last() != Some(&fragment) {
            self.fragments.push(fragment)
        }
    }
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, _: &DrawMode) {
        if self.plain.is_some() {
            return;
        }
        use hayro::kurbo::Shape;
        let r = props.transform.transform_rect_bbox(path.bounding_box());
        if r.width().min(r.height()) <= 2. && r.width().max(r.height()) > 8. {
            self.rules.push(
                json!({"x": r.x0, "y": r.y0, "w": r.width().max(0.5), "h": r.height().max(0.5)}),
            );
        }
    }
    fn draw_image(&mut self, image: pdf::Image<'a, '_>, props: pdf::ImageDrawProps<'a>) {
        if self.plain.is_some() {
            return;
        }
        let rect = props.transform.transform_rect_bbox(Rect::new(
            0.,
            0.,
            image.width().into(),
            image.height().into(),
        ));
        if rect.is_finite() && rect.width() >= 1. && rect.height() >= 1. {
            self.images.push(rect)
        }
    }
    fn push_clip_path(&mut self, _: &pdf::ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<pdf::SoftMask<'a>>,
        _: pdf::BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

// Copy only what is visible on the page. Decoding the original stream
// would lose masks and rotation and could expose cropped-out image data.
fn pictures(
    doc: &hayro::hayro_syntax::Pdf,
    index: usize,
    rects: Vec<Rect>,
    media: &mut Vec<u8>,
) -> Result<Vec<Value>> {
    if rects.is_empty() {
        return Ok(Vec::new());
    }
    let page = &doc.pages()[index];
    let (width, height) = page.render_dimensions();
    let scale = (3072. / width.max(height)).min(1.75);
    let pixels = hayro::render(
        page,
        &hayro::RenderCache::new(),
        &Default::default(),
        &Default::default(),
        &hayro::PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: hayro::vello_cpu::color::palette::css::WHITE,
        },
    );
    let (w, h) = (u32::from(pixels.width()), u32::from(pixels.height()));
    let raster = pixels.data_as_u8_slice();
    let mut pictures = Vec::new();
    let bounds = Rect::new(0., 0., width.into(), height.into());
    let mut seen = std::collections::HashSet::new();
    for rect in rects {
        let r = rect.intersect(bounds);
        let at = |n: f64, max: u32| ((n * f64::from(scale)).round() as u32).min(max);
        let (x, y, right, bottom) = (at(r.x0, w), at(r.y0, h), at(r.x1, w), at(r.y1, h));
        if x >= right || y >= bottom || !seen.insert((x, y, right, bottom)) {
            continue;
        }
        let mut crop = Vec::with_capacity(((right - x) * (bottom - y) * 4) as usize);
        for row in y..bottom {
            crop.extend_from_slice(
                &raster[((row * w + x) * 4) as usize..((row * w + right) * 4) as usize],
            );
        }
        let offset = media.len();
        use image::ImageEncoder;
        image::codecs::png::PngEncoder::new(&mut *media).write_image(
            &crop,
            right - x,
            bottom - y,
            image::ExtendedColorType::Rgba8,
        )?;
        pictures.push(json!({"x":r.x0,"y":r.y0,"w":r.width(),"h":r.height(),
            "contentType":"image/png","offset":offset,"length":media.len()-offset}));
    }
    Ok(pictures)
}

/// A page's text in reading order, with each glyph's box in display points.
pub fn page_text(doc: &hayro::hayro_syntax::Pdf, index: usize) -> crate::pdf_selection::PageText {
    let page = &doc.pages()[index];
    let (w, h) = page.render_dimensions();
    let cache = pdf::InterpreterCache::default();
    let mut ctx = pdf::Context::new(
        page.initial_transform(true).to_kurbo(),
        Rect::new(0., 0., w.into(), h.into()),
        &cache,
        page.xref(),
        Default::default(),
    );
    let mut layout = Layout {
        selection: Some(Default::default()),
        plain: Some(Default::default()),
        ..Default::default()
    };
    pdf::interpret_page(page, &mut ctx, &mut layout);
    let mut selection = layout.selection.unwrap();
    selection.text = layout.plain.unwrap().text;
    selection
}

fn visit_pages(
    doc: &hayro::hayro_syntax::Pdf,
    plain: bool,
    mut visit: impl FnMut(usize, f32, f32, Layout) -> Result<()>,
) -> Result<()> {
    let cache = pdf::InterpreterCache::default();
    for (index, page) in doc.pages().iter().enumerate() {
        let (w, h) = page.render_dimensions();
        ensure!(
            w.is_finite() && w > 0. && h.is_finite() && h > 0.,
            "Invalid PDF page dimensions"
        );
        let mut ctx = pdf::Context::new(
            page.initial_transform(true).to_kurbo(),
            Rect::new(0., 0., w.into(), h.into()),
            &cache,
            page.xref(),
            Default::default(),
        );
        let mut layout = Layout {
            plain: plain.then(Plain::default),
            ..Default::default()
        };
        pdf::interpret_page(page, &mut ctx, &mut layout);
        visit(index, w, h, layout)?;
    }
    Ok(())
}

// Use the already-open document, including page moves and duplicates. Loading
// another parser here used to serialize every page, then decode every font again.
pub fn pdf_text(doc: &hayro::hayro_syntax::Pdf) -> Result<String> {
    let mut out = String::new();
    visit_pages(doc, true, |i, _, _, layout| {
        if i > 0 {
            out.push_str("\n\n")
        }
        if let Some(plain) = layout.plain {
            out.push_str(&plain.text)
        }
        Ok(())
    })?;
    Ok(out)
}

fn word_from_pdf(bytes: Vec<u8>, name: &str) -> Result<(Vec<u8>, bool)> {
    let doc = hayro::hayro_syntax::Pdf::new(bytes)
        .map_err(|e| anyhow::anyhow!("Cannot read PDF: {e:?}"))?;
    word_from_document(&doc, name)
}
/// A Word copy of an open PDF, and whether it had only pictures.
pub fn word_from_document(doc: &hayro::hayro_syntax::Pdf, name: &str) -> Result<(Vec<u8>, bool)> {
    let mut pages = Vec::new();
    let mut media = Vec::new();
    let mut text = false;
    visit_pages(doc, false, |index, w, h, layout| {
        let pictures = pictures(doc, index, layout.images, &mut media)?;
        text |= !layout.fragments.is_empty();
        pages.push(json!({"width":w,"height":h,"fragments":layout.fragments,"rules":layout.rules,"pictures":pictures}));
        Ok(())
    })?;
    ensure!(text || !media.is_empty(), "No readable PDF text or images.");
    let input = json!({"title":name, "pages":pages});
    let out = office_convert_wasm::pdf_document_to_docx(&input.to_string(), &media)
        .map_err(anyhow::Error::msg)?;
    Ok((out, !text))
}

impl Workspace {
    fn convert_copy(
        &mut self,
        name: &str,
        data: Vec<u8>,
        target: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let (bytes, image_only) = if super::file::extension(name) == "pdf" && target == "docx" {
            word_from_pdf(data, name)?
        } else {
            (
                office_convert_wasm::convert_inner(&data, name, target)?,
                false,
            )
        };
        let copy = Path::new(name).with_extension(target);
        let mut file = File::from_bytes(None, &copy.to_string_lossy(), Some(bytes.into()), w, cx)?;
        file.require_save_as();
        self.show(file, w, cx);
        if image_only {
            self.status =
                "This PDF contains only pictures. Use Recognize text to copy text from scans."
                    .into()
        }
        Ok(())
    }
    pub fn convert_active(
        &mut self,
        target: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let file = self
            .tabs
            .get_mut(self.active)
            .ok_or_else(|| anyhow::anyhow!("Open a file to convert"))?;
        let name = file.name().to_owned();
        let data = file.bytes(cx)?;
        self.convert_copy(&name, data, target, w, cx)
    }
    pub fn open_requests(
        &mut self,
        requests: Vec<OpenRequest>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for request in requests {
            let path = Path::new(&request.path);
            if request.as_format.as_deref() == Some("docx")
                && writan_services::cli::opens_as(path, "docx")
            {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                if let Err(e) = std::fs::read(path)
                    .map_err(anyhow::Error::from)
                    .and_then(|data| self.convert_copy(&name, data, "docx", w, cx))
                {
                    self.status = format!("Cannot convert {name} · {e}");
                }
            } else {
                self.open(vec![path.to_owned()], w, cx)
            }
        }
        cx.notify();
    }
}

impl File {
    pub fn markdown(&mut self, cx: &gpui::App) -> Result<String> {
        if let File::Other(n) = self
            && let super::Model::Picture(p) = &n.model
        {
            return p.text();
        }
        let data = self.bytes(cx)?;
        Ok(office_convert_wasm::to_markdown_inner(&data, self.name())?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pdf_picture_remains_visible_in_word() -> Result<()> {
        let mut source = crate::Tab::blank();
        source.doc.insert_image(
            include_bytes!("../../services/icons/32x32.png")
                .as_slice()
                .to_vec(),
            "image/png",
            48.,
            48.,
        );
        let bytes = source.pdf(&mut office_engine::measure::FixedMeasurer::default())?;
        let (out, _) = word_from_pdf(bytes, "Office.pdf")?;
        let word = office_word::view::WordView::open_arc(out.into())?;
        assert!(!word.doc.media.is_empty());
        Ok(())
    }
    #[test]
    fn pdf_text_becomes_editable_word_content() -> Result<()> {
        let mut source = crate::Tab::blank();
        source.doc.insert_text("Convert this paragraph");
        source.doc.page_break();
        source.doc.insert_text("Second page");
        let bytes = source.pdf(&mut office_engine::measure::FixedMeasurer::default())?;
        let (out, _) = word_from_pdf(bytes, "Example.pdf")?;
        let mut word = office_word::view::WordView::open_arc(out.into())?;
        let text = office_core::model::blocks_text(word.body());
        assert!(
            text.contains("Convert this paragraph") && text.contains("Second page"),
            "{text}"
        );
        word.insert_text("Edited ");
        assert!(office_core::model::blocks_text(word.body()).contains("Edited "));
        Ok(())
    }
}
