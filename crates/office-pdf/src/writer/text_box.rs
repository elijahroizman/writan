//! The text of a form field or text box as a one-page PDF with its fonts embedded. The PDF editor
//! makes it the drawing of a field or note whose letters PDFium has no font for
//! (src/editors/pdf/engine/textDrawing.ts).

use std::collections::HashMap;

use pdf_writer::{Content, Filter, Finish, Name, Rect, Ref};
use serde::Deserialize;
use unicode_bidi::{bidi_class, BidiClass, BidiInfo, Level};
use unicode_segmentation::UnicodeSegmentation;

use super::{clip_rect, rectangle, valid_coords, Engine, PageDrawing, ParsedStyle, TextRun};
use crate::color::Color;
use crate::flate;
use crate::fonts::{is_format_only, FontSpec, FontStore};
use crate::model::{PaintStyleInput, PdfMetadata};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextBoxInput {
    pub text: String,
    pub width: f64,
    pub height: f64,
    /// A CSS font. Its size counts only through `size`.
    pub font: String,
    /// In points; 0 for the largest that fits, as a form field asks for.
    pub size: f64,
    pub color: String,
    /// 0 left, 1 centre, 2 right, as a PDF's /Q.
    #[serde(default)]
    pub align: u8,
    #[serde(default)]
    pub middle: bool,
    /// Break lines at the box's edge.
    #[serde(default)]
    pub wrap: bool,
    /// Draw text that doesn't fit the box smaller, down to half its size, rather than cut it off.
    #[serde(default)]
    pub shrink: bool,
    /// Space at the left and right.
    #[serde(default)]
    pub pad: f64,
    /// How many equal cells the characters go in, one each; 0 for ordinary text.
    #[serde(default)]
    pub comb: usize,
    /// A list's selected lines.
    #[serde(default)]
    pub selected: Vec<usize>,
    pub background: Option<String>,
    pub border: Option<String>,
    #[serde(default)]
    pub border_width: f64,
}

/// The sizes tried when the box sets none, as PDFium's fields do. More than one line stays small.
const SIZES: [f64; 25] =
    [4., 5., 6., 7., 8., 9., 10., 12., 14., 18., 20., 25., 30., 35., 40., 45., 50., 55., 60., 70., 80., 90., 100., 120., 144.];
const MAX_WRAPPED_SIZE: f64 = 12.;
/// A line this much too wide is squeezed. The box was measured on the page, in another font.
const SQUEEZE: f64 = 1.1;
/// The selected line of a list, as PDFium draws it.
const SELECTED: Color = Color([0., 51. / 255., 113. / 255., 1.]);

/// PDFium's EPDFAnnot_SetAppearanceFromPage keeps the page's content but puts its resources one
/// level down, in a form of this name, so fonts named in the content aren't found. The page
/// therefore only draws a form of that name, which works with either set of resources.
const WRAPPER: &str = "EPDFWRAP";

/// The PDF, and the letters no font in the pack has. Those are left out of the drawing.
pub fn text_box_to_pdf(input: &TextBoxInput, fonts: &HashMap<&str, &[u8]>) -> Result<(Vec<u8>, String), String> {
    let media = HashMap::<String, Vec<u8>>::new();
    let store = FontStore::new(fonts);
    let mut engine = Engine::new(&media, &store);
    let missing = engine.fonts.uncovered(&input.text);
    let mut drawing = PageDrawing::new(input.width, input.height)?;
    engine.draw_text_box(&mut drawing, input, &missing)?;
    let form = engine.text_box_form(drawing)?;
    let mut page = PageDrawing::new(input.width, input.height)?;
    page.content.x_object(Name(WRAPPER.as_bytes()));
    page.xobjects.insert(form, WRAPPER.into());
    engine.add_page(page)?;
    Ok((engine.finish(&PdfMetadata::default())?, missing.into_iter().collect()))
}

/// Whether a line may break between two characters that no space separates.
fn breaks_between(before: char, after: char) -> bool {
    let cjk = |c| matches!(c, '\u{2e80}'..='\u{2fff}' | '\u{3040}'..='\u{30ff}' | '\u{31f0}'..='\u{31ff}' | '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3ffff}');
    let closing = "、。，．：；！？）］｝」』】〉》”’ー々,.:;!?)]}";
    let opening = "（［｛「『【〈《“‘([{";
    before == '-' || ((cjk(before) || cjk(after)) && !closing.contains(after) && !opening.contains(before))
}

