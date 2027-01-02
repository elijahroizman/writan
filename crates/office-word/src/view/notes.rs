//! Footnotes and endnotes: their numbers, putting one in, and taking notes along when
//! text is copied.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use office_core::model::{Block, Body, Inline, ParaProps, Paragraph, Run, RunProps};
use office_core::xml::{ns, Element, Node};
use office_engine::edit;
use office_engine::measure::Measurer;
use office_engine::pos::{self, Path, Pos, Selection};
use office_engine::text;

use super::{had_note_ref, paginate, splice_note_ref_blocks, Dirty, StoryId, WordView};
use crate::{word, word_mut, Note, NoteKind};

/// Each note's number, by id, for footnotes and endnotes (`NoteKind as usize`).
pub type NoteNumbers = [HashMap<String, u32>; 2];

/// On a copied reference, its note's text (JSON), for pasting a note of its own.
const COPIED: &str = "writanNote";

fn kind_of(el: &Element) -> Option<NoteKind> {
    match el.local.as_str() {
        "footnoteReference" if el.in_ns(ns::W) => Some(NoteKind::Footnote),
        "endnoteReference" if el.in_ns(ns::W) => Some(NoteKind::Endnote),
        _ => None,
    }
}

/// The note reference a run holds, or a tracked change around only that: its kind and element.
pub(super) fn note_ref(el: &Element) -> Option<(NoteKind, &Element)> {
    if !el.in_ns(ns::W) {
        return None;
    }
    match el.local.as_str() {
        "r" => el.elements().find_map(|c| Some((kind_of(c)?, c))),
        "ins" | "del" | "moveTo" | "moveFrom" if el.elements().count() == 1 => el.elements().find_map(note_ref),
        _ => None,
    }
}

/// A reference that shows a mark of its author's choosing, which isn't numbered.
pub(super) fn custom_mark(reference: &Element) -> bool {
    reference.attr_ns(ns::W, "customMarkFollows").is_some_and(|v| !matches!(v, "0" | "false" | "off"))
}

fn refs_below(el: &Element, f: &mut dyn FnMut(NoteKind, &Element)) {
    match kind_of(el) {
        Some(kind) => f(kind, el),
        None => el.elements().for_each(|c| refs_below(c, f)),
    }
}

/// Every note reference in some blocks, in reading order.
fn refs_in<'a>(blocks: impl IntoIterator<Item = &'a Block>, f: &mut dyn FnMut(NoteKind, &Element)) {
    for b in blocks {
        match b {
            Block::Paragraph(p) => {
                for inline in &p.content {
                    if let Inline::Raw { xml } = inline {
                        refs_below(xml, f);
                    }
                }
            }
            Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).for_each(|c| refs_in(&c.blocks, f)),
            Block::Raw { xml, .. } => refs_below(xml, f),
        }
    }
}

/// An id as a number, which orders the notes in the file. One that isn't a number goes last.
pub(crate) fn id_rank(id: &str) -> i64 {
    id.parse().unwrap_or(i64::MAX)
}

/// The ids of the notes of one kind that some blocks reference, in reading order.
pub(crate) fn referenced(blocks: &[Block], kind: NoteKind) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    refs_in(blocks, &mut |k, el| {
        if let Some(id) = el.attr_ns(ns::W, "id").filter(|_| k == kind) {
            if seen.insert(id.to_string()) {
                out.push(id.to_string());
            }
        }
    });
    out
}

