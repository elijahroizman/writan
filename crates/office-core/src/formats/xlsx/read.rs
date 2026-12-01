use super::props::read_string;
use std::borrow::Cow;

use crate::formats::common::{expect_root, read_theme, rel_attr, shell, PartRels};
use crate::model::{Body, CellRef, Document, Fingerprint, Kind, Origin, Range, Sheet, SheetCell, SheetRow, Value};
use crate::opc::{rels::kind, Package, Properties};
use crate::xml::{ns, stream, Attr, Element};
use crate::{Error, Result};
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
        Some((_, part)) if pkg.has(&part) => shared_strings(&pkg, &part)?.iter().map(read_string).collect(),
        _ => Vec::new(),
    };

    // Only duplicate modeled values need a cell origin to retain their original SST index.
    let mut plain = std::collections::HashSet::new();
    let mut rich = std::collections::HashSet::new();
    let duplicate: Vec<bool> = strings
        .iter()
        .map(|v| match v {
            Value::Text(text) => !plain.insert(text.as_str()),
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

/// A shared string table's `si` elements, read one at a time: the table can be huge.
pub(super) fn shared_strings(pkg: &Package, part: &str) -> Result<Vec<Element>> {
    let bad = |message: String| Error::Xml { part: part.to_string(), message };
    let hollow = stream::parse_hollow(pkg.xml_bytes(part)?, None).map_err(bad)?;
    let mut items = Vec::new();
    stream::for_each_batch(hollow.inner.as_deref().unwrap_or(""), 256 * 1024, |source| {
        items.extend(stream::parse_all_in(source, &hollow.scope)?.into_iter().filter(|el| el.is(ns::X, "si")));
        Ok(())
    })
    .map_err(bad)?;
    Ok(items)
}

/// Reads a worksheet a row at a time, so a sheet with millions of cells never becomes one big
/// tree. Rows and cells keep an origin only when they have markup the writer couldn't make
/// again from the model (Excel's row attributes, a shared formula, an inline string).
fn read_sheet(pkg: &Package, part: &str, strings: &[Value], duplicate: &[bool], budget: &mut TextBudget) -> Result<Sheet> {
    let bad = |message: String| Error::Xml { part: part.to_string(), message };
    let bytes = pkg.xml_bytes(part)?;
    // Guessing where the cells end saves reading them twice; reading them checks the guess.
    let read = |hollow: &stream::Hollow, budget: &mut TextBudget| {
        read_rows(hollow.inner.as_deref().unwrap_or(""), &hollow.scope, strings, duplicate, budget)
    };
    let spent = budget.0;
    let (hollow, mut rows) =
        match stream::parse_hollow_guessed(bytes, Some("sheetData")).and_then(|h| read(&h, budget).map(|rows| (h, rows))) {
            Ok(read) => read,
            Err(_) => {
                budget.0 = spent;
                let hollow = stream::parse_hollow(bytes, Some("sheetData")).map_err(bad)?;
                let rows = read(&hollow, budget).map_err(bad)?;
                (hollow, rows)
            }
        };
    let root = &hollow.doc.root;
    // Files are meant to list rows and cells in order; not every writer does.
    rows.sort_by_key(|r| r.index);
    for r in &mut rows {
        r.cells.sort_by_key(|c| c.col);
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
        pictures: super::chart::read_pictures(pkg, part)?,
        size: None,
        part: Some(part.to_string()),
        origin: Origin::new(origin),
        read_as: Default::default(),
    };
    sheet.read_as = Fingerprint(Some(sheet.fingerprint()));
    Ok(sheet)
}

/// Whether a row has more than its number and column span hint: a height, a style, Excel's
/// extension attributes, something besides cells.
fn row_needs_origin(row: &Element) -> bool {
    row.attrs.iter().any(|a| !(a.ns.is_none() && matches!(a.local.as_str(), "r" | "spans"))) || row.elements().any(|e| !e.is(ns::X, "c"))
}

/// Whether a cell has markup the writer can't make again from its value, formula and style.
fn cell_needs_origin(c: &Element) -> bool {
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

fn read_cell(c: &Element, col: u32, strings: &[Value], duplicate: &[bool], budget: &mut TextBudget) -> Result<SheetCell, String> {
    // An empty `v` (a formula nobody has calculated yet) is no value.
    let v = c.child(ns::X, "v").map(Element::text).filter(|v| !v.is_empty());
    let value = match c.attr("t").unwrap_or("n") {
        "inlineStr" => c.child(ns::X, "is").map(read_string).unwrap_or_default(),
        t => cell_value(t, v.map(Cow::Owned), strings, budget)?,
    };
    // A shared formula's other cells have an `f` with no text; the Excel layer works out theirs.
    let formula = c.child(ns::X, "f").map(Element::text).filter(|f| !f.is_empty());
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
            Origin::new(c.clone())
        } else {
            Origin::default()
        },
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
        ("e", Some(v)) => Value::Error(v.into_owned()),
        ("str", Some(v)) => Value::Text(super::props::unescape(&v)),
        // Strict files can store dates as ISO text.
        ("d", Some(v)) => Value::Text(v.into_owned()),
        (_, Some(v)) => match v.trim().parse::<f64>() {
            Ok(n) => Value::Number(n),
            Err(_) => Value::Text(v.into_owned()),
        },
    })
}

