//! Rebuilds an editable Word document from a PDF, the way Word opens one: the text PDFium reads
//! from each page, with its fonts, sizes, colours and links, joined into paragraphs in reading
//! order, with lists, tables and pictures, on the PDF's page size and margins.
//!
//! The app's PDF worker reads the pages (`layout` in `src/editors/pdf/engine/worker.ts`) into
//! fragments: runs of characters on one baseline that touch, split where their formatting
//! changes. Everything here is geometry on those fragments, in points from the page's top left.

mod columns;
mod fields;
mod floats;
mod fonts;
mod grid;
mod look;
mod math;
pub(crate) mod net;
mod segmented;

use std::collections::HashMap;

use office_core::drawing::{Color, Rgb};
use office_core::model::{
    Align, Block, Body, Cell, Document, Image, Inline, Kind, LineSpacing, Link, Paragraph, Row, Run, RunProps, Table,
};
use office_core::model::{Baseline, Origin};
use office_core::units::{Emu, FontSize, Percent};
use office_core::xml::{ns, Element};
use office_core::Compiler;
use office_engine::para::first_strong_rtl;
use office_word::{Section, Words};
use serde::Deserialize;

use crate::ocr_docx::{
    column_cut, has_rtl, list_marker, list_numbering, median, reading_order, xml_text, ListMarker, OcrBBox as BBox, OcrNumbering,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Input {
    #[serde(default)]
    title: Option<String>,
    /// Fonts of the PDF's that this computer doesn't have.
    #[serde(default)]
    missing_fonts: Vec<String>,
    pages: Vec<PageIn>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageIn {
    #[serde(default)]
    table_hints: Vec<TableHint>,
    width: f64,
    height: f64,
    #[serde(default)]
    fragments: Vec<FragmentIn>,
    #[serde(default)]
    pictures: Vec<PictureIn>,
    /// Thin horizontal and vertical lines drawn on the page: underlines and table borders.
    #[serde(default)]
    rules: Vec<RuleIn>,
    /// Filled and/or stroked rectangular boxes: table shading, callout boxes, banners.
    #[serde(default)]
    boxes: Vec<BoxIn>,
    /// Every filled area in paint order, white ones too.
    #[serde(default)]
    paint: Vec<BoxIn>,
    /// Every upright character, on pages with math.
    #[serde(default)]
    glyphs: Option<GlyphsIn>,
    /// The form's fields.
    #[serde(default)]
    fields: Vec<fields::FieldIn>,
    /// Text typed on the page, in boxes.
    #[serde(default)]
    notes: Vec<floats::NoteIn>,
}

#[derive(Deserialize)]
struct GlyphsIn {
    fonts: Vec<String>,
    /// Nine numbers for each: the box around its ink (left, top, right, bottom), where it stands, its
    /// size, its code, and which of `fonts` it's in.
    chars: Vec<f64>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RuleIn {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    /// `RRGGBB`, omitted when black.
    #[serde(default)]
    color: Option<String>,
}

impl RuleIn {
    fn bbox(&self) -> BBox {
        BBox { x: self.x, y: self.y, w: self.w, h: self.h }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BoxIn {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    #[serde(default)]
    fill: Option<String>,
    #[serde(default)]
    stroke: Option<String>,
    #[serde(default)]
    stroke_width: Option<f64>,
}

#[derive(Clone, Copy, Debug)]
struct Rule {
    b: BBox,
    color: Option<Rgb>,
}

#[derive(Clone, Copy, Debug)]
struct PageBox {
    b: BBox,
    fill: Option<Rgb>,
    stroke: Option<Rgb>,
    stroke_width: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct BorderSpec {
    width_pt: f64,
    color: Option<Rgb>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FragmentIn {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    baseline: f64,
    size: f64,
    #[serde(default)]
    rtl: bool,
    /// Read off a picture: recognized, or a scan's invisible text layer.
    #[serde(default)]
    ocr: bool,
    /// Clockwise turn in degrees: 270 reads upward, 90 downward (0 when upright).
    #[serde(default)]
    angle: f64,
    spans: Vec<SpanIn>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SpanIn {
    text: String,
    #[serde(default)]
    baseline: Option<f64>,
    size: f64,
    #[serde(default)]
    font: Option<String>,
    #[serde(default)]
    serif: bool,
    #[serde(default)]
    mono: bool,
    /// Points added between letters, set by [`fonts::settle`].
    #[serde(skip)]
    spacing: f64,
    #[serde(default)]
    bold: bool,
    #[serde(default)]
    italic: bool,
    /// `RRGGBB`.
    #[serde(default)]
    color: Option<String>,
    #[serde(default)]
    link: Option<String>,
    #[serde(default)]
    x: Option<f64>,
    #[serde(default)]
    w: Option<f64>,
    /// Which of the page's `glyphs` each character is; -1 for spaces.
    #[serde(default)]
    g: Vec<i32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PictureIn {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    /// Where the encoded picture sits in the media buffer passed alongside the JSON.
    offset: usize,
    length: usize,
    content_type: String,
    /// A drawing (a chart or diagram) taken as a picture, labels and all.
    #[serde(default)]
    figure: bool,
    /// Drawn without its labels, which go over it as text.
    #[serde(default)]
    bare: bool,
    /// Drawn behind the page's text, without any of it: no scan or background to do without.
    #[serde(default)]
    behind: bool,
    /// An annotation, drawn on its own: `over` the page, or `under` its text.
    #[serde(default)]
    mark: Option<String>,
}

#[derive(Clone, Debug)]
struct Span {
    text: String,
    baseline: f64,
    size: f64,
    font: Option<String>,
    bold: bool,
    italic: bool,
    color: Option<Rgb>,
    link: Option<String>,
    underline: bool,
    spacing: f64,
    /// Where it starts and how wide it is, and where the span it was split from starts.
    x: f64,
    w: f64,
    at: f64,
}

/// A run of text on one line: a fragment, or several that sat close together.
#[derive(Clone, Debug)]
struct Piece {
    b: BBox,
    baseline: f64,
    size: f64,
    rtl: bool,
    spans: Vec<Span>,
    /// Where the text after a separate list marker or label starts (its left edge, or right
    /// edge in right-to-left text).
    text_at: Option<f64>,
    /// Read off a picture (see [`FragmentIn::ocr`]).
    ocr: bool,
    /// The left and right edges of the column the piece sits in.
    col: (f64, f64),
    /// The drop cap this line starts beside, and how much of its width any drop cap takes.
    cap: Option<Box<columns::DropCap>>,
    cut: f64,
    /// Tab stops the text jumps to (page positions; `true` for one that aligns text on its right).
    tabs: Vec<(f64, bool)>,
    /// Clockwise turn in degrees: 270 reads upward, 90 downward (0 when upright).
    angle: f64,
    page: usize,
}

impl Piece {
    fn text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }

    fn has_formula(&self) -> bool {
        self.spans.iter().any(|s| s.text.contains(|c| math::stands_for(c).is_some()))
    }

    /// Whether a formula in it reaches out of the line.
    fn is_high(&self) -> bool {
        (self.baseline - self.b.y > self.size * 1.25 || self.b.bottom() - self.baseline > self.size * 0.62) && self.has_formula()
    }

    /// Whether it's a formula on a line of its own, with no more than a full stop and its number.
    fn is_equation(&self) -> bool {
        if !self.has_formula() {
            return false;
        }
        let text = self.text();
        let rest =
            text.trim().trim_start_matches(|c: char| math::stands_for(c).is_some() || c.is_whitespace() || matches!(c, '.' | ',' | ';'));
        rest.is_empty() || is_equation_number(rest)
    }

    fn chars(&self) -> usize {
        self.spans.iter().map(|s| s.text.chars().filter(|c| !c.is_whitespace()).count()).sum()
    }

    fn all_bold(&self) -> bool {
        let (bold, all) = self.spans.iter().fold((0, 0), |(b, a), s| {
            let n = s.text.chars().filter(|c| !c.is_whitespace()).count();
            (b + if s.bold { n } else { 0 }, a + n)
        });
        all > 0 && bold * 10 >= all * 9
    }

    /// The left edge in left-to-right text, the right edge in right-to-left text.
    fn start(&self) -> f64 {
        if self.rtl {
            self.b.right()
        } else {
            self.b.x
        }
    }

    /// The width of the first word, roughly: whether it would have fit on the line before.
    fn first_word_width(&self) -> f64 {
        let text = self.text();
        let trimmed = text.trim();
        let chars = trimmed.chars().count().max(1) as f64;
        let word = trimmed.split_whitespace().next().map_or(0, |w| w.chars().count()) as f64;
        self.b.w * word / chars
    }
}

fn union(a: BBox, b: BBox) -> BBox {
    let x = a.x.min(b.x);
    let y = a.y.min(b.y);
    BBox { x, y, w: a.right().max(b.right()) - x, h: a.bottom().max(b.bottom()) - y }
}

fn overlap_x(a: BBox, b: BBox) -> f64 {
    a.right().min(b.right()) - a.x.max(b.x)
}

fn inside(b: BBox, x: f64, y: f64) -> bool {
    x >= b.x && x <= b.right() && y >= b.y && y <= b.bottom()
}

/// Private-use bullets (Symbol and Wingdings glyphs without a Unicode mapping) and other marks
/// that start a list item.
fn normalize_bullet(text: &str) -> Option<String> {
    let first = text.trim_start().chars().next()?;
    let bullet = matches!(
        first,
        '\u{F0B7}'
            | '\u{F0A7}'
            | '\u{F076}'
            | '\u{F0D8}'
            | '\u{F0FC}'
            | '\u{F06E}'
            | '\u{F0A8}'
            | '●'
            | '○'
            | '■'
            | '□'
            | '►'
            | '➢'
            | '✓'
            | '✔'
            | '·'
            | '∙'
            | '⁃'
    );
    bullet.then(|| {
        let rest = &text.trim_start()[first.len_utf8()..];
        format!("•{rest}")
    })
}

/// A marker on its own, set apart from its item's text: `•`, `1.`, `(a)`, `iv)`.
fn is_marker(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() || t.chars().count() > 5 {
        return false;
    }
    if t.chars().count() == 1 {
        let c = t.chars().next().unwrap();
        return matches!(c, '•' | '-' | '–' | '—' | '*' | '▪' | '◦' | '‣') || normalize_bullet(t).is_some();
    }
    let body = t.trim_start_matches('(');
    let Some(label) = body.strip_suffix(['.', ')']) else { return false };
    !label.is_empty()
        && (label.chars().all(|c| c.is_ascii_digit())
            || (label.chars().count() == 1 && label.chars().all(char::is_alphabetic))
            || label.chars().all(|c| matches!(c, 'i' | 'v' | 'x' | 'I' | 'V' | 'X')))
}

/// A section's number on its own: `4`, `2.1`, `A.3`, `IV`, `§ 12`.
fn is_section_number(text: &str) -> bool {
    let t = text.trim().trim_end_matches('.');
    let t = t.strip_prefix('§').map(str::trim_start).unwrap_or(t);
    !t.is_empty()
        && t.chars().count() <= 8
        && (t.split('.').all(|part| {
            !part.is_empty()
                && (part.chars().all(|c| c.is_ascii_digit()) || (part.len() == 1 && part.chars().all(|c| c.is_ascii_uppercase())))
        }) || t.chars().all(|c| matches!(c, 'I' | 'V' | 'X' | 'L')))
}

/// The number of a formula, at the end of its line: `(3)`, `(1.2)`, `(A.4b)`, `[7]`.
fn is_equation_number(text: &str) -> bool {
    let t = text.trim();
    let inner = t.strip_prefix('(').and_then(|t| t.strip_suffix(')')).or_else(|| t.strip_prefix('[').and_then(|t| t.strip_suffix(']')));
    inner.is_some_and(|t| {
        !t.is_empty()
            && t.len() <= 8
            && t.contains(|c: char| c.is_ascii_digit())
            && t.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '\'' | '′'))
    })
}

fn is_cjk(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30FF}' | '\u{3400}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{FF00}'..='\u{FFEF}')
}

/// The networks that help read a page. Without one, its work is done by rule or left out.
#[derive(Clone, Copy, Default)]
pub struct Models<'a> {
    /// Finds tables (`src/lib/tableModel.bin`).
    pub tables: Option<&'a [u8]>,
    /// Reads formulas (`src/lib/mathModel.bin`).
    pub math: Option<&'a [u8]>,
}

pub fn pdf_document_to_docx(json: &str, media: &[u8]) -> Result<Vec<u8>, String> {
    pdf_document_to_docx_by_models(json, media, Models::default())
}

pub fn pdf_document_to_docx_by_models(json: &str, media: &[u8], models: Models) -> Result<Vec<u8>, String> {
    pdf_document_to_docx_with(json, media.len(), models, |offset, length| std::sync::Arc::from(&media[offset..offset + length]))
}

pub(crate) fn pdf_document_to_docx_with(
    json: &str,
    media_len: usize,
    models: Models,
    read_media: impl FnMut(usize, usize) -> std::sync::Arc<[u8]>,
) -> Result<Vec<u8>, String> {
    let input: Input = serde_json::from_str(json).map_err(|e| format!("Invalid PDF layout JSON: {e}"))?;
    write_document(input, media_len, models, read_media).map_err(|e| format!("Could not write the Word document: {e}"))
}

/// A second reading of this region by Tablextract. Keep PDFium's original text and styles.
#[derive(Deserialize)]
struct TableHint {
    bbox: [f64; 4],
    drawn: bool,
    rows: std::collections::HashSet<String>,
    last: String,
}

impl TableHint {
    fn contains(&self, x: f64, y: f64) -> bool {
        let [l, t, r, b] = self.bbox;
        x >= l - 2.0 && x <= r + 2.0 && y >= t - 2.0 && y <= b + 2.0
    }
}

fn hinted_row(hints: &[TableHint], line: &[Piece], last: bool) -> bool {
    if line.len() < 2 || hints.is_empty() {
        return false;
    }
    let p = &line[0];
    let key: String = line.iter().flat_map(|p| &p.spans).flat_map(|s| s.text.chars()).filter(|c| !c.is_whitespace()).collect();
    hints.iter().any(|h| h.contains(p.b.x, p.baseline) && if last { h.last == key } else { h.rows.contains(&key) })
}

struct Page {
    table_hints: Vec<TableHint>,
    width: f64,
    height: f64,
    pieces: Vec<Piece>,
    rotated: Vec<Piece>,
    pictures: Vec<usize>,
    /// What's on top of the page: annotations, and text typed there.
    marks: Vec<floats::Float>,
    rules: Vec<Rule>,
    boxes: Vec<PageBox>,
    paint: Vec<PageBox>,
}

impl Page {
    fn is_rtl(&self) -> bool {
        let rtl: usize = self.pieces.iter().filter(|p| p.rtl).map(Piece::chars).sum();
        rtl * 2 > self.pieces.iter().map(Piece::chars).sum::<usize>()
    }

    fn painted(&self) -> &[PageBox] {
        if self.paint.is_empty() {
            &self.boxes
        } else {
            &self.paint
        }
    }
}

fn write_document(
    input: Input,
    media_len: usize,
    models: Models,
    mut read_media: impl FnMut(usize, usize) -> std::sync::Arc<[u8]>,
) -> office_core::Result<Vec<u8>> {
    let mut input = input;
    // What stands for formulas and fields in the text is Writan's own: a PDF's private characters aren't those.
    let private = |c: char| c as u32 >= 0xF0000;
    for span in input.pages.iter_mut().flat_map(|p| &mut p.fragments).flat_map(|f| &mut f.spans).filter(|s| s.text.contains(private)) {
        span.text = span.text.replace(private, "\u{FFFD}");
    }
    let mut equations = Vec::new();
    if input.pages.iter().any(|p| p.glyphs.is_some()) {
        if let Some(model) = models.math.and_then(math::Model::read) {
            input.pages.iter_mut().for_each(|p| math::find(&model, p, &mut equations));
        }
    }
    let mut fields = Vec::new();
    input.pages.iter_mut().for_each(|p| fields::find(p, &mut fields));
    fonts::settle(&mut input.pages, &input.missing_fonts);
    let hidden = running_heads(&input.pages);
    let mut pictures_in = Vec::new();
    let mut pages = Vec::new();
    for (index, page) in input.pages.into_iter().enumerate() {
        let drawings = page.pictures.iter().filter(|p| p.figure).map(|p| (BBox { x: p.x, y: p.y, w: p.w, h: p.h }, p.bare));
        let (figures, bare): (Vec<BBox>, Vec<bool>) = drawings.unzip();
        // Lines typed as underscores across a page or a table.
        let mut page = page;
        let mut typed = Vec::new();
        for (f, fragment) in page.fragments.iter_mut().enumerate() {
            let text = |s: &SpanIn| !s.text.trim().is_empty() && s.text.trim().chars().all(|c| c == '_');
            if fragment.w > 150.0 && fragment.angle.abs() < 1.0 && fragment.spans.iter().all(text) && !hidden.contains(&(index, f)) {
                typed.push(RuleIn { x: fragment.x, y: fragment.baseline + fragment.size * 0.1, w: fragment.w, h: 0.5, color: None });
                fragment.spans.clear();
            }
        }
        page.rules.append(&mut typed);
        let rule_boxes: Vec<BBox> = page.rules.iter().map(RuleIn::bbox).collect();
        let rules_by_y = RulesByY::new(&rule_boxes);
        let parsed_rules: Vec<Rule> = page
            .rules
            .iter()
            .filter_map(|r| {
                let b = r.bbox();
                (b.x.is_finite() && b.y.is_finite() && b.w.is_finite() && b.h.is_finite() && b.w >= 0.0 && b.h >= 0.0)
                    .then(|| Rule { b, color: r.color.as_deref().and_then(Rgb::parse) })
            })
            .collect();
        let area = page.width * page.height;
        let parsed_boxes: Vec<PageBox> = page
            .boxes
            .into_iter()
            .filter_map(|bx| {
                let b = BBox { x: bx.x, y: bx.y, w: bx.w, h: bx.h };
                if !b.x.is_finite() || !b.y.is_finite() || !b.w.is_finite() || !b.h.is_finite() || b.w <= 0.0 || b.h <= 0.0 {
                    return None;
                }
                if area > 0.0 && b.w * b.h > area * 0.8 {
                    return None;
                }
                let (cx, cy) = (b.x + b.w / 2.0, b.y + b.h / 2.0);
                if figures.iter().any(|f| inside(*f, cx, cy)) {
                    return None;
                }
                let fill = bx.fill.as_deref().and_then(Rgb::parse);
                let stroke = bx.stroke.as_deref().and_then(Rgb::parse);
                if fill.is_none() && stroke.is_none() {
                    return None;
                }
                let stroke_width = bx.stroke_width.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(0.75).clamp(0.25, 24.0);
                Some(PageBox { b, fill, stroke, stroke_width })
            })
            .collect();
        let paint: Vec<PageBox> = page
            .paint
            .iter()
            .filter(|b| [b.x, b.y, b.w, b.h].iter().all(|v| v.is_finite()) && b.w > 0.0 && b.h > 0.0)
            .map(|b| PageBox {
                b: BBox { x: b.x, y: b.y, w: b.w, h: b.h },
                fill: b.fill.as_deref().and_then(Rgb::parse),
                stroke: None,
                stroke_width: 0.0,
            })
            .collect();
        let mut pieces = Vec::new();
        let mut rotated = Vec::new();
        let mut marks: Vec<floats::Float> = Vec::new();
        for (f, fragment) in page.fragments.into_iter().enumerate() {
            if hidden.contains(&(index, f)) {
                continue;
            }
            let (cx, cy) = (fragment.x + fragment.w / 2.0, fragment.y + fragment.h / 2.0);
            // (A field in a drawing can still be filled in.)
            let field = fragment.spans.iter().any(|s| s.text.contains(|c| fields::stands_for(c).is_some()));
            if let Some(figure) = figures.iter().position(|b| inside(*b, cx, cy)).filter(|_| !field) {
                // A label, in its place over the drawing.
                let label = if bare[figure] && !fragment.ocr { piece_from(fragment, index, &rules_by_y) } else { None };
                if let Some(mut label) = label {
                    for span in &mut label.spans {
                        let said = |c: char| math::stands_for(c).and_then(|i| equations.get(i)).map(|e: &math::Equation| e.node.text());
                        span.text = span.text.chars().map(|c| said(c).unwrap_or_else(|| c.to_string())).collect();
                    }
                    let angle = label.angle;
                    marks.push(floats::Float { b: label.b, what: floats::What::Turned(vec![label], angle) });
                }
                continue;
            }
            if let Some(piece) = piece_from(fragment, index, &rules_by_y) {
                if piece.angle.abs() > 1.0 {
                    rotated.push(piece);
                } else {
                    pieces.push(piece);
                }
            }
        }
        let text_chars: usize = pieces.iter().map(Piece::chars).sum();
        // Text of its own says it's no scan: what was read in its pictures is part of those.
        let seen: usize = pieces.iter().filter(|p| !p.ocr).map(Piece::chars).sum();
        marks.extend(page.notes.into_iter().filter_map(floats::NoteIn::float));
        let scans: Vec<BBox> = page.pictures.iter().filter(|p| p.mark.is_none()).map(|p| BBox { x: p.x, y: p.y, w: p.w, h: p.h }).collect();
        if seen >= 200 && seen * 2 > text_chars {
            // (Not of one as big as the page, which goes when there's text on it, nor of one that's mostly
            // words, such as a receipt: that one goes for them, below.)
            let over = |b: &BBox, p: &Piece| p.ocr && inside(*b, p.b.x + p.b.w / 2.0, p.b.y + p.b.h / 2.0);
            let is_text = |b: &BBox| pieces.iter().filter(|p| over(b, p)).map(|p| p.b.w * p.b.h).sum::<f64>() >= b.w * b.h * 0.08;
            let photos: Vec<BBox> = scans.iter().filter(|b| b.w * b.h < area * 0.5 && !is_text(b)).copied().collect();
            pieces.retain(|p| !photos.iter().any(|b| over(b, p)));
        }
        let mut pictures = Vec::new();
        for picture in page.pictures {
            let b = BBox { x: picture.x, y: picture.y, w: picture.w, h: picture.h };
            // (An annotation can be as thin as a line.)
            if picture.mark.is_some() {
                let sound = [b.x, b.y, b.w, b.h].iter().all(|v| v.is_finite()) && b.w > 0.0 && b.h > 0.0;
                if !sound || picture.length == 0 || picture.offset.saturating_add(picture.length) > media_len {
                    continue;
                }
                marks.push(floats::Float { b, what: floats::What::Picture(pictures_in.len()) });
                pictures_in.push(picture);
                continue;
            }
            if b.w < 2.0 || b.h < 2.0 || picture.offset.saturating_add(picture.length) > media_len || picture.length == 0 {
                continue;
            }
            if picture.behind {
                marks.push(floats::Float { b, what: floats::What::Picture(pictures_in.len()) });
                pictures_in.push(picture);
                continue;
            }
            let within = |p: &Piece| inside(b, p.b.x + p.b.w / 2.0, p.b.y + p.b.h / 2.0);
            // Recognized words over a picture: the picture is the scan they were read from when
            // they cover much of it, and a photo with some words in it otherwise.
            let read: f64 = pieces.iter().filter(|p| p.ocr && within(p)).map(|p| p.b.w * p.b.h).sum();
            if read > 0.0 {
                // (As big as a background is, below: one of the two always stays.)
                let page_sized = b.w * b.h >= area * 0.5;
                if read >= b.w * b.h * if page_sized { 0.02 } else { 0.08 } {
                    continue;
                }
                // A page-sized picture with a few words on it may still be a sparse scan: its
                // words stay, as well as the picture.
                if !page_sized {
                    pieces.retain(|p| !(p.ocr && within(p)));
                }
            }
            // A page-sized background behind a page of text.
            let covered: usize = pieces.iter().filter(|p| within(p)).map(Piece::chars).sum();
            if b.w * b.h > area * 0.5 && covered > 200 && covered * 2 > text_chars {
                continue;
            }
            pictures.push(pictures_in.len());
            pictures_in.push(picture);
        }
        // Words that can't be seen are a scan's. With no picture under them they're not part of the page.
        if pieces.iter().chain(&rotated).any(|p| !p.ocr) {
            let read = |p: &Piece| !p.ocr || scans.iter().any(|b| inside(*b, p.b.x + p.b.w / 2.0, p.b.y + p.b.h / 2.0));
            pieces.retain(read);
            rotated.retain(read);
        }
        pages.push(Page {
            table_hints: page.table_hints,
            width: page.width,
            height: page.height,
            pieces,
            rotated,
            pictures,
            marks,
            rules: parsed_rules,
            boxes: parsed_boxes,
            paint,
        });
    }

    let body_size = body_size(&pages);
    let words = vocabulary(&pages);
    // Each size of page has margins of its own, and a section where the size changes.
    let size_of = |p: &Page| (p.width.round() as i64, p.height.round() as i64);
    let mut sizes: Vec<(i64, i64)> = Vec::new();
    let mut geometries: Vec<Geometry> = Vec::new();
    for page in &pages {
        if !sizes.contains(&size_of(page)) {
            let same: Vec<&Page> = pages.iter().filter(|p| size_of(p) == size_of(page)).collect();
            sizes.push(size_of(page));
            geometries.push(Geometry::of(&same, &pictures_in));
        }
    }
    if geometries.len() > 24 || geometries.is_empty() {
        sizes.clear();
        geometries = vec![Geometry::of(&pages.iter().collect::<Vec<_>>(), &pictures_in)];
    }
    let mut items: Vec<Item> = Vec::new();
    let net = models.tables.and_then(net::Net::read);
    // Pages with formulas are followed line by line: their lines aren't as high in every program.
    // (Not those read off scans: their lines aren't in exact places.)
    let read: usize = pages.iter().flat_map(|p| &p.pieces).filter(|p| p.ocr).map(Piece::chars).sum();
    let exact = read * 2 <= pages.iter().flat_map(|p| &p.pieces).map(Piece::chars).sum::<usize>();
    let mut frames: Vec<columns::Frame> = Vec::new();
    if exact {
        pages.iter_mut().for_each(|p| columns::drop_caps(&mut p.pieces, body_size));
    }
    for (floating_page, page) in pages.iter_mut().enumerate() {
        let marks = std::mem::take(&mut page.marks);
        let page = &*page;
        let section = sizes.iter().position(|s| *s == size_of(page)).unwrap_or(0);
        let mut floating = Vec::new();
        let place = exact.then_some(&mut floating);
        let mut page_items = page_items(page, &pictures_in, body_size, &geometries[section], net.as_ref(), place);
        floating.extend(marks);
        if !floating.is_empty() {
            // They go with a paragraph that starts on this page.
            let text = |i: &Item| matches!(i.kind, ItemKind::Para(_));
            let host =
                page_items.iter().skip(1).position(text).map(|i| i + 1).or_else(|| page_items.first().is_some_and(text).then_some(0));
            let host = host.unwrap_or_else(|| {
                let b = BBox { x: geometries[section].left, y: geometries[section].top, w: 1.0, h: 1.0 };
                let page = floating_page;
                let line = Piece {
                    b,
                    baseline: b.y + 1.0,
                    size: 1.0,
                    rtl: false,
                    spans: vec![],
                    text_at: None,
                    cap: None,
                    cut: 0.0,
                    ocr: false,
                    col: (0.0, 0.0),
                    tabs: vec![],
                    angle: 0.0,
                    page,
                };
                let column = (geometries[section].left, geometries[section].width - geometries[section].right);
                page_items.insert(
                    0,
                    Item {
                        b,
                        kind: ItemKind::Para(vec![line]),
                        space_before: 0.0,
                        column,
                        page_break: false,
                        frame: 0,
                        slot: 0,
                        end_slot: None,
                        set: None,
                        floats: Vec::new(),
                    },
                );
                0
            });
            page_items[host].floats = floating;
        }
        if exact {
            let rtl = page.is_rtl();
            page_items = columns::arrange(page_items, &geometries[section], body_size, rtl, &mut frames);
        } else {
            fit_tables(&mut page_items, &geometries[section]);
            if !page_items.is_empty()
                && frames.last().is_none_or(|f| (f.page.width, f.page.height) != (geometries[section].width, geometries[section].height))
            {
                frames.push(columns::Frame::one(&geometries[section]));
            }
            page_items.iter_mut().for_each(|item| item.frame = frames.len() - 1);
        }
        if page_items.is_empty() {
            continue;
        }
        let first = items.len();
        items.extend(page_items);
        if first > 0 {
            let continued = !exact
                && items[first].floats.is_empty()
                && items[first - 1].frame == items[first].frame
                && continues_across_pages(&items[first - 1], &items[first], body_size);
            if continued {
                let next = items.remove(first);
                if let (ItemKind::Para(a), ItemKind::Para(b)) = (&mut items[first - 1].kind, next.kind) {
                    a.extend(b);
                }
            } else {
                items[first].page_break = true;
            }
        }
    }
    if frames.is_empty() {
        frames.push(columns::Frame::one(&geometries[0]));
    }

    if exact {
        set_lines(&mut items, &mut frames, body_size);
    }
    let slots: Vec<Vec<Geometry>> = frames.iter().map(|f| (0..f.columns.len()).map(|n| f.slot(n)).collect()).collect();

    let mut document = Document::new(Kind::Word);
    document.properties.title = input.title.map(|t| xml_text(&t)).filter(|t| !t.is_empty());
    let mut blocks = Vec::new();
    let mut lists: Vec<(usize, Option<usize>, ListMarker)> = Vec::new();
    let mut picture_count = 0;
    let mut shape_count = 0;
    let mut headings: Vec<f64> = Vec::new();
    collect_heading_sizes(&items, body_size, &mut headings);
    headings.sort_by(|a, b| b.total_cmp(a));
    headings.dedup();
    let mut turns = 0;
    for (idx, item) in items.iter().enumerate() {
        let geometry = &slots[item.frame][item.slot];
        let turned = idx > 0 && items[idx - 1].frame != item.frame;
        if turned {
            turns += 1;
            // All its columns are used, or Word would share out what's in the first.
            let before = &items[idx - 1];
            blocks.extend((before.last_slot()..slots[before.frame].len() - 1).map(|_| Block::Paragraph(column_break())));
            // (LibreOffice leaves out the paragraph that ends a section, so the gap isn't that one's.)
            let gap = frames[item.frame].gap - 1.0;
            if gap > 0.5 {
                blocks.push(Block::Paragraph(space(gap)));
            }
            blocks.push(Block::Paragraph(section_break(&frames[before.frame].section())));
        }
        // On to the next column, or the first one of the next page.
        let from = if idx == 0 || turned || item.page_break { 0 } else { items[idx - 1].last_slot() };
        let new_column = item.slot > from;
        // The new section starts the page.
        let page_break = item.page_break && !turned;
        let starts = idx == 0 || turned || page_break || new_column;
        if new_column {
            if page_break {
                blocks.push(Block::Paragraph(break_paragraph()));
            }
            blocks.extend((from..item.slot).map(|_| Block::Paragraph(column_break())));
        }
        let page_break = page_break && !new_column;
        // Word joins two tables with nothing between them into one.
        if !starts && matches!(item.kind, ItemKind::Table(_) | ItemKind::Callout(_)) && matches!(blocks.last(), Some(Block::Table(_))) {
            let mut between = break_paragraph();
            between.origin = Origin::default();
            if let Some((gap, _)) = item.set {
                between.props.line_spacing = Some(LineSpacing::Exactly(Emu::from_points(gap.max(1.0))));
            } else {
                between.props.space_before = Some(Emu::from_points((item.space_before - 1.0).clamp(0.0, 400.0)));
            }
            blocks.push(Block::Paragraph(between));
        }
        // Word leaves out the space before what starts a page. A line that high does instead.
        let lowered = item.set.map(|s| s.0).filter(|gap| starts && *gap > 0.5);
        if let Some(gap) = lowered {
            let mut above = space(gap);
            if page_break {
                above.origin = page_break_origin();
            }
            blocks.push(Block::Paragraph(above));
        }
        let page_break = page_break && lowered.is_none();
        let gap_after_for_table = items
            .get(idx + 1)
            .filter(|next| {
                !next.page_break
                    && next.frame == item.frame
                    && next.slot == item.last_slot()
                    && matches!(next.kind, ItemKind::Table(_) | ItemKind::Callout(_))
            })
            .map(|next| next.space_before);
        match &item.kind {
            ItemKind::Para(lines) => {
                let (mut paragraph, marker) = build_paragraph(lines, item, page_break, body_size, &headings, &words, geometry);
                // Running on into a narrower column, it still has room for some words on a line.
                let columns = &frames[item.frame].columns;
                let narrowest = columns.iter().map(|c| c.1 - c.0).fold(f64::MAX, f64::min) - 40.0;
                let points = |e: Option<Emu>| e.map_or(0.0, |e| e.points());
                let (start, end) = (points(paragraph.props.indent_start), points(paragraph.props.indent_end));
                if columns.len() > 1 && end > 0.0 && start + end > narrowest {
                    paragraph.props.indent_end = Some(Emu::from_points((narrowest - start).clamp(0.0, end)));
                }
                if lowered.is_some() {
                    paragraph.props.space_before = Some(Emu(0));
                }
                if let (Some(cap), Some((before, pitch))) = (&lines[0].cap, item.set) {
                    if before > 0.5 && lowered.is_none() {
                        blocks.push(Block::Paragraph(space(before)));
                        paragraph.props.space_before = Some(Emu(0));
                    }
                    blocks.push(Block::Paragraph(cap.paragraph(pitch)));
                }
                let next = items.get(idx + 1).filter(|n| {
                    !n.page_break
                        && n.frame == item.frame
                        && n.slot == item.last_slot()
                        && matches!(n.kind, ItemKind::Table(_) | ItemKind::Callout(_))
                });
                if let Some((gap, _)) = next.and_then(|n| n.set) {
                    paragraph.props.space_after = Some(Emu::from_points(gap));
                }
                if let Some(gap) = gap_after_for_table.filter(|_| item.set.is_none()) {
                    if gap > 0.5 {
                        paragraph.props.space_after = Some(Emu::from_points(gap.clamp(0.0, 200.0).round()));
                    }
                }
                if let Some(marker) = marker {
                    lists.push((blocks.len(), None, marker));
                }
                for (n, float) in item.floats.iter().enumerate() {
                    let inline = if let floats::What::Picture(index) = &float.what {
                        let picture = &pictures_in[*index];
                        let bytes = read_media(picture.offset, picture.length);
                        picture_count += 1;
                        Some(floats::picture(
                            float.b,
                            document.add_media(&picture.content_type, bytes),
                            picture_count,
                            picture.mark.as_deref() == Some("over"),
                        ))
                    } else {
                        shape_count += 1;
                        floats::shape(float, shape_count).map(|xml| Inline::Raw { xml })
                    };
                    if let Some(inline) = inline {
                        paragraph.content.insert(n.min(paragraph.content.len()), inline);
                    }
                }
                blocks.push(Block::Paragraph(paragraph));
            }
            ItemKind::Table(table) => {
                if page_break {
                    blocks.push(Block::Paragraph(break_paragraph()));
                }
                blocks.push(Block::Table(build_table(table, &words, geometry)));
            }
            ItemKind::Callout(callout) => {
                if page_break {
                    blocks.push(Block::Paragraph(break_paragraph()));
                }
                let mut markers = Vec::new();
                let table = build_callout(
                    callout,
                    &mut document,
                    &pictures_in,
                    &mut read_media,
                    &mut picture_count,
                    body_size,
                    &headings,
                    &words,
                    geometry,
                    &mut markers,
                );
                lists.extend(markers.into_iter().map(|(inside, marker)| (blocks.len(), Some(inside), marker)));
                blocks.push(Block::Table(table));
            }
            ItemKind::Picture(index) => {
                let picture = &pictures_in[*index];
                let bytes = read_media(picture.offset, picture.length);
                let id = document.add_media(&picture.content_type, bytes);
                picture_count += 1;
                let mut paragraph = build_picture(item, id, picture_count, geometry);
                if let Some(gap) = gap_after_for_table {
                    if gap > 0.5 {
                        paragraph.props.space_after = Some(Emu::from_points(gap.clamp(0.0, 200.0).round()));
                    }
                }
                blocks.push(Block::Paragraph(paragraph));
            }
        }
    }
    if blocks.is_empty() {
        blocks.push(Block::Paragraph(Paragraph::default()));
    }
    if !equations.is_empty() || !fields.is_empty() {
        blocks.iter_mut().for_each(|b| place(b, &equations, &fields));
    }
    document.body = Body::Flow { blocks };
    let last = items.last().map_or(0, |i| i.frame);
    office_word::set_section(&mut document, turns, &frames[last].section());

    let mut compiler = Compiler::new().with_layer(Words);
    let floating = |i: &Item| i.floats.iter().any(|f| matches!(f.what, floats::What::Picture(_)));
    if items.iter().any(floating) {
        compiler = compiler.with_layer(floats::Placed);
    }
    if lists.is_empty() {
        return compiler.write(&document, Kind::Word);
    }
    let numbering = list_numbering(&mut document, lists);
    compiler.with_layer(OcrNumbering(numbering)).write(&document, Kind::Word)
}

/// Puts equations and fields where the characters that stand for them are.
fn place(block: &mut Block, equations: &[math::Equation], fields: &[fields::FieldIn]) {
    match block {
        Block::Paragraph(p) => {
            math::place(p, equations);
            fields::place(&mut p.content, fields);
        }
        Block::Table(t) => {
            t.rows.iter_mut().flat_map(|r| &mut r.cells).flat_map(|c| &mut c.blocks).for_each(|b| place(b, equations, fields))
        }
        _ => {}
    }
}

fn collect_heading_sizes(items: &[Item], body: f64, out: &mut Vec<f64>) {
    for item in items {
        match &item.kind {
            ItemKind::Para(lines) => {
                if let Some(s) = heading_size(lines, body) {
                    out.push(s);
                }
            }
            ItemKind::Callout(c) => collect_heading_sizes(&c.items, body, out),
            ItemKind::Table(_) | ItemKind::Picture(_) => {}
        }
    }
}

/// A page's rules sorted from top to bottom, to find the few just under a line of text without
/// looking at every rule for every span.
struct RulesByY {
    sorted: Vec<BBox>,
}

impl RulesByY {
    fn new(rules: &[BBox]) -> Self {
        // A rule at no height (NaN) is under nothing.
        let mut sorted: Vec<BBox> = rules.iter().copied().filter(|r| !r.y.is_nan()).collect();
        sorted.sort_by(|a, b| a.y.total_cmp(&b.y));
        Self { sorted }
    }

    /// The rules whose top is from `low` to `high`.
    fn between(&self, low: f64, high: f64) -> &[BBox] {
        if low.is_nan() || high.is_nan() {
            return &[];
        }
        let start = self.sorted.partition_point(|r| r.y < low);
        let end = self.sorted.partition_point(|r| r.y <= high);
        self.sorted.get(start..end.max(start)).unwrap_or(&[])
    }

    /// Whether a rule underlines the text from `x`, `w` wide, on `baseline` at `size`.
    fn underlines(&self, x: f64, w: f64, baseline: f64, size: f64) -> bool {
        let (low, high) = underline_band(baseline, size);
        self.between(low, high).iter().any(|r| underlines(r, x, w, baseline, size))
    }
}

/// Where an underline's top may be: from just above the baseline to well below it.
fn underline_band(baseline: f64, size: f64) -> (f64, f64) {
    (baseline - size * 0.05, baseline + size * 0.3)
}

/// Whether rule `r` underlines the text from `x`, `w` wide, on `baseline` at `size`: thin, just
/// under the baseline, under most of the text and not much longer than it.
fn underlines(r: &BBox, x: f64, w: f64, baseline: f64, size: f64) -> bool {
    let (low, high) = underline_band(baseline, size);
    r.h <= size * 0.15 + 0.5
        && r.y >= low
        && r.y <= high
        && overlap_x(*r, BBox { x, y: 0.0, w, h: 0.0 }) >= w * 0.8
        && r.w <= w + size * 3.0
}

fn piece_from(fragment: FragmentIn, page: usize, rules: &RulesByY) -> Option<Piece> {
    let mut spans = Vec::new();
    let mut at = fragment.x;
    let total: usize = fragment.spans.iter().map(|s| s.text.chars().count()).sum::<usize>().max(1);
    for span in fragment.spans {
        let text = xml_text(&span.text.replace(['\r', '\n'], " "));
        if text.is_empty() {
            continue;
        }
        // Without its own box, a span's share of the fragment by characters.
        let w = span.w.unwrap_or(fragment.w * text.chars().count() as f64 / total as f64);
        let x = span.x.unwrap_or(at);
        at = x + w;
        let baseline = span.baseline.unwrap_or(fragment.baseline);
        let size = if span.size.is_finite() && span.size > 0.5 { span.size } else { fragment.size };
        let underline = fragment.angle.abs() <= 1.0 && !text.trim().is_empty() && rules.underlines(x, w, baseline, size);
        spans.push(Span {
            text,
            baseline,
            size,
            font: span.font.map(|f| xml_text(&f)).filter(|f| !f.trim().is_empty()),
            bold: span.bold,
            italic: span.italic,
            color: span.color.as_deref().and_then(Rgb::parse),
            link: span
                .link
                .map(|l| xml_text(&l))
                .filter(|l| l.starts_with("http://") || l.starts_with("https://") || l.starts_with("mailto:")),
            underline,
            spacing: span.spacing,
            x,
            w,
            at: x,
        });
    }
    let text: String = spans.iter().map(|s| s.text.as_str()).collect();
    if text.trim().is_empty() {
        return None;
    }
    let size = if fragment.size.is_finite() && fragment.size > 0.5 { fragment.size } else { fragment.h.max(1.0) * 0.8 };
    let rtl = fragment.rtl || first_strong_rtl(&text) == Some(true);
    let ocr = fragment.ocr;
    let angle = if fragment.angle.is_finite() { fragment.angle } else { 0.0 };
    Some(Piece {
        b: BBox { x: fragment.x, y: fragment.y, w: fragment.w, h: fragment.h },
        baseline: fragment.baseline,
        size,
        rtl,
        spans,
        text_at: None,
        cap: None,
        cut: 0.0,
        ocr,
        col: (0.0, 0.0),
        tabs: Vec::new(),
        angle,
        page,
    })
}

/// Fragments repeated at the top or bottom of most pages (running heads, page numbers), which
/// a reflowed document would otherwise carry into the middle of its text.
fn running_heads(pages: &[PageIn]) -> std::collections::HashSet<(usize, usize)> {
    let mut hidden = std::collections::HashSet::new();
    if pages.len() < 2 {
        return hidden;
    }
    let key = |text: &str| -> String {
        text.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .map(|c| if c.is_ascii_digit() { '#' } else { c.to_ascii_lowercase() })
            .collect()
    };
    let mut seen: HashMap<(bool, String), std::collections::HashSet<usize>> = HashMap::new();
    let mut candidates = Vec::new();
    for (p, page) in pages.iter().enumerate() {
        // Lines in the top and bottom bands, read whole: a heading's "1:" isn't a page number.
        let mut lines: Vec<(bool, f64, Vec<usize>)> = Vec::new();
        for (f, fragment) in page.fragments.iter().enumerate() {
            let top = fragment.y + fragment.h < page.height * 0.08;
            let bottom = fragment.y > page.height * 0.92;
            if !top && !bottom {
                continue;
            }
            match lines.iter_mut().find(|(t, baseline, _)| *t == top && (baseline - fragment.baseline).abs() < fragment.size * 0.5) {
                Some(line) => line.2.push(f),
                None => lines.push((top, fragment.baseline, vec![f])),
            }
        }
        for (top, _, mut fragments) in lines {
            // A row of a table that every page starts with isn't a running head.
            if fragments.len() > 3
                || fragments.iter().any(|&f| page.table_hints.iter().any(|h| h.contains(page.fragments[f].x, page.fragments[f].baseline)))
            {
                continue;
            }
            fragments.sort_by(|&a, &b| page.fragments[a].x.total_cmp(&page.fragments[b].x));
            let text: Vec<String> = fragments.iter().map(|&f| page.fragments[f].spans.iter().map(|s| s.text.as_str()).collect()).collect();
            let k = key(&text.join(" "));
            if k.trim().is_empty() {
                continue;
            }
            let page_number = {
                let t = k.trim().trim_matches(|c: char| !c.is_alphanumeric() && c != '#');
                let t = t.strip_prefix("page").map(str::trim).unwrap_or(t);
                !t.is_empty() && t.split([' ', '/']).filter(|w| !w.is_empty()).all(|w| w.chars().all(|c| c == '#') || w == "of")
            };
            seen.entry((top, k.clone())).or_default().insert(p);
            candidates.push((p, fragments, top, k, page_number));
        }
    }
    let needed = pages.len().div_ceil(2).max(2);
    for (p, fragments, top, k, page_number) in candidates {
        if page_number || seen.get(&(top, k)).is_some_and(|s| s.len() >= needed) {
            hidden.extend(fragments.into_iter().map(|f| (p, f)));
        }
    }
    hidden
}

/// The size most of the text is set in.
fn body_size(pages: &[Page]) -> f64 {
    let mut counts: HashMap<u32, usize> = HashMap::new();
    for span in pages.iter().flat_map(|p| &p.pieces).flat_map(|p| &p.spans) {
        *counts.entry((span.size * 2.0).round() as u32).or_default() += span.text.chars().count();
    }
    counts.into_iter().max_by_key(|&(size, n)| (n, size)).map_or(11.0, |(size, _)| size as f64 / 2.0).clamp(4.0, 72.0)
}

/// The document's page: the most common page size, and margins from where the text sits.
#[derive(Clone)]
struct Geometry {
    width: f64,
    height: f64,
    left: f64,
    right: f64,
    top: f64,
    bottom: f64,
}

impl Geometry {
    fn of(pages: &[&Page], pictures: &[PictureIn]) -> Geometry {
        let mut sizes: HashMap<(i64, i64), (usize, f64, f64)> = HashMap::new();
        for page in pages {
            if page.width.is_finite() && page.width > 0.0 && page.height.is_finite() && page.height > 0.0 {
                let w = page.width.min(1e6);
                let h = page.height.min(1e6);
                sizes.entry((w.round() as i64, h.round() as i64)).or_insert((0, w, h)).0 += 1;
            }
        }
        let (width, height) = sizes.into_values().max_by_key(|&(n, _, _)| n).map_or((612.0, 792.0), |(_, w, h)| (w, h));
        let (mut left, mut right, mut top, mut bottom) = (f64::MAX, f64::MAX, f64::MAX, f64::MAX);
        for page in pages {
            let boxes = page
                .pieces
                .iter()
                .map(|p| p.b)
                .chain(page.boxes.iter().filter(|bx| bx.b.w >= 36.0 && bx.b.h >= 12.0).map(|bx| bx.b))
                .chain(page.pictures.iter().map(|&i| {
                    let p = &pictures[i];
                    BBox { x: p.x, y: p.y, w: p.w, h: p.h }
                }));
            for b in boxes {
                let r = page.width - b.right();
                let bt = page.height - b.bottom();
                if b.x.is_finite() {
                    left = left.min(b.x);
                }
                if r.is_finite() {
                    right = right.min(r);
                }
                if b.y.is_finite() {
                    top = top.min(b.y);
                }
                if bt.is_finite() {
                    bottom = bottom.min(bt);
                }
            }
        }
        // Margins of at least 10 points horizontally / 18 vertically (less on a label-sized page).
        let (least_x, least_y) = (10.0f64.min(width * 0.1), 18.0f64.min(height * 0.1));
        let fit = |v: f64, least: f64, most: f64| if v == f64::MAX { 72.0f64.min(most) } else { v.min(most).max(least) };
        let mut left = fit(left, least_x, width * 0.35);
        let mut right = fit(right, least_x, width * 0.35);
        if width - left - right < 144.0f64.min(width * 0.6) {
            left = least_x;
            right = least_x;
        }
        // The margins are the text's own. A heading, table or running head can stick out of it.
        let edge = |of: &dyn Fn(BBox) -> f64, outer: &dyn Fn(f64, f64) -> f64| {
            let mut at: Vec<f64> =
                pages.iter().flat_map(|p| &p.pieces).filter(|p| p.chars() >= 30).map(|p| of(p.b)).filter(|x| x.is_finite()).collect();
            at.sort_by(f64::total_cmp);
            let all = at.len();
            at.chunk_by(|a, b| b - a < 0.8).filter(|g| g.len() >= 6 && g.len() * 6 >= all).map(|g| g[g.len() / 2]).reduce(outer)
        };
        let (start, end) = (edge(&|b| b.x, &f64::min), edge(&|b| b.right(), &f64::max));
        if let (Some(start), Some(end)) = (start, end) {
            if end - start > width * 0.4 {
                left = left.max(start).min(width * 0.35);
                right = right.max(width - end).min(width * 0.35);
            }
        }
        let top = fit(top, least_y, height * 0.3);
        // Some room below the last line, in case the fonts on this computer set the text a little
        // longer than the PDF's, and no deeper than the top margin where the text simply stops
        // short of the page's foot.
        let bottom = if bottom == f64::MAX { top } else { fit(bottom - 24.0, least_y, top.max(72.0).min(height * 0.3)) };
        Geometry { width, height, left, right, top, bottom }
    }

    fn text_width(&self) -> f64 {
        let w = self.width - self.left - self.right;
        if w.is_finite() {
            w.max(0.0)
        } else {
            0.0
        }
    }

    fn section(&self) -> Section {
        let pt = Emu::from_points;
        Section {
            page_width: pt(self.width),
            page_height: pt(self.height),
            landscape: self.width > self.height,
            margin_top: pt(self.top),
            margin_right: pt(self.right),
            margin_bottom: pt(self.bottom),
            margin_left: pt(self.left),
            header: pt((self.top * 0.5).min(36.0)),
            footer: pt((self.bottom * 0.5).min(36.0)),
            ..Section::default()
        }
    }
}

#[derive(Clone, Debug)]
struct CellBuild {
    pieces: Vec<Piece>,
    col_span: u32,
    row_span: u32,
    covered: bool,
    fill: Option<Rgb>,
    /// top, right, bottom, left; when `Some`, overrides table borders on this cell.
    borders: Option<[Option<BorderSpec>; 4]>,
    /// top, right, bottom, left in points.
    margins: Option<[f64; 4]>,
    /// Word `w:textDirection` (`"btLr"` or `"tbRl"`).
    text_direction: Option<&'static str>,
    align: Option<Align>,
    /// Where the text sits in the cell, once [`look::dress`] has read it off the page.
    look: Option<look::CellLook>,
}

impl CellBuild {
    fn empty() -> Self {
        Self {
            pieces: Vec::new(),
            col_span: 1,
            row_span: 1,
            covered: false,
            fill: None,
            borders: None,
            margins: None,
            text_direction: None,
            align: None,
            look: None,
        }
    }

    fn from_pieces(pieces: Vec<Piece>) -> Self {
        Self { pieces, ..Self::empty() }
    }
}

struct TableBuild {
    /// Column boundary positions in page points (`columns.len() + 1` edges, or computed from column extents).
    edges: Vec<f64>,
    /// Rows of cells (one entry per grid column, with `covered = true` under spans).
    rows: Vec<Vec<CellBuild>>,
    /// Minimum row heights in points, when known from ruled rows.
    row_heights: Vec<Option<f64>>,
    ruled_h: bool,
    ruled_v: bool,
    /// True when each cell carries its own explicit `borders`.
    explicit_borders: bool,
    /// Bounding box on the page.
    bbox: BBox,
    strain: look::Strain,
}

struct CalloutBuild {
    b: BBox,
    fill: Option<Rgb>,
    /// top, right, bottom, left.
    borders: [Option<BorderSpec>; 4],
    items: Vec<Item>,
    text_direction: Option<&'static str>,
}

/// A column's left and right edges.
type Column = (f64, f64);

enum ItemKind {
    Para(Vec<Piece>),
    Table(TableBuild),
    Callout(CalloutBuild),
    Picture(usize),
}

struct Item {
    b: BBox,
    kind: ItemKind,
    /// Points between this and what's above it on the page.
    space_before: f64,
    /// Where the page is followed line by line: the space before it, and its lines' pitch.
    set: Option<(f64, f64)>,
    /// What's placed on the page beside the text, and goes with this paragraph.
    floats: Vec<floats::Float>,
    /// The column this sits in: its left and right edges.
    column: (f64, f64),
    page_break: bool,
    /// Which of the document's frames it's in, and which of that one's columns.
    frame: usize,
    slot: usize,
    /// The column a paragraph that runs on over columns ends in.
    end_slot: Option<usize>,
}

impl Item {
    /// The column it ends in, which is where the next item goes on.
    fn last_slot(&self) -> usize {
        self.end_slot.unwrap_or(self.slot)
    }
}

/// What's on a page once its tables are taken out.
struct Read {
    tables: Vec<TableBuild>,
    lines: Vec<Vec<Piece>>,
    rotated: Vec<Piece>,
    used_rules: Vec<bool>,
    used_boxes: Vec<bool>,
}

/// Finds tables by their borders and by text that lines up.
fn read_tables(page: &Page, mut pieces: Vec<Piece>, strokes: &[Rule], text_width: f64) -> Read {
    let mut rotated = page.rotated.clone();
    let mut used_rules = vec![false; page.rules.len()];
    let mut used_boxes = vec![false; page.boxes.len()];
    let mut tables = segmented::extract(&mut pieces, &page.table_hints, &page.rules);
    let grids = tables.len();
    tables.extend(find_ruled_tables(
        &mut pieces,
        &mut rotated,
        &page.table_hints,
        &page.rules,
        &page.boxes,
        &mut used_rules,
        &mut used_boxes,
    ));
    let ruled = tables.len();
    let gutters = columns::gutters(&pieces);
    let prose = columns::of_prose(&gutters, &pieces, &page.rules, &page.boxes);
    let all: Vec<columns::Gutter> = gutters.iter().chain(&prose).copied().collect();
    let mut groups = columns::apart(lines(pieces, &all), &prose);
    let free_rules: Vec<Rule> = page.rules.iter().enumerate().filter(|(i, _)| !used_rules[*i]).map(|(_, r)| *r).collect();
    // What's drawn in the next column isn't a table's in this one.
    let mut reach = vec![(f64::MIN, f64::MAX); tables.len()];
    for (n, lines) in groups.iter_mut().enumerate() {
        tables.append(&mut find_tables(lines, &page.table_hints, &free_rules, &page.boxes, &mut used_boxes, text_width));
        reach.resize(tables.len(), columns::reach(&prose, n));
    }
    let lines = columns::together(groups);
    for (i, table) in tables.iter_mut().enumerate() {
        let ys = (grids..ruled).contains(&i).then(|| {
            let mut y = table.bbox.y;
            std::iter::once(y)
                .chain(table.row_heights.iter().map(|h| {
                    y += h.unwrap_or(12.0);
                    y
                }))
                .collect()
        });
        let (from, to) = reach[i];
        let near: Vec<Rule> = strokes.iter().filter(|r| r.b.right() > from && r.b.x < to).copied().collect();
        look::dress(table, ys, &near, page.painted());
    }
    Read { tables, lines, rotated, used_rules, used_boxes }
}

/// Tables the network sees on the page, each with the words it takes as `(piece, word)`.
fn proposed(net: &net::Net, page: &Page, strokes: &[Rule]) -> Vec<(TableBuild, Vec<(usize, usize)>)> {
    let mut words = Vec::new();
    let mut from = Vec::new();
    // Lines typed as underscores.
    let mut typed = Vec::new();
    for (i, piece) in page.pieces.iter().enumerate() {
        for (k, word) in grid::words(piece).into_iter().enumerate() {
            let text = word.text();
            if word.b.w >= 12.0 && text.trim().len() >= 3 && text.trim().chars().all(|c| c == '_') {
                typed
                    .push(((i, k), Rule { b: BBox { x: word.b.x, y: word.baseline + word.size * 0.1, w: word.b.w, h: 0.5 }, color: None }));
                continue;
            }
            words.push(word);
            from.push((i, k));
        }
    }
    let mut lines = strokes.to_vec();
    lines.extend(typed.iter().map(|t| t.1));
    let strokes = &lines[..];
    if words.len() < 6 || words.len() > net::MOST_WORDS {
        return Vec::new();
    }
    let seen = net::inputs(&words, strokes, BBox { x: 0.0, y: 0.0, w: page.width, h: page.height });
    let mut scores = net.run(&seen.boxes, &seen.chars);
    scores.part(&seen.boxes);
    let mut runs = scores.places(&seen.boxes);
    net::adopt(&mut runs, &seen.boxes);
    let places: Vec<Option<grid::Place>> = seen.run_of.iter().map(|r| runs[*r]).collect();
    let tables = places.iter().flatten().map(|p| p.table + 1).max().unwrap_or(0);
    let mut out = Vec::new();
    for t in 0..tables {
        let own: Vec<(usize, grid::Place)> =
            places.iter().enumerate().filter_map(|(i, p)| p.filter(|p| p.table == t).map(|p| (i, grid::Place { table: 0, ..p }))).collect();
        let (rows, cols) = own.iter().fold((0, 0), |a, (_, p)| (a.0.max(p.row + p.rows), a.1.max(p.col + p.cols)));
        if rows < 2 || cols < 2 || own.len() < 4 {
            continue;
        }
        // Paragraphs beside their section's number, or their bullets, aren't a table. One with cells
        // that long has lines.
        let mut held: HashMap<(usize, usize), usize> = HashMap::new();
        own.iter().for_each(|o| *held.entry((o.1.row, o.1.col)).or_default() += 1);
        let long: usize = held.values().filter(|n| **n > 24).sum();
        let around = own.iter().map(|o| words[o.0].b).reduce(union).unwrap();
        let ruled = strokes
            .iter()
            .filter(|r| {
                r.b.w > around.w * 0.5
                    && overlap_y(r.b, BBox { y: around.y - 8.0, h: around.h + 16.0, ..around }) >= 0.0
                    && overlap_x(r.b, around) > 0.0
            })
            .count();
        if long * 2 > own.len() && ruled < 2 {
            continue;
        }
        // Nor is a run of text cut where a formula is: columns stand apart, or have a line between them.
        let mut in_row = own.clone();
        in_row.sort_by(|a, b| a.1.row.cmp(&b.1.row).then(words[a.0].b.x.total_cmp(&words[b.0].b.x)));
        let (mut apart, mut tight) = (0, 0);
        for w in in_row.windows(2).filter(|w| w[0].1.row == w[1].1.row && w[0].1.col != w[1].1.col) {
            let (a, b) = (&words[w[0].0], &words[w[1].0]);
            if (a.baseline - b.baseline).abs() > a.size * 0.5 || b.b.x < a.b.x {
                continue;
            }
            let (from, to) = (a.b.right(), b.b.x);
            let y = a.baseline - a.size * 0.3;
            let wall = strokes.iter().any(|r| r.b.h > r.b.w && r.b.x > from - 2.0 && r.b.x < to + 2.0 && r.b.y < y && r.b.bottom() > y);
            if to - from < a.size.max(b.size) * 0.6 && !wall {
                tight += 1;
            } else {
                apart += 1;
            }
        }
        if tight * 3 > apart + tight {
            continue;
        }
        // And a table takes in every formula inside it.
        let mut mine = vec![false; words.len()];
        own.iter().for_each(|o| mine[o.0] = true);
        let within = |b: BBox| {
            let x = b.x + b.w * 0.5;
            x > around.x && x < around.right()
        };
        let (top, bottom) = own.iter().fold((f64::MAX, f64::MIN), |(t, b), o| (t.min(words[o.0].baseline), b.max(words[o.0].baseline)));
        let formula = |w: &Piece| w.text().contains(|c| math::stands_for(c).is_some());
        let left_out = words
            .iter()
            .zip(&mine)
            .filter(|(w, m)| !**m && formula(w) && w.baseline >= top - 1.0 && w.baseline <= bottom + 1.0 && within(w.b))
            .count();
        if left_out * 8 > own.len() {
            continue;
        }
        let places: Vec<grid::Place> = own.iter().map(|o| o.1).collect();
        let Some(mut built) = grid::build(own.iter().map(|o| words[o.0].clone()).collect(), &places) else { continue };
        let mut table = built.remove(0);
        // Nor are formulas one under the other, with their numbers.
        if table.rows.iter().filter(|r| is_formula_row(r.iter().map(|c| &c.pieces[..]))).count() * 2 >= table.rows.len() {
            continue;
        }
        look::dress(&mut table, None, strokes, page.painted());
        let mut taken: Vec<(usize, usize)> = own.iter().map(|o| from[o.0]).collect();
        taken.extend(typed.iter().filter(|t| overlap_x(t.1.b, table.bbox) > 0.0 && overlap_y(t.1.b, table.bbox) >= 0.0).map(|t| t.0));
        out.push((table, taken));
    }
    out
}

/// Whether a row's cells have nothing but one formula, or one and its number.
fn is_formula_row<'a>(cells: impl Iterator<Item = &'a [Piece]>) -> bool {
    let filled: Vec<&[Piece]> = cells.filter(|c| c.iter().any(|p| p.chars() > 0)).collect();
    let formula = |c: &[Piece]| c.iter().all(Piece::is_equation);
    let number = |c: &[Piece]| matches!(c, [one] if is_equation_number(&one.text()));
    match filled[..] {
        [a] => formula(a),
        [a, b] => formula(a) && number(b),
        _ => false,
    }
}

/// Reads a page's tables by rule and with the network, and keeps whichever reading of each
/// explains the page better.
fn best_tables(net: Option<&net::Net>, page: &Page, strokes: &[Rule], text_width: f64) -> Read {
    let own = read_tables(page, page.pieces.clone(), strokes, text_width);
    let Some(net) = net else { return own };
    let over = |a: BBox, b: BBox| overlap_x(a, b).max(0.0) * overlap_y(a, b).max(0.0);
    let mut chosen = Vec::new();
    for (table, words) in proposed(net, page, strokes) {
        let rivals: Vec<&TableBuild> =
            own.tables.iter().filter(|t| over(t.bbox, table.bbox) > 0.2 * (t.bbox.w * t.bbox.h).min(table.bbox.w * table.bbox.h)).collect();
        // The rules keep a table only where they take in all its words and follow the drawn lines
        // clearly better.
        let keep = match rivals[..] {
            [own] => own.strain.words * 33 >= table.strain.words * 32 && own.strain.score() + 0.09 < table.strain.score(),
            _ => false,
        };
        if !keep {
            chosen.push((table, words));
        }
    }
    if chosen.is_empty() {
        return own;
    }
    let taken: std::collections::HashSet<(usize, usize)> = chosen.iter().flat_map(|c| c.1.iter().copied()).collect();
    let mut rest = Vec::new();
    for (i, piece) in page.pieces.iter().enumerate() {
        let split = grid::words(piece);
        if !(0..split.len()).any(|k| taken.contains(&(i, k))) {
            rest.push(piece.clone());
            continue;
        }
        rest.extend(split.into_iter().enumerate().filter(|(k, _)| !taken.contains(&(i, *k))).map(|(_, w)| w));
    }
    let mut read = read_tables(page, rest, strokes, text_width);
    for (table, _) in chosen {
        // What's left of a reading this one replaces.
        let near = BBox { x: table.bbox.x - 3.0, y: table.bbox.y - 3.0, w: table.bbox.w + 6.0, h: table.bbox.h + 6.0 };
        for (used, b) in read
            .used_rules
            .iter_mut()
            .zip(page.rules.iter().map(|r| r.b))
            .chain(read.used_boxes.iter_mut().zip(page.boxes.iter().map(|b| b.b)))
        {
            *used |= inside(near, b.x + b.w * 0.5, b.y + b.h * 0.5);
        }
        read.tables.push(table);
    }
    read
}

/// One page's paragraphs, tables, callout boxes and pictures, in reading order.
fn page_items(
    page: &Page,
    pictures: &[PictureIn],
    body: f64,
    geometry: &Geometry,
    net: Option<&net::Net>,
    floating: Option<&mut Vec<floats::Float>>,
) -> Vec<Item> {
    let area = (geometry.left, page.width - geometry.right);
    let text_width = (page.width - geometry.left - geometry.right).max(144.0);
    let strokes = look::strokes(&page.rules, &page.boxes, &page.paint);
    let Read { mut tables, mut lines, rotated, used_rules, used_boxes } = best_tables(net, page, &strokes, text_width);
    // A drop cap is one only in the page's own text.
    let cells = tables.iter_mut().flat_map(|t| &mut t.rows).flatten().flat_map(|c| &mut c.pieces);
    cells.for_each(columns::put_back);
    let picture_boxes: Vec<BBox> =
        page.pictures.iter().map(|&i| BBox { x: pictures[i].x, y: pictures[i].y, w: pictures[i].w, h: pictures[i].h }).collect();
    let mut gutters = columns::gutters(&page.pieces);
    gutters.extend(columns::of_prose(&gutters, &page.pieces, &page.rules, &page.boxes));
    rejoin_prose(&mut lines, &gutters);
    if floating.is_some() {
        columns::contents(&mut lines);
    }
    // Tables take part as wholes: their cells side by side aren't columns of text.
    let table_boxes: Vec<BBox> = tables.iter().map(|t| t.bbox).collect();
    let mut boxes = picture_boxes.clone();
    boxes.extend(&table_boxes);
    let mut columns = assign_columns(&mut lines, &boxes, body * 0.9, area);
    let table_columns = columns.split_off(picture_boxes.len());
    let picture_columns = columns;
    let rest: Vec<Piece> = lines.into_iter().flatten().collect();
    let paragraphs = group_paragraphs(rest);
    let rotated_paragraphs = group_rotated_paragraphs(rotated, area);

    let span = |cols: &mut dyn Iterator<Item = (f64, f64)>| cols.fold((f64::MAX, f64::MIN), |(l, r), (a, b)| (l.min(a), r.max(b)));
    let mut positioned: Vec<(BBox, (ItemKind, Column))> = Vec::new();
    for paragraph in paragraphs {
        let b = paragraph.iter().map(|p| p.b).reduce(union).unwrap();
        let column = span(&mut paragraph.iter().map(|p| p.col));
        positioned.push((b, (ItemKind::Para(paragraph), column)));
    }
    for paragraph in rotated_paragraphs {
        let b = paragraph.iter().map(|p| p.b).reduce(union).unwrap();
        positioned.push((b, (ItemKind::Para(paragraph), area)));
    }
    for (n, table) in tables.into_iter().enumerate() {
        positioned.push((table_boxes[n], (ItemKind::Table(table), table_columns[n])));
    }
    for (n, &picture) in page.pictures.iter().enumerate() {
        positioned.push((picture_boxes[n], (ItemKind::Picture(picture), picture_columns[n])));
    }

    // Wrap paragraphs enclosed by a shaded or bordered box (callout, banner, card) into a callout container.
    let remaining_rules: Vec<Rule> = page.rules.iter().enumerate().filter(|(i, _)| !used_rules[*i]).map(|(_, r)| *r).collect();
    let remaining_boxes: Vec<PageBox> = page.boxes.iter().enumerate().filter(|(i, _)| !used_boxes[*i]).map(|(_, b)| *b).collect();
    wrap_callouts(&mut positioned, &remaining_boxes, &remaining_rules, area, page.width, page.height);
    for (_, (kind, _)) in &mut positioned {
        if let ItemKind::Callout(callout) = kind {
            for child in &mut callout.items {
                match &mut child.kind {
                    ItemKind::Para(lines) => lines.iter_mut().for_each(columns::put_back),
                    ItemKind::Table(t) => t.rows.iter_mut().flatten().flat_map(|c| &mut c.pieces).for_each(columns::put_back),
                    _ => {}
                }
            }
        }
    }

    let ordered = reading_order(positioned, page.is_rtl(), body * 0.9, 0);
    let mut items: Vec<Item> = Vec::new();
    for (b, (kind, mut column)) in ordered {
        // Text that fills most of the page's width sits between the margins.
        if column.1 - column.0 >= text_width * 0.75 {
            column = (column.0.min(geometry.left), column.1.max(page.width - geometry.right));
        }
        let space_before = match items.last() {
            Some(prev) if prev.b.bottom() <= b.y + 1.0 => b.y - prev.b.bottom(),
            Some(_) => 0.0,
            None => b.y - geometry.top,
        };
        let item = Item {
            b,
            kind,
            space_before: space_before.max(0.0),
            column,
            page_break: false,
            frame: 0,
            slot: 0,
            end_slot: None,
            set: None,
            floats: Vec::new(),
        };
        // A paragraph that runs on from the foot of one column to the top of the next.
        if let Some(prev) = items.last_mut().filter(|_| floating.is_none()) {
            if b.y < prev.b.bottom() - 1.0 && column.0 >= prev.column.1 - 1.0 && continues_across_pages(prev, &item, body) {
                if let (ItemKind::Para(a), ItemKind::Para(more)) = (&mut prev.kind, item.kind) {
                    a.extend(more);
                }
                continue;
            }
        }
        items.push(item);
    }
    if let Some(out) = floating {
        *out = floats::take(&mut items, &remaining_rules, &remaining_boxes, &picture_boxes);
    }
    items
}

/// Gives each line piece the edges of the column it sits in (and returns the pictures'), by
/// splitting the page where it splits into side-by-side columns.
fn assign_columns(lines: &mut [Vec<Piece>], pictures: &[BBox], min_gap: f64, area: (f64, f64)) -> Vec<(f64, f64)> {
    let mut boxes: Vec<(BBox, usize)> =
        lines.iter().flatten().map(|p| p.b).chain(pictures.iter().copied()).enumerate().map(|(i, b)| (b, i)).collect();
    let mut out = vec![(0.0, 0.0); boxes.len()];
    split_columns(&mut boxes, min_gap, 0, area, &mut out);
    let mut at = 0;
    for piece in lines.iter_mut().flatten() {
        piece.col = out[at];
        at += 1;
    }
    out[at..].to_vec()
}

/// `area` is the page's text area: what a page with no columns, or text across them, sits in.
fn split_columns(boxes: &mut [(BBox, usize)], min_gap: f64, depth: u8, area: (f64, f64), out: &mut [(f64, f64)]) {
    let extent = |set: &[(BBox, usize)]| set.iter().fold((f64::MAX, f64::MIN), |(l, r), (b, _)| (l.min(b.x), r.max(b.right())));
    let mut whole = extent(boxes);
    if depth == 0 {
        whole = (whole.0.min(area.0), whole.1.max(area.1));
    }
    let split = (boxes.len() > 1 && depth < 8).then(|| column_cut(boxes, min_gap)).flatten();
    if let Some(split) = split {
        boxes.sort_by_key(|(b, _)| {
            if b.right() <= split {
                0
            } else if b.x >= split {
                2
            } else {
                1
            }
        });
        let left = boxes.iter().take_while(|(b, _)| b.right() <= split).count();
        let right = boxes.iter().rev().take_while(|(b, _)| b.x >= split).count();
        // Side-by-side columns have some length; a label beside a line of text doesn't.
        if left >= 3 && right >= 3 {
            let n = boxes.len();
            for (_, i) in &boxes[left..n - right] {
                out[*i] = whole;
            }
            let (head, tail) = boxes.split_at_mut(n - right);
            split_columns(&mut head[..left], min_gap, depth + 1, area, out);
            split_columns(tail, min_gap, depth + 1, area, out);
            return;
        }
    }
    for (_, i) in boxes.iter() {
        out[*i] = whole;
    }
}

/// Pieces on the same baseline, left to right, with those that sit close together joined.
/// For each piece that's raised or lowered beside a bigger one, that one's baseline and left edge.
/// The pieces are in order of their baselines. (On its own so that a browser compiles only this
/// again when it's busy, not all of what calls it, which takes a lot of memory.)
#[inline(never)]
fn hosts(pieces: &[Piece]) -> Vec<Option<(f64, f64)>> {
    let tallest = pieces.iter().map(|p| p.size).filter(|s| s.is_finite()).fold(0.0, f64::max).min(200.0);
    pieces
        .iter()
        .map(|small| if small.size < tallest * 0.85 && small.b.w <= small.size * 6.0 { host(pieces, small, tallest) } else { None })
        .collect()
}

fn host(pieces: &[Piece], small: &Piece, tallest: f64) -> Option<(f64, f64)> {
    // Those on lines about as high. (A page has far fewer; more is a drawing made of letters.)
    const MOST: usize = 600;
    let reach = (small.size * 2.5).min(tallest) * 1.5;
    let from = pieces.partition_point(|p| p.baseline < small.baseline - reach);
    let middle = small.b.y + small.b.h * 0.5;
    let mut best: Option<(f64, &Piece)> = None;
    for p in pieces[from..].iter().take(MOST).take_while(|p| p.baseline <= small.baseline + reach) {
        let bigger = small.size < p.size * 0.85 && small.size > p.size * 0.4;
        let beside = || (small.b.x - p.b.right()).abs() < p.size * 0.35 || (p.b.x - small.b.right()).abs() < p.size * 0.35;
        if bigger && middle > p.b.y - p.size * 0.15 && middle < p.b.bottom() + p.size * 0.1 && beside() {
            let apart = (p.baseline - small.baseline).abs();
            if best.is_none_or(|b| apart < b.0) {
                best = Some((apart, p));
            }
        }
    }
    best.map(|(_, p)| (p.baseline, p.b.x))
}

fn lines(mut pieces: Vec<Piece>, gutters: &[columns::Gutter]) -> Vec<Vec<Piece>> {
    pieces.sort_by(|a, b| a.baseline.total_cmp(&b.baseline).then(a.b.x.total_cmp(&b.b.x)));
    // Raised and lowered letters go with the text right beside them, wherever their own line is.
    let hosts = hosts(&pieces);
    let mut raised: Vec<(Piece, (f64, f64))> = Vec::new();
    let mut hosts = hosts.into_iter();
    pieces.retain(|p| {
        let host = hosts.next().flatten();
        raised.extend(host.map(|h| (p.clone(), h)));
        host.is_none()
    });
    let mut lines: Vec<Vec<Piece>> = Vec::new();
    for piece in pieces {
        if let Some(line) = lines.last_mut() {
            let first = &line[0];
            let same = (piece.baseline - first.baseline).abs() < 0.35 * piece.size.min(first.size)
                || (piece.size < first.size * 0.85
                    && piece.b.y + piece.b.h * 0.5 > first.b.y
                    && piece.b.y + piece.b.h * 0.5 < first.b.bottom());
            if same && !line.iter().any(|p| overlap_x(p.b, piece.b) > piece.b.w.min(p.b.w) * 0.5) {
                line.push(piece);
                continue;
            }
        }
        lines.push(vec![piece]);
    }
    let key = |baseline: f64, x: f64| (baseline.to_bits(), x.to_bits());
    let mut line_of: HashMap<(u64, u64), usize> = HashMap::new();
    if !raised.is_empty() {
        line_of.extend(lines.iter().enumerate().flat_map(|(i, l)| l.iter().map(move |p| (key(p.baseline, p.b.x), i))));
    }
    for (piece, (baseline, x)) in raised {
        match line_of.get(&key(baseline, x)) {
            Some(&i) => lines[i].push(piece),
            None => lines.push(vec![piece]),
        }
    }
    // Each column's part of a line is joined on its own.
    let join = |mut line: Vec<Piece>| {
        line.sort_by(|a, b| a.b.x.total_cmp(&b.b.x));
        let parts = line.chunk_by(|a, b| !gutters.iter().any(|g| g.between(a, b)));
        parts.flat_map(|part| join_line(part.to_vec())).collect()
    };
    lines.into_iter().map(join).collect()
}

/// Joins words that are spread evenly to fill their column: justified text with few words in a line.
fn join_spread(line: Vec<Piece>) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    let mut at = 0;
    while at < line.len() {
        // (What's beside them can be another column's.)
        let least = if line.len() == 3 { 3 } else { 4 };
        let end = (at + least..=line.len()).rev().find(|&end| is_spread(&line[at..end]));
        let Some(end) = end else {
            out.push(line[at].clone());
            at += 1;
            continue;
        };
        let mut whole = line[at].clone();
        for word in &line[at + 1..end] {
            let gap = word.b.x - whole.b.right();
            absorb(&mut whole, word.clone(), gap, false);
        }
        out.push(whole);
        at = end;
    }
    out
}

/// Whether words are as far from one another. A table's cells hardly ever are, each a single word.
fn is_spread(line: &[Piece]) -> bool {
    if line.len() < 3 {
        return false;
    }
    let size = line[0].size;
    let first = line[1].b.x - line[0].b.right();
    if line.windows(2).any(|w| (w[1].b.x - w[0].b.right() - first).abs() >= size * 0.1) {
        return false;
    }
    let range = |of: &mut dyn Iterator<Item = f64>| of.fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(v), h.max(v)));
    let (least, most) = range(&mut line.windows(2).map(|w| w[1].b.x - w[0].b.right()));
    let (short, long) = range(&mut line.iter().map(|p| p.b.w));
    let words = line.iter().filter(|p| p.text().chars().filter(|c| c.is_alphabetic()).count() >= 2).count();
    let single = |p: &Piece| p.angle == 0.0 && !p.ocr && !p.text().trim().contains(char::is_whitespace);
    line.iter().all(single)
        && least > 0.0
        && most < size * 9.0
        && most - least < size * 0.1
        && long - short > size
        && words * 2 > line.len()
}

