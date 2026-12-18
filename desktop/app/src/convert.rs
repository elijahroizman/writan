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
    fragments: Vec<Value>,
    plain: Option<Plain>,
    rules: Vec<Value>,
    images: Vec<Rect>,
}

/// One glyph of a page's text, in content order.
struct Letter {
    text: String,
    /// Its box on the page as shown, in points.
    rect: [f32; 4],
    /// Where it starts and ends along its line, and its baseline across it.
    u0: f64,
    u1: f64,
    v: f64,
    size: f64,
    angle: f64,
}

/// Two glyphs further apart than this many font sizes are on separate lines:
/// a column gap or a table cell, as main's GAP_SPLIT.
const GAP_SPLIT: f64 = 1.2;
/// A gap this many font sizes wide is a space where the PDF has none. Main's
/// GAP_SPACE is 0.22 of the glyphs' drawn height, about half the font size
/// for Latin text.
const GAP_SPACE: f64 = 0.11;

fn rtl(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF)
}
fn cjk(c: char) -> bool {
    matches!(c as u32, 0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF)
}

#[derive(Default)]
struct Plain {
    letters: Vec<Letter>,
}
impl Plain {
    fn push(&mut self, letter: Letter) {
        // A glyph drawn again over itself, as for fake bold or a shadow,
        // reads once.
        let close = |l: &Letter| {
            l.text == letter.text
                && (l.u0 - letter.u0).abs() < letter.size * 0.2
                && (l.v - letter.v).abs() < letter.size * 0.2
                && (l.angle - letter.angle).abs() < 1.
        };
        if self.letters.iter().rev().take(64).any(close) {
            return;
        }
        self.letters.push(letter);
    }
    // Splits the glyphs into lines in content order: a new line where the
    // baseline or direction changes, or across a wide gap.
    fn lines(&self) -> Vec<Vec<usize>> {
        let mut lines: Vec<Vec<usize>> = vec![];
        for (i, l) in self.letters.iter().enumerate() {
            let joins = lines.last().and_then(|line| line.last()).is_some_and(|&j| {
                let p = &self.letters[j];
                let size = p.size.max(l.size);
                let gap = if l.text.chars().any(rtl) || p.text.chars().any(rtl) {
                    (l.u0 - p.u1).abs().min((p.u0 - l.u1).abs())
                } else {
                    l.u0 - p.u1
                };
                // A mark or space drawn back at the other end of its line,
                // as a right-to-left paragraph puts a sentence's full stop,
                // stays on the line.
                let mark = l
                    .text
                    .chars()
                    .all(|c| c.is_whitespace() || c.is_ascii_punctuation());
                (p.v - l.v).abs() <= size * 0.55
                    && (p.angle - l.angle).abs() <= 1.
                    && gap <= size * GAP_SPLIT
                    && (l.u1 >= p.u0 - size * GAP_SPLIT || mark)
            });
            match lines.last_mut() {
                Some(line) if joins => line.push(i),
                _ => lines.push(vec![i]),
            }
        }
        lines
    }
    // A line's glyphs in reading order. A line with right-to-left letters
    // reads from the right, with runs of Latin letters and digits kept left
    // to right inside it.
    fn order(&self, mut line: Vec<usize>) -> Vec<usize> {
        if !line.iter().any(|&i| self.letters[i].text.chars().any(rtl)) {
            return line;
        }
        line.sort_by(|&a, &b| self.letters[b].u0.total_cmp(&self.letters[a].u0));
        let ltr = |i: usize| {
            let t = &self.letters[i].text;
            t.chars().any(|c| c.is_alphanumeric()) && !t.chars().any(rtl)
        };
        let mut out = Vec::with_capacity(line.len());
        let mut k = 0;
        while k < line.len() {
            if !ltr(line[k]) {
                out.push(line[k]);
                k += 1;
                continue;
            }
            // A run of left-to-right glyphs, with the marks and spaces
            // between them.
            let mut end = k + 1;
            let mut last = k;
            while end < line.len() {
                if ltr(line[end]) {
                    last = end;
                } else if !self.letters[line[end]]
                    .text
                    .chars()
                    .all(|c| c.is_whitespace() || c.is_ascii_punctuation())
                {
                    break;
                }
                end += 1;
            }
            out.extend(line[k..=last].iter().rev());
            k = last + 1;
        }
        out
    }
    // Whether line `b` goes on the paragraph of line `a`, as main's
    // breaksBefore: the next line down, close below, the same size, under it,
    // not indented, and not after a short line that ends a sentence.
    fn same_paragraph(&self, a: &[usize], b: &[usize], a_text: &str) -> bool {
        let extent = |line: &[usize]| {
            let l = |i: &usize| &self.letters[*i];
            let u0 = line.iter().map(|i| l(i).u0).fold(f64::MAX, f64::min);
            let u1 = line.iter().map(|i| l(i).u1).fold(f64::MIN, f64::max);
            let h = line.iter().map(|i| l(i).size).fold(0., f64::max);
            let v = line.iter().map(|i| l(i).v).sum::<f64>() / line.len().max(1) as f64;
            (u0, u1, v, h, l(&line[0]).angle)
        };
        let (a0, a1, av, ah, aa) = extent(a);
        let (b0, b1, bv, bh, ba) = extent(b);
        let h = ah.min(bh);
        let (a_top, a_bottom) = (av - ah * 0.8, av + ah * 0.2);
        let b_top = bv - bh * 0.8;
        let sentence = a_text.trim_end().ends_with([
            '.', '!', '?', ':', ';', '。', '！', '？', '」', '』', '"', '”', ')',
        ]);
        (aa - ba).abs() <= 1.
            && b_top >= a_bottom - h * 0.5
            && b_top - a_bottom <= h * 0.6
            && ah.max(bh) <= h * 1.15
            && a1.min(b1) - a0.max(b0) >= (a1 - a0).min(b1 - b0) * 0.3
            && b0 <= a0 + bh * 0.8
            && !(a1 < b1 - bh * 3. && sentence)
            && a_top.is_finite()
    }
    /// The page's text, and each glyph's byte range and box when `boxes`.
    /// Line breaks inside a paragraph go in `joined`, with whether a hyphen
    /// before them broke a word.
    fn finish(
        &self,
        mut boxes: Option<&mut Vec<crate::pdf_selection::Glyph>>,
        mut joined: Option<&mut Vec<(usize, bool)>>,
    ) -> String {
        let mut text = String::new();
        let mut last: Option<(Vec<usize>, usize)> = None;
        for line in self.lines() {
            let ordered = self.order(line.clone());
            if let Some((before, from)) = &last
                && let Some(joined) = joined.as_deref_mut()
                && self.same_paragraph(before, &line, &text[*from..])
            {
                let lower = self.letters[ordered[0]]
                    .text
                    .starts_with(char::is_lowercase);
                let broken = lower
                    && text.ends_with('-')
                    && text[..text.len() - 1].ends_with(char::is_alphabetic);
                joined.push((text.len(), broken));
            }
            let from = text.len() + usize::from(!text.is_empty());
            last = Some((line, from));
            let line = ordered;
            if !text.is_empty() {
                text.push('\n');
            }
            let mut previous: Option<&Letter> = None;
            for i in line {
                let l = &self.letters[i];
                if let Some(p) = previous {
                    let back = l.text.chars().any(rtl) || p.text.chars().any(rtl);
                    let gap = if back { p.u0 - l.u1 } else { l.u0 - p.u1 };
                    let spaced = text.ends_with(char::is_whitespace)
                        || l.text.starts_with(char::is_whitespace)
                        || (p.text.chars().all(cjk) && l.text.chars().all(cjk));
                    if gap > p.size.max(l.size) * GAP_SPACE && !spaced {
                        text.push(' ');
                    }
                }
                let at = text.len();
                text.push_str(&l.text);
                if let Some(glyphs) = boxes.as_deref_mut() {
                    glyphs.push(crate::pdf_selection::Glyph {
                        bytes: at..text.len(),
                        rect: l.rect,
                    });
                }
                previous = Some(l);
            }
        }
        text
    }
}
impl<'a> pdf::Device<'a> for Layout {
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, mode: &DrawMode) {
        let mut text = String::new();
        let mut start = None;
        let mut end = 0.;
        for glyph in run.glyphs() {
            let [a, b, c, d, x, y] = (props.transform * glyph.transform()).as_coeffs();
            // The interpreter normalizes font outlines to 1000 units per em.
            let size = (1000. * c.hypot(d)).clamp(1., 1000.);
            let Some(unicode) = glyph.as_unicode() else {
                continue;
            };
            if ![x, y, size, a, b].iter().all(|n| n.is_finite()) {
                continue;
            }
            let angle = -b.atan2(a).to_degrees();
            start.get_or_insert((x, y, size, angle));
            end = x + size * 0.5;
            let s = match unicode {
                BfString::Char(ch) => ch.to_string(),
                BfString::String(s) => s.to_string(),
            };
            if let Some(plain) = self.plain.as_mut() {
                if s.is_empty() || s.chars().all(|c| c.is_control()) {
                    continue;
                }
                let advance = (match &**glyph {
                    pdf::font::Glyph::Outline(g) => g.advance_width(),
                    pdf::font::Glyph::Type3(g) => g.advance_width(),
                })
                .unwrap_or(500.) as f64;
                let g = crate::pdf_selection::Glyph::new(0..0, [a, b, c, d, x, y], advance);
                let r = angle.to_radians();
                let u0 = x * r.cos() - y * r.sin();
                let width = if (0.01..=2.).contains(&advance) {
                    advance * 1000.
                } else if (2.0..=4000.).contains(&advance) {
                    advance
                } else {
                    500.
                };
                plain.push(Letter {
                    text: s,
                    rect: g.rect,
                    u0,
                    u1: u0 + width * a.hypot(b),
                    v: x * r.sin() + y * r.cos(),
                    size,
                    angle,
                });
            } else {
                text.push_str(&s);
            }
        }
        if self.plain.is_some() {
            return;
        }
        let Some((x, baseline, size, angle)) = start else {
            return;
        };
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
        plain: Some(Default::default()),
        ..Default::default()
    };
    pdf::interpret_page(page, &mut ctx, &mut layout);
    let mut selection = crate::pdf_selection::PageText::default();
    selection.text = layout
        .plain
        .unwrap_or_default()
        .finish(Some(&mut selection.glyphs), Some(&mut selection.joined));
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
            // Paragraphs read as Copy gives them.
            let mut page = crate::pdf_selection::PageText::default();
            page.text = plain.finish(None, Some(&mut page.joined));
            out.push_str(&page.copy(0..page.text.len()))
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
#[cfg(test)]
mod dump {
    #[test]
    #[ignore]
    fn dump_text() {
        let path = std::env::var("DUMP_PDF").unwrap();
        let page: usize = std::env::var("DUMP_PAGE")
            .unwrap_or("0".into())
            .parse()
            .unwrap();
        let pdf = hayro::hayro_syntax::Pdf::new(std::fs::read(path).unwrap()).unwrap();
        let t = super::page_text(&pdf, page);
        println!("=====\n{}\n=====", t.text);
    }
}
