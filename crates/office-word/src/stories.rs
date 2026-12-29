//! The document's other stories: headers and footers, footnotes and endnotes, and comments.
//! Each is read into the core's blocks, so the same model (and the same editing) covers
//! them, and written back when it changes.

use office_core::formats::docx::{declare_para_ids, read_blocks_in, write_blocks};
use office_core::model::{blocks_text, Block, Document};
use office_core::opc::{content_types::types, Package};
use office_core::xml::{ns, Element, Node, XmlDoc};
use office_core::Result;
use serde::{Deserialize, Serialize};

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StoryKind {
    Header,
    Footer,
}

/// A header or footer part.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Story {
    pub kind: StoryKind,
    pub part: String,
    pub blocks: Vec<Block>,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NoteKind {
    Footnote,
    Endnote,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub kind: NoteKind,
    pub id: String,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Comment {
    pub id: String,
    pub author: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initials: Option<String>,
    /// A W3C date-time, as written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    pub blocks: Vec<Block>,
}

impl Comment {
    pub fn text(&self) -> String {
        blocks_text(&self.blocks)
    }
}

pub const HEADER: &str = "header";
pub const FOOTER: &str = "footer";
pub const FOOTNOTES: &str = "footnotes";
pub const ENDNOTES: &str = "endnotes";
pub const COMMENTS: &str = "comments";
const COMMENTS_TYPE: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml";

/// The document's headers and footers, in relationship order.
pub fn read_headers(doc: &mut Document) -> Result<Vec<Story>> {
    let Some(pkg) = &doc.package else { return Ok(Vec::new()) };
    let main = pkg.main_part()?;
    let mut parts = Vec::new();
    for (kind, rel) in [(StoryKind::Header, HEADER), (StoryKind::Footer, FOOTER)] {
        for (_, part) in pkg.related(&main, rel)? {
            if pkg.has(&part) {
                parts.push((kind, part));
            }
        }
    }
    let mut out = Vec::new();
    for (kind, part) in parts {
        let xml = doc.package.as_ref().unwrap().xml(&part)?;
        out.push(Story { kind, blocks: read_blocks_in(doc, &part, &xml.root)?, part });
    }
    Ok(out)
}

/// Footnotes and endnotes, without the separators Word keeps among them.
pub fn read_notes(doc: &mut Document) -> Result<Vec<Note>> {
    let mut out = Vec::new();
    for (kind, rel, local) in [(NoteKind::Footnote, FOOTNOTES, "footnote"), (NoteKind::Endnote, ENDNOTES, "endnote")] {
        let Some(part) = related_part(doc, rel)? else { continue };
        let xml = doc.package.as_ref().unwrap().xml(&part)?;
        for n in xml.root.children_named(ns::W, local) {
            if n.attr_ns(ns::W, "type").is_some_and(|t| t != "normal") {
                continue;
            }
            let Some(id) = n.attr_ns(ns::W, "id") else { continue };
            out.push(Note { kind, id: id.to_string(), blocks: read_blocks_in(doc, &part, n)? });
        }
    }
    Ok(out)
}

pub fn read_comments(doc: &mut Document) -> Result<Vec<Comment>> {
    let Some(part) = related_part(doc, COMMENTS)? else { return Ok(Vec::new()) };
    let xml = doc.package.as_ref().unwrap().xml(&part)?;
    let mut out = Vec::new();
    for c in xml.root.children_named(ns::W, "comment") {
        let attr = |k: &str| c.attr_ns(ns::W, k).map(str::to_string);
        let Some(id) = attr("id") else { continue };
        out.push(Comment {
            id,
            author: attr("author").unwrap_or_default(),
            initials: attr("initials"),
            date: attr("date"),
            blocks: read_blocks_in(doc, &part, c)?,
        });
    }
    Ok(out)
}

pub(crate) fn related_part(doc: &Document, rel: &str) -> Result<Option<String>> {
    let Some(pkg) = &doc.package else { return Ok(None) };
    let main = pkg.main_part()?;
    Ok(pkg.related(&main, rel)?.into_iter().map(|(_, p)| p).find(|p| pkg.has(p)))
}

// Origin-only edits, such as accepting a row insertion or a formatting
// change, are invisible to the model's PartialEq.
pub(crate) fn unchanged(a: &[Block], b: &[Block]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| crate::view::same_block(x, y))
}