fn join_line(mut line: Vec<Piece>) -> Vec<Piece> {
    let rtl = {
        let rtl: usize = line.iter().filter(|p| p.rtl).map(Piece::chars).sum();
        rtl * 2 > line.iter().map(Piece::chars).sum::<usize>()
    };
    if rtl {
        line.sort_by(|a, b| b.b.right().total_cmp(&a.b.right()));
        return join_pieces(line, true);
    }
    line.sort_by(|a, b| a.b.x.total_cmp(&b.b.x));
    if line.len() >= 3 && line.len() < 60 {
        line = join_spread(line);
    }
    // A formula and its number, each where the page has it.
    let numbered = line.len() >= 2
        && is_equation_number(&line[line.len() - 1].text())
        && line[line.len() - 1].b.x - line[line.len() - 2].b.right() > line[0].size;
    let number = if numbered { line.pop() } else { None };
    let mut joined = join_pieces(line, false);
    let Some(number) = number else { return joined };
    if joined.len() == 1 && joined[0].is_equation() {
        let eq = &mut joined[0];
        eq.tabs = vec![(eq.b.x, false), (number.b.right(), true)];
        if let Some(first) = eq.spans.first_mut() {
            first.text.insert(0, '\t');
        }
        if let Some(last) = eq.spans.last_mut() {
            last.text = last.text.trim_end().to_string() + "\t";
        }
        eq.b = union(eq.b, number.b);
        eq.spans.extend(number.spans);
        return joined;
    }
    joined.push(number);
    join_pieces(joined, false)
}