/// Reads `sheetData`'s rows in one pass over its source. Nearly every row and cell is plain
/// (`<row r>` of `<c r s t><f/><v/></c>`) and becomes a `SheetRow` straight from the markup,
/// with no element tree. A row or cell with anything else (other attributes, an inline string,
/// a prefix, an entity the fast path doesn't know) is parsed into elements and read as before,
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
    let mut cur = Cursor::new(content);
    let mut rows = Vec::new();
    let mut next_row = 0u32;
    loop {
        let start = cur.pos();
        let event = cur.next()?;
        let (s, empty) = match event {
            Event::Start(s) => (s, false),
            Event::Empty(s) => (s, true),
            Event::End(_) => return Err("a closing tag without an opening one".into()),
            Event::Eof => break,
            // Text between rows isn't kept, but a bad character reference in it fails, as it
            // does there. (Named entities pass there too.)
            Event::GeneralRef(r) => {
                r.resolve_char_ref().map_err(|e| format!("invalid character reference: {e}"))?;
                continue;
            }
            // A declaration or doctype where it can't be: whatever the element path makes of it.
            Event::Decl(_) | Event::DocType(_) => {
                stream::parse_all_in(&content[start..cur.pos()], scope)?;
                continue;
            }
            _ => continue,
        };
        // A row the element path reads again spends its shared strings once, there.
        let spent = budget.0;
        let fast = if default_x && s.name().as_ref() == "row" {
            fast_row(&mut cur, &s, empty, next_row, &Table { scope, strings, duplicate }, budget)?
        } else {
            None
        };
        if fast.is_none() {
            budget.0 = spent;
        }
        match fast {
            Some(row) => {
                next_row = row.index + 1;
                rows.push(row);
            }
            None => {
                let end = element_end(content, start)?;
                for row in stream::parse_all_in(&content[start..end], scope)? {
                    if row.is(ns::X, "row") {
                        let row = slow_row(&row, next_row, strings, duplicate, budget)?;
                        next_row = row.index + 1;
                        rows.push(row);
                    }
                }
                cur.jump(end);
            }
        }
    }
    Ok(rows)
}

