//! One paragraph's history across saved versions of the file (the app's version history keeps
//! whole files). A paragraph is the same paragraph in every version that has its Word paragraph
//! id (`w14:paraId`): Word gives every paragraph one, and saving here gives one to each paragraph
//! that has none, so a paragraph written in Writan can be followed too.
//!
//! What a paragraph says is summed up by [`para_hash`], which leaves out what saving can change
//! without changing the paragraph: how its text is split into runs, tracked-change ids and where
//! its pictures are stored.

use std::collections::HashSet;
use std::fmt::Write as _;

use office_core::model::{Block, Body, Image, Inline, Origin, Paragraph};
use office_core::xml::{ns, Element};
use office_engine::edit::{self, Edit};
use office_engine::pos::{self, Path, Pos, Selection};
use office_engine::text;

use super::{StoryId, WordView};

/// Word reads paragraph ids below 0x80000000.
const ID_LIMIT: u32 = 0x8000_0000;

/// A paragraph's Word id, if it has one.
pub fn para_id(p: &Paragraph) -> Option<&str> {
    p.origin.get()?.attr_ns(ns::W14, "paraId")
}

fn fnv(h: &mut u64, bytes: &[u8]) {
    for b in bytes {
        *h ^= *b as u64;
        *h = h.wrapping_mul(0x100_0000_01b3);
    }
}

/// What a paragraph says, as a number: equal for paragraphs that read and look the same.
pub fn para_hash(p: &Paragraph) -> u64 {
    let mut out = String::new();
    let _ = write!(out, "{}|{}|", serde_json::to_string(&p.props).unwrap_or_default(), serde_json::to_string(&p.mark).unwrap_or_default());
    // Runs that look the same are one run: a save may split or join them.
    let mut last: Option<String> = None;
    for inline in &p.content {
        match inline {
            Inline::Text(r) => {
                let tracked = |c: &Option<Box<office_core::model::Change>>| c.as_ref().map(|c| (c.author.clone(), c.date.clone()));
                let look = serde_json::to_string(&(&r.props, &r.link, tracked(&r.tracked.inserted), tracked(&r.tracked.deleted)))
                    .unwrap_or_default();
                if last.as_deref() != Some(look.as_str()) {
                    let _ = write!(out, "\u{1}{look}\u{2}");
                    last = Some(look);
                }
                out.push_str(&r.text);
                continue;
            }
            Inline::Break { kind, .. } => {
                let _ = write!(out, "\u{3}{kind:?}");
            }
            // Where a picture's bytes are kept changes when it's saved; what it shows doesn't.
            Inline::Image(Image { width, height, name, description, .. }) => {
                let _ = write!(out, "\u{3}img{}x{}{name}{description:?}", width.0, height.0);
            }
            // Fields, bookmarks and equations: what they say. Their ids can be renumbered.
            Inline::Raw { xml } => {
                let _ = write!(out, "\u{3}{}:{}", xml.local, xml.text());
            }
        }
        last = None;
    }
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    fnv(&mut h, out.as_bytes());
    h
}

/// Every body paragraph (table cells included) in reading order, with its path.
fn body_paras(blocks: &[Block]) -> Vec<(Path, &Paragraph)> {
    let mut out = Vec::new();
    let mut at = pos::story_start(blocks).map(|p| p.path);
    while let Some(path) = at {
        if let Some(p) = pos::para(blocks, &path) {
            out.push((path.clone(), p));
        }
        at = pos::next_para(blocks, &path);
    }
    out
}

fn body(doc: &office_core::Document) -> &[Block] {
    match &doc.body {
        Body::Flow { blocks } => blocks,
        _ => &[],
    }
}

/// `(paraId, hash)` for each body paragraph of the Word file `bytes` that has an id.
pub fn paragraph_states(bytes: &[u8]) -> office_core::Result<Vec<(String, u64)>> {
    let v = WordView::open(bytes)?;
    Ok(v.paragraph_states())
}

