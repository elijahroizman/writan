//! One paragraph's history across saved versions of the file (the app's version history keeps
//! whole files). A paragraph is the same paragraph in every version that has its Word paragraph
//! id (`w14:paraId`): Word gives every paragraph one, and saving here gives one to each paragraph
//! that has none, so a paragraph written in Writan can be followed too.
//!
//! What a paragraph says is summed up by [`para_hash`], which leaves out what saving can change
//! without changing the paragraph: how its text is split into runs, tracked-change ids and where
//! its pictures are stored.

use std::borrow::Cow;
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

/// The list a paragraph is in by its own markup (Word's `w:numPr`): the list's id and level.
fn list(p: &Paragraph) -> Option<(Option<&str>, Option<&str>)> {
    let num = p.origin.get()?.path(ns::W, &["pPr", "numPr"])?;
    let val = |name: &str| num.child(ns::W, name).and_then(|e| e.attr_ns(ns::W, "val"));
    Some((val("numId"), val("ilvl")))
}

type Ids = HashSet<u32, office_engine::FxBuildHasher>;

// Only these strings can collide with generated ids. Word ids compare byte for byte,
// so an imported lowercase spelling must stay distinct from its uppercase counterpart.
fn generated_id(id: &str) -> Option<u32> {
    if id.len() != 8 {
        return None;
    }
    id.bytes().try_fold(0, |n, b| {
        let digit = match b {
            b'0'..=b'9' => b - b'0',
            b'A'..=b'F' => b - b'A' + 10,
            _ => return None,
        };
        Some(n << 4 | u32::from(digit))
    })
}

fn id_text(p: &Paragraph) -> Cow<'_, str> {
    match p.content.as_slice() {
        [] => Cow::Borrowed(""),
        [Inline::Text(r)] => Cow::Borrowed(&r.text),
        _ => Cow::Owned(text::flat(p).text),
    }
}

/// A new paragraph id, made from where the paragraph is and what it says, so the copies of a
/// shared document make the same one, and none of `taken`. `salt` is for one only made in one story or
/// by one copy ([`WordView::id_salt`]), or 0.
fn new_id(place: &[u32], salt: u32, text: &str, taken: &mut Ids) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for n in place {
        fnv(&mut h, &n.to_le_bytes());
    }
    if salt != 0 {
        fnv(&mut h, &salt.to_le_bytes());
    }
    fnv(&mut h, text.as_bytes());
    loop {
        fnv(&mut h, b"+");
        let id = (h as u32) % (ID_LIMIT - 1) + 1;
        if taken.insert(id) {
            return format!("{id:08X}");
        }
    }
}

/// `p` with Word paragraph id `id`.
fn set_id(p: &mut Paragraph, id: &str) {
    let mut el = p.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "p"));
    el.set_attr(ns::W14, "paraId", id);
    p.origin = Origin::new(el);
}

fn fnv(h: &mut u64, bytes: &[u8]) {
    for b in bytes {
        *h ^= *b as u64;
        *h = h.wrapping_mul(0x100_0000_01b3);
    }
}

/// Enter in front of a paragraph's text puts an empty one above it: the id stays with the text, so
/// undo, comments and AI agents find what they mean.
fn keep_id_with_text(s: &mut office_engine::edit::Splice, blocks: &mut Vec<Block>) {
    let ([Block::Paragraph(was)], [Block::Paragraph(above), Block::Paragraph(text)]) = (&s.removed[..], &mut s.inserted[..]) else {
        return;
    };
    let Some(id) = para_id(was).filter(|id| para_id(above) == Some(*id)).map(str::to_string) else { return };
    if text::len(above) > 0 || text::len(text) == 0 || para_id(text).is_some() {
        return;
    }
    set_id(text, &id);
    if let Some(mut el) = above.origin.get().cloned() {
        el.remove_attr(ns::W14, "paraId");
        above.origin = Origin::new(el);
    }
    // The document may be past this splice already: only the ids move.
    let list = office_engine::pos::blocks_at_mut(blocks, &s.container);
    for (b, new) in list.into_iter().flat_map(|l| l.iter_mut().skip(s.index as usize)).zip([&*above, &*text]) {
        let Block::Paragraph(p) = b else { continue };
        match (para_id(new), p.origin.get().cloned()) {
            (Some(id), _) => set_id(p, id),
            (None, Some(mut el)) => {
                el.remove_attr(ns::W14, "paraId");
                p.origin = Origin::new(el);
            }
            (None, None) => {}
        }
    }
}