/// Writes headers and footers whose blocks differ from `before` back into their parts.
pub fn write_headers(doc: &Document, pkg: &mut Package, stories: &[Story], before: &[Story]) -> Result<()> {
    for s in stories {
        if before.iter().any(|b| b.part == s.part && unchanged(&b.blocks, &s.blocks)) || !pkg.has(&s.part) {
            continue;
        }
        let mut xml = pkg.xml(&s.part)?;
        xml.root.children = write_blocks(doc, pkg, &s.part, &non_empty(&s.blocks))?.into_iter().map(Node::Element).collect();
        crate::revisions::unique_ids(&mut xml.root);
        declare_para_ids(&mut xml.root);
        let media = pkg.content_type(&s.part).unwrap_or(types::XML).to_string();
        pkg.put_xml(&s.part, &xml, &media);
    }
    Ok(())
}

/// A header, footer, note or comment must have a paragraph.
fn non_empty(blocks: &[Block]) -> Vec<Block> {
    if blocks.is_empty() {
        vec![Block::Paragraph(Default::default())]
    } else {
        blocks.to_vec()
    }
}

fn notes_part(kind: NoteKind) -> (&'static str, &'static str) {
    match kind {
        NoteKind::Footnote => (FOOTNOTES, "footnote"),
        NoteKind::Endnote => (ENDNOTES, "endnote"),
    }
}

/// The highest id in the file's footnotes or endnotes part, the separators' included.
pub(crate) fn last_note_id(doc: &Document, kind: NoteKind) -> i64 {
    let (rel, local) = notes_part(kind);
    let part = related_part(doc, rel).ok().flatten();
    let Some(xml) = part.and_then(|p| doc.package.as_ref()?.xml_shared(&p).ok()) else { return 0 };
    let mut last = 0;
    for n in xml.root.children_named(ns::W, local) {
        last = last.max(n.attr_ns(ns::W, "id").and_then(|id| id.parse().ok()).unwrap_or(0));
    }
    last
}

/// A new notes part holding what Word needs before the first note: the line above a page's
/// notes, and the one above a note that goes on from the page before. The settings name both.
fn new_notes(pkg: &mut Package, main: &str, kind: NoteKind) -> Result<String> {
    let (rel, local) = notes_part(kind);
    let mut root = Element::new(ns::W, rel);
    root.declare(Some("w"), ns::W);
    root.declare(Some("r"), ns::R);
    let mut pr = Element::new(ns::W, &format!("{local}Pr"));
    for (id, name) in [("-1", "separator"), ("0", "continuationSeparator")] {
        let spacing = Element::new(ns::W, "spacing").with_attr(ns::W, "after", "0").with_attr(ns::W, "line", "240");
        let ppr = Element::new(ns::W, "pPr").with_child(spacing.with_attr(ns::W, "lineRule", "auto"));
        let run = Element::new(ns::W, "r").with_child(Element::new(ns::W, name));
        root.push(
            Element::new(ns::W, local)
                .with_attr(ns::W, "type", name)
                .with_attr(ns::W, "id", id)
                .with_child(Element::new(ns::W, "p").with_child(ppr).with_child(run)),
        );
        pr.push(Element::new(ns::W, local).with_attr(ns::W, "id", id));
    }
    let part = format!("word/{rel}.xml");
    let media = format!("application/vnd.openxmlformats-officedocument.wordprocessingml.{rel}+xml");
    pkg.put_xml(&part, &XmlDoc::new(root), &media);
    pkg.relate(main, rel, &part)?;
    crate::edit_settings(pkg, main, &mut |settings| {
        // Number formats the document sets stay.
        if let Some(set) = settings.child(ns::W, &pr.local) {
            let mut kept = set.clone();
            kept.remove_children(ns::W, local);
            kept.children.append(&mut pr.children);
            pr.children = kept.children;
        }
        crate::place_setting(settings, pr.clone());
    })?;
    Ok(part)
}

