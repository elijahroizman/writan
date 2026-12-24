use super::props::read_string;
use std::borrow::Cow;
use std::sync::Arc;

use crate::formats::common::{expect_root, read_theme, rel_attr, shell, PartRels};
use crate::fx::FxHashMap;
use crate::model::{Body, CellRef, Document, Fingerprint, InlineFlag, Kind, Origin, Range, Sheet, SheetCell, SheetRow, Value};
use crate::opc::{rels::kind, Package, Properties};
use crate::xml::{ns, stream, Attr, Element, Name, Node};
use crate::{Error, Result};
use quick_xml::escape::{resolve_xml_entity, unescape_with};
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

pub fn read(pkg: Package) -> Result<Document> {
    let main = pkg.main_part()?;
    let workbook = pkg.xml(&main)?;
    expect_root(&workbook.root, &main, ns::X, "workbook")?;
    let rels = PartRels::new(&pkg, &main)?;
    let mut doc = Document::new(Kind::Sheets);
    doc.properties = Properties::read(&pkg)?;
    doc.theme = read_theme(&pkg, &main)?;

    let strings: Vec<Value> = match pkg.related(&main, kind::SHARED_STRINGS)?.into_iter().next() {
        Some((_, part)) if pkg.has(&part) => shared_strings_values(&pkg, &part)?,
        _ => Vec::new(),
    };

    // Only duplicate modeled values need a cell origin to retain their original SST index.
    let mut plain = std::collections::HashSet::new();
    let mut rich = std::collections::HashSet::new();
    let duplicate: Vec<bool> = strings
        .iter()
        .map(|v| match v {
            Value::Text(text) => !plain.insert(&**text),
            value => !rich.insert(super::write::string_key(value)),
        })
        .collect();
    let mut sheets = Vec::new();
    let mut budget = TextBudget(MAX_SHARED_TEXT);
    for s in workbook.root.path(ns::X, &["sheets"]).into_iter().flat_map(|l| l.children_named(ns::X, "sheet")) {
        let name = s.attr("name").unwrap_or("").to_string();
        // Chart sheets and dialog sheets have no cells; they stay in the package.
        let Some(part) =
            rel_attr(s, "id").and_then(|id| rels.rels.get(id)).filter(|r| r.is(kind::WORKSHEET)).and_then(|r| pkg.target(&main, r))
        else {
            continue;
        };
        if !pkg.has(&part) {
            continue;
        }
        let mut sheet = read_sheet(&pkg, &part, &strings, &duplicate, &mut budget)?;
        sheet.name = name;
        sheet.hidden = matches!(s.attr("state"), Some("hidden" | "veryHidden"));
        sheets.push(sheet);
    }
    doc.body = Body::Workbook { sheets };
    doc.origin = shell(&workbook.root, |_| false);
    doc.package = Some(pkg);
    Ok(doc)
}

/// The most text cells may copy out of the shared string table, all sheets together. Each cell
/// holds its own copy of its string, so a small file whose thousands of cells all point at one
/// long string would otherwise need many gigabytes (a 100 KB file, 12 GB).
/// (A megabyte in this crate's tests, so they can show it without the memory.)
const MAX_SHARED_TEXT: u64 = if cfg!(test) { 1 << 20 } else { 1 << 30 };

struct TextBudget(u64);

impl TextBudget {
    fn spend(&mut self, value: &Value) -> Result<(), String> {
        let len = match value {
            Value::Text(t) => t.len(),
            Value::Rich(runs) => runs.iter().map(|r| r.text.len() + 64).sum(),
            _ => 0,
        };
        self.0 = self.0.checked_sub(len as u64).ok_or("the workbook's text is too large to open (over 1 GB in its cells)")?;
        Ok(())
    }
}

/// Reads `xl/sharedStrings.xml` directly into `Vec<Value>`, streaming plain `<si><t>…</t></si>`
/// items without allocating an `Element` tree for each string. Rich or unusual items take the
/// element path so the result is identical.
pub(super) fn shared_strings_values(pkg: &Package, part: &str) -> Result<Vec<Value>> {
    let bad = |message: String| Error::Xml { part: part.to_string(), message };
    let bytes = pkg.xml_bytes_uncached(part)?;
    let read = |hollow: &stream::Hollow| read_sst_items(hollow.inner.as_deref().unwrap_or(""), &hollow.scope);
    match stream::parse_hollow_guessed(&bytes, None).and_then(|h| read(&h)) {
        Ok(items) => Ok(items),
        Err(_) => {
            let hollow = stream::parse_hollow(&bytes, None).map_err(bad)?;
            read(&hollow).map_err(bad)
        }
    }
}

fn read_sst_items(content: &str, scope: &[Attr]) -> Result<Vec<Value>, String> {
    let default_x = scope.iter().rev().find(|a| a.prefix.is_none() && a.local == "xmlns").is_some_and(|a| ns::same(&a.value, ns::X));
    let mut cur = Cursor::new(content);
    let mut items = Vec::new();
    loop {
        let start = cur.pos();
        let (s, empty) = match cur.next()? {
            Event::Start(s) => (s, false),
            Event::Empty(s) => (s, true),
            Event::End(_) => return Err("a closing tag without an opening one".into()),
            Event::Eof => break,
            Event::GeneralRef(r) => {
                r.resolve_char_ref().map_err(|e| format!("invalid character reference: {e}"))?;
                continue;
            }
            Event::Decl(_) | Event::DocType(_) => {
                stream::parse_all_in(&content[start..cur.pos()], scope)?;
                continue;
            }
            _ => continue,
        };
        let fast = if default_x && s.name().as_ref() == "si" && s.attributes().next().is_none() { fast_si(&mut cur, empty)? } else { None };
        match fast {
            Some(v) => items.push(v),
            None => {
                let end = element_end(content, start)?;
                for el in stream::parse_all_in(&content[start..end], scope)? {
                    if el.is(ns::X, "si") {
                        items.push(read_string(&el));
                    }
                }
                cur.jump(end);
            }
        }
    }
    Ok(items)
}

/// Reads a plain `<si><t>…</t></si>` (or `<si/>`) without constructing elements.
fn fast_si(cur: &mut Cursor, empty: bool) -> Result<Option<Value>, String> {
    if empty {
        return Ok(Some(Value::Text(Arc::from(""))));
    }
    let mut text: Option<Cow<str>> = None;
    loop {
        match cur.next()? {
            Event::Start(e) if e.name().as_ref() == "t" && text.is_none() => {
                for a in e.attributes().with_checks(false) {
                    let a = a.map_err(|e| e.to_string())?;
                    if a.key.as_ref() != "xml:space" {
                        return Ok(None);
                    }
                }
                match text_until_end(cur, "t")? {
                    Some(t) => text = Some(t),
                    None => return Ok(None),
                }
            }
            Event::Empty(e) if e.name().as_ref() == "t" && text.is_none() => {
                for a in e.attributes().with_checks(false) {
                    let a = a.map_err(|e| e.to_string())?;
                    if a.key.as_ref() != "xml:space" {
                        return Ok(None);
                    }
                }
                text = Some(Cow::Borrowed(""));
            }
            Event::End(e) if e.name().as_ref() == "si" => {
                let raw = text.unwrap_or(Cow::Borrowed(""));
                return Ok(Some(Value::Text(if raw.contains("_x") {
                    Arc::from(super::props::unescape(&raw))
                } else {
                    Arc::from(raw.as_ref())
                })));
            }
            Event::End(e) => return Err(format!("`</{}>` closes an `si`", e.name().as_ref())),
            Event::Text(_) => {}
            Event::Eof => return Err("the part ends inside a shared string".into()),
            _ => return Ok(None),
        }
    }
}

/// Reads a worksheet a row at a time, so a sheet with millions of cells never becomes one big
/// tree. Rows and cells keep an origin only when they have markup the writer couldn't make
/// again from the model (Excel's row attributes, a shared formula, rich inline strings).
fn read_sheet(pkg: &Package, part: &str, strings: &[Value], duplicate: &[bool], budget: &mut TextBudget) -> Result<Sheet> {
    let bad = |message: String| Error::Xml { part: part.to_string(), message };
    let bytes = pkg.xml_bytes_uncached(part)?;
    // Guessing where the cells end saves reading them twice; reading them checks the guess.
    let read = |hollow: &stream::Hollow, budget: &mut TextBudget| {
        read_rows(hollow.inner.as_deref().unwrap_or(""), &hollow.scope, strings, duplicate, budget)
    };
    let spent = budget.0;
    let (hollow, mut rows) =
        match stream::parse_hollow_guessed(&bytes, Some("sheetData")).and_then(|h| read(&h, budget).map(|rows| (h, rows))) {
            Ok(read) => read,
            Err(_) => {
                budget.0 = spent;
                let hollow = stream::parse_hollow(&bytes, Some("sheetData")).map_err(bad)?;
                let rows = read(&hollow, budget).map_err(bad)?;
                (hollow, rows)
            }
        };
    let root = &hollow.doc.root;
    // Files are meant to list rows and cells in order without duplicates; not every writer does.
    if !rows.is_sorted_by_key(|r| r.index) {
        rows.sort_by_key(|r| r.index);
    }
    // Merge any duplicate row indices so `Sheet::cell`'s binary search always sees every cell.
    if rows.windows(2).any(|w| w[0].index == w[1].index) {
        let mut merged: Vec<SheetRow> = Vec::with_capacity(rows.len());
        for row in rows {
            if let Some(prev) = merged.last_mut().filter(|p| p.index == row.index) {
                prev.cells.extend(row.cells);
                if row.origin.get().is_some() {
                    prev.origin = row.origin;
                }
            } else {
                merged.push(row);
            }
        }
        rows = merged;
    }
    for r in &mut rows {
        if !r.cells.is_sorted_by_key(|c| c.col) {
            r.cells.sort_by_key(|c| c.col);
        }
        if r.cells.windows(2).any(|w| w[0].col == w[1].col) {
            // Keep the last cell for any duplicate column (stable sort preserves file order).
            let mut deduped: Vec<SheetCell> = Vec::with_capacity(r.cells.len());
            for cell in r.cells.drain(..) {
                if let Some(prev) = deduped.last_mut().filter(|p| p.col == cell.col) {
                    *prev = cell;
                } else {
                    deduped.push(cell);
                }
            }
            r.cells = deduped;
        }
    }
    let merges = root
        .child(ns::X, "mergeCells")
        .into_iter()
        .flat_map(|m| m.children_named(ns::X, "mergeCell"))
        .filter_map(|m| Range::parse(m.attr("ref")?))
        .collect();

    // The sheet without its cells and merges; columns, views, formatting rules and the rest stay.
    let mut origin = root.clone();
    origin.remove_children(ns::X, "mergeCells");
    let mut sheet = Sheet {
        name: String::new(),
        rows,
        merges,
        hidden: false,
        charts: super::chart::read_charts(pkg, part)?,
        pictures: super::drawings::read_pictures(pkg, part)?,
        size: None,
        part: Some(part.to_string()),
        origin: Origin::new(origin),
        read_as: Default::default(),
        read_origin: Default::default(),
    };
    sheet.read_as = Fingerprint(Some(sheet.fingerprint()));
    sheet.read_origin = sheet.origin.clone();
    Ok(sheet)
}