/// Changes every note reference in some blocks, the ones [`refs_in`] reads, or takes it out where
/// `f` says `false`.
fn edit_refs(blocks: &mut [Block], f: &mut dyn FnMut(NoteKind, &mut Element) -> bool) {
    fn below(el: &mut Element, f: &mut dyn FnMut(NoteKind, &mut Element) -> bool) {
        el.children.retain_mut(|n| match n {
            Node::Element(c) => match kind_of(c) {
                Some(kind) => f(kind, c),
                None => {
                    below(c, f);
                    true
                }
            },
            _ => true,
        });
    }
    for b in blocks {
        match b {
            Block::Paragraph(p) => p.content.retain_mut(|inline| {
                let Inline::Raw { xml } = inline else { return true };
                let held = note_ref(xml).is_some();
                below(xml, f);
                // A run that only held the reference goes with it.
                !held || note_ref(xml).is_some()
            }),
            Block::Table(t) => t.rows.iter_mut().flat_map(|r| &mut r.cells).for_each(|c| edit_refs(&mut c.blocks, f)),
            Block::Raw { xml, preview } => {
                below(xml, f);
                // What's drawn for it, read from the same markup.
                let mut shown = 0;
                refs_in(preview.iter(), &mut |_, _| shown += 1);
                if shown > 0 {
                    let mut blocks = preview.to_vec();
                    edit_refs(&mut blocks, f);
                    *preview = blocks.into();
                }
            }
        }
    }
}

impl WordView {
    /// Reads the styles, lists and settings layout uses again, after one was added. The notes
    /// keep their numbers, which come from the text.
    pub(super) fn reread_extras(&mut self) {
        let note_numbers = std::mem::take(&mut self.extras.note_numbers);
        self.extras = super::Extras { note_numbers, ..super::read_extras(&self.doc) };
    }

    /// Numbers the notes in the order the text references them. When a number changed, the
    /// blocks showing one that did are laid out again with the rest of what's dirty.
    pub(super) fn number_notes(&mut self) {
        let Body::Flow { blocks: body } = &self.doc.body else { return };
        let span = match self.dirty {
            _ if self.unrecorded => None,
            Dirty::Clean if self.note_ref_blocks.is_some() => return,
            Dirty::Blocks { first, end, delta, .. } => Some((first, end, delta)),
            _ => None,
        };
        let refs: Vec<u32> = match (&self.note_ref_blocks, span) {
            (Some(old), Some(span)) => {
                let edited = (span.0 as usize).min(body.len())..(span.1 as usize).min(body.len());
                if !had_note_ref(Some(old), span) && !body[edited].iter().any(paginate::block_has_note_ref) {
                    return;
                }
                let mut refs = old.clone();
                splice_note_ref_blocks(&mut refs, body, span);
                refs
            }
            _ => (0..body.len() as u32).filter(|&i| paginate::block_has_note_ref(&body[i as usize])).collect(),
        };
        let old = &self.extras.note_numbers;
        let mut now = NoteNumbers::default();
        let mut changed: Vec<(u32, NoteKind, String)> = Vec::new();
        for &i in &refs {
            refs_in([&body[i as usize]], &mut |kind, el| {
                let Some(id) = el.attr_ns(ns::W, "id").filter(|_| !custom_mark(el)) else { return };
                let numbers = &mut now[kind as usize];
                if numbers.contains_key(id) {
                    return;
                }
                let n = numbers.len() as u32 + 1;
                numbers.insert(id.to_string(), n);
                if old[kind as usize].get(id) != Some(&n) {
                    changed.push((i, kind, id.to_string()));
                }
            });
        }
        if changed.is_empty() && now.iter().zip(old).all(|(a, b)| a.len() == b.len()) {
            return;
        }
        let width = |v: &WordView| changed.iter().map(|(_, kind, id)| v.extras.note_label(*kind, id).len()).collect::<Vec<_>>();
        let before = width(self);
        self.extras.note_numbers = now;
        // A number as wide as the one before it moves no lines. Another can, in the notes too.
        if width(self) != before {
            self.pagination_cache.pages.clear();
        }
        // The notes' own marks show the numbers too.
        for (_, kind, id) in &changed {
            if let Some(i) = self.note_index(*kind, id) {
                self.story_cache.invalidate_note(i);
            }
        }
        if let (Some((lo, ..)), Some((hi, ..)), Dirty::Blocks { first, end, cell, .. }) = (changed.first(), changed.last(), &mut self.dirty)
        {
            *first = (*first).min(*lo);
            *end = (*end).max(*hi + 1);
            // A mark in another cell of the table can be the one that changed.
            *cell = None;
        }
    }