/// Joins the pieces of a line, in the order they're read, that sit close together.
fn join_pieces(line: Vec<Piece>, rtl: bool) -> Vec<Piece> {
    // (What follows it can be in several pieces, with a formula in it.)
    let count = if line.windows(2).skip(1).all(|w| w[1].b.x - w[0].b.right() < w[0].size * 0.8) { line.len().min(2) } else { line.len() };
    let mut out: Vec<Piece> = Vec::new();
    for mut piece in line {
        if let Some(first) = piece.spans.first_mut() {
            if let Some(bullet) = normalize_bullet(&first.text) {
                first.text = bullet;
            }
        }
        let only = out.len() == 1;
        if let Some(prev) = out.last_mut() {
            let gap = if rtl { prev.b.x - piece.b.right() } else { piece.b.x - prev.b.right() };
            let s = prev.size.max(piece.size);
            // Recognized text reads a bullet as a letter (`e`, `o`): one character on its own,
            // in no font, set apart before the text.
            let read_bullet = only
                && prev.spans.iter().all(|sp| sp.font.is_none())
                && prev.text().trim().chars().count() == 1
                && prev.text().trim().chars().all(|c| matches!(c, 'e' | 'o' | '°' | '«' | '»' | '©' | '®' | '*' | '+'))
                && gap > s * 0.5;
            if read_bullet {
                if let Some(first) = prev.spans.first_mut() {
                    first.text = "•".into();
                }
            }
            // A minus sign touches its amount, and is no bullet.
            let amount =
                piece.text().trim_start().starts_with(|c: char| c.is_ascii_digit() || matches!(c, '$' | '€' | '£' | '¥' | '.' | ','));
            let sign = matches!(prev.text().trim(), "-" | "–" | "−") && amount && gap < s * 0.15;
            let marker = only && prev.text_at.is_none() && is_marker(&prev.text()) && gap < s * 8.0 && !sign;
            // A heading's number, set a space apart from its title: `2.1   Methods`.
            let number = only && count == 2 && is_section_number(&prev.text()) && gap < s * 4.0 && piece.size >= prev.size * 0.9;
            // Wider gaps separate table cells and columns; `rejoin_prose` closes those that aren't.
            if number {
                if let Some(last) = prev.spans.last_mut().filter(|_| gap > s * 0.7) {
                    last.text = last.text.trim_end().to_string() + "\u{2003}";
                }
                absorb(prev, piece, gap, false);
                continue;
            }
            if gap < s * 0.8 || marker {
                if marker {
                    prev.text_at = Some(piece.start());
                }
                absorb(prev, piece, gap, marker);
                continue;
            }
        }
        out.push(piece);
    }
    if !rtl {
        return out;
    }
    out.sort_by(|a, b| a.b.x.total_cmp(&b.b.x));
    out
}

/// Appends `piece`, which follows `prev` on its line `gap` points further on.
fn absorb(prev: &mut Piece, piece: Piece, gap: f64, marker: bool) {
    let s = prev.size.max(piece.size);
    let separator = if marker && gap > s * 0.6 { "\t" } else { " " };
    let needs_space = !prev.text().ends_with(char::is_whitespace) && !piece.text().starts_with(char::is_whitespace);
    // Letters placed one by one stand a little apart without being words.
    let single = |t: &str| t.trim().chars().count() == 1 && t.trim().chars().all(char::is_alphabetic);
    let letters = single(&piece.text()) && prev.spans.last().is_some_and(|l| single(&l.text));
    if needs_space && gap > s * if letters { 0.22 } else { 0.1 } || marker {
        if let Some(last) = prev.spans.last_mut() {
            last.text = last.text.trim_end().to_string();
            last.text.push_str(separator);
        }
    }
    prev.b = union(prev.b, piece.b);
    if piece.size > prev.size {
        prev.size = piece.size;
        prev.baseline = piece.baseline;
    }
    prev.spans.extend(piece.spans);
}

/// Joins the parts of a line split at a wide gap, unless the lines around it leave the same gap
/// (a gutter between columns, or a tab stop in a form).
fn rejoin_prose(lines: &mut [Vec<Piece>], gutters: &[columns::Gutter]) {
    for i in 0..lines.len() {
        if lines[i].len() < 2 {
            continue;
        }
        let rtl = lines[i].iter().filter(|p| p.rtl).count() * 2 > lines[i].len();
        let baseline = lines[i][0].baseline;
        let size = lines[i].iter().map(|p| p.size).fold(0.0, f64::max);
        let neighbors: Vec<usize> = (i.saturating_sub(3)..(i + 4).min(lines.len()))
            .filter(|&j| j != i && (lines[j][0].baseline - baseline).abs() <= size * 5.0)
            .collect();
        let mut pieces = std::mem::take(&mut lines[i]);
        let apart = |a: &Piece, b: &Piece| gutters.iter().any(|g| g.between(a, b));
        let count = if pieces.windows(2).any(|w| apart(&w[0], &w[1])) { 0 } else { pieces.len() };
        if rtl {
            pieces.reverse();
        }
        let mut out: Vec<Piece> = Vec::new();
        for piece in pieces {
            if let Some(prev) = out.last_mut().filter(|prev| !apart(prev, &piece)) {
                let (left, right) = if rtl { (piece.b.right(), prev.b.x) } else { (prev.b.right(), piece.b.x) };
                let gap = right - left;
                // Text runs across the whole gap in the lines around: a wide space in justified text.
                let covered =
                    neighbors.iter().filter(|&&j| lines[j].iter().any(|p| p.b.x < left + 1.0 && p.b.right() > right - 1.0)).count();
                if gap < size * 3.0 && !neighbors.is_empty() && covered * 2 >= neighbors.len() && covered >= 1 {
                    absorb(prev, piece, gap, false);
                    continue;
                }
                // Two parts of a line on their own, such as a heading and its marks set to the
                // right: one paragraph with a tab between, unless the lines around share the gap.
                let gutter =
                    neighbors.iter().any(|&j| lines[j].windows(2).any(|w| w[0].b.right() < right && (w[1].b.x - right).abs() < size));
                if count == 2 && !rtl && !gutter {
                    let to_right = piece.b.right() >= piece.col.1.max(prev.col.1) - size;
                    prev.tabs.push(if to_right { (piece.b.right(), true) } else { (piece.b.x, false) });
                    if let Some(last) = prev.spans.last_mut() {
                        last.text = last.text.trim_end().to_string();
                        last.text.push('\t');
                    }
                    prev.b = union(prev.b, piece.b);
                    prev.spans.extend(piece.spans);
                    continue;
                }
            }
            out.push(piece);
        }
        out.sort_by(|a, b| a.b.x.total_cmp(&b.b.x));
        lines[i] = out;
    }
}

/// Snaps sorted coordinates within `tol` points into averaged unique grid lines.
fn snap_coords(mut vals: Vec<f64>, tol: f64) -> Vec<f64> {
    vals.sort_by(f64::total_cmp);
    let mut clusters: Vec<(f64, usize)> = Vec::new();
    for v in vals {
        if let Some((sum, n)) = clusters.last_mut() {
            if (v - *sum / *n as f64).abs() <= tol {
                *sum += v;
                *n += 1;
                continue;
            }
        }
        clusters.push((v, 1));
    }
    clusters.into_iter().map(|(sum, n)| sum / n as f64).collect()
}

fn overlap_y(a: BBox, b: BBox) -> f64 {
    a.bottom().min(b.bottom()) - a.y.max(b.y)
}

fn fill_for_box<'a>(boxes: impl IntoIterator<Item = &'a PageBox>, cell: BBox) -> Option<Rgb> {
    let area = cell.w * cell.h;
    if area <= 0.0 {
        return None;
    }
    let mut hit = None;
    for bx in boxes {
        let Some(fill) = bx.fill else { continue };
        let ox = overlap_x(bx.b, cell).max(0.0);
        let oy = overlap_y(bx.b, cell).max(0.0);
        if ox * oy >= area * 0.6 {
            hit = Some(fill);
        }
    }
    hit
}

fn text_direction_for(pieces: &[Piece]) -> Option<&'static str> {
    if pieces.is_empty() || !pieces.iter().all(|p| p.angle.abs() > 1.0) {
        return None;
    }
    // PDFium char angle is clockwise in display space: ~270 deg reads upward (bottom-to-top, btLr),
    // ~90 deg reads downward (top-to-bottom, tbRl).
    let a = pieces[0].angle.rem_euclid(360.0);
    if (225.0..=315.0).contains(&a) {
        Some("btLr")
    } else if (45.0..=135.0).contains(&a) {
        Some("tbRl")
    } else {
        None
    }
}

/// The order rotated pieces are read in. Text reading downward has its next line to the left; text
/// reading upward has it to the right, and starts at the bottom.
fn rotated_order(a: &Piece, b: &Piece) -> std::cmp::Ordering {
    if text_direction_for(std::slice::from_ref(a)) == Some("tbRl") {
        b.b.x.total_cmp(&a.b.x).then(a.b.y.total_cmp(&b.b.y))
    } else {
        a.b.x.total_cmp(&b.b.x).then(b.b.y.total_cmp(&a.b.y))
    }
}

/// Index rules by snapped coordinate and by the cells they cover along that line.
/// Visit rules in their original order so equally thick borders keep the first color.
fn grid_edges(rules: &[Rule], lines: &[f64], stops: &[f64], horizontal: bool) -> Vec<Vec<Option<BorderSpec>>> {
    let n = stops.len() - 1;
    let mut edges = vec![vec![None; n]; lines.len()];
    // For a span of at most four points the four-point tolerance accepts
    // even zero overlap. Fill those slots once per line after visiting its rules.
    let narrow: Vec<_> = (0..n).filter(|&i| stops[i + 1] - stops[i] <= 4.0).collect();
    let mut widest = vec![None; lines.len()];
    let set = |edge: &mut Option<BorderSpec>, spec: BorderSpec| {
        if edge.is_none_or(|old| spec.width_pt > old.width_pt) {
            *edge = Some(spec);
        }
    };
    for &Rule { b, color } in rules {
        let (pos, width, start, end) =
            if horizontal { (b.y + b.h * 0.5, b.h, b.x, b.right()) } else { (b.x + b.w * 0.5, b.w, b.y, b.bottom()) };
        let spec = BorderSpec { width_pt: width.max(0.5), color };
        let first = stops[1..].partition_point(|&v| v <= start);
        let last = stops[..n].partition_point(|&v| v < end);
        let lo = lines.partition_point(|&v| pos - v > 3.0);
        let hi = lines.partition_point(|&v| v - pos <= 3.0);
        for line in lo..hi {
            set(&mut widest[line], spec);
            for k in first..last {
                let span = stops[k + 1] - stops[k];
                let overlap = end.min(stops[k + 1]) - start.max(stops[k]);
                if overlap >= span * 0.6 || overlap >= span - 4.0 {
                    set(&mut edges[line][k], spec);
                }
            }
        }
    }
    for (line, best) in edges.iter_mut().zip(widest) {
        for &k in &narrow {
            line[k] = best;
        }
    }
    edges
}

