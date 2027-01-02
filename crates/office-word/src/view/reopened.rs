//! Taking the undo history along when the document is opened again from its own bytes, as it is when sharing
//! starts (see [`office_engine::reopened`]).
//!
//! Blocks are followed by their paragraphs' ids, which saving keeps.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use office_core::model::{Block, Document, Inline};
use office_core::xml::{ns, Element};
use office_engine::edit::Splice;
use office_engine::history::History;
use office_engine::pos::{blocks_at, Selection};
use office_engine::reopened::{onto, Before, Here};
use office_engine::text;

use serde_json::{json, Value};

use super::collab::story_name;
use super::history::{for_each_para_ref, para_id};
use super::notes::referenced;
use super::{StoryId, WStep, WordView};
use crate::stories::{self, Note};
use crate::{word, NoteKind};

/// A block, by the story it's in and the first id in it.
type Key = (StoryId, String);

/// Each block as it was at some point of the history, and as that is now.
type At = HashMap<Key, Rc<(Block, Block)>>;

/// The history of a document that's about to be opened again.
pub struct Past {
    history: History<WStep, (StoryId, Selection)>,
    before: Before,
    /// The stories' names and parts, and the notes, by their index.
    stories: HashMap<StoryId, (String, String)>,
    notes: Vec<Note>,
    /// As [`WordView::comments`] has them.
    comments: Vec<Value>,
    /// What the blocks in it are at the end.
    blocks: HashMap<Key, Block>,
}

fn key(story: StoryId, b: &Block) -> Option<Key> {
    let mut first = None;
    for_each_para_ref(std::slice::from_ref(b), &mut |p| first = first.or(para_id(p)));
    // A table isn't the first paragraph in it.
    let kind = if matches!(b, Block::Table(_)) { "t" } else { "" };
    Some((story, format!("{kind}{}", first?)))
}

/// Whether two paragraphs are the same, without reading their markup. Of anything else that isn't told.
fn as_is(a: &Block, b: &Block) -> bool {
    let (Block::Paragraph(a), Block::Paragraph(b)) = (a, b) else { return false };
    let same = |(a, b): (&Inline, &Inline)| match (a, b) {
        (Inline::Text(a), Inline::Text(b)) => a.origin.id() == b.origin.id(),
        (Inline::Break { origin: a, .. }, Inline::Break { origin: b, .. }) => a.id() == b.id(),
        (Inline::Image(a), Inline::Image(b)) => a.origin.id() == b.origin.id(),
        (Inline::Raw { .. }, Inline::Raw { .. }) => true,
        _ => false,
    };
    a == b && a.origin.id() == b.origin.id() && a.content.iter().zip(&b.content).all(same)
}

/// The blocks of a story that have one of `keys`, in tables too.
fn find<'a>(story: StoryId, blocks: &'a [Block], keys: &HashSet<Key>, out: &mut HashMap<Key, &'a Block>) {
    for b in blocks {
        if let Some(k) = key(story, b).filter(|k| keys.contains(k)) {
            out.insert(k, b);
        }
        if let Block::Table(t) = b {
            t.rows.iter().flat_map(|r| &r.cells).for_each(|c| find(story, &c.blocks, keys, out));
        }
    }
}

/// Notes a block that's `was` at some point of the history and `now` here, and those in it.
fn follow(at: &mut At, story: StoryId, was: &Block, now: &Block) {
    if let Some(k) = key(story, was) {
        at.insert(k, Rc::new((was.clone(), now.clone())));
    }
    if let (Block::Table(was), Block::Table(now)) = (was, now) {
        let cells = |t: &'_ office_core::model::Table| t.rows.iter().flat_map(|r| &r.cells).map(|c| c.blocks.clone()).collect::<Vec<_>>();
        for (was, now) in cells(was).iter().zip(&cells(now)).filter(|(a, b)| a.len() == b.len()) {
            was.iter().zip(now).for_each(|(was, now)| follow(at, story, was, now));
        }
    }
}