/// Whether a row has more than its number and column span hint: a height, a style, Excel's
/// extension attributes, something besides cells.
fn row_needs_origin(row: &Element) -> bool {
    row.attrs.iter().any(|a| !(a.ns.is_none() && matches!(a.local.as_str(), "r" | "spans"))) || row.elements().any(|e| !e.is(ns::X, "c"))
}

/// Whether a plain `<is><t>…</t></is>` text needs no `xml:space="preserve"` and no `_xHHHH_`
/// round-trip origin: the writer rebuilds the exact `<is><t>…</t></is>` from `Value::Text` +
/// `InlineFlag(true)`.
fn is_plain_inline_text(text: &str) -> bool {
    !text.starts_with(char::is_whitespace) && !text.ends_with(char::is_whitespace) && !text.contains("_x")
}

/// Whether an element-path `inlineStr` cell is plain `<c ... t="inlineStr"><is><t>text</t></is></c>`.
fn is_plain_inline_cell(c: &Element) -> bool {
    if c.attr("t") != Some("inlineStr") || !c.attrs.iter().all(|a| a.ns.is_none() && matches!(a.local.as_str(), "r" | "s" | "t")) {
        return false;
    }
    let mut elems = c.elements();
    let Some(is_el) = elems.next().filter(|e| e.is(ns::X, "is") && e.attrs.is_empty()) else {
        return false;
    };
    if elems.next().is_some() || is_el.children.len() != 1 {
        return false;
    }
    let Some(crate::xml::Node::Element(t)) = is_el.children.first() else {
        return false;
    };
    if !t.is(ns::X, "t") || !t.attrs.is_empty() || !t.children.iter().all(|n| matches!(n, crate::xml::Node::Text(_))) {
        return false;
    }
    is_plain_inline_text(&t.text())
}

/// Whether a cell has markup the writer can't make again from its value, formula and style.
fn cell_needs_origin(c: &Element) -> bool {
    if is_plain_inline_cell(c) {
        return false;
    }
    let plain_attrs = c.attrs.iter().all(|a| a.ns.is_none() && matches!(a.local.as_str(), "r" | "s" | "t"));
    let plain_type = matches!(c.attr("t"), None | Some("n" | "s" | "b" | "e" | "str"));
    let plain_children = c.elements().all(|e| match e.local.as_str() {
        // An empty `v`: a formula nobody has calculated, which the writer keeps.
        "v" => !e.text().is_empty() && e.attrs.is_empty(),
        "f" => e.attrs.is_empty(),
        _ => false,
    });
    !(plain_attrs && plain_type && plain_children)
}

/// Whether an `f`'s only attribute is `aca="false"`, which LibreOffice writes on every formula.
/// That's what leaving it out means, so the origin doesn't keep the formula (see
/// [`compact_origin`]).
fn is_default_aca(f: &Element) -> bool {
    matches!(f.attrs.as_slice(), [a] if a.ns.is_none() && a.prefix.is_none() && a.local == "aca" && a.value == "false")
}

/// A cell's origin without what the model holds and the writer always writes again: the address,
/// the style and the value. Only whether there is a value matters then, so any value is `0`.
/// A shared string keeps its index, which the writer looks for. Shared formulas' other cells
/// then become the same few elements, which [`ShellNames::shared_origin`] shares between them, and
/// so do LibreOffice's formulas. Those still get an origin, though it says nothing: a change in a
/// recovery file or from someone on another version names origins by their place among the
/// sheet's ([`crate::model::wire`]), so which cells have one can't change.
fn compact_origin(c: &Element) -> Element {
    let mut c = c.clone();
    c.children.retain(|n| !matches!(n, Node::Element(f) if f.is(ns::X, "f") && is_default_aca(f) && !f.text().is_empty()));
    for local in ["r", "s"] {
        if let Some(a) = c.attrs.iter_mut().find(|a| a.ns.is_none() && a.local == local) {
            a.value = String::new();
        }
    }
    if c.attr("t") != Some("s") {
        for n in &mut c.children {
            let Node::Element(v) = n else { continue };
            if v.is(ns::X, "v") && !v.text().is_empty() && v.children.iter().all(|n| matches!(n, Node::Text(_))) {
                v.children = vec![Node::Text("0".into())];
            }
        }
    }
    c
}

fn read_cell(c: &Element, col: u32, strings: &[Value], duplicate: &[bool], budget: &mut TextBudget) -> Result<SheetCell, String> {
    // An empty `v` (a formula nobody has calculated yet) is no value.
    let v = c.child(ns::X, "v").map(Element::text).filter(|v| !v.is_empty());
    let value = match c.attr("t").unwrap_or("n") {
        "inlineStr" => c.child(ns::X, "is").map(read_string).unwrap_or_default(),
        t => cell_value(t, v.map(Cow::Owned), strings, budget)?,
    };
    // A shared formula's other cells have an `f` with no text; the Excel layer works out theirs.
    let formula = c.child(ns::X, "f").map(Element::text).filter(|f| !f.is_empty()).map(Box::new);
    let plain_inline = is_plain_inline_cell(c);
    Ok(SheetCell {
        col,
        value,
        formula,
        style: c.attr("s").and_then(|s| s.parse().ok()),
        // The origin keeps `v`, so the writer can tell an uncalculated formula's empty value.
        origin: if cell_needs_origin(c)
            || (c.attr("t") == Some("s")
                && c.child(ns::X, "v").and_then(|v| v.text().trim().parse::<usize>().ok()).and_then(|i| duplicate.get(i)) == Some(&true))
        {
            Origin::new(compact_origin(c))
        } else {
            Origin::default()
        },
        inline_str: InlineFlag(plain_inline),
    })
}

/// A cell's value from its type and its `v` text (left out when empty).
fn cell_value(t: &str, v: Option<Cow<str>>, strings: &[Value], budget: &mut TextBudget) -> Result<Value, String> {
    Ok(match (t, v) {
        (_, None) => Value::Empty,
        ("s", Some(v)) => {
            let i: usize = v.trim().parse().map_err(|_| format!("shared string index {v:?}"))?;
            let value = strings.get(i).ok_or_else(|| format!("shared string {i} doesn't exist"))?;
            budget.spend(value)?;
            value.clone()
        }
        ("b", Some(v)) => Value::Bool(v.trim() == "1"),
        ("e", Some(v)) => Value::Error(Box::from(v.as_ref())),
        ("str", Some(v)) => Value::Text(Arc::from(super::props::unescape(&v))),
        // Strict files can store dates as ISO text.
        ("d", Some(v)) => Value::Text(Arc::from(v.as_ref())),
        (_, Some(v)) => match fast_float2::parse::<f64, _>(v.trim()) {
            Ok(n) if n.is_finite() => Value::Number(n),
            _ => Value::Text(Arc::from(v.as_ref())),
        },
    })
}

/// Reads `sheetData`'s rows in one pass over its source. Nearly every cell is plain
/// (`<c r s t><f/><v/></c>`) and becomes a `SheetCell` straight from the markup, with no
/// element tree. A row's other attributes (Excel's `x14ac:dyDescent`, a height, a style) and
/// children besides cells become its origin, built from its start tag and those children alone.
/// A cell with anything else (an inline rich string, a prefix, an entity the fast path doesn't
/// know) is parsed into elements and read as before, and so is a row the fast path can't follow,
/// so the result is the same either way.
fn read_rows(
    content: &str,
    scope: &[Attr],
    strings: &[Value],
    duplicate: &[bool],
    budget: &mut TextBudget,
) -> Result<Vec<SheetRow>, String> {
    // Plain names only mean SpreadsheetML when it's the default namespace (the last declaration,
    // as the element parser takes it).
    let default_x = scope.iter().rev().find(|a| a.prefix.is_none() && a.local == "xmlns").is_some_and(|a| ns::same(&a.value, ns::X));
    let table = Table { scope, strings, duplicate };
    let mut names = ShellNames::new(scope);
    let mut rows = Vec::new();
    let mut next_row = 0u32;
    let mut prev_cols = 0usize;
    let mut cur: Option<Cursor> = None;
    let mut byte_pos = 0usize;
    let bytes = content.as_bytes();
    loop {
        if default_x {
            // Fast direct byte-slice scan over consecutive plain rows, bypassing quick-xml
            // tokenization completely. Any non-plain syntax rewinds to `byte_pos` and falls back
            // to the quick-xml cursor path.
            while byte_pos < bytes.len() && matches!(bytes[byte_pos], b' ' | b'\t' | b'\r' | b'\n') {
                byte_pos += 1;
            }
            if byte_pos == bytes.len() {
                break;
            }
            let spent = budget.0;
            if let Some((row, next_pos)) = try_scan_plain_row(content, byte_pos, next_row, prev_cols, &table, &mut names, budget) {
                next_row = row.index.saturating_add(1);
                prev_cols = row.cells.len();
                rows.push(row);
                byte_pos = next_pos;
                continue;
            }
            budget.0 = spent;
        }
        let c = match &mut cur {
            Some(c) => {
                if c.pos() != byte_pos {
                    c.jump(byte_pos);
                }
                c
            }
            None => {
                let mut c = Cursor::new(content);
                if byte_pos != 0 {
                    c.jump(byte_pos);
                }
                cur.insert(c)
            }
        };
        let start = c.pos();
        let event = c.next()?;
        let (s, empty) = match event {
            Event::Start(s) => (s, false),
            Event::Empty(s) => (s, true),
            Event::End(_) => return Err("a closing tag without an opening one".into()),
            Event::Eof => break,
            // Text between rows isn't kept, but a bad character reference in it fails, as it
            // does there. (Named entities pass there too.)
            Event::GeneralRef(r) => {
                r.resolve_char_ref().map_err(|e| format!("invalid character reference: {e}"))?;
                byte_pos = c.pos();
                continue;
            }
            // A declaration or doctype where it can't be: whatever the element path makes of it.
            Event::Decl(_) | Event::DocType(_) => {
                stream::parse_all_in(&content[start..c.pos()], scope)?;
                byte_pos = c.pos();
                continue;
            }
            _ => {
                byte_pos = c.pos();
                continue;
            }
        };
        // A row the element path reads again spends its shared strings once, there.
        let spent = budget.0;
        let fast = if default_x && s.name().as_ref() == "row" {
            let tag = &content[start..c.pos()];
            fast_row(c, &s, tag, empty, next_row, prev_cols, &table, &mut names, budget)?
        } else {
            None
        };
        if fast.is_none() {
            budget.0 = spent;
        }
        match fast {
            Some(row) => {
                next_row = row.index.saturating_add(1);
                prev_cols = row.cells.len();
                rows.push(row);
                byte_pos = c.pos();
            }
            None => {
                let end = element_end(content, start)?;
                for row in stream::parse_all_in(&content[start..end], scope)? {
                    if row.is(ns::X, "row") {
                        let row = slow_row(&row, next_row, strings, duplicate, budget)?;
                        next_row = row.index.saturating_add(1);
                        prev_cols = row.cells.len();
                        rows.push(row);
                    }
                }
                c.jump(end);
                byte_pos = c.pos();
            }
        }
    }
    Ok(rows)
}