/// The pieces a line can break between, each with the spaces after it.
fn pieces(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut before = None;
    for (i, ch) in text.char_indices() {
        if before.is_some_and(|b: char| !ch.is_whitespace() && (b.is_whitespace() || breaks_between(b, ch))) {
            out.push(&text[start..i]);
            start = i;
        }
        before = Some(ch);
    }
    out.push(&text[start..]);
    out
}

fn is_rtl(text: &str) -> bool {
    use BidiClass::{AL, L, R};
    text.chars().map(bidi_class).find(|c| matches!(c, L | R | AL)).is_some_and(|c| c != L)
}

/// The characters of a one-letter-per-box line: which box each goes in, as read from left to right,
/// and whether it's right to left. A line that starts right to left fills the boxes from the right.
fn comb_cells(line: &str, cells: usize) -> Vec<(usize, &str, bool)> {
    let end = line.grapheme_indices(true).nth(cells).map_or(line.len(), |(at, _)| at);
    let line = &line[..end];
    let rtl = is_rtl(line);
    let bidi = BidiInfo::new(line, Some(if rtl { Level::rtl() } else { Level::ltr() }));
    let (graphemes, levels): (Vec<&str>, Vec<Level>) = line.grapheme_indices(true).map(|(at, g)| (g, bidi.levels[at])).unzip();
    let first = if rtl { cells - graphemes.len() } else { 0 };
    let order = BidiInfo::reorder_visual(&levels);
    order.into_iter().enumerate().map(|(at, from)| (first + at, graphemes[from], levels[from].is_rtl())).collect()
}