/// Takes `s`, a step in a table's cell, back in the table too (or makes it, without `done`). It's that on `keys`, and is
/// `there` and `back` now.
fn in_tables(at: &mut At, story: StoryId, s: &Splice, done: bool, (keys, there, back): (&[Option<Key>], &[Block], &[Block])) {
    if s.container.is_empty() {
        return;
    }
    let (from, to) = if done { (&s.inserted, &s.removed) } else { (&s.removed, &s.inserted) };
    let (mut container, index) = (s.container.clone(), s.index as usize);
    container[0] = 0;
    let changed = at.iter_mut().filter(|(k, pair)| k.0 == story && matches!(pair.0, Block::Table(_)));
    for (_, pair) in changed {
        let is = |table: &Block| {
            let list = blocks_at(std::slice::from_ref(table), &container)?;
            let here = list.get(index..index + keys.len())?;
            Some(!keys.is_empty() && here.iter().zip(keys).all(|(b, k)| key(story, b) == *k))
        };
        if is(&pair.0) != Some(true) || is(&pair.1) != Some(true) {
            continue;
        }
        let put = |table: &Block, removed: &[Block], inserted: &[Block]| {
            let mut root = vec![table.clone()];
            let (removed, inserted) = (removed.to_vec(), inserted.to_vec());
            Splice { container: container.clone(), index: s.index, removed, inserted, sides: None }.apply(&mut root);
            root.remove(0)
        };
        *pair = Rc::new((put(&pair.0, from, to), put(&pair.1, there, back)));
    }
}

/// The part a story is in.
fn part_of(doc: &Document, story: StoryId) -> String {
    let Some(pkg) = &doc.package else { return String::new() };
    let main = pkg.main_part().unwrap_or_default();
    match story {
        StoryId::Story(i) => word(doc).and_then(|w| w.headers.get(i)).map_or(main, |s| s.part.clone()),
        StoryId::Note(i) => {
            let footnote = word(doc).and_then(|w| w.notes.get(i)).is_some_and(|n| n.kind == NoteKind::Footnote);
            let rel = if footnote { stories::FOOTNOTES } else { stories::ENDNOTES };
            pkg.related(&main, rel).ok().and_then(|r| r.into_iter().next()).map_or(main, |(_, part)| part)
        }
        _ => main,
    }
}

fn says(blocks: &[Block]) -> Vec<String> {
    let mut out = Vec::new();
    for_each_para_ref(blocks, &mut |p| out.push(text::flat(p).text));
    out
}

/// Whether every note `el` refers to is in `doc` as it was among `notes`.
fn has_notes(doc: &Document, el: &Element, notes: &[Note]) -> bool {
    let kind = match el.local.as_str() {
        "footnoteReference" => Some(NoteKind::Footnote),
        "endnoteReference" => Some(NoteKind::Endnote),
        _ => None,
    };
    let there = kind.zip(el.attr_ns(ns::W, "id")).is_none_or(|(kind, id)| {
        let is = |n: &&Note| n.kind == kind && n.id == id;
        let now = word(doc).and_then(|w| w.notes.iter().find(is));
        now.zip(notes.iter().find(is)).is_some_and(|(now, was)| says(&now.blocks) == says(&was.blocks))
    });
    there && el.elements().all(|e| has_notes(doc, e, notes))
}

/// The comments that undoing or redoing what the page did to one is about.
fn ids_in(op: &Value) -> Vec<String> {
    let of = |op: &Value| ["id", "root"].map(|k| op[k].as_str().map(str::to_string));
    [&op["undo"], &op["redo"]].into_iter().flat_map(of).flatten().collect()
}

/// It with what they're called now.
fn renamed(op: &str, called: &HashMap<String, String>) -> Option<String> {
    let mut op: Value = serde_json::from_str(op).ok()?;
    for way in ["undo", "redo"] {
        for k in ["id", "root"] {
            if let Some(id) = op[way][k].as_str() {
                op[way][k] = json!(called.get(id)?);
            }
        }
    }
    Some(op.to_string())
}

impl WordView {
    /// Takes the undo history out, for this document opened again from the bytes it was just saved as.
    pub fn history_out(&mut self) -> Past {
        let mut history = self.history.take();
        if !history.can_undo() && !history.can_redo() {
            let before = Before::of(&self.doc);
            return Past { history, before, stories: HashMap::new(), notes: Vec::new(), comments: Vec::new(), blocks: HashMap::new() };
        }
        let mut keys = HashSet::new();
        history.from_here(|e, _| {
            for s in &e.steps {
                if let WStep::Text(story, s) = s {
                    keys.extend(s.removed.iter().chain(&s.inserted).filter_map(|b| key(*story, b)));
                }
            }
            true
        });
        let (mut stories, mut blocks) = (HashMap::new(), HashMap::new());
        for story in self.stories() {
            stories.insert(story, (story_name(&self.doc, story), part_of(&self.doc, story)));
            find(story, self.blocks(story), &keys, &mut blocks);
        }
        let blocks = blocks.into_iter().map(|(k, b)| (k, b.clone())).collect();
        let notes = word(&self.doc).map(|w| w.notes.clone()).unwrap_or_default();
        let mut comments = self.comments().and_then(|c| c.as_array().cloned()).unwrap_or_default();
        for c in comments.iter_mut().filter(|c| c["note"]["text"].is_string()) {
            // Where it is as a new one would say it, which still finds it once the text has changed.
            let at = |a: &Value| json!({ "path": a[0], "start": a[1], "end": a[2] });
            let Some((first, last)) = c["at"].as_array().and_then(|a| Some((a.first()?, a[1..].last()))) else { continue };
            let mut place = at(first);
            if let Some(last) = last {
                place["last"] = at(last);
            }
            if self.place_comment(&mut place) {
                c["place"] = place;
            }
        }
        Past { history, before: Before::of(&self.doc), stories, notes, comments, blocks }
    }