/// Writes notes whose text or id changed back into their parts, in the order of their ids. A
/// note made here is written once the text references it. `notes` starts with those `before`
/// has, in the same order.
pub fn write_notes(doc: &Document, pkg: &mut Package, notes: &[Note], before: &[Note]) -> Result<()> {
    let main = pkg.main_part()?;
    for kind in [NoteKind::Footnote, NoteKind::Endnote] {
        let (rel, local) = notes_part(kind);
        let made_here = notes.iter().skip(before.len()).any(|n| n.kind == kind);
        let referenced = if made_here { crate::view::notes::referenced(crate::blocks(doc), kind) } else { Vec::new() };
        // Each with the note it was read as, in the order of their ids.
        let mut mine: Vec<(&Note, Option<&Note>)> = Vec::new();
        let mut same = true;
        for (i, n) in notes.iter().enumerate() {
            let was = before.get(i);
            if n.kind != kind || was.is_none() && !referenced.contains(&n.id) {
                continue;
            }
            same &= was.is_some_and(|b| b.id == n.id && unchanged(&b.blocks, &n.blocks));
            let rank = crate::view::notes::id_rank(&n.id);
            mine.insert(mine.partition_point(|(m, _)| crate::view::notes::id_rank(&m.id) <= rank), (n, was));
        }
        if same {
            continue;
        }
        let part = match pkg.related(&main, rel)?.into_iter().next() {
            Some((_, part)) if pkg.has(&part) => part,
            _ => new_notes(pkg, &main, kind)?,
        };
        let mut xml = pkg.xml(&part)?;
        // Out of the part under the ids they were read with, and back in under their own.
        let mut written = Vec::with_capacity(mine.len());
        for (note, was) in mine {
            let is_it =
                |n: &Node| matches!((n, was), (Node::Element(e), Some(b)) if e.is(ns::W, local) && e.attr_ns(ns::W, "id") == Some(&b.id));
            let mut el = match xml.root.children.iter().position(is_it).map(|i| xml.root.children.remove(i)) {
                Some(Node::Element(e)) => e,
                _ => Element::new(ns::W, local),
            };
            el.set_attr(ns::W, "id", &note.id);
            if !was.is_some_and(|b| unchanged(&b.blocks, &note.blocks)) {
                el.children = write_blocks(doc, pkg, &part, &non_empty(&note.blocks))?.into_iter().map(Node::Element).collect();
            }
            written.push(Node::Element(el));
        }
        xml.root.children.append(&mut written);
        crate::revisions::unique_ids(&mut xml.root);
        declare_para_ids(&mut xml.root);
        let media = pkg.content_type(&part).unwrap_or(types::XML).to_string();
        pkg.put_xml(&part, &xml, &media);
    }
    Ok(())
}

/// The highest id Word opens a file's notes with. With a higher one it says the file is damaged.
pub(crate) const MAX_NOTE_ID: i64 = 32_767;

/// The ids of the separators in a file's notes of one kind, which aren't among the notes.
pub(crate) fn separator_ids(root: &Element, kind: NoteKind) -> Vec<i64> {
    let typed = root.children_named(ns::W, notes_part(kind).1).filter(|n| n.attr_ns(ns::W, "type").is_some_and(|t| t != "normal"));
    typed.filter_map(|n| n.attr_ns(ns::W, "id")?.parse().ok()).collect()
}

/// Those of the file a document was opened from.
pub(crate) fn separators(doc: &Document, kind: NoteKind) -> Vec<i64> {
    let part = related_part(doc, notes_part(kind).0).ok().flatten();
    let xml = part.and_then(|p| doc.package.as_ref()?.xml_shared(&p).ok());
    // The ones a new part gets are below 1.
    xml.map(|x| separator_ids(&x.root, kind)).unwrap_or_default()
}