/// Finds ruled 2D grid tables directly from intersecting horizontal and vertical rules, preserving
/// column/row spans (`col_span`/`row_span`), multi-line wrapped cells, per-cell shading, borders,
/// and rotated table headers.
fn find_ruled_tables(
    pieces: &mut Vec<Piece>,
    rotated: &mut Vec<Piece>,
    hints: &[TableHint],
    rules: &[Rule],
    boxes: &[PageBox],
    used_rules: &mut [bool],
    used_boxes: &mut [bool],
) -> Vec<TableBuild> {
    // Keep candidate grid rules: horizontal or vertical lines of meaningful length.
    let mut cand: Vec<(usize, bool)> = Vec::new();
    for (idx, r) in rules.iter().enumerate() {
        let horiz = r.b.w > r.b.h * 2.0 && r.b.w >= 12.0 && r.b.h <= 4.0;
        let vert = r.b.h > r.b.w * 2.0
            && r.b.w <= 4.0
            && (r.b.h >= 12.0 || (r.b.h >= 6.0 && hints.iter().any(|h| h.drawn && h.contains(r.b.x, r.b.y + r.b.h / 2.0))));
        if horiz || vert {
            cand.push((idx, horiz));
        }
    }
    if cand.len() < 4 || cand.len() > 2000 {
        return Vec::new();
    }
    // Sort by top Y so intersection search stays fast.
    cand.sort_by(|&(a, _), &(b, _)| rules[a].b.y.total_cmp(&rules[b].b.y));
    let m = cand.len();
    let mut parent: Vec<usize> = (0..m).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    let tol = 3.0;
    for a in 0..m {
        let ba = rules[cand[a].0].b;
        for b in (a + 1)..m {
            let bb = rules[cand[b].0].b;
            if bb.y > ba.bottom() + tol {
                break;
            }
            if ba.x - tol <= bb.right() && bb.x - tol <= ba.right() && ba.y - tol <= bb.bottom() && bb.y - tol <= ba.bottom() {
                let ra = find(&mut parent, a);
                let rb = find(&mut parent, b);
                if ra != rb {
                    parent[rb] = ra;
                }
            }
        }
    }
    let mut groups: HashMap<usize, Vec<(usize, bool)>> = HashMap::new();
    for (i, item) in cand.into_iter().enumerate() {
        let root = find(&mut parent, i);
        groups.entry(root).or_default().push(item);
    }

    let mut tables = Vec::new();
    let mut consumed_pieces = vec![false; pieces.len()];
    let mut consumed_rotated = vec![false; rotated.len()];
    for group in groups.into_values() {
        let h_rules: Vec<Rule> = group.iter().filter(|(_, h)| *h).map(|&(i, _)| rules[i]).collect();
        let v_rules: Vec<Rule> = group.iter().filter(|(_, h)| !*h).map(|&(i, _)| rules[i]).collect();
        if h_rules.len() < 2 || v_rules.len() < 2 {
            continue;
        }
        let mut ys = snap_coords(h_rules.iter().map(|r| r.b.y + r.b.h * 0.5).collect(), 2.5);
        let mut x_coords: Vec<f64> = v_rules.iter().map(|r| r.b.x + r.b.w * 0.5).collect();
        // Open-sided ruled tables (like IRS forms and financial grids) have horizontal rules that
        // extend beyond the outermost vertical divider; include their outer edges as column bounds.
        if let (Some(min_hx), Some(max_hx)) =
            (h_rules.iter().map(|r| r.b.x).reduce(f64::min), h_rules.iter().map(|r| r.b.right()).reduce(f64::max))
        {
            let min_vx = x_coords.iter().copied().reduce(f64::min).unwrap_or(min_hx);
            let max_vx = x_coords.iter().copied().reduce(f64::max).unwrap_or(max_hx);
            if min_hx < min_vx - 12.0 {
                x_coords.push(min_hx);
            }
            if max_hx > max_vx + 12.0 {
                x_coords.push(max_hx);
            }
        }
        let xs = snap_coords(x_coords, 2.5);
        if ys.len() < 3 || xs.len() < 3 || ys.len() > 201 || xs.len() > 31 {
            continue;
        }
        let nrows = ys.len() - 1;
        let ncols = xs.len() - 1;
        let bbox = BBox { x: xs[0], y: ys[0], w: xs[ncols] - xs[0], h: ys[nrows] - ys[0] };
        if bbox.w < 40.0 || bbox.h < 16.0 {
            continue;
        }

        // Gather pieces inside the grid's outer bounds (upright + rotated).
        let mut inside_p: Vec<(bool, usize)> = Vec::new();
        for (i, p) in pieces.iter().enumerate() {
            if consumed_pieces[i] {
                continue;
            }
            let (cx, cy) = (p.b.x + p.b.w * 0.5, p.b.y + p.b.h * 0.5);
            if cx >= bbox.x - 2.0 && cx <= bbox.right() + 2.0 && cy >= bbox.y - 2.0 && cy <= bbox.bottom() + 2.0 {
                inside_p.push((false, i));
            }
        }
        for (i, p) in rotated.iter().enumerate() {
            if consumed_rotated[i] {
                continue;
            }
            let (cx, cy) = (p.b.x + p.b.w * 0.5, p.b.y + p.b.h * 0.5);
            if cx >= bbox.x - 2.0 && cx <= bbox.right() + 2.0 && cy >= bbox.y - 2.0 && cy <= bbox.bottom() + 2.0 {
                inside_p.push((true, i));
            }
        }
        if inside_p.len() < 2 {
            continue;
        }
        let get_piece = |is_rot: bool, idx: usize| -> &Piece {
            if is_rot {
                &rotated[idx]
            } else {
                &pieces[idx]
            }
        };

        // Some grids only draw rules under the header and above the total. Separate adjacent
        // confirmed data rows inside one band without drawing any extra borders.
        let mut splits = Vec::new();
        if hints.iter().any(|h| h.rows.len() > nrows && h.contains(bbox.x + bbox.w / 2.0, bbox.y + bbox.h / 2.0))
            && inside_p.iter().all(|&(rot, _)| !rot)
        {
            let text = lines(inside_p.iter().map(|&(_, idx)| pieces[idx].clone()).collect(), &[]);
            for pair in text.windows(2) {
                let a = &pair[0][0];
                let b = &pair[1][0];
                let mid = (a.b.y + a.b.h / 2.0 + b.b.y + b.b.h / 2.0) / 2.0;
                if b.baseline - a.baseline > 5.0
                    && !ys.iter().any(|y| *y > a.baseline - 1.0 && *y < b.baseline)
                    && mid > ys[0] + 3.0
                    && mid < ys[nrows] - 3.0
                    // Multiline headers and prose can align like rows too.
                    && pair.iter().all(|row| row.iter().flat_map(|p| &p.spans).any(|s| s.text.chars().any(|c| c.is_ascii_digit())))
                    && hinted_row(hints, &pair[0], false)
                    && hinted_row(hints, &pair[1], false)
                {
                    splits.push(mid);
                }
            }
        }
        if ys.len() + splits.len() > 201 {
            splits.clear();
        } else if !splits.is_empty() {
            ys.extend_from_slice(&splits);
            ys.sort_by(f64::total_cmp);
        }
        let nrows = ys.len() - 1;
        let h_edges = grid_edges(&h_rules, &ys, &xs, true);
        let v_edges = grid_edges(&v_rules, &xs, &ys, false);
        let h_edge = |yi: usize, c: usize| h_edges[yi][c];
        let v_edge = |xi: usize, r: usize| v_edges[xi][r];

        let mut fills = vec![Vec::new(); nrows];
        for bx in boxes.iter().filter(|b| b.fill.is_some()) {
            let first = ys[1..].partition_point(|&y| y < bx.b.y);
            let last = ys[..nrows].partition_point(|&y| y <= bx.b.bottom());
            for row in fills.iter_mut().take(last).skip(first) {
                row.push(bx);
            }
        }

        // Precompute per-unit-cell fill colors and piece counts so spans don't merge across
        // distinct fills or separate unruled columns.
        let mut unit_fills = vec![vec![None; ncols]; nrows];
        let mut unit_has_text = vec![vec![false; ncols]; nrows];
        for r in 0..nrows {
            for c in 0..ncols {
                let cb = BBox { x: xs[c], y: ys[r], w: xs[c + 1] - xs[c], h: ys[r + 1] - ys[r] };
                unit_fills[r][c] = fill_for_box(fills[r].iter().copied(), cb);
            }
        }
        let find_band = |coords: &[f64], v: f64| coords[1..].partition_point(|&edge| edge + 1.0 < v).min(coords.len() - 2);
        let mut crossings = vec![vec![false; xs.len()]; nrows];
        for &(is_rot, idx) in &inside_p {
            let b = get_piece(is_rot, idx).b;
            let cy = b.y + b.h * 0.5;
            unit_has_text[find_band(&ys, cy)][find_band(&xs, b.x + b.w * 0.5)] = true;
            // A center within one point of a row edge counts on both sides.
            let first = ys[1..].partition_point(|&y| y + 1.0 < cy);
            let last = ys[..nrows].partition_point(|&y| y - 1.0 <= cy);
            let lo = xs.partition_point(|&x| x <= b.x + 1.5);
            let hi = xs.partition_point(|&x| x < b.right() - 1.5);
            if lo < hi {
                for row in &mut crossings[first..last] {
                    row[lo..hi].fill(true);
                }
            }
        }

        // Build rectangular merged regions from missing internal rules.
        let mut visited = vec![vec![false; ncols]; nrows];
        let mut grid: Vec<Vec<CellBuild>> = (0..nrows).map(|_| (0..ncols).map(|_| CellBuild::empty()).collect()).collect();
        let mut owner_of = vec![vec![(0usize, 0usize); ncols]; nrows];
        let mut owner_boxes: Vec<(usize, usize, BBox)> = Vec::new();
        for r in 0..nrows {
            for c in 0..ncols {
                if visited[r][c] {
                    continue;
                }
                let fill = unit_fills[r][c];
                let mut left_has = unit_has_text[r][c];
                let mut cs = 1usize;
                while c + cs < ncols && !visited[r][c + cs] && v_edge(c + cs, r).is_none() && unit_fills[r][c + cs] == fill {
                    let right_has = unit_has_text[r][c + cs];
                    if left_has && right_has && !crossings[r][c + cs] {
                        break;
                    }
                    left_has |= right_has;
                    cs += 1;
                }
                let mut rs = 1usize;
                while r + rs < nrows {
                    let clear = (0..cs)
                        .all(|dc| !visited[r + rs][c + dc] && h_edge(r + rs, c + dc).is_none() && unit_fills[r + rs][c + dc] == fill);
                    let aligned_sides = (c == 0 || v_edge(c, r + rs).is_some()) && (c + cs == ncols || v_edge(c + cs, r + rs).is_some());
                    if !clear || !aligned_sides || splits.contains(&ys[r + rs]) {
                        break;
                    }
                    rs += 1;
                }
                for rr in r..r + rs {
                    for cc in c..c + cs {
                        visited[rr][cc] = true;
                        owner_of[rr][cc] = (r, c);
                        if rr != r || cc != c {
                            grid[rr][cc].covered = true;
                        }
                    }
                }
                let cb = BBox { x: xs[c], y: ys[r], w: xs[c + cs] - xs[c], h: ys[r + rs] - ys[r] };
                let top_b = (0..cs).find_map(|dc| h_edge(r, c + dc));
                let bot_b = (0..cs).find_map(|dc| h_edge(r + rs, c + dc));
                let left_b = (0..rs).find_map(|dr| v_edge(c, r + dr));
                let right_b = (0..rs).find_map(|dr| v_edge(c + cs, r + dr));
                grid[r][c].col_span = cs as u32;
                grid[r][c].row_span = rs as u32;
                // A box covering 60% of the merged area has to cross its
                // vertical midpoint. That row preserves the original paint order.
                grid[r][c].fill = if cs == 1 && rs == 1 {
                    fill
                } else {
                    let mid = ys[..nrows].partition_point(|&y| y <= cb.y + cb.h * 0.5).saturating_sub(1);
                    fill_for_box(fills[mid].iter().copied(), cb).or(fill)
                };
                grid[r][c].borders = Some([top_b, right_b, bot_b, left_b]);
                owner_boxes.push((r, c, cb));
            }
        }

        // Place pieces into their owning merged cells.
        for &(is_rot, idx) in &inside_p {
            let p = get_piece(is_rot, idx);
            let r = find_band(&ys, p.b.y + p.b.h * 0.5);
            let c = find_band(&xs, p.b.x + p.b.w * 0.5);
            let (or, oc) = owner_of[r][c];
            grid[or][oc].pieces.push(p.clone());
        }

        // Require at least 2 populated cells so empty checkbox/form grids aren't forced into tables.
        let non_empty_cells = owner_boxes.iter().filter(|&&(r, c, _)| !grid[r][c].pieces.is_empty()).count();
        if non_empty_cells < 2 {
            continue;
        }

        // Order lines inside each cell and detect alignment & rotated text direction.
        for (r, c, cb) in owner_boxes {
            let cell = &mut grid[r][c];
            if cell.pieces.is_empty() {
                continue;
            }
            if let Some(dir) = text_direction_for(&cell.pieces) {
                cell.text_direction = Some(dir);
                cell.pieces.sort_by(rotated_order);
                cell.align = Some(Align::Center);
            } else {
                // Separate upright lines, join fragments sitting on the same baseline inside the cell.
                let cell_lines = lines(std::mem::take(&mut cell.pieces), &[]);
                cell.pieces = cell_lines.into_iter().flatten().collect();
                let min_l = cell.pieces.iter().map(|p| p.b.x - cb.x).fold(f64::MAX, f64::min);
                let min_r = cell.pieces.iter().map(|p| cb.right() - p.b.right()).fold(f64::MAX, f64::min);
                let min_t = cell.pieces.iter().map(|p| p.b.y - cb.y).fold(f64::MAX, f64::min);
                let pad_y = min_t.clamp(1.0, 5.0);
                let pad_x = min_l.min(min_r).clamp(2.5, 6.0);
                cell.margins = Some([pad_y, pad_x, pad_y, pad_x]);
                let s = cell.pieces.iter().map(|p| p.size).fold(0.0, f64::max);
                if min_l > s * 0.8 && min_r <= s * 1.2 && min_l > min_r * 1.8 {
                    cell.align = Some(Align::Right);
                } else if min_l > s * 0.8 && min_r > s * 0.8 && (min_l - min_r).abs() <= s * 1.0 && cell.pieces.len() <= 2 {
                    cell.align = Some(Align::Center);
                }
            }
        }

        let row_heights: Vec<Option<f64>> = ys.windows(2).map(|w| Some(w[1] - w[0])).collect();
        // Mark rules, pieces and boxes consumed.
        for &(r_idx, _) in &group {
            used_rules[r_idx] = true;
        }
        for &(is_rot, idx) in &inside_p {
            if is_rot {
                consumed_rotated[idx] = true;
            } else {
                consumed_pieces[idx] = true;
            }
        }
        for (bi, bx) in boxes.iter().enumerate() {
            let (cx, cy) = (bx.b.x + bx.b.w * 0.5, bx.b.y + bx.b.h * 0.5);
            if cx >= bbox.x - 2.0 && cx <= bbox.right() + 2.0 && cy >= bbox.y - 2.0 && cy <= bbox.bottom() + 2.0 {
                used_boxes[bi] = true;
            }
        }

        tables.push(TableBuild {
            edges: xs,
            rows: grid,
            row_heights,
            ruled_h: true,
            ruled_v: true,
            explicit_borders: true,
            bbox,
            strain: Default::default(),
        });
    }

    if consumed_pieces.iter().any(|&c| c) {
        let mut idx = 0;
        pieces.retain(|_| {
            let keep = !consumed_pieces[idx];
            idx += 1;
            keep
        });
    }
    if consumed_rotated.iter().any(|&c| c) {
        let mut idx = 0;
        rotated.retain(|_| {
            let keep = !consumed_rotated[idx];
            idx += 1;
            keep
        });
    }
    tables
}

/// Takes rows of text set in aligned columns out of `lines` as tables (handling horizontal-rule
/// tables like booktabs, column-spanning cells, multi-column wrapped cells, and row shading).
fn find_tables(
    lines: &mut Vec<Vec<Piece>>,
    hints: &[TableHint],
    rules: &[Rule],
    boxes: &[PageBox],
    used_boxes: &mut [bool],
    text_width: f64,
) -> Vec<TableBuild> {
    let mut tables = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if lines[i].len() < 2 {
            i += 1;
            continue;
        }
        let mut columns: Vec<(f64, f64)> = lines[i].iter().map(|p| (p.b.x, p.b.right())).collect();
        let mut rows: Vec<Vec<CellBuild>> = vec![lines[i].iter().map(|p| CellBuild::from_pieces(vec![p.clone()])).collect()];
        let mut row_ys: Vec<(f64, f64)> =
            vec![(lines[i].iter().map(|p| p.b.y).fold(f64::MAX, f64::min), lines[i].iter().map(|p| p.b.bottom()).fold(0.0, f64::max))];
        let mut row_sep_rules: Vec<Option<BorderSpec>> = Vec::new();
        let mut end = i + 1;
        while end < lines.len() {
            let line = &lines[end];
            let prev = &lines[end - 1];
            // An indented continuation in a later column can still belong to the last cell.
            if line.len() == 1
                && line[0].b.x < columns[1].0
                && hinted_row(hints, prev, true)
                && line[0].text().chars().any(char::is_alphabetic)
            {
                break;
            }
            let size = line.iter().chain(prev.iter()).map(|p| p.size).fold(0.0, f64::max);
            let step = line[0].baseline - prev[0].baseline;
            if step > size * 3.2 || step <= 0.0 {
                break;
            }
            let Some(slots) = fit_columns(&columns, line, size) else { break };
            let cur_left = columns.first().map_or(0.0, |c| c.0);
            let cur_right = columns.last().map_or(0.0, |c| c.1);
            let cur_w = (cur_right - cur_left).max(1.0);
            let prev_top = prev.iter().map(|p| p.b.y).fold(f64::MAX, f64::min);
            let cur_base = line[0].baseline;
            let rule_between = rules
                .iter()
                .filter(|r| {
                    r.b.w > r.b.h * 2.0
                        && r.b.w >= cur_w * 0.3
                        && overlap_x(r.b, BBox { x: cur_left, y: 0.0, w: cur_w, h: 0.0 }) >= cur_w * 0.3
                        && (r.b.y + r.b.h * 0.5) > prev_top + 1.0
                        && (r.b.y + r.b.h * 0.5) < cur_base - 1.0
                })
                .map(|r| BorderSpec { width_pt: r.b.h.max(0.5), color: r.color })
                .max_by(|a, b| a.width_pt.total_cmp(&b.width_pt));

            let has_span = slots.iter().any(|s| matches!(s, Slot::Span(_, _)));
            if has_span {
                // Only accept a column-spanning line if it clearly belongs to the table (multiple
                // cells, bounded by rules/shading, or followed by another table row).
                let cur_top = line.iter().map(|p| p.b.y).fold(f64::MAX, f64::min);
                let cur_bot = line.iter().map(|p| p.b.bottom()).fold(0.0, f64::max);
                let rule_below = rules.iter().any(|r| {
                    r.b.w > r.b.h * 2.0
                        && r.b.w >= cur_w * 0.3
                        && overlap_x(r.b, BBox { x: cur_left, y: 0.0, w: cur_w, h: 0.0 }) >= cur_w * 0.3
                        && (r.b.y + r.b.h * 0.5) >= cur_bot - 2.0
                        && (r.b.y + r.b.h * 0.5) <= cur_bot + size * 1.5
                });
                let shaded = fill_for_box(boxes, BBox { x: cur_left, y: cur_top, w: cur_w, h: (cur_bot - cur_top).max(4.0) }).is_some();
                let more_rows = lines.get(end + 1).is_some_and(|next| {
                    let ns = next[0].baseline - line[0].baseline;
                    ns > 0.0 && ns <= size * 3.0 && next.len() >= 2 && fit_columns(&columns, next, size).is_some()
                });
                if line.len() < 2 && rule_between.is_none() && !rule_below && !shaded && !more_rows {
                    break;
                }
            }

            // Detect a wrapped continuation line (1 or more columns wrapping inside the current row).
            let all_existing = slots.iter().all(|s| matches!(s, Slot::Column(_)));
            if all_existing && rule_between.is_none() && step <= size * 1.75 {
                let last_row = rows.last().unwrap();
                let targets_populated = slots.iter().all(|s| matches!(*s, Slot::Column(c) if !last_row[c].pieces.is_empty() && !last_row[c].covered && last_row[c].col_span == 1));
                let has_row_rules = row_sep_rules.iter().any(Option::is_some);
                let some_col_wide = slots.iter().any(|s| {
                    let Slot::Column(c) = *s else { return false };
                    let col_w = columns[c].1 - columns[c].0;
                    last_row[c].pieces.last().is_some_and(|p| p.b.w >= col_w * 0.65 || p.b.w >= size * 8.0)
                });
                let is_wrap = if line.len() == 1 {
                    step <= size * 1.6
                        && !(end == i + 1 && rows[0].iter().filter(|c| !c.pieces.is_empty()).count() < 2)
                        && targets_populated
                } else {
                    targets_populated && (has_row_rules || (line.len() < columns.len() && step <= size * 1.55 && some_col_wide))
                };
                if is_wrap && !hinted_row(hints, line, false) {
                    let row = rows.last_mut().unwrap();
                    let ry = row_ys.last_mut().unwrap();
                    for (piece, slot) in line.iter().zip(&slots) {
                        if let Slot::Column(c) = *slot {
                            columns[c].0 = columns[c].0.min(piece.b.x);
                            columns[c].1 = columns[c].1.max(piece.b.right());
                            row[c].pieces.push(piece.clone());
                            ry.0 = ry.0.min(piece.b.y);
                            ry.1 = ry.1.max(piece.b.bottom());
                        }
                    }
                    end += 1;
                    continue;
                }
            }

            if line.len() == 1 && !has_span {
                break;
            }

            for (piece, slot) in line.iter().zip(&slots) {
                if let Slot::New(at) = *slot {
                    columns.insert(at, (piece.b.x, piece.b.right()));
                    for r in rows.iter_mut() {
                        r.insert(at, CellBuild::empty());
                    }
                }
            }
            let mut row: Vec<CellBuild> = (0..columns.len()).map(|_| CellBuild::empty()).collect();
            for (piece, slot) in line.iter().zip(&slots) {
                match *slot {
                    Slot::Column(c) | Slot::New(c) => {
                        columns[c].0 = columns[c].0.min(piece.b.x);
                        columns[c].1 = columns[c].1.max(piece.b.right());
                        row[c].pieces.push(piece.clone());
                    }
                    Slot::Span(c0, c1) => {
                        row[c0].pieces.push(piece.clone());
                        row[c0].col_span = (c1 - c0 + 1) as u32;
                        for cell in &mut row[(c0 + 1)..=c1] {
                            cell.covered = true;
                        }
                    }
                }
            }
            row_sep_rules.push(rule_between);
            row_ys.push((line.iter().map(|p| p.b.y).fold(f64::MAX, f64::min), line.iter().map(|p| p.b.bottom()).fold(0.0, f64::max)));
            rows.push(row);
            end += 1;
        }
        let row_count = rows.len();
        let top = row_ys.first().map_or(0.0, |r| r.0);
        let bottom = row_ys.last().map_or(0.0, |r| r.1);
        let left = columns.first().map_or(0.0, |c| c.0);
        let right = columns.last().map_or(0.0, |c| c.1);
        let near = |r: &&Rule| {
            r.b.y >= top - 14.0 && r.b.bottom() <= bottom + 14.0 && overlap_x(r.b, BBox { x: left, y: 0.0, w: right - left, h: 0.0 }) > 0.0
        };
        let ruled_h = rules.iter().filter(near).filter(|r| r.b.w > r.b.h && r.b.w >= (right - left) * 0.3).count() >= 2;
        let ruled_v = rules.iter().filter(near).filter(|r| r.b.h > r.b.w).count() >= 2;
        let pieces: Vec<&Piece> = rows.iter().flatten().flat_map(|c| c.pieces.iter()).collect();
        let is_wide = |p: &Piece| p.b.w > text_width * 0.28;
        let wide = pieces.iter().filter(|p| is_wide(p)).count();
        // Columns of running text: two or more columns whose lines are mostly long.
        let wide_columns = (0..columns.len())
            .filter(|&c| {
                let cells: Vec<&Piece> =
                    rows.iter().filter(|r| r[c].col_span == 1 && !r[c].covered).flat_map(|r| r[c].pieces.iter()).collect();
                !cells.is_empty() && cells.iter().filter(|p| is_wide(p)).count() * 2 >= cells.len()
            })
            .count();
        let sizes = pieces.iter().map(|p| p.size);
        let (small, large) = sizes.fold((f64::MAX, 0.0f64), |(a, b), s| (a.min(s), b.max(s)));
        // When horizontal rules explicitly structure the table (e.g. booktabs with wide text columns),
        // don't reject it as two-column prose.
        let prose = !ruled_h && (wide * 10 > pieces.len() * 6 || wide_columns >= 2) || large > small * 1.35;
        let formulas = || rows.iter().filter(|r| is_formula_row(r.iter().map(|c| &c.pieces[..]))).count() * 2 >= rows.len();
        let ok = columns.len() >= 2
            && !prose
            && (row_count >= 3 || (row_count >= 2 && (columns.len() >= 3 || ruled_h || ruled_v)))
            && !formulas();
        if ok {
            let n = columns.len();
            let mut edges = vec![columns[0].0 - CELL_MARGIN];
            for k in 1..n {
                edges.push((columns[k - 1].1 + columns[k].0) / 2.0);
            }
            edges.push(columns[n - 1].1 + CELL_MARGIN);
            let bbox = BBox { x: edges[0], y: top, w: edges[n] - edges[0], h: (bottom - top).max(1.0) };

            // Apply per-cell shading from PageBoxes, and exact horizontal borders when ruled_h && !ruled_v.
            for (r, row) in rows.iter_mut().enumerate() {
                let (ry0, ry1) = row_ys[r];
                for c in 0..n {
                    if row[c].covered {
                        continue;
                    }
                    let cs = row[c].col_span as usize;
                    let cb = BBox { x: edges[c], y: ry0, w: edges[(c + cs).min(n)] - edges[c], h: (ry1 - ry0).max(4.0) };
                    row[c].fill = fill_for_box(boxes, cb);
                }
            }
            let explicit_borders = ruled_h && !ruled_v;
            if explicit_borders {
                let find_h_near = |y_lo: f64, y_hi: f64| -> Option<BorderSpec> {
                    rules
                        .iter()
                        .filter(|r| {
                            r.b.w > r.b.h * 2.0
                                && r.b.w >= (right - left) * 0.3
                                && overlap_x(r.b, BBox { x: left, y: 0.0, w: right - left, h: 0.0 }) > 0.0
                                && (r.b.y + r.b.h * 0.5) >= y_lo
                                && (r.b.y + r.b.h * 0.5) <= y_hi
                        })
                        .map(|r| BorderSpec { width_pt: r.b.h.max(0.5), color: r.color })
                        .max_by(|a, b| a.width_pt.total_cmp(&b.width_pt))
                };
                let top_rule = find_h_near(top - 14.0, top + 2.0);
                let bot_rule = find_h_near(bottom - 2.0, bottom + 14.0);
                for (r, row) in rows.iter_mut().enumerate() {
                    let tb = if r == 0 { top_rule } else { row_sep_rules[r - 1] };
                    let bb = if r + 1 == row_count { bot_rule } else { row_sep_rules[r] };
                    for cell in row.iter_mut() {
                        if !cell.covered {
                            cell.borders = Some([tb, None, bb, None]);
                            cell.margins = Some([3.0, 5.4, 3.0, 5.4]);
                        }
                    }
                }
            }
            for (bi, bx) in boxes.iter().enumerate() {
                let (cx, cy) = (bx.b.x + bx.b.w * 0.5, bx.b.y + bx.b.h * 0.5);
                if cx >= bbox.x - 4.0 && cx <= bbox.right() + 4.0 && cy >= bbox.y - 6.0 && cy <= bbox.bottom() + 6.0 {
                    used_boxes[bi] = true;
                }
            }

            lines.drain(i..end);
            tables.push(TableBuild {
                edges,
                rows,
                row_heights: vec![None; row_count],
                ruled_h,
                ruled_v,
                explicit_borders,
                bbox,
                strain: Default::default(),
            });
        } else {
            i += 1;
        }
    }
    tables
}

enum Slot {
    Column(usize),
    New(usize),
    Span(usize, usize),
}

/// Which column (or contiguous column span) each piece of a line falls in.
fn fit_columns(columns: &[(f64, f64)], line: &[Piece], size: f64) -> Option<Vec<Slot>> {
    let mut used = vec![false; columns.len()];
    let mut slots = Vec::new();
    for piece in line {
        let hits: Vec<usize> =
            columns.iter().enumerate().filter(|(_, c)| piece.b.x < c.1 && piece.b.right() > c.0).map(|(i, _)| i).collect();
        match hits.as_slice() {
            [c] if !used[*c] => {
                used[*c] = true;
                slots.push(Slot::Column(*c));
            }
            [] => {
                // A new column in a gap between the others (or past them), clear of both sides.
                let at = columns.iter().position(|c| c.0 > piece.b.right()).unwrap_or(columns.len());
                let clear_left = at == 0 || columns[at - 1].1 + size * 0.5 < piece.b.x;
                let clear_right = at == columns.len() || piece.b.right() + size * 0.5 < columns[at].0;
                if !clear_left || !clear_right || line.len() == 1 {
                    return None;
                }
                slots.push(Slot::New(at));
            }
            many if many.len() >= 2 => {
                let first = *many.first().unwrap();
                let last = *many.last().unwrap();
                if last - first + 1 != many.len() || (first..=last).any(|c| used[c]) {
                    return None;
                }
                for slot in &mut used[first..=last] {
                    *slot = true;
                }
                slots.push(Slot::Span(first, last));
            }
            _ => return None,
        }
    }
    // One new column at most per row; the columns after it move along one.
    let mut news = slots.iter().filter_map(|s| if let Slot::New(at) = s { Some(*at) } else { None });
    let Some(at) = news.next() else { return Some(slots) };
    if news.next().is_some() {
        return None;
    }
    for slot in slots.iter_mut() {
        match slot {
            Slot::Column(c) if *c >= at => *c += 1,
            Slot::Span(a, b) => {
                if *a >= at {
                    *a += 1;
                }
                if *b >= at {
                    *b += 1;
                }
            }
            _ => {}
        }
    }
    Some(slots)
}

/// Groups standalone rotated fragments (margin stamps, vertical labels) by orientation and
/// proximity so they stay readable instead of being dropped or scrambled into horizontal lines.
/// Joins text set at a slant, whose letters come one by one, into lines along it.
fn slanted_lines(pieces: Vec<Piece>) -> Vec<Piece> {
    let quarter = |p: &Piece| (p.angle.rem_euclid(90.0)).min(90.0 - p.angle.rem_euclid(90.0)) <= 6.0;
    let (mut out, slanted): (Vec<Piece>, Vec<Piece>) = pieces.into_iter().partition(quarter);
    // How far along its line a piece's middle is, and how far down from the page's corner its line is.
    let place = |p: &Piece, angle: f64| {
        let (sin, cos) = angle.to_radians().sin_cos();
        let (x, y) = (p.b.x + p.b.w * 0.5, p.b.y + p.b.h * 0.5);
        (x * cos + y * sin, y * cos - x * sin)
    };
    let mut lines: Vec<Vec<Piece>> = Vec::new();
    for piece in slanted {
        let line = lines.iter_mut().rev().take(200).find(|l| {
            let first = &l[0];
            let turn = (piece.angle - first.angle).abs();
            let down = place(&piece, first.angle).1 - place(first, first.angle).1;
            turn.min(360.0 - turn) <= 6.0 && down.abs() < first.size.max(piece.size) * 0.5
        });
        match line {
            Some(line) => line.push(piece),
            None => lines.push(vec![piece]),
        }
    }
    for mut line in lines {
        let angle = line[0].angle;
        line.sort_by(|a, b| place(a, angle).0.total_cmp(&place(b, angle).0));
        // A piece is as long along the line as its box is from corner to corner, or near enough.
        let long = |p: &Piece| p.chars() as f64 * p.size * 0.5;
        let mut parts = line.into_iter();
        let Some(mut whole) = parts.next() else { continue };
        let mut end = place(&whole, angle).0 + long(&whole) * 0.5;
        for piece in parts {
            let (at, half) = (place(&piece, angle).0, long(&piece) * 0.5);
            let gap = at - half - end;
            end = at + half;
            if gap > piece.size * 4.0 {
                out.push(std::mem::replace(&mut whole, piece));
                continue;
            }
            if gap > piece.size * 0.3 && !whole.text().ends_with(char::is_whitespace) {
                if let Some(last) = whole.spans.last_mut() {
                    last.text.push(' ');
                }
            }
            whole.b = union(whole.b, piece.b);
            whole.spans.extend(piece.spans);
        }
        out.push(whole);
    }
    out
}

fn group_rotated_paragraphs(mut pieces: Vec<Piece>, area: (f64, f64)) -> Vec<Vec<Piece>> {
    if pieces.is_empty() {
        return Vec::new();
    }
    for p in &mut pieces {
        p.col = area;
    }
    let mut pieces = slanted_lines(pieces);
    pieces.sort_by(|a, b| a.angle.total_cmp(&b.angle).then_with(|| rotated_order(a, b)));
    let mut groups: Vec<Vec<Piece>> = Vec::new();
    for piece in pieces {
        let same = groups.last_mut().filter(|g| {
            let last = g.last().unwrap();
            let diff = (piece.angle - last.angle).abs();
            let same_angle = diff.min(360.0 - diff) <= 10.0;
            let s = piece.size.max(last.size);
            let close_x = (piece.b.x - last.b.x).abs() <= s * 2.5 || overlap_x(piece.b, last.b) > 0.0;
            let close_y = (piece.b.y - last.b.y).abs() <= s * 2.5 || overlap_y(piece.b, last.b) > 0.0;
            same_angle && close_x && close_y
        });
        match same {
            Some(g) => g.push(piece),
            None => groups.push(vec![piece]),
        }
    }
    groups
}