/// Scans one `<row r="…">…</row>` of plain cells directly from UTF-8 bytes without quick-xml
/// event allocation. The row's other attributes (Excel writes `x14ac:dyDescent` on nearly every
/// row) go into its origin with [`row_shell`]. Returns `None` on anything unusual so the
/// quick-xml / element path handles it.
fn try_scan_plain_row(
    content: &str,
    start: usize,
    next_row: u32,
    prev_cols: usize,
    table: &Table,
    names: &mut ShellNames,
    budget: &mut TextBudget,
) -> Option<(SheetRow, usize)> {
    let b = content.as_bytes();
    let len = b.len();
    if !b[start..].starts_with(b"<row") || start + 4 >= len || !matches!(b[start + 4], b' ' | b'>' | b'/') {
        return None;
    }
    let mut p = start + 4;
    let mut row_index: Option<u32> = None;
    let mut seen_spans = false;
    let mut seen_r = false;
    let mut empty_row = false;
    let mut extra = false;
    loop {
        let ws = p;
        while p < len && b[p] == b' ' {
            p += 1;
        }
        if p >= len {
            return None;
        }
        match b[p] {
            b'>' => {
                p += 1;
                break;
            }
            b'/' if p + 1 < len && b[p + 1] == b'>' => {
                p += 2;
                empty_row = true;
                break;
            }
            b'r' if p > ws && p + 3 < len && b[p + 1] == b'=' && b[p + 2] == b'"' && !seen_r => {
                seen_r = true;
                p += 3;
                let vs = p;
                while p < len && b[p].is_ascii_digit() {
                    p += 1;
                }
                if p == vs || p >= len || b[p] != b'"' {
                    return None;
                }
                row_index = Some(parse_u32_ascii(&b[vs..p])?.saturating_sub(1));
                p += 1;
            }
            b's' if p > ws && !seen_spans && b[p..].starts_with(b"spans=\"") => {
                seen_spans = true;
                p += 7;
                let vs = p;
                while p < len && b[p].is_ascii_digit() {
                    p += 1;
                }
                if p == vs || p >= len || b[p] != b':' {
                    return None;
                }
                p += 1;
                let ds = p;
                while p < len && b[p].is_ascii_digit() {
                    p += 1;
                }
                if p == ds || p >= len || b[p] != b'"' {
                    return None;
                }
                p += 1;
            }
            // Any other attribute with a plain double-quoted value; `row_shell` reads it.
            _ if p > ws => {
                let name_start = p;
                while p < len && !matches!(b[p], b'=' | b' ' | b'>' | b'/' | b'"' | b'\'' | b'<' | b'\t' | b'\r' | b'\n') {
                    p += 1;
                }
                let name = &b[name_start..p];
                if name.is_empty() || name == b"r" || name == b"spans" || !b[p..].starts_with(b"=\"") {
                    return None;
                }
                p += 2;
                while p < len && !matches!(b[p], b'"' | b'<' | b'&') {
                    p += 1;
                }
                if p >= len || b[p] != b'"' {
                    return None;
                }
                p += 1;
                extra = true;
            }
            _ => return None,
        }
    }
    // The row's number and origin, built once its cells have all been read: a row the scanner
    // gives up on doesn't build its origin for nothing.
    let tag_end = p;
    let finish = |names: &mut ShellNames| -> Option<(u32, Origin)> {
        if !extra {
            return Some((row_index.unwrap_or(next_row), Origin::default()));
        }
        let body_end = if empty_row { tag_end - 2 } else { tag_end - 1 };
        let tag = BytesStart::from_content(&content[start + 1..body_end], 3);
        let shell = row_shell(&tag, &content[start..tag_end], empty_row, table.scope, names).ok()??;
        let index = shell.attr("r").and_then(|r| r.parse::<u32>().ok()).map(|r| r.saturating_sub(1)).unwrap_or(next_row);
        Some((index, if row_needs_origin(&shell) { Origin::new(shell) } else { Origin::default() }))
    };
    if empty_row {
        let (index, origin) = finish(names)?;
        return Some((SheetRow { index, cells: Vec::new(), origin }, p));
    }
    let mut cells = Vec::with_capacity(prev_cols);
    let mut next_col = 0u32;
    loop {
        while p < len && matches!(b[p], b' ' | b'\t' | b'\r' | b'\n') {
            p += 1;
        }
        if p >= len {
            return None;
        }
        if b[p..].starts_with(b"</row>") {
            let (index, origin) = finish(names)?;
            return Some((SheetRow { index, cells, origin }, p + 6));
        }
        if !b[p..].starts_with(b"<c") || p + 2 >= len || !matches!(b[p + 2], b' ' | b'>' | b'/') {
            return None;
        }
        let cell_start = p;
        p += 2;
        let mut col: Option<u32> = None;
        let mut style: Option<u32> = None;
        let mut kind: u8 = b'n';
        let mut seen_r_attr = false;
        let mut seen_s_attr = false;
        let mut seen_t_attr = false;
        let mut empty_cell = false;
        loop {
            let ws = p;
            while p < len && b[p] == b' ' {
                p += 1;
            }
            if p >= len {
                return None;
            }
            match b[p] {
                b'>' => {
                    p += 1;
                    break;
                }
                b'/' if p + 1 < len && b[p + 1] == b'>' => {
                    p += 2;
                    empty_cell = true;
                    break;
                }
                b'r' if p > ws && p + 3 < len && b[p + 1] == b'=' && b[p + 2] == b'"' && !seen_r_attr => {
                    seen_r_attr = true;
                    p += 3;
                    let mut c = 0u32;
                    let mut letters = 0u8;
                    while p < len && b[p].is_ascii_uppercase() {
                        if letters == 3 {
                            return None;
                        }
                        c = c * 26 + (b[p] - b'A' + 1) as u32;
                        letters += 1;
                        p += 1;
                    }
                    let mut rnum = 0u32;
                    let mut digits = 0u8;
                    while p < len && b[p].is_ascii_digit() {
                        if digits >= 7 {
                            return None;
                        }
                        rnum = rnum * 10 + (b[p] - b'0') as u32;
                        digits += 1;
                        p += 1;
                    }
                    if letters == 0 || digits == 0 || rnum == 0 || p >= len || b[p] != b'"' {
                        return None;
                    }
                    col = Some(c - 1);
                    p += 1;
                }
                b's' if p > ws && p + 3 < len && b[p + 1] == b'=' && b[p + 2] == b'"' && !seen_s_attr => {
                    seen_s_attr = true;
                    p += 3;
                    let vs = p;
                    while p < len && b[p].is_ascii_digit() {
                        p += 1;
                    }
                    if p == vs || p >= len || b[p] != b'"' {
                        return None;
                    }
                    style = Some(parse_u32_ascii(&b[vs..p])?);
                    p += 1;
                }
                b't' if p > ws && p + 3 < len && b[p + 1] == b'=' && b[p + 2] == b'"' && !seen_t_attr => {
                    seen_t_attr = true;
                    p += 3;
                    let vs = p;
                    while p < len && b[p] != b'"' {
                        p += 1;
                    }
                    if p >= len {
                        return None;
                    }
                    kind = match &b[vs..p] {
                        b"n" => b'n',
                        b"s" => b's',
                        b"b" => b'b',
                        b"e" => b'e',
                        b"str" => b'S',
                        b"inlineStr" => b'I',
                        _ => return None,
                    };
                    p += 1;
                }
                _ => return None,
            }
        }
        let col = col.unwrap_or(next_col);
        if empty_cell {
            if kind == b'I' {
                return None;
            }
            next_col = col.saturating_add(1);
            cells.push(SheetCell {
                col,
                value: Value::Empty,
                formula: None,
                style,
                origin: Origin::default(),
                inline_str: InlineFlag(false),
            });
            continue;
        }
        if kind == b'I' {
            if !b[p..].starts_with(b"<is><t>") {
                return None;
            }
            p += 7;
            let ts = p;
            while p < len && !matches!(b[p], b'<' | b'&' | b'\r') {
                p += 1;
            }
            if !b[p..].starts_with(b"</t></is></c>") {
                return None;
            }
            let text = &content[ts..p];
            if !is_plain_inline_text(text) {
                return None;
            }
            p += 13;
            next_col = col.saturating_add(1);
            cells.push(SheetCell {
                col,
                value: Value::Text(Arc::from(text)),
                formula: None,
                style,
                origin: Origin::default(),
                inline_str: InlineFlag(true),
            });
            continue;
        }
        let mut formula: Option<Box<String>> = None;
        let mut shape = None;
        let default_aca = b[p..].starts_with(DEFAULT_ACA);
        if default_aca || b[p..].starts_with(b"<f>") {
            p += if default_aca { DEFAULT_ACA.len() } else { 3 };
            let fs = p;
            while p < len && !matches!(b[p], b'<' | b'\r') {
                p += 1;
            }
            if !b[p..].starts_with(b"</f>") {
                return None;
            }
            if p > fs {
                // Comparisons and quoted text are common in formulas. Decode them here so
                // an escaped operator does not send the entire row back through the cursor.
                let text = unescape_with(&content[fs..p], resolve_xml_entity).ok()?;
                formula = Some(Box::new(text.into_owned()));
            } else if default_aca {
                return None;
            }
            shape = default_aca.then_some("aca");
            p += 4;
        } else if b[p..].starts_with(b"<f/>") {
            p += 4;
        } else if b[p..].starts_with(b"<f ") {
            // A formula without text (a shared formula's other cell), which keeps its markup.
            let end = scan_empty_formula(b, p)?;
            shape = Some(&content[p..end]);
            p = end;
        }
        let v_slice = if b[p..].starts_with(b"<v>") {
            p += 3;
            let vs = p;
            while p < len && !matches!(b[p], b'<' | b'&' | b'\r') {
                p += 1;
            }
            if p == vs || !b[p..].starts_with(b"</v>") {
                return None;
            }
            let s = &content[vs..p];
            p += 4;
            Some(s)
        } else {
            None
        };
        if !b[p..].starts_with(b"</c>") {
            return None;
        }
        p += 4;
        let value = match (kind, v_slice) {
            (_, None) => Value::Empty,
            (b'n', Some(v)) => {
                if let Some(n) = parse_pos_int_f64(v.as_bytes()) {
                    Value::Number(n)
                } else {
                    match fast_float2::parse::<f64, _>(v.trim()) {
                        Ok(n) if n.is_finite() => Value::Number(n),
                        _ => Value::Text(Arc::from(v)),
                    }
                }
            }
            (b's', Some(v)) => {
                let idx = parse_u32_ascii(v.trim().as_bytes())? as usize;
                if table.duplicate.get(idx) == Some(&true) {
                    return None;
                }
                let val = table.strings.get(idx)?;
                budget.spend(val).ok()?;
                val.clone()
            }
            (b'b', Some(v)) => Value::Bool(v.trim() == "1"),
            (b'e', Some(v)) => Value::Error(Box::from(v)),
            (b'S', Some(v)) => Value::Text(if v.contains("_x") { Arc::from(super::props::unescape(v)) } else { Arc::from(v) }),
            _ => return None,
        };
        let origin = match shape {
            Some(f) => shared_formula_origin(names, table.scope, &content[cell_start..p], f, v_slice)?,
            None => Origin::default(),
        };
        next_col = col.saturating_add(1);
        cells.push(SheetCell { col, value, formula, style, origin, inline_str: InlineFlag(false) });
    }
}