/// The paragraph with Word id `id` in the Word file `bytes`, and the document it's in.
fn paragraph_in(bytes: &[u8], id: &str) -> office_core::Result<Option<(WordView, Path)>> {
    let v = WordView::open(bytes)?;
    let path = v.para_path(id);
    Ok(path.map(|p| (v, p)))
}

/// The text of the paragraph with Word id `id` in the Word file `bytes`, U+FFFC for each picture
/// or other object, or `None` if that version hasn't got it.
pub fn paragraph_text(bytes: &[u8], id: &str) -> office_core::Result<Option<String>> {
    Ok(paragraph_in(bytes, id)?.and_then(|(v, path)| pos::para(v.blocks(StoryId::Body), &path).map(|p| text::flat(p).text)))
}

/// Why a paragraph couldn't be restored.
#[derive(Debug, PartialEq)]
pub enum RestoreError {
    /// That version hasn't got the paragraph.
    NotInVersion,
    /// The document hasn't got it any more.
    NotInDocument,
    /// It has a chart, an embedded object or something else kept in a part of its own.
    HasParts,
}

/// One unit of a paragraph's flat text, for finding what two versions of it have in common.
#[derive(PartialEq)]
enum Unit<'a> {
    Char(char, &'a office_core::model::RunProps, &'a Option<Box<office_core::model::Link>>),
    Other(&'a Inline),
}

/// Each unit of `p`'s flat text and its length in bytes.
fn units(p: &Paragraph) -> Vec<(Unit<'_>, u32)> {
    let mut out = Vec::new();
    for inline in &p.content {
        match inline {
            Inline::Text(r) => out.extend(r.text.chars().map(|c| (Unit::Char(c, &r.props, &r.link), c.len_utf8() as u32))),
            other => out.push((Unit::Other(other), text::inline_len(other))),
        }
    }
    out
}

