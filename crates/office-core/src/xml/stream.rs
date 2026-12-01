//! Parts too big to hold as one tree: a worksheet with a million cells, its shared strings.
//! [`parse_hollow`] parses a part with one element's content left out as text, and
//! [`for_each_element`] and [`parse_in`] then go through that content one element at a time.

use std::borrow::Cow;

use quick_xml::events::Event;
use quick_xml::{name::ResolveResult, NsReader, Reader};

use super::{Attr, Element, XmlDoc};

/// A part parsed with one element's content left as source text.
pub struct Hollow<'a> {
    /// The part, with that element there but empty.
    pub doc: XmlDoc,
    /// The element's content as written, or `None` if the part has no such element.
    pub inner: Option<Cow<'a, str>>,
    /// The namespace declarations in force inside the element.
    pub scope: Vec<Attr>,
}

/// Parses `bytes`, leaving out the content of the root's first child named `local` (or of the
/// root itself, for `None`).
pub fn parse_hollow<'a>(bytes: &'a [u8], local: Option<&str>) -> Result<Hollow<'a>, String> {
    hollow(bytes, local, false)
}

/// [`parse_hollow`], taking the element's end to be the last end tag with its name instead of
/// reading through its content to find it. That is only right when the content is well formed,
/// so the caller must read all of it, and on any error call [`parse_hollow`] and read again.
pub fn parse_hollow_guessed<'a>(bytes: &'a [u8], local: Option<&str>) -> Result<Hollow<'a>, String> {
    hollow(bytes, local, true)
}

fn hollow<'a>(bytes: &'a [u8], local: Option<&str>, guess: bool) -> Result<Hollow<'a>, String> {
    let text = super::parse::decode(bytes)?;
    let target_depth = if local.is_some() { 1 } else { 0 };
    let mut reader = NsReader::from_str(&text);
    let mut root_ns: Option<String> = None;
    reader.config_mut().trim_text(false);
    let mut depth = 0usize;
    // Where the element's content starts and ends.
    let mut span: Option<(usize, usize)> = None;
    let mut open_at: Option<usize> = None;
    loop {
        let before = reader.buffer_position() as usize;
        let (resolved, event) = reader.read_resolved_event().map_err(|e| e.to_string())?;
        let uri = match resolved {
            ResolveResult::Bound(uri) => Some(uri.0),
            _ => None,
        };
        if depth == 0 && matches!(event, Event::Start(_) | Event::Empty(_)) {
            root_ns = uri.map(str::to_string);
        }
        let name_matches = |name: &[u8]| {
            let name = std::str::from_utf8(name).unwrap_or("");
            local.is_none_or(|l| {
                name.rsplit(':').next() == Some(l)
                    && (uri == root_ns.as_deref() || uri.zip(root_ns.as_deref()).is_some_and(|(a, b)| super::ns::same(a, b)))
            })
        };
        match event {
            Event::Start(s) => {
                if depth == target_depth && open_at.is_none() && span.is_none() && name_matches(s.name().0.as_bytes()) {
                    // Skip the content in one go: it's nearly all of a big part, and nothing in
                    // it changes how the rest resolves.
                    let start = reader.buffer_position() as usize;
                    if guess {
                        let end_tag = format!("</{}>", s.name().0);
                        if let Some(end) = text[start..].rfind(&end_tag) {
                            span = Some((start, start + end));
                            break;
                        }
                    }
                    let inner = reader.read_to_end(s.name()).map_err(|e| e.to_string())?;
                    span = Some((inner.start as usize, inner.end as usize));
                    continue;
                }
                depth += 1;
            }
            Event::End(_) => {
                depth -= 1;
                if depth == target_depth {
                    if let Some(start) = open_at.take() {
                        span = Some((start, before));
                    }
                }
            }
            Event::Empty(s) if depth == target_depth && span.is_none() && name_matches(s.name().0.as_bytes()) => {
                let at = reader.buffer_position() as usize;
                span = Some((at, at));
            }
            Event::Eof => break,
            _ => {}
        }
    }
    drop(reader);
    let (shell, inner) = match span {
        // The content is nearly all of a big sheet, so it borrows the part's bytes rather than
        // copying them.
        Some((a, b)) => {
            let shell = format!("{}{}", &text[..a], &text[b..]);
            let inner = match text {
                Cow::Borrowed(t) => Cow::Borrowed(&t[a..b]),
                Cow::Owned(mut t) => {
                    t.truncate(b);
                    t.drain(..a);
                    Cow::Owned(t)
                }
            };
            (shell, Some(inner))
        }
        None => (text.into_owned(), None),
    };
    let doc = super::parse(shell.as_bytes())?;
    let mut scope: Vec<Attr> = doc.root.attrs.iter().filter(|a| a.is_ns_decl()).cloned().collect();
    if let Some(l) = local {
        if let Some(el) = doc.root.child(doc.root.ns.as_deref().unwrap_or(""), l) {
            for a in el.attrs.iter().filter(|a| a.is_ns_decl()) {
                if let Some(old) = scope.iter_mut().find(|old| old.prefix == a.prefix && old.local == a.local) {
                    *old = a.clone();
                } else {
                    scope.push(a.clone());
                }
            }
        }
    }
    Ok(Hollow { doc, inner, scope })
}