/// A formula's start tag as LibreOffice writes it (see [`is_default_aca`]).
const DEFAULT_ACA: &[u8] = b"<f aca=\"false\">";

/// Where the `<f …/>` at `p` ends, if it has attributes and they're all plain and double-quoted.
/// Without any (`<f />`), the cell has no origin and is the cursor path's to read.
#[cold]
#[inline(never)]
fn scan_empty_formula(b: &[u8], mut p: usize) -> Option<usize> {
    p += 2;
    let tag_name_end = p;
    loop {
        let ws = p;
        while b.get(p) == Some(&b' ') {
            p += 1;
        }
        if b[p..].starts_with(b"/>") {
            return (ws != tag_name_end).then_some(p + 2);
        }
        let name = p;
        while b.get(p).is_some_and(u8::is_ascii_alphabetic) {
            p += 1;
        }
        if name == ws || name == p || !b[p..].starts_with(b"=\"") {
            return None;
        }
        p += 2;
        while b.get(p).is_some_and(|c| !matches!(c, b'"' | b'<' | b'&' | b'\t' | b'\r' | b'\n')) {
            p += 1;
        }
        if b.get(p) != Some(&b'"') {
            return None;
        }
        p += 1;
    }
}

/// [`ShellNames::shared_origin`] for the scanner, which has checked that the cell's start tag
/// holds only `r`, `s` and `t`, once each and double-quoted.
#[cold]
#[inline(never)]
fn shared_formula_origin(names: &mut ShellNames, scope: &[Attr], cell: &str, f: &str, v: Option<&str>) -> Option<Origin> {
    let (mut order, mut kind) = (String::with_capacity(3), "");
    let mut rest = &cell[2..cell.find('>')?];
    while let Some((name, after)) = rest.split_once("=\"") {
        let (value, after) = after.split_once('"')?;
        let name = name.trim();
        order.push_str(name);
        if name == "t" {
            kind = value;
        }
        rest = after;
    }
    names.shared_origin(scope, cell, &order, kind, f, v, false)
}

#[inline]
fn parse_u32_ascii(b: &[u8]) -> Option<u32> {
    if b.is_empty() || b.len() > 10 {
        return None;
    }
    let mut n = 0u32;
    for &c in b {
        if !c.is_ascii_digit() {
            return None;
        }
        n = n.checked_mul(10)?.checked_add((c - b'0') as u32)?;
    }
    Some(n)
}

/// Fast path for 1..=15 digit non-negative ASCII integers (exact in IEEE-754 `f64`).
#[inline]
fn parse_pos_int_f64(b: &[u8]) -> Option<f64> {
    if b.is_empty() || b.len() > 15 {
        return None;
    }
    let mut n = 0u64;
    for &c in b {
        if !c.is_ascii_digit() {
            return None;
        }
        n = n * 10 + (c - b'0') as u64;
    }
    Some(n as f64)
}

fn slow_row(row: &Element, next_row: u32, strings: &[Value], duplicate: &[bool], budget: &mut TextBudget) -> Result<SheetRow, String> {
    // `r` is 1-based and may be left out, meaning the row after the last.
    let index = row.attr("r").and_then(|r| r.parse::<u32>().ok()).map(|r| r.saturating_sub(1)).unwrap_or(next_row);
    let mut cells = Vec::new();
    let mut next_col = 0u32;
    for c in row.children_named(ns::X, "c") {
        let col = c.attr("r").and_then(CellRef::parse).map(|r| r.col).unwrap_or(next_col);
        next_col = col.saturating_add(1);
        cells.push(read_cell(c, col, strings, duplicate, budget)?);
    }
    let origin = if row_needs_origin(row) { shell(row, |e| e.is(ns::X, "c")) } else { Origin::default() };
    Ok(SheetRow { index, cells, origin })
}

/// What a sheet's cells are read against: the namespaces in force and the shared strings.
struct Table<'a> {
    scope: &'a [Attr],
    strings: &'a [Value],
    duplicate: &'a [bool],
}

/// An attribute's prefix, local name and namespace, as the element parser gives them.
type AttrName = (Option<Name>, Name, Option<Arc<str>>);

/// Names for the row shells [`row_shell`] builds, shared by every row of a sheet: Excel gives
/// each row the same few attributes.
struct ShellNames {
    row: Name,
    /// The default namespace, which unprefixed rows are in.
    ns: Option<Arc<str>>,
    /// Each attribute name seen, with its prefix, local name and namespace, or `None` when the
    /// element parser should read it.
    attrs: Vec<(Box<str>, Option<AttrName>)>,
    /// The origins that cells share, by what sets them apart (see
    /// [`ShellNames::shared_origin`]).
    formulas: FxHashMap<Box<str>, Origin>,
}

impl ShellNames {
    /// How many formula origins to share. They're dropped once the sheet is read; past this, a
    /// cell gets its own.
    const MAX_FORMULAS: usize = 65_536;

    /// How many attribute names to remember. Excel writes about six; a file with more distinct
    /// names than this has its others looked up each time.
    const MAX: usize = 32;

    fn new(scope: &[Attr]) -> Self {
        let ns = scope
            .iter()
            .rev()
            .find(|a| a.prefix.is_none() && a.local == "xmlns")
            .filter(|a| !a.value.is_empty())
            .map(|a| Arc::from(&*a.value));
        ShellNames { row: Name::from("row"), ns, attrs: Vec::new(), formulas: FxHashMap::default() }
    }

    /// The origin of a cell whose formula has no text of its own (a shared formula's other cells,
    /// `<c r s t><f t="shared" si/><v/></c>`, and those an array or data table fills), or whose
    /// formula LibreOffice wrote. A workbook can have hundreds of thousands, and
    /// [`compact_origin`] makes them alike but for `f`, so cells written the same way share one.
    /// `cell` is the cell's source, `order` its attribute names (only `r`, `s` and `t`), `kind`
    /// its type, `f` what tells its formula apart (the tag, or `aca` for LibreOffice's), and
    /// `v_first` whether the value comes before it. `None` when the element path should read it.
    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    fn shared_origin(
        &mut self,
        scope: &[Attr],
        cell: &str,
        order: &str,
        kind: &str,
        f: &str,
        v: Option<&str>,
        v_first: bool,
    ) -> Option<Origin> {
        // A repeated attribute's second value isn't in the key.
        if order.bytes().enumerate().any(|(i, k)| order.as_bytes()[..i].contains(&k)) {
            return None;
        }
        let read = || stream::parse_in(cell, scope).ok().map(|c| Origin::new(compact_origin(&c)));
        // A shared string keeps its index, so its cells aren't alike.
        if kind == "s" {
            return read();
        }
        let value = v.map_or('-', |v| if v.is_empty() { '0' } else { '1' });
        let key = format!("{order} {kind} {value}{} {f}", u8::from(v_first));
        if let Some(origin) = self.formulas.get(key.as_str()) {
            return Some(origin.clone());
        }
        let origin = read()?;
        if self.formulas.len() < Self::MAX_FORMULAS {
            self.formulas.insert(key.into(), origin.clone());
        }
        Some(origin)
    }

    /// An attribute's name as the element parser makes it where `scope`'s declarations are in
    /// force, or `None` when its prefix isn't plainly bound.
    #[inline(never)]
    fn get(&mut self, qname: &str, scope: &[Attr]) -> Option<AttrName> {
        if let Some((_, found)) = self.attrs.iter().find(|(k, _)| &**k == qname) {
            return found.clone();
        }
        let found = match qname.split_once(':') {
            None => Some((None, Name::from(qname), None)),
            Some((prefix, local)) => {
                let uri = if prefix == "xml" {
                    Some(ns::XML)
                } else {
                    // The parser reads the declarations back from attribute values, which turns
                    // a literal tab or line break into a space; Markup Compatibility attributes
                    // list prefixes the parser copies declarations for.
                    scope
                        .iter()
                        .rev()
                        .find(|a| a.prefix.as_deref() == Some("xmlns") && a.local == prefix)
                        .map(|a| a.value.as_str())
                        .filter(|u| !u.is_empty() && !u.contains(['\t', '\n', '\r']) && *u != ns::MC)
                };
                uri.map(|u| (Some(Name::from(prefix)), Name::from(local), Some(Arc::from(u))))
            }
        };
        if self.attrs.len() < Self::MAX {
            self.attrs.push((qname.into(), found.clone()));
        }
        found
    }
}

