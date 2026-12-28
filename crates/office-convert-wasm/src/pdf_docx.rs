//! Rebuilds an editable Word document from a PDF, the way Word opens one: the text PDFium reads
//! from each page, with its fonts, sizes, colours and links, joined into paragraphs in reading
//! order, with lists, tables and pictures, on the PDF's page size and margins.
//!
//! The app's PDF worker reads the pages (`layout` in `src/editors/pdf/engine/worker.ts`) into
//! fragments: runs of characters on one baseline that touch, split where their formatting
//! changes. Everything here is geometry on those fragments, in points from the page's top left.

mod fonts;
mod grid;
mod look;
mod net;
mod positioned;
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
    pages: Vec<PageIn>,
    #[serde(default)]
    positioned: bool,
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
    /// Counter-clockwise turn in degrees (0 when upright).
    #[serde(default)]
    angle: f64,
    spans: Vec<SpanIn>,
}

#[derive(Deserialize)]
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
    /// Tab stops the text jumps to (page positions; `true` for one that aligns text on its right).
    tabs: Vec<(f64, bool)>,
    /// Counter-clockwise turn in degrees (0 when upright).
    angle: f64,
    page: usize,
}

impl Piece {
    fn text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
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

fn is_cjk(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30FF}' | '\u{3400}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{FF00}'..='\u{FFEF}')
}

pub fn pdf_document_to_docx(json: &str, media: &[u8]) -> Result<Vec<u8>, String> {
    pdf_document_to_docx_with(json, media.len(), None, |offset, length| std::sync::Arc::from(&media[offset..offset + length]))
}

/// The same, finding tables with the network in `model` too.
pub fn pdf_document_to_docx_by_model(json: &str, media: &[u8], model: &[u8]) -> Result<Vec<u8>, String> {
    pdf_document_to_docx_with(json, media.len(), Some(model), |offset, length| std::sync::Arc::from(&media[offset..offset + length]))
}

pub(crate) fn pdf_document_to_docx_with(
    json: &str,
    media_len: usize,
    model: Option<&[u8]>,
    read_media: impl FnMut(usize, usize) -> std::sync::Arc<[u8]>,
) -> Result<Vec<u8>, String> {
    let input: Input = serde_json::from_str(json).map_err(|e| format!("Invalid PDF layout JSON: {e}"))?;
    write_document(input, media_len, model, read_media).map_err(|e| format!("Could not write the Word document: {e}"))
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
    rules: Vec<Rule>,
    boxes: Vec<PageBox>,
    paint: Vec<PageBox>,
}