/// Gives a file's notes ids Word takes, if one is too high, in the order the text references them. Copies sharing a document
/// make notes with high ids, so that no two are the same, and go on knowing them by those. Nothing else in a file has a note's id.
pub fn lower_note_ids(pkg: &mut Package) -> Result<()> {
    let main = pkg.main_part()?;
    for kind in [NoteKind::Footnote, NoteKind::Endnote] {
        let (rel, local) = notes_part(kind);
        let Some((_, part)) = pkg.related(&main, rel)?.into_iter().next().filter(|(_, p)| pkg.has(p)) else { continue };
        let id = |e: &Element| e.attr_ns(ns::W, "id").map(str::to_string);
        let notes = pkg.xml_shared(&part)?;
        let too_high = |e: &Element| id(e).is_some_and(|id| id.parse().is_ok_and(|n: i64| n > MAX_NOTE_ID));
        if !notes.root.children_named(ns::W, local).any(too_high) {
            continue;
        }
        let separators = separator_ids(&notes.root, kind);
        let mut notes = pkg.xml(&part)?;
        let mut text = pkg.xml(&main)?;
        let reference = format!("{local}Reference");
        let mut order = Vec::new();
        each(&mut text.root, &reference, &mut |e| order.extend(id(e)));
        order.extend(notes.root.children_named(ns::W, local).filter_map(id));
        let mut free = (1..).filter(|n| !separators.contains(n));
        let mut new: std::collections::HashMap<String, i64> = Default::default();
        for id in order {
            if !id.parse().is_ok_and(|n| separators.contains(&n)) {
                new.entry(id).or_insert_with(|| free.next().unwrap());
            }
        }
        let renumber = |e: &mut Element| {
            if let Some(n) = id(e).and_then(|id| new.get(&id)) {
                e.set_attr(ns::W, "id", n.to_string());
            }
        };
        each(&mut text.root, &reference, &mut |e| renumber(e));
        notes.root.elements_mut().filter(|e| e.is(ns::W, local)).for_each(renumber);
        // LibreOffice pairs them with the references by their order. The separators' ids are the lowest.
        let rank = |n: &Node| match n {
            Node::Element(e) if e.is(ns::W, local) => id(e).and_then(|id| id.parse().ok()).unwrap_or(i64::MAX),
            _ => i64::MIN,
        };
        notes.root.children.sort_by_key(rank);
        for (part, xml) in [(&part, &notes), (&main, &text)] {
            let media = pkg.content_type(part).unwrap_or(types::XML).to_string();
            pkg.put_xml(part, xml, &media);
        }
    }
    Ok(())
}

/// Calls `f` with everything called `local` in some markup, in order.
fn each(el: &mut Element, local: &str, f: &mut dyn FnMut(&mut Element)) {
    if el.is(ns::W, local) {
        f(el);
    }
    el.elements_mut().for_each(|e| each(e, local, f));
}

/// Writes the comments if they changed, making the comments part if the document has none.
pub fn write_comments(doc: &Document, pkg: &mut Package, comments: &[Comment], before: &[Comment]) -> Result<()> {
    if comments == before {
        return Ok(());
    }
    let main = pkg.main_part()?;
    let part = pkg
        .related(&main, COMMENTS)?
        .into_iter()
        .next()
        .map(|(_, p)| p)
        .filter(|p| pkg.has(p))
        .unwrap_or_else(|| "word/comments.xml".to_string());
    let mut xml = if pkg.has(&part) {
        pkg.xml(&part)?
    } else {
        let mut root = Element::new(ns::W, "comments");
        root.declare(Some("w"), ns::W);
        XmlDoc::new(root)
    };
    // Comments as they were read keep their own element (and anything Word put on it).
    let mut kept: Vec<Element> = Vec::new();
    for c in comments {
        let mut el = xml
            .root
            .elements()
            .find(|e| e.is(ns::W, "comment") && e.attr_ns(ns::W, "id") == Some(c.id.as_str()))
            .cloned()
            .unwrap_or_else(|| Element::new(ns::W, "comment"));
        el.set_attr(ns::W, "id", &c.id);
        el.set_attr(ns::W, "author", &c.author);
        for (k, v) in [("initials", &c.initials), ("date", &c.date)] {
            match v {
                Some(v) => el.set_attr(ns::W, k, v),
                None => {
                    el.remove_attr(ns::W, k);
                }
            }
        }
        if !before.iter().any(|b| b.id == c.id && b.blocks == c.blocks) {
            el.children = write_blocks(doc, pkg, &part, &non_empty(&c.blocks))?.into_iter().map(Node::Element).collect();
        }
        kept.push(el);
    }
    xml.root.children = kept.into_iter().map(Node::Element).collect();
    pkg.put_xml(&part, &xml, COMMENTS_TYPE);
    pkg.relate(&main, COMMENTS, &part)?;
    Ok(())
}