/// Wraps paragraphs (and inline pictures) enclosed inside a shaded or bordered box (callout,
/// header banner, note card) into a single-cell Word table container so backgrounds and borders
/// survive conversion while keeping the text editable.
fn wrap_callouts(
    positioned: &mut Vec<(BBox, (ItemKind, Column))>,
    boxes: &[PageBox],
    rules: &[Rule],
    area: (f64, f64),
    page_w: f64,
    page_h: f64,
) {
    let page_area = page_w * page_h;
    // Separate container boxes from thin accent strips (e.g. a 4pt left border bar).
    let mut strips: Vec<(BBox, Rgb)> = Vec::new();
    let mut containers: Vec<PageBox> = Vec::new();
    for &bx in boxes {
        if bx.b.w * bx.b.h > page_area * 0.75 {
            continue;
        }
        if (bx.b.w <= 8.0 && bx.b.h >= 12.0) || (bx.b.h <= 8.0 && bx.b.w >= 12.0) {
            if let Some(fill) = bx.fill.or(bx.stroke) {
                strips.push((bx.b, fill));
            }
            continue;
        }
        if bx.b.w >= 36.0 && bx.b.h >= 14.0 {
            // Merge co-located fill and stroke boxes representing the same rectangle.
            if let Some(existing) = containers.iter_mut().find(|c| {
                (c.b.x - bx.b.x).abs() <= 3.0
                    && (c.b.y - bx.b.y).abs() <= 3.0
                    && (c.b.w - bx.b.w).abs() <= 4.0
                    && (c.b.h - bx.b.h).abs() <= 4.0
            }) {
                if bx.fill.is_some() {
                    existing.fill = bx.fill;
                }
                if bx.stroke.is_some() {
                    existing.stroke = bx.stroke;
                    existing.stroke_width = bx.stroke_width;
                }
            } else {
                containers.push(bx);
            }
        }
    }
    if containers.is_empty() {
        return;
    }
    // Process smaller containers first so nested boxes don't steal outer content prematurely.
    containers.sort_by(|a, b| (a.b.w * a.b.h).total_cmp(&(b.b.w * b.b.h)));

    for bx in containers {
        let mut inside_idx: Vec<usize> = Vec::new();
        let mut partial_conflict = false;
        for (idx, (ib, (kind, _))) in positioned.iter().enumerate() {
            if matches!(kind, ItemKind::Table(_) | ItemKind::Callout(_)) {
                if overlap_x(bx.b, *ib) > 4.0 && overlap_y(bx.b, *ib) > 4.0 {
                    partial_conflict = true;
                    break;
                }
                continue;
            }
            let (cx, cy) = (ib.x + ib.w * 0.5, ib.y + ib.h * 0.5);
            if cx >= bx.b.x - 2.0 && cx <= bx.b.right() + 2.0 && cy >= bx.b.y - 2.0 && cy <= bx.b.bottom() + 2.0 {
                // Ensure the item actually fits horizontally inside this box.
                if ib.x >= bx.b.x - 6.0 && ib.right() <= bx.b.right() + 6.0 {
                    inside_idx.push(idx);
                } else {
                    partial_conflict = true;
                    break;
                }
            }
        }
        if partial_conflict || inside_idx.is_empty() {
            continue;
        }

        // Assemble 4-side borders from the box's own stroke plus any flush rules or accent strips.
        let mut borders: [Option<BorderSpec>; 4] = if let Some(sc) = bx.stroke {
            let spec = Some(BorderSpec { width_pt: bx.stroke_width, color: Some(sc) });
            [spec, spec, spec, spec]
        } else {
            [None, None, None, None]
        };
        let mut check_edge = |eb: BBox, color: Option<Rgb>| {
            let horiz = eb.w > eb.h;
            if horiz && overlap_x(eb, bx.b) >= bx.b.w * 0.7 {
                let cy = eb.y + eb.h * 0.5;
                let spec = BorderSpec { width_pt: eb.h.max(0.5), color };
                if (cy - bx.b.y).abs() <= 4.0 && borders[0].is_none_or(|b| spec.width_pt > b.width_pt) {
                    borders[0] = Some(spec);
                } else if (cy - bx.b.bottom()).abs() <= 4.0 && borders[2].is_none_or(|b| spec.width_pt > b.width_pt) {
                    borders[2] = Some(spec);
                }
            } else if !horiz && overlap_y(eb, bx.b) >= bx.b.h * 0.7 {
                let cx = eb.x + eb.w * 0.5;
                let spec = BorderSpec { width_pt: eb.w.max(0.5), color };
                if (cx - bx.b.x).abs() <= 4.5 && borders[3].is_none_or(|b| spec.width_pt > b.width_pt) {
                    borders[3] = Some(spec);
                } else if (cx - bx.b.right()).abs() <= 4.5 && borders[1].is_none_or(|b| spec.width_pt > b.width_pt) {
                    borders[1] = Some(spec);
                }
            }
        };
        for r in rules {
            check_edge(r.b, r.color);
        }
        for &(sb, sc) in &strips {
            check_edge(sb, Some(sc));
        }

        // Pull enclosed items out (in reverse index order) and order them top-to-bottom.
        let mut pulled: Vec<(BBox, (ItemKind, Column))> = Vec::with_capacity(inside_idx.len());
        for &idx in inside_idx.iter().rev() {
            pulled.push(positioned.remove(idx));
        }
        pulled.sort_by(|a, b| a.0.y.total_cmp(&b.0.y).then(a.0.x.total_cmp(&b.0.x)));

        let pad_l = pulled.iter().map(|(ib, _)| ib.x - bx.b.x).fold(f64::MAX, f64::min).clamp(0.0, 24.0);
        let pad_r = pulled.iter().map(|(ib, _)| bx.b.right() - ib.right()).fold(f64::MAX, f64::min).clamp(0.0, 24.0);
        let inner_col = (bx.b.x + pad_l, (bx.b.right() - pad_r).max(bx.b.x + pad_l + 12.0));
        let mut child_items: Vec<Item> = Vec::new();
        let mut dir: Option<&'static str> = None;
        let mut saw_para = false;
        let mut mixed_dir = false;
        for (ib, (kind, _)) in pulled {
            if let ItemKind::Para(ref lines) = kind {
                let para_dir = text_direction_for(lines);
                if !saw_para {
                    dir = para_dir;
                    saw_para = true;
                } else if dir != para_dir {
                    mixed_dir = true;
                }
            }
            let space_before = match child_items.last() {
                Some(prev) if prev.b.bottom() <= ib.y + 1.0 => ib.y - prev.b.bottom(),
                _ => 0.0,
            };
            child_items.push(Item {
                b: ib,
                kind,
                space_before: space_before.max(0.0),
                column: inner_col,
                page_break: false,
                frame: 0,
                slot: 0,
                end_slot: None,
                set: None,
                floats: Vec::new(),
            });
        }
        if mixed_dir {
            dir = None;
        }
        let col = if bx.b.w >= (area.1 - area.0) * 0.75 { area } else { (bx.b.x, bx.b.right()) };
        positioned.push((
            bx.b,
            (ItemKind::Callout(CalloutBuild { b: bx.b, fill: bx.fill, borders, items: child_items, text_direction: dir }), col),
        ));
    }
}

/// Gathers lines into paragraphs: each line goes under the one above it when it continues it.
fn group_paragraphs(mut pieces: Vec<Piece>) -> Vec<Vec<Piece>> {
    pieces.sort_by(|a, b| a.b.y.total_cmp(&b.b.y).then(a.b.x.total_cmp(&b.b.x)));
    let mut paragraphs: Vec<Vec<Piece>> = Vec::new();
    // Tops are sorted, but baselines can go backwards when font sizes change.
    let mut lowest = f64::INFINITY;
    let mut remaining: Vec<_> = pieces
        .iter()
        .rev()
        .map(|p| {
            lowest = lowest.min(p.baseline);
            lowest
        })
        .collect();
    // Keep creation order for ties and the exact horizontal extent of each paragraph.
    let mut active: Vec<(usize, f64, f64)> = Vec::new();
    for piece in pieces {
        let baseline = remaining.pop().unwrap();
        active.retain(|&(i, _, _)| {
            let p = &paragraphs[i];
            let last = p.last().unwrap();
            let gap = baseline - last.baseline;
            if p.len() == 1 {
                // continues rejects a size ratio above 1.15. Round up for the cutoff.
                gap <= last.size * 1.16 * 1.75
            } else {
                let pitch = last.baseline - p[p.len() - 2].baseline;
                gap - pitch <= pitch * 0.25 + 0.5
            }
        });
        let best = active.iter_mut().filter(|p| continues(&paragraphs[p.0], &piece, p.1, p.2)).min_by(|a, b| {
            let gap = |i: usize| piece.baseline - paragraphs[i].last().unwrap().baseline;
            gap(a.0).total_cmp(&gap(b.0))
        });
        if let Some((i, left, right)) = best {
            *left = left.min(piece.b.x);
            *right = right.max(piece.b.right());
            paragraphs[*i].push(piece);
        } else {
            active.push((paragraphs.len(), piece.b.x, piece.b.right()));
            paragraphs.push(vec![piece]);
        }
    }
    paragraphs
}

fn continues(paragraph: &[Piece], q: &Piece, left: f64, right: f64) -> bool {
    let last = paragraph.last().unwrap();
    let first = &paragraph[0];
    let s = last.size.max(q.size);
    let gap = q.baseline - last.baseline;
    if gap <= last.size * 0.5 || q.b.y < last.b.y || last.is_equation() || q.is_equation() || !last.tabs.is_empty() || !q.tabs.is_empty() {
        return false;
    }
    if paragraph.len() >= 2 {
        let pitch = last.baseline - paragraph[paragraph.len() - 2].baseline;
        if (gap - pitch).abs() > pitch * 0.25 + 0.5 {
            return false;
        }
    } else if gap > last.size.max(q.size) * 1.75 {
        return false;
    }
    let ratio = q.size / last.size;
    if !(0.87..=1.15).contains(&ratio) || last.rtl != q.rtl || last.all_bold() != q.all_bold() {
        return false;
    }
    if overlap_x(last.b, q.b) <= 0.0 {
        return false;
    }
    if list_marker(q.text().trim()).is_some() || is_marker(q.text().split_whitespace().next().unwrap_or("")) && q.text_at.is_some() {
        return false;
    }
    // The line broke where the text didn't fill it: the next word would have fit. A paragraph's
    // own lines show how wide it runs; a first line alone only has its column to go by.
    let (col_left, col_right) = if paragraph.len() >= 2 { (f64::MAX, f64::MIN) } else { last.col };
    let right_edge = q.b.right().max(col_right).max(right);
    let left_edge = q.b.x.min(col_left).min(left);
    let centered = ((last.b.x + last.b.w / 2.0) - (q.b.x + q.b.w / 2.0)).abs() <= s && (last.b.x - q.b.x).abs() > s;
    let room = if centered {
        (right_edge - left_edge) - last.b.w
    } else if q.rtl {
        last.b.x - left_edge
    } else {
        right_edge - last.b.right()
    };
    // A list item's next line, lined up under its text after the marker, continues it.
    let indent = if q.rtl { first.start() - q.start() } else { q.start() - first.start() };
    let hanging = paragraph.len() == 1
        && match first.text_at {
            Some(at) => (q.start() - at).abs() <= s * 0.8,
            None => list_marker(first.text().trim()).is_some() && indent > s * 0.5 && indent < s * 4.0,
        };
    if !hanging && room > q.first_word_width() + s * 0.6 {
        return false;
    }
    let start_gap = (q.start() - last.start()).abs();
    let aligned = start_gap <= s * 0.8;
    let indented_first = paragraph.len() == 1 && {
        let indent = if q.rtl { q.start() - first.start() } else { first.start() - q.start() };
        indent > s * 0.8 && indent <= s * 6.0
    };
    // Lines that start in the same place aren't lined up on the right, however full they are: one that
    // starts a little further in starts a paragraph.
    let flush = paragraph.windows(2).any(|w| (w[0].b.x - w[1].b.x).abs() <= s * 0.3);
    let indents = (s * 0.8..s * 2.6).contains(&(q.b.x - last.b.x));
    let right_aligned = !q.rtl && !flush && !indents && (last.b.right() - q.b.right()).abs() <= s * 0.8 && (last.b.x - q.b.x).abs() > s;
    aligned || indented_first || hanging || centered || right_aligned
}

/// Whether the last paragraph on a page runs on into the first one on the next.
fn continues_across_pages(prev: &Item, next: &Item, body: f64) -> bool {
    let (ItemKind::Para(a), ItemKind::Para(b)) = (&prev.kind, &next.kind) else { return false };
    let (last, first) = (a.last().unwrap(), &b[0]);
    let text = last.text();
    let text = text.trim_end();
    let ends = text.ends_with(['.', '!', '?', ':', ';', '。', '"', '”', ')']);
    let full = if last.rtl { last.b.x <= prev.column.0 + body * 2.0 } else { last.b.right() >= prev.column.1 - body * 2.0 };
    let ratio = first.size / last.size;
    let indent = (first.start() - if first.rtl { next.column.1 } else { next.column.0 }).abs();
    !ends
        && full
        && (0.9..=1.1).contains(&ratio)
        && indent < body * 0.5
        && last.all_bold() == first.all_bold()
        && list_marker(first.text().trim()).is_none()
}

fn break_paragraph() -> Paragraph {
    let mut paragraph = Paragraph { origin: page_break_origin(), ..Default::default() };
    paragraph.props.line_spacing = Some(LineSpacing::Exactly(Emu::from_points(1.0)));
    paragraph.props.space_before = Some(Emu(0));
    paragraph.props.space_after = Some(Emu(0));
    paragraph.mark = Some(Box::new(RunProps { size: Some(FontSize::from_points(1.0)), ..Default::default() }));
    paragraph
}

/// An empty line so high.
fn space(points: f64) -> Paragraph {
    let mut paragraph = break_paragraph();
    paragraph.origin = Origin::default();
    paragraph.props.line_spacing = Some(LineSpacing::Exactly(Emu::from_points(points.max(1.0))));
    paragraph
}

/// Goes on to the next column.
fn column_break() -> Paragraph {
    let mut paragraph = break_paragraph();
    paragraph.origin = Origin::default();
    paragraph.content.push(Inline::Break { kind: office_core::model::BreakKind::Column, origin: Origin::default() });
    paragraph
}

/// Ends a section, whose page size and margins these are, in a line one point high.
fn section_break(section: &Section) -> Paragraph {
    let twips = |e: Emu| e.twips().to_string();
    let mut size =
        Element::new(ns::W, "pgSz").with_attr(ns::W, "w", twips(section.page_width)).with_attr(ns::W, "h", twips(section.page_height));
    if section.landscape {
        size.set_attr(ns::W, "orient", "landscape");
    }
    let mut margins = Element::new(ns::W, "pgMar");
    for (side, v) in [
        ("top", section.margin_top),
        ("right", section.margin_right),
        ("bottom", section.margin_bottom),
        ("left", section.margin_left),
        ("header", section.header),
        ("footer", section.footer),
        ("gutter", Emu(0)),
    ] {
        margins.set_attr(ns::W, side, twips(v));
    }
    let mut sect = Element::new(ns::W, "sectPr").with_child(size).with_child(margins);
    section.patch(&mut sect);
    let mut paragraph = break_paragraph();
    let pr = Element::new(ns::W, "pPr").with_child(sect);
    paragraph.origin = Origin::new(Element::new(ns::W, "p").with_child(pr));
    paragraph
}

/// Starts a table on a new page when what's above it leaves too little room, so that a table
/// that was on one page of the PDF is on one page of the document. That happens where the PDF
/// had things side by side.
fn fit_tables(items: &mut [Item], geometry: &Geometry) {
    let page = geometry.height - geometry.top - geometry.bottom;
    let mut used = 0.0;
    for (i, item) in items.iter_mut().enumerate() {
        let before = if used > 0.0 { item.space_before } else { 0.0 };
        if i > 0 && matches!(item.kind, ItemKind::Table(_)) && used * 1.02 + before + item.b.h > page - 4.0 && item.b.h <= page {
            item.page_break = true;
            used = 0.0;
        }
        used += item.b.h + if used > 0.0 { before } else { 0.0 };
        if used > page {
            used %= page;
        }
    }
}

/// Works out how high each paragraph's lines are and the space before it, so that every line comes
/// out where the page has it.
fn set_lines(items: &mut Vec<Item>, frames: &mut [columns::Frame], body: f64) {
    // Every page ends in a break, so there's no need to stop short of its foot. (Printers want some
    // room there, but what a page has lower down has to fit.)
    for (n, frame) in frames.iter_mut().enumerate() {
        let lowest = items.iter().filter(|i| i.frame == n).map(|i| i.b.bottom()).fold(0.0, f64::max);
        frame.page.bottom = (frame.page.height - lowest - 6.0).clamp(3.0, 18.0).min(frame.page.bottom);
    }
    let pitches = |lines: &[Piece]| -> Vec<f64> {
        lines
            .windows(2)
            .filter(|w| w[0].page == w[1].page && w[1].baseline > w[0].baseline && !w[0].is_high() && !w[1].is_high())
            .map(|w| (w[1].baseline - w[0].baseline) / w[0].size.max(1.0))
            .collect()
    };
    let usual =
        median(items.iter().flat_map(|i| if let ItemKind::Para(l) = &i.kind { pitches(l) } else { vec![] })).unwrap_or(1.2).clamp(0.9, 2.0);
    let pitch_of = |lines: &[Piece]| median(pitches(lines)).map_or(lines[0].size * usual.min(1.35), |p| p * lines[0].size);
    // Where the columns of a stretch that's under another start: as high as the first text in them.
    let mut tops = vec![f64::MAX; frames.len()];
    let mut before: Option<&Item> = None;
    for item in items.iter() {
        let first = before.is_none_or(|b| b.frame != item.frame || b.slot != item.slot);
        if first && !(item.page_break && before.is_some_and(|b| b.frame == item.frame)) {
            let top = match &item.kind {
                ItemKind::Para(lines) if !lines[0].is_high() => lines[0].baseline - pitch_of(lines) * LINE_ASCENT,
                _ => item.b.y,
            };
            tops[item.frame] = tops[item.frame].min(top);
        }
        before = Some(item);
    }
    let mut out: Vec<Item> = Vec::with_capacity(items.len());
    // Where the last item ended, where this stretch's columns start and the lowest any of them got.
    let (mut at, mut start, mut lowest) = (0.0f64, 0.0f64, 0.0f64);
    for mut item in items.drain(..) {
        let changed = out.last().is_none_or(|p| p.frame != item.frame);
        if out.is_empty() || item.page_break {
            (start, lowest) = (frames[item.frame].page.top, frames[item.frame].page.top);
            at = start;
        } else if changed {
            // (The end of a section takes a line of its own, as high as the gap above the next.)
            // It's at the foot of the last column, however far the others go.
            let last = out.last().is_some_and(|p| p.last_slot() + 1 == frames[p.frame].columns.len());
            let foot = if last { at } else { start + 1.0 };
            start = tops[item.frame].clamp(lowest + 1.0, lowest + 700.0);
            frames[item.frame].gap = (start - foot).max(1.0);
            (at, lowest) = (start, start);
        } else if out.last().is_some_and(|p| p.last_slot() != item.slot) {
            at = start;
        }
        let new_column = !changed && out.last().is_some_and(|p| item.page_break || p.last_slot() != item.slot);
        let ItemKind::Para(lines) = &item.kind else {
            if new_column && item.slot > 0 {
                at += 1.0;
            }
            let gap = (item.b.y - at).clamp(0.0, 700.0);
            item.set = Some((gap, 0.0));
            at += gap + item.b.h;
            lowest = lowest.max(at);
            out.push(item);
            continue;
        };
        let (first, last) = (&lines[0], &lines[lines.len() - 1]);
        let pitch = pitch_of(lines);
        let end = last.baseline + pitch * (1.0 - LINE_ASCENT);
        // Lines of one height end where they add up to, wherever the page had the last one. What's beside
        // something else, not in columns, goes under it: what follows makes up for that.
        let high = lines.iter().any(Piece::is_high);
        let end = if last.is_high() { last.b.bottom().max(end) } else { end };
        let down = |from: f64, pitch: f64| {
            let sum = from + pitch * lines.len() as f64;
            if high {
                sum.max(end)
            } else {
                sum
            }
        };
        // It goes on with a paragraph from the last column or page, when its lines start where they do.
        if let Some(prev) = out.last_mut().filter(|_| new_column && item.floats.is_empty()) {
            if let ItemKind::Para(before) = &prev.kind {
                let own = pitch_of(before);
                let next_slot = if item.page_break { item.slot == 0 } else { item.slot == prev.last_slot() + 1 };
                let there =
                    (first.baseline - own * LINE_ASCENT - start).abs() < own * 0.2 && (lines.len() == 1 || (own - pitch).abs() < 0.3);
                if next_slot && there && !first.is_high() && continues_across_pages(prev, &item, body) {
                    let slot = item.slot;
                    let continued = down(start, own);
                    if let (ItemKind::Para(a), ItemKind::Para(b)) = (&mut prev.kind, item.kind) {
                        a.extend(b);
                    }
                    prev.end_slot = Some(slot);
                    at = continued;
                    lowest = lowest.max(at);
                    continue;
                }
            }
        }
        if new_column && item.slot > 0 {
            at += 1.0;
        }
        let top = if first.is_high() { first.b.y } else { first.baseline - pitch * LINE_ASCENT };
        let gap = (top - at).clamp(0.0, 700.0);
        at = down(at + gap, pitch);
        item.set = Some((gap, pitch));
        lowest = lowest.max(at);
        out.push(item);
    }
    *items = out;
}

/// How much of a line set exactly so high is above its baseline.
const LINE_ASCENT: f64 = 0.8;

fn page_break_origin() -> Origin {
    paragraph_origin(true, &[])
}

/// A new paragraph's markup for what the model doesn't hold: starting a page, and tab stops
/// (points from the margin; `true` for a right tab).
fn paragraph_origin(page_break: bool, tabs: &[(f64, bool)]) -> Origin {
    let mut ppr = Element::new(ns::W, "pPr");
    if page_break {
        ppr.push(Element::new(ns::W, "pageBreakBefore"));
    }
    if !tabs.is_empty() {
        let mut list = Element::new(ns::W, "tabs");
        for &(pos, right) in tabs {
            list.push(Element::new(ns::W, "tab").with_attr(ns::W, "val", if right { "right" } else { "left" }).with_attr(
                ns::W,
                "pos",
                Emu::from_points(pos.max(0.0)).twips().to_string(),
            ));
        }
        ppr.push(list);
    }
    Origin::new(Element::new(ns::W, "p").with_child(ppr))
}

fn round_half(points: f64) -> f64 {
    (points * 2.0).round() / 2.0
}

fn run_props(span: &Span, line: &Piece, heading: bool) -> RunProps {
    let raised = span.size < line.size * 0.85 && span.baseline < line.baseline - line.size * 0.2;
    let lowered = span.size < line.size * 0.85 && span.baseline > line.baseline + line.size * 0.1;
    let shifted = raised || lowered;
    // Word sets super- and subscripts smaller itself, from the size of the text around them.
    let size = round_half(if shifted { line.size } else { span.size }).max(1.0);
    let black = span.color.is_none_or(|c| c == Rgb::BLACK);
    let mut props = RunProps {
        font: span.font.clone(),
        size: Some(FontSize::from_points(size)),
        bold: (span.bold || heading).then_some(span.bold),
        italic: (span.italic || heading).then_some(span.italic),
        color: if !black {
            span.color.map(Color::rgb)
        } else if heading {
            Some(Color::rgb(Rgb::BLACK))
        } else {
            None
        },
        baseline: if raised {
            Some(Baseline::Superscript)
        } else if lowered {
            Some(Baseline::Subscript)
        } else {
            None
        },
        underline: span.underline.then(|| "single".to_string()),
        spacing: Some(Emu::from_twips((span.spacing * 20.0).round() as i64)).filter(|s| s.0 != 0),
        ..Default::default()
    };
    if has_rtl(&span.text) {
        props.font_complex = span.font.clone();
    }
    if span.text.chars().any(is_cjk) {
        props.font_east_asian = span.font.clone();
    }
    props
}

/// `from` is where the runs start that its own can join.
fn push_spans(content: &mut Vec<Inline>, line: &Piece, heading: bool, from: usize) {
    for span in &line.spans {
        let run = Run {
            text: span.text.clone(),
            props: run_props(span, line, heading),
            link: span.link.clone().map(|url| Box::new(Link { url: Some(url), ..Default::default() })),
            ..Default::default()
        };
        if let Some(Inline::Text(prev)) = content.get_mut(from..).and_then(|c| c.last_mut()) {
            if prev.props == run.props && prev.link == run.link {
                prev.text.push_str(&run.text);
                continue;
            }
        }
        content.push(Inline::Text(run));
    }
}

fn line_spacing(lines: &[Piece], size: f64) -> (Option<LineSpacing>, f64) {
    let pitch = median(lines.windows(2).filter(|w| w[0].page == w[1].page).map(|w| w[1].baseline - w[0].baseline));
    let Some(pitch) = pitch else { return (Some(LineSpacing::Multiple(Percent(Percent::WHOLE))), 0.0) };
    let natural = size * lines.first().and_then(|l| l.spans.first()).map_or(1.22, |s| fonts::line_height(s.font.as_deref()));
    let ratio = pitch / natural;
    if ratio < 0.97 {
        (Some(LineSpacing::Exactly(Emu::from_points(pitch))), 0.0)
    } else if ratio < 1.01 {
        (Some(LineSpacing::Multiple(Percent(Percent::WHOLE))), 0.0)
    } else {
        let multiple = ((ratio * 100.0).round() / 100.0).min(3.0);
        (Some(LineSpacing::Multiple(Percent((multiple * Percent::WHOLE as f64) as i32))), pitch - natural)
    }
}

/// The size of a paragraph set larger than the body text, short enough to be a heading.
fn heading_size(lines: &[Piece], body: f64) -> Option<f64> {
    let chars: usize = lines.iter().map(Piece::chars).sum();
    let size = round_half(median(lines.iter().map(|l| l.size))?);
    (lines.len() <= 3 && chars <= 200 && size >= body * 1.15 && list_marker(lines[0].text().trim()).is_none()).then_some(size)
}

/// `headings` are the heading sizes in the document, largest first: the largest is Heading 1.
fn build_paragraph(
    lines: &[Piece],
    item: &Item,
    page_break: bool,
    body: f64,
    headings: &[f64],
    words: &Vocabulary,
    geometry: &Geometry,
) -> (Paragraph, Option<ListMarker>) {
    let first = &lines[0];
    let rtl = lines.iter().filter(|l| l.rtl).count() * 2 > lines.len();
    let size = median(lines.iter().map(|l| l.size)).unwrap_or(body);
    let heading_level = heading_size(lines, body).map(|s| headings.iter().position(|&h| h <= s).unwrap_or(headings.len()).min(2) as u8 + 1);
    let heading = heading_level.is_some();

    let mut content: Vec<Inline> = Vec::new();
    // Where each line's text ends in it.
    let mut ends: Vec<usize> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            ends.push(content.len());
            join_lines(&mut content, line, words, item.set.is_some());
            use office_core::model::BreakKind;
            let turn = if line.page != lines[i - 1].page {
                Some(BreakKind::Page)
            } else {
                (line.col != lines[i - 1].col).then_some(BreakKind::Column)
            };
            if let Some(kind) = turn.filter(|_| item.set.is_some()) {
                content.push(Inline::Break { kind, origin: Origin::default() });
            }
        }
        let whole = line.cap.is_some().then(|| {
            let mut whole = line.clone();
            columns::put_back(&mut whole);
            whole
        });
        // (The first line's has a paragraph of its own.)
        let line = whole.as_ref().filter(|_| i > 0 || item.set.is_none()).unwrap_or(line);
        push_spans(&mut content, line, heading, if item.set.is_some() { ends.last().copied().unwrap_or(0) } else { 0 });
    }
    ends.push(content.len());
    // A list marker of the kinds Word numbers becomes a real list; its text goes.
    let mut marker = None;
    let text: String = content.iter().map(|i| if let Inline::Text(r) = i { r.text.as_str() } else { "" }).collect();
    let lead = text.len() - text.trim_start().len();
    if let Some((m, marks, rest)) = list_marker(&text[lead..]) {
        marker = Some(m);
        // Drop the label (it may be a run of its own, in bold) and the space after it.
        let mut cut = text.len() - rest.len();
        for inline in content.iter_mut() {
            let Inline::Text(run) = inline else { continue };
            let take = cut.min(run.text.len());
            run.text.replace_range(..take, "");
            cut -= take;
            if cut == 0 {
                break;
            }
        }
        if let Some(Inline::Text(run)) = content.iter_mut().find(|i| matches!(i, Inline::Text(r) if !r.text.is_empty())) {
            run.text.insert_str(0, marks);
        }
        let gone = |i: &Inline| matches!(i, Inline::Text(r) if r.text.is_empty());
        ends.iter_mut().for_each(|end| *end -= content[..*end].iter().filter(|i| gone(i)).count());
        content.retain(|i| !gone(i));
    }
    // A line to write on, drawn with underscores to the margin: another font's wider underscores
    // would wrap it onto a second line, so it's left a little short.
    let reaches_margin = lines.iter().all(|l| l.b.right() >= item.column.1 - size * 2.0);
    if reaches_margin
        && lines.len() == 1
        && first.text().trim().len() >= 8
        && first.text().trim().chars().all(|c| matches!(c, '_' | '.' | '…'))
    {
        for inline in content.iter_mut() {
            if let Inline::Text(run) = inline {
                let keep = run.text.chars().count() * 4 / 5;
                run.text = run.text.chars().take(keep).collect();
            }
        }
    }
    let mut paragraph = Paragraph { content, ..Default::default() };
    // Word draws a list's number as the paragraph's end is set, which would be as big as a new document's text.
    if let Some(span) = first.spans.first().filter(|_| marker.is_some()) {
        paragraph.mark = Some(Box::new(RunProps { spacing: None, underline: None, baseline: None, ..run_props(span, first, heading) }));
    }
    let tabs: Vec<(f64, bool)> =
        lines.iter().flat_map(|l| &l.tabs).map(|&(at, right)| (at - item.column.0.max(geometry.left), right)).collect();
    if page_break || !tabs.is_empty() {
        paragraph.origin = paragraph_origin(page_break, &tabs);
    }
    if rtl {
        paragraph.props.rtl = Some(true);
    }
    if let Some(level) = heading_level {
        paragraph.props.style = Some(format!("Heading{level}"));
    }
    let (mut spacing, extra) = line_spacing(lines, size);
    // Room for formulas higher than a line.
    if let Some(LineSpacing::Exactly(pitch)) =
        spacing.filter(|_| lines.iter().any(|l| l.text().contains(|c| math::stands_for(c).is_some())))
    {
        spacing = Some(LineSpacing::AtLeast(pitch));
    }
    paragraph.props.line_spacing = spacing;
    paragraph.props.space_before = Some(Emu::from_points((item.space_before - extra).clamp(0.0, 400.0).round()));
    if let Some((before, pitch)) = item.set {
        let pitch = Emu::from_points(pitch);
        paragraph.props.line_spacing =
            Some(if lines.iter().any(Piece::is_high) { LineSpacing::AtLeast(pitch) } else { LineSpacing::Exactly(pitch) });
        paragraph.props.space_before = Some(Emu::from_points(before));
    }
    paragraph.props.space_after = Some(Emu(0));

    // Indents go from the margins, which a heading or table beside the text can reach past.
    let (left, right) = (item.column.0.max(geometry.left), item.column.1.min(geometry.width - geometry.right));
    let (left, right) = if right - left > 36.0 { (left, right) } else { item.column };
    let s = size;
    let width = right - left;
    // Lines that ran on into the next column, moved back into the first one's place.
    let moved: Vec<Piece> = lines
        .iter()
        .map(|l| {
            let mut l = l.clone();
            if (l.col.0 - first.col.0).abs() > 1.0 {
                l.b.x += first.col.0 - l.col.0;
            }
            l
        })
        .collect();
    let lines = &moved[..];
    let centers_aligned = lines.iter().all(|l| ((l.b.x + l.b.w / 2.0) - (left + width / 2.0)).abs() <= s * 1.2);
    let lefts_aligned = lines.iter().skip(1).all(|l| (l.b.x - lines[1.min(lines.len() - 1)].b.x).abs() <= s * 0.5);
    let rights_aligned = |set: &[Piece]| set.iter().all(|l| (l.b.right() - set[0].b.right()).abs() <= s * 0.5);
    let left_slack = lines.iter().map(|l| l.b.x).fold(f64::MAX, f64::min) - left;
    let right_slack = right - lines.iter().map(|l| l.b.right()).fold(f64::MIN, f64::max);
    let (start_gap, end_gap) = if rtl { (right_slack, left_slack) } else { (left_slack, right_slack) };
    let align = if lines.len() >= 3 && rights_aligned(&lines[..lines.len() - 1]) && (lefts_aligned || rtl) && end_gap < s * 2.0 {
        Some(Align::Justify)
    } else if centers_aligned && start_gap > s * 1.5 && end_gap > s * 1.5 && (start_gap - end_gap).abs() <= s * 2.4 {
        Some(Align::Center)
    } else if !rtl && end_gap <= s * 2.5 && start_gap > width * 0.3 && (lines.len() == 1 || rights_aligned(lines)) {
        Some(Align::Right)
    } else if !rtl && lines.len() == 1 && start_gap > width * 0.5 && end_gap < start_gap * 0.5 {
        // A short line set far over to the right, short of the margin: `[2 marks]`.
        paragraph.props.indent_end = Some(Emu::from_points(end_gap.round()));
        Some(Align::Right)
    } else if rtl
        && start_gap > width * 0.3
        && end_gap <= s * 1.0
        && (lines.len() == 1 || lines.iter().all(|l| (l.b.x - lines[0].b.x).abs() <= s * 0.5))
    {
        Some(Align::Left)
    } else if rtl {
        Some(Align::Right)
    } else {
        None
    };
    paragraph.props.align = align;

    if first.is_equation() && !first.tabs.is_empty() {
        paragraph.props.align = None;
    } else if matches!(align, None | Some(Align::Justify)) || (rtl && align == Some(Align::Right)) {
        let edge = |p: &Piece| if rtl { right - p.b.right() } else { p.b.x - left };
        let body_start = if lines.len() >= 2 { lines[1..].iter().map(edge).fold(f64::MAX, f64::min) } else { edge(first) };
        let first_start = edge(first);
        let pt = |v: f64| Emu::from_points(if item.set.is_some() { v } else { v.round() });
        // A marker in the same run of text as the item: its next line shows where the text starts.
        let max_indent = (geometry.text_width() * 0.8).max(0.0);
        let text_at = first.text_at.or((marker.is_some() && lines.len() >= 2).then(|| lines[1].start()));
        if let Some(at) = text_at {
            let text_start = if rtl { right - at } else { at - left };
            paragraph.props.indent_start = Some(pt(text_start.clamp(0.0, max_indent)));
            paragraph.props.indent_first_line = Some(pt(-(text_start - first_start).max(0.0)));
        } else if marker.is_some() {
            paragraph.props.indent_start = Some(pt((first_start + 18.0).clamp(0.0, max_indent)));
            paragraph.props.indent_first_line = Some(pt(-18.0));
        } else {
            if body_start > s * 0.3 {
                paragraph.props.indent_start = Some(pt(body_start.clamp(0.0, max_indent)));
            }
            let first_line = first_start - body_start;
            if lines.len() >= 2 && first_line.abs() > s * 0.3 {
                paragraph.props.indent_first_line = Some(pt(first_line));
            }
        }
    }
    // Text that sticks out of the margins still does.
    if !rtl && matches!(paragraph.props.align, None | Some(Align::Justify)) {
        let (from, to) = lines.iter().fold((f64::MAX, f64::MIN), |(l, r), p| (l.min(p.b.x), r.max(p.b.right())));
        if left - from > s * 0.3 {
            paragraph.props.indent_start = Some(Emu::from_points((from - left).round()));
        }
        let mut end = if to - right > s * 0.1 { right - to - s * 0.3 } else { 0.0 };
        if item.set.is_some() {
            // Formulas aren't as wide in every program, and a word that wraps early moves the rest of
            // the page down. One line never needs to wrap, and more get a little room.
            let formulas = lines.iter().any(|l| l.text().contains(|c| math::stands_for(c).is_some()));
            let most = end;
            end = (if lines.len() == 1 {
                -(geometry.right - 6.0).clamp(0.0, 90.0)
            } else {
                let ragged = paragraph.props.align.is_none() && !formulas;
                let (spacing, exact, edge) = fit_lines(lines, right - end, ragged);
                space_letters(&mut paragraph.content, &ends, &spacing);
                if ragged {
                    end = right - edge;
                }
                match (exact, formulas) {
                    (true, false) => end,
                    (_, true) => -s * 0.25,
                    _ => end - s * 0.05,
                }
            })
            .min(if ends.len() > 1 && paragraph.props.align.is_none() { f64::MAX } else { most });
        }
        if end < 0.0 || (item.set.is_some() && end > 0.0) {
            paragraph.props.indent_end = Some(Emu::from_points(end));
        }
    }
    // Text in the middle or on the right wraps where it did too.
    if item.set.is_some() && matches!(paragraph.props.align, Some(Align::Center)) {
        if lines.len() == 1 {
            let room = Some(Emu::from_points(-(s * 2.0)));
            (paragraph.props.indent_start, paragraph.props.indent_end) = (room, room);
        } else {
            let widest = lines.iter().map(|l| l.b.w).fold(0.0, f64::max);
            let side = ((width - widest) * 0.5 - s * 0.2).max(0.0);
            if lines[..lines.len() - 1].iter().any(|l| width - l.b.w > s * 2.0) {
                let room = Some(Emu::from_points(side));
                (paragraph.props.indent_start, paragraph.props.indent_end) = (room, room);
            }
        }
    } else if item.set.is_some()
        && !rtl
        && lines.len() == 1
        && paragraph.props.align == Some(Align::Right)
        && paragraph.props.indent_start.is_none()
    {
        paragraph.props.indent_start = Some(Emu::from_points(-(s * 2.0)));
    }
    // Text beside a picture stays beside it: its indents go from the page's margins.
    if item.set.is_some() {
        let add = |indent: &mut Option<Emu>, by: f64| {
            if by > 0.5 {
                *indent = Some(Emu(indent.map_or(0, |e| e.0) + Emu::from_points(by).0));
            }
        };
        let (before, after) = (left - geometry.left, geometry.width - geometry.right - right);
        let (start, end) = if rtl { (after, before) } else { (before, after) };
        add(&mut paragraph.props.indent_start, start);
        if lines.len() > 1 || matches!(paragraph.props.align, Some(Align::Center | Align::Right)) {
            add(&mut paragraph.props.indent_end, end);
        }
    }
    merge_runs(&mut paragraph.content);
    (paragraph, marker)
}