/// A row's start tag as the element parser reads it, with no content: the row's origin, which
/// its children other than cells join. `tag` is the tag's source. `None` when the tag declares
/// a namespace, which would change how the cells inside it read.
#[inline(never)]
fn row_shell(s: &BytesStart, tag: &str, empty: bool, scope: &[Attr], names: &mut ShellNames) -> Result<Option<Element>, String> {
    let mut attrs = Vec::with_capacity(4);
    let mut plain = names.ns.is_some();
    for a in s.attributes().with_checks(false) {
        let a = a.map_err(|e| e.to_string())?;
        let key = a.key.as_ref();
        if key == "xmlns" || key.starts_with("xmlns:") {
            return Ok(None);
        }
        if !plain {
            continue;
        }
        // A value to decode, or one naming a prefix (whose declaration the parser copies onto
        // the row), is the element parser's to read.
        let Some(value) = plain_attr(&a.value).filter(|v| !names_prefix(v, scope)) else {
            plain = false;
            continue;
        };
        match names.get(key, scope) {
            Some((prefix, local, ns)) => attrs.push(Attr { prefix, local, ns, value: value.to_string() }),
            None => plain = false,
        }
    }
    if plain {
        return Ok(Some(Element { prefix: None, local: names.row.clone(), ns: names.ns.clone(), attrs, children: Vec::new() }));
    }
    let el = if empty { stream::parse_in(tag, scope)? } else { stream::parse_in(&format!("{tag}</row>"), scope)? };
    Ok(Some(el))
}

/// A row read from the cursor, or `None` (with the cursor anywhere inside it) when it needs the
/// element path. `tag` is the row's start tag as written.
#[allow(clippy::too_many_arguments)]
fn fast_row(
    cur: &mut Cursor,
    s: &BytesStart,
    tag: &str,
    empty: bool,
    next_row: u32,
    prev_cols: usize,
    table: &Table,
    names: &mut ShellNames,
    budget: &mut TextBudget,
) -> Result<Option<SheetRow>, String> {
    let mut index = None;
    let mut seen_r = false;
    let mut plain = true;
    for a in s.attributes().with_checks(false) {
        let a = a.map_err(|e| e.to_string())?;
        match a.key.as_ref() {
            // A value to decode, or one naming a prefix, is the element parser's to read.
            _ if plain_attr(&a.value).is_none_or(|v| names_prefix(v, table.scope)) => plain = false,
            "r" if !seen_r => {
                seen_r = true;
                // `r` is 1-based and may be left out, meaning the row after the last.
                let r = &*a.value;
                index = r.parse::<u32>().ok().map(|r| r.saturating_sub(1));
            }
            "r" | "spans" => {}
            _ => plain = false,
        }
    }
    // A row with more than its number and span keeps its start tag, built without its cells.
    let mut shell = None;
    if !plain {
        let Some(el) = row_shell(s, tag, empty, table.scope, names)? else { return Ok(None) };
        index = el.attr("r").and_then(|r| r.parse::<u32>().ok()).map(|r| r.saturating_sub(1));
        shell = Some(el);
    }
    let index = index.unwrap_or(next_row);
    let mut cells = if empty { Vec::new() } else { Vec::with_capacity(prev_cols) };
    if !empty {
        let mut next_col = 0u32;
        // Text besides layout whitespace, or a comment: the element path keeps it in the row's
        // origin, if the row has one.
        let mut stray = false;
        loop {
            let start = cur.pos();
            match cur.next()? {
                event @ (Event::Start(_) | Event::Empty(_)) => {
                    let (c, empty) = match event {
                        Event::Start(c) => (c, false),
                        Event::Empty(c) => (c, true),
                        _ => unreachable!(),
                    };
                    let fast =
                        if c.name().as_ref() == "c" { fast_cell(cur, &c, empty, start, next_col, table, names, budget)? } else { None };
                    let cell = match fast {
                        Some(cell) => cell,
                        None => {
                            let end = element_end(cur.content, start)?;
                            let el = stream::parse_in(&cur.content[start..end], table.scope)?;
                            cur.jump(end);
                            // The jump skips byte-order marks, which are text to the element path.
                            let skipped = cur.pos() != end;
                            if !el.is(ns::X, "c") {
                                // Not a cell (an `extLst`, or a `c` in another namespace): the
                                // row keeps it as markup after its cells.
                                if stray {
                                    return Ok(None);
                                }
                                let shell = match &mut shell {
                                    Some(shell) => shell,
                                    None => match row_shell(s, tag, empty, table.scope, names)? {
                                        Some(el) => shell.insert(el),
                                        None => return Ok(None),
                                    },
                                };
                                shell.children.push(Node::Element(el));
                                if skipped {
                                    return Ok(None);
                                }
                                continue;
                            }
                            if skipped {
                                if shell.is_some() {
                                    return Ok(None);
                                }
                                stray = true;
                            }
                            let col = el.attr("r").and_then(CellRef::parse).map(|r| r.col).unwrap_or(next_col);
                            read_cell(&el, col, table.strings, table.duplicate, budget)?
                        }
                    };
                    next_col = cell.col.saturating_add(1);
                    cells.push(cell);
                }
                Event::End(e) if e.name().as_ref() == "row" => break,
                Event::End(e) => return Err(format!("`</{}>` closes a row", e.name().as_ref())),
                Event::Eof => return Err("the part ends inside a row".into()),
                Event::Text(t) if t.xml10_content().trim().is_empty() => {}
                // Text, comments and the like between cells aren't kept for a plain row.
                Event::Text(_) | Event::Comment(_) | Event::CData(_) | Event::PI(_) => {
                    if shell.is_some() {
                        return Ok(None);
                    }
                    stray = true;
                }
                // An entity (which the element path checks) or anything stranger.
                _ => return Ok(None),
            }
        }
    }
    let origin = match shell {
        Some(el) if row_needs_origin(&el) => Origin::new(el),
        _ => Origin::default(),
    };
    Ok(Some(SheetRow { index, cells, origin }))
}