    /// Puts a footnote or endnote in after the selection and starts editing it. Only the body's
    /// text can have notes.
    pub fn insert_note(&mut self, host: &mut dyn Measurer, kind: NoteKind) -> bool {
        if self.story != StoryId::Body || self.refused_here() {
            return false;
        }
        let at = self.sel.end().clone();
        let Some(p) = pos::para(self.blocks(StoryId::Body), &at.path) else { return false };
        // The mark is the size of the text it's in.
        let look = super::commands::only_look(&text::props_at(p, at.offset));
        // The styles by Word's names and ids, the note's own mark and the reference to it.
        let (text, mark, own, reference) = match kind {
            NoteKind::Footnote => {
                (("footnote text", "FootnoteText"), ("footnote reference", "FootnoteReference"), "footnoteRef", "footnoteReference")
            }
            NoteKind::Endnote => {
                (("endnote text", "EndnoteText"), ("endnote reference", "EndnoteReference"), "endnoteRef", "endnoteReference")
            }
        };
        let text_style = self.style_named(text.0, text.1);
        let mark_style = self.style_named(mark.0, mark.1);
        let props = RunProps { style: Some(mark_style.clone()), ..look };
        let font = self.document_look().map(|l| RunProps { font: l.font, font_complex: l.font_complex, ..Default::default() });
        let font = font.filter(|f| !f.is_empty()).unwrap_or_default();
        let note = Paragraph {
            props: ParaProps { style: Some(text_style), ..Default::default() },
            content: vec![
                self.mark_run(own, RunProps { style: Some(mark_style), ..font.clone() }, None),
                Inline::Text(Run { text: " ".into(), props: font.clone(), ..Default::default() }),
            ],
            mark: (!font.is_empty()).then(|| Box::new(font)),
            ..Default::default()
        };
        let caret = Pos::new(Path::top(0), text::len(&note));
        let id = self.new_note_id(kind);
        let note = self.add_note(kind, &id, vec![Block::Paragraph(note)]);
        let mark = self.mark_run(reference, props, Some(&id));
        self.history.seal();
        let mut e = edit::insert_inline(self.blocks_mut(StoryId::Body), &Selection::caret(at.clone()), mark);
        self.mark_new(&mut e, &at);
        self.record(e.splices, e.selection, None);
        self.pending = None;
        self.story = StoryId::Note(note);
        self.sel = Selection::caret(caret);
        self.layout(host);
        self.story_page = self.pages.iter().position(|p| p.footnotes.iter().chain(&p.endnotes).any(|s| s.note == note)).unwrap_or(0);
        true
    }

    /// The id of one of Word's own styles, which a file made in another language can have under
    /// another id. Added from the built-in ones when the document doesn't have it.
    pub(super) fn style_named(&mut self, name: &str, id: &str) -> String {
        match word(&self.doc).and_then(|w| w.styles.styles.iter().find(|s| s.name.eq_ignore_ascii_case(name))) {
            Some(s) => s.id.clone(),
            None => {
                self.add_style(id);
                id.to_string()
            }
        }
    }

    /// A run holding a note's reference (with its `id`) or a note's own mark.
    fn mark_run(&self, local: &str, props: RunProps, id: Option<&str>) -> Inline {
        let mut rpr = Element::new(ns::W, "rPr");
        let office;
        let theme = match &self.doc.theme {
            Some(theme) => theme,
            None => {
                office = office_core::drawing::Theme::office();
                &office
            }
        };
        office_core::formats::docx::patch_run_props(&props, &mut rpr, theme);
        let mut mark = Element::new(ns::W, local);
        if let Some(id) = id {
            mark.set_attr(ns::W, "id", id);
        }
        Inline::Raw { xml: Element::new(ns::W, "r").with_child(rpr).with_child(mark) }
    }

