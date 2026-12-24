//! The conversion worker's document conversions: Markdown and text to Word, Excel to CSV and back,
//! and any document to clean Markdown for Copy as Markdown.

use std::collections::HashMap;
use std::sync::Arc;

use office_core::convert::into_kind;
use office_core::drawing::{Color, Rgb};
use office_core::markdown::{escape_pipe_cell, normalize_markdown, sheets_to_markdown};
use office_core::model::{
    Block, Body, BreakKind, Cell, Document, Frame, FrameContent, Image, Inline, Kind, LineSpacing, Link, Origin, ParaProps, Paragraph, Row,
    Run, RunProps, Slide, Strike, Table, Value,
};
use office_core::units::{Emu, FontSize, Percent};
use office_core::xml::{ns, Element};
use office_core::Compiler;
use office_sheets::Sheets;
use office_slides::Decks;
use office_word::stories::NoteKind;
use office_word::view::math;
use office_word::{ListKind, Words};
use wasm_bindgen::prelude::*;

use office_wasm::{byte_array, err, shared_bytes};

/// Converts Markdown or text (`md`, `txt`) to `docx`, a workbook (`xlsx`, `xlsm`, `xltx`, `xltm`) to `csv`, or a
/// `csv` or `tsv` file to `xlsx`. Other conversions are refused.
#[wasm_bindgen(js_name = convertDocument)]
pub fn convert_document(bytes: &js_sys::Uint8Array, name: &str, target: &str) -> Result<js_sys::Uint8Array, JsError> {
    let out = convert_inner_arc(shared_bytes(bytes), name, target).map_err(err)?;
    Ok(byte_array(&out))
}

/// Exports a document (`docx`, `pptx`, `ppt`, `xlsx`, `xlsm`, `csv`, `tsv`, `md`, `txt`) as clean
/// Markdown suitable for feeding to LLMs.
#[wasm_bindgen(js_name = toMarkdown)]
pub fn to_markdown(bytes: &js_sys::Uint8Array, name: &str) -> Result<String, JsError> {
    to_markdown_inner_arc(shared_bytes(bytes), name).map_err(err)
}

fn compiler() -> Compiler {
    Compiler::new().with_layer(Words).with_layer(Decks).with_layer(Sheets)
}

fn ext_lower(name: &str) -> String {
    name.rsplit('.').next().unwrap_or("").to_ascii_lowercase()
}

fn open_document_arc(bytes: Arc<[u8]>, name: &str) -> office_core::Result<Document> {
    let ext = ext_lower(name);
    if matches!(ext.as_str(), "md" | "markdown") {
        let text = String::from_utf8_lossy(&bytes);
        return Ok(markdown_to_word(&text));
    }
    if ext == "txt" {
        let text = String::from_utf8_lossy(&bytes);
        return Ok(plain_text_to_word(&text));
    }
    let comp = compiler();
    let mut doc = comp.read_arc(bytes, Some(name))?;
    if doc.kind == Kind::Sheets {
        recalculate_missing_formulas(&mut doc);
    }
    Ok(doc)
}

fn cell_has_formula(c: &office_core::model::SheetCell) -> bool {
    c.formula.is_some() || c.origin.get().is_some_and(|el| el.child(ns::X, "f").is_some())
}

fn recalculate_missing_formulas(doc: &mut Document) {
    let Body::Workbook { sheets } = &doc.body else { return };
    if !sheets.iter().any(|s| s.rows.iter().any(|r| r.cells.iter().any(|c| cell_has_formula(c) && matches!(c.value, Value::Empty)))) {
        return;
    }
    let saved: Vec<Vec<_>> = sheets
        .iter()
        .map(|sheet| {
            sheet
                .rows
                .iter()
                .flat_map(|row| {
                    row.cells
                        .iter()
                        .filter(|c| cell_has_formula(c) && !matches!(c.value, Value::Empty))
                        .map(move |c| (row.index, c.col, c.value.clone()))
                })
                .collect()
        })
        .collect();
    office_sheets::recalculate(doc, None);
    let Body::Workbook { sheets } = &mut doc.body else { return };
    for (sheet, values) in sheets.iter_mut().zip(saved) {
        restore_cached_values(sheet, values);
    }
}

fn restore_cached_values(sheet: &mut office_core::model::Sheet, values: Vec<(u32, u32, Value)>) {
    if values.is_empty() {
        return;
    }
    // Recalculation can insert cells but preserves their order. Walk the saved addresses and
    // the sheet together. For malformed input keep the first matching row and cell as before.
    let ordered =
        sheet.rows.is_sorted_by(|a, b| a.index < b.index) && sheet.rows.iter().all(|r| r.cells.is_sorted_by(|a, b| a.col < b.col));
    let (mut row, mut cell) = (0, 0);
    for (index, col, value) in values {
        let target = if ordered {
            while sheet.rows.get(row).is_some_and(|r| r.index < index) {
                row += 1;
                cell = 0;
            }
            let Some(r) = sheet.rows.get_mut(row).filter(|r| r.index == index) else { continue };
            while r.cells.get(cell).is_some_and(|c| c.col < col) {
                cell += 1;
            }
            r.cells.get_mut(cell).filter(|c| c.col == col)
        } else {
            sheet.rows.iter_mut().find(|r| r.index == index).and_then(|r| r.cells.iter_mut().find(|c| c.col == col))
        };
        if let Some(c) = target {
            if matches!(c.value, Value::Error(_) | Value::Empty) {
                c.value = value;
            }
        }
    }
}

pub fn convert_inner(bytes: &[u8], name: &str, target: &str) -> office_core::Result<Vec<u8>> {
    convert_inner_arc(Arc::from(bytes), name, target)
}

fn convert_inner_arc(bytes: Arc<[u8]>, name: &str, target: &str) -> office_core::Result<Vec<u8>> {
    let ext = ext_lower(name);
    let kind = match (ext.as_str(), target) {
        ("md" | "markdown" | "txt", "docx") => Kind::Word,
        ("xlsx" | "xlsm" | "xltx" | "xltm", "csv") => Kind::Csv,
        ("csv" | "tsv", "xlsx") => Kind::Sheets,
        _ => return Err(office_core::Error::Invalid(format!("Writan doesn't convert .{ext} files to {target}"))),
    };
    let doc = open_document_arc(bytes, name)?;
    if kind == Kind::Csv {
        // Dates as the dates they show, as the editor saves them.
        return office_sheets::write_csv(&doc);
    }
    // A CSV file's sheet takes a name Excel allows.
    let doc = if doc.kind == kind { doc } else { into_kind(doc, kind)? };
    compiler().write(&doc, kind)
}

/// A Markdown or text note (`name` says which) as a Word document, with the pictures it shows.
pub fn notes_to_docx_inner(bytes: &[u8], name: &str, pictures: &[MarkdownPicture]) -> office_core::Result<Vec<u8>> {
    let text = String::from_utf8_lossy(bytes);
    let doc = match ext_lower(name).as_str() {
        "md" | "markdown" => markdown_to_word_with(&text, pictures),
        _ => plain_text_to_word(&text),
    };
    compiler().write(&doc, Kind::Word)
}

/// [`notes_to_docx_inner`] for the conversion worker: `json` lists the pictures
/// ([`MarkdownPicture`]), their bytes in `media` at the offsets it gives.
#[wasm_bindgen(js_name = notesToDocx)]
pub fn notes_to_docx(
    bytes: &js_sys::Uint8Array,
    name: &str,
    json: &str,
    media: &js_sys::Uint8Array,
) -> Result<js_sys::Uint8Array, JsError> {
    let mut pictures: Vec<MarkdownPicture> = serde_json::from_str(json).map_err(err)?;
    let len = media.length() as usize;
    for pic in &mut pictures {
        if pic.offset.checked_add(pic.length).is_some_and(|end| end <= len) {
            pic.bytes = shared_bytes(&media.subarray(pic.offset as u32, (pic.offset + pic.length) as u32));
        }
    }
    let out = notes_to_docx_inner(&bytes.to_vec(), name, &pictures).map_err(err)?;
    Ok(byte_array(&out))
}

pub fn to_markdown_inner(bytes: &[u8], name: &str) -> office_core::Result<String> {
    to_markdown_inner_arc(Arc::from(bytes), name)
}

fn to_markdown_inner_arc(bytes: Arc<[u8]>, name: &str) -> office_core::Result<String> {
    let ext = ext_lower(name);
    if matches!(ext.as_str(), "md" | "markdown") {
        return Ok(normalize_markdown(&String::from_utf8_lossy(&bytes)));
    }
    if ext == "txt" {
        return Ok(normalize_markdown(&String::from_utf8_lossy(&bytes)));
    }
    let doc = open_document_arc(bytes, name)?;
    document_to_markdown(&doc)
}