/// A plain cell, or `None` when it has markup the writer couldn't make again (an inline string,
/// other attributes or children, a duplicate shared string), which the element path keeps.
/// The cursor is anywhere inside the cell then.
#[allow(clippy::too_many_arguments)]
fn fast_cell(
    cur: &mut Cursor,
    c: &BytesStart,
    empty: bool,
    start: usize,
    next_col: u32,
    table: &Table,
    names: &mut ShellNames,
    budget: &mut TextBudget,
) -> Result<Option<SheetCell>, String> {
    let (strings, duplicate) = (table.strings, table.duplicate);
    // Each attribute's first value, as `Element::attr` reads it.
    let (mut col, mut style, mut t): (Option<Option<u32>>, Option<Option<u32>>, Option<&'static str>) = (None, None, None);
    for a in c.attributes().with_checks(false) {
        let a = a.map_err(|e| e.to_string())?;
        let key = a.key.as_ref();
        if !matches!(key, "r" | "s" | "t") {
            return Ok(None);
        }
        let Some(value) = plain_attr(&a.value) else { return Ok(None) };
        if names_prefix(value, table.scope) {
            return Ok(None);
        }
        match key {
            "r" if col.is_none() => col = Some(CellRef::parse(value).map(|r| r.col)),
            "s" if style.is_none() => style = Some(value.parse().ok()),
            "t" if t.is_none() => {
                t = Some(match value {
                    "n" => "n",
                    "s" => "s",
                    "b" => "b",
                    "e" => "e",
                    "str" => "str",
                    "inlineStr" => "inlineStr",
                    _ => return Ok(None),
                })
            }
            _ => {}
        }
    }
    let t = t.unwrap_or("n");
    if t == "inlineStr" {
        if empty {
            return Ok(None);
        }
        let mut inline_text: Option<Cow<str>> = None;
        loop {
            match cur.next()? {
                Event::Start(e) if e.name().as_ref() == "is" && inline_text.is_none() && e.attributes().next().is_none() => {
                    // Plain inline string: `<is><t>text</t></is>` with no extra attrs/children.
                    let t_text = match cur.next()? {
                        Event::Start(te) if te.name().as_ref() == "t" && te.attributes().next().is_none() => {
                            match text_until_end(cur, "t")? {
                                Some(text) => text,
                                None => return Ok(None),
                            }
                        }
                        Event::Empty(te) if te.name().as_ref() == "t" && te.attributes().next().is_none() => Cow::Borrowed(""),
                        _ => return Ok(None),
                    };
                    match cur.next()? {
                        Event::End(end) if end.name().as_ref() == "is" => {}
                        _ => return Ok(None),
                    }
                    if !is_plain_inline_text(&t_text) {
                        return Ok(None);
                    }
                    inline_text = Some(t_text);
                }
                Event::End(e) if e.name().as_ref() == "c" => break,
                Event::End(e) => return Err(format!("`</{}>` closes a cell", e.name().as_ref())),
                Event::Text(_) => {}
                Event::Eof => return Err("the part ends inside a cell".into()),
                _ => return Ok(None),
            }
        }
        let Some(text) = inline_text else { return Ok(None) };
        return Ok(Some(SheetCell {
            col: col.flatten().unwrap_or(next_col),
            value: Value::Text(Arc::from(text.as_ref())),
            formula: None,
            style: style.flatten(),
            origin: Origin::default(),
            inline_str: InlineFlag(true),
        }));
    }
    let (mut v, mut f): (Option<Cow<str>>, Option<Cow<str>>) = (None, None);
    // A formula without text (a shared formula's other cell) keeps its markup, and LibreOffice's
    // formulas an origin: what tells `f` apart in it (its source, or `aca`), whether `v` came
    // first, and whether any text lay between the children.
    let mut shape: Option<String> = None;
    let (mut v_first, mut text) = (false, false);
    if !empty {
        loop {
            match cur.next()? {
                Event::Start(e) => {
                    let (slot, name) = match e.name().as_ref() {
                        "v" if v.is_none() => (&mut v, "v"),
                        "f" if f.is_none() => (&mut f, "f"),
                        _ => return Ok(None),
                    };
                    let default_aca = name == "f" && tag_has_default_aca(&e);
                    if !default_aca && e.attributes().next().is_some() {
                        return Ok(None);
                    }
                    match text_until_end(cur, name)? {
                        Some(text) if default_aca && text.is_empty() => return Ok(None),
                        Some(text) if default_aca => {
                            shape = Some("aca".into());
                            v_first = v.is_some();
                            f = Some(text);
                        }
                        Some(text) => *slot = Some(text),
                        None => return Ok(None),
                    }
                }
                Event::Empty(e) if e.name().as_ref() == "v" && v.is_none() && e.attributes().next().is_none() => {
                    v = Some(Cow::Borrowed(""))
                }
                // `<f/>`: a shared formula's other cell.
                Event::Empty(e) if e.name().as_ref() == "f" && f.is_none() && e.attributes().next().is_none() => {
                    f = Some(Cow::Borrowed(""))
                }
                Event::Empty(e) if e.name().as_ref() == "f" && f.is_none() => {
                    shape = Some(e.to_string());
                    v_first = v.is_some();
                    f = Some(Cow::Borrowed(""));
                }
                Event::Empty(_) => return Ok(None),
                Event::End(e) if e.name().as_ref() == "c" => break,
                Event::End(e) => return Err(format!("`</{}>` closes a cell", e.name().as_ref())),
                Event::Text(_) => text = true,
                Event::Eof => return Err("the part ends inside a cell".into()),
                _ => return Ok(None),
            }
        }
    }
    // An empty `v` is an uncalculated formula's, which the origin keeps.
    if v.as_deref() == Some("") && shape.is_none() {
        return Ok(None);
    }
    if t == "s" && v.as_deref().and_then(|v| v.trim().parse::<usize>().ok()).and_then(|i| duplicate.get(i)) == Some(&true) {
        return Ok(None);
    }
    let origin = match &shape {
        // Text between the children stays in the element path's origin.
        Some(_) if text => return Ok(None),
        Some(f) => {
            let mut order = String::with_capacity(3);
            for a in c.attributes().with_checks(false) {
                order.push_str(a.map_err(|e| e.to_string())?.key.as_ref());
            }
            let cell = &cur.content[start..cur.pos()];
            match names.shared_origin(table.scope, cell, &order, t, f, v.as_deref(), v_first) {
                Some(origin) => origin,
                None => return Ok(None),
            }
        }
        None => Origin::default(),
    };
    Ok(Some(SheetCell {
        col: col.flatten().unwrap_or(next_col),
        value: cell_value(t, v.filter(|v| !v.is_empty()), strings, budget)?,
        formula: f.filter(|f| !f.is_empty()).map(|s| Box::new(s.into_owned())),
        style: style.flatten(),
        origin,
        inline_str: InlineFlag(false),
    }))
}

/// [`is_default_aca`] for the cursor path.
fn tag_has_default_aca(f: &BytesStart) -> bool {
    let mut attrs = f.attributes();
    let attrs = attrs.with_checks(false);
    matches!((attrs.next(), attrs.next()), (Some(Ok(a)), None) if a.key.as_ref() == "aca" && &*a.value == "false")
}

/// Whether a value has a token like `p:x` with `p` a prefix in scope. The element parser takes it
/// for a QName and copies the prefix's declaration onto the element, which then keeps its markup.
fn names_prefix(value: &str, scope: &[Attr]) -> bool {
    value.contains(':')
        && value.split_whitespace().any(|token| {
            token
                .split_once(':')
                .is_some_and(|(p, _)| p != "xml" && scope.iter().any(|a| a.prefix.as_deref() == Some("xmlns") && a.local == p))
        })
}

/// An attribute's value when it needs no unescaping or whitespace normalizing.
fn plain_attr(v: &str) -> Option<&str> {
    (!v.contains(['&', '\t', '\n', '\r'])).then_some(v)
}

/// The text of an element whose start tag was just read, through its end tag, or `None` when it
/// holds anything but text and the predefined or numeric entities.
fn text_until_end<'a>(cur: &mut Cursor<'a>, name: &str) -> Result<Option<Cow<'a, str>>, String> {
    let mut out: Cow<'a, str> = Cow::Borrowed("");
    loop {
        match cur.next()? {
            // Usually one piece of text, borrowed from the part.
            Event::Text(t) => match t.xml10_content() {
                piece if out.is_empty() => out = piece,
                piece => out.to_mut().push_str(&piece),
            },
            Event::GeneralRef(r) => {
                let c = match r.resolve_char_ref().map_err(|e| e.to_string())? {
                    Some(c) => c,
                    None => match &*r {
                        "amp" => '&',
                        "lt" => '<',
                        "gt" => '>',
                        "quot" => '"',
                        "apos" => '\'',
                        _ => return Ok(None),
                    },
                };
                out.to_mut().push(c);
            }
            Event::End(e) if e.name().as_ref() == name => return Ok(Some(out)),
            Event::End(e) => return Err(format!("`</{}>` closes `<{name}>`", e.name().as_ref())),
            Event::Eof => return Err("the part ends inside a cell".into()),
            _ => return Ok(None),
        }
    }
}

/// Where the element starting at byte `start` of `content` ends.
fn element_end(content: &str, start: usize) -> Result<usize, String> {
    let mut cur = Cursor::new(content);
    cur.jump(start);
    let mut depth = 0usize;
    loop {
        match cur.next()? {
            Event::Start(_) => depth += 1,
            Event::End(_) => {
                depth = depth.checked_sub(1).ok_or("a closing tag without an opening one")?;
                if depth == 0 {
                    return Ok(cur.pos());
                }
            }
            Event::Empty(_) if depth == 0 => return Ok(cur.pos()),
            Event::Eof => return Err("the part ends inside an element".into()),
            _ => {}
        }
    }
}

/// A reader over part of a string that can jump ahead.
struct Cursor<'a> {
    content: &'a str,
    base: usize,
    reader: Reader<&'a [u8]>,
}

impl<'a> Cursor<'a> {
    fn new(content: &'a str) -> Self {
        let mut cur = Cursor { content, base: 0, reader: Self::reader("") };
        cur.jump(0);
        cur
    }

    fn reader(text: &'a str) -> Reader<&'a [u8]> {
        let mut reader = Reader::from_str(text);
        let config = reader.config_mut();
        config.trim_text(false);
        // The cursor jumps over elements it hands to the element parser (which checks them), so
        // its reader can't match end tags to start tags itself; the fast path checks its own.
        config.check_end_names = false;
        config.allow_unmatched_ends = true;
        reader
    }

    fn pos(&self) -> usize {
        self.base + self.reader.buffer_position() as usize
    }

    fn jump(&mut self, to: usize) {
        // A new reader drops a byte-order mark at its start without counting it in its
        // positions. Here it's only text between elements, which is skipped anyway, so skip it
        // first and keep the positions right.
        let rest = &self.content[to..];
        let skip = rest.len() - rest.trim_start_matches('\u{FEFF}').len();
        self.base = to + skip;
        self.reader = Self::reader(&self.content[to + skip..]);
    }

    fn next(&mut self) -> Result<Event<'a>, String> {
        let at = self.base;
        self.reader.read_event().map_err(|e| format!("{e} at byte {}", at + self.reader.error_position() as usize))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows as the element path reads them: every row parsed into elements.
    fn by_elements(content: &str, scope: &[Attr], strings: &[Value], duplicate: &[bool]) -> Result<Vec<SheetRow>, String> {
        let mut budget = TextBudget(MAX_SHARED_TEXT);
        let mut rows = Vec::new();
        let mut next_row = 0;
        for row in stream::parse_all_in(content, scope)? {
            if row.is(ns::X, "row") {
                let row = slow_row(&row, next_row, strings, duplicate, &mut budget)?;
                next_row = row.index + 1;
                rows.push(row);
            }
        }
        Ok(rows)
    }

    fn origins(rows: &[SheetRow]) -> Vec<Option<&Element>> {
        rows.iter().flat_map(|r| std::iter::once(r.origin.get()).chain(r.cells.iter().map(|c| c.origin.get()))).collect()
    }

    /// A small deterministic generator, so the test needs no dependency.
    struct Rng(u64);
    impl Rng {
        fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            items[(self.0 % items.len() as u64) as usize]
        }
    }