/// Calls `f` with the source text of each element at the top level of `content`, in order.
pub fn for_each_element(content: &str, mut f: impl FnMut(&str) -> Result<(), String>) -> Result<(), String> {
    let mut reader = Reader::from_str(content);
    reader.config_mut().trim_text(false);
    let mut depth = 0usize;
    let mut start = 0usize;
    loop {
        let before = reader.buffer_position() as usize;
        match reader.read_event().map_err(|e| format!("{e} at byte {}", reader.error_position()))? {
            Event::Start(_) => {
                if depth == 0 {
                    start = before;
                }
                depth += 1;
            }
            Event::End(_) => {
                depth = depth.checked_sub(1).ok_or("a closing tag without an opening one")?;
                if depth == 0 {
                    f(&content[start..reader.buffer_position() as usize])?;
                }
            }
            Event::Empty(_) if depth == 0 => f(&content[before..reader.buffer_position() as usize])?,
            Event::Eof => return Ok(()),
            _ => {}
        }
    }
}

/// Like [`for_each_element`], but hands `f` runs of whole elements about `size` bytes long, to
/// parse together: much faster than one at a time, and memory still stays at one run's tree.
pub fn for_each_batch(content: &str, size: usize, mut f: impl FnMut(&str) -> Result<(), String>) -> Result<(), String> {
    let base = content.as_ptr() as usize;
    let mut run: Option<(usize, usize)> = None;
    for_each_element(content, |el| {
        let start = el.as_ptr() as usize - base;
        let end = start + el.len();
        let (from, _) = *run.get_or_insert((start, end));
        run = Some((from, end));
        if end - from >= size {
            run = None;
            return f(&content[from..end]);
        }
        Ok(())
    })?;
    match run {
        Some((from, end)) => f(&content[from..end]),
        None => Ok(()),
    }
}

/// Parses a run of elements' source text, as [`parse_in`] does one.
pub fn parse_all_in(source: &str, scope: &[Attr]) -> Result<Vec<Element>, String> {
    let wrapped = wrap(source, scope);
    let doc = super::parse(wrapped.as_bytes())?;
    Ok(doc
        .root
        .children
        .into_iter()
        .filter_map(|n| match n {
            super::Node::Element(e) => Some(e),
            _ => None,
        })
        .collect())
}