impl WordView {
    /// Gives each body paragraph without a Word paragraph id, or with the id of one before it, an
    /// id of its own. Saved with the file, it lets version history follow the paragraph. Ids
    /// aren't content: this changes nothing that undo or a shared copy sees.
    pub fn assign_para_ids(&mut self) {
        let Body::Flow { blocks } = &mut self.doc.body else { return };
        let mut taken: HashSet<String> = HashSet::new();
        let mut missing = 0usize;
        for_each_para(blocks, &mut |p| match para_id(p) {
            Some(id) if taken.insert(id.to_string()) => {}
            _ => missing += 1,
        });
        if missing == 0 {
            return;
        }
        let mut seen: HashSet<String> = HashSet::new();
        let mut index: u64 = 0;
        let mut n: u64 = 0;
        for_each_para(blocks, &mut |p| {
            index += 1;
            if let Some(id) = para_id(p) {
                if seen.insert(id.to_string()) {
                    return;
                }
            }
            // Made from what the paragraph says and where it is, so the copies of a shared
            // document give it the same id.
            let mut h: u64 = 0xcbf2_9ce4_8422_2325;
            fnv(&mut h, &index.to_le_bytes());
            fnv(&mut h, text::flat(p).text.as_bytes());
            let id = loop {
                n += 1;
                fnv(&mut h, &n.to_le_bytes());
                let id = format!("{:08X}", (h as u32) % (ID_LIMIT - 1) + 1);
                if !taken.contains(&id) {
                    break id;
                }
            };
            taken.insert(id.clone());
            seen.insert(id.clone());
            let mut el = p.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "p"));
            el.set_attr(ns::W14, "paraId", id);
            p.origin = Origin::new(el);
        });
    }

    /// Whether the body is being edited (not a header, footer or note).
    pub fn in_body(&self) -> bool {
        self.story == StoryId::Body
    }

    /// `(paraId, hash)` for each body paragraph that has an id, in reading order.
    pub fn paragraph_states(&self) -> Vec<(String, u64)> {
        body_paras(body(&self.doc)).into_iter().filter_map(|(_, p)| para_id(p).map(|id| (id.to_string(), para_hash(p)))).collect()
    }

    /// Where the body paragraph with Word id `id` is.
    pub fn para_path(&self, id: &str) -> Option<Path> {
        body_paras(body(&self.doc)).into_iter().find(|(_, p)| para_id(p) == Some(id)).map(|(path, _)| path)
    }

    /// Puts back the paragraph with Word id `id` as it is in the Word file `version`, leaving the
    /// rest of the document as it is. It's one change, which undo takes back; with tracking on,
    /// the text it takes out and puts in is tracked. Returns whether anything changed.
    pub fn restore_paragraph(&mut self, version: &[u8], id: &str) -> Result<bool, RestoreError> {
        let (old_view, old_path) = paragraph_in(version, id).ok().flatten().ok_or(RestoreError::NotInVersion)?;
        let old = pos::para(old_view.blocks(StoryId::Body), &old_path).ok_or(RestoreError::NotInVersion)?;
        self.exit_header_footer();
        self.pending = None;
        let path = self.para_path(id).ok_or(RestoreError::NotInDocument)?;
        let now = pos::para(self.blocks(StoryId::Body), &path).ok_or(RestoreError::NotInDocument)?.clone();

        // Only what differs is replaced, so tracked changes show just that.
        let (a, b) = (units(&now), units(old));
        let prefix = a.iter().zip(&b).take_while(|(x, y)| x.0 == y.0).count();
        let suffix = a[prefix..].iter().rev().zip(b[prefix..].iter().rev()).take_while(|(x, y)| x.0 == y.0).count();
        let bytes = |u: &[(Unit, u32)]| u.iter().map(|(_, n)| n).sum::<u32>();
        let (now_from, now_to) = (bytes(&a[..prefix]), bytes(&a[..a.len() - suffix]));
        let (old_from, old_to) = (bytes(&b[..prefix]), bytes(&b[..b.len() - suffix]));
        let text_same = prefix == a.len() && prefix == b.len();
        let props_same = now.props == old.props && now.mark == old.mark;
        if text_same && props_same {
            return Ok(false);
        }

        // What goes in, as the version had it. A copy from JSON, like a paste: the markup it was
        // read from belongs to the version's file.
        let mut middle = Paragraph { content: text::slice(old, old_from, old_to), ..Default::default() };
        if middle.content.iter().any(|i| matches!(i, Inline::Raw { xml } if office_core::formats::common::names_parts(xml))) {
            return Err(RestoreError::HasParts);
        }
        middle = serde_json::from_value(serde_json::to_value(&middle).unwrap_or_default()).unwrap_or_default();
        let mut blocks = vec![Block::Paragraph(middle)];
        Self::without_changes(&mut blocks);
        let Some(Block::Paragraph(mut middle)) = blocks.pop() else { return Ok(false) };
        // Pictures the document doesn't have come from the version.
        for inline in &mut middle.content {
            if let Inline::Image(image) = inline {
                let same = match (self.doc.media_bytes(&image.media), old_view.doc.media_bytes(&image.media)) {
                    (Ok(here), Ok(there)) => here == there,
                    _ => false,
                };
                if !same {
                    let Ok(bytes) = old_view.doc.media_bytes(&image.media) else { return Err(RestoreError::HasParts) };
                    let kind = old_view.doc.media(&image.media).map(|m| m.content_type.clone()).unwrap_or_default();
                    image.media = self.add_media(&kind, bytes);
                }
            }
        }

        self.begin_group();
        if !text_same {
            let sel = Selection { anchor: Pos::new(path.clone(), now_from), focus: Pos::new(path.clone(), now_to) };
            self.sel = sel.clone();
            if middle.content.is_empty() {
                let e = self.delete_sel(&sel);
                self.apply_restore_edit(e);
            } else {
                self.paste_inline(middle);
            }
        }
        if !props_same {
            let (props, mark) = (old.props.clone(), old.mark.clone());
            let root = self.blocks_mut(StoryId::Body);
            if let Some(s) = edit::change_para(root, &path, |p| {
                p.props = props;
                p.mark = mark;
            }) {
                self.record(vec![s], None, None);
            }
        }
        self.end_group();
        Ok(true)
    }

    fn apply_restore_edit(&mut self, e: Edit) {
        if !(e.splices.is_empty() && e.selection.is_none()) {
            self.record(e.splices, e.selection, None);
        }
    }
}