    const ROW_OPEN: &[&str] = &[
        r#"<row r="{r}">"#,
        r#"<row r="{r}" spans="1:3">"#,
        "<row>",
        r#"<row r="{r}" ht="20" customHeight="1">"#,
        r#"<row r="{r}" x14ac:dyDescent="0.25">"#,
        "<x:row>",
        r#"<row r="&#49;{r}">"#,
        // A value naming a prefix in scope makes the element path copy its declaration.
        r#"<row r="{r}" spans="p:1">"#,
        r#"<row r="{r}" spans="q:1">"#,
        r#"<row r="{r}" spans="p&#58;1">"#,
        // Excel's rows: a descent, a height, a style, outline levels, other prefixes.
        r#"<row r="{r}" spans="1:4" x14ac:dyDescent="0.25">"#,
        r#"<row r="{r}" spans="2:9" s="3" customFormat="1" ht="15.75" customHeight="1" x14ac:dyDescent="0.3">"#,
        r#"<row r="{r}" hidden="1" outlineLevel="1" collapsed="1" thickBot="1">"#,
        r#"<row x14ac:dyDescent="0.25" r="{r}">"#,
        r#"<row r="{r}" xml:space="preserve" ht="9">"#,
        r#"<row r="{r}" mc:Ignorable="x14ac">"#,
        r#"<row r="{r}" q:unbound="1">"#,
        r#"<row r="{r}" x14ac:dyDescent="0&#46;25">"#,
        r#"<row r="{r}" x14ac:dyDescent="p:x">"#,
        r#"<row r="{r}" xmlns:p="urn:p2" x14ac:dyDescent="0.25">"#,
        r#"<row r="{r}" xmlns="urn:other" ht="2">"#,
        r#"<row r="{r}" r="7" ht="2">"#,
        r#"<row  r="{r}"	ht="2">"#,
        r#"<row r="{r}" ht='2'>"#,
        r#"<row r="{r}" ht="2" ht="3">"#,
    ];
    const CELLS: &[&str] = &[
        r#"<c r="A{r}"><v>1</v></c>"#,
        r#"<c r="B{r}" s="2"><v>2.5</v></c>"#,
        r#"<c r="C{r}" t="s"><v>0</v></c>"#,
        r#"<c r="D{r}" t="s"><v>2</v></c>"#,
        r#"<c t="s"><v>1</v></c>"#,
        r#"<c r="E{r}" t="b"><v>1</v></c>"#,
        r#"<c r="F{r}" t="e"><v>#DIV/0!</v></c>"#,
        r#"<c r="G{r}" t="str"><f>A1&amp;"x"</f><v>a&lt;b_x000D_</v></c>"#,
        r#"<c r="H{r}"><f>SUM(A1:B1)</f><v>3</v></c>"#,
        r#"<c r="I{r}"><f t="shared" ref="I1:I3" si="0">A1</f><v>1</v></c>"#,
        r#"<c r="I{r}"><f t="shared" si="0"/><v>4</v></c>"#,
        r#"<c r="J{r}"><f>NOW()</f><v></v></c>"#,
        r#"<c r="J{r}"><f>NOW()</f><v/></c>"#,
        r#"<c r="K{r}" t="inlineStr"><is><t>hi</t></is></c>"#,
        r#"<c r="K{r}" t="inlineStr"><is><t xml:space="preserve"> hi </t></is></c>"#,
        r#"<c r="K{r}" t="inlineStr"><is><t>a_x000D_b</t></is></c>"#,
        r#"<c r="K{r}" t="inlineStr"><is><r><t>rich</t></r></is></c>"#,
        r#"<c r="L{r}" s="1"/>"#,
        r#"<c r="M{r}" t="d"><v>2024-01-01</v></c>"#,
        r#"<c r="N{r}" cm="1"><v>5</v></c>"#,
        r#"<c r="O{r}"><v>&#55;&#x38;</v></c>"#,
        r#"<c r="P{r}"><v><![CDATA[9]]></v></c>"#,
        r#"<c r="Q{r}"><!-- note --><v>1</v></c>"#,
        "<c r=\"R{r}\">\n  <v>7</v>\n</c>",
        r#"<c r="S{r}"><v>abc</v></c>"#,
        r#"<c r="T{r}"><v> 12 </v></c>"#,
        r#"<c r="U{r}"><f/><v>1</v></c>"#,
        r#"<c r="V{r}"><v>1</v><v>2</v></c>"#,
        r#"<x:c r="W{r}"><x:v>1</x:v></x:c>"#,
        r#"<c r="X{r}" s="&#51;"><v>1</v></c>"#,
        r#"<c r="Y{r}"><v>&custom;</v></c>"#,
        r#"<c r="Z{r}"><extLst/></c>"#,
        r#"<c r="A{r}"><x:v>9</x:v></c>"#,
        r#"<c r="B{r}" t="inlineStr"><x:is><x:t>p</x:t></x:is></c>"#,
        r#"<c xmlns="urn:other" r="C{r}"><v>1</v></c>"#,
        r#"<c r="D{r}" t="s"><v>3</v></c>"#,
        r#"<c r="E{r}" s="p:1"><v>1</v></c>"#,
        // A shared formula's other cells, plain and not.
        r#"<c r="I{r}" s="3"><f si="0" t="shared"/><v>4</v></c>"#,
        r#"<c r="I{r}" t="str"><f t="shared" si="12"/><v>txt</v></c>"#,
        r#"<c r="I{r}" t="b" s="1"><f t="shared"  si="0" /><v>1</v></c>"#,
        r#"<c t="e" r="I{r}"><f t="shared" si="0"/><v>#N/A</v></c>"#,
        r#"<c r="I{r}"><f t="shared" si="0" ref="I1"/><v>4</v></c>"#,
        r#"<c r="I{r}"><f t="shared" si="x"/><v>4</v></c>"#,
        r#"<c r="I{r}"><f t="shared" si=""/><v>4</v></c>"#,
        r#"<c r="I{r}"><f t="array" si="0"/><v>4</v></c>"#,
        r#"<c r="I{r}"><f t="shared"/><v>4</v></c>"#,
        r#"<c r="I{r}"><f t="shared" si="0"/></c>"#,
        r#"<c r="I{r}"><v>4</v><f t="shared" si="0"/></c>"#,
        "<c r=\"I{r}\">\n<f t=\"shared\" si=\"0\"/>\n<v>4</v></c>",
        r#"<c r="I{r}"><f t="shared" si="0"/><v>&#52;</v></c>"#,
        r#"<c r="I{r}"><f t="shared" si="0"/><v></v></c>"#,
        r#"<c r="I{r}" t="s"><f t="shared" si="0"/><v>2</v></c>"#,
        r#"<c r="I{r}" t="s"><f t="shared" si="0"/><v>1</v></c>"#,
        r#"<c r="I{r}"><f t="shared" t="shared" si="0"/><v>4</v></c>"#,
        r#"<c r="I{r}"><f si="0" si="0" t="shared"/><v>4</v></c>"#,
        r#"<c r="I{r}"><f t='shared' si='0'/><v>4</v></c>"#,
        r#"<c r="I{r}" cm="1"><f t="shared" si="0"/><v>4</v></c>"#,
        r#"<c r="I{r}"><f t="shared" si="0"><!-- c --></f><v>4</v></c>"#,
        r#"<c r="I{r}"><x:f t="shared" si="0"/><v>4</v></c>"#,
        // Other formulas without text: cells of volatile formulas, arrays and data tables.
        r#"<c r="I{r}" s="3"><f ca="1"/><v>4</v></c>"#,
        r#"<c r="I{r}"><f ca="1"/><v>4</v></c>"#,
        r#"<c r="I{r}" t="e"><f t="shared" ca="1" si="0"/><v>#N/A</v></c>"#,
        r#"<c r="I{r}" t="str" s="3"><f t="shared" ca="1" si="0"/><v></v></c>"#,
        r#"<c r="I{r}" t="s"><f ca="1"/><v>3</v></c>"#,
        r#"<c r="I{r}"><f xmlns="urn:other" ca="1"/><v>4</v></c>"#,
        r#"<c r="I{r}"><f ca="p:x"/><v>4</v></c>"#,
        r#"<c r="I{r}" r="J{r}"><f ca="1"/><v>4</v></c>"#,
        r#"<c r="I{r}" s="1" s="2"><f ca="1"/><v>4</v></c>"#,
        r#"<c r="I{r}"><f t="shared" si="0"/><v/></c>"#,
        r#"<c r="I{r}" t="str"><v/><f t="shared" si="0"/></c>"#,
        r#"<c r="I{r}"><f /><v>4</v></c>"#,
        // LibreOffice's formulas.
        r#"<c r="H{r}"><f aca="false">NOW()</f><v></v></c>"#,
        r#"<c r="H{r}"><v>3</v><f aca="false">NOW()</f></c>"#,
        r#"<c r="H{r}" t="s"><f aca="false">A1</f><v>3</v></c>"#,
        r#"<c r="H{r}"><f aca="false">SUM(A1:B1)</f><v>3</v></c>"#,
        r#"<c r="H{r}" s="4" t="str"><f aca="false">A1&amp;"x"</f><v>ax</v></c>"#,
        r#"<c r="H{r}"><f aca="false"></f><v>3</v></c>"#,
        r#"<c r="H{r}"><f aca="false"/><v>3</v></c>"#,
        r#"<c r="H{r}"><f aca="true">NOW()</f><v>3</v></c>"#,
        r#"<c r="H{r}"><f aca="false" ca="1">NOW()</f><v>3</v></c>"#,
        r#"<c r="H{r}"><f aca='false'>A1</f><v>3</v></c>"#,
        r#"<c r="H{r}"><f aca="f&#97;lse">A1</f><v>3</v></c>"#,
        // A row's own children besides cells.
        r#"<extLst><ext uri="{{1}}" xmlns:x14="urn:x14"><x14:a/></ext></extLst>"#,
        "<x14ac:note/>",
        r#"<c xmlns="urn:other" r="F{r}"/>"#,
        "<x:c r=\"G{r}\"><x:v>2</x:v></x:c>",
        "<?pi row?>",
        "<![CDATA[x]]>",
        "plain text",
        "&#x41;",
        "&#xG;",
        "&amp;",
        " ",
        "<!-- between -->",
        "\u{FEFF}",
        "\u{FEFF}\u{FEFF}",
        "\u{20ac}x",
    ];

    #[test]
    fn the_fast_path_reads_what_the_element_path_reads() {
        let strings = vec![Value::Text("a".into()), Value::Text("b".into()), Value::Text("a".into()), Value::Text("d".into())];
        let duplicate = vec![false, false, true, false];
        let scope_in = |uri: &str| {
            vec![
                Attr { prefix: None, local: "xmlns".into(), ns: Some(ns::XMLNS.into()), value: uri.into() },
                Attr { prefix: Some("xmlns".into()), local: "x".into(), ns: Some(ns::XMLNS.into()), value: uri.into() },
                Attr { prefix: Some("xmlns".into()), local: "x14ac".into(), ns: Some(ns::XMLNS.into()), value: "urn:x14ac".into() },
                Attr { prefix: Some("xmlns".into()), local: "p".into(), ns: Some(ns::XMLNS.into()), value: "urn:p".into() },
                Attr { prefix: Some("xmlns".into()), local: "mc".into(), ns: Some(ns::XMLNS.into()), value: ns::MC.into() },
            ]
        };
        // Transitional and Strict SpreadsheetML.
        // A second default declaration wins, as the element parser takes it.
        let mut overridden = scope_in(ns::X);
        overridden.push(Attr { prefix: None, local: "xmlns".into(), ns: Some(ns::XMLNS.into()), value: "urn:other".into() });
        let scopes = [scope_in(ns::X), scope_in(ns::strict(ns::X)), overridden];
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for case in 0..20000 {
            let scope = &scopes[case % scopes.len()];
            let mut content = String::new();
            for r in 1..=rng.pick(&["1", "2", "3", "5"]).parse::<u32>().unwrap() {
                let open = rng.pick(ROW_OPEN).replace("{r}", &r.to_string());
                let close = if open.starts_with("<x:") { "</x:row>" } else { "</row>" };
                content.push_str(&open);
                for _ in 0..rng.pick(&["0", "1", "3", "6"]).parse::<u32>().unwrap() {
                    content.push_str(&rng.pick(CELLS).replace("{r}", &r.to_string()));
                }
                content.push_str(close);
                // Byte-order marks right after a row the element path read once sent the cursor
                // into the middle of a character.
                content.push_str(rng.pick(&[
                    "",
                    "\n",
                    "<!-- r -->",
                    "<ignored/>",
                    "\u{FEFF}<\u{e9}/>",
                    "&#xG;",
                    "&amp;",
                    "&#x41;",
                    "&bogus;",
                    "\u{FEFF}",
                    "\u{FEFF}\u{FEFF}\u{20ac}x",
                    r#"<?xml encoding="UTF-8"?>"#,
                    r#"<?xml version="1.0"?>"#,
                    "<!DOCTYPE x>",
                ]));
            }
            let expected = by_elements(&content, scope, &strings, &duplicate);
            let mut budget = TextBudget(MAX_SHARED_TEXT);
            let actual = read_rows(&content, scope, &strings, &duplicate, &mut budget);
            match (&expected, &actual) {
                (Ok(e), Ok(a)) => {
                    assert_eq!(e, a, "case {case}: {content}");
                    assert_eq!(origins(e), origins(a), "case {case} origins: {content}");
                    let flags = |rows: &[SheetRow]| rows.iter().flat_map(|r| r.cells.iter().map(|c| c.inline_str.0)).collect::<Vec<_>>();
                    assert_eq!(flags(e), flags(a), "case {case} inline_str: {content}");
                }
                (Err(_), Err(_)) => {}
                _ => panic!("case {case}: element path {expected:?}, fast path {actual:?}: {content}"),
            }
        }
    }