fn wrap(source: &str, scope: &[Attr]) -> String {
    let mut wrapper = String::with_capacity(source.len() + 256);
    wrapper.push_str("<_");
    for a in scope {
        wrapper.push_str(&format!(" {}=\"{}\"", a.qname(), a.value.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;")));
    }
    wrapper.push('>');
    wrapper.push_str(source);
    wrapper.push_str("</_>");
    wrapper
}

/// Whether `el` or anything in it is the comment `text`.
pub fn contains_comment(el: &Element, text: &str) -> bool {
    el.children.iter().any(|n| match n {
        super::Node::Comment(c) => c == text,
        super::Node::Element(e) => contains_comment(e, text),
        _ => false,
    })
}

/// Parses one element's source text as if it sat where `scope`'s declarations are in force.
pub fn parse_in(source: &str, scope: &[Attr]) -> Result<Element, String> {
    parse_all_in(source, scope)?.into_iter().next().ok_or_else(|| "no element".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::ns;

    const SHEET: &str = r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:x14ac="urn:x14ac"><dimension ref="A1"/><sheetData><row r="1" x14ac:dy="1"><c r="A1"><v>1</v></c></row><row r="2"/></sheetData><pageMargins left="1"/></worksheet>"#;

    #[test]
    fn hollows_and_walks() {
        let h = parse_hollow(SHEET.as_bytes(), Some("sheetData")).unwrap();
        assert!(h.doc.root.child(ns::X, "sheetData").unwrap().children.is_empty());
        assert!(h.doc.root.child(ns::X, "pageMargins").is_some());
        let mut rows = Vec::new();
        for_each_element(h.inner.as_deref().unwrap(), |s| {
            rows.push(parse_in(s, &h.scope)?);
            Ok(())
        })
        .unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows[0].is(ns::X, "row"));
        assert_eq!(rows[0].attr_ns("urn:x14ac", "dy"), Some("1"));
        assert_eq!(rows[0].path(ns::X, &["c", "v"]).unwrap().text(), "1");
        // Written back where those declarations are in force, nothing is declared again.
        assert_eq!(rows[0].to_xml_string_in(&h.scope), r#"<row r="1" x14ac:dy="1"><c r="A1"><v>1</v></c></row>"#);
    }

    #[test]
    fn utf8_content_borrows_the_part_and_utf16_keeps_owned_text() {
        let expected = parse_hollow(SHEET.as_bytes(), Some("sheetData")).unwrap();
        let Some(Cow::Borrowed(content)) = &expected.inner else { panic!("UTF-8 worksheet content was copied") };
        let offset = content.as_ptr() as usize - SHEET.as_ptr() as usize;
        assert_eq!(*content, &SHEET[offset..offset + content.len()]);
        for le in [true, false] {
            let mut bytes = if le { vec![0xff, 0xfe] } else { vec![0xfe, 0xff] };
            for unit in SHEET.encode_utf16() {
                bytes.extend(if le { unit.to_le_bytes() } else { unit.to_be_bytes() });
            }
            let actual = parse_hollow(&bytes, Some("sheetData")).unwrap();
            assert!(matches!(actual.inner, Some(Cow::Owned(_))));
            assert_eq!(actual.inner.as_deref(), expected.inner.as_deref());
            assert_eq!(actual.doc, expected.doc);
        }
    }

    #[test]
    fn the_root_itself_and_missing_elements() {
        let h = parse_hollow(
            br#"<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="1"><si><t>a</t></si></sst>"#,
            None,
        )
        .unwrap();
        assert_eq!(h.inner.as_deref(), Some("<si><t>a</t></si>"));
        assert!(h.doc.root.children.is_empty());
        let h = parse_hollow(br#"<worksheet><sheetData/></worksheet>"#, Some("sheetData")).unwrap();
        assert_eq!(h.inner.as_deref(), Some(""));
        let h = parse_hollow(br#"<worksheet/>"#, Some("sheetData")).unwrap();
        assert!(h.inner.is_none());
    }

    #[test]
    fn batches_hold_whole_elements() {
        let content = "<a>1</a><b/><c><d/></c><e>5</e>";
        let mut seen = Vec::new();
        for_each_batch(content, 10, |run| {
            seen.push(run.to_string());
            Ok(())
        })
        .unwrap();
        assert_eq!(seen, ["<a>1</a><b/>", "<c><d/></c>", "<e>5</e>"]);
        assert_eq!(parse_all_in(&seen[0], &[]).unwrap().len(), 2);
    }
}