    /// An id past every note's, here and, when shared, in a copy adding one at the same moment.
    fn new_note_id(&self, kind: NoteKind) -> String {
        // The separators have ids too, and aren't among the notes.
        let mut last = crate::stories::last_note_id(&self.doc, kind);
        for n in word(&self.doc).iter().flat_map(|w| &w.notes) {
            if n.kind == kind {
                last = last.max(id_rank(&n.id).min(i64::from(i32::MAX) - 1));
            }
        }
        (last + 1 + i64::from(self.apart(last))).to_string()
    }

    /// How far past the `last` id a new one goes. While shared that's a way, as far as only this
    /// copy goes, so two copies don't give out the same one. Ones added one after another still rise.
    pub(super) fn apart(&self, last: impl Hash) -> u32 {
        self.replica.as_ref().map_or(0, |r| {
            let mut h = office_engine::Fnv::default();
            (r.tag(), last).hash(&mut h);
            (h.finish() >> 20) as u32 % 0x10_0000
        })
    }

    /// Gives the notes' ids out again so they rise in the order the text references the notes,
    /// with those it doesn't last. Word goes by the ids, but LibreOffice pairs the first
    /// reference with the lowest id and so on. Undo's steps change along. Not while shared: the
    /// other copies know the notes by their ids.
    pub(super) fn order_note_ids(&mut self) {
        if self.replica.is_some() {
            return;
        }
        for kind in [NoteKind::Footnote, NoteKind::Endnote] {
            let Some(w) = word(&self.doc).filter(|w| w.notes.iter().any(|n| n.kind == kind)) else { continue };
            let mut order = referenced(self.blocks(StoryId::Body), kind);
            order.retain(|id| self.note_index(kind, id).is_some());
            for n in &w.notes {
                if n.kind == kind && !order.contains(&n.id) {
                    order.push(n.id.clone());
                }
            }
            let mut ids: Vec<i64> = Vec::with_capacity(order.len());
            for id in &order {
                let rank = id_rank(id);
                ids.insert(ids.partition_point(|&i| i <= rank), rank);
            }
            // An id that isn't a number: a file made that way keeps its own.
            if ids.last() == Some(&i64::MAX) {
                continue;
            }
            // Notes made while the document was shared, whose ids are too high for Word.
            if ids.last().is_some_and(|&last| last > crate::stories::MAX_NOTE_ID) {
                let separators = crate::stories::separators(&self.doc, kind);
                ids = (1..).filter(|n| !separators.contains(n)).take(ids.len()).collect();
            }
            let mut new_ids: Vec<(String, String)> = Vec::new();
            for (id, new) in order.into_iter().zip(ids) {
                if id_rank(&id) != new {
                    new_ids.push((id, new.to_string()));
                }
            }
            if new_ids.is_empty() {
                continue;
            }
            let new_id = |id: &str| new_ids.iter().find(|(old, _)| old == id).map(|(_, new)| new.clone());
            let mut change = |k: NoteKind, el: &mut Element| {
                if let Some(id) = el.attr_ns(ns::W, "id").filter(|_| k == kind).and_then(new_id) {
                    el.set_attr(ns::W, "id", id);
                }
                true
            };
            if let Body::Flow { blocks } = &mut self.doc.body {
                edit_refs(blocks, &mut change);
                // A content control's laid-out box keeps the blocks it was drawn from.
                if blocks.iter().any(|b| matches!(b, Block::Raw { .. }) && paginate::block_has_note_ref(b)) {
                    self.dirty = Dirty::Full;
                    self.stale = true;
                }
            }
            let mut in_step = |step: &mut super::WStep| {
                if let super::WStep::Text(StoryId::Body, s) = step {
                    edit_refs(&mut s.removed, &mut change);
                    edit_refs(&mut s.inserted, &mut change);
                }
            };
            self.history.each_step(&mut in_step);
            if let Some(trail) = &mut self.trail {
                trail.each_step(&mut in_step);
            }
            for n in &mut word_mut(&mut self.doc).notes {
                if let Some(id) = new_id(&n.id).filter(|_| n.kind == kind) {
                    n.id = id;
                }
            }
            let numbers = &mut self.extras.note_numbers[kind as usize];
            let moved: Vec<(String, Option<u32>)> = new_ids.iter().map(|(old, new)| (new.clone(), numbers.get(old).copied())).collect();
            for (id, n) in moved {
                if let Some(n) = n {
                    numbers.insert(id, n);
                }
            }
            // Recovery replays its steps on the file as it was, with the old ids.
            self.journal_invalidate();
        }
    }