/// Adds some spacing to each line's letters. `ends` is where the lines end in the paragraph.
fn space_letters(content: &mut [Inline], ends: &[usize], spacing: &[f64]) {
    let mut at = 0;
    for (end, spacing) in ends.iter().zip(spacing) {
        let by = (spacing * 20.0).round() as i64;
        for inline in &mut content[at..*end] {
            if let Inline::Text(run) = inline {
                let own = run.props.spacing.map_or(0, |s| s.twips());
                run.props.spacing = Some(Emu::from_twips(own + by)).filter(|s| s.0 != 0);
            }
        }
        at = *end;
    }
}

/// Joins runs of text that look the same.
fn merge_runs(content: &mut Vec<Inline>) {
    let mut out: Vec<Inline> = Vec::with_capacity(content.len());
    for inline in content.drain(..) {
        if let (Some(Inline::Text(prev)), Inline::Text(run)) = (out.last_mut(), &inline) {
            if prev.props == run.props && prev.link == run.link {
                prev.text.push_str(&run.text);
                continue;
            }
        }
        out.push(inline);
    }
    *content = out;
}

/// How big super- and subscripts are drawn beside the text they're set in.
const SCRIPT: f64 = 0.65;

/// The room a line has, how wide its text is and its letters, and those with the next line's first word.
type Fit = (f64, (f64, usize), Option<(f64, usize)>);

/// Where a line can break first in some text: at a space, or after a hyphen in a word.
fn first_break(text: &str) -> Option<usize> {
    let mut before = ' ';
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c.is_whitespace() {
            return Some(i);
        }
        let next = chars.peek().map(|n| n.1);
        if matches!(c, '-' | '–' | '—') && before.is_alphabetic() && next.is_some_and(char::is_alphabetic) {
            return Some(i + c.len_utf8());
        }
        before = c;
    }
    None
}

/// The letter spacing that makes a paragraph's lines end where the page has them, in points, and
/// whether it does for every line. `right` is where its lines can reach. It's the same for all of
/// them when it can be, and each line's own otherwise. Lines that aren't justified can end anywhere
/// (`ragged`): the edge that needs no spacing comes back too, or `right`.
fn fit_lines(lines: &[Piece], mut right: f64, ragged: bool) -> (Vec<f64>, bool, f64) {
    // How wide some of a line's text is and its letters, up to the first space or to the end.
    let wide = |line: &Piece, word: bool| -> (f64, usize) {
        let (mut width, mut count) = (0.0, 0);
        let last = line.spans.len().saturating_sub(1);
        // (Not a list's marker.)
        let text_at = line.text_at.filter(|_| !word);
        for (i, span) in line.spans.iter().enumerate() {
            if let Some(at) = text_at {
                if span.x + span.w <= at + 0.5 {
                    continue;
                }
                if span.x < at - 0.5 {
                    width += span.x + span.w - at;
                    count += span.text.chars().count();
                    continue;
                }
            }
            let text = if i == 0 { span.text.trim_start() } else { &span.text[..] };
            let text = if i == last && !word { text.trim_end() } else { text };
            let end = if word { first_break(text) } else { None };
            let text = &text[..end.unwrap_or(text.len())];
            if text.contains(|c| math::stands_for(c).is_some()) {
                width += span.w;
            } else {
                let n = text.chars().count();
                // The size it's written in (see [`run_props`]).
                let shifted = span.size < line.size * 0.85
                    && (span.baseline < line.baseline - line.size * 0.2 || span.baseline > line.baseline + line.size * 0.1);
                let size = if shifted { round_half(line.size) * SCRIPT } else { round_half(span.size) };
                let part = Span { text: text.to_string(), size, ..span.clone() };
                let share = span.w * n as f64 / span.text.chars().count().max(1) as f64;
                width += fonts::natural(&part).map_or(share, |w| w + span.spacing * n as f64);
                count += n;
            }
            if end.is_some() {
                break;
            }
        }
        (width, count)
    };
    let start = |line: &Piece| line.text_at.unwrap_or(line.b.x) + line.cut;
    // For each line, its room, and how wide it is without and with the next line's first word.
    let mut rows: Vec<Fit> = lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let own = wide(line, false);
            let next = lines.get(i + 1).filter(|n| n.page == line.page && n.col == line.col).map(|n| {
                let word = wide(n, true);
                let gap = if line.text().trim_end().ends_with('-') { -0.33 * line.size } else { 0.25 * line.size };
                (own.0 + gap + word.0, own.1 + word.1 + 1)
            });
            (right - start(line), own, next)
        })
        .collect();
    // Programs don't draw text exactly as wide as one another.
    let spare = |wide: f64| (wide * 0.008).max(0.5);
    let wrong = |step: i32, rows: &[Fit]| -> usize {
        let by = step as f64 * 0.05;
        rows.iter()
            .map(|(room, own, next)| {
                let over = own.0 + by * own.1 as f64 > room - spare(*room) * 0.8;
                let under = next.is_some_and(|n| n.0 + by * n.1 as f64 <= room + spare(*room) * 0.8);
                over as usize * 2 + under as usize
            })
            .sum()
    };
    if ragged {
        let longest = lines.iter().zip(&rows).map(|(l, r)| start(l) + r.1 .0).fold(f64::MIN, f64::max);
        let shortest = lines.iter().zip(&rows).filter_map(|(l, r)| Some(start(l) + r.2?.0)).fold(f64::MAX, f64::min);
        let spare = spare(longest - lines[0].b.x);
        let edge = if shortest > longest + spare { ((longest + shortest) * 0.5).min(longest + lines[0].size) } else { longest + spare };
        rows.iter_mut().zip(lines).for_each(|(r, l)| r.0 = edge - start(l));
        right = edge;
    }
    let best = |rows: &[_], most: i32| (-most..=most).min_by_key(|s: &i32| (wrong(*s, rows), s.abs())).unwrap_or(0);
    let all = best(&rows, 9);
    let steps: Vec<i32> = if wrong(all, &rows) == 0 { vec![all; rows.len()] } else { rows.chunks(1).map(|row| best(row, 16)).collect() };
    let exact = rows.chunks(1).zip(&steps).all(|(row, step)| wrong(*step, row) == 0);
    (steps.into_iter().map(|s| s as f64 * 0.05).collect(), exact, right)
}

/// Every word in the document, lowercased: evidence for joining a word hyphenated across lines.
type Vocabulary = std::collections::HashSet<String>;

fn word_key(word: &str) -> String {
    word.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()
}

fn vocabulary(pages: &[Page]) -> Vocabulary {
    // Whole lines, so a word whose ending is in italics is still one word.
    let mut words = Vocabulary::new();
    for piece in pages.iter().flat_map(|p| &p.pieces) {
        words.extend(piece.text().split_whitespace().filter(|w| !w.ends_with('-')).map(word_key).filter(|w| !w.is_empty()));
    }
    words
}

/// Words that many hyphenated ones start with, and that broken words seldom do.
const COMPOUND: &[&str] = &[
    "above", "age", "best", "cost", "cross", "double", "dual", "early", "eight", "ever", "far", "fast", "fifty", "fine", "first", "five",
    "fixed", "forty", "four", "free", "full", "half", "hard", "heavier", "heavy", "high", "higher", "large", "last", "left", "life",
    "light", "lighter", "long", "longer", "low", "lower", "many", "medium", "mid", "near", "new", "nine", "non", "old", "one", "open",
    "peer", "real", "right", "risk", "second", "self", "semi", "seven", "short", "shorter", "single", "six", "small", "state", "ten",
    "third", "thirty", "three", "time", "top", "twenty", "two", "user", "well", "wide", "wild", "world", "year",
];

/// Joins a paragraph's next line onto what came before: a space, or nothing where a word was
/// hyphenated across the break or the script doesn't use spaces.
fn join_lines(content: &mut [Inline], next: &Piece, words: &Vocabulary, soft: bool) {
    let next_text = next.text();
    let next_first = next_text.trim_start().chars().next();
    // Trailing spaces go, from the last runs back to the one the line's text ends in.
    for inline in content.iter_mut().rev() {
        if let Inline::Text(r) = inline {
            let trimmed = r.text.trim_end().len();
            r.text.truncate(trimmed);
            if !r.text.is_empty() {
                break;
            }
        }
    }
    // A hyphen can be a run of its own. Read back across formatting
    // changes only when we need the preceding word.
    let mut chars = content
        .iter()
        .rev()
        .filter_map(|i| match i {
            Inline::Text(r) => Some(r.text.chars().rev()),
            _ => None,
        })
        .flatten()
        .peekable();
    let Some(last) = chars.next() else { return };
    let hyphen = last == '-' && chars.peek().is_some_and(|c| c.is_alphabetic()) && next_first.is_some_and(char::is_lowercase);
    let remove = if hyphen {
        let word: Vec<_> = chars.take_while(|c| !c.is_whitespace()).collect();
        let mut joined: String = word.into_iter().rev().collect();
        let (start, rest) = (word_key(&joined), next_text.split_whitespace().next().unwrap_or(""));
        joined.push_str(rest);
        // `well-known` keeps its hyphen, and `com-pactly` doesn't: it doesn't start with a word.
        let whole = words.contains(&start) || start.contains('-') || COMPOUND.contains(&start.as_str());
        words.contains(&word_key(&joined)) || !whole
    } else {
        last == '\u{AD}'
    };
    let Some(Inline::Text(run)) = content.iter_mut().rev().find(|i| matches!(i, Inline::Text(r) if !r.text.is_empty())) else { return };
    if remove {
        run.text.pop();
        if soft {
            // The word can still be broken here, and is where the page has it.
            run.text.push('\u{AD}');
        }
    } else if !hyphen && !(is_cjk(last) && next_first.is_some_and(is_cjk)) {
        run.text.push(' ');
    }
}

fn cell_paragraph(pieces: &[Piece], align: Option<Align>, words: &Vocabulary) -> Paragraph {
    let mut content = Vec::new();
    for (i, piece) in pieces.iter().enumerate() {
        if i > 0 {
            join_lines(&mut content, piece, words, false);
        }
        push_spans(&mut content, piece, false, 0);
    }
    let mut paragraph = Paragraph { content, ..Default::default() };
    let rtl = pieces.iter().any(|p| p.rtl);
    if rtl {
        paragraph.props.rtl = Some(true);
    }
    paragraph.props.align = align.or(rtl.then_some(Align::Right));
    paragraph.props.space_before = Some(Emu(0));
    paragraph.props.space_after = Some(Emu(0));
    paragraph.props.line_spacing = Some(LineSpacing::Multiple(Percent(Percent::WHOLE)));
    paragraph
}

/// Keeps a row on the page of the row after it, so a table that fits on a page isn't split.
fn keep_next() -> Origin {
    Origin::new(Element::new(ns::W, "p").with_child(Element::new(ns::W, "pPr").with_child(Element::new(ns::W, "keepNext"))))
}

/// A cell's text set as [`look::dress`] read it off the page.
fn placed_paragraphs(pieces: &[Piece], look: &look::CellLook, shaded: bool, words: &Vocabulary) -> Vec<Paragraph> {
    let points = |v: f64| (v.abs() >= 0.1).then(|| Emu::from_points(v));
    let rtl = pieces.iter().any(|p| p.rtl);
    let mut out = Vec::new();
    for (n, part) in look.paragraphs.iter().enumerate() {
        let mut content = Vec::new();
        for (i, piece) in pieces[part.from..part.to].iter().enumerate() {
            match i.checked_sub(1).map(|i| part.breaks[i]) {
                Some(true) => {
                    if let Some(Inline::Text(run)) = content.last_mut() {
                        run.text.truncate(run.text.trim_end().len());
                        run.text.push('\n');
                    }
                }
                Some(false) => join_lines(&mut content, piece, words, false),
                None => {}
            }
            push_spans(&mut content, piece, false, 0);
        }
        if let Some(Inline::Text(run)) = content.last_mut() {
            run.text.truncate(run.text.trim_end().len());
        }
        if shaded {
            // Word turns text with no color of its own white on a dark cell.
            for inline in &mut content {
                if let Inline::Text(run) = inline {
                    run.props.color.get_or_insert(Color::rgb(Rgb::BLACK));
                }
            }
        }
        let mut paragraph = Paragraph { content, ..Default::default() };
        let props = &mut paragraph.props;
        props.rtl = rtl.then_some(true);
        props.align = look.align;
        props.indent_start = points(part.start);
        props.indent_end = points(part.end);
        props.indent_first_line = points(part.first);
        props.space_before = Some(Emu::from_points(part.before));
        props.space_after = Some(Emu::from_points(if n + 1 == look.paragraphs.len() { look.after } else { 0.0 }));
        props.line_spacing = Some(LineSpacing::Exactly(Emu::from_points(look.line)));
        out.push(paragraph);
    }
    out
}

/// Word's default cell margin, each side.
const CELL_MARGIN: f64 = 5.4;

fn border_element(side: &str, spec: Option<&BorderSpec>) -> Element {
    match spec {
        Some(s) => {
            let sz = (s.width_pt * 8.0).round().clamp(2.0, 96.0) as u32;
            let color = s.color.map(|c| c.hex()).unwrap_or_else(|| "auto".into());
            Element::new(ns::W, side)
                .with_attr(ns::W, "val", "single")
                .with_attr(ns::W, "sz", sz.to_string())
                .with_attr(ns::W, "space", "0")
                .with_attr(ns::W, "color", color)
        }
        None => Element::new(ns::W, side).with_attr(ns::W, "val", "nil"),
    }
}

/// Cell margins as Word counts them: top, right, bottom and left in twentieths of a point.
fn margin_twips(margins: Option<[f64; 4]>) -> [i64; 4] {
    margins.unwrap_or([0.0, CELL_MARGIN, 0.0, CELL_MARGIN]).map(|v| Emu::from_points(v.max(0.0)).twips())
}

/// `name` (`tcMar` or `tblCellMar`) with the sides of `margins` that aren't the ones in `usual`.
fn margins_element(name: &str, margins: [i64; 4], usual: [i64; 4]) -> Option<Element> {
    let mut m = Element::new(ns::W, name);
    for (side, k) in [("top", 0), ("left", 3), ("bottom", 2), ("right", 1)] {
        if margins[k] != usual[k] {
            m.push(Element::new(ns::W, side).with_attr(ns::W, "w", margins[k].to_string()).with_attr(ns::W, "type", "dxa"));
        }
    }
    (!m.children.is_empty()).then_some(m)
}

/// What a cell's properties are made from.
#[derive(Clone, PartialEq)]
struct CellProps {
    width_twips: i64,
    borders: Option<[Option<BorderSpec>; 4]>,
    margins: [i64; 4],
    text_direction: Option<&'static str>,
    at_foot: bool,
}

/// A cell's properties in a table whose cells have the margins `usual`.
fn cell_origin(cell: &CellProps, usual: [i64; 4]) -> Origin {
    let margins = margins_element("tcMar", cell.margins, usual);
    if cell.borders.is_none() && margins.is_none() && cell.text_direction.is_none() && !cell.at_foot {
        return Origin::default();
    }
    let mut tcpr = Element::new(ns::W, "tcPr")
        .with_child(Element::new(ns::W, "tcW").with_attr(ns::W, "w", cell.width_twips.max(0).to_string()).with_attr(ns::W, "type", "dxa"));
    if let Some([top, right, bottom, left]) = &cell.borders {
        let mut b = Element::new(ns::W, "tcBorders");
        b.push(border_element("top", top.as_ref()));
        b.push(border_element("left", left.as_ref()));
        b.push(border_element("bottom", bottom.as_ref()));
        b.push(border_element("right", right.as_ref()));
        tcpr.push(b);
    }
    if let Some(margins) = margins {
        tcpr.push(margins);
    }
    if cell.at_foot {
        tcpr.push(Element::new(ns::W, "vAlign").with_attr(ns::W, "val", "bottom"));
    }
    if let Some(dir) = cell.text_direction {
        tcpr.push(Element::new(ns::W, "textDirection").with_attr(ns::W, "val", dir));
    }
    Origin::new(Element::new(ns::W, "tc").with_child(tcpr))
}

fn build_table(table: &TableBuild, words: &Vocabulary, geometry: &Geometry) -> Table {
    let n = table.edges.len().saturating_sub(1);
    let columns: Vec<Emu> = table.edges.windows(2).map(|w| Emu::from_points((w[1] - w[0]).max(2.0))).collect();
    // How each column's cells line up: on the right (numbers), in the middle, or on the left.
    let aligns: Vec<Option<Align>> = (0..n)
        .map(|c| {
            let cells: Vec<&Piece> = table
                .rows
                .iter()
                .filter(|r| !r[c].covered && r[c].col_span == 1 && r[c].align.is_none())
                .filter_map(|r| r[c].pieces.first())
                .collect();
            if cells.len() < 2 {
                return None;
            }
            let spread = |f: &dyn Fn(&Piece) -> f64| {
                let v: Vec<f64> = cells.iter().map(|p| f(p)).collect();
                v.iter().cloned().fold(f64::MIN, f64::max) - v.iter().cloned().fold(f64::MAX, f64::min)
            };
            let size = cells.iter().map(|p| p.size).fold(0.0, f64::max);
            let (l, r, m) = (spread(&|p| p.b.x), spread(&|p| p.b.right()), spread(&|p| p.b.x + p.b.w / 2.0));
            if r <= size * 0.4 && l > size {
                Some(Align::Right)
            } else if m <= size * 0.4 && l > size && r > size {
                Some(Align::Center)
            } else {
                None
            }
        })
        .collect();
    // The margins most cells have go on the table, and cells alike share their properties: a table
    // can have thousands.
    let mut margins = std::collections::BTreeMap::new();
    for cell in table.rows.iter().flatten().filter(|c| !c.covered) {
        *margins.entry(margin_twips(cell.margins)).or_insert(0) += 1;
    }
    let usual = margins.into_iter().max_by_key(|m| m.1).map_or(margin_twips(None), |m| m.0);
    let mut made: std::collections::VecDeque<(CellProps, Origin)> = std::collections::VecDeque::new();
    let mut origin = |props: CellProps| {
        if let Some((_, origin)) = made.iter().find(|m| m.0 == props) {
            return origin.clone();
        }
        let origin = cell_origin(&props, usual);
        if made.len() == 32 {
            made.pop_back();
        }
        made.push_front((props, origin.clone()));
        origin
    };
    let kept = keep_next();
    let rows = table
        .rows
        .iter()
        .enumerate()
        .map(|(r_idx, row)| Row {
            height: table.row_heights.get(r_idx).copied().flatten().map(Emu::from_points),
            cells: row
                .iter()
                .enumerate()
                .map(|(c, cell)| {
                    if cell.covered {
                        let width: i64 = columns.iter().skip(c).take(cell.col_span.max(1) as usize).map(|w| w.twips()).sum();
                        let mut empty = Paragraph::default();
                        empty.props.line_spacing = Some(LineSpacing::Exactly(Emu::from_points(1.0)));
                        empty.props.space_after = Some(Emu(0));
                        return Cell {
                            covered: true,
                            fill: cell.fill.map(Color::rgb),
                            origin: origin(CellProps {
                                width_twips: width,
                                borders: cell.borders,
                                margins: usual,
                                text_direction: None,
                                at_foot: false,
                            }),
                            blocks: if cell.borders.is_some() { vec![Block::Paragraph(empty)] } else { Vec::new() },
                            ..Default::default()
                        };
                    }
                    let span = cell.col_span.max(1) as usize;
                    let width_twips: i64 = columns.iter().skip(c).take(span).map(|w| w.twips()).sum();
                    let align = cell.align.or(if span == 1 { aligns[c] } else { None });
                    let mut paragraphs = match &cell.look {
                        Some(look) => placed_paragraphs(&cell.pieces, look, cell.fill.is_some(), words),
                        None => vec![cell_paragraph(&cell.pieces, align, words)],
                    };
                    if r_idx + 1 < table.rows.len() && table.bbox.h < 700.0 {
                        for paragraph in &mut paragraphs {
                            paragraph.origin = kept.clone();
                        }
                    }
                    let blocks = paragraphs.into_iter().map(Block::Paragraph).collect();
                    Cell {
                        blocks,
                        col_span: cell.col_span.max(1),
                        row_span: cell.row_span.max(1),
                        covered: false,
                        fill: cell.fill.map(Color::rgb),
                        origin: origin(CellProps {
                            width_twips,
                            borders: cell.borders,
                            margins: margin_twips(cell.margins),
                            text_direction: cell.text_direction,
                            // The text fills its cell, spacing and all. Where the space above it is
                            // left out, at the top of a page, it still lands in the right place.
                            at_foot: cell.look.is_some() && cell.text_direction.is_none(),
                        }),
                    }
                })
                .collect(),
            ..Default::default()
        })
        .collect();
    let mut pr = Element::new(ns::W, "tblPr").with_child(
        Element::new(ns::W, "tblW").with_attr(ns::W, "w", columns.iter().map(|c| c.twips()).sum::<i64>().to_string()).with_attr(
            ns::W,
            "type",
            "dxa",
        ),
    );
    // From the margin to the table's left border, so the first column's text starts where it did.
    let indent = table.edges[0] - geometry.left;
    if indent.abs() > 0.5 {
        pr.push(Element::new(ns::W, "tblInd").with_attr(ns::W, "w", Emu::from_points(indent).twips().to_string()).with_attr(
            ns::W,
            "type",
            "dxa",
        ));
    }
    if table.explicit_borders {
        let mut borders = Element::new(ns::W, "tblBorders");
        for side in ["top", "left", "bottom", "right", "insideH", "insideV"] {
            borders.push(border_element(side, None));
        }
        pr.push(borders);
    } else {
        let default_border = BorderSpec { width_pt: 0.5, color: None };
        let mut sides = Vec::new();
        if table.ruled_h {
            sides.extend(["top", "bottom", "insideH"]);
        }
        if table.ruled_v {
            sides.extend(["left", "right", "insideV"]);
        }
        if !sides.is_empty() {
            let mut borders = Element::new(ns::W, "tblBorders");
            for side in ["top", "left", "bottom", "right", "insideH", "insideV"] {
                if sides.contains(&side) {
                    borders.push(border_element(side, Some(&default_border)));
                }
            }
            pr.push(borders);
        }
    }
    pr.push(Element::new(ns::W, "tblLayout").with_attr(ns::W, "type", "fixed"));
    if let Some(margins) = margins_element("tblCellMar", usual, margin_twips(None)) {
        pr.push(margins);
    }
    Table { columns, rows, style: None, origin: Origin::new(Element::new(ns::W, "tbl").with_child(pr)) }
}

#[allow(clippy::too_many_arguments)]
fn build_callout(
    callout: &CalloutBuild,
    document: &mut Document,
    pictures_in: &[PictureIn],
    read_media: &mut impl FnMut(usize, usize) -> std::sync::Arc<[u8]>,
    picture_count: &mut usize,
    body_size: f64,
    headings: &[f64],
    words: &Vocabulary,
    geometry: &Geometry,
    markers: &mut Vec<(usize, ListMarker)>,
) -> Table {
    let width = callout.b.w.min(geometry.text_width()).max(24.0);
    let col_emu = Emu::from_points(width);
    let pad_t = callout.items.first().map_or(6.0, |it| (it.b.y - callout.b.y).clamp(2.0, 24.0));
    let pad_b = callout.items.last().map_or(6.0, |it| (callout.b.bottom() - it.b.bottom()).clamp(2.0, 24.0));
    let pad_l = callout.items.iter().map(|it| it.b.x - callout.b.x).fold(f64::MAX, f64::min).clamp(4.0, 24.0);
    let pad_r = callout.items.iter().map(|it| callout.b.right() - it.b.right()).fold(f64::MAX, f64::min).clamp(4.0, 24.0);

    let mut blocks = Vec::new();
    for child in &callout.items {
        match &child.kind {
            ItemKind::Para(lines) => {
                let (paragraph, marker) = build_paragraph(lines, child, child.page_break, body_size, headings, words, geometry);
                markers.extend(marker.map(|m| (blocks.len(), m)));
                blocks.push(Block::Paragraph(paragraph));
            }
            ItemKind::Picture(index) => {
                let picture = &pictures_in[*index];
                let bytes = read_media(picture.offset, picture.length);
                let id = document.add_media(&picture.content_type, bytes);
                *picture_count += 1;
                blocks.push(Block::Paragraph(build_picture(child, id, *picture_count, geometry)));
            }
            _ => {}
        }
    }

    let cell = Cell {
        blocks,
        col_span: 1,
        row_span: 1,
        covered: false,
        fill: callout.fill.map(Color::rgb),
        origin: cell_origin(
            &CellProps {
                width_twips: col_emu.twips(),
                borders: Some(callout.borders),
                margins: margin_twips(Some([pad_t, pad_r, pad_b, pad_l])),
                text_direction: callout.text_direction,
                at_foot: false,
            },
            margin_twips(None),
        ),
    };
    let mut pr =
        Element::new(ns::W, "tblPr").with_child(Element::new(ns::W, "tblW").with_attr(ns::W, "w", "0").with_attr(ns::W, "type", "auto"));
    let indent = (callout.b.x - geometry.left).max(0.0);
    if indent > 0.5 {
        pr.push(Element::new(ns::W, "tblInd").with_attr(ns::W, "w", Emu::from_points(indent).twips().to_string()).with_attr(
            ns::W,
            "type",
            "dxa",
        ));
    }
    let mut borders = Element::new(ns::W, "tblBorders");
    for side in ["top", "left", "bottom", "right", "insideH", "insideV"] {
        borders.push(border_element(side, None));
    }
    pr.push(borders);
    pr.push(Element::new(ns::W, "tblLayout").with_attr(ns::W, "type", "fixed"));
    Table {
        columns: vec![col_emu],
        rows: vec![Row { height: Some(Emu::from_points(callout.b.h.max(12.0))), cells: vec![cell], ..Default::default() }],
        style: None,
        origin: Origin::new(Element::new(ns::W, "tbl").with_child(pr)),
    }
}