/// Converts any parsed Office [`Document`] to clean, LLM-friendly Markdown.
pub fn document_to_markdown(doc: &Document) -> office_core::Result<String> {
    let raw = match &doc.body {
        Body::Flow { blocks } => word_to_markdown(doc, blocks),
        Body::Slides { slides, .. } => slides_to_markdown(doc, slides),
        Body::Workbook { sheets } => return sheets_to_markdown(sheets),
    };
    Ok(normalize_markdown(&raw))
}

// ── Word → Markdown

fn word_to_markdown(doc: &Document, blocks: &[Block]) -> String {
    let mut out = String::new();
    let mut list_counters: HashMap<(String, u8), usize> = HashMap::new();
    let mut prev_was_list = false;
    let mut in_code_block = false;
    let mut referenced_footnotes: Vec<String> = Vec::new();
    let mut referenced_endnotes: Vec<String> = Vec::new();

    for block in blocks {
        match block {
            Block::Paragraph(p) => {
                let heading = heading_level(doc, p);
                let list = if heading.is_none() { office_word::list_of(doc, p) } else { None };
                let is_code = heading.is_none() && list.is_none() && is_code_paragraph(doc, p);

                if is_code {
                    if prev_was_list {
                        out.push('\n');
                        prev_was_list = false;
                    }
                    if !in_code_block {
                        if !out.is_empty() && !out.ends_with("\n\n") {
                            out.push('\n');
                        }
                        out.push_str("```\n");
                        in_code_block = true;
                    }
                    let line = visible_paragraph_text(doc, p).replace('\u{c}', "");
                    out.push_str(line.trim_end());
                    out.push('\n');
                    continue;
                }

                if in_code_block {
                    out.push_str("```\n\n");
                    in_code_block = false;
                }

                let (text, has_page_break) =
                    render_paragraph_inlines(doc, p, heading.is_some(), false, &mut referenced_footnotes, &mut referenced_endnotes);
                let trimmed = text.trim();

                if trimmed.is_empty() {
                    if has_page_break && !out.is_empty() {
                        if prev_was_list {
                            out.push('\n');
                            prev_was_list = false;
                        }
                        out.push_str("---\n\n");
                    }
                    continue;
                }

                if let Some(level) = heading {
                    if prev_was_list {
                        out.push('\n');
                        prev_was_list = false;
                    }
                    let hashes = "#".repeat(level.clamp(1, 6) as usize);
                    out.push_str(&hashes);
                    out.push(' ');
                    out.push_str(trimmed);
                    out.push_str("\n\n");
                } else if let Some((num_id, level)) = list {
                    let ordered = is_ordered_list(doc, &num_id, level);
                    let indent = "  ".repeat(level.min(6) as usize);
                    let marker = if ordered {
                        let n = {
                            let counter = list_counters.entry((num_id.clone(), level)).or_insert(0);
                            *counter += 1;
                            *counter
                        };
                        // Reset deeper levels of the same list.
                        list_counters.retain(|(id, l), _| id != &num_id || *l <= level);
                        format!("{n}. ")
                    } else {
                        "- ".to_string()
                    };
                    out.push_str(&indent);
                    out.push_str(&marker);
                    out.push_str(&trimmed.replace('\n', &format!("\n{}  ", indent)));
                    out.push('\n');
                    prev_was_list = true;
                } else if is_quote_paragraph(doc, p) {
                    if prev_was_list {
                        out.push('\n');
                        prev_was_list = false;
                    }
                    for line in trimmed.lines() {
                        out.push_str("> ");
                        out.push_str(line.trim_end());
                        out.push('\n');
                    }
                    out.push('\n');
                } else {
                    if prev_was_list {
                        out.push('\n');
                        prev_was_list = false;
                    }
                    out.push_str(trimmed);
                    out.push_str("\n\n");
                }

                if has_page_break {
                    if prev_was_list {
                        out.push('\n');
                        prev_was_list = false;
                    }
                    out.push_str("---\n\n");
                }
            }
            Block::Table(table) => {
                if in_code_block {
                    out.push_str("```\n\n");
                    in_code_block = false;
                }
                if prev_was_list {
                    out.push('\n');
                    prev_was_list = false;
                }
                let md = table_to_markdown(Some(doc), table);
                if !md.is_empty() {
                    out.push_str(&md);
                    out.push_str("\n\n");
                }
            }
            Block::Raw { xml, .. } => {
                if in_code_block {
                    out.push_str("```\n\n");
                    in_code_block = false;
                }
                if let Some(extra) = raw_block_markdown(xml, &mut referenced_footnotes, &mut referenced_endnotes) {
                    let trimmed = extra.trim();
                    if !trimmed.is_empty() {
                        if prev_was_list {
                            out.push('\n');
                            prev_was_list = false;
                        }
                        out.push_str(trimmed);
                        out.push_str("\n\n");
                    }
                }
            }
        }
    }

    if in_code_block {
        out.push_str("```\n");
    }

    // Append any referenced footnotes / endnotes cleanly at the bottom.
    if let Some(w) = office_word::word(doc) {
        let mut notes_out = Vec::new();
        for id in &referenced_footnotes {
            if let Some(note) = w.notes.iter().find(|n| n.kind == NoteKind::Footnote && &n.id == id) {
                let body = note_blocks_text(doc, &note.blocks);
                if !body.is_empty() {
                    notes_out.push(format!("[^{id}]: {body}"));
                }
            }
        }
        for id in &referenced_endnotes {
            if let Some(note) = w.notes.iter().find(|n| n.kind == NoteKind::Endnote && &n.id == id) {
                let body = note_blocks_text(doc, &note.blocks);
                if !body.is_empty() {
                    notes_out.push(format!("[^e{id}]: {body}"));
                }
            }
        }
        if !notes_out.is_empty() {
            out.push('\n');
            out.push_str(&notes_out.join("\n"));
            out.push('\n');
        }
    }

    out
}

fn note_blocks_text(doc: &Document, blocks: &[Block]) -> String {
    let mut dummy_fn = Vec::new();
    let mut dummy_en = Vec::new();
    let mut parts = Vec::new();
    for b in blocks {
        if let Block::Paragraph(p) = b {
            let (t, _) = render_paragraph_inlines(doc, p, false, true, &mut dummy_fn, &mut dummy_en);
            let t = t.trim();
            if !t.is_empty() {
                parts.push(t.to_string());
            }
        }
    }
    parts.join(" ")
}

fn heading_level(doc: &Document, p: &Paragraph) -> Option<u8> {
    if let Some(style_id) = p.props.style.as_deref() {
        if let Some(lvl) = style_name_to_heading(style_id) {
            return Some(lvl);
        }
        if let Some(w) = office_word::word(doc) {
            for s in w.styles.chain(style_id) {
                if let Some(lvl) = style_name_to_heading(&s.id).or_else(|| style_name_to_heading(&s.name)) {
                    return Some(lvl);
                }
            }
        }
    }
    // Fall back to explicit w:outlineLvl (0-based, 0..=5 -> H1..H6).
    let lvl = p
        .origin
        .get()
        .and_then(|o| o.path(ns::W, &["pPr", "outlineLvl"]))
        .and_then(office_core::formats::docx::val)
        .and_then(|v| v.parse::<u8>().ok());
    lvl.filter(|&l| l < 6).map(|l| l + 1)
}

fn style_name_to_heading(name: &str) -> Option<u8> {
    let lower = name.trim().to_ascii_lowercase();
    match lower.as_str() {
        "title" => Some(1),
        "subtitle" => Some(2),
        "heading1" | "heading 1" => Some(1),
        "heading2" | "heading 2" => Some(2),
        "heading3" | "heading 3" => Some(3),
        "heading4" | "heading 4" => Some(4),
        "heading5" | "heading 5" => Some(5),
        "heading6" | "heading 6" => Some(6),
        _ => None,
    }
}

fn is_ordered_list(doc: &Document, num_id: &str, level: u8) -> bool {
    let Some(w) = office_word::word(doc) else { return false };
    let Some(levels) = w.numbering.levels(num_id) else { return false };
    let Some(lvl) = levels.get(level as usize) else { return false };
    !matches!(lvl.format.as_str(), "bullet" | "none" | "")
}

fn is_quote_paragraph(doc: &Document, p: &Paragraph) -> bool {
    let check = |s: &str| {
        let l = s.to_ascii_lowercase();
        l == "quote" || l == "intensequote" || l == "intense quote" || l == "blocktext" || l == "block text"
    };
    let Some(style_id) = p.props.style.as_deref() else { return false };
    if check(style_id) {
        return true;
    }
    office_word::word(doc).is_some_and(|w| w.styles.chain(style_id).iter().any(|s| check(&s.id) || check(&s.name)))
}