impl Engine<'_> {
    fn text_width(&mut self, text: &str, spec: &FontSpec) -> Result<f64, String> {
        Ok(self.fonts.shape(text, spec, Some(is_rtl(text)), false, 0.)?.width)
    }

    /// The lines of `paragraphs` in a box `width` wide.
    fn break_lines(&mut self, paragraphs: &[String], spec: &FontSpec, width: f64) -> Result<Vec<String>, String> {
        let mut lines = Vec::new();
        for paragraph in paragraphs {
            if self.text_width(paragraph, spec)? <= width * SQUEEZE {
                lines.push(paragraph.clone());
                continue;
            }
            let (mut line, mut used) = (String::new(), 0.);
            for piece in pieces(paragraph) {
                let whole = self.text_width(piece, spec)?;
                if used + self.text_width(piece.trim_end(), spec)? <= width {
                    line.push_str(piece);
                    used += whole;
                    continue;
                }
                if !line.is_empty() {
                    lines.push(std::mem::take(&mut line));
                    used = 0.;
                }
                if whole <= width {
                    line.push_str(piece);
                    used = whole;
                    continue;
                }
                // A word wider than the box breaks anywhere.
                for grapheme in piece.graphemes(true) {
                    let advance = self.text_width(grapheme, spec)?;
                    if used + advance > width && !line.is_empty() {
                        lines.push(std::mem::take(&mut line));
                        used = 0.;
                    }
                    line.push_str(grapheme);
                    used += advance;
                }
            }
            lines.push(line);
        }
        Ok(lines)
    }

    fn draw_text_box(&mut self, drawing: &mut PageDrawing, input: &TextBoxInput, missing: &[char]) -> Result<(), String> {
        let (w, h) = (input.width, input.height);
        valid_coords([w, h, input.size, input.pad, input.border_width])?;
        drawing.content.transform([1., 0., 0., -1., 0., h as f32]);
        self.draw_rect(drawing, [0., 0., w, h], input.background.as_deref())?;
        let border = Color::parse(input.border.as_deref().unwrap_or("transparent")).filter(|c| c.alpha() > 0. && input.border_width > 0.);
        let edge = if border.is_some() { input.border_width } else { 0. };
        if let Some(color) = border {
            drawing.content.save_state();
            self.path_style(drawing, None, Some(color), edge, None);
            rectangle(&mut drawing.content, [edge / 2., edge / 2., (w - edge).max(0.), (h - edge).max(0.)]);
            drawing.content.stroke();
            for cell in 1..input.comb {
                let x = w * cell as f64 / input.comb as f64;
                super::line(&mut drawing.content, [x, 0., x, h]);
            }
            drawing.content.restore_state();
        }

        let text: String = input.text.replace("\r\n", "\n").replace('\r', "\n");
        // In a comb field, a letter without a font leaves its box empty.
        let text: String = text.chars().filter(|c| input.comb > 0 || !missing.contains(c)).collect();
        let paragraphs: Vec<String> = text.split('\n').map(|p| p.replace('\t', "    ")).collect();
        let left = edge + input.pad;
        let (width, height) = ((w - 2. * left).max(1.), (h - 2. * edge).max(1.));
        let mut spec = FontSpec::parse(&input.font);
        spec.size = 100.;
        let metrics = self.fonts.shape("x", &spec, Some(false), false, 0.)?;
        let (ascent, line_height) = (metrics.ascent / 100., (metrics.ascent + metrics.descent) / 100.);

        let mut lines = Vec::new();
        let sizes: Vec<f64> = if input.size > 0. && input.shrink {
            (10..=20).rev().map(|n| input.size * f64::from(n) / 20.).collect()
        } else if input.size > 0. {
            vec![input.size]
        } else {
            SIZES.into_iter().rev().filter(|&s| !input.wrap || s <= MAX_WRAPPED_SIZE).collect()
        };
        for (i, &size) in sizes.iter().enumerate() {
            spec.size = size;
            lines = if input.wrap { self.break_lines(&paragraphs, &spec, width)? } else { paragraphs.clone() };
            if i + 1 == sizes.len() {
                break;
            }
            let mut widest: f64 = 0.;
            for line in lines.iter().filter(|_| input.comb == 0) {
                widest = widest.max(self.text_width(line, &spec)?);
            }
            let room = if input.shrink { width * SQUEEZE } else { width };
            if lines.len() as f64 * line_height * size <= height && widest <= room {
                break;
            }
        }
        let (size, line_height) = (spec.size, line_height * spec.size);
        let total = lines.len() as f64 * line_height;
        // A list too long for its box starts at what's selected.
        let first = input.selected.iter().min().copied().filter(|_| total > height).unwrap_or(0);
        let top = if input.middle { (h - total) / 2. } else { edge };

        let mut style = ParsedStyle { font: spec, color: Color::parse(&input.color).unwrap_or(Color::BLACK) };
        let color = style.color;
        let paint = PaintStyleInput {
            font: String::new(),
            color: String::new(),
            decoration: None,
            scale: None,
            outline: None,
            small_caps: false,
            shift: None,
            ascent: None,
            descent: None,
            letter_spacing: None,
        };
        drawing.content.save_state();
        clip_rect(&mut drawing.content, [edge, edge, (w - 2. * edge).max(0.), (h - 2. * edge).max(0.)]);
        for (i, line) in lines.iter().enumerate().skip(first) {
            let y = top + (i - first) as f64 * line_height;
            if y > h {
                break;
            }
            let selected = input.selected.contains(&i);
            style.color = if selected { Color([1., 1., 1., color.alpha()]) } else { color };
            if selected {
                drawing.content.save_state();
                super::fill_rgb(&mut drawing.content, SELECTED);
                rectangle(&mut drawing.content, [edge, y, w - 2. * edge, line_height]);
                drawing.content.fill_nonzero().restore_state();
            }
            let baseline = y + ascent * size;
            if input.comb > 0 {
                let cell = w / input.comb as f64;
                for (at, grapheme, rtl) in comb_cells(line, input.comb) {
                    if grapheme.chars().any(|c| missing.contains(&c)) {
                        continue;
                    }
                    let used = self.text_width(grapheme, &style.font)?;
                    let x = at as f64 * cell + (cell - used) / 2.;
                    let run = TextRun { text: grapheme, bounds: [x, baseline, used], spacing: 0., rtl, invisible: false };
                    self.draw_text(drawing, run, &paint, &style, None)?;
                }
                continue;
            }
            let line = line.trim_end();
            if line.is_empty() {
                continue;
            }
            let rtl = is_rtl(line);
            let used = self.text_width(line, &style.font)?;
            // Text that has to fit is squeezed. A long line in a one-line field runs out of it.
            let used = if used > width && used <= width * SQUEEZE { width } else { used };
            let x = left + ((width - used) * f64::from(input.align.min(2)) / 2.).max(0.);
            let run = TextRun { text: line, bounds: [x, baseline, used], spacing: 0., rtl, invisible: false };
            self.draw_text(drawing, run, &paint, &style, None)?;
        }
        drawing.content.restore_state();
        Ok(())
    }

    /// The drawing as a form with resources of its own.
    fn text_box_form(&mut self, drawing: PageDrawing) -> Result<Ref, String> {
        let id = self.next.bump();
        let content = flate(&Content::finish(drawing.content))?;
        let mut form = self.pdf.form_xobject(id, &content);
        form.filter(Filter::FlateDecode);
        form.bbox(Rect::new(0., 0., drawing.width as f32, drawing.height as f32));
        let mut resources = form.resources();
        resources.pair(Name(b"Font"), Ref::new(4));
        if !drawing.states.is_empty() {
            resources.ext_g_states().pairs(drawing.states.iter().map(|(&id, name)| (Name(name.as_bytes()), id)));
        }
        if !drawing.shadings.is_empty() {
            resources.shadings().pairs(drawing.shadings.iter().map(|(&id, name)| (Name(name.as_bytes()), id)));
        }
        resources.finish();
        form.finish();
        Ok(id)
    }
}