/// A paragraph a splice before it in the same edit put in and gave an id goes by that id in this
/// one too: undo finds it by its id.
fn known_ids(before: &[office_engine::edit::Splice], s: &mut office_engine::edit::Splice) {
    for (i, b) in s.removed.iter_mut().enumerate() {
        let Block::Paragraph(p) = b else { continue };
        if para_id(p).is_some() {
            continue;
        }
        let at = s.index as usize + i;
        let made =
            before.iter().rev().filter(|e| e.container == s.container).find_map(|e| e.inserted.get(at.checked_sub(e.index as usize)?));
        if let Some(Block::Paragraph(made)) = made {
            if let Some(id) = para_id(made).filter(|_| id_text(made) == id_text(p)) {
                set_id(p, id);
            }
        }
    }
}

/// What a paragraph says, as a number: equal for paragraphs that read and look the same.
pub fn para_hash(p: &Paragraph) -> u64 {
    let mut out = String::new();
    let _ = write!(
        out,
        "{}|{}|{:?}|",
        serde_json::to_string(&p.props).unwrap_or_default(),
        serde_json::to_string(&p.mark).unwrap_or_default(),
        list(p)
    );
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

/// Every paragraph of a story (table cells included) in reading order, with its path.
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
    /// A character, how it looks, its link, and whether it's tracked as inserted or deleted.
    Char(char, &'a office_core::model::RunProps, &'a Option<Box<office_core::model::Link>>, (bool, bool)),
    Other(&'a Inline),
}

/// Each unit of `p`'s flat text and its length in bytes.
fn units(p: &Paragraph) -> Vec<(Unit<'_>, u32)> {
    let mut out = Vec::new();
    for inline in &p.content {
        match inline {
            Inline::Text(r) => {
                let tracked = (r.tracked.inserted.is_some(), r.tracked.deleted.is_some());
                out.extend(r.text.chars().map(|c| (Unit::Char(c, &r.props, &r.link, tracked), c.len_utf8() as u32)))
            }
            other => out.push((Unit::Other(other), text::inline_len(other))),
        }
    }
    out
}

impl WordView {
    /// Gives each body paragraph without a Word paragraph id, or with the id of one before it, an
    /// id of its own. Saved with the file, it lets version history follow the paragraph. A
    /// document gets them when it opens (`from_document`) and new paragraphs when they're made
    /// (`give_new_paragraphs_ids`), so undo brings a paragraph back with its id; saving gives
    /// any still missing. Ids aren't content: this changes nothing undo or a shared copy sees.
    pub fn assign_para_ids(&mut self) {
        if let Body::Flow { blocks } = &mut self.doc.body {
            repair_ids(blocks, 0, Ids::default());
        }
    }

    /// [`WordView::assign_para_ids`] for a header, footer or note: when it's made here, and for all
    /// of them when sharing starts, since undo finds paragraphs by their ids then. One that's as
    /// the file has it still counts as that, and isn't written for its ids alone.
    pub(super) fn assign_story_ids(&mut self, story: StoryId, new: bool) {
        let salt = self.id_salt(story, None);
        let taken = if new { self.ids_in_part(story) } else { Ids::default() };
        let w = crate::word_mut(&mut self.doc);
        let (blocks, read) = match story {
            StoryId::Story(i) => (w.headers.get_mut(i).map(|s| &mut s.blocks), w.read.0.get_mut(i).map(|s| &mut s.blocks)),
            StoryId::Note(i) => (w.notes.get_mut(i).map(|n| &mut n.blocks), w.read.1.get_mut(i).map(|n| &mut n.blocks)),
            StoryId::Body | StoryId::Box(_) => return,
        };
        let Some(blocks) = blocks else { return };
        let read = read.filter(|r| crate::stories::unchanged(r, blocks));
        if repair_ids(blocks, salt, taken) {
            if let Some(read) = read {
                read.clone_from(blocks);
            }
        }
    }

    /// The ids in a story and, for a note, in the others of its kind: they're saved in one part, and a
    /// new note can get the number one had before it was undone or saved.
    fn ids_in_part(&self, story: StoryId) -> Ids {
        let mut ids = Ids::with_capacity_and_hasher(self.blocks(story).len(), office_engine::FxBuildHasher);
        let mut add = |blocks: &[Block]| {
            for_each_para_ref(blocks, &mut |p| {
                if let Some(id) = para_id(p).and_then(generated_id) {
                    ids.insert(id);
                }
            })
        };
        match (story, crate::word(&self.doc)) {
            (StoryId::Note(i), Some(w)) => w.notes.iter().filter(|n| n.kind == w.notes[i].kind).for_each(|n| add(&n.blocks)),
            _ => add(self.blocks(story)),
        }
        ids
    }

    /// What ids made in `story` by the copy `client` start from: two stories, or two copies, can
    /// have paragraphs that say the same in the same place. 0 for the body alone.
    fn id_salt(&self, story: StoryId, client: Option<&str>) -> u32 {
        if story == StoryId::Body && client.is_none() {
            return 0;
        }
        let mut h = 0xcbf2_9ce4_8422_2325;
        if story != StoryId::Body {
            fnv(&mut h, super::collab::story_name(&self.doc, story).as_bytes());
        }
        fnv(&mut h, client.unwrap_or_default().as_bytes());
        h as u32
    }

    /// Gives each paragraph an edit put in a story (`splices`, already applied) an id, in the
    /// document and in the edit, before the edit goes into undo and to the others when shared.
    pub(super) fn give_new_paragraphs_ids(&mut self, story: StoryId, splices: &mut [office_engine::edit::Splice]) {
        if !splices.iter().any(|s| {
            let mut missing = false;
            for_each_para_ref(&s.inserted, &mut |p| missing |= para_id(p).is_none());
            missing
        }) {
            return;
        }
        // While shared, each copy makes ids of its own: two people can put paragraphs that say the
        // same in one place at once.
        let salt = self.id_salt(story, self.replica.as_ref().map(|r| r.client()));
        let mut taken = self.ids_in_part(story);
        // (Not `blocks_mut`: ids change nothing that's drawn.)
        let blocks = match (story, &mut self.doc.body) {
            (StoryId::Body, Body::Flow { blocks }) => blocks,
            (StoryId::Story(i), _) => &mut crate::word_mut(&mut self.doc).headers[i].blocks,
            (StoryId::Note(i), _) => &mut crate::word_mut(&mut self.doc).notes[i].blocks,
            _ => return,
        };
        for i in 0..splices.len() {
            let (before, rest) = splices.split_at_mut(i);
            let s = &mut rest[0];
            known_ids(before, s);
            keep_id_with_text(s, blocks);
            for (i, b) in s.inserted.iter_mut().enumerate() {
                let mut path = s.container.clone();
                path.push(s.index + i as u32);
                give_ids(b, path, blocks, salt, &mut taken);
            }
        }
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
        self.para_path_in(StoryId::Body, id)
    }

    /// Where the paragraph with Word id `id` is in a story: two stories can have the same ids.
    pub(crate) fn para_path_in(&self, story: StoryId, id: &str) -> Option<Path> {
        body_paras(self.blocks(story)).into_iter().find(|(_, p)| para_id(p) == Some(id)).map(|(path, _)| path)
    }

    /// Puts back the paragraph with Word id `id` as it is in the Word file `version`, leaving the
    /// rest of the document as it is. It's one change, which undo takes back; with tracking on,
    /// the text it takes out and puts in is tracked. Returns whether anything changed.
    pub fn restore_paragraph(&mut self, version: &[u8], id: &str) -> Result<bool, RestoreError> {
        let (old_view, old_path) = paragraph_in(version, id).ok().flatten().ok_or(RestoreError::NotInVersion)?;
        let old = pos::para(old_view.blocks(StoryId::Body), &old_path).ok_or(RestoreError::NotInVersion)?;
        self.put_paragraph(id, old, Some(&old_view.doc))
    }

    /// Makes the body paragraph with Word id `id` say what `old` does, as one change. Pictures
    /// it doesn't have come from `from`, the document `old` is in (`None` for this one).
    pub(crate) fn put_paragraph(
        &mut self,
        id: &str,
        old: &Paragraph,
        from: Option<&office_core::model::Document>,
    ) -> Result<bool, RestoreError> {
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
        let props_same = now.props == old.props && now.mark == old.mark && list(&now) == list(old);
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
            if let (Inline::Image(image), Some(from)) = (&mut *inline, from) {
                let same = match (self.doc.media_bytes(&image.media), from.media_bytes(&image.media)) {
                    (Ok(here), Ok(there)) => here == there,
                    _ => false,
                };
                if !same {
                    let Ok(bytes) = from.media_bytes(&image.media) else { return Err(RestoreError::HasParts) };
                    let kind = from.media(&image.media).map(|m| m.content_type.clone()).unwrap_or_default();
                    image.media = self.add_media(&kind, bytes);
                }
            }
        }

        self.begin_group();
        if !text_same {
            let sel = Selection { anchor: Pos::new(path.clone(), now_from), focus: Pos::new(path.clone(), now_to) };
            self.sel = sel.clone();
            // The version's text has its own floating drawings: the ones here aren't kept.
            if middle.content.is_empty() {
                let e = if self.tracking() { self.delete_sel(&sel) } else { self.delete_exactly(&sel) };
                self.apply_restore_edit(e);
            } else {
                self.put_inline(middle, false);
            }
        }
        if !props_same {
            let (props, mark) = (old.props.clone(), old.mark.clone());
            let num_pr = old.origin.get().and_then(|o| o.path(ns::W, &["pPr", "numPr"])).cloned();
            let relist = list(&now) != list(old);
            let root = self.blocks_mut(StoryId::Body);
            if let Some(s) = edit::change_para(root, &path, |p| {
                p.props = props;
                p.mark = mark;
                // The list it was in, which Word keeps in the paragraph's markup.
                if relist {
                    let mut o = p.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "p"));
                    let ppr = o.child_or_insert(ns::W, "pPr");
                    ppr.remove_children(ns::W, "numPr");
                    if let Some(n) = num_pr {
                        ppr.place(n, office_core::formats::docx::PPR);
                    }
                    p.origin = Origin::new(o);
                }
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

/// Gives each paragraph in a story's `blocks` without an id, or with the id of one before it, an id
/// of its own, none of `taken`. Whether any needed one.
fn repair_ids(blocks: &mut [Block], salt: u32, mut taken: Ids) -> bool {
    let mut other = HashSet::new();
    let mut repair = Vec::new();
    let mut index = 0u32;
    for_each_para_ref(blocks, &mut |p| {
        index += 1;
        let unique = para_id(p).is_some_and(|id| match generated_id(id) {
            Some(n) => taken.insert(n),
            None => other.insert(id),
        });
        if !unique {
            repair.push(index);
        }
    });
    if repair.is_empty() {
        return false;
    }
    let mut repair = repair.into_iter().peekable();
    index = 0;
    for_each_para(blocks, &mut |p| {
        index += 1;
        if repair.next_if_eq(&index).is_some() {
            let id = new_id(&[index], salt, &id_text(p), &mut taken);
            set_id(p, &id);
        }
    });
    true
}

/// Gives paragraphs in `b`, put in at `path` of a story's `blocks`, ids: the one the story's
/// paragraph there already has, or a new one, set on both.
fn give_ids(b: &mut Block, path: Vec<u32>, blocks: &mut Vec<Block>, salt: u32, taken: &mut Ids) {
    match b {
        Block::Paragraph(p) if para_id(p).is_none() => {
            let path = Path(path);
            let text = id_text(p);
            let there = pos::para_mut(blocks, &path).filter(|d| id_text(d) == text);
            if let Some(id) = there.as_deref().and_then(para_id) {
                set_id(p, id);
                return;
            }
            let id = new_id(&path.0, salt, &text, taken);
            if let Some(d) = there {
                set_id(d, &id);
            }
            set_id(p, &id);
        }
        Block::Table(t) => {
            for (r, row) in t.rows.iter_mut().enumerate() {
                for (c, cell) in row.cells.iter_mut().enumerate() {
                    for (k, inner) in cell.blocks.iter_mut().enumerate() {
                        let mut at = path.clone();
                        at.extend([r as u32, c as u32, k as u32]);
                        give_ids(inner, at, blocks, salt, taken);
                    }
                }
            }
        }
        _ => {}
    }
}

fn for_each_para_ref<'a>(blocks: &'a [Block], f: &mut dyn FnMut(&'a Paragraph)) {
    for b in blocks {
        match b {
            Block::Paragraph(p) => f(p),
            Block::Table(t) => {
                for row in &t.rows {
                    for cell in &row.cells {
                        for_each_para_ref(&cell.blocks, f);
                    }
                }
            }
            Block::Raw { .. } => {}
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
    fn imported_ids_compare_exactly_and_reserve_later_ids_before_repair() {
        let mut v = WordView::blank(false);
        let tagged = |text: &str, id: &str| {
            let mut p = Paragraph::text(text);
            set_id(&mut p, id);
            Block::Paragraph(p)
        };
        *v.blocks_mut(StoryId::Body) = vec![
            Block::Paragraph(Paragraph::text("Hello")),
            tagged("later", "76E2B52F"),
            tagged("first", "custom"),
            tagged("dupe", "custom"),
            tagged("lowercase", "76e2b52f"),
            tagged("again", "76E2B52F"),
        ];
        v.assign_para_ids();
        let ids: Vec<_> = v.paragraph_states().into_iter().map(|(id, _)| id).collect();
        assert_eq!(&ids[..5], &["03399934", "76E2B52F", "custom", "3D61FDF4", "76e2b52f"]);
        assert_eq!(ids.iter().collect::<HashSet<_>>().len(), 6);
        assert!(generated_id(&ids[5]).is_some());
    }

    #[test]
    fn nested_insert_reserves_existing_ids_and_reuses_the_body_id() {
        use office_core::model::{Cell, Row, Table};
        let wrap = |b| {
            Block::Table(Table {
                rows: vec![Row { cells: vec![Cell { blocks: vec![b], ..Default::default() }], ..Default::default() }],
                ..Default::default()
            })
        };
        let mut v = WordView::open(&doc_bytes(&["one", "two", "three"])).unwrap();
        let blocks = v.blocks_mut(StoryId::Body);
        for (i, id) in ["4CFA504C", "other", "4dfa504c"].iter().enumerate() {
            set_id(pos::para_mut(blocks, &Path::top(i as u32)).unwrap(), id);
        }
        let table = wrap(wrap(Block::Paragraph(Paragraph::text("inside"))));
        let mut splice = edit::replace(blocks, &[], 3, 0, vec![table]);
        let mut repeat = splice.clone();
        for s in [&mut splice, &mut repeat] {
            v.give_new_paragraphs_ids(StoryId::Body, std::slice::from_mut(s));
            let nested = Path(vec![0, 0, 0, 0, 0, 0, 0]);
            assert_eq!(para_id(pos::para(&s.inserted, &nested).unwrap()), Some("4D569322"));
            assert_eq!(v.para_path("4D569322"), Some(Path(vec![3, 0, 0, 0, 0, 0, 0])));
        }
    }

    #[test]
    fn every_paragraph_has_an_id_that_saving_keeps() {
        let mut v = WordView::open(&doc_bytes(&["One", "Two", "Three"])).unwrap();
        let ids: Vec<_> = v.paragraph_states().into_iter().map(|(id, _)| id).collect();
        // A file without them reads with the same ones each time.
        let again: Vec<_> =
            WordView::open(&doc_bytes(&["One", "Two", "Three"])).unwrap().paragraph_states().into_iter().map(|(id, _)| id).collect();
        assert_eq!(again, ids);
        let saved = v.save().unwrap();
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

    /// A note made here can get the number another had before it was undone or saved.
    #[test]
    fn two_notes_never_have_one_id() {
        let mut host = office_engine::measure::FixedMeasurer::default();
        let mut v = WordView::open(&doc_bytes(&["One"])).unwrap();
        let note = |v: &mut WordView, host: &mut dyn office_engine::measure::Measurer| {
            v.story = StoryId::Body;
            v.set_selection(Selection::caret(Pos::new(Path::top(0), 3)));
            assert!(v.insert_note(host, crate::NoteKind::Footnote));
            v.enter();
        };
        note(&mut v, &mut host);
        while v.undo() {}
        note(&mut v, &mut host);
        let mut v = WordView::open(&v.save().unwrap()).unwrap();
        note(&mut v, &mut host);
        let ids: Vec<_> = crate::word(&v.doc).unwrap().notes.iter().flat_map(|n| body_paras(&n.blocks)).map(|(_, p)| para_id(p)).collect();
        assert_eq!(ids.len(), 4);
        assert_eq!(ids.iter().collect::<HashSet<_>>().len(), 4, "{ids:?}");
    }

    #[test]
    fn a_split_paragraph_gets_an_id_of_its_own_at_once() {
        let mut v = WordView::open(&doc_bytes(&["Hello world"])).unwrap();
        v.save().unwrap();
        v.set_selection(Selection::caret(Pos::new(Path::top(0), 5)));
        v.enter();
        let states = v.paragraph_states();
        assert_eq!(states.len(), 2, "the new paragraph has an id before any save");
        assert_ne!(states[0].0, states[1].0);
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

    #[test]
    fn undo_brings_a_paragraph_back_with_its_id() {
        let mut v = WordView::open(&doc_bytes(&["Hello world"])).unwrap();
        v.set_selection(Selection::caret(Pos::new(Path::top(0), 5)));
        v.enter();
        v.insert_text("new");
        let first = paragraph_states(&v.save().unwrap()).unwrap();
        assert!(v.undo());
        assert!(v.redo());
        let second = paragraph_states(&v.save().unwrap()).unwrap();
        assert_eq!(first, second);
    }

    #[test]
    fn text_a_version_had_tracked_as_deleted_doesnt_come_back_as_text() {
        let mut v = WordView::open(&doc_bytes(&["old deleted"])).unwrap();
        v.set_tracking(true);
        v.set_author("Ann");
        select(&mut v, 0, 3, 11);
        v.backspace(false);
        let first = v.save().unwrap();
        let id = v.paragraph_states()[0].0.clone();
        v.set_tracking(false);
        let mut now = WordView::open(&doc_bytes(&["new deleted"])).unwrap();
        // The same paragraph, by id.
        let Body::Flow { blocks } = &mut now.doc.body else { panic!() };
        let Block::Paragraph(p) = &mut blocks[0] else { panic!() };
        set_id(p, &id);
        assert_eq!(now.restore_paragraph(&first, &id), Ok(true));
        assert_eq!(texts(&now), ["old"]);
    }

    #[test]
    fn a_paragraph_moved_between_lists_is_a_change_restore_takes_back() {
        let mut v = WordView::open(&doc_bytes(&["Item"])).unwrap();
        v.set_selection(Selection::caret(Pos::new(Path::top(0), 1)));
        v.list(Some(crate::ListKind::Bullets));
        let first = v.save().unwrap();
        let id = v.paragraph_states()[0].0.clone();
        v.list(Some(crate::ListKind::Numbers));
        let second = v.save().unwrap();
        assert_ne!(paragraph_states(&first).unwrap(), paragraph_states(&second).unwrap());
        assert_eq!(v.restore_paragraph(&first, &id), Ok(true));
        assert_eq!(v.paragraph_states(), paragraph_states(&first).unwrap());
    }

    #[test]
    fn a_w14_prefix_the_file_uses_for_something_else_keeps_its_meaning() {
        let bytes = doc_bytes(&["One"]);
        let mut pkg = office_core::opc::Package::read(&bytes).unwrap();
        let xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
        let xml = xml.replacen("<w:document ", r#"<w:document xmlns:w14="urn:example:custom" "#, 1);
        pkg.replace("word/document.xml", xml.into_bytes()).unwrap();
        let mut v = WordView::open(&pkg.to_bytes().unwrap()).unwrap();
        let saved = v.save().unwrap();
        let out = String::from_utf8(office_core::opc::Package::read(&saved).unwrap().part("word/document.xml").unwrap().to_vec()).unwrap();
        assert!(out.contains(r#"xmlns:w14="urn:example:custom""#), "{out}");
        assert!(out.contains(r#"xmlns:w14x1="http://schemas.microsoft.com/office/word/2010/wordml""#), "{out}");
        assert!(out.contains("w14x1:paraId="), "{out}");
        assert_eq!(paragraph_states(&saved).unwrap(), v.paragraph_states());
    }
}