fn build_picture(item: &Item, media: String, n: usize, geometry: &Geometry) -> Paragraph {
    let max = geometry.text_width();
    let scale = if item.b.w > max { max / item.b.w } else { 1.0 };
    let (w, h) = (item.b.w * scale, item.b.h * scale);
    let image = Image {
        media,
        width: Emu::from_points(w),
        height: Emu::from_points(h),
        name: format!("Picture {n}"),
        description: None,
        decorative: false,
        origin: Origin::default(),
    };
    let mut paragraph = Paragraph { content: vec![Inline::Image(image)], ..Default::default() };
    if item.page_break {
        paragraph.origin = page_break_origin();
    }
    let (left, right) = item.column;
    let middle = item.b.x + item.b.w / 2.0;
    if scale < 1.0 {
    } else if (middle - (left + right) / 2.0).abs() <= (right - left) * 0.05 && item.b.x - left > 12.0 {
        paragraph.props.align = Some(Align::Center);
    } else if right - item.b.right() <= 6.0 && item.b.x - left > (right - left) * 0.3 {
        paragraph.props.align = Some(Align::Right);
    } else if item.b.x - geometry.left > 2.0 {
        paragraph.props.indent_start = Some(Emu::from_points((item.b.x - geometry.left).min(max - w).max(0.0).round()));
    }
    paragraph.props.space_before = Some(Emu::from_points(item.space_before.clamp(0.0, 400.0).round()));
    paragraph.props.space_after = Some(Emu(0));
    paragraph.props.line_spacing = Some(LineSpacing::Multiple(Percent(Percent::WHOLE)));
    paragraph
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    /// The rules found by height are the rules a look at every one of them finds.
    #[test]
    fn underlines_found_by_height_match_every_rule() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let odd = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.0, 0.0];
        for round in 0..300 {
            let mut value = |scale: f64| {
                let n = next();
                if n % 41 == 0 {
                    odd[(n / 41 % odd.len() as u64) as usize]
                } else {
                    (n % 10_000) as f64 / 10_000.0 * scale - scale * 0.1
                }
            };
            let rules: Vec<BBox> =
                (0..round % 60).map(|_| BBox { x: value(600.0), y: value(800.0), w: value(300.0), h: value(4.0) }).collect();
            let index = RulesByY::new(&rules);
            for _ in 0..40 {
                let (x, w, baseline, size) = (value(600.0), value(300.0), value(800.0), value(30.0).abs() + 0.5);
                let every = rules.iter().any(|r| underlines(r, x, w, baseline, size));
                assert_eq!(index.underlines(x, w, baseline, size), every, "round {round}: {x} {w} {baseline} {size} over {rules:?}");
            }
            // And for spans sitting right on each rule.
            for r in &rules {
                let (x, w, size) = (r.x, r.w * 0.9, 10.0);
                let baseline = r.y - 0.2;
                let every = rules.iter().any(|q| underlines(q, x, w, baseline, size));
                assert_eq!(index.underlines(x, w, baseline, size), every);
            }
        }
    }

    #[test]
    fn rules_between_heights() {
        let rule = |y: f64| BBox { x: 0.0, y, w: 10.0, h: 0.5 };
        let index = RulesByY::new(&[rule(30.0), rule(10.0), rule(f64::NAN), rule(20.0), rule(20.0), rule(-0.0)]);
        let ys = |low: f64, high: f64| index.between(low, high).iter().map(|r| r.y).collect::<Vec<_>>();
        assert_eq!(ys(10.0, 20.0), [10.0, 20.0, 20.0]);
        assert_eq!(ys(0.0, 0.0), [-0.0]);
        assert_eq!(ys(21.0, 29.0), Vec::<f64>::new());
        assert_eq!(ys(25.0, 15.0), Vec::<f64>::new());
        assert_eq!(ys(f64::NAN, 100.0), Vec::<f64>::new());
        assert_eq!(ys(f64::NEG_INFINITY, f64::INFINITY), [-0.0, 10.0, 20.0, 20.0, 30.0]);
    }

    fn span(text: &str, size: f64) -> Value {
        json!({ "text": text, "size": size, "font": "Arial" })
    }

    /// A line of text starting at `x` whose baseline is `y`, `width` points wide.
    fn frag(x: f64, y: f64, width: f64, size: f64, spans: Vec<Value>) -> Value {
        json!({ "x": x, "y": y - size * 0.8, "w": width, "h": size * 1.1, "baseline": y, "size": size, "spans": spans })
    }

    fn text(x: f64, y: f64, width: f64, t: &str) -> Value {
        frag(x, y, width, 11.0, vec![span(t, 11.0)])
    }

    fn page(fragments: Vec<Value>) -> Value {
        json!({ "width": 612, "height": 792, "fragments": fragments })
    }

    fn convert(pages: Vec<Value>) -> Document {
        convert_with(json!({ "title": "Converted", "pages": pages }), &[])
    }

    fn convert_with(input: Value, media: &[u8]) -> Document {
        let bytes = pdf_document_to_docx(&input.to_string(), media).unwrap();
        Compiler::new().with_layer(Words).read(&bytes, Some("out.docx")).unwrap()
    }

    fn texts(doc: &Document) -> Vec<String> {
        office_word::paragraphs(doc).into_iter().map(Paragraph::plain_text).filter(|t| !t.is_empty()).collect()
    }

    /// The text in boxes placed on the page.
    fn boxed(doc: &Document) -> Vec<String> {
        let raws = office_word::paragraphs(doc).into_iter().flat_map(|p| &p.content);
        raws.filter_map(|i| if let Inline::Raw { xml } = i { xml.descendant(ns::W, "txbxContent").map(Element::text) } else { None })
            .collect()
    }

    fn first_table(doc: &Document) -> &Table {
        let Body::Flow { blocks } = &doc.body else { panic!() };
        blocks.iter().find_map(|b| if let Block::Table(t) = b { Some(t) } else { None }).expect("a table")
    }

    fn line_piece(x: f64, y: f64, t: &str) -> Piece {
        piece_from(serde_json::from_value(text(x, y, 100.0, t)).unwrap(), 0, &RulesByY::new(&[])).unwrap()
    }

    #[test]
    fn long_wrapped_columns_keep_their_lines_and_split_words() {
        let mut pieces = Vec::new();
        for row in 0..500 {
            for x in [20.0, 220.0, 420.0] {
                let mut line = line_piece(x, 20.0 + row as f64 * 14.0, "struction and re");
                for t in ["con", "-  "] {
                    line.spans.push(Span { text: t.into(), italic: t == "con", ..line.spans[0].clone() });
                }
                pieces.push(line);
            }
        }
        let paragraphs = group_paragraphs(pieces);
        assert_eq!(paragraphs.len(), 3);
        let words = Vocabulary::from(["reconstruction".into()]);
        for (i, lines) in paragraphs.iter().enumerate() {
            assert!(lines.iter().all(|line| line.b.x == 20.0 + i as f64 * 200.0));
            assert_eq!(
                cell_paragraph(lines, None, &words).plain_text(),
                format!("{}struction and recon-  ", "struction and recon".repeat(499))
            );
        }
    }

    #[test]
    fn joins_wrapped_lines_into_paragraphs_and_keeps_page_setup() {
        let doc = convert(vec![page(vec![
            text(72.0, 100.0, 460.0, "The first paragraph wraps over two lines because it"),
            text(72.0, 114.0, 200.0, "is long enough."),
            text(72.0, 142.0, 466.0, "A second paragraph starts after a gap and goes on to"),
            text(72.0, 156.0, 120.0, "its end."),
        ])]);
        assert_eq!(
            texts(&doc),
            [
                "The first paragraph wraps over two lines because it is long enough.",
                "A second paragraph starts after a gap and goes on to its end."
            ]
        );
        let section = &office_word::sections(&doc)[0];
        assert_eq!(section.page_width, Emu::from_points(612.0));
        assert_eq!(section.page_height, Emu::from_points(792.0));
        assert_eq!(section.margin_left, Emu::from_points(72.0));
        assert_eq!(doc.properties.title.as_deref(), Some("Converted"));
        let p = office_word::paragraphs(&doc)[1];
        assert_eq!(p.props.space_after, Some(Emu(0)));
        assert!(p.props.space_before.unwrap().points() > 8.0);
    }

    #[test]
    fn finds_tables_in_aligned_columns_but_not_in_two_column_text() {
        let row = |y: f64, cells: [&str; 3]| -> Vec<Value> {
            cells.iter().enumerate().map(|(i, t)| text(72.0 + i as f64 * 150.0, y, 6.0 * t.len() as f64, t)).collect()
        };
        let mut fragments = vec![text(72.0, 80.0, 100.0, "Before")];
        fragments.extend(row(110.0, ["Name", "City", "Score"]));
        fragments.extend(row(126.0, ["Ann", "Rome", "12"]));
        fragments.extend(row(142.0, ["Bob", "Paris", "7"]));
        let doc = convert(vec![page(fragments)]);
        let Body::Flow { blocks } = &doc.body else { panic!() };
        let table = blocks.iter().find_map(|b| if let Block::Table(t) = b { Some(t) } else { None }).expect("a table");
        let cells: Vec<Vec<String>> = table.rows.iter().map(|r| r.cells.iter().map(Cell::plain_text).collect()).collect();
        assert_eq!(cells, [["Name", "City", "Score"], ["Ann", "Rome", "12"], ["Bob", "Paris", "7"]]);

        // Two columns of running text read down the left column, then the right.
        let mut columns = Vec::new();
        for i in 0..6 {
            let y = 100.0 + i as f64 * 14.0;
            let end = if i == 5 { "." } else { "" };
            columns.push(text(72.0, y, 220.0, &format!("left column line {i} with words that fill{end}")));
            columns.push(text(320.0, y, 220.0, &format!("right column line {i} with words that fill")));
        }
        let doc = convert(vec![page(columns)]);
        let Body::Flow { blocks } = &doc.body else { panic!() };
        assert!(blocks.iter().all(|b| matches!(b, Block::Paragraph(_))));
        let sect = office_word::paragraphs(&doc).into_iter().find_map(|p| p.origin.get()?.path(ns::W, &["pPr", "sectPr", "cols"]).cloned());
        let last = doc.origin.get().unwrap().path(ns::W, &["body", "sectPr", "cols"]).cloned();
        assert_eq!(sect.or(last).unwrap().attr_ns(ns::W, "num"), Some("2"));
        let all: Vec<String> = texts(&doc).into_iter().filter(|t| !t.trim_matches('\u{c}').is_empty()).collect();
        assert_eq!(all.len(), 2, "{all:?}");
        assert!(all[0].starts_with("left column line 0") && all[0].ends_with("line 5 with words that fill."));
        assert!(all[1].starts_with("right column line 0"));
    }

    #[test]
    fn breaks_pages_drops_running_heads_and_joins_paragraphs_across_pages() {
        let head = |n: usize| text(72.0, 40.0, 100.0, &format!("Annual report {n}"));
        let number = |n: usize| text(300.0, 760.0, 10.0, &n.to_string());
        let doc = convert(vec![
            page(vec![head(1), text(72.0, 100.0, 468.0, "This sentence runs to the end of the page and"), number(1)]),
            page(vec![head(2), text(72.0, 100.0, 200.0, "carries on here."), number(2)]),
            page(vec![head(3), text(72.0, 100.0, 200.0, "A new page."), number(3)]),
        ]);
        assert_eq!(texts(&doc), ["This sentence runs to the end of the page and \u{c}carries on here.", "A new page."]);
        let p = office_word::paragraphs(&doc)[1];
        assert!(p.origin.get().unwrap().path(ns::W, &["pPr", "pageBreakBefore"]).is_some());
    }

    #[test]
    fn a_photo_keeps_its_picture_and_a_scan_keeps_its_words() {
        let png = b"\x89PNG\r\n\x1a\nfake";
        let word = |x: f64, y: f64, t: &str| {
            let mut w = text(x, y, 60.0, t);
            w["ocr"] = json!(true);
            w
        };
        let mut fragments = vec![text(72.0, 80.0, 468.0, "A page with a photo of an advert and a scan of a letter beside it")];
        // A photo with two words in it.
        fragments.extend([word(100.0, 200.0, "HEINZ"), word(100.0, 230.0, "KETCHUP")]);
        // A scan, covering 40% of the page, full of recognized words.
        for i in 0..20 {
            fragments.push(word(330.0, 160.0 + i as f64 * 14.0, "Dear"));
            fragments.push(word(394.0, 160.0 + i as f64 * 14.0, "reader"));
            fragments.push(word(458.0, 160.0 + i as f64 * 14.0, "letter"));
        }
        let picture =
            |x: f64, w: f64| json!({ "x": x, "y": 140, "w": w, "h": 400, "offset": 0, "length": png.len(), "contentType": "image/png" });
        let doc = convert_with(
            json!({ "pages": [{ "width": 612, "height": 792, "fragments": fragments, "pictures": [picture(80.0, 200.0), picture(320.0, 230.0)] }] }),
            png,
        );
        let all = texts(&doc).join("|");
        assert_eq!(doc.media.len(), 1, "the photo stays, the scan goes: {all}");
        assert!(!all.contains("HEINZ"), "{all}");
        assert!(all.contains("Dear reader letter"), "{all}");
    }

    #[test]
    fn keeps_hyphenated_words_and_joins_broken_ones() {
        let doc = convert(vec![page(vec![
            text(72.0, 100.0, 468.0, "This paragraph about the well-"),
            text(72.0, 114.0, 468.0, "known state-of-the-"),
            text(72.0, 128.0, 468.0, "art methods and their recon-"),
            text(72.0, 142.0, 200.0, "struction goes on."),
            text(72.0, 170.0, 300.0, "A reconstruction is said once more."),
        ])]);
        let italic = |t: &str| json!({ "text": t, "size": 11, "font": "Arial", "italic": true });
        let split = convert(vec![page(vec![
            text(72.0, 100.0, 468.0, "The design was re-"),
            text(72.0, 114.0, 468.0, "sign of the times, and it is a long line"),
            frag(72.0, 128.0, 200.0, 11.0, vec![span("She resign", 11.0), italic("ed")]),
            text(72.0, 156.0, 468.0, "A bold re-"),
            frag(72.0, 170.0, 300.0, 11.0, vec![span("work", 11.0), italic("ing of it.")]),
            frag(72.0, 226.0, 468.0, 11.0, vec![span("Then a bold re", 11.0), italic("-")]),
            text(72.0, 240.0, 300.0, "working of the plan."),
            text(72.0, 198.0, 300.0, "The reworking is done."),
        ])]);
        // (Where the page broke a word, it can still break.)
        assert!(texts(&split).iter().any(|t| t == "A bold re\u{ad}working of it."));
        let all: Vec<String> = texts(&split).iter().map(|t| t.replace('\u{ad}', "")).collect();
        assert!(all[0].starts_with("The design was resign of"), "{all:?}");
        assert!(all.iter().any(|t| t == "A bold reworking of it."), "{all:?}");
        assert!(all.iter().any(|t| t == "Then a bold reworking of the plan."), "{all:?}");
        assert_eq!(
            texts(&doc)[0].replace('\u{ad}', ""),
            "This paragraph about the well-known state-of-the-art methods and their reconstruction goes on."
        );
    }

    fn grid(x: f64, y: f64, cols: usize, rows: usize, w: f64, h: f64) -> Vec<Value> {
        let (right, bottom) = (x + w * cols as f64, y + h * rows as f64);
        let mut rules: Vec<Value> = (0..=rows).map(|r| json!({"x": x, "y": y + h * r as f64 - 0.25, "w": right - x, "h": 0.5})).collect();
        rules.extend((0..=cols).map(|c| json!({"x": x + w * c as f64 - 0.25, "y": y, "w": 0.5, "h": bottom - y})));
        rules
    }

    fn cells(x: f64, y: f64, w: f64, h: f64, rows: &[&[&str]]) -> Vec<Value> {
        let at = |r: usize, c: usize, t: &str| text(x + 5.0 + w * c as f64, y + h * (r as f64 + 0.7), 5.0 * t.len() as f64, t);
        rows.iter().enumerate().flat_map(|(r, row)| row.iter().enumerate().map(move |(c, t)| at(r, c, t))).collect()
    }

    fn tables(doc: &Document) -> Vec<&Table> {
        let Body::Flow { blocks } = &doc.body else { panic!() };
        blocks.iter().filter_map(|b| if let Block::Table(t) = b { Some(t) } else { None }).collect()
    }

    /// Word makes one table of two with nothing between them, as wide as the last.
    #[test]
    fn tables_one_after_the_other_have_a_paragraph_between_them() {
        let mut fragments = cells(72.0, 100.0, 90.0, 18.0, &[&["Item", "Cost"], &["Cable", "10"], &["Motor", "40"]]);
        fragments.extend(cells(
            72.0,
            180.0,
            60.0,
            18.0,
            &[&["City", "Sales", "Year"], &["Perth", "12", "2024"], &["Hobart", "15", "2025"]],
        ));
        let mut input = page(fragments);
        let mut rules = grid(72.0, 100.0, 2, 3, 90.0, 18.0);
        rules.extend(grid(72.0, 180.0, 3, 3, 60.0, 18.0));
        input["rules"] = json!(rules);
        let doc = convert(vec![input]);
        let Body::Flow { blocks } = &doc.body else { panic!() };
        assert_eq!(tables(&doc).len(), 2);
        assert!(!blocks.windows(2).any(|w| matches!(w, [Block::Table(_), Block::Table(_)])));
    }

    #[test]
    fn a_heading_row_that_starts_every_page_is_kept() {
        let one = |n: usize| {
            let rows = [
                ["Country", "Area", "Rate", "Total"],
                ["Spain", "12", "3.5", "90"],
                ["Italy", "14", "4.5", "80"],
                ["Malta", "16", "5.5", "70"],
            ];
            let rows: Vec<Vec<String>> =
                rows.iter().map(|r| r.iter().map(|t| if *t == "90" { format!("{n}0") } else { t.to_string() }).collect()).collect();
            let rows: Vec<Vec<&str>> = rows.iter().map(|r| r.iter().map(String::as_str).collect()).collect();
            let rows: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
            let mut input = page(cells(72.0, 30.0, 90.0, 18.0, &rows));
            input["rules"] = json!(grid(72.0, 30.0, 4, 4, 90.0, 18.0));
            input
        };
        let doc = convert((1..=4).map(one).collect());
        let all = tables(&doc);
        assert_eq!(all.len(), 4);
        for t in all {
            assert_eq!(t.rows[0].cells[0].plain_text(), "Country");
        }
    }

    #[test]
    fn pages_of_another_size_get_a_section_of_their_own() {
        let tall = page(vec![text(72.0, 100.0, 60.0, "Upright")]);
        let mut wide = page(vec![text(72.0, 100.0, 60.0, "Turned")]);
        (wide["width"], wide["height"]) = (json!(792), json!(612));
        let doc = convert(vec![tall.clone(), wide, tall]);
        let sizes: Vec<bool> = office_word::sections(&doc).iter().map(|s| s.page_width > s.page_height).collect();
        assert_eq!(sizes, [false, true, false]);
    }

    /// Rows as tall as they were, text in the middle or at the right where it was, and only the
    /// borders the page draws.
    #[test]
    fn a_table_keeps_its_row_heights_alignment_and_lines() {
        let mut fragments = Vec::new();
        for (i, (label, value)) in [("Region", "Sales"), ("North", "1200"), ("South", "85"), ("West", "430")].iter().enumerate() {
            let y = 114.0 + 24.0 * i as f64;
            fragments.push(text(80.0, y, 40.0, label));
            let w = 6.0 * value.len() as f64;
            fragments.push(text(260.0 - w, y, w, value));
        }
        let mut input = page(fragments);
        input["rules"] = json!([100, 122, 196].map(|y| json!({"x": 72, "y": y, "w": 200, "h": 1})));
        let doc = convert(vec![input]);
        let t = tables(&doc)[0];
        assert_eq!(t.rows.len(), 4);
        for row in &t.rows[1..3] {
            assert!((row.height.unwrap().points() - 24.0).abs() < 1.5, "{:?}", row.height);
        }
        for row in &t.rows {
            let Block::Paragraph(p) = &row.cells[1].blocks[0] else { panic!() };
            assert_eq!(p.props.align, Some(Align::Right));
        }
        let border = |r: usize, side: &str| {
            let b = t.rows[r].cells[0].origin.get().unwrap().path(ns::W, &["tcPr", "tcBorders", side]).unwrap();
            b.attr_ns(ns::W, "val").unwrap().to_string()
        };
        assert_eq!(
            [border(0, "top"), border(0, "bottom"), border(1, "bottom"), border(3, "bottom")],
            ["single", "single", "nil", "single"]
        );
        assert_eq!(border(1, "left"), "nil");
    }

    #[test]
    fn letters_placed_one_by_one_make_words() {
        let mut fragments: Vec<Value> =
            "Species".chars().enumerate().map(|(i, c)| text(72.0 + 7.0 * i as f64, 100.0, 5.4, &c.to_string())).collect();
        fragments.push(text(72.0, 130.0, 200.0, "A line of ordinary text below."));
        assert_eq!(texts(&convert(vec![page(fragments)]))[0], "Species");
    }

    #[test]
    fn fonts_few_computers_have_become_common_ones() {
        let mut fragments = vec![
            text(72.0, 100.0, 210.0, "Results of the survey by region and year"),
            text(72.0, 114.0, 190.0, "More results of the survey by region"),
            text(72.0, 128.0, 12.0, "20"),
            text(72.0, 142.0, 150.0, "A line in a font Word has"),
        ];
        for (f, font) in fragments.iter_mut().zip(["Myriad Pro", "Myriad Pro", "Adv P7DA6", "Georgia"]) {
            f["spans"][0]["font"] = json!(font);
        }
        fragments[2]["spans"][0]["text"] = json!("2");
        let doc = convert(vec![page(fragments)]);
        let runs: Vec<(String, Option<String>)> = {
            let Body::Flow { blocks } = &doc.body else { panic!() };
            let inlines = blocks.iter().filter_map(|b| if let Block::Paragraph(p) = b { Some(&p.content) } else { None }).flatten();
            inlines.filter_map(|i| if let Inline::Text(r) = i { Some((r.text.clone(), r.props.font.clone())) } else { None }).collect()
        };
        let font = |key: &str| {
            runs.iter().find(|r| r.0.contains(key)).unwrap_or_else(|| panic!("{key} in {runs:?}")).1.clone().unwrap_or_default()
        };
        assert!(["Arial", "Arial Narrow", "Calibri"].contains(&font("Results").as_str()));
        assert_eq!(font("Word has"), "Georgia");
        // This font's `2` is a minus sign.
        assert!(runs.iter().any(|r| r.0.contains('−')));
        // One that comes with Word isn't any better where it can't be drawn.
        let mut lines: Vec<Value> = (0..4).map(|i| text(72.0, 100.0 + 14.0 * i as f64, 180.0, "A line in a font Word has")).collect();
        lines.iter_mut().for_each(|f| f["spans"][0]["font"] = json!("Georgia"));
        let doc = convert_with(json!({ "missingFonts": ["georgia"], "pages": [page(lines)] }), &[]);
        assert_eq!(paragraphs(&doc)[0].runs().next().unwrap().props.font.as_deref(), Some("Times New Roman"));
    }

    fn paragraphs(doc: &Document) -> Vec<&Paragraph> {
        let Body::Flow { blocks } = &doc.body else { panic!() };
        blocks.iter().filter_map(|b| if let Block::Paragraph(p) = b { Some(p) } else { None }).collect()
    }

    const PROSE: &str = "Lines of running text that fill their column to its edge";

    /// Two columns: running text, and a list of works with each number set apart from its entry.
    #[test]
    fn a_list_in_the_second_column_keeps_its_numbers_in_their_size() {
        let mut fragments = Vec::new();
        for i in 0..18 {
            let y = 100.0 + 12.0 * i as f64;
            fragments.push(text(72.0, y, 220.0, PROSE));
            if i % 2 == 0 {
                fragments.push(frag(320.0, y, 10.0, 7.0, vec![span(&format!("{}.", i / 2 + 1), 7.0)]));
            }
            let entry = if i % 2 == 0 { "Keller A (2011) The first line of an entry in a list" } else { "of works, and its second." };
            fragments.push(frag(338.0, y, if i % 2 == 0 { 202.0 } else { 90.0 }, 7.0, vec![span(entry, 7.0)]));
        }
        let doc = convert(vec![page(fragments)]);
        let entries: Vec<&Paragraph> = paragraphs(&doc).into_iter().filter(|p| p.plain_text().starts_with("Keller")).collect();
        assert_eq!(entries.len(), 9, "{:?}", texts(&doc));
        for entry in entries {
            assert_eq!(entry.mark.as_ref().and_then(|m| m.size), Some(FontSize::from_points(7.0)));
        }
    }

    /// Justified text with few words in a line has wide gaps, each as wide.
    #[test]
    fn a_line_stretched_to_fill_its_column_is_one_line() {
        let mut fragments = vec![text(72.0, 100.0, 220.0, PROSE)];
        let mut x = 72.0;
        for (word, w) in [("In", 8.0), ("general,", 32.0), ("your", 20.0), ("filing", 24.0), ("status", 28.0), ("depends", 38.0)] {
            fragments.push(text(x, 112.0, w, word));
            x += w + 14.0;
        }
        fragments.push(text(72.0, 124.0, 220.0, "on whether you are married on the last day of the year."));
        let doc = convert(vec![page(fragments)]);
        assert!(texts(&doc).iter().any(|t| t.contains("In general, your filing status depends")), "{:?}", texts(&doc));
    }

    #[test]
    fn a_table_in_one_column_has_no_cells_in_the_other() {
        let mut fragments: Vec<Value> = (0..24).map(|i| text(72.0, 100.0 + 12.0 * i as f64, 220.0, PROSE)).collect();
        fragments.extend((0..12).map(|i| text(320.0, 100.0 + 12.0 * i as f64, 220.0, PROSE)));
        for (i, row) in
            [["Region", "Sales", "Share"], ["North", "1200", "48%"], ["South", "85", "3%"], ["West", "430", "17%"]].iter().enumerate()
        {
            fragments.extend(row.iter().enumerate().map(|(j, t)| text(324.0 + 80.0 * j as f64, 256.0 + 12.0 * i as f64, 30.0, t)));
        }
        let doc = convert(vec![page(fragments)]);
        let found = tables(&doc);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].rows[0].cells.iter().map(Cell::plain_text).collect::<Vec<_>>(), ["Region", "Sales", "Share"]);
    }

    /// Three columns, and a caption across the last two: the first goes on beside it.
    #[test]
    fn a_caption_across_some_columns_is_placed_beside_the_others() {
        let column =
            |x: f64, from: usize| (from..30).map(move |i| text(x, 100.0 + 12.0 * i as f64, 150.0, "Text that fills a narrow column"));
        let mut fragments: Vec<Value> = column(60.0, 0).chain(column(230.0, 8)).chain(column(400.0, 8)).collect();
        fragments.push(text(240.0, 170.0, 290.0, "A caption under a photo as wide as two of the columns"));
        let doc = convert(vec![page(fragments)]);
        assert!(boxed(&doc).iter().any(|t| t.contains("A caption under a photo")), "{:?}", boxed(&doc));
        assert!(!texts(&doc).iter().any(|t| t.starts_with("A caption")));
    }

    /// Text only lined up, which the network reads and nothing else marks.
    #[test]
    fn the_network_finds_a_table_without_lines() {
        let rows = [
            ["Treatment", "Before", "After"],
            ["Placebo", "12.5", "12.1"],
            ["Low dose", "12.7", "9.8"],
            ["High dose", "12.4", "6.3"],
            ["Combined", "12.6", "4.9"],
        ];
        let mut fragments = vec![text(72.0, 80.0, 400.0, "The table shows the mean scores of each group before and after the trial.")];
        for (i, row) in rows.iter().enumerate() {
            for (j, t) in row.iter().enumerate() {
                fragments.push(text(90.0 + 120.0 * j as f64, 110.0 + 14.0 * i as f64, 5.0 * t.len() as f64, t));
            }
        }
        fragments.push(text(72.0, 210.0, 400.0, "Scores fell most in the group given both treatments at the same time."));
        let input = json!({ "pages": [page(fragments)] }).to_string();
        let model = include_bytes!("../../../src/lib/tableModel.bin");
        let bytes = pdf_document_to_docx_by_models(&input, &[], Models { tables: Some(model), ..Default::default() }).unwrap();
        let doc = Compiler::new().with_layer(Words).read(&bytes, Some("out.docx")).unwrap();
        let found = tables(&doc);
        assert_eq!(found.len(), 1);
        let read: Vec<Vec<String>> = found[0].rows.iter().map(|r| r.cells.iter().map(Cell::plain_text).collect()).collect();
        assert_eq!(read, rows);
        // Weights that aren't the network's are as good as none.
        for bad in [&b""[..], b"WTN1", &model[..5000]] {
            assert!(pdf_document_to_docx_by_models(&input, &[], Models { tables: Some(bad), math: Some(bad) }).is_ok());
        }
    }

    fn segmented_page(fragments: Vec<Value>, columns: i32, mut rules: Vec<Value>, rows: &[&str]) -> Value {
        for y in [100, 132, 208] {
            for column in 0..columns {
                rules.push(json!({"x":72+column*100, "y":y, "w":100, "h":1}));
            }
        }
        let mut input = page(fragments);
        input["rules"] = json!(rules);
        input["tableHints"] = json!([{"bbox":[80,102,columns*100+50,204],"drawn":false,"rows":rows,"last":rows.last()}]);
        input
    }

    #[test]
    fn segmented_borders_keep_grouped_headers_wrapped_labels_numbers_and_blanks() {
        let mut fragments = vec![
            text(200.0, 112.0, 80.0, "Sales"),
            text(80.0, 128.0, 40.0, "Region"),
            text(180.0, 128.0, 30.0, "Q1"),
            text(280.0, 128.0, 30.0, "Q2"),
            text(80.0, 144.0, 80.0, "Northern"),
            text(244.0, 144.0, 65.0, "123 456"),
            text(80.0, 157.0, 50.0, "District"),
            text(80.0, 180.0, 34.0, "Group"),
        ];
        for (y, label, a, b) in [(170.0, "South", "12", "34"), (185.0, "East", "", "56"), (200.0, "West", "78", "90")] {
            fragments.push(text(80.0, y, 40.0, label));
            if !a.is_empty() {
                fragments.push(text(180.0, y, 20.0, a));
            }
            fragments.push(text(280.0, y, 20.0, b));
        }
        let input = segmented_page(
            fragments,
            3,
            vec![json!({"x":172,"y":115,"w":200,"h":1})],
            &["RegionQ1Q2", "NorthernDistrict123456", "SouthGroup1234", "East56", "West7890"],
        );
        let doc = convert(vec![input]);
        let t = first_table(&doc);
        assert_eq!(t.rows.len(), 7);
        assert_eq!(t.rows[0].cells[0].row_span, 2);
        assert_eq!(t.rows[0].cells[1].col_span, 2);
        assert_eq!(t.rows[2].cells[0].plain_text().split_whitespace().collect::<String>(), "NorthernDistrict");
        assert_eq!(t.rows[2].cells[1].plain_text(), "123");
        assert_eq!(t.rows[2].cells[2].plain_text(), "456");
        assert_eq!(t.rows[4].cells[0].plain_text(), "Group");
        assert_eq!(t.rows[5].cells[1].plain_text(), "");
        assert_eq!(t.rows[5].cells[2].plain_text(), "56");
    }

    #[test]
    fn repeated_panels_require_a_vertical_divider() {
        let mut fragments = Vec::new();
        for (i, row) in
            [["City", "Sales", "City", "Sales"], ["A", "1", "D", "4"], ["B", "2", "E", "5"], ["C", "3", "F", "6"]].iter().enumerate()
        {
            for (j, s) in row.iter().enumerate() {
                fragments.push(text(80.0 + j as f64 * 100.0, 120.0 + i as f64 * 26.0, 40.0, s));
            }
        }
        for divided in [true, false] {
            let rules = if divided { vec![json!({"x":272,"y":100,"w":1,"h":108})] } else { vec![] };
            let doc = convert(vec![segmented_page(fragments.clone(), 4, rules, &["CitySalesCitySales", "A1D4", "B2E5", "C3F6"])]);
            let Body::Flow { blocks } = &doc.body else { panic!() };
            let tables: Vec<_> = blocks.iter().filter_map(|b| if let Block::Table(t) = b { Some(t) } else { None }).collect();
            if divided {
                assert_eq!(tables.len(), 2);
                for t in &tables {
                    assert_eq!(t.rows.len(), 4);
                    assert_eq!(t.columns.len(), 2);
                }
                assert_eq!(tables[0].rows[3].cells[1].plain_text(), "3");
                assert_eq!(tables[1].rows[3].cells[1].plain_text(), "6");
            } else {
                assert!(!tables.iter().any(|t| t.columns.len() == 2));
            }
        }
    }

    #[test]
    fn table_hints_separate_rows_without_horizontal_rules_and_leave_notes_outside() {
        for vertical in [false, true] {
            let mut fragments = Vec::new();
            for (i, row) in [["Item", "Qty", "Cost"], ["Cable", "2", "10"], ["Motor", "5", "40"], ["Pump", "3", "60"]].iter().enumerate() {
                for (j, value) in row.iter().enumerate() {
                    fragments.push(text(80.0 + j as f64 * 100.0, 112.0 + i as f64 * 16.0, 32.0, value));
                }
            }
            fragments.push(text(80.0, 182.0, 255.0, "Source: inventory records."));
            let mut input = page(fragments);
            let mut rules: Vec<_> = [100, 116, 166].iter().map(|y| json!({"x":72, "y":y, "w":300, "h":1})).collect();
            if vertical {
                rules.extend([72, 172, 272, 372].iter().map(|x| json!({"x":x, "y":100, "w":1, "h":66})));
            }
            input["rules"] = json!(rules);
            input["tableHints"] =
                json!([{"bbox":[80,100,320,161],"drawn":false,"rows":["ItemQtyCost","Cable210","Motor540","Pump360"],"last":"Pump360"}]);
            let doc = convert(vec![input]);
            let Body::Flow { blocks } = &doc.body else { panic!() };
            let Block::Table(table) = &blocks[0] else { panic!("expected a table") };
            let cells: Vec<Vec<String>> = table.rows.iter().map(|r| r.cells.iter().map(Cell::plain_text).collect()).collect();
            assert_eq!(cells, [["Item", "Qty", "Cost"], ["Cable", "2", "10"], ["Motor", "5", "40"], ["Pump", "3", "60"]]);
            assert!(matches!(&blocks[1], Block::Paragraph(p) if p.plain_text() == "Source: inventory records."));
        }
    }

    #[test]
    fn a_last_row_hint_keeps_the_rest_of_a_wrapped_definition() {
        let mut input = page(vec![
            text(72.0, 100.0, 40.0, "Term"),
            text(220.0, 100.0, 60.0, "Definition"),
            text(72.0, 115.0, 40.0, "Lake"),
            text(220.0, 115.0, 90.0, "A body of water"),
            text(72.0, 130.0, 40.0, "Island"),
            text(220.0, 130.0, 120.0, "Land surrounded"),
            text(220.0, 145.0, 50.0, "by water"),
        ]);
        input["tableHints"] = json!([{"bbox":[72,90,340,132],"drawn":false,
            "rows":["TermDefinition","LakeAbodyofwater","IslandLandsurrounded"],"last":"IslandLandsurrounded"}]);
        let doc = convert(vec![input]);
        let Body::Flow { blocks } = &doc.body else { panic!() };
        let Block::Table(table) = &blocks[0] else { panic!("expected a table") };
        assert_eq!(table.rows[2].cells[1].plain_text(), "Land surrounded by water");
    }

    #[test]
    fn ruled_table_preserves_spans_wraps_shading_and_rotated_headers() {
        let h_rule = |x: f64, y: f64, w: f64| json!({ "x": x, "y": y, "w": w, "h": 0.75, "color": "64748B" });
        let v_rule = |x: f64, y: f64, h: f64| json!({ "x": x, "y": y, "w": 0.75, "h": h, "color": "64748B" });
        let rules = vec![
            // Outer top/bottom and inner horizontal rules. Row 0 col 0 has rowspan=2 (no rule at y=130 across x=72..172).
            h_rule(72.0, 100.0, 300.0),
            h_rule(172.0, 130.0, 200.0),
            h_rule(72.0, 160.0, 300.0),
            h_rule(72.0, 210.0, 300.0),
            // Vertical rules: x=72, x=172, x=272 (missing in row 0 for colspan=2), x=372.
            v_rule(72.0, 100.0, 110.0),
            v_rule(172.0, 100.0, 110.0),
            v_rule(272.0, 130.0, 80.0),
            v_rule(372.0, 100.0, 110.0),
        ];
        let boxes = vec![
            json!({ "x": 72, "y": 100, "w": 100, "h": 60, "fill": "1F4E79" }),
            json!({ "x": 172, "y": 100, "w": 200, "h": 30, "fill": "1F4E79" }),
        ];
        let mut rot_q1 = text(215.0, 148.0, 12.0, "Q1 Metric");
        rot_q1["angle"] = json!(270.0);
        let fragments = vec![
            text(80.0, 120.0, 50.0, "Region"),
            text(210.0, 120.0, 120.0, "Spend Summary"),
            rot_q1,
            text(290.0, 150.0, 20.0, "Q2"),
            text(80.0, 180.0, 40.0, "North"),
            // Multi-line wrapped text in two columns simultaneously on the same row.
            text(180.0, 178.0, 80.0, "First line of"),
            text(180.0, 192.0, 60.0, "col one."),
            text(280.0, 178.0, 80.0, "First line of"),
            text(280.0, 192.0, 60.0, "col two."),
        ];
        let doc = convert_with(
            json!({ "pages": [{ "width": 612, "height": 792, "fragments": fragments, "rules": rules, "boxes": boxes }] }),
            &[],
        );
        let Body::Flow { blocks } = &doc.body else { panic!() };
        let table = blocks.iter().find_map(|b| if let Block::Table(t) = b { Some(t) } else { None }).expect("ruled table");
        assert_eq!(table.rows.len(), 3);
        assert_eq!(table.columns.len(), 3);
        // Row 0: Region (rowspan=2), Spend Summary (colspan=2), shaded #1F4E79.
        assert_eq!(table.rows[0].cells[0].row_span, 2);
        assert_eq!(table.rows[0].cells[0].plain_text(), "Region");
        assert_eq!(table.rows[0].cells[1].col_span, 2);
        assert_eq!(table.rows[0].cells[1].plain_text(), "Spend Summary");
        assert_eq!(table.rows[0].cells[1].fill, Some(Color::rgb(Rgb(0x1F, 0x4E, 0x79))));
        assert!(table.rows[0].cells[2].covered);
        // Row 1: col 0 covered by rowspan; col 1 has rotated header with textDirection="btLr".
        assert!(table.rows[1].cells[0].covered);
        assert_eq!(table.rows[1].cells[1].plain_text(), "Q1 Metric");
        let td = table.rows[1].cells[1].origin.get().unwrap().path(ns::W, &["tcPr", "textDirection"]).unwrap();
        assert_eq!(td.attr_ns(ns::W, "val"), Some("btLr"));
        // Row 2: both wrapped columns stayed intact inside their cells.
        assert_eq!(table.rows[2].cells[1].plain_text(), "First line of col one.");
        assert_eq!(table.rows[2].cells[2].plain_text(), "First line of col two.");
    }

    #[test]
    fn booktabs_table_keeps_multi_column_wraps_and_spanned_rows() {
        let h_rule = |y: f64| json!({ "x": 72.0, "y": y, "w": 460.0, "h": 1.0 });
        let rules = vec![h_rule(96.0), h_rule(118.0), h_rule(156.0), h_rule(194.0)];
        let fragments = vec![
            text(72.0, 110.0, 60.0, "Program"),
            text(180.0, 110.0, 80.0, "Scope"),
            text(380.0, 110.0, 70.0, "Status"),
            // Row 1: two columns wrap simultaneously between y=118 and y=156.
            text(72.0, 132.0, 60.0, "Sensors"),
            text(180.0, 132.0, 160.0, "Deploy monitors across forty"),
            text(380.0, 132.0, 140.0, "Thirty-two active today;"),
            text(180.0, 146.0, 110.0, "rural feeder lines."),
            text(380.0, 146.0, 120.0, "eight awaiting permits."),
            // Row 2: spanned summary row across columns 0..=1 plus status in column 2.
            text(72.0, 174.0, 220.0, "Combined summary across all feeders"),
            text(380.0, 174.0, 80.0, "On track"),
        ];
        let doc = convert_with(json!({ "pages": [{ "width": 612, "height": 792, "fragments": fragments, "rules": rules }] }), &[]);
        let Body::Flow { blocks } = &doc.body else { panic!() };
        let table = blocks.iter().find_map(|b| if let Block::Table(t) = b { Some(t) } else { None }).expect("booktabs table");
        assert_eq!(table.rows.len(), 3);
        assert_eq!(table.rows[1].cells[1].plain_text(), "Deploy monitors across forty rural feeder lines.");
        assert_eq!(table.rows[1].cells[2].plain_text(), "Thirty-two active today; eight awaiting permits.");
        assert_eq!(table.rows[2].cells[0].col_span, 2);
        assert!(table.rows[2].cells[1].covered);
        assert_eq!(table.rows[2].cells[0].plain_text(), "Combined summary across all feeders");
        assert_eq!(table.rows[2].cells[2].plain_text(), "On track");
    }

    #[test]
    fn a_list_in_a_shaded_box_keeps_its_numbers() {
        let doc = convert_with(
            json!({ "pages": [{
                "width": 612, "height": 792,
                "boxes": [{ "x": 54, "y": 150, "w": 400, "h": 90, "fill": "F0F5FA" }],
                "fragments": [
                    text(64.0, 175.0, 200.0, "1. Turn off the power."),
                    text(64.0, 205.0, 200.0, "2. Open the cover."),
                ],
            }] }),
            &[],
        );
        let list: Vec<_> =
            office_word::paragraphs(&doc).into_iter().filter_map(|p| Some((p.plain_text(), office_word::list_of(&doc, p)?.0))).collect();
        assert_eq!(list.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>(), ["Turn off the power.", "Open the cover."]);
        assert_eq!(list[0].1, list[1].1, "one list, counting on");
    }

    #[test]
    fn sideways_lines_are_read_in_order() {
        for (angle, first, second) in [(90.0, 200.0, 180.0), (270.0, 180.0, 200.0)] {
            let line = |x: f64, t: &str| {
                let mut line = text(x, 220.0, 12.0, t);
                line["angle"] = json!(angle);
                line
            };
            let all = boxed(&convert(vec![page(vec![line(first, "Total"), line(second, "revenue")])]));
            assert_eq!(all, ["Totalrevenue"], "{angle}");
        }
    }

    #[test]
    fn standalone_rotated_text_is_preserved_without_scrambling_prose() {
        let mut stamp = text(540.0, 220.0, 12.0, "INTERNAL COPY");
        stamp["angle"] = json!(270.0);
        let doc = convert(vec![page(vec![text(72.0, 100.0, 400.0, "Regular upright paragraph on the page."), stamp])]);
        let all = texts(&doc);
        assert!(all.contains(&"Regular upright paragraph on the page.".to_string()), "{all:?}");
        assert_eq!(boxed(&doc), ["INTERNAL COPY"]);

        // A callout box mixing a rotated label with upright body text stays upright as a cell.
        let mut tag = text(64.0, 175.0, 12.0, "NOTE");
        tag["angle"] = json!(270.0);
        let mixed = convert_with(
            json!({
                "pages": [{
                    "width": 612, "height": 792,
                    "boxes": [{ "x": 54, "y": 150, "w": 400, "h": 60, "fill": "F0F5FA" }],
                    "fragments": [tag, text(92.0, 178.0, 320.0, "Horizontal body text inside the same box.")],
                }]
            }),
            &[],
        );
        let Body::Flow { blocks } = &mixed.body else { panic!() };
        let Block::Table(callout) = &blocks[0] else { panic!("expected callout table") };
        assert!(callout.rows[0].cells[0].origin.get().and_then(|el| el.path(ns::W, &["tcPr", "textDirection"])).is_none());
    }

    /// Each paragraph's text, with its column and page breaks, and what its section's columns are.
    fn columns_of(doc: &Document) -> Vec<String> {
        let paragraphs = office_word::paragraphs(doc);
        let sections = paragraphs.iter().filter_map(|p| p.origin.get()?.path(ns::W, &["pPr", "sectPr"]).cloned());
        let last = doc.origin.get().and_then(|o| o.path(ns::W, &["body", "sectPr"])).cloned();
        sections.chain(last).map(|s| s.child(ns::W, "cols").and_then(|c| c.attr_ns(ns::W, "num")).unwrap_or("1").to_string()).collect()
    }

    #[test]
    fn a_heading_over_two_columns_is_a_section_of_its_own_and_text_runs_on_between_them() {
        let mut lines = vec![text(72.0, 80.0, 468.0, "A title that goes across both of the columns under it, all the way")];
        for i in 0..10 {
            let y = 120.0 + i as f64 * 14.0;
            lines.push(text(72.0, y, 220.0, &format!("left column line {i} with words that fill")));
            lines.push(text(320.0, y, 220.0, &format!("right column line {i} with words that fill")));
        }
        let doc = convert(vec![page(lines)]);
        assert_eq!(columns_of(&doc), ["1", "2"]);
        // The sentence has no end at the foot of the first column.
        let text = texts(&doc).into_iter().find(|t| t.starts_with("left column")).unwrap();
        assert!(text.contains("line 9 with words that fill \u{c}right column line 0"), "{text}");
    }

    #[test]
    fn lines_side_by_side_at_a_pages_foot_are_one_line_with_tabs() {
        let body =
            (0..4).map(|i| text(72.0, 100.0 + i as f64 * 14.0, 468.0, "Some text of the page, from margin to margin, that goes on and on"));
        let foot = [text(72.0, 700.0, 60.0, "Journal"), text(250.0, 700.0, 80.0, "January 2020"), text(530.0, 700.0, 10.0, "7")];
        let all = texts(&convert(vec![page(body.chain(foot).collect())]));
        assert!(all.contains(&"Journal\tJanuary 2020\t7".to_string()), "{all:?}");
    }

    #[test]
    fn a_drop_cap_is_a_drop_cap() {
        let mut lines = vec![frag(72.0, 128.0, 24.0, 40.0, vec![span("O", 40.0)])];
        lines.push(text(100.0, 114.0, 440.0, "nce there was a page whose first letter was as high as two lines"));
        lines.push(text(100.0, 128.0, 440.0, "of it, and whose other lines went on from margin to margin under"));
        lines.push(text(72.0, 142.0, 468.0, "that letter, as they do in books and in papers and on this page now"));
        lines.push(text(72.0, 156.0, 100.0, "and then."));
        let doc = convert(vec![page(lines)]);
        let paragraphs = office_word::paragraphs(&doc);
        let cap = paragraphs.iter().position(|p| p.origin.get().is_some_and(|o| o.path(ns::W, &["pPr", "framePr"]).is_some())).unwrap();
        assert_eq!(paragraphs[cap].plain_text(), "O");
        let frame = paragraphs[cap].origin.get().unwrap().path(ns::W, &["pPr", "framePr"]).unwrap();
        assert_eq!(frame.attr_ns(ns::W, "lines"), Some("2"));
        assert!(paragraphs[cap + 1].plain_text().starts_with("nce there was"));
    }

    #[test]
    fn words_nobody_can_see_are_left_out() {
        let mut hidden = frag(300.0, 300.0, 200.0, 100.0, vec![span("zyxwvuts", 100.0)]);
        hidden["ocr"] = json!(true);
        let all = texts(&convert(vec![page(vec![text(72.0, 100.0, 300.0, "What the page says."), hidden])]));
        assert_eq!(all, ["What the page says."]);
    }

    #[test]
    fn form_fields_can_be_filled_in() {
        let mut input = page(vec![text(72.0, 100.0, 30.0, "Name"), text(72.0, 130.0, 60.0, "I agree")]);
        input["fields"] = json!([
            { "kind": "text", "name": "name", "value": "Ada", "x": 110, "y": 88, "w": 200, "h": 16, "size": 11 },
            { "kind": "checkbox", "name": "ok", "checked": true, "x": 140, "y": 120, "w": 12, "h": 12, "size": 0 },
            // (At the page's foot, where text is placed.)
            { "kind": "text", "name": "date", "value": "1 May", "x": 72, "y": 744, "w": 200, "h": 16, "size": 11 },
        ]);
        let doc = convert(vec![input]);
        let raws: Vec<String> = office_word::paragraphs(&doc)
            .into_iter()
            .flat_map(|p| &p.content)
            .filter_map(|i| if let Inline::Raw { xml } = i { Some(xml.to_xml_string()) } else { None })
            .collect();
        let all = raws.join("");
        assert_eq!(all.matches("<w:sdt>").count() + all.matches("<w:sdt ").count(), 3, "{all}");
        assert!(
            all.contains("<w:text/>") && all.contains("w14:checked w14:val=\"1\"") && texts(&doc).iter().any(|t| t.contains("Ada")),
            "{all}"
        );
    }

    #[test]
    fn a_drawing_of_many_lines_is_one_shape() {
        let rules: Vec<Value> = (0..80).map(|i| json!({ "x": 100, "y": 200 + i * 3, "w": 150, "h": 0.5 })).collect();
        let mut input = page(vec![text(72.0, 100.0, 300.0, "A drawing is under this.")]);
        input["rules"] = json!(rules);
        let doc = convert(vec![input]);
        let shapes = office_word::paragraphs(&doc).into_iter().flat_map(|p| &p.content).filter(|i| matches!(i, Inline::Raw { .. })).count();
        assert_eq!(shapes, 1);
    }

    #[test]
    fn lines_break_where_the_page_breaks_them() {
        // The second line's first word would fit on the first one.
        let words = ["A line that is not as long as", "it could be, and the next one is", "about as long as that."];
        let lines: Vec<Piece> = words.iter().enumerate().map(|(i, t)| line_piece(72.0, 100.0 + i as f64 * 14.0, t)).collect();
        let (spacing, exact, edge) = fit_lines(&lines, 540.0, true);
        assert!(exact, "{spacing:?} {edge}");
        assert!(edge < 540.0);
    }

    fn unseen(mut fragment: Value) -> Value {
        fragment["ocr"] = json!(true);
        fragment
    }

    #[test]
    fn a_line_of_thousands_of_numbers_is_read() {
        let numbers = (0..20_000).map(|i| text(i as f64 * 40.0, 100.0, 12.0, "[1]")).collect();
        assert!(!texts(&convert(vec![page(numbers)])).is_empty());
    }

    #[test]
    fn a_scan_with_some_text_of_its_own_keeps_the_words_read_off_it() {
        let png = b"\x89PNG\r\n\x1a\nfake";
        let mut fragments: Vec<Value> = (0..5)
            .map(|i| text(72.0, 100.0 + i as f64 * 14.0, 468.0, "A line of text that is there to be seen, and long enough to count."))
            .collect();
        fragments.extend((0..3).map(|i| unseen(text(72.0, 300.0 + i as f64 * 14.0, 300.0, "Words read off the scan."))));
        let scan = json!({ "x": 0, "y": 0, "w": 612, "h": 792, "offset": 0, "length": png.len(), "contentType": "image/png" });
        let doc = convert_with(json!({ "pages": [{ "width": 612, "height": 792, "fragments": fragments, "pictures": [scan] }] }), png);
        assert!(texts(&doc).join(" ").contains("Words read off the scan."), "{:?}", texts(&doc));
    }

    #[test]
    fn columns_of_short_lines_side_by_side_are_read_down() {
        let mut lines = Vec::new();
        for i in 0..10 {
            let y = 100.0 + i as f64 * 22.0;
            lines.push(text(72.0, y, 220.0, &format!("Left {i}.")));
            lines.push(text(320.0, y, 220.0, &format!("Right {i}.")));
        }
        let all = texts(&convert(vec![page(lines)])).join(" ");
        let at = |t: &str| all.find(t).unwrap_or_else(|| panic!("{t}: {all}"));
        assert!(at("Left 9.") < at("Right 0."), "{all}");
    }

    #[test]
    fn a_pdfs_private_characters_dont_stand_for_its_fields() {
        let mut input = page(vec![text(72.0, 100.0, 300.0, &"\u{100000}\u{F0000}".repeat(50)), text(72.0, 130.0, 60.0, "Name")]);
        input["fields"] = json!([{ "kind": "text", "name": "name", "value": "Ada", "x": 140, "y": 120, "w": 200, "h": 16, "size": 11 }]);
        let all = texts(&convert(vec![input])).join(" ");
        assert_eq!(all.matches("Ada").count(), 1, "{all}");
    }

    #[test]
    fn a_big_first_letter_in_a_box_stays_in_its_text() {
        let mut lines = vec![frag(72.0, 128.0, 24.0, 40.0, vec![span("O", 40.0)])];
        lines.push(text(100.0, 114.0, 400.0, "nce there was a page whose first letter was as high as two lines"));
        lines.push(text(100.0, 128.0, 400.0, "of it, and whose other lines went on from margin to margin under"));
        lines.push(text(72.0, 142.0, 100.0, "that letter."));
        let mut input = page(lines);
        input["boxes"] = json!([{ "x": 60, "y": 80, "w": 460, "h": 80, "fill": "EEEEEE" }]);
        let doc = convert(vec![input]);
        let Body::Flow { blocks } = &doc.body else { panic!() };
        let all: String =
            blocks.iter().map(|b| if let Block::Table(t) = b { t.rows[0].cells[0].plain_text() } else { String::new() }).collect();
        assert!(all.contains("Once there was"), "{all}");
    }

    #[test]
    fn hidden_turned_words_are_left_out_and_seen_ones_run_their_own_way() {
        let turned = |angle: f64, t: &str| {
            let mut line = text(300.0, 300.0, 12.0, t);
            line["angle"] = json!(angle);
            line
        };
        let body = || text(72.0, 100.0, 300.0, "What the page says.");
        assert!(boxed(&convert(vec![page(vec![body(), unseen(turned(90.0, "HIDDEN"))])])).is_empty());
        let xml = |angle: f64| {
            let doc = convert(vec![page(vec![body(), turned(angle, "SEEN")])]);
            let raws = office_word::paragraphs(&doc).into_iter().flat_map(|p| p.content.clone());
            raws.filter_map(|i| if let Inline::Raw { xml } = i { Some(xml.to_xml_string()) } else { None }).collect::<String>()
        };
        assert!(xml(270.0).contains(r#"vert="vert270""#));
        assert!(xml(90.0).contains(r#"vert="vert""#));
        assert!(xml(180.0).contains(r#"rot="10800000""#) && xml(180.0).contains(r#"vert="horz""#));
    }

    #[test]
    fn what_is_far_off_the_page_is_somewhere_word_can_open() {
        let mut input = page(vec![text(72.0, 100.0, 300.0, "What the page says.")]);
        input["rules"] = json!([{ "x": -200000, "y": 300, "w": 200300, "h": 1 }]);
        let doc = convert(vec![input]);
        let paragraphs = office_word::paragraphs(&doc);
        let raws = paragraphs.iter().flat_map(|p| &p.content).filter_map(|i| {
            if let Inline::Raw { xml } = i {
                Some(xml.to_xml_string())
            } else {
                None
            }
        });
        for xml in raws {
            for at in xml.split("posOffset>").skip(1).step_by(2) {
                assert!(at.split('<').next().unwrap().parse::<i32>().is_ok(), "{at}");
            }
        }
    }

    #[test]
    fn sparse_words_read_off_a_scan_of_most_of_the_page_stay_when_the_scan_goes() {
        let png = b"\x89PNG\r\n\x1a\nfake";
        let mut fragments: Vec<Value> = (0..5)
            .map(|i| text(72.0, 200.0 + i as f64 * 14.0, 468.0, "A line of text that is there to be seen, and long enough to count."))
            .collect();
        fragments.push(unseen(text(200.0, 500.0, 40.0, "Sparse")));
        let scan = json!({ "x": 0, "y": 100, "w": 612, "h": 525, "offset": 0, "length": png.len(), "contentType": "image/png" });
        let doc = convert_with(json!({ "pages": [{ "width": 612, "height": 792, "fragments": fragments, "pictures": [scan] }] }), png);
        assert!(!doc.media.is_empty() || texts(&doc).join(" ").contains("Sparse"), "{:?}", texts(&doc));
    }

    #[test]
    fn letters_set_at_a_slant_are_one_line_the_right_way_round() {
        let letters = "Slanted".chars().enumerate().map(|(i, c)| {
            let mut letter = frag(200.0 + i as f64 * 6.0, 300.0 + i as f64 * 6.0, 8.0, 12.0, vec![span(&c.to_string(), 12.0)]);
            letter["angle"] = json!(45.0);
            letter
        });
        let body = text(72.0, 100.0, 300.0, "What the page says.");
        assert_eq!(boxed(&convert(vec![page(std::iter::once(body).chain(letters).collect())])), ["Slanted"]);
    }

    #[test]
    fn a_list_field_says_all_thats_picked_and_has_each_option_once() {
        let mut input = page(vec![text(72.0, 100.0, 300.0, "Pick some.")]);
        let field = |y: f64, kind: &str, value: &str| json!({ "kind": kind, "name": kind, "value": value, "x": 72, "y": y, "w": 200, "h": 16, "size": 11, "options": ["One", "Two", "Two", ""] });
        input["fields"] = json!([field(130.0, "list", "One, Two"), field(160.0, "combo", "Three"), field(190.0, "combo", "One")]);
        let doc = convert(vec![input]);
        let raws = office_word::paragraphs(&doc).into_iter().flat_map(|p| p.content.clone());
        let xml: String = raws.filter_map(|i| if let Inline::Raw { xml } = i { Some(xml.to_xml_string()) } else { None }).collect();
        assert!(texts(&doc).iter().any(|t| t.contains("One, Two")), "{:?}", texts(&doc));
        assert_eq!(
            (xml.matches("<w:text/>").count(), xml.matches("<w:comboBox>").count(), xml.matches("<w:dropDownList>").count()),
            (1, 1, 1),
            "{xml}"
        );
        assert_eq!(xml.matches("w:value=\"Two\"").count(), 2);
    }

    #[test]
    fn typed_notes_and_stamps_float_over_the_page() {
        let png = b"\x89PNG\r\n\x1a\nfake";
        let note = json!({ "x": 100, "y": 200, "w": 150, "h": 30, "text": "Paid <now>\n& filed", "size": 11, "font": "Arial", "align": "center", "color": "#FF0000" });
        let mark = |kind: &str, y: f64| json!({ "x": 100, "y": y, "w": 80, "h": 30, "offset": 0, "length": png.len(), "contentType": "image/png", "mark": kind });
        let mut input = page(vec![text(72.0, 100.0, 300.0, "What the page says.")]);
        input["notes"] = json!([note]);
        input["pictures"] = json!([mark("over", 300.0), mark("under", 90.0)]);
        let doc = convert_with(json!({ "pages": [input] }), png);
        assert_eq!(boxed(&doc), ["Paid <now>& filed"]);
        assert_eq!(texts(&doc), ["What the page says."]);
        let bytes = pdf_document_to_docx(
            &json!({ "pages": [{ "width": 612, "height": 792, "pictures": [mark("over", 300.0), mark("under", 90.0)] }] }).to_string(),
            png,
        )
        .unwrap();
        let package = office_core::opc::Package::read(&bytes).unwrap();
        let main = package.main_part().unwrap();
        let xml = package.xml(&main).unwrap().root.to_xml_string();
        assert_eq!((xml.matches(r#"behindDoc="0""#).count(), xml.matches(r#"behindDoc="1""#).count()), (1, 1));
        assert!(!xml.contains("writan-at") && !xml.contains("wp:inline") && xml.contains(r#"name="Picture 1""#));
        let root = package.xml(&main).unwrap().root;
        let anchor = root.descendant(office_core::xml::ns::WP, "anchor").unwrap();
        let parts: Vec<&str> = anchor.elements().map(|e| e.local.as_ref()).collect();
        assert_eq!(parts[..6], ["simplePos", "positionH", "positionV", "extent", "effectExtent", "wrapNone"]);
        assert_eq!(parts[6], "docPr");
    }

    #[test]
    fn a_drawings_labels_are_text_over_it() {
        let png = b"\x89PNG\r\n\x1a\nfake";
        let mut input = page(vec![
            text(72.0, 100.0, 300.0, "What the page says."),
            text(150.0, 300.0, 40.0, "Label"),
            unseen(text(150.0, 330.0, 40.0, "Hidden")),
        ]);
        input["pictures"] = json!([{ "x": 100, "y": 200, "w": 300, "h": 200, "offset": 0, "length": png.len(), "contentType": "image/png", "figure": true, "bare": true }]);
        let doc = convert_with(json!({ "pages": [input] }), png);
        assert_eq!(texts(&doc), ["What the page says."]);
        assert_eq!(boxed(&doc), ["Label"]);
    }

    #[test]
    fn a_compound_broken_at_its_hyphen_keeps_it() {
        let broken = |first: &str, then: &str| {
            let lines =
                vec![text(72.0, 100.0, 400.0, first), text(72.0, 114.0, 400.0, then), text(72.0, 128.0, 200.0, "and so on to the end.")];
            texts(&convert(vec![page(lines)])).join(" ").replace('\u{AD}', "")
        };
        assert!(broken("These are the rules for every kind of heavy-", "duty truck that is sold in the country").contains("heavy-duty"));
        assert!(broken("These are the rules for every kind of com-", "pactly built truck that is sold in there").contains("compactly"));
    }

    #[test]
    fn a_contents_pages_numbers_stay_beside_their_titles() {
        let piece = |v: Value| piece_from(serde_json::from_value(v).unwrap(), 0, &RulesByY::new(&[])).unwrap();
        let entry = |y: f64, section: &str, title: &str, page: &str| {
            vec![
                text(72.0, y, 14.0, section),
                text(96.0, y, 120.0, title),
                text(230.0, y, 250.0, ". . . . . . ."),
                text(530.0, y, 10.0, page),
            ]
        };
        let rows = [
            entry(100.0, "1", "Introduction", "10"),
            entry(116.0, "1.1", "The fonts there are", "17"),
            entry(146.0, "A.2", "Installing them", "24"),
            // A line that has a number in it, and some that are in a table of them.
            vec![text(72.0, 200.0, 100.0, "Chapter"), text(300.0, 200.0, 10.0, "12")],
            vec![text(72.0, 220.0, 100.0, "Apples"), text(480.0, 220.0, 10.0, "12"), text(530.0, 220.0, 10.0, "13")],
        ];
        let mut lines: Vec<Vec<Piece>> = rows.into_iter().map(|row| row.into_iter().map(piece).collect()).collect();
        columns::contents(&mut lines);
        assert_eq!(lines.iter().map(Vec::len).collect::<Vec<_>>(), [1, 1, 1, 2, 3]);
        assert_eq!(lines[2][0].text(), "A.2\tInstalling them\t. . . . . . .\t24");
        assert_eq!(lines[2][0].tabs.last(), Some(&(540.0, true)), "The number ends where it did");
    }

    #[test]
    fn a_minus_sign_of_its_own_stays_with_its_amount() {
        let doc = convert(vec![page(vec![
            text(72.0, 100.0, 4.0, "-"),
            text(76.0, 100.0, 40.0, "1,234.50"),
            text(72.0, 140.0, 300.0, "What there is to pay."),
        ])]);
        assert_eq!(texts(&doc), ["-1,234.50", "What there is to pay."]);
        let list = convert(vec![page(vec![
            text(72.0, 100.0, 4.0, "-"),
            text(90.0, 100.0, 60.0, "12 apples"),
            text(72.0, 140.0, 300.0, "What there is to eat."),
        ])]);
        assert_eq!(texts(&list)[0], "12 apples", "And a bullet is one");
    }
}