/// Whether a letter needs a glyph to show.
pub(crate) fn is_drawn(ch: char) -> bool {
    !ch.is_whitespace() && !ch.is_control() && !is_format_only(ch)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(json: &str) -> (lopdf::Document, String) {
        macro_rules! font {
            ($file:literal) => {
                &include_bytes!(concat!("../../../../src/engine/fonts/", $file))[..]
            };
        }
        let fonts = HashMap::from([
            ("liberation-sans:regular", font!("LiberationSans-Regular.woff2")),
            ("noto-arabic:regular", font!("pdf/NotoSansArabic-Regular.woff2")),
        ]);
        let (pdf, missing) = text_box_to_pdf(&serde_json::from_str(json).unwrap(), &fonts).unwrap();
        (lopdf::Document::load_mem(&pdf).unwrap(), missing)
    }

    /// The form the page draws, unpacked.
    fn content(doc: &lopdf::Document) -> String {
        let form = doc
            .objects
            .values()
            .find_map(|o| o.as_stream().ok().filter(|s| s.dict.get(b"Subtype").is_ok_and(|v| v == &lopdf::Object::Name(b"Form".to_vec()))));
        String::from_utf8_lossy(&form.unwrap().decompressed_content().unwrap()).into_owned()
    }

    fn baselines(content: &str) -> Vec<f64> {
        let mut out: Vec<f64> =
            content.lines().filter(|l| l.ends_with(" Tm")).map(|l| l.split(' ').nth(5).unwrap().parse().unwrap()).collect();
        out.dedup();
        out
    }

    #[test]
    fn letters_without_a_font_are_reported_and_left_out() {
        let (doc, missing) = draw(
            r##"{"text":"Łukasz Čapek Иванов דוד محمد 山 😀山","width":300,"height":20,"font":"1px Arial","size":10,"color":"#000"}"##,
        );
        assert_eq!(missing, "山😀");
        // Only what's used of each font is embedded.
        let fonts: Vec<usize> =
            doc.objects.values().filter_map(|o| o.as_stream().ok()).filter(|s| s.dict.has(b"Length1")).map(|s| s.content.len()).collect();
        assert_eq!(fonts.len(), 2);
        assert!(fonts.iter().all(|&len| len < 20_000), "{fonts:?}");
    }

    /// Noto Sans CJK, all that many Linux systems have for Chinese, Japanese and Korean, has CFF outlines.
    #[test]
    fn a_font_with_cff_outlines_is_embedded_as_one() {
        let mut math = include_bytes!("../../../../src/engine/fonts/math/latinmodern-math.otf").to_vec();
        // Its OS/2 table's fsType has two permissions that exclude each other, which counts as a refusal.
        let os2 =
            ttf_parser::RawFace::parse(&math, 0).unwrap().table_records.into_iter().find(|r| &r.tag.to_bytes() == b"OS/2").unwrap().offset;
        math[os2 as usize + 8..][..2].fill(0);
        let fonts = HashMap::from([("system/latin modern math:regular", &math[..])]);
        let input = r##"{"text":"Čapek","width":300,"height":20,"font":"1px 'Latin Modern Math'","size":10,"color":"#000"}"##;
        let (pdf, missing) = text_box_to_pdf(&serde_json::from_str(input).unwrap(), &fonts).unwrap();
        assert_eq!(missing, "");
        let doc = lopdf::Document::load_mem(&pdf).unwrap();
        let with = |key: &[u8]| doc.objects.values().filter_map(|o| o.as_dict().ok()).find(|d| d.has(key)).cloned();
        let file =
            doc.get_object(with(b"FontFile3").unwrap().get(b"FontFile3").unwrap().as_reference().unwrap()).unwrap().as_stream().unwrap();
        assert_eq!(file.dict.get(b"Subtype").unwrap().as_name().unwrap(), b"CIDFontType0C");
        assert!(file.content.len() < 20_000, "only the letters used: {}", file.content.len());
        assert_eq!(file.decompressed_content().unwrap()[0], 1, "the bare CFF table, version 1");
        assert_eq!(with(b"CIDSystemInfo").unwrap().get(b"Subtype").unwrap().as_name().unwrap(), b"CIDFontType0");
    }

    /// PDFium looks for the page's fonts in a form of this name (see WRAPPER).
    #[test]
    fn the_page_only_draws_a_form() {
        let (doc, _) = draw(r##"{"text":"Č","width":30,"height":20,"font":"1px Arial","size":10,"color":"#000"}"##);
        let page = doc.get_pages()[&1];
        assert_eq!(String::from_utf8(doc.get_page_content(page).unwrap()).unwrap().trim(), "/EPDFWRAP Do");
    }

    #[test]
    fn lines_break_at_the_edge_and_size_fits_the_box() {
        let (doc, _) =
            draw(r##"{"text":"Žižkov Žižkov Žižkov\nČ","width":50,"height":80,"font":"1px Arial","size":10,"color":"#000","wrap":true}"##);
        assert_eq!(baselines(&content(&doc)).len(), 4);
        let (doc, _) =
            draw(r##"{"text":"Žižkov Žižkov Žižkov","width":60,"height":40,"font":"1px Arial","size":0,"color":"#000","middle":true}"##);
        let content = content(&doc);
        assert_eq!(baselines(&content).len(), 1);
        assert!(content.contains(" 6 Tf"), "{content}");
    }

    /// A text box is as big as its text was on the page, in a font that can be narrower.
    #[test]
    fn a_text_box_shrinks_its_text_rather_than_cut_it_off() {
        let draw = |shrink| {
            let json = format!(
                r##"{{"text":"Žofie Čapková","width":60,"height":16.4,"font":"1px Arial","size":12,"color":"#000","wrap":true,"shrink":{shrink}}}"##
            );
            content(&draw(&json).0)
        };
        assert_eq!(baselines(&draw(false)).len(), 2, "too narrow at its own size");
        assert_eq!(baselines(&draw(true)).len(), 1);
    }

    #[test]
    fn right_to_left_boxes_fill_from_the_right_but_numbers_read_forwards() {
        let cells = |line, count| comb_cells(line, count).into_iter().map(|(at, g, _)| (at, g)).collect::<Vec<_>>();
        assert_eq!(cells("דוד12", 6), [(1, "1"), (2, "2"), (3, "ד"), (4, "ו"), (5, "ד")]);
        assert_eq!(cells("12", 4), [(0, "1"), (1, "2")]);
        assert_eq!(cells("abc", 2), [(0, "a"), (1, "b")]);
        assert_eq!(cells("", 2), []);
    }

    #[test]
    fn a_letter_without_a_font_leaves_its_box_empty() {
        let lefts = |text| {
            let (doc, _) =
                draw(&format!(r##"{{"text":"{text}","width":100,"height":20,"font":"1px Arial","size":10,"color":"#000","comb":5}}"##));
            content(&doc).lines().filter(|l| l.ends_with(" Tm")).map(|l| l.split(' ').nth(4).unwrap().to_owned()).collect::<Vec<_>>()
        };
        let all = lefts("ČaČ");
        assert_eq!(lefts("Č山Č"), [all[0].clone(), all[2].clone()]);
    }

    #[test]
    fn chinese_and_japanese_break_between_letters_but_not_before_a_stop() {
        assert_eq!(pieces("ab cd-e 日本。語"), ["ab ", "cd-", "e ", "日", "本。", "語"]);
    }
}