fn is_monospace_font(font: Option<&str>) -> bool {
    let Some(f) = font else { return false };
    let l = f.to_ascii_lowercase();
    l.contains("mono")
        || l.contains("courier")
        || l.contains("consolas")
        || l.contains("menlo")
        || l.contains("fira code")
        || l.contains("source code")
        || l.contains("inconsolata")
        || l.contains("lucida console")
}

fn visible_paragraph_text(doc: &Document, p: &Paragraph) -> String {
    let mut out = String::new();
    for inline in &p.content {
        match inline {
            Inline::Text(r) => {
                if office_word::resolved_word_run(doc, p, r).toggles.vanish == Some(true) {
                    continue;
                }
                out.push_str(&r.text);
            }
            Inline::Break { .. } | Inline::Image(_) | Inline::Raw { .. } => {}
        }
    }
    out
}

fn is_code_paragraph(doc: &Document, p: &Paragraph) -> bool {
    if let Some(style_id) = p.props.style.as_deref() {
        let l = style_id.to_ascii_lowercase();
        if l == "code" || l == "codeblock" || l == "htmlpreformatted" || l == "sourcetext" {
            return true;
        }
    }
    let mut has_text = false;
    for r in p.runs() {
        if r.text.trim().is_empty() {
            continue;
        }
        has_text = true;
        let resolved = office_word::resolved_word_run(doc, p, r);
        if !is_monospace_font(resolved.props.font.as_deref()) {
            return false;
        }
    }
    has_text
}

#[derive(Clone, PartialEq, Eq)]
struct InlineFmt {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
    link: Option<String>,
}

fn render_paragraph_inlines(
    doc: &Document,
    p: &Paragraph,
    in_heading: bool,
    in_table: bool,
    footnotes: &mut Vec<String>,
    endnotes: &mut Vec<String>,
) -> (String, bool) {
    let mut out = String::new();
    let mut has_page_break = false;

    // Coalesce adjacent text runs with identical Markdown formatting.
    let mut cur_fmt: Option<InlineFmt> = None;
    let mut cur_buf = String::new();

    let flush = |out: &mut String, cur_fmt: &mut Option<InlineFmt>, cur_buf: &mut String| {
        if cur_buf.is_empty() {
            *cur_fmt = None;
            return;
        }
        if let Some(fmt) = cur_fmt.take() {
            out.push_str(&format_inline_span(cur_buf, &fmt));
        } else {
            out.push_str(cur_buf);
        }
        cur_buf.clear();
    };

    for inline in &p.content {
        match inline {
            Inline::Text(r) => {
                let resolved = office_word::resolved_word_run(doc, p, r);
                if resolved.toggles.vanish == Some(true) {
                    continue;
                }
                let bold = !in_heading && resolved.props.bold == Some(true);
                let italic = resolved.props.italic == Some(true);
                let strike = matches!(resolved.props.strike, Some(Strike::Single | Strike::Double))
                    || resolved.toggles.strike == Some(true)
                    || resolved.toggles.double_strike == Some(true);
                let code = is_monospace_font(resolved.props.font.as_deref());
                let link = r.link.as_ref().and_then(|l| l.url.clone()).filter(|u| !u.is_empty());
                let fmt = InlineFmt { bold, italic, strike, code, link };

                let text = if in_table { r.text.replace('\n', "<br>").replace('\t', " ") } else { r.text.replace('\t', " ") };

                if cur_fmt.as_ref() == Some(&fmt) {
                    cur_buf.push_str(&text);
                } else {
                    flush(&mut out, &mut cur_fmt, &mut cur_buf);
                    cur_fmt = Some(fmt);
                    cur_buf.push_str(&text);
                }
            }
            Inline::Break { kind: BreakKind::Page, .. } => {
                flush(&mut out, &mut cur_fmt, &mut cur_buf);
                has_page_break = true;
            }
            Inline::Break { kind: BreakKind::Column, .. } => {
                flush(&mut out, &mut cur_fmt, &mut cur_buf);
                out.push(if in_table { ' ' } else { '\n' });
            }
            Inline::Image(img) => {
                if let Some(desc) = img.description.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    flush(&mut out, &mut cur_fmt, &mut cur_buf);
                    if let Some(math_md) = latex_tag_markdown(desc) {
                        out.push_str(&math_md);
                    } else {
                        out.push_str(&format!("![{}]()", desc.replace(['[', ']'], "")));
                    }
                }
            }
            Inline::Raw { xml } => {
                if let Some(extra) = raw_inline_markdown(xml, footnotes, endnotes) {
                    flush(&mut out, &mut cur_fmt, &mut cur_buf);
                    out.push_str(&extra);
                }
            }
        }
    }
    flush(&mut out, &mut cur_fmt, &mut cur_buf);
    (out, has_page_break)
}

fn latex_tag_markdown(desc: &str) -> Option<String> {
    let raw = desc.strip_prefix("writan:latex:")?.trim();
    let val: serde_json::Value = serde_json::from_str(raw).ok()?;
    let latex = val.get("latex")?.as_str()?.trim();
    if latex.is_empty() {
        return None;
    }
    let display = val.get("display").and_then(serde_json::Value::as_bool).unwrap_or(false);
    Some(if display { format!("$${latex}$$") } else { format!("${latex}$") })
}

fn latex_tag_matches_omml(tag: &str, el: &Element) -> bool {
    let Some(raw) = tag.strip_prefix("writan:latex:") else {
        return true;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw.trim()) else {
        return true;
    };
    match val.get("f").and_then(serde_json::Value::as_str) {
        Some(expected_fp) => office_core::xml::omml_text_fingerprint(el) == expected_fp,
        None => true,
    }
}

fn slide_body_matches_latex_tag(tag: &str, body: &office_core::model::TextBody) -> bool {
    let Some(raw) = tag.strip_prefix("writan:latex:") else {
        return true;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw.trim()) else {
        return true;
    };
    let Some(expected_fp) = val.get("f").and_then(serde_json::Value::as_str) else {
        return true;
    };
    let mut live_fp = String::new();
    for p in &body.paragraphs {
        for inline in &p.content {
            if let Inline::Raw { xml } = inline {
                live_fp.push_str(&office_core::xml::omml_text_fingerprint(xml));
            }
        }
    }
    live_fp == expected_fp
}

fn raw_block_markdown(el: &Element, footnotes: &mut Vec<String>, endnotes: &mut Vec<String>) -> Option<String> {
    if el.is(ns::W, "del") || el.is(ns::W, "moveFrom") {
        return None;
    }
    if el.is(ns::W, "sdt") {
        if let Some(content) = el.child(ns::W, "sdtContent") {
            let mut paras = Vec::new();
            for c in content.elements() {
                if let Some(s) = raw_block_markdown(c, footnotes, endnotes) {
                    let t = s.trim();
                    if !t.is_empty() {
                        paras.push(t.to_string());
                    }
                }
            }
            return (!paras.is_empty()).then(|| paras.join("\n\n"));
        }
        return None;
    }
    if el.is(ns::W, "p") {
        let mut line = String::new();
        for c in el.elements() {
            if let Some(s) = raw_inline_markdown(c, footnotes, endnotes) {
                line.push_str(&s);
            }
        }
        return (!line.trim().is_empty()).then_some(line);
    }
    raw_inline_markdown(el, footnotes, endnotes)
}

fn raw_run_is_vanished(run_el: &Element) -> bool {
    run_el
        .child(ns::W, "rPr")
        .and_then(|rpr| rpr.child(ns::W, "vanish"))
        .is_some_and(|v| !matches!(v.attr_ns(ns::W, "val"), Some("0" | "false" | "off")))
}

