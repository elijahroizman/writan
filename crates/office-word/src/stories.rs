//! The document's other stories: headers and footers, footnotes and endnotes, and comments.
//! Each is read into the core's blocks, so the same model (and the same editing) covers
//! them, and written back when it changes.

use office_core::formats::docx::{read_blocks_in, write_blocks};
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
    /// The comment this one answers, by id (commentsExtended.xml's paraIdParent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// The thread is resolved (commentsExtended.xml's done).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub done: bool,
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
pub const COMMENTS_EX: &str = "commentsExtended";
const COMMENTS_EX_TYPE: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.commentsExtended+xml";

/// The `w14:paraId` of a comment element's last paragraph, which threads it.
fn last_para_id(el: &Element) -> Option<String> {
    el.elements().filter(|e| e.is(ns::W, "p")).last()?.attr_ns(ns::W14, "paraId").map(str::to_string)
}

/// A paragraph id for a comment that has none, from its id, below 0x80000000 as Word wants,
/// and unlike any in `taken`.
fn comment_para_id(id: &str, taken: &std::collections::HashSet<String>) -> String {
    let mut h: u32 = 0x811c_9dc5;
    for b in format!("comment:{id}").bytes() {
        h = (h ^ b as u32).wrapping_mul(0x0100_0193);
    }
    loop {
        let out = format!("{:08X}", h % 0x7fff_fffe + 1);
        if !taken.contains(&out) {
            return out;
        }
        h = h.wrapping_mul(0x0100_0193).wrapping_add(1);
    }
}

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
    // commentsExtended.xml: which comment answers which, and which threads are done.
    let mut ex = std::collections::HashMap::new();
    if let Some(ex_part) = related_part(doc, COMMENTS_EX)? {
        let ex_xml = doc.package.as_ref().unwrap().xml(&ex_part)?;
        for c in ex_xml.root.children_named(ns::W15, "commentEx") {
            if let Some(id) = c.attr_ns(ns::W15, "paraId") {
                let parent = c.attr_ns(ns::W15, "paraIdParent").map(str::to_string);
                ex.insert(id.to_string(), (parent, c.attr_ns(ns::W15, "done") == Some("1")));
            }
        }
    }
    let mut out = Vec::new();
    let mut para_ids = Vec::new();
    for c in xml.root.children_named(ns::W, "comment") {
        let attr = |k: &str| c.attr_ns(ns::W, k).map(str::to_string);
        let Some(id) = attr("id") else { continue };
        para_ids.push(last_para_id(c));
        out.push(Comment {
            id,
            author: attr("author").unwrap_or_default(),
            initials: attr("initials"),
            date: attr("date"),
            blocks: read_blocks_in(doc, &part, c)?,
            parent: None,
            done: false,
        });
    }
    let by_para: std::collections::HashMap<&str, String> =
        para_ids.iter().zip(&out).filter_map(|(p, c)| Some((p.as_deref()?, c.id.clone()))).collect();
    let mut threaded = Vec::with_capacity(out.len());
    for (c, p) in out.iter().zip(&para_ids) {
        let Some((parent, done)) = p.as_deref().and_then(|p| ex.get(p)) else {
            threaded.push((None, false));
            continue;
        };
        let parent = parent.as_deref().and_then(|p| by_para.get(p)).filter(|id| **id != c.id).cloned();
        threaded.push((parent, *done));
    }
    for (c, (parent, done)) in out.iter_mut().zip(threaded) {
        c.parent = parent;
        c.done = done;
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
fn unchanged(a: &[Block], b: &[Block]) -> bool {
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

/// Writes notes whose blocks changed back into their parts.
pub fn write_notes(doc: &Document, pkg: &mut Package, notes: &[Note], before: &[Note]) -> Result<()> {
    let main = pkg.main_part()?;
    for (kind, rel, local) in [(NoteKind::Footnote, FOOTNOTES, "footnote"), (NoteKind::Endnote, ENDNOTES, "endnote")] {
        let changed: Vec<&Note> = notes
            .iter()
            .filter(|n| n.kind == kind && !before.iter().any(|b| b.kind == kind && b.id == n.id && unchanged(&b.blocks, &n.blocks)))
            .collect();
        if changed.is_empty() {
            continue;
        }
        let Some((_, part)) = pkg.related(&main, rel)?.into_iter().next() else { continue };
        let mut xml = pkg.xml(&part)?;
        for note in changed {
            let els = write_blocks(doc, pkg, &part, &non_empty(&note.blocks))?;
            if let Some(el) = xml.root.elements_mut().find(|e| e.is(ns::W, local) && e.attr_ns(ns::W, "id") == Some(note.id.as_str())) {
                el.children = els.into_iter().map(Node::Element).collect();
            }
        }
        crate::revisions::unique_ids(&mut xml.root);
        let media = pkg.content_type(&part).unwrap_or(types::XML).to_string();
        pkg.put_xml(&part, &xml, &media);
    }
    Ok(())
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
    // Threads and resolved comments go in commentsExtended.xml, keyed by each comment's last
    // paragraph id. Give a comment without one an id first.
    let ex_part = pkg.related(&main, COMMENTS_EX)?.into_iter().next().map(|(_, p)| p).filter(|p| pkg.has(p));
    let threaded = comments.iter().any(|c| c.parent.is_some() || c.done);
    if threaded || ex_part.is_some() {
        let mut taken: std::collections::HashSet<String> = kept.iter().filter_map(last_para_id).collect();
        let mut para_of = std::collections::HashMap::new();
        for (c, el) in comments.iter().zip(kept.iter_mut()) {
            if el.elements().all(|e| !e.is(ns::W, "p")) {
                el.children.push(Node::Element(Element::new(ns::W, "p")));
            }
            let id = match last_para_id(el) {
                Some(id) => id,
                None => {
                    let id = comment_para_id(&c.id, &taken);
                    taken.insert(id.clone());
                    if let Some(p) = el.elements_mut().filter(|e| e.is(ns::W, "p")).last() {
                        p.set_attr(ns::W14, "paraId", &id);
                    }
                    id
                }
            };
            para_of.insert(c.id.clone(), id);
        }
        xml.root.declare(Some("w14"), ns::W14);
        let part = ex_part.unwrap_or_else(|| "word/commentsExtended.xml".to_string());
        let mut root = Element::new(ns::W15, "commentsEx");
        root.declare(Some("w15"), ns::W15);
        for c in comments {
            let mut ex = Element::new(ns::W15, "commentEx").with_attr(ns::W15, "paraId", &para_of[&c.id]);
            if let Some(parent) = c.parent.as_ref().and_then(|p| para_of.get(p)) {
                ex.set_attr(ns::W15, "paraIdParent", parent);
            }
            ex.set_attr(ns::W15, "done", if c.done { "1" } else { "0" });
            root.children.push(Node::Element(ex));
        }
        pkg.put_xml(&part, &XmlDoc::new(root), COMMENTS_EX_TYPE);
        pkg.relate(&main, COMMENTS_EX, &part)?;
    }
    xml.root.children = kept.into_iter().map(Node::Element).collect();
    pkg.put_xml(&part, &xml, COMMENTS_TYPE);
    pkg.relate(&main, COMMENTS, &part)?;
    Ok(())
}