    /// Keeps the notes the history's steps refer to that saving left out. One that needs more than that stays out. Each
    /// one's place among the notes, as it was and is.
    fn notes_back(
        &mut self,
        history: &mut History<WStep, (StoryId, Selection)>,
        notes: &[Note],
        stories: &HashMap<StoryId, (String, String)>,
        (before, tag): (&mut Before, &str),
    ) -> Vec<(usize, usize)> {
        let mut asked = HashSet::new();
        history.from_here(|e, _| {
            for s in &e.steps {
                let WStep::Text(_, s) = s else { continue };
                for kind in [NoteKind::Footnote, NoteKind::Endnote] {
                    asked.extend([&s.removed, &s.inserted].into_iter().flat_map(|b| referenced(b, kind)).map(|id| (kind, id)));
                }
            }
            true
        });
        let mut held = Vec::new();
        for (i, n) in notes.iter().enumerate() {
            if !asked.contains(&(n.kind, n.id.clone())) || self.note_index(n.kind, &n.id).is_some() {
                continue;
            }
            let part = stories.get(&StoryId::Note(i)).map_or("", |s| &*s.1);
            let now = |b| onto(None, b, Here { before, doc: &mut self.doc, tag, part: (part, part), there: &|_, _| true });
            if let Some(blocks) = n.blocks.iter().map(now).collect() {
                held.push((i, self.hold_note(n.kind, &n.id, blocks)));
            }
        }
        held
    }

    /// What the comments the history's steps are about are called here, by what they were: a new one has a number in
    /// the file. One made and deleted since the file was opened isn't in it, so it's held here until undo brings it back. One
    /// of the file's own that was deleted has no name here, as what it said is gone.
    fn comments_back(&mut self, history: &mut History<WStep, (StoryId, Selection)>, comments: &[Value]) -> HashMap<String, String> {
        let mut asked = HashSet::new();
        history.from_here(|e, _| {
            let ops =
                e.steps.iter().filter_map(|s| if let WStep::External(op) = s { serde_json::from_str::<Value>(op).ok() } else { None });
            ops.for_each(|op| asked.extend(ids_in(&op)));
            true
        });
        let mut called = HashMap::new();
        if asked.is_empty() {
            return called;
        }
        let gone = |c: &Value| c["deleted"] == true || comments.iter().any(|r| r["id"] == c["note"]["root"] && r["deleted"] == true);
        for c in comments.iter().filter(|c| !gone(c)) {
            let name = if c["note"].is_null() { &c["id"] } else { &c["number"] };
            called.extend(c["id"].as_str().zip(name.as_str()).map(|(id, name)| (id.to_string(), name.to_string())));
        }
        for c in comments.iter().filter(|c| gone(c) && !c["note"].is_null()) {
            let (Some(id), note) = (c["id"].as_str(), &c["note"]) else { continue };
            let thread = note["root"].as_str();
            if !asked.contains(id) && !thread.is_some_and(|t| asked.contains(t)) {
                continue;
            }
            let mut op = json!({ "do": "add", "author": note["author"], "date": note["date"], "text": note["text"] });
            if c["resolved"] == true {
                op["resolved"] = true.into();
            }
            match thread {
                Some(root) => {
                    let Some(root) = called.get(root) else { continue };
                    op["root"] = json!(root);
                }
                None if c["place"].is_null() => continue,
                None => op["at"] = c["place"].clone(),
            }
            if let Some(now) = self.hold_comment(op, c["deleted"] == true) {
                called.insert(id.to_string(), now);
            }
        }
        called
    }