fn raw_inline_markdown(el: &Element, footnotes: &mut Vec<String>, endnotes: &mut Vec<String>) -> Option<String> {
    if el.is(ns::W, "del") || el.is(ns::W, "moveFrom") {
        return None;
    }
    if el.is(ns::W, "sdt") {
        if let Some(tag) = el.child(ns::W, "sdtPr").and_then(|pr| pr.child(ns::W, "tag")).and_then(|t| t.attr_ns(ns::W, "val")) {
            if latex_tag_matches_omml(tag, el) {
                if let Some(math_md) = latex_tag_markdown(tag) {
                    return Some(math_md);
                }
            }
        }
    }
    if math::is_math(el) {
        let eq = math::linear(el);
        let eq = eq.trim();
        if eq.is_empty() {
            return None;
        }
        return Some(if el.is(ns::M, "oMathPara") { format!("$${eq}$$") } else { format!("${eq}$") });
    }
    if let Some(r) = el.child(ns::W, "footnoteReference").or_else(|| el.is(ns::W, "footnoteReference").then_some(el)) {
        if let Some(id) = r.attr_ns(ns::W, "id") {
            if !footnotes.iter().any(|x| x == id) {
                footnotes.push(id.to_string());
            }
            return Some(format!("[^{id}]"));
        }
    }
    if let Some(r) = el.child(ns::W, "endnoteReference").or_else(|| el.is(ns::W, "endnoteReference").then_some(el)) {
        if let Some(id) = r.attr_ns(ns::W, "id") {
            if !endnotes.iter().any(|x| x == id) {
                endnotes.push(id.to_string());
            }
            return Some(format!("[^e{id}]"));
        }
    }
    if el.is(ns::W, "r") {
        if raw_run_is_vanished(el) {
            return None;
        }
        let mut text = String::new();
        for c in el.elements() {
            if c.is(ns::W, "t") {
                text.push_str(&c.text());
            } else if c.is(ns::W, "tab") {
                text.push(' ');
            } else if c.is(ns::W, "br") || c.is(ns::W, "cr") {
                text.push('\n');
            }
        }
        return (!text.is_empty()).then_some(text);
    }
    // Check inside content controls (w:sdt/w:sdtContent) for equations and visible text.
    if el.is(ns::W, "sdt") {
        if let Some(content) = el.child(ns::W, "sdtContent") {
            let mut out = String::new();
            for c in content.elements() {
                if let Some(s) = raw_inline_markdown(c, footnotes, endnotes) {
                    out.push_str(&s);
                }
            }
            return (!out.is_empty()).then_some(out);
        }
        return None;
    }
    if el.is(ns::W, "ins") || el.is(ns::W, "smartTag") || el.is(ns::W, "hyperlink") || el.is(ns::W, "moveTo") {
        let mut out = String::new();
        for c in el.elements() {
            if let Some(s) = raw_inline_markdown(c, footnotes, endnotes) {
                out.push_str(&s);
            }
        }
        return (!out.is_empty()).then_some(out);
    }
    None
}

fn format_inline_span(raw: &str, fmt: &InlineFmt) -> String {
    if raw.trim().is_empty() {
        return raw.to_string();
    }
    let lead_len = raw.len() - raw.trim_start().len();
    let trail_len = raw.len() - raw.trim_end().len();
    let lead = &raw[..lead_len];
    let trail = &raw[raw.len() - trail_len..];
    let core = &raw[lead_len..raw.len() - trail_len];

    let mut inner = if fmt.code {
        let ticks = if core.contains('`') { "``" } else { "`" };
        let pad = if core.starts_with('`') || core.ends_with('`') { " " } else { "" };
        format!("{ticks}{pad}{core}{pad}{ticks}")
    } else {
        let mut s = core.to_string();
        if fmt.strike {
            s = format!("~~{s}~~");
        }
        if fmt.bold && fmt.italic {
            s = format!("***{s}***");
        } else if fmt.bold {
            s = format!("**{s}**");
        } else if fmt.italic {
            s = format!("*{s}*");
        }
        s
    };

    if let Some(url) = &fmt.link {
        inner = format!("[{inner}]({url})");
    }

    format!("{lead}{inner}{trail}")
}