fn slow_row(row: &Element, next_row: u32, strings: &[Value], duplicate: &[bool], budget: &mut TextBudget) -> Result<SheetRow, String> {
    // `r` is 1-based and may be left out, meaning the row after the last.
    let index = row.attr("r").and_then(|r| r.parse::<u32>().ok()).map(|r| r.saturating_sub(1)).unwrap_or(next_row);
    let mut cells = Vec::new();
    let mut next_col = 0u32;
    for c in row.children_named(ns::X, "c") {
        let col = c.attr("r").and_then(CellRef::parse).map(|r| r.col).unwrap_or(next_col);
        next_col = col + 1;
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

/// A plain row, or `None` (with the cursor anywhere inside it) when it needs the element path.
fn fast_row(
    cur: &mut Cursor,
    s: &BytesStart,
    empty: bool,
    next_row: u32,
    table: &Table,
    budget: &mut TextBudget,
) -> Result<Option<SheetRow>, String> {
    let mut index = None;
    let mut seen_r = false;
    for a in s.attributes().with_checks(false) {
        let a = a.map_err(|e| e.to_string())?;
        match a.key.as_ref() {
            // A value to decode, or one naming a prefix, is the element path's to read.
            _ if plain_attr(&a.value).is_none_or(|v| names_prefix(v, table.scope)) => return Ok(None),
            "r" if !seen_r => {
                seen_r = true;
                // `r` is 1-based and may be left out, meaning the row after the last.
                let r = &*a.value;
                index = r.parse::<u32>().ok().map(|r| r.saturating_sub(1));
            }
            "r" | "spans" => {}
            _ => return Ok(None),
        }
    }
    let index = index.unwrap_or(next_row);
    let mut cells = Vec::new();
    if !empty {
        let mut next_col = 0u32;
        loop {
            let start = cur.pos();
            match cur.next()? {
                Event::Start(c) | Event::Empty(c) if c.name().as_ref() != "c" => return Ok(None),
                event @ (Event::Start(_) | Event::Empty(_)) => {
                    let (c, empty) = match event {
                        Event::Start(c) => (c, false),
                        Event::Empty(c) => (c, true),
                        _ => unreachable!(),
                    };
                    let cell = match fast_cell(cur, &c, empty, next_col, table, budget)? {
                        Some(cell) => cell,
                        None => {
                            let end = element_end(cur.content, start)?;
                            let el = stream::parse_in(&cur.content[start..end], table.scope)?;
                            // A `c` in another namespace isn't a cell: the row keeps it as markup.
                            if !el.is(ns::X, "c") {
                                return Ok(None);
                            }
                            cur.jump(end);
                            let col = el.attr("r").and_then(CellRef::parse).map(|r| r.col).unwrap_or(next_col);
                            read_cell(&el, col, table.strings, table.duplicate, budget)?
                        }
                    };
                    next_col = cell.col + 1;
                    cells.push(cell);
                }
                Event::End(e) if e.name().as_ref() == "row" => break,
                Event::End(e) => return Err(format!("`</{}>` closes a row", e.name().as_ref())),
                Event::Eof => return Err("the part ends inside a row".into()),
                // Text, comments and the like between cells aren't kept for a plain row.
                Event::Text(_) | Event::Comment(_) | Event::CData(_) | Event::PI(_) => {}
                // An entity (which the element path checks) or anything stranger.
                _ => return Ok(None),
            }
        }
    }
    Ok(Some(SheetRow { index, cells, origin: Origin::default() }))
}

/// A plain cell, or `None` when it has markup the writer couldn't make again (an inline string,
/// other attributes or children, a duplicate shared string), which the element path keeps.
/// The cursor is anywhere inside the cell then.
fn fast_cell(
    cur: &mut Cursor,
    c: &BytesStart,
    empty: bool,
    next_col: u32,
    table: &Table,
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
                    _ => return Ok(None),
                })
            }
            _ => {}
        }
    }
    let t = t.unwrap_or("n");
    let (mut v, mut f): (Option<Cow<str>>, Option<Cow<str>>) = (None, None);
    if !empty {
        loop {
            match cur.next()? {
                Event::Start(e) => {
                    let (slot, name) = match e.name().as_ref() {
                        "v" if v.is_none() => (&mut v, "v"),
                        "f" if f.is_none() => (&mut f, "f"),
                        _ => return Ok(None),
                    };
                    if e.attributes().next().is_some() {
                        return Ok(None);
                    }
                    match text_until_end(cur, name)? {
                        Some(text) => *slot = Some(text),
                        None => return Ok(None),
                    }
                }
                // `<f/>`: a shared formula's other cell. `<v/>` keeps its markup.
                Event::Empty(e) if e.name().as_ref() == "f" && f.is_none() && e.attributes().next().is_none() => {
                    f = Some(Cow::Borrowed(""))
                }
                Event::Empty(_) => return Ok(None),
                Event::End(e) if e.name().as_ref() == "c" => break,
                Event::End(e) => return Err(format!("`</{}>` closes a cell", e.name().as_ref())),
                Event::Text(_) => {}
                Event::Eof => return Err("the part ends inside a cell".into()),
                _ => return Ok(None),
            }
        }
    }
    // An empty `v` is an uncalculated formula's, which the origin keeps.
    if v.as_deref() == Some("") {
        return Ok(None);
    }
    if t == "s" && v.as_deref().and_then(|v| v.trim().parse::<usize>().ok()).and_then(|i| duplicate.get(i)) == Some(&true) {
        return Ok(None);
    }
    Ok(Some(SheetCell {
        col: col.flatten().unwrap_or(next_col),
        value: cell_value(t, v, strings, budget)?,
        formula: f.filter(|f| !f.is_empty()).map(Cow::into_owned),
        style: style.flatten(),
        origin: Origin::default(),
    }))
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
            ]
        };
        // Transitional and Strict SpreadsheetML.
        // A second default declaration wins, as the element parser takes it.
        let mut overridden = scope_in(ns::X);
        overridden.push(Attr { prefix: None, local: "xmlns".into(), ns: Some(ns::XMLNS.into()), value: "urn:other".into() });
        let scopes = [scope_in(ns::X), scope_in(ns::strict(ns::X)), overridden];
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for case in 0..6000 {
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
                }
                (Err(_), Err(_)) => {}
                _ => panic!("case {case}: element path {expected:?}, fast path {actual:?}: {content}"),
            }
        }
    }

    #[test]
    fn a_row_read_again_spends_its_shared_strings_once() {
        let strings = vec![Value::Text("x".repeat(1000))];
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
}