    #[test]
    fn escaped_formula_text_matches_the_element_reader() {
        let scope = [Attr { prefix: None, local: "xmlns".into(), ns: Some(ns::XMLNS.into()), value: ns::X.into() }];
        let table = Table { scope: &scope, strings: &[], duplicate: &[] };
        let content = r#"<row><c><v>3</v></c><c t="str"><f>IF(A1&lt;&gt;0,&quot;a&amp;lt;&quot;,&#34;&#x41;&#34;)</f><v>a</v></c></row>"#;
        let mut budget = TextBudget(MAX_SHARED_TEXT);
        let (row, end) = try_scan_plain_row(content, 0, 0, 0, &table, &mut ShellNames::new(&scope), &mut budget).unwrap();
        assert_eq!(end, content.len());
        assert_eq!(vec![row], by_elements(content, &scope, &[], &[]).unwrap());
        for text in ["&custom;", "&#xG;", "&amp", "A1\r\n+B1", "<![CDATA[A1]]>"] {
            let xml = format!("<row><c><f>{text}</f></c></row>");
            assert!(try_scan_plain_row(&xml, 0, 0, 0, &table, &mut ShellNames::new(&scope), &mut budget).is_none(), "{text}");
        }
    }

    #[test]
    fn excel_rows_stay_on_the_fast_paths() {
        let scope = [
            Attr { prefix: None, local: "xmlns".into(), ns: Some(ns::XMLNS.into()), value: ns::X.into() },
            Attr { prefix: Some("xmlns".into()), local: "x14ac".into(), ns: Some(ns::XMLNS.into()), value: "urn:x14ac".into() },
        ];
        let strings = [Value::Text("a".into())];
        let table = Table { scope: &scope, strings: &strings, duplicate: &[false] };
        let mut names = ShellNames::new(&scope);
        let mut budget = TextBudget(MAX_SHARED_TEXT);
        // The byte scanner reads Excel's row attributes into the row's origin.
        let content = r#"<row r="2" spans="1:2" s="3" customFormat="1" ht="20" customHeight="1" x14ac:dyDescent="0.25"><c r="A2" t="s"><v>0</v></c><c r="B2"><v>5</v></c></row>"#;
        let (row, end) = try_scan_plain_row(content, 0, 0, 0, &table, &mut names, &mut budget).unwrap();
        assert_eq!(end, content.len());
        assert_eq!(vec![row.clone()], by_elements(content, &scope, &strings, &[false]).unwrap());
        assert_eq!(origins(std::slice::from_ref(&row)), origins(&by_elements(content, &scope, &strings, &[false]).unwrap()));
        let origin = row.origin.get().unwrap();
        assert_eq!(origin.attr_ns("urn:x14ac", "dyDescent"), Some("0.25"));
        assert_eq!(origin.attr("ht"), Some("20"));
        assert!(origin.children.is_empty() && row.cells.iter().all(|c| c.origin.get().is_none()));
        // The same names serve every row.
        let again = try_scan_plain_row(content, 0, 0, 0, &table, &mut names, &mut budget).unwrap().0;
        assert_eq!(names.attrs.len(), 7);
        assert!(std::ptr::eq(&*again.origin.get().unwrap().attrs[6].local, &*origin.attrs[6].local));
        let empty = r#"<row r="3" ht="20" customHeight="1"/>"#;
        let (row, end) = try_scan_plain_row(empty, 0, 0, 0, &table, &mut names, &mut budget).unwrap();
        assert_eq!((end, row.index, row.origin.get().unwrap().attrs.len()), (empty.len(), 2, 3));

        // A shared formula's other cell keeps its markup without leaving the scanner.
        let content = r#"<row r="3" spans="1:7" x14ac:dyDescent="0.25"><c r="A3" t="s"><v>0</v></c><c r="G3" s="3"><f t="shared" si="0"/><v>22.5</v></c><c r="H3"><f si="12" t="shared"/></c></row>"#;
        let (row, end) = try_scan_plain_row(content, 0, 0, 0, &table, &mut names, &mut budget).unwrap();
        assert_eq!(end, content.len());
        assert_eq!(vec![row.clone()], by_elements(content, &scope, &strings, &[false]).unwrap());
        assert_eq!(origins(std::slice::from_ref(&row)), origins(&by_elements(content, &scope, &strings, &[false]).unwrap()));
        assert_eq!(row.cells[1].value, Value::Number(22.5));
        assert_eq!(row.cells[1].origin.get().unwrap().child(ns::X, "f").unwrap().attr("si"), Some("0"));

        // A row's extension takes the cursor path, which keeps it after the cells.
        let content = r#"<row r="4" x14ac:dyDescent="0.25"><c r="A4"><v>1</v></c><extLst><ext uri="u"/></extLst></row>"#;
        assert!(try_scan_plain_row(content, 0, 0, 0, &table, &mut names, &mut budget).is_none());
        let mut cur = Cursor::new(content);
        let Event::Start(s) = cur.next().unwrap() else { panic!() };
        let tag = &content[..cur.pos()];
        let row = fast_row(&mut cur, &s, tag, false, 0, 0, &table, &mut names, &mut budget).unwrap().unwrap();
        assert_eq!(vec![row.clone()], by_elements(content, &scope, &strings, &[false]).unwrap());
        assert_eq!(origins(std::slice::from_ref(&row)), origins(&by_elements(content, &scope, &strings, &[false]).unwrap()));
        assert!(row.origin.get().unwrap().child(ns::X, "extLst").is_some());
    }

    #[test]
    fn formulas_without_text_share_their_markup() {
        let scope = [Attr { prefix: None, local: "xmlns".into(), ns: Some(ns::XMLNS.into()), value: ns::X.into() }];
        // The second row's comment sends it to the cursor path.
        let content = concat!(
            r#"<row r="1"><c r="A1" s="1"><f t="shared" ca="1" si="0"/><v>1</v></c><c r="B1" s="2"><f t="shared" ca="1" si="0"/><v>2</v></c></row>"#,
            r#"<row r="2"><c r="A2" s="1"><f t="shared" ca="1" si="0"/><v>3</v></c><!-- --><c r="B2" s="1"><f t="shared" ca="1" si="1"/><v>4</v></c></row>"#,
            r#"<row r="3"><c r="A3"><f aca="false">A1+1</f><v>2</v></c><c r="B3"><f aca="false">A1+2</f><v>3</v></c></row>"#,
            r#"<row r="4"><c r="A4"><f t="shared" si="2"/><v/></c><c r="B4"><f t="shared" si="2"/><v></v></c><c r="C4"><f t="shared" si="2"/></c></row>"#,
        );
        let rows = read_rows(content, &scope, &[], &[], &mut TextBudget(MAX_SHARED_TEXT)).unwrap();
        let id = |r: usize, c: usize| rows[r].cells[c].origin.id();
        assert!(id(0, 0) != 0 && id(0, 0) == id(0, 1));
        assert_ne!(id(0, 0), id(1, 1));
        // LibreOffice's formulas keep an origin, as recovery files name origins by their place,
        // but share one without the formula.
        assert!(id(2, 0) != 0 && id(2, 0) == id(2, 1));
        assert!(rows[2].cells[0].origin.get().unwrap().child(ns::X, "f").is_none());
        assert_eq!(rows[2].cells[1].formula.as_deref().map(String::as_str), Some("A1+2"));
        // Uncalculated cells share theirs too, however the empty value is written.
        assert!(id(3, 0) != 0 && id(3, 0) == id(3, 1) && id(3, 0) != id(3, 2));
    }

    #[test]
    fn a_row_read_again_spends_its_shared_strings_once() {
        let strings = vec![Value::Text(Arc::from("x".repeat(1000)))];
        let scope = [Attr { prefix: None, local: "xmlns".into(), ns: Some(ns::XMLNS.into()), value: ns::X.into() }];
        // Two cells' worth of budget: the extLst sends the row to the element path after the fast
        // path has read both cells.
        let content = r#"<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>0</v></c><extLst/></row>"#;
        let mut budget = TextBudget(2000);
        let rows = read_rows(content, &scope, &strings, &[false], &mut budget).unwrap();
        assert_eq!(rows[0].cells.len(), 2);
        assert_eq!(budget.0, 0);
    }

    #[test]
    fn a_wrong_guess_at_the_end_of_the_cells_is_caught() {
        let sheet = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData><!-- </sheetData> --></worksheet>"#;
        let h = stream::parse_hollow_guessed(sheet.as_bytes(), Some("sheetData")).unwrap();
        let mut budget = TextBudget(MAX_SHARED_TEXT);
        assert!(read_rows(h.inner.as_deref().unwrap(), &h.scope, &[], &[], &mut budget).is_err());
        let h = stream::parse_hollow(sheet.as_bytes(), Some("sheetData")).unwrap();
        let rows = read_rows(h.inner.as_deref().unwrap(), &h.scope, &[], &[], &mut budget).unwrap();
        assert_eq!(rows[0].cells[0].value, Value::Number(1.0));
    }

    #[test]
    fn streamed_shared_strings_match_element_path() {
        let scope = [Attr { prefix: None, local: "xmlns".into(), ns: Some(ns::XMLNS.into()), value: ns::X.into() }];
        let sst = concat!(
            r#"<si><t>hello</t></si>"#,
            r#"<si><t xml:space="preserve"> spaced </t></si>"#,
            r#"<si><t>a&amp;b_x000D_c</t></si>"#,
            r#"<si><t/></si>"#,
            r#"<si/>"#,
            r#"<si><r><rPr><b/></rPr><t>bold</t></r><r><t> plain</t></r></si>"#,
        );
        let expected: Vec<Value> = stream::parse_all_in(sst, &scope).unwrap().iter().map(read_string).collect();
        let actual = read_sst_items(sst, &scope).unwrap();
        assert_eq!(actual, expected);
    }
}