fn table_to_markdown(doc: Option<&Document>, table: &Table) -> String {
    if table.rows.is_empty() {
        return String::new();
    }
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut max_cols = 0usize;
    let mut dummy_fn = Vec::new();
    let mut dummy_en = Vec::new();

    for row in &table.rows {
        let mut cells = Vec::new();
        for cell in &row.cells {
            if cell.covered {
                cells.push(String::new());
                continue;
            }
            let text = if let Some(doc) = doc {
                cell.blocks
                    .iter()
                    .filter_map(|b| match b {
                        Block::Paragraph(p) => {
                            let (t, _) = render_paragraph_inlines(doc, p, false, true, &mut dummy_fn, &mut dummy_en);
                            let t = t.trim().to_string();
                            (!t.is_empty()).then_some(t)
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("<br>")
            } else {
                cell.plain_text().replace('\n', "<br>")
            };
            cells.push(escape_pipe_cell(&text));
        }
        max_cols = max_cols.max(cells.len());
        rows.push(cells);
    }

    if max_cols == 0 {
        return String::new();
    }
    for r in &mut rows {
        r.resize(max_cols, String::new());
    }

    let mut out = String::new();
    let write_row = |out: &mut String, cells: &[String]| {
        out.push('|');
        for c in cells {
            out.push(' ');
            out.push_str(c);
            out.push_str(" |");
        }
        out.push('\n');
    };

    write_row(&mut out, &rows[0]);
    out.push('|');
    for _ in 0..max_cols {
        out.push_str(" --- |");
    }
    out.push('\n');
    for r in rows.iter().skip(1) {
        write_row(&mut out, r);
    }
    out.trim_end().to_string()
}

// ── Slides → Markdown

fn slides_to_markdown(doc: &Document, slides: &[Slide]) -> String {
    let mut out = String::new();
    let mut visible_num = 0usize;
    for (idx, slide) in slides.iter().enumerate() {
        if slide.hidden {
            continue;
        }
        visible_num += 1;
        let ordered = slide_reading_order(&slide.frames);
        let title = ordered.iter().find_map(|f| {
            if matches!(f.placeholder.as_ref().and_then(|p| p.kind.as_deref()), Some("title" | "ctrTitle")) {
                if let FrameContent::Shape { text: Some(body), .. } = &f.content {
                    let t = body.paragraphs.iter().map(Paragraph::plain_text).collect::<Vec<_>>().join(" ");
                    let t = t.trim().to_string();
                    return (!t.is_empty()).then_some(t);
                }
            }
            None
        });
        if let Some(ref t) = title {
            out.push_str(&format!("## Slide {visible_num}: {t}\n\n"));
        } else {
            out.push_str(&format!("## Slide {visible_num}\n\n"));
        }

        let mut skipped_title = false;
        for f in ordered {
            if !skipped_title
                && title.is_some()
                && matches!(f.placeholder.as_ref().and_then(|p| p.kind.as_deref()), Some("title" | "ctrTitle"))
            {
                skipped_title = true;
                continue;
            }
            slide_frame_markdown(f, &mut out);
        }

        let notes = office_slides::notes(doc, idx);
        let note_text: Vec<String> = notes.iter().map(|p| p.plain_text().trim().to_string()).filter(|s| !s.is_empty()).collect();
        if !note_text.is_empty() {
            out.push_str("> **Notes:** ");
            out.push_str(&note_text.join(" "));
            out.push_str("\n\n");
        }
    }
    out
}

fn slide_reading_order(frames: &[Frame]) -> Vec<&Frame> {
    let mut v: Vec<&Frame> = frames.iter().filter(|f| !f.hidden).collect();
    v.sort_by_key(|f| f.shape.xfrm.as_ref().map(|x| (x.y, x.x)).unwrap_or_default());
    v
}

fn slide_frame_markdown(f: &Frame, out: &mut String) {
    if let Some(desc) = f.description.as_deref().map(str::trim) {
        let omml_matches = match &f.content {
            FrameContent::Shape { text: Some(body), .. } => slide_body_matches_latex_tag(desc, body),
            _ => true,
        };
        if omml_matches {
            if let Some(math_md) = latex_tag_markdown(desc) {
                out.push_str(&math_md);
                out.push_str("\n\n");
                return;
            }
        }
    }
    match &f.content {
        FrameContent::Shape { text: Some(body), .. } => {
            for p in &body.paragraphs {
                let text = slide_para_inline_markdown(p);
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Some(lvl) = p.props.level {
                    out.push_str(&"  ".repeat(lvl.min(6) as usize));
                    out.push_str("- ");
                    out.push_str(trimmed);
                    out.push('\n');
                } else {
                    out.push_str(trimmed);
                    out.push_str("\n\n");
                }
            }
            if !out.ends_with("\n\n") && !out.is_empty() {
                out.push('\n');
            }
        }
        FrameContent::Table { table } => {
            let md = table_to_markdown(None, table);
            if !md.is_empty() {
                out.push_str(&md);
                out.push_str("\n\n");
            }
        }
        FrameContent::Picture { image } => {
            if let Some(desc) = image.description.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                if let Some(math_md) = latex_tag_markdown(desc) {
                    out.push_str(&math_md);
                    out.push_str("\n\n");
                } else {
                    out.push_str(&format!("![{}]()\n\n", desc.replace(['[', ']'], "")));
                }
            }
        }
        FrameContent::Group { frames } => {
            for child in slide_reading_order(frames) {
                slide_frame_markdown(child, out);
            }
        }
        _ => {}
    }
}

fn slide_para_inline_markdown(p: &Paragraph) -> String {
    let mut out = String::new();
    for inline in &p.content {
        match inline {
            Inline::Text(r) => {
                let fmt = InlineFmt {
                    bold: r.props.bold == Some(true),
                    italic: r.props.italic == Some(true),
                    strike: matches!(r.props.strike, Some(Strike::Single | Strike::Double)),
                    code: is_monospace_font(r.props.font.as_deref()),
                    link: r.link.as_ref().and_then(|l| l.url.clone()).filter(|u| !u.is_empty()),
                };
                out.push_str(&format_inline_span(&r.text, &fmt));
            }
            Inline::Raw { xml } => {
                let math_el = if math::is_math(xml) {
                    Some(xml)
                } else {
                    xml.descendant(ns::M, "oMathPara").or_else(|| xml.descendant(ns::M, "oMath"))
                };
                if let Some(m) = math_el {
                    let eq = math::linear(m);
                    let eq = eq.trim();
                    if !eq.is_empty() {
                        if m.is(ns::M, "oMathPara") {
                            out.push_str(&format!("$${eq}$$"));
                        } else {
                            out.push_str(&format!("${eq}$"));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    out
}

// ── Markdown / Plain Text → Word

fn plain_text_to_word(text: &str) -> Document {
    let mut doc = Document::new(Kind::Word);
    let blocks: Vec<Block> = text.replace("\r\n", "\n").split('\n').map(|line| Block::Paragraph(Paragraph::text(line))).collect();
    doc.body = Body::Flow { blocks: if blocks.is_empty() { vec![Block::Paragraph(Paragraph::default())] } else { blocks } };
    doc
}

/// A picture a Markdown note shows, read by the app: `src` as the note writes it, the bytes as
/// PNG, JPEG or GIF, and its size in pixels.
#[derive(Clone, Debug, Default, serde::Deserialize)]
pub struct MarkdownPicture {
    pub src: String,
    #[serde(rename = "type")]
    pub content_type: String,
    pub width: u32,
    pub height: u32,
    /// Where its bytes are in the media buffer handed over with the list.
    #[serde(default)]
    pub offset: usize,
    #[serde(default)]
    pub length: usize,
    #[serde(skip)]
    pub bytes: Arc<[u8]>,
}

/// The width of an A4 page's text at Word's default margins: 6.27 in.
const TEXT_WIDTH: Emu = Emu(5_731_510);
/// One CSS pixel, as a picture is shown at 96 dpi.
const PIXEL: i64 = 9_525;

/// Converts Markdown text into a structured Word [`Document`] (headings, lists, code blocks,
/// tables, blockquotes, and inline bold/italic/code/strikethrough/links).
pub fn markdown_to_word(md: &str) -> Document {
    markdown_to_word_with(md, &[])
}

/// As [`markdown_to_word`], with the pictures the note shows. Front matter becomes a table of
/// its properties, as the note's Read view shows it; `---` a rule across the page; a code block a
/// shaded box; a task a checkbox.
pub fn markdown_to_word_with(md: &str, pictures: &[MarkdownPicture]) -> Document {
    let mut doc = Document::new(Kind::Word);
    let mut pics: HashMap<&str, Image> = HashMap::new();
    for pic in pictures {
        if pic.bytes.is_empty() || pic.width == 0 || pic.height == 0 || pics.contains_key(pic.src.as_str()) {
            continue;
        }
        let media = doc.add_media(&pic.content_type, pic.bytes.clone());
        let (mut w, mut h) = (pic.width as i64 * PIXEL, pic.height as i64 * PIXEL);
        if w > TEXT_WIDTH.0 {
            h = h * TEXT_WIDTH.0 / w;
            w = TEXT_WIDTH.0;
        }
        let name = format!("Picture {}", pics.len() + 1);
        pics.insert(
            &pic.src,
            Image { media, width: Emu(w), height: Emu(h.max(PIXEL)), name, description: None, origin: Origin::default() },
        );
    }
    let mut blocks: Vec<Block> = Vec::new();
    let mut list_items: Vec<(usize, ListKind, u8)> = Vec::new();

    let owned_lines: Vec<String> = md.replace("\r\n", "\n").replace('\r', "\n").lines().map(String::from).collect();
    let mut i = 0;

    // Front matter: YAML between `---` lines at the very top.
    if owned_lines.first().is_some_and(|l| l.trim_start_matches('\u{feff}').trim_end() == "---") {
        let end = owned_lines.iter().skip(1).position(|l| matches!(l.trim_end(), "---" | "..."));
        // Otherwise the first line is a rule, and what's under it the note.
        if let Some((end, rows)) = end.and_then(|end| Some((end, front_matter_rows(&owned_lines[1..=end])?))) {
            push_table(&mut blocks, properties_table(&rows));
            i = end + 2;
        }
    }

    while i < owned_lines.len() {
        let line = &owned_lines[i];
        let trimmed = line.trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Fenced code block.
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let fence = if trimmed.starts_with("```") { "```" } else { "~~~" };
            // Its lines have the fence's indent taken off, as a list item's code has. Only spaces
            // and tabs, which are a byte each.
            let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
            let mut code = Vec::new();
            i += 1;
            while i < owned_lines.len() && !owned_lines[i].trim().starts_with(fence) {
                let l = &owned_lines[i];
                let cut = l.len() - l.trim_start_matches([' ', '\t']).len();
                code.push(l[cut.min(indent)..].to_string());
                i += 1;
            }
            if i < owned_lines.len() {
                i += 1;
            }
            push_table(&mut blocks, code_box(&code));
            continue;
        }

        // ATX Heading (# .. ######).
        if let Some((lvl, rest)) = parse_heading_line(trimmed) {
            let mut p = parse_inline_markdown(rest, &pics);
            p.props.style = Some(format!("Heading{lvl}"));
            blocks.push(Block::Paragraph(p));
            i += 1;
            continue;
        }

        // Thematic break (---, ***, ___): a rule across the page.
        if is_thematic_break(trimmed) {
            push_table(&mut blocks, rule());
            i += 1;
            continue;
        }

        // GFM pipe table: header row + separator row.
        if trimmed.contains('|') && i + 1 < owned_lines.len() && is_table_separator(&owned_lines[i + 1]) {
            let mut table_rows: Vec<Vec<String>> = vec![split_pipe_row(trimmed)];
            i += 2;
            while i < owned_lines.len() && owned_lines[i].contains('|') && !owned_lines[i].trim().is_empty() {
                table_rows.push(split_pipe_row(&owned_lines[i]));
                i += 1;
            }
            let cols = table_rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
            for r in &mut table_rows {
                r.resize(cols, String::new());
            }
            let mut t = Table::from_text(&table_rows, TEXT_WIDTH);
            for (r, row) in t.rows.iter_mut().enumerate() {
                row.header = r == 0;
                // Cells keep their formatting, links and pictures.
                for (cell, text) in row.cells.iter_mut().zip(&table_rows[r]) {
                    cell.blocks = vec![Block::Paragraph(parse_inline_markdown(text, &pics))];
                }
            }
            push_table(&mut blocks, t);
            continue;
        }

        // Blockquote.
        if let Some(rest) = trimmed.strip_prefix('>') {
            let mut p = parse_inline_markdown(rest.trim_start(), &pics);
            p.props.style = Some("Quote".into());
            p.props.indent_start = Some(Emu(457_200));
            blocks.push(Block::Paragraph(p));
            i += 1;
            continue;
        }

        // List item (unordered or ordered). A task is a checkbox instead of a bullet.
        if let Some((kind, level, rest)) = parse_list_line(line) {
            // ◻ and ⊠: the PDF's bundled fonts draw these, and not ☐ or ☑.
            let task = match rest.get(..4) {
                Some("[ ] ") => Some('\u{25FB}'),
                Some("[x] " | "[X] ") => Some('\u{22A0}'),
                _ => None,
            };
            if let (Some(mark), ListKind::Bullets) = (task, kind) {
                let mut p = parse_inline_markdown(&format!("{mark} {}", &rest[4..]), &pics);
                p.props.indent_start = Some(Emu(457_200 * (level as i64 + 1)));
                p.props.space_after = Some(Emu(0));
                blocks.push(Block::Paragraph(p));
            } else {
                list_items.push((blocks.len(), kind, level));
                blocks.push(Block::Paragraph(parse_inline_markdown(rest, &pics)));
            }
            i += 1;
            continue;
        }

        // Normal paragraph (join consecutive plain lines).
        let mut para_lines = vec![trimmed.to_string()];
        i += 1;
        while i < owned_lines.len() {
            let next = owned_lines[i].trim();
            if next.is_empty()
                || next.starts_with("```")
                || next.starts_with("~~~")
                || parse_heading_line(next).is_some()
                || is_thematic_break(next)
                || next.starts_with('>')
                || parse_list_line(&owned_lines[i]).is_some()
                || (next.contains('|') && i + 1 < owned_lines.len() && is_table_separator(&owned_lines[i + 1]))
            {
                break;
            }
            para_lines.push(next.to_string());
            i += 1;
        }
        blocks.push(Block::Paragraph(parse_inline_markdown(&para_lines.join(" "), &pics)));
    }

    if blocks.is_empty() {
        blocks.push(Block::Paragraph(Paragraph::default()));
    }
    doc.body = Body::Flow { blocks };

    if !list_items.is_empty() {
        let bullet_id = office_word::add_list(&mut doc, ListKind::Bullets);
        let number_id = office_word::add_list(&mut doc, ListKind::Numbers);
        for (idx, kind, level) in list_items {
            let id = match kind {
                ListKind::Bullets => bullet_id.as_str(),
                ListKind::Numbers => number_id.as_str(),
            };
            office_word::set_list(&mut doc, idx, Some((id, level)));
        }
    }

    doc
}

/// Front matter's `key: value` lines, a list under a key joined with commas. None when a line
/// isn't YAML of that shape, or there are none: then the `---` above them is a rule.
fn front_matter_rows(lines: &[String]) -> Option<Vec<(String, String)>> {
    fn unquote(v: &str) -> String {
        let v = v.trim();
        let v = v.strip_prefix('[').and_then(|v| v.strip_suffix(']')).unwrap_or(v);
        v.split(',')
            .map(|part| {
                let part = part.trim();
                part.strip_prefix('"')
                    .and_then(|p| p.strip_suffix('"'))
                    .or_else(|| part.strip_prefix('\'').and_then(|p| p.strip_suffix('\'')))
                    .unwrap_or(part)
            })
            .collect::<Vec<_>>()
            .join(", ")
    }
    let mut rows: Vec<(String, Vec<String>)> = Vec::new();
    for line in lines {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let nested = line.starts_with([' ', '\t']) || t.starts_with("- ");
        if !nested {
            // A key is a word or a quoted name, as YAML has it.
            let (key, value) = t.split_once(':')?;
            let key = key.trim();
            if key.is_empty() || (key.contains(char::is_whitespace) && !key.starts_with(['"', '\''])) {
                return None;
            }
            let value = value.trim();
            rows.push((key.to_string(), if value.is_empty() || value == "|" || value == ">" { Vec::new() } else { vec![unquote(value)] }));
            continue;
        }
        rows.last_mut()?.1.push(unquote(t.strip_prefix("- ").unwrap_or(t)));
    }
    (!rows.is_empty()).then(|| rows.into_iter().map(|(k, v)| (k, v.join(", "))).collect())
}

/// A `w:tbl` with a thin border in `color` (hex) on each of `sides`, and none on the others.
fn table_origin(sides: &[&str], color: &str) -> Origin {
    let mut borders = Element::new(ns::W, "tblBorders");
    for side in ["top", "left", "bottom", "right", "insideH", "insideV"] {
        let el = Element::new(ns::W, side);
        borders.push(if sides.contains(&side) {
            el.with_attr(ns::W, "val", "single").with_attr(ns::W, "sz", "4").with_attr(ns::W, "space", "0").with_attr(ns::W, "color", color)
        } else {
            el.with_attr(ns::W, "val", "nil")
        });
    }
    let pr = Element::new(ns::W, "tblPr")
        .with_child(Element::new(ns::W, "tblW").with_attr(ns::W, "w", "0").with_attr(ns::W, "type", "auto"))
        .with_child(borders);
    Origin::new(Element::new(ns::W, "tbl").with_child(pr))
}

/// A paragraph with no space around it. `mark` sizes it when it's empty.
fn tight(content: Vec<Inline>, mark: RunProps) -> Block {
    let props = ParaProps {
        space_before: Some(Emu(0)),
        space_after: Some(Emu(0)),
        line_spacing: Some(LineSpacing::Multiple(Percent(Percent::WHOLE))),
        ..Default::default()
    };
    Block::Paragraph(Paragraph { props, content, mark: Some(Box::new(mark)), ..Default::default() })
}

/// Adds a table, with a small gap after a table right before it: Word joins two that touch into one,
/// so two code blocks would share a box.
fn push_table(blocks: &mut Vec<Block>, table: Table) {
    if matches!(blocks.last(), Some(Block::Table(_))) {
        blocks.push(tight(Vec::new(), RunProps { size: Some(FontSize::from_points(8.0)), ..Default::default() }));
    }
    blocks.push(Block::Table(table));
}

fn one_cell(cell: Cell, origin: Origin) -> Table {
    Table { columns: vec![TEXT_WIDTH], rows: vec![Row { cells: vec![cell], ..Default::default() }], style: None, origin }
}

/// A code block: its lines in a monospace font, in a shaded box.
fn code_box(lines: &[String]) -> Table {
    let font = RunProps { font: Some("Consolas".into()), size: Some(FontSize::from_points(9.5)), ..Default::default() };
    let mut blocks: Vec<Block> = lines
        .iter()
        .map(|l| tight(if l.is_empty() { Vec::new() } else { vec![Inline::Text(Run::new(l).with_props(font.clone()))] }, font.clone()))
        .collect();
    if blocks.is_empty() {
        blocks.push(tight(Vec::new(), font));
    }
    let cell = Cell { blocks, fill: Some(Color::rgb(Rgb(0xF3, 0xF4, 0xF6))), ..Default::default() };
    one_cell(cell, table_origin(&[], "auto"))
}

/// `---`: a thin rule across the page.
fn rule() -> Table {
    let mark = RunProps { size: Some(FontSize::from_points(2.0)), ..Default::default() };
    one_cell(Cell { blocks: vec![tight(Vec::new(), mark)], ..Default::default() }, table_origin(&["top"], "BFBFBF"))
}

/// Front matter as a table: each property's name, then its value.
fn properties_table(rows: &[(String, String)]) -> Table {
    let mut t = Table::from_text(&rows.iter().map(|(k, v)| vec![k.clone(), v.clone()]).collect::<Vec<_>>(), TEXT_WIDTH);
    t.columns = vec![Emu(TEXT_WIDTH.0 * 3 / 10), Emu(TEXT_WIDTH.0 * 7 / 10)];
    t.origin = table_origin(&["top", "bottom", "insideH"], "D9D9D9");
    let grey = Color::rgb(Rgb(0x6B, 0x72, 0x80));
    for row in &mut t.rows {
        if let Some(Block::Paragraph(p)) = row.cells[0].blocks.first_mut() {
            for inline in &mut p.content {
                if let Inline::Text(run) = inline {
                    run.props.color = Some(grey.clone());
                }
            }
        }
    }
    t
}

fn parse_heading_line(line: &str) -> Option<(u8, &str)> {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = line[hashes..].strip_prefix(' ')?;
    Some((hashes as u8, rest.trim().trim_end_matches('#').trim_end()))
}

fn is_thematic_break(line: &str) -> bool {
    let chars: Vec<char> = line.chars().filter(|c| !c.is_whitespace()).collect();
    chars.len() >= 3 && (chars.iter().all(|&c| c == '-') || chars.iter().all(|&c| c == '*') || chars.iter().all(|&c| c == '_'))
}

fn is_table_separator(line: &str) -> bool {
    let t = line.trim();
    if !t.contains('|') || !t.contains('-') {
        return false;
    }
    t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
}

fn split_pipe_row(line: &str) -> Vec<String> {
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut chars = line.trim().chars().peekable();
    if chars.peek() == Some(&'|') {
        chars.next();
    }
    let mut ended_with_sep = false;
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek() == Some(&'|') {
            chars.next();
            cur.push('|');
            ended_with_sep = false;
        } else if c == '|' {
            cells.push(cur.trim().to_string());
            cur.clear();
            ended_with_sep = true;
        } else {
            cur.push(c);
            ended_with_sep = false;
        }
    }
    if !ended_with_sep || !cur.trim().is_empty() {
        cells.push(cur.trim().to_string());
    }
    if cells.is_empty() {
        cells.push(String::new());
    }
    cells
}

fn parse_list_line(line: &str) -> Option<(ListKind, u8, &str)> {
    let spaces = line.bytes().take_while(|&b| b == b' ').count();
    let level = ((spaces / 2).min(6)) as u8;
    let rest = &line[spaces..];
    if let Some(after) = rest.strip_prefix("- ").or_else(|| rest.strip_prefix("* ")).or_else(|| rest.strip_prefix("+ ")) {
        return Some((ListKind::Bullets, level, after.trim()));
    }
    let digits = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0 {
        if let Some(after) = rest[digits..].strip_prefix(". ").or_else(|| rest[digits..].strip_prefix(") ")) {
            return Some((ListKind::Numbers, level, after.trim()));
        }
    }
    None
}

fn parse_inline_markdown(input: &str, pics: &HashMap<&str, Image>) -> Paragraph {
    let mut content: Vec<Inline> = Vec::new();
    let mut plain = String::new();
    let bytes = input.as_bytes();
    let mut i = 0;

    let flush_plain = |plain: &mut String, content: &mut Vec<Inline>| {
        if !plain.is_empty() {
            content.push(Inline::Text(Run::new(std::mem::take(plain))));
        }
    };

    while i < bytes.len() {
        // Inline code: `...`
        if bytes[i] == b'`' {
            if let Some(end) = input[i + 1..].find('`') {
                flush_plain(&mut plain, &mut content);
                let code = &input[i + 1..i + 1 + end];
                content.push(Inline::Text(Run::new(code).with_props(RunProps { font: Some("Consolas".into()), ..Default::default() })));
                i += end + 2;
                continue;
            }
        }
        // Picture: ![alt](src "title"). One the app couldn't read shows its alt text.
        if bytes[i] == b'!' && input[i + 1..].starts_with('[') {
            if let Some(close_bracket) = input[i + 2..].find("](") {
                let after_mid = i + 2 + close_bracket + 2;
                if let Some(close_paren) = input[after_mid..].find(')') {
                    flush_plain(&mut plain, &mut content);
                    let alt = &input[i + 2..i + 2 + close_bracket];
                    let target = input[after_mid..after_mid + close_paren].trim();
                    let src = target.split_once([' ', '\t']).map_or(target, |(src, _)| src);
                    let src = src.strip_prefix('<').and_then(|s| s.strip_suffix('>')).unwrap_or(src);
                    match pics.get(src) {
                        Some(image) => {
                            let mut image = image.clone();
                            image.description = (!alt.is_empty()).then(|| alt.to_string());
                            content.push(Inline::Image(image));
                        }
                        None if !alt.is_empty() => {
                            content.push(Inline::Text(Run::new(alt).with_props(RunProps { italic: Some(true), ..Default::default() })))
                        }
                        None => {}
                    }
                    i = after_mid + close_paren + 1;
                    continue;
                }
            }
        }
        // Link: [label](url)
        if bytes[i] == b'[' {
            if let Some(close_bracket) = input[i + 1..].find("](") {
                let after_mid = i + 1 + close_bracket + 2;
                if let Some(close_paren) = input[after_mid..].find(')') {
                    flush_plain(&mut plain, &mut content);
                    let label = &input[i + 1..i + 1 + close_bracket];
                    let url = &input[after_mid..after_mid + close_paren];
                    let mut run = Run::new(label);
                    run.link = Some(Box::new(Link { url: Some(url.to_string()), ..Default::default() }));
                    content.push(Inline::Text(run));
                    i = after_mid + close_paren + 1;
                    continue;
                }
            }
        }
        // Bold + italic: ***...***
        if input[i..].starts_with("***") {
            if let Some(end) = input[i + 3..].find("***") {
                flush_plain(&mut plain, &mut content);
                content.push(Inline::Text(Run::new(&input[i + 3..i + 3 + end]).with_props(RunProps {
                    bold: Some(true),
                    italic: Some(true),
                    ..Default::default()
                })));
                i += end + 6;
                continue;
            }
        }
        // Bold: **...**
        if input[i..].starts_with("**") {
            if let Some(end) = input[i + 2..].find("**") {
                flush_plain(&mut plain, &mut content);
                content.push(Inline::Text(
                    Run::new(&input[i + 2..i + 2 + end]).with_props(RunProps { bold: Some(true), ..Default::default() }),
                ));
                i += end + 4;
                continue;
            }
        }
        // Strikethrough: ~~...~~
        if input[i..].starts_with("~~") {
            if let Some(end) = input[i + 2..].find("~~") {
                flush_plain(&mut plain, &mut content);
                content.push(Inline::Text(
                    Run::new(&input[i + 2..i + 2 + end]).with_props(RunProps { strike: Some(Strike::Single), ..Default::default() }),
                ));
                i += end + 4;
                continue;
            }
        }
        // Italic: *...*
        if bytes[i] == b'*' && !input[i..].starts_with("**") {
            if let Some(end) = input[i + 1..].find('*') {
                if end > 0 {
                    flush_plain(&mut plain, &mut content);
                    content.push(Inline::Text(
                        Run::new(&input[i + 1..i + 1 + end]).with_props(RunProps { italic: Some(true), ..Default::default() }),
                    ));
                    i += end + 2;
                    continue;
                }
            }
        }
        let ch = input[i..].chars().next().unwrap();
        plain.push(ch);
        i += ch.len_utf8();
    }

    flush_plain(&mut plain, &mut content);
    Paragraph { props: ParaProps::default(), content, ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use office_core::model::{CellRef, Sheet, Value};

    fn formula_sheet(name: &str, rows: u32) -> Sheet {
        use office_core::model::{SheetCell, SheetRow};
        let formula = |col, expr: &str, value| SheetCell { col, formula: Some(Box::new(expr.into())), value, ..Default::default() };
        let rows = (0..rows)
            .map(|i| SheetRow {
                index: i * 2,
                cells: vec![
                    formula(1, "1+1", Value::Empty),
                    formula(3, "1/0", Value::Number(i as f64)),
                    formula(7, "6*7", Value::Number(-1.0)),
                ],
                ..Default::default()
            })
            .collect();
        Sheet { name: name.into(), rows, ..Default::default() }
    }

    #[test]
    fn conversion_recalculates_sparse_sheets_and_keeps_cached_values_on_errors() {
        let mut doc = Document::new(Kind::Sheets);
        doc.body = Body::Workbook { sheets: vec![formula_sheet("A", 1500), Sheet::default(), formula_sheet("B", 1200)] };
        recalculate_missing_formulas(&mut doc);
        let Body::Workbook { sheets } = doc.body else { panic!() };
        for sheet in sheets {
            for (i, row) in sheet.rows.iter().enumerate() {
                assert_eq!(row.cells[0].value, Value::Number(2.0));
                assert_eq!(row.cells[1].value, Value::Number(i as f64));
                assert_eq!(row.cells[2].value, Value::Number(42.0));
            }
        }
    }

    #[test]
    fn cached_values_match_the_first_row_and_cell_even_on_unordered_sheets() {
        let mut sheet = formula_sheet("A", 4);
        sheet.rows.swap(0, 2);
        sheet.rows[0].cells.reverse();
        let mut doc = Document::new(Kind::Sheets);
        doc.body = Body::Workbook { sheets: vec![sheet.clone()] };
        let mut expected = Document::new(Kind::Sheets);
        expected.body = doc.body.clone();
        office_sheets::recalculate(&mut expected, None);
        let Body::Workbook { sheets } = &mut expected.body else { panic!() };
        for row in sheet.rows {
            for cell in row.cells {
                if cell.value == Value::Empty {
                    continue;
                }
                let r = sheets[0].rows.iter_mut().find(|r| r.index == row.index).unwrap();
                if let Some(c) = r.cells.iter_mut().find(|c| c.col == cell.col) {
                    if matches!(c.value, Value::Error(_) | Value::Empty) {
                        c.value = cell.value;
                    }
                }
            }
        }
        recalculate_missing_formulas(&mut doc);
        assert_eq!(doc.body, expected.body);

        for unordered in [false, true] {
            let mut sheet = formula_sheet("B", 2);
            if unordered {
                sheet.rows[0].cells[2].col = 1;
                sheet.rows[0].cells[2].value = Value::Empty;
            }
            restore_cached_values(&mut sheet, vec![(0, 1, Value::Number(8.0)), (0, 3, Value::Number(9.0))]);
            assert_eq!(sheet.rows[0].cells[0].value, Value::Number(8.0));
            assert_eq!(sheet.rows[0].cells[1].value, Value::Number(0.0));
            if unordered {
                assert_eq!(sheet.rows[0].cells[2].value, Value::Empty);
            }
        }
    }

    #[test]
    fn docx_to_markdown_preserves_headings_lists_tables_and_formatting() {
        let md_in = "# Project Spec\n\nIntro with **bold**, *italic*, `code`, ~~old~~, and [Writan](https://writan.app).\n\n## Goals\n\n- Fast export\n- Clean output\n\n| Name | Value |\n| --- | --- |\n| Alpha | 1 |\n| Beta | 2 |\n";
        let doc = markdown_to_word(md_in);
        let docx_bytes = compiler().write(&doc, Kind::Word).unwrap();

        let md_out = to_markdown_inner(&docx_bytes, "spec.docx").unwrap();
        assert!(md_out.contains("# Project Spec"), "{md_out}");
        assert!(md_out.contains("**bold**"), "{md_out}");
        assert!(md_out.contains("*italic*"), "{md_out}");
        assert!(md_out.contains("`code`"), "{md_out}");
        assert!(md_out.contains("~~old~~"), "{md_out}");
        assert!(md_out.contains("[Writan](https://writan.app)"), "{md_out}");
        assert!(md_out.contains("## Goals"), "{md_out}");
        assert!(md_out.contains("- Fast export"), "{md_out}");
        assert!(md_out.contains("- Clean output"), "{md_out}");
        assert!(md_out.contains("| Name | Value |"), "{md_out}");
        assert!(md_out.contains("| Alpha | 1 |"), "{md_out}");
    }

    #[test]
    fn a_note_converts_without_page_breaks_and_keeps_its_front_matter_code_tasks_and_pictures() {
        let md = "---\ntitle: Backups\ntags:\n  - restic\n  - nas\n---\n\n# Backups\n\n![Diagram](a/diagram.png)\n\n```sh\nrestic backup\n\n  --prune\n```\n\n---\n\n- [ ] Rotate keys\n- [x] Install\n- plain\n\n![Missing](gone.png)\n";
        let png = Arc::<[u8]>::from(vec![1u8; 8]);
        let pics = [MarkdownPicture {
            src: "a/diagram.png".into(),
            content_type: "image/png".into(),
            width: 1200,
            height: 600,
            bytes: png,
            ..Default::default()
        }];
        let doc = markdown_to_word_with(md, &pics);
        let Body::Flow { blocks } = &doc.body else { panic!() };
        let paragraphs = || blocks.iter().filter_map(|b| if let Block::Paragraph(p) = b { Some(p) } else { None });
        // No `---` is a page break, and the front matter isn't text.
        assert!(paragraphs().all(|p| !p.content.iter().any(|i| matches!(i, Inline::Break { kind: BreakKind::Page, .. }))));
        assert!(paragraphs().all(|p| !p.plain_text().contains("title")));
        // The front matter is a table of its properties, a list joined.
        let Block::Table(props) = &blocks[0] else { panic!("{:?}", blocks[0]) };
        let cells: Vec<Vec<String>> = props.rows.iter().map(|r| r.cells.iter().map(|c| c.plain_text()).collect()).collect();
        assert_eq!(cells, [["title", "Backups"], ["tags", "restic, nas"]]);
        // The picture is in the document, no wider than the page's text.
        let image = paragraphs().flat_map(|p| &p.content).find_map(|i| if let Inline::Image(i) = i { Some(i) } else { None }).unwrap();
        assert_eq!(image.width, TEXT_WIDTH);
        assert_eq!(image.height, Emu(TEXT_WIDTH.0 / 2));
        assert_eq!(image.description.as_deref(), Some("Diagram"));
        assert!(doc.media(&image.media).is_some());
        // A picture that couldn't be read shows its alt text, not "!Missing".
        let text: Vec<String> = paragraphs().map(Paragraph::plain_text).collect();
        assert!(text.contains(&"Missing".to_string()), "{text:?}");
        // The code is a shaded box of 9.5 pt monospace lines, a blank one and indents kept.
        let code =
            blocks.iter().find_map(|b| if let Block::Table(t) = b { t.rows[0].cells[0].fill.as_ref().map(|_| t) } else { None }).unwrap();
        let lines: Vec<String> =
            code.rows[0].cells[0].blocks.iter().map(|b| if let Block::Paragraph(p) = b { p.plain_text() } else { String::new() }).collect();
        assert_eq!(lines, ["restic backup", "", "  --prune"]);
        let Block::Paragraph(first) = &code.rows[0].cells[0].blocks[0] else { panic!() };
        assert!(first.runs().all(|r| r.props.size == Some(FontSize::from_points(9.5))));
        // Tasks are checkboxes; a plain item is still a list item.
        assert!(text.contains(&"\u{25FB} Rotate keys".to_string()) && text.contains(&"\u{22A0} Install".to_string()), "{text:?}");
        // The written file opens again, and has the picture.
        let docx = compiler().write(&doc, Kind::Word).unwrap();
        let pkg = office_core::opc::Package::read(&docx).unwrap();
        assert!(pkg.part_names().any(|n| n.starts_with("word/media/")));
        assert!(!String::from_utf8_lossy(pkg.part("word/document.xml").unwrap()).contains(r#"w:sz w:val="0""#));
    }

    #[test]
    fn a_rule_at_the_top_is_not_front_matter_and_odd_indents_do_not_panic() {
        let doc = markdown_to_word("---\n\nIntro paragraph.\n\n---\n\nAfter.\n");
        let Body::Flow { blocks } = &doc.body else { panic!() };
        let text: Vec<String> =
            blocks.iter().filter_map(|b| if let Block::Paragraph(p) = b { Some(p.plain_text()) } else { None }).collect();
        assert_eq!(text, ["Intro paragraph.", "After."]);
        assert_eq!(blocks.iter().filter(|b| matches!(b, Block::Table(_))).count(), 2, "two rules");
        let doc = markdown_to_word(" ```\n\u{3000}x\n\tcode\n ```\n");
        let Body::Flow { blocks } = &doc.body else { panic!() };
        let Block::Table(code) = &blocks[0] else { panic!() };
        let lines: Vec<String> =
            code.rows[0].cells[0].blocks.iter().map(|b| if let Block::Paragraph(p) = b { p.plain_text() } else { String::new() }).collect();
        assert_eq!(lines, ["\u{3000}x", "code"]);
    }

    #[test]
    fn code_blocks_tables_and_rules_in_a_row_stay_apart() {
        let code = "```\none\n```\n";
        let table = "| A |\n| --- |\n| 1 |\n";
        let rule = "---\n";
        for (first, second) in [(code, code), (table, table), (code, table), (table, code), (rule, rule), (code, rule)] {
            let md = format!("Intro.\n\n{first}\n{second}\n- item\n");
            // As the written file reads back: two tables with nothing between them are one in Word.
            let docx = compiler().write(&markdown_to_word(&md), Kind::Word).unwrap();
            let doc = open_document_arc(Arc::from(docx.as_slice()), "note.docx").unwrap();
            let Body::Flow { blocks } = &doc.body else { panic!() };
            let shape: String = blocks.iter().map(|b| if matches!(b, Block::Table(_)) { 'T' } else { 'p' }).collect();
            assert_eq!(shape, "pTpTp", "{md}");
            // The gap doesn't move the list onto another paragraph, or come back as text.
            let back = to_markdown_inner(&docx, "note.docx").unwrap();
            assert!(back.contains("- item"), "{back}");
        }
        // Text between them is gap enough.
        let doc = markdown_to_word(&format!("{code}\nText.\n\n{code}"));
        let Body::Flow { blocks } = &doc.body else { panic!() };
        assert_eq!(blocks.len(), 3);
    }

    #[test]
    fn workbook_to_markdown_renders_gfm_tables_per_sheet() {
        let mut doc = Document::new(Kind::Sheets);
        let mut s1 = Sheet::new("Summary");
        s1.set(CellRef::new(0, 0), Value::Text("Item".into()));
        s1.set(CellRef::new(0, 1), Value::Text("Qty".into()));
        s1.set(CellRef::new(1, 0), Value::Text("Apples".into()));
        s1.set(CellRef::new(1, 1), Value::Number(4.0));
        let mut s2 = Sheet::new("Notes");
        s2.set(CellRef::new(0, 0), Value::Text("Note".into()));
        s2.set(CellRef::new(1, 0), Value::Text("Fresh".into()));
        doc.body = Body::Workbook { sheets: vec![s1, s2] };

        let bytes = compiler().write(&doc, Kind::Sheets).unwrap();
        let md = to_markdown_inner(&bytes, "data.xlsx").unwrap();
        assert!(md.contains("## Summary"), "{md}");
        assert!(md.contains("| Item | Qty |"), "{md}");
        assert!(md.contains("| Apples | 4 |"), "{md}");
        assert!(md.contains("## Notes"), "{md}");
    }

    #[test]
    fn converts_only_into_formats_made_for_the_content() {
        let docx = convert_inner(b"# Hello\n\nWorld\n", "note.md", "docx").unwrap();
        let md = to_markdown_inner(&docx, "note.docx").unwrap();
        assert!(md.contains("# Hello") && md.contains("World"), "{md}");
        let xlsx = convert_inner(b"a,b\n1,2\n", "data.csv", "xlsx").unwrap();
        assert_eq!(convert_inner(&xlsx, "data.xlsx", "csv").unwrap(), b"\xEF\xBB\xBFa,b\r\n1,2\r\n");
        for (name, target) in [("note.docx", "pptx"), ("note.docx", "xlsx"), ("data.xlsx", "docx"), ("note.md", "pptx"), ("note.md", "txt")]
        {
            let bytes = if name.ends_with(".md") {
                b"# Hi\n".to_vec()
            } else if name.ends_with(".xlsx") {
                xlsx.clone()
            } else {
                docx.clone()
            };
            assert!(convert_inner(&bytes, name, target).is_err(), "{name} to {target}");
        }
    }
}