impl Page {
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
    model: Option<&[u8]>,
    mut read_media: impl FnMut(usize, usize) -> std::sync::Arc<[u8]>,
) -> office_core::Result<Vec<u8>> {
    if input.positioned {
        return positioned::write(input, media_len, read_media);
    }
    let mut input = input;
    fonts::settle(&mut input.pages);
    let hidden = running_heads(&input.pages);
    let mut pictures_in = Vec::new();
    let mut pages = Vec::new();
    for (index, page) in input.pages.into_iter().enumerate() {
        let figures: Vec<BBox> = page.pictures.iter().filter(|p| p.figure).map(|p| BBox { x: p.x, y: p.y, w: p.w, h: p.h }).collect();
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
        for (f, fragment) in page.fragments.into_iter().enumerate() {
            if hidden.contains(&(index, f)) {
                continue;
            }
            let (cx, cy) = (fragment.x + fragment.w / 2.0, fragment.y + fragment.h / 2.0);
            if figures.iter().any(|b| inside(*b, cx, cy)) {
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
        let mut pictures = Vec::new();
        for picture in page.pictures {
            let b = BBox { x: picture.x, y: picture.y, w: picture.w, h: picture.h };
            if b.w < 2.0 || b.h < 2.0 || picture.offset.saturating_add(picture.length) > media_len || picture.length == 0 {
                continue;
            }
            let within = |p: &Piece| inside(b, p.b.x + p.b.w / 2.0, p.b.y + p.b.h / 2.0);
            // Recognized words over a picture: the picture is the scan they were read from when
            // they cover much of it, and a photo with some words in it otherwise.
            let read: f64 = pieces.iter().filter(|p| p.ocr && within(p)).map(|p| p.b.w * p.b.h).sum();
            if read > 0.0 {
                let page_sized = b.w * b.h >= area * 0.7;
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
        pages.push(Page {
            table_hints: page.table_hints,
            width: page.width,
            height: page.height,
            pieces,
            rotated,
            pictures,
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
    let net = model.and_then(net::Net::read);
    for page in &pages {
        let section = sizes.iter().position(|s| *s == size_of(page)).unwrap_or(0);
        let mut page_items = page_items(page, &pictures_in, body_size, &geometries[section], net.as_ref());
        page_items.iter_mut().for_each(|item| item.section = section);
        fit_tables(&mut page_items, &geometries[section]);
        if page_items.is_empty() {
            continue;
        }
        let first = items.len();
        items.extend(page_items);
        if first > 0 {
            let continued = items[first - 1].section == section && continues_across_pages(&items[first - 1], &items[first], body_size);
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

    let mut document = Document::new(Kind::Word);
    document.properties.title = input.title.map(|t| xml_text(&t)).filter(|t| !t.is_empty());
    let mut blocks = Vec::new();
    let mut lists: Vec<(usize, Option<usize>, ListMarker)> = Vec::new();
    let mut picture_count = 0;
    let mut headings: Vec<f64> = Vec::new();
    collect_heading_sizes(&items, body_size, &mut headings);
    headings.sort_by(|a, b| b.total_cmp(a));
    headings.dedup();
    let mut turns = 0;
    for (idx, item) in items.iter().enumerate() {
        let geometry = &geometries[item.section];
        let turned = idx > 0 && items[idx - 1].section != item.section;
        if turned {
            turns += 1;
            blocks.push(Block::Paragraph(section_break(&geometries[items[idx - 1].section].section())));
        }
        // The new section starts the page.
        let page_break = item.page_break && !turned;
        // Word joins two tables with nothing between them into one.
        if !item.page_break
            && matches!(item.kind, ItemKind::Table(_) | ItemKind::Callout(_))
            && matches!(blocks.last(), Some(Block::Table(_)))
        {
            let mut between = break_paragraph();
            between.origin = Origin::default();
            between.props.space_before = Some(Emu::from_points((item.space_before - 1.0).clamp(0.0, 400.0)));
            blocks.push(Block::Paragraph(between));
        }
        let gap_after_for_table = items
            .get(idx + 1)
            .filter(|next| !next.page_break && matches!(next.kind, ItemKind::Table(_) | ItemKind::Callout(_)))
            .map(|next| next.space_before);
        match &item.kind {
            ItemKind::Para(lines) => {
                let (mut paragraph, marker) = build_paragraph(lines, item, page_break, body_size, &headings, &words, geometry);
                if let Some(gap) = gap_after_for_table {
                    if gap > 0.5 {
                        paragraph.props.space_after = Some(Emu::from_points(gap.clamp(0.0, 200.0).round()));
                    }
                }
                if let Some(marker) = marker {
                    lists.push((blocks.len(), None, marker));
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
    document.body = Body::Flow { blocks };
    let last = items.last().map_or(0, |i| i.section);
    office_word::set_section(&mut document, turns, &geometries[last].section());

    let compiler = Compiler::new().with_layer(Words);
    if lists.is_empty() {
        return compiler.write(&document, Kind::Word);
    }
    let numbering = list_numbering(&mut document, lists);
    compiler.with_layer(OcrNumbering(numbering)).write(&document, Kind::Word)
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
    /// The column this sits in: its left and right edges.
    column: (f64, f64),
    page_break: bool,
    /// Which of the document's page sizes it's on.
    section: usize,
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
    let mut lines = lines(pieces);
    let free_rules: Vec<Rule> = page.rules.iter().enumerate().filter(|(i, _)| !used_rules[*i]).map(|(_, r)| *r).collect();
    let mut inferred = find_tables(&mut lines, &page.table_hints, &free_rules, &page.boxes, &mut used_boxes, text_width);
    tables.append(&mut inferred);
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
        look::dress(table, ys, strokes, page.painted());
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
        let places: Vec<grid::Place> = own.iter().map(|o| o.1).collect();
        let Some(mut built) = grid::build(own.iter().map(|o| words[o.0].clone()).collect(), &places) else { continue };
        let mut table = built.remove(0);
        look::dress(&mut table, None, strokes, page.painted());
        let mut taken: Vec<(usize, usize)> = own.iter().map(|o| from[o.0]).collect();
        taken.extend(typed.iter().filter(|t| overlap_x(t.1.b, table.bbox) > 0.0 && overlap_y(t.1.b, table.bbox) >= 0.0).map(|t| t.0));
        out.push((table, taken));
    }
    out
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
fn page_items(page: &Page, pictures: &[PictureIn], body: f64, geometry: &Geometry, net: Option<&net::Net>) -> Vec<Item> {
    let area = (geometry.left, page.width - geometry.right);
    let text_width = (page.width - geometry.left - geometry.right).max(144.0);
    let strokes = look::strokes(&page.rules, &page.boxes, &page.paint);
    let Read { tables, mut lines, rotated, used_rules, used_boxes } = best_tables(net, page, &strokes, text_width);
    let picture_boxes: Vec<BBox> =
        page.pictures.iter().map(|&i| BBox { x: pictures[i].x, y: pictures[i].y, w: pictures[i].w, h: pictures[i].h }).collect();
    rejoin_prose(&mut lines);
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

    let rtl = {
        let rtl: usize = page.pieces.iter().filter(|p| p.rtl).map(Piece::chars).sum();
        rtl * 2 > page.pieces.iter().map(Piece::chars).sum::<usize>()
    };
    let ordered = reading_order(positioned, rtl, body * 0.9, 0);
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
        let item = Item { b, kind, space_before: space_before.max(0.0), column, page_break: false, section: 0 };
        // A paragraph that runs on from the foot of one column to the top of the next.
        if let Some(prev) = items.last_mut() {
            if b.y < prev.b.bottom() - 1.0 && column.0 >= prev.column.1 - 1.0 && continues_across_pages(prev, &item, body) {
                if let (ItemKind::Para(a), ItemKind::Para(more)) = (&mut prev.kind, item.kind) {
                    a.extend(more);
                }
                continue;
            }
        }
        items.push(item);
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
fn lines(mut pieces: Vec<Piece>) -> Vec<Vec<Piece>> {
    pieces.sort_by(|a, b| a.baseline.total_cmp(&b.baseline).then(a.b.x.total_cmp(&b.b.x)));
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
    lines.into_iter().map(join_line).collect()
}

fn join_line(mut line: Vec<Piece>) -> Vec<Piece> {
    let rtl = {
        let rtl: usize = line.iter().filter(|p| p.rtl).map(Piece::chars).sum();
        rtl * 2 > line.iter().map(Piece::chars).sum::<usize>()
    };
    if rtl {
        line.sort_by(|a, b| b.b.right().total_cmp(&a.b.right()));
    } else {
        line.sort_by(|a, b| a.b.x.total_cmp(&b.b.x));
    }
    let count = line.len();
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
            let marker = only && prev.text_at.is_none() && is_marker(&prev.text()) && gap < s * 8.0;
            // A heading's number, set a space apart from its title: `2.1   Methods`.
            let number = only && count == 2 && is_section_number(&prev.text()) && gap < s * 4.0 && piece.size >= prev.size * 0.9;
            // Wider gaps separate table cells and columns; `rejoin_prose` closes those that aren't.
            if number {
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
fn rejoin_prose(lines: &mut [Vec<Piece>]) {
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
        let count = pieces.len();
        if rtl {
            pieces.reverse();
        }
        let mut out: Vec<Piece> = Vec::new();
        for piece in pieces {
            if let Some(prev) = out.last_mut() {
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
            let text = lines(inside_p.iter().map(|&(_, idx)| pieces[idx].clone()).collect());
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
                let cell_lines = lines(std::mem::take(&mut cell.pieces));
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
        let ok = columns.len() >= 2 && !prose && (row_count >= 3 || (row_count >= 2 && (columns.len() >= 3 || ruled_h || ruled_v)));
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
fn group_rotated_paragraphs(mut pieces: Vec<Piece>, area: (f64, f64)) -> Vec<Vec<Piece>> {
    if pieces.is_empty() {
        return Vec::new();
    }
    for p in &mut pieces {
        p.col = area;
    }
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
            child_items.push(Item { b: ib, kind, space_before: space_before.max(0.0), column: inner_col, page_break: false, section: 0 });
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
    if gap <= last.size * 0.5 || q.b.y < last.b.y {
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
    let right_aligned = !q.rtl && (last.b.right() - q.b.right()).abs() <= s * 0.8 && (last.b.x - q.b.x).abs() > s;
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

/// Ends a section, whose page size and margins these are.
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
    let mut paragraph = break_paragraph();
    let pr = Element::new(ns::W, "pPr").with_child(Element::new(ns::W, "sectPr").with_child(size).with_child(margins));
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

fn push_spans(content: &mut Vec<Inline>, line: &Piece, heading: bool) {
    for span in &line.spans {
        let run = Run {
            text: span.text.clone(),
            props: run_props(span, line, heading),
            link: span.link.clone().map(|url| Box::new(Link { url: Some(url), ..Default::default() })),
            ..Default::default()
        };
        if let Some(Inline::Text(prev)) = content.last_mut() {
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
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            join_lines(&mut content, line, words);
        }
        push_spans(&mut content, line, heading);
    }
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
        content.retain(|i| !matches!(i, Inline::Text(r) if r.text.is_empty()));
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
    let tabs: Vec<(f64, bool)> = lines.iter().flat_map(|l| &l.tabs).map(|&(at, right)| (at - item.column.0, right)).collect();
    if page_break || !tabs.is_empty() {
        paragraph.origin = paragraph_origin(page_break, &tabs);
    }
    if rtl {
        paragraph.props.rtl = Some(true);
    }
    if let Some(level) = heading_level {
        paragraph.props.style = Some(format!("Heading{level}"));
    }
    let (spacing, extra) = line_spacing(lines, size);
    paragraph.props.line_spacing = spacing;
    paragraph.props.space_before = Some(Emu::from_points((item.space_before - extra).clamp(0.0, 400.0).round()));
    paragraph.props.space_after = Some(Emu(0));

    let (left, right) = item.column;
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

    if matches!(align, None | Some(Align::Justify)) || (rtl && align == Some(Align::Right)) {
        let edge = |p: &Piece| if rtl { right - p.b.right() } else { p.b.x - left };
        let body_start = if lines.len() >= 2 { lines[1..].iter().map(edge).fold(f64::MAX, f64::min) } else { edge(first) };
        let first_start = edge(first);
        let pt = |v: f64| Emu::from_points(v.round());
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
    (paragraph, marker)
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
        words.extend(piece.text().split_whitespace().map(word_key).filter(|w| !w.is_empty()));
    }
    words
}

/// Joins a paragraph's next line onto what came before: a space, or nothing where a word was
/// hyphenated across the break or the script doesn't use spaces.
fn join_lines(content: &mut [Inline], next: &Piece, words: &Vocabulary) {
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
        joined.push_str(next_text.split_whitespace().next().unwrap_or(""));
        words.contains(&word_key(&joined))
    } else {
        last == '\u{AD}'
    };
    let Some(Inline::Text(run)) = content.iter_mut().rev().find(|i| matches!(i, Inline::Text(r) if !r.text.is_empty())) else { return };
    if remove {
        run.text.pop();
    } else if !hyphen && !(is_cjk(last) && next_first.is_some_and(is_cjk)) {
        run.text.push(' ');
    }
}

fn cell_paragraph(pieces: &[Piece], align: Option<Align>, words: &Vocabulary) -> Paragraph {
    let mut content = Vec::new();
    for (i, piece) in pieces.iter().enumerate() {
        if i > 0 {
            join_lines(&mut content, piece, words);
        }
        push_spans(&mut content, piece, false);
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
                Some(false) => join_lines(&mut content, piece, words),
                None => {}
            }
            push_spans(&mut content, piece, false);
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
        office_word::paragraphs(doc).into_iter().map(Paragraph::plain_text).collect()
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
        let all = texts(&doc);
        assert_eq!(all.len(), 2);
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
        assert_eq!(texts(&doc), ["This sentence runs to the end of the page and carries on here.", "A new page."]);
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
        let all = texts(&split);
        assert!(all[0].starts_with("The design was re-sign of"), "{all:?}");
        assert!(all.iter().any(|t| t == "A bold reworking of it."), "{all:?}");
        assert!(all.iter().any(|t| t == "Then a bold reworking of the plan."), "{all:?}");
        assert_eq!(texts(&doc)[0], "This paragraph about the well-known state-of-the-art methods and their reconstruction goes on.");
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
        let bytes = pdf_document_to_docx_by_model(&input, &[], model).unwrap();
        let doc = Compiler::new().with_layer(Words).read(&bytes, Some("out.docx")).unwrap();
        let found = tables(&doc);
        assert_eq!(found.len(), 1);
        let read: Vec<Vec<String>> = found[0].rows.iter().map(|r| r.cells.iter().map(Cell::plain_text).collect()).collect();
        assert_eq!(read, rows);
        // Weights that aren't the network's are as good as none.
        for bad in [&b""[..], b"WTN1", &model[..5000]] {
            assert!(pdf_document_to_docx_by_model(&input, &[], bad).is_ok());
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
        let Body::Flow { blocks } = &doc.body else { panic!() };
        let Block::Table(t) = &blocks[0] else { panic!() };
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
            let all = texts(&convert(vec![page(vec![line(first, "Total"), line(second, "revenue")])]));
            assert!(all.contains(&"Total revenue".to_string()), "{angle}: {all:?}");
        }
    }

    #[test]
    fn standalone_rotated_text_is_preserved_without_scrambling_prose() {
        let mut stamp = text(540.0, 220.0, 12.0, "INTERNAL COPY");
        stamp["angle"] = json!(270.0);
        let doc = convert(vec![page(vec![text(72.0, 100.0, 400.0, "Regular upright paragraph on the page."), stamp])]);
        let all = texts(&doc);
        assert!(all.contains(&"Regular upright paragraph on the page.".to_string()), "{all:?}");
        assert!(all.contains(&"INTERNAL COPY".to_string()), "{all:?}");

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
}