    /// Goes on with the history of this document from before it was opened again.
    pub fn history_in(&mut self, past: Past) {
        if !past.history.can_undo() && !past.history.can_redo() {
            return;
        }
        let Past { mut history, mut before, stories, notes, comments, blocks: was } = past;
        let called = self.comments_back(&mut history, &comments);
        let tag = self.replica.as_ref().map_or_else(|| "new".to_string(), |r| r.tag());
        let held = self.notes_back(&mut history, &notes, &stories, (&mut before, &tag));
        // The stories as they are here.
        let mut named: HashMap<String, StoryId> = HashMap::new();
        for story in self.stories() {
            named.insert(story_name(&self.doc, story), story);
        }
        let now_in = |story: &StoryId| stories.get(story).and_then(|(name, _)| named.get(name)).copied();
        let here: HashMap<StoryId, StoryId> = stories.keys().filter_map(|s| Some((*s, now_in(s)?))).collect();
        let keys: HashSet<Key> = was.keys().filter_map(|(s, id)| Some((*here.get(s)?, id.clone()))).collect();
        let mut there = HashMap::new();
        for story in here.values() {
            find(*story, self.blocks(*story), &keys, &mut there);
        }
        let now: HashMap<&Key, Block> =
            was.keys().filter_map(|k| Some((k, (*there.get(&(*here.get(&k.0)?, k.1.clone()))?).clone()))).collect();
        let parts: HashMap<StoryId, String> = here.iter().map(|(was, now)| (*was, part_of(&self.doc, *now))).collect();
        let also = |doc: &Document, el: &Element| has_notes(doc, el, &notes);

        let mut end: At = was.iter().filter_map(|(k, b)| Some((k.clone(), Rc::new((b.clone(), now.get(k)?.clone()))))).collect();
        // (Their paragraphs have other ids here.)
        for (i, now) in held {
            let (story, now) = (StoryId::Note(i), self.blocks(StoryId::Note(now)));
            notes[i].blocks.iter().zip(now).for_each(|(was, now)| follow(&mut end, story, was, now));
        }
        let (mut at, mut undoing) = (end.clone(), true);
        history.from_here(|e, done| {
            if undoing && !done {
                (at, undoing) = (end.clone(), false);
            }
            for sel in [&mut e.before, &mut e.after] {
                sel.0 = here.get(&sel.0).copied().unwrap_or(StoryId::Body);
            }
            let mut step = |s: &mut WStep| {
                let (story, s) = match s {
                    WStep::Text(story, s) => (story, s),
                    WStep::Style(_) => return Some(()),
                    WStep::External(op) => {
                        *op = renamed(op, &called)?;
                        return Some(());
                    }
                };
                let part = (&*stories.get(story)?.1, parts.get(story)?.as_str());
                let mut made_of = |was: Option<(&Block, &Block)>, to: &Block| {
                    onto(was, to, Here { before: &mut before, doc: &mut self.doc, tag: &tag, part, there: &also })
                };
                let (from, to) = if done { (&s.inserted, &s.removed) } else { (&s.removed, &s.inserted) };
                let keys = |blocks: &[Block]| blocks.iter().map(|b| key(*story, b)).collect::<Vec<_>>();
                let (from_keys, to_keys) = (keys(from), keys(to));
                // What's there, which someone may have changed since: what they left alone is as it is now.
                let mut there = Vec::with_capacity(from.len());
                for (k, b) in from_keys.iter().zip(from) {
                    let pair = k.as_ref().and_then(|k| at.get(k));
                    let now = pair.and_then(|p| if as_is(&p.0, b) { Some(p.1.clone()) } else { made_of(Some((&p.0, &p.1)), b) });
                    there.push(now.unwrap_or_else(|| b.clone()));
                }
                let mut back = Vec::with_capacity(to.len());
                for (k, b) in to_keys.iter().zip(to) {
                    let i = from_keys.iter().position(|f| f.is_some() && f == k);
                    back.push(match i {
                        Some(i) if as_is(&from[i], b) => there[i].clone(),
                        i => made_of(i.map(|i| (&from[i], &there[i])), b)?,
                    });
                }
                in_tables(&mut at, *story, s, done, (&from_keys, &there, &back));
                from_keys.iter().flatten().for_each(|k| _ = at.remove(k));
                to.iter().zip(&back).for_each(|(was, now)| follow(&mut at, *story, was, now));
                let (removed, inserted) = if done { (back, there) } else { (there, back) };
                (s.removed, s.inserted) = (removed, inserted);
                *story = *here.get(story)?;
                Some(())
            };
            let mut fits = !e.steps.is_empty();
            for i in 0..e.steps.len() {
                let i = if done { e.steps.len() - 1 - i } else { i };
                // All of them, as those before it were made on what each left.
                fits &= step(&mut e.steps[i]).is_some();
            }
            fits
        });
        if let Some(r) = &mut self.replica {
            r.hold(before.added());
        }
        // What's undone is looked for, also once sharing has stopped.
        history.others_changed();
        self.history = history;
        self.saved = self.history.version();
    }
}