/// Calls `f` on every paragraph in `blocks`, in reading order, table cells included.
fn for_each_para(blocks: &mut [Block], f: &mut dyn FnMut(&mut Paragraph)) {
    for b in blocks {
        match b {
            Block::Paragraph(p) => f(p),
            Block::Table(t) => {
                for row in &mut t.rows {
                    for cell in &mut row.cells {
                        for_each_para(&mut cell.blocks, f);
                    }
                }
            }
            Block::Raw { .. } => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use office_core::model::{Block, Body, Document, Paragraph};
    use office_core::{Compiler, Kind};
    use office_engine::pos::{Path, Pos, Selection};

    use super::*;
    use crate::Words;

    fn doc_bytes(paras: &[&str]) -> Vec<u8> {
        let mut doc = Document::new(Kind::Word);
        doc.body = Body::Flow { blocks: paras.iter().map(|t| Block::Paragraph(Paragraph::text(*t))).collect() };
        Compiler::new().with_layer(Words).write(&doc, Kind::Word).unwrap()
    }

    fn texts(v: &WordView) -> Vec<String> {
        v.body().iter().map(|b| if let Block::Paragraph(p) = b { text::flat(p).text } else { "[block]".into() }).collect()
    }

    fn select(v: &mut WordView, block: u32, from: u32, to: u32) {
        v.set_selection(Selection { anchor: Pos::new(Path::top(block), from), focus: Pos::new(Path::top(block), to) });
    }

    /// A document saved twice: "We open in May." then, after an edit, "We open in June.".
    fn two_versions() -> (WordView, Vec<u8>, Vec<u8>, String) {
        let mut v = WordView::open(&doc_bytes(&["Plan", "We open in May.", "Bring snacks."])).unwrap();
        let first = v.save().unwrap();
        let id = v.paragraph_states()[1].0.clone();
        select(&mut v, 1, 11, 14);
        v.insert_text("June");
        let second = v.save().unwrap();
        (v, first, second, id)
    }

    #[test]
    fn saving_gives_every_paragraph_an_id_that_stays() {
        let mut v = WordView::open(&doc_bytes(&["One", "Two", "Three"])).unwrap();
        assert!(v.paragraph_states().is_empty(), "a new document's paragraphs have no ids yet");
        let saved = v.save().unwrap();
        let ids: Vec<_> = v.paragraph_states().into_iter().map(|(id, _)| id).collect();
        assert_eq!(ids.len(), 3);
        assert_eq!(ids.iter().collect::<HashSet<_>>().len(), 3, "each id is its own");
        assert!(ids.iter().all(|id| id.len() == 8 && u32::from_str_radix(id, 16).unwrap() < ID_LIMIT));
        // The file has them, declared the way Word declares them, and reading it back keeps them.
        let xml = String::from_utf8(office_core::opc::Package::read(&saved).unwrap().part("word/document.xml").unwrap().to_vec()).unwrap();
        assert!(xml.contains(&format!(r#"w14:paraId="{}""#, ids[0])), "{xml}");
        assert!(xml.contains("mc:Ignorable=\"w14\""), "{xml}");
        let read: Vec<_> = paragraph_states(&saved).unwrap().into_iter().map(|(id, _)| id).collect();
        assert_eq!(read, ids);
        // Saving again changes none of them.
        let again: Vec<_> = paragraph_states(&v.save().unwrap()).unwrap().into_iter().map(|(id, _)| id).collect();
        assert_eq!(again, ids);
    }

    #[test]
    fn a_split_paragraph_gets_an_id_of_its_own() {
        let mut v = WordView::open(&doc_bytes(&["Hello world"])).unwrap();
        v.save().unwrap();
        v.set_selection(Selection::caret(Pos::new(Path::top(0), 5)));
        v.enter();
        // As if both halves had kept the first's markup.
        let first = v.body()[0].clone();
        if let (Block::Paragraph(a), Block::Paragraph(b)) = (&first, &mut v.blocks_mut(StoryId::Body)[1]) {
            b.origin = a.origin.clone();
        }
        v.assign_para_ids();
        let states = v.paragraph_states();
        assert_eq!(states.len(), 2);
        assert_ne!(states[0].0, states[1].0);
    }

    #[test]
    fn a_paragraph_reads_the_same_after_a_save() {
        let (v, _, second, _) = two_versions();
        assert_eq!(paragraph_states(&second).unwrap(), v.paragraph_states(), "saving changes no paragraph's hash");
    }

    #[test]
    fn versions_tell_which_paragraph_changed() {
        let (_, first, second, id) = two_versions();
        let a = paragraph_states(&first).unwrap();
        let b = paragraph_states(&second).unwrap();
        let changed: Vec<_> = a.iter().zip(&b).filter(|(x, y)| x.1 != y.1).map(|(x, _)| x.0.clone()).collect();
        assert_eq!(changed, std::slice::from_ref(&id));
        assert_eq!(paragraph_text(&first, &id).unwrap().as_deref(), Some("We open in May."));
        assert_eq!(paragraph_text(&first, "7FFFFFFF").unwrap(), None);
    }

    #[test]
    fn restoring_a_paragraph_leaves_the_rest_and_undo_takes_it_back() {
        let (mut v, first, _, id) = two_versions();
        // Something else changes after; restoring the paragraph keeps it.
        select(&mut v, 2, 0, 5);
        v.insert_text("Pack");
        assert_eq!(v.restore_paragraph(&first, &id), Ok(true));
        assert_eq!(texts(&v), ["Plan", "We open in May.", "Pack snacks."]);
        assert!(v.undo());
        assert_eq!(texts(&v), ["Plan", "We open in June.", "Pack snacks."]);
        assert!(v.redo());
        assert_eq!(texts(&v), ["Plan", "We open in May.", "Pack snacks."]);
        // Already as it was: nothing to do.
        assert_eq!(v.restore_paragraph(&first, &id), Ok(false));
    }

    #[test]
    fn restoring_with_tracking_on_tracks_only_what_differs() {
        let (mut v, first, _, id) = two_versions();
        v.set_tracking(true);
        v.set_author("Ann");
        v.set_now("2026-12-01T09:30:00Z");
        assert_eq!(v.restore_paragraph(&first, &id), Ok(true));
        let Block::Paragraph(p) = &v.body()[1] else { panic!() };
        let marked: String = p
            .runs()
            .map(|r| match (&r.tracked.inserted, &r.tracked.deleted) {
                (_, Some(_)) => format!("[-{}]", r.text),
                (Some(_), None) => format!("[+{}]", r.text),
                _ => r.text.clone(),
            })
            .collect();
        assert_eq!(marked, "We open in [-June][+May].");
    }

    #[test]
    fn restoring_brings_back_paragraph_formatting() {
        let mut v = WordView::open(&doc_bytes(&["Title", "Body"])).unwrap();
        let first = v.save().unwrap();
        let id = v.paragraph_states()[0].0.clone();
        v.set_selection(Selection::caret(Pos::new(Path::top(0), 2)));
        v.align("center");
        assert_eq!(v.restore_paragraph(&first, &id), Ok(true));
        let Block::Paragraph(p) = &v.body()[0] else { panic!() };
        assert_eq!(p.props.align, None);
    }

    #[test]
    fn a_paragraph_a_version_or_the_document_lacks_cant_be_restored() {
        let (mut v, first, _, id) = two_versions();
        assert_eq!(v.restore_paragraph(&first, "7FFFFFFF"), Err(RestoreError::NotInVersion));
        select(&mut v, 1, 0, 0);
        let all = Selection { anchor: Pos::new(Path::top(0), 4), focus: Pos::new(Path::top(1), 16) };
        v.set_selection(all);
        v.backspace(false);
        assert_eq!(v.restore_paragraph(&first, &id), Err(RestoreError::NotInDocument));
    }
}