    /// Whether a step puts back a reference to a note made here. A file saved while nothing
    /// referenced the note is without it, so the step alone can't recover it.
    pub(super) fn restores_note(&self, step: &super::WStep, undo: bool) -> bool {
        let super::WStep::Text(StoryId::Body, s) = step else { return false };
        let read = word(&self.doc).map_or(0, |w| w.read.1.len());
        let (from, to) = if undo { (&s.inserted, &s.removed) } else { (&s.removed, &s.inserted) };
        [NoteKind::Footnote, NoteKind::Endnote].into_iter().any(|kind| {
            let had = referenced(from, kind);
            referenced(to, kind).iter().any(|id| !had.contains(id) && self.note_index(kind, id).is_some_and(|i| i >= read))
        })
    }

    /// Adds a note's text to the document, here and in the other copies; its index. It's saved
    /// once the body references it.
    fn add_note(&mut self, kind: NoteKind, id: &str, blocks: Vec<Block>) -> usize {
        self.shared_extra(serde_json::json!({ "note": id, "kind": kind, "blocks": blocks }));
        self.take_note(kind, id, blocks)
    }

    /// Keeps a note that saving left out, for undo to bring back what refers to it. The others get it with that, not before.
    pub(super) fn hold_note(&mut self, kind: NoteKind, id: &str, blocks: Vec<Block>) -> usize {
        // As the others will read it, so that its paragraphs get the same ids.
        let blocks = serde_json::to_value(&blocks).and_then(serde_json::from_value).unwrap_or(blocks);
        let note = self.take_note(kind, id, blocks);
        self.held_notes.push((kind, id.to_string()));
        note
    }

    /// Sends the notes kept by [`Self::hold_note`] that `steps` bring back.
    pub(super) fn send_held_notes(&mut self, steps: &[super::WStep]) {
        if self.held_notes.is_empty() {
            return;
        }
        let back = |(kind, id): &(NoteKind, String)| {
            steps.iter().any(|s| matches!(s, super::WStep::Text(_, s) if referenced(&s.inserted, *kind).contains(id)))
        };
        let (now, held) = std::mem::take(&mut self.held_notes).into_iter().partition(back);
        self.held_notes = held;
        let now: Vec<(NoteKind, String)> = now;
        for (kind, id) in now {
            if let Some(i) = self.note_index(kind, &id) {
                let blocks = self.blocks(StoryId::Note(i)).to_vec();
                self.shared_extra(serde_json::json!({ "note": id, "kind": kind, "blocks": blocks }));
            }
        }
    }

    /// [`WordView::add_note`] for a note another copy made.
    pub(super) fn take_note(&mut self, kind: NoteKind, id: &str, blocks: Vec<Block>) -> usize {
        if let Some(i) = self.note_index(kind, id) {
            return i;
        }
        let notes = &mut word_mut(&mut self.doc).notes;
        notes.push(Note { kind, id: id.to_string(), blocks });
        let note = notes.len() - 1;
        self.assign_story_ids(StoryId::Note(note), true);
        note
    }

    pub(super) fn note_index(&self, kind: NoteKind, id: &str) -> Option<usize> {
        word(&self.doc)?.notes.iter().position(|n| n.kind == kind && n.id == id)
    }

    /// Just after the note's reference in the body.
    pub(super) fn after_note_ref(&self, note: usize) -> Option<Pos> {
        let n = word(&self.doc)?.notes.get(note)?;
        let blocks = self.blocks(StoryId::Body);
        let mut at = pos::story_start(blocks).map(|p| p.path);
        while let Some(path) = at {
            let p = pos::para(blocks, &path)?;
            let mut offset = 0;
            for inline in &p.content {
                offset += text::inline_len(inline);
                if let Inline::Raw { xml } = inline {
                    if note_ref(xml).is_some_and(|(k, el)| k == n.kind && el.attr_ns(ns::W, "id") == Some(&n.id)) {
                        return Some(Pos::new(path, offset));
                    }
                }
            }
            at = pos::next_para(blocks, &path);
        }
        None
    }

    /// Puts each note's text on its reference in copied blocks.
    pub(super) fn copy_notes(&self, blocks: &mut [Block]) {
        edit_refs(blocks, &mut |kind, el| {
            let note = el.attr_ns(ns::W, "id").and_then(|id| self.note_index(kind, id)).map(|i| self.blocks(StoryId::Note(i)));
            if let Some(text) = note.and_then(|n| serde_json::to_string(n).ok()) {
                el.set_attr(ns::W, COPIED, text);
            }
            true
        });
    }

    /// Gives the references in pasted blocks notes: the one they had when nothing references it
    /// any more (text cut and pasted), or a copy. Only the body can reference notes.
    pub(super) fn paste_notes(&mut self, blocks: &mut [Block]) {
        let in_body = self.story == StoryId::Body;
        let mut used: Option<Vec<(NoteKind, String)>> = None;
        edit_refs(blocks, &mut |kind, el| {
            let copied = el.remove_attr(ns::W, COPIED);
            if !in_body {
                return false;
            }
            let used = used.get_or_insert_with(|| {
                let mut used = Vec::new();
                refs_in(self.blocks(StoryId::Body), &mut |k, el| used.push((k, el.attr_ns(ns::W, "id").unwrap_or_default().to_string())));
                used
            });
            let id = el.attr_ns(ns::W, "id").unwrap_or_default().to_string();
            let here = self.note_index(kind, &id).map(|i| self.blocks(StoryId::Note(i)).to_vec());
            let note = match copied.as_deref().map(serde_json::from_str::<Vec<Block>>) {
                Some(Ok(note)) => note,
                Some(Err(_)) => return false,
                None => match &here {
                    Some(note) => note.clone(),
                    None => return false,
                },
            };
            let same = |a: &[Block], b: &[Block]| serde_json::to_value(a).ok() == serde_json::to_value(b).ok();
            if used.iter().any(|(k, i)| *k == kind && *i == id) || !here.is_some_and(|h| same(&h, &note)) {
                let id = self.new_note_id(kind);
                let mut note: Vec<Block> = note.into_iter().map(edit::strip_origins).collect();
                Self::without_changes(&mut note);
                // Another document's note comes in Word's styles, which this one can be without.
                for style in match kind {
                    NoteKind::Footnote => ["FootnoteText", "FootnoteReference"],
                    NoteKind::Endnote => ["EndnoteText", "EndnoteReference"],
                } {
                    self.add_style(style);
                }
                self.add_note(kind, &id, note);
                el.set_attr(ns::W, "id", &id);
                used.push((kind, id));
            } else {
                used.push((kind, id));
                // The snapshot recovery starts from can be without a note nothing referenced.
                self.journal_invalidate();
            }
            true
        });
    }
}
