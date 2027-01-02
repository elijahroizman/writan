//! A Word document shared with other copies (see `office_engine::collab`).
//!
//! Steps go as the blocks a splice replaced (by fingerprint) and the blocks that replaced them.
//! A splice made before someone else's splice above it in the same list moves down past it,
//! the way an index in a list moves when items are added before it. Two copies changing one
//! paragraph at once both count where the changes merge ([`office_engine::merge::paragraph`]).
//!
//! A style's change goes as its markup before (by fingerprint) and after, and two to one style at once
//! merge setting by setting (`styles::merge`).
//!
//! Some changes touch the layer's own tables, outside the undo steps: a new list's numbering,
//! a built-in style first used, a new header or footer. They're sent along with the change as
//! what to do again (`extra`), and doing it again is a no-op where it's been done. Comments go
//! that way too, and are kept beside the document (see `comments`).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use office_core::model::{Block, Body, Inline, Paragraph};
use office_core::xml::{ns, parse_element, Element};
use office_engine::collab::{self, fingerprint, send_content, take_content, Back, Did, Lost, Replica, Shared, Stays, Told};
use office_engine::display;
use office_engine::edit::{Side, Splice};
use office_engine::measure::Measurer;
use office_engine::merge;
use office_engine::para::Ctx;
use office_engine::pos::{self, Path, Pos, Selection};
use office_engine::text;
use office_engine::trail::Trail;
use serde_json::{json, Value};

use super::gaps::{self, Behind, Done, Followed, Key};
use super::history::para_id;
use super::style_edit::{base_of, take_all, uses, StyleStep};
use super::{to_page, Overlay, StoryId, WStep, WordView};
use crate::styles;
use crate::{word, ListKind, NoteKind, StoryKind};

/// How far undo looks for a splice's blocks around where they were, when they aren't there.
const NEAR: i64 = 32;

impl WStep {
    pub(crate) fn inverse(&self) -> WStep {
        match self {
            WStep::Text(story, s) => WStep::Text(
                *story,
                Splice {
                    container: s.container.clone(),
                    index: s.index,
                    removed: s.inserted.clone(),
                    inserted: s.removed.clone(),
                    sides: None,
                },
            ),
            WStep::Style(s) => {
                WStep::Style(Box::new(StyleStep { id: s.id.clone(), at: s.at, before: s.after.clone(), after: s.before.clone() }))
            }
            WStep::External(payload) => WStep::External(payload.clone()),
        }
    }
}

/// A story as sent. Notes go by id (`nf12`, `ne3`): two copies adding notes at once have them in
/// different orders.
pub(super) fn story_name(doc: &office_core::model::Document, s: StoryId) -> String {
    match s {
        StoryId::Body => "b".into(),
        // By its part: copies read them in the order of the file, and make them in another.
        StoryId::Story(i) => format!("s{}", word(doc).and_then(|w| w.headers.get(i)).map_or("", |s| &s.part)),
        // (Never sent: a change to a box's text is one to the story it's in.)
        StoryId::Box(_) => String::new(),
        StoryId::Note(i) => match word(doc).and_then(|w| w.notes.get(i)) {
            Some(n) => format!("n{}{}", if n.kind == NoteKind::Footnote { 'f' } else { 'e' }, n.id),
            None => format!("n{i}"),
        },
    }
}

fn story_from(doc: &office_core::model::Document, s: &str) -> Option<StoryId> {
    if s == "b" {
        return Some(StoryId::Body);
    }
    let note = |kind, id: &str| word(doc)?.notes.iter().position(|n| n.kind == kind && n.id == id).map(StoryId::Note);
    match (s.get(..2), s.get(..1), s.get(1..)?) {
        (Some("nf"), ..) => note(NoteKind::Footnote, &s[2..]),
        (Some("ne"), ..) => note(NoteKind::Endnote, &s[2..]),
        // (By number in a recovery journal from before they went by part.)
        (_, Some("s"), n) => n.parse().ok().or_else(|| word(doc)?.headers.iter().position(|s| s.part == n)).map(StoryId::Story),
        // A recovery journal from before notes went by id.
        (_, Some("n"), n) => n.parse().ok().map(StoryId::Note),
        _ => None,
    }
}

/// What a step replaced, to check it's still there: the blocks as the model has them, and the
/// tracked changes in them, since a formatting change accepted or rejected changes only markup
/// the model's own comparison leaves out.
fn blocks_fingerprint(blocks: &[Block]) -> String {
    let changes: Vec<(crate::RevisionKind, String, String, Option<String>)> =
        crate::revisions::list_in(blocks).into_iter().map(|r| (r.kind, r.id, r.author, r.date)).collect();
    if changes.is_empty() {
        return fingerprint(blocks);
    }
    format!("{}{}", fingerprint(blocks), fingerprint(&changes))
}

fn style_fingerprint(style: &Option<Element>) -> String {
    fingerprint(&style.as_ref().map(Element::to_xml_string))
}

impl WordView {
    /// Starts sharing: from now on changes are kept to send, and undo goes through the checks.
    pub fn collab_start(&mut self, client: &str) {
        self.replica = Some(Replica::new(client, &self.doc));
        self.split_off.clear();
        self.ids_used.clear();
        self.kept_out.clear();
        self.journal = None;
        self.history = Default::default();
        self.trail = Some(Default::default());
        for story in self.stories() {
            self.assign_story_ids(story, false);
        }
        self.comments_start();
    }

    pub fn collab_stop(&mut self) {
        collab::stop(self);
        self.collab_extra.clear();
    }

    pub fn collab_take(&mut self) -> Option<Value> {
        collab::take(self)
    }

    /// Stages what changed here without sending it, while a reconnecting copy is offline.
    pub fn collab_stage(&mut self) {
        collab::stage(self)
    }

    /// What changed here and hasn't come back from the relay, for another run to go on with.
    pub fn collab_unsent(&mut self) -> Value {
        collab::unsent(self)
    }

    /// The change that's out with the relay, to send it again.
    pub fn collab_out(&mut self) -> Option<Value> {
        // It may be made anew, and the others' changes it went past be forgotten.
        self.kept_out.clear();
        collab::out(self)
    }

    /// Makes another run's `collab_unsent` this copy's own changes. Returns how many of them it took.
    pub fn collab_put_back(&mut self, changes: &Value, count: u64) -> usize {
        self.kept.clear();
        let taken = collab::put_back(self, changes, count);
        self.others_changed |= taken > 0;
        self.stale = true;
        self.revision += 1;
        taken
    }

    /// Takes the changes of a history that isn't followed any more as this copy's own (`collab::adopt`).
    pub fn collab_adopt(&mut self, ops: &[Value], unsent: &Value, count: u64) -> usize {
        self.kept.clear();
        let taken = collab::adopt(self, ops, unsent, count);
        self.others_changed |= taken > 0 || !ops.is_empty();
        self.stale = true;
        self.revision += 1;
        taken
    }

    pub fn collab_receive(&mut self, op: &Value) -> bool {
        self.collab_receive_all(std::slice::from_ref(op))
    }

    pub fn collab_receive_all(&mut self, ops: &[Value]) -> bool {
        let comments = self.comments_now();
        let member = self.member();
        self.kept.clear();
        let changed = collab::receive(self, ops);
        if !self.replica.as_ref().is_some_and(|r| r.is_out()) {
            self.kept_out.clear();
        }
        self.follow_member(member);
        self.settle_pending();
        // Someone else's comment is a change to save, like their typing.
        let own = self.replica.as_ref().is_some_and(|r| ops.iter().all(|op| op["client"] == r.client()));
        self.others_changed |= self.comments_changed(comments) && !own;
        if self.replica.as_mut().is_some_and(|r| r.take_changed_by_others()) {
            self.others_changed = true;
        }
        if changed {
            self.follow_box();
            if let Some(j) = &mut self.journal {
                j.invalidate();
            }
            self.stale = true;
            self.revision += 1;
            self.goal_x = None;
            self.caret_near = None;
        }
        changed
    }

    pub fn collab_pending(&self) -> bool {
        self.replica.as_ref().is_some_and(|r| r.has_pending())
    }

    /// Changes made here that another copy's change to the same text beat, oldest first:
    /// `[{ id, what, text, deleted?, restore }]`. `what` is where (`paragraph`, `header`, `note`),
    /// `text` what this copy had written there, and `restore` whether
    /// [`WordView::collab_restore`] can put it back. A change that only took text out has each piece
    /// in `deleted` and no `text`: what's left there isn't what this copy wrote.
    pub fn collab_lost(&self) -> Value {
        let Some(r) = &self.replica else { return json!([]) };
        let lost = r.lost().map(|l| {
            let mut out = l.quote.get_or_init(|| quote(l)).clone();
            out["restore"] = json!(!l.undo && self.still_there(l));
            out
        });
        Value::Array(lost.collect())
    }

    /// Puts a lost change back over what's there now, as a new change of this copy's (which
    /// undo takes back). Returns whether the document changed.
    pub fn collab_restore(&mut self, id: u64) -> bool {
        let Some(lost) = self.replica.as_mut().and_then(|r| r.take_lost(id)) else { return false };
        let Some(paras) = self.restorable(&lost.steps).filter(|_| !lost.undo) else { return false };
        let mut changed = false;
        for (id, p) in paras {
            changed |= self.put_paragraph(&id, &p, None).unwrap_or(false);
        }
        changed
    }

    /// Forgets a lost change, without putting it back.
    pub fn collab_dismiss(&mut self, id: u64) {
        if let Some(r) = &mut self.replica {
            r.take_lost(id);
        }
    }

    /// The body paragraphs a lost change edited, by Word paragraph id, with what this copy had
    /// written in each: `None` unless every paragraph it changed is still in the document.
    fn restorable(&self, steps: &[WStep]) -> Option<Vec<(String, Paragraph)>> {
        let mut out: Vec<(String, Paragraph)> = Vec::new();
        for s in steps {
            let Some((id, mine)) = edited(s)? else { continue };
            self.para_path(id)?;
            out.retain(|(i, _)| i != id);
            out.push((id.to_string(), mine.clone()));
        }
        (!out.is_empty()).then_some(out)
    }

    /// Whether [`Self::restorable`] has something to put back. Asked after every key, so it looks
    /// where the paragraphs were before it searches the document, and searches again for ones that
    /// were gone only once blocks have been put in somewhere.
    fn still_there(&self, l: &Lost<WStep>) -> bool {
        let Some(edits) = l.steps.iter().map(edited).collect::<Option<Vec<_>>>() else { return false };
        let ids = || edits.iter().flatten().map(|(id, _)| *id);
        let blocks = self.blocks(StoryId::Body);
        let mut found = l.found.borrow_mut();
        if let Some((paths, count)) = &*found {
            let there = |(id, path): (&str, &Path)| pos::para(blocks, path).and_then(para_id) == Some(id);
            if !paths.is_empty() && ids().zip(paths).all(there) {
                return true;
            }
            if paths.is_empty() && *count == self.blocks_put_in {
                return false;
            }
        }
        #[cfg(test)]
        tests::SEARCHED.set(tests::SEARCHED.get() + 1);
        let paths = ids().map(|id| self.para_path(id)).collect::<Option<Vec<_>>>().unwrap_or_default();
        let there = !paths.is_empty();
        *found = Some((paths, self.blocks_put_in));
        there
    }

    pub fn recovery_start(&mut self) {
        // Notes made while sharing have other ids in the file, if sharing ended as it was being saved, so edits to them
        // couldn't go on top of it.
        let too_high = |n: &crate::Note| n.id.parse().is_ok_and(|id: i64| id > crate::stories::MAX_NOTE_ID);
        if self.replica.is_some() || word(&self.doc).is_some_and(|w| w.notes.iter().any(too_high)) {
            self.journal = None;
            return;
        }
        self.journal = Some(collab::Journal::new(&self.doc));
    }

    pub fn recovery_take(&mut self) -> collab::JournalTake {
        collab::journal_take(self)
    }

    pub fn recovery_apply(&mut self, op: &Value) -> bool {
        if !collab::journal_apply(self, op) {
            return false;
        }
        self.comments_reread();
        self.others_changed = true;
        self.stale = true;
        self.revision += 1;
        self.goal_x = None;
        self.caret_near = None;
        self.sel = self.clamp(self.sel.clone());
        true
    }

    /// Where the caret is, for the others to draw: the story, and the selection's ends as
    /// `[path, byte offset]`.
    pub fn collab_presence(&self) -> Value {
        let end = |p: &Pos| json!([p.path.0, p.offset]);
        json!({ "s": story_name(&self.doc, self.story), "a": end(&self.sel.anchor), "f": end(&self.sel.focus) })
    }

    /// Where another copy's caret and selection (its `collab_presence`) show on the pages, when
    /// it's in the body. An end on a paragraph this copy doesn't have hides it: that copy made
    /// changes that haven't arrived yet, and says where it is again when it sends them.
    pub fn remote_overlay(&mut self, host: &mut dyn Measurer, presence: &Value) -> Overlay {
        let mut out = Overlay::default();
        if presence["s"] != "b" {
            return out;
        }
        self.layout(host);
        let WordView { doc, sections, pages, measure, styles, .. } = self;
        let blocks: &[Block] = match &doc.body {
            Body::Flow { blocks } => blocks,
            _ => &[],
        };
        let end = |v: &Value| -> Option<Pos> {
            let path = Path(v.get(0)?.as_array()?.iter().map(|n| n.as_u64().map(|n| n as u32)).collect::<Option<_>>()?);
            let para = pos::para(blocks, &path)?;
            let flat = text::flat(para);
            let mut offset = (v.get(1)?.as_u64()? as u32).min(flat.text.len() as u32);
            while offset > 0 && !flat.text.is_char_boundary(offset as usize) {
                offset -= 1;
            }
            Some(Pos::new(path, offset))
        };
        let (Some(anchor), Some(focus)) = (end(&presence["a"]), end(&presence["f"])) else { return out };
        let sel = Selection { anchor, focus };
        let section_of = |path: &Path| sections.iter().position(|s| path.0[0] >= s.first && path.0[0] <= s.last);
        let mut ctx = Ctx { host, measure, styles };
        let (from, to) = sel.ordered();
        if !sel.is_collapsed() {
            for path in pos::paras_between(blocks, &from.path, &to.path) {
                let Some(si) = section_of(&path) else { continue };
                let Some((pb, dx, dy)) = sections[si].flow.find(&path) else { continue };
                let len = pos::para(blocks, &path).map(text::len).unwrap_or(0);
                let a = if path == from.path { from.offset } else { 0 };
                let b = if path == to.path { to.offset } else { len };
                for rect in display::selection_rects(&mut ctx, pb, dx, dy, a, b, path != to.path) {
                    let (x, y, w, h) = sections[si].flow.placed(&path, 0.0, 0.0, rect);
                    let (page, px, py) = to_page(pages, sections, &path, si, x, y);
                    out.rects.push((page, px, py, w, h));
                }
            }
        }
        if let Some(si) = section_of(&sel.focus.path) {
            if let Some((pb, dx, dy)) = sections[si].flow.find(&sel.focus.path) {
                let before = sel.focus.offset > 0 && from != to && sel.focus == to;
                let (x, y, h) = display::caret_rect(&mut ctx, pb, dx, dy, sel.focus.offset, before);
                let (x, y, w, h) = sections[si].flow.placed(&sel.focus.path, 0.0, 0.0, (x, y, 0.0, h));
                out.caret_w = w;
                out.caret = Some(super::caret_place(pages, sections, &sel.focus.path, si, (x, y, h)));
            }
        }
        out
    }

    /// Notes steps made here for sending, when shared, and for local crash recovery.
    pub(crate) fn shared_made(&mut self, steps: &[WStep]) {
        if let Some(r) = &mut self.replica {
            // Host-owned steps (comments) are local to this copy: they are not document content.
            let caret = self.cut_at_caret.then_some(&self.sel.focus);
            r.made_with(steps.iter().filter(|s| !matches!(s, WStep::External(_))).map(|s| (s.clone(), did(s, caret))));
        }
        collab::made_alone(self, steps);
        self.comments_made(steps);
        if let Some(j) = &mut self.journal {
            if steps.iter().any(|s| matches!(s, WStep::External(_))) {
                j.invalidate();
            } else {
                j.made(steps.iter().cloned());
            }
        }
    }

    /// Notes steps undone or redone while not shared.
    pub(crate) fn replayed_alone(&mut self, steps: &[WStep]) {
        collab::made_alone(self, steps);
        self.comments_made(steps);
        if let Some(j) = &mut self.journal {
            j.made(steps.iter().cloned());
        }
    }

    pub(crate) fn journal_invalidate(&mut self) {
        if let Some(j) = &mut self.journal {
            j.invalidate();
        }
    }

    /// Notes a change to the layer's own tables for sending, when shared, and for crash recovery.
    pub(crate) fn shared_extra(&mut self, extra: Value) {
        if let Some(j) = &mut self.journal {
            j.push_extra(extra.clone());
        }
        if self.replica.is_some() {
            self.collab_extra.push(extra);
        }
    }

    /// Adds a picture to fill a shape with, and says what it goes by.
    pub fn add_picture(&mut self, bytes: Vec<u8>, content_type: &str) -> Option<String> {
        (!self.refused_here()).then(|| self.add_media(content_type, bytes))
    }

    /// Adds a picture, under an id unique among the copies when shared.
    pub(crate) fn add_media(&mut self, content_type: &str, bytes: impl Into<std::sync::Arc<[u8]>>) -> String {
        collab::add_media(&mut self.doc, self.replica.as_ref(), content_type, bytes)
    }

    /// What was just noted for sending undid or redid something, for what's said of it if it's lost.
    pub(crate) fn undid(&mut self) {
        if let Some(r) = &mut self.replica {
            r.undid();
        }
    }

    /// Undoes or redoes an entry's steps where the document is now, and returns them as applied:
    /// none when nothing of the entry is left to take back. What stays because someone else
    /// changed it since is noted (`undo_stays`).
    pub(crate) fn shared_replay(&mut self, steps: Vec<WStep>, whole: bool) -> Vec<WStep> {
        let collab::Replayed { done, stays } = collab::replay(self, &steps, whole);
        if stays {
            self.undo_stays = self.undo_stays.max(if done.is_empty() { Stays::All } else { Stays::Some });
        }
        if !done.is_empty() {
            self.send_held_notes(&done);
            self.shared_made(&done);
            self.undid();
        }
        done
    }

    /// Where the blocks a step replaced are now: their list, and the range from the first to the
    /// last of them. They're found by the paragraphs' Word ids.
    fn blocks_now(&self, story: StoryId, step: &Splice) -> Option<(Vec<u32>, std::ops::Range<usize>)> {
        let ids: Vec<&str> = step.removed.iter().filter_map(block_id).collect();
        let first = ids.iter().find_map(|id| self.para_path_in(story, id))?;
        let container = first.container().to_vec();
        let list = pos::blocks_at(self.blocks(story), &container)?;
        let there = |b: &Block| block_id(b).is_some_and(|id| ids.contains(&id));
        let from = list.iter().position(there)?;
        Some((container, from..list.iter().rposition(there)? + 1))
    }

    fn has_story(&self, story: StoryId) -> bool {
        match story {
            StoryId::Body => true,
            StoryId::Story(i) => word(&self.doc).is_some_and(|w| i < w.headers.len()),
            StoryId::Note(i) => word(&self.doc).is_some_and(|w| i < w.notes.len()),
            StoryId::Box(i) => (i as usize) < self.box_places.len(),
        }
    }

    fn take_text(&mut self, step: &Value, since: Option<&[(bool, &WStep)]>) -> Option<WStep> {
        let story = story_from(&self.doc, step["story"].as_str()?)?;
        if !self.has_story(story) {
            return None;
        }
        let Some(since) = since else {
            // Undo: other copies may have moved it since, by an unknown amount.
            let (container, index, n) = place(step)?;
            let list = pos::blocks_at(self.blocks(story), &container)?;
            let fits = |i: &i64| {
                let i = usize::try_from(*i).ok()?;
                list.get(i..i.checked_add(n)?).filter(|there| step["before"] == blocks_fingerprint(there))?;
                Some(i)
            };
            let index = match n {
                0 => fits(&(index.min(list.len()) as i64))?,
                _ => (0..=NEAR).flat_map(|d| [index as i64 + d, index as i64 - d]).find_map(|i| fits(&i))?,
            };
            let here = self.spliced(list, container, index, n, &step["after"], &[])?;
            return self.put_in(story, here);
        };
        // What the change's steps before this one, and this copy's own changes before it, did in the copy that
        // made it and here.
        let (change, remade) = (std::mem::take(&mut self.change), std::mem::take(&mut self.remade));
        let of = |s: &'_ WStep| if let WStep::Text(st, _) = s { *st == story } else { false };
        fn splice(s: &WStep) -> &Splice {
            let WStep::Text(_, s) = s else { unreachable!() };
            s
        }
        let mut own = remade.iter();
        let mut done: Vec<Done> = Vec::new();
        for (mine, s) in since {
            let now = if *mine {
                let remade = own.next();
                done.extend(remade.iter().flat_map(|(back, _)| back).filter(|s| of(s)).map(|s| (None, Some(splice(s)))));
                remade.and_then(|(_, now)| now.as_ref())
            } else {
                Some(*s)
            };
            if of(s) {
                done.push((mine.then(|| splice(s)), now.filter(|s| of(s)).map(splice)));
            }
        }
        let before = done.len();
        // (Those of a change that nothing came before, such as an undo's, are the same in both.)
        if !since.is_empty() {
            done.extend(change.iter().filter(|(st, ..)| *st == story).map(|(_, there, here)| (Some(there), Some(here))));
        }
        let out = self.is_out;
        let mut kept = std::mem::take(if out { &mut self.kept_out } else { &mut self.kept });
        let taken = (|| {
            let (list, ..) = place(step)?;
            let followed = Followed::back(&done, &list)?;
            let start = followed.start();
            let place = |s: Option<&(bool, &WStep)>| s.map_or(0, |(_, s)| std::ptr::from_ref(*s) as usize);
            let others = since.iter().take_while(|(own, _)| !own).count();
            let nth = |i: usize| place(since.get(i));
            let (first, last) = (nth(0), nth(others.saturating_sub(1)));
            let key = Key { story, others, first, last, from: followed.from, start: start.list.clone() };
            let mut behind = kept.take(&key, nth).filter(|b| b.past <= before).unwrap_or_else(|| start.clone());
            if behind.past < before {
                followed.go_on(&mut behind, &done[..before], false)?;
            }
            if behind.past == before {
                kept.put(key, behind.clone());
            }
            followed.go_on(&mut behind, &done, false)?;
            self.placed(story, step, since, &behind, &mut kept).or_else(|| {
                // A change of this copy's may have come out otherwise here than it was made, with nothing of the
                // others' in its way: a style it put in that's gone.
                done.iter().any(|(there, _)| there.is_some()).then_some(())?;
                let mut apart = start;
                followed.go_on(&mut apart, &done, true)?;
                self.placed(story, step, since, &apart, &mut kept)
            })
        })();
        *(if out { &mut self.kept_out } else { &mut self.kept }) = kept;
        (self.change, self.remade) = (change, remade);
        let (there, mut here) = taken?;
        self.keep_ids_apart(story, &mut here);
        self.note_ids(&there.removed);
        if !since.is_empty() {
            self.change.push((story, there, here.clone()));
        }
        self.put_in(story, here)
    }

    /// A paragraph that `s` puts in may be there already: its author took it out and undid that, and someone's typing
    /// in it kept it here. Then it isn't put in again, unless it has other text by now.
    fn keep_ids_apart(&self, story: StoryId, s: &mut Splice) {
        let mut new: HashSet<&str> = s.inserted.iter().filter_map(block_id).collect();
        s.removed.iter().filter_map(block_id).for_each(|id| _ = new.remove(id));
        if new.is_empty() {
            return;
        }
        let mut twice: Vec<String> = Vec::new();
        super::history::for_each_para_ref(self.blocks(story), &mut |p| {
            twice.extend(para_id(p).filter(|id| new.contains(id)).map(str::to_string))
        });
        if twice.is_empty() {
            return;
        }
        let is = |b: &Block| block_id(b).is_some_and(|id| twice.iter().any(|t| t == id));
        if s.removed.is_empty() {
            s.inserted.retain(|b| !is(b));
        } else {
            let at = [s.index];
            self.give_other_ids(story, &at, s.inserted.iter_mut().filter(|b| is(b)));
        }
    }

    /// A sent step as it was in the copy that made it, and as it goes here, where its list is `behind`.
    /// Where the same blocks were changed in both, the two changes merge.
    fn placed(
        &self,
        story: StoryId,
        step: &Value,
        since: &[(bool, &WStep)],
        behind: &Behind,
        kept: &mut super::gaps::Kept,
    ) -> Option<(Splice, Splice)> {
        let (sent, index, n) = place(step)?;
        let (container, gaps) = (behind.list.clone(), &behind.gaps);
        let list = pos::blocks_at(self.blocks(story), &container)?;
        let window = gaps.at(index, n);
        let here = window.here.clone();
        if window.no_gap() {
            // (Past the end is the end.)
            let at = if n == 0 { here.start.min(list.len()) } else { here.start };
            if step["before"] != blocks_fingerprint(list.get(at..at.checked_add(n)?)?) {
                return None;
            }
            let here = self.spliced(list, container, at, n, &step["after"], since)?;
            return Some((Splice { container: sent, index: index as u32, sides: None, ..here.clone() }, here));
        }
        let mut there = Splice { container: sent, index: index as u32, removed: Vec::new(), inserted: Vec::new(), sides: None };
        let merged = gaps.merge(&window, list, kept, |was| {
            let at = index - window.there.start;
            there.removed = was.get(at..at + n)?.iter().map(|b| (**b).clone()).collect();
            if step["before"] != blocks_fingerprint(&there.removed) {
                return None;
            }
            there.inserted = take_content(&there.removed, &step["after"])?;
            let mut all = was.to_vec();
            all.splice(at..at + n, there.inserted.iter().cloned().map(Arc::new));
            // Of two people who delete a whole paragraph, one did: undo by the other doesn't bring it back.
            let says = |b: &Block| if let Block::Paragraph(p) = b { text::len(p) > 0 } else { true };
            Some((all, !there.inserted.is_empty() || !there.removed.iter().any(says)))
        })?;
        let mut merged: Vec<Block> = merged.into_iter().map(Arc::unwrap_or_clone).collect();
        self.without_deleted(&mut merged, since);
        if merged.is_empty() && here.len() == list.len() {
            return None;
        }
        // Only what changes: the rest stays as it is for whoever's in it.
        let ours = &list[here.clone()];
        let same = |(a, b): &(&Block, &Block)| gaps::same(a, b);
        let start = ours.iter().zip(&merged).take_while(same).count();
        let rest = ours.len().min(merged.len()) - start;
        let end = ours.iter().rev().zip(merged.iter().rev()).take(rest).take_while(same).count();
        // (Something, when there's nothing to change any more.)
        let (start, end) = if start == ours.len() && start == merged.len() { (0, start.checked_sub(1)?) } else { (start, end) };
        let here = Splice {
            container,
            index: (here.start + start) as u32,
            removed: ours[start..ours.len() - end].to_vec(),
            inserted: merged.drain(start..merged.len() - end).collect(),
            sides: None,
        };
        Some((there, here))
    }

    /// The splice that makes `after` of the `n` blocks at `index`.
    fn spliced(
        &self,
        list: &[Block],
        container: Vec<u32>,
        index: usize,
        n: usize,
        after: &Value,
        since: &[(bool, &WStep)],
    ) -> Option<Splice> {
        let removed = list[index..index + n].to_vec();
        let mut inserted: Vec<Block> = take_content(&removed, after)?;
        self.without_deleted(&mut inserted, since);
        // Two copies deleting a list's last blocks at once (each leaving one) would leave it empty.
        if inserted.is_empty() && n > 0 && n == list.len() {
            return None;
        }
        Some(Splice { container, index: index as u32, removed, inserted, sides: None })
    }

    fn put_in(&mut self, story: StoryId, s: Splice) -> Option<WStep> {
        for pair in s.inserted.windows(2) {
            let [above, new] = pair else { continue };
            let (Some(from), Some(id)) = (block_id(above), block_id(new)) else { continue };
            if !s.removed.is_empty() && !s.removed.iter().any(|b| block_id(b) == Some(id)) {
                self.split_off.push_back((id.to_string(), from.to_string()));
                if self.split_off.len() > SPLITS_KEPT {
                    self.split_off.pop_front();
                }
            }
        }
        self.note_ids(&s.inserted);
        s.apply(self.blocks_mut(story));
        self.noted(story, s)
    }

    fn lacks_style(&self, id: &str) -> bool {
        word(&self.doc).is_some_and(|w| !w.styles.has(id))
    }

    /// Takes the styles other copies deleted in `since` off text made without knowing it.
    fn without_deleted(&self, blocks: &mut [Block], since: &[(bool, &WStep)]) {
        let deletes = |s: &(bool, &WStep), id: &str| matches!(s, (false, WStep::Style(s)) if s.after.is_none() && s.id == id);
        take_all(blocks, &|id| self.lacks_style(id) && since.iter().any(|s| deletes(s, id)));
    }

    /// Takes the styles that aren't there now off text undo puts back, unless what's there, `now`, says them.
    fn without_missing(&self, blocks: &mut [Block], now: &[Block]) {
        take_all(blocks, &|id| self.lacks_style(id) && uses(now, id) == 0);
    }

    /// Undoes or redoes with `s` in a story, whose blocks someone changed since: the two changes
    /// merge ([`merge_blocks`]).
    fn merge_back(&mut self, story: StoryId, s: &Splice, container: Vec<u32>, at: std::ops::Range<usize>) -> Back<WStep> {
        // A change to tracked changes that leaves the text alone, such as accepting one, may have
        // been someone else's to make since: it's only undone just as it was.
        let text = |b: &[Block]| {
            b.iter().map(|b| if let Block::Paragraph(p) = b { text::flat(p).text } else { String::new() }).collect::<Vec<_>>()
        };
        let marks = |b: &[Block]| crate::revisions::list_in(b).into_iter().map(|r| r.id).collect::<Vec<_>>();
        if text(&s.removed) == text(&s.inserted) && marks(&s.removed) != marks(&s.inserted) {
            return Back::Stays;
        }
        let Some(list) = pos::blocks_at(self.blocks(story), &container) else { return Back::Stays };
        let merged = merge_blocks(&s.removed, &list[at.clone()], &s.inserted).map(|merged| (at.clone(), merged));
        let Some((at, mut merged)) = merged.or_else(|| merge_moved(&s.removed, list, at, &s.inserted, &self.split_off)) else {
            return Back::Stays;
        };
        let now = &list[at.clone()];
        self.without_missing(&mut merged, now);
        if merge::same(now, &merged[..]) {
            return Back::Gone;
        }
        if merged.is_empty() && at.len() == list.len() {
            return Back::Stays;
        }
        let splice = Splice { container, index: at.start as u32, removed: now.to_vec(), inserted: merged, sides: None };
        splice.apply(self.blocks_mut(story));
        self.noted(story, splice).map_or(Back::Stays, Back::Done)
    }

    /// Where a place in a paragraph is now, `offset` in what it said as `text`: also in the ones after it, where that
    /// was split. `None` when the paragraph is gone, or that text. It's looked for around `near` first.
    fn place_in_text(&self, near: &Path, id: &str, text: &str, offset: u32) -> Option<Pos> {
        let blocks = self.blocks(self.story);
        let is = |path: &Path| pos::para(blocks, path).and_then(para_id) == Some(id);
        let at = near.0.last().copied()?;
        let around = (0..=SPLIT_OVER).flat_map(|d| [at.checked_sub(d), at.checked_add(d)]).flatten();
        let mut around = around.map(|at| near.sibling(at));
        let path = around.find(is).or_else(|| self.para_path_in(self.story, id))?;
        let mut now = text::flat(pos::para(blocks, &path)?).text;
        if now == text {
            return Some(Pos::new(path, offset));
        }
        let (at, one) = ((offset as usize).min(text.len()), now.len());
        let (same, end) = shared_ends(text, &now);
        if at <= same {
            return Some(Pos::new(path, offset));
        }
        // All of it is still there, in this one or on into the next.
        let mut starts = vec![0];
        for next in 0..=SPLIT_OVER {
            if next > 0 {
                let Some(p) = pos::para(blocks, &path.sibling(path.block() + next)) else { break };
                now.push('\n');
                starts.push(now.len());
                now.push_str(&text::flat(p).text);
            }
            let (same, end) = shared_ends(text, &now);
            if same + end == text.len() {
                let at = now.len() - (text.len() - at);
                let k = starts.iter().rposition(|start| *start <= at)?;
                return Some(Pos::new(path.sibling(path.block() + k as u32), (at - starts[k]) as u32));
            }
        }
        // What's changed is before it.
        (text.len() - at <= end).then(|| Pos::new(path, (one - (text.len() - at)) as u32))
    }

    /// Notes a splice just applied, as a step.
    pub(super) fn noted(&mut self, story: StoryId, s: Splice) -> Option<WStep> {
        if story == StoryId::Body {
            self.dirty.note(&s, false);
            self.spell_dirty.note(&s, false);
        }
        self.unrecorded = false;
        self.note_revisions(&s);
        self.revisions_unchecked = false;
        self.stale = true;
        Some(WStep::Text(story, s))
    }

    /// Changes a style as another copy did, merged with what others did to it at once. A style that
    /// something is in by now stays.
    fn take_style(&mut self, step: &Value, since: Option<&[(bool, &WStep)]>) -> Option<WStep> {
        let id = step["id"].as_str()?;
        let before = step["before"].as_str()?;
        let mut after = match step["after"].as_str() {
            Some(x) => Some(styles::plain(parse_element(x).ok().filter(|e| crate::is_named(e, id))?)),
            None => None,
        };
        let now = crate::style_markup(&self.doc, id);
        let (at, now) = now.map_or((step["at"].as_u64()?.min(u32::MAX.into()) as usize, None), |(at, el)| (at, Some(el)));
        let made = after.clone();
        if style_fingerprint(&now) != before && !styles::same(now.as_ref(), after.as_ref()) {
            // What both started from is among what was done to it since, or an earlier step of this change
            // made it, before that merged.
            let steps = since?.iter().filter_map(|(_, s)| if let WStep::Style(s) = s { Some(s) } else { None });
            let known = steps.filter(|s| s.id == id).flat_map(|s| [&s.before, &s.after]).chain(&self.change_styles);
            let base = known.into_iter().find(|e| style_fingerprint(e) == before)?;
            after = Some(styles::merge(base.as_ref()?, now.as_ref()?, after.as_ref()?, false)?);
        }
        // What it's based on may have been deleted at once, or based on this.
        let fits = match &after {
            None => !self.style_used(id) && !self.source_used(id),
            Some(after) => {
                let sheet = &word(&self.doc)?.styles;
                let base = base_of(after);
                let there = base.is_none_or(|b| sheet.get(b).is_some()) || base == now.as_ref().and_then(base_of);
                there && !sheet.chain(base.unwrap_or_default()).iter().any(|s| s.id == id)
            }
        };
        if !fits {
            return None;
        }
        let s = StyleStep { id: id.to_string(), at, before: now, after };
        self.put_step(&s, false);
        self.change_styles.push(made);
        Some(WStep::Style(Box::new(s)))
    }

    /// Whether something cites the source that goes by `id`, a citation that's deleted with tracking too.
    fn source_used(&self, id: &str) -> bool {
        // The codes of a paragraph's fields, each a run or several, or an attribute.
        fn codes(e: &Element, out: &mut String) {
            match e.local.as_str() {
                "instrText" | "delInstrText" => out.push_str(&e.text()),
                "fldChar" => out.push('\0'),
                "fldSimple" => out.extend(["\0", e.attr_ns(ns::W, "instr").unwrap_or_default(), "\0"]),
                _ => {}
            }
            e.elements().for_each(|e| codes(e, out));
        }
        let Some(tag) = id.strip_prefix(crate::sources::SOURCE).filter(|t| !t.is_empty()) else { return false };
        let mut used = false;
        for story in self.stories() {
            super::fields::each_para(self.blocks(story), &mut Vec::new(), &mut |_, p| {
                let mut all = String::new();
                for i in &p.content {
                    if let Inline::Raw { xml } = i {
                        codes(xml, &mut all);
                    }
                }
                used |= all.split('\0').any(|code| {
                    let mut words = code.split_whitespace().map(|w| w.trim_matches('"'));
                    words.next().is_some_and(|w| w.eq_ignore_ascii_case("CITATION")) && words.any(|w| w.eq_ignore_ascii_case(tag))
                });
            });
        }
        used
    }

    /// Page setup from a recovery journal made before it went as text and styles do: the whole markup of the paragraph
    /// that ends a section, or of the document.
    fn take_origin(&mut self, step: &Value) -> Option<WStep> {
        let place = match &step["block"] {
            Value::Null => None,
            b => Some(b.as_u64()? as usize),
        };
        let now = match place.map(|i| self.blocks(StoryId::Body).get(i)) {
            None => &self.doc.origin,
            Some(Some(Block::Paragraph(p))) => &p.origin,
            Some(_) => return None,
        };
        let xml = now.get().map_or(Value::Null, |e| Value::String(e.to_xml_string()));
        if fingerprint(&xml) != step["before"].as_str()? {
            return None;
        }
        let after = parse_element(step["after"].as_str()?).ok()?;
        let sect = after.path(ns::W, &[if place.is_some() { "pPr" } else { "body" }, "sectPr"])?;
        self.section_step(place, sect.clone())
    }
}

impl Shared for WordView {
    type Step = WStep;
    type Mark = Mark;

    fn replica(&mut self) -> &mut Option<Replica<WStep>> {
        &mut self.replica
    }

    fn journal(&mut self) -> &mut Option<collab::Journal<WStep>> {
        &mut self.journal
    }

    fn trail(&mut self) -> &mut Option<Trail<WStep>> {
        &mut self.trail
    }

    fn doc(&mut self) -> &mut office_core::model::Document {
        &mut self.doc
    }

    fn send_step(&self, step: &WStep) -> Value {
        match step {
            WStep::Text(story, s) => json!({
                "k": "text",
                "story": story_name(&self.doc, *story),
                "at": s.container,
                "index": s.index,
                "n": s.removed.len(),
                "before": blocks_fingerprint(&s.removed),
                "after": send_content(&s.removed, &s.inserted),
            }),
            WStep::Style(s) => json!({
                "k": "style",
                "id": s.id,
                "at": s.at,
                "before": style_fingerprint(&s.before),
                "after": s.after.as_ref().map(Element::to_xml_string),
            }),
            // Never sent: shared_made filters these out. Null is only a satisfier for exhaustive matching.
            WStep::External(_) => Value::Null,
        }
    }

    fn take_step(&mut self, step: &Value, since: Option<&[(bool, &WStep)]>) -> Option<WStep> {
        let s = match step["k"].as_str()? {
            "text" => self.take_text(step, since),
            "origin" => self.take_origin(step),
            "style" => self.take_style(step, since),
            _ => None,
        };
        if s.is_some() {
            self.stale = true;
        }
        s
    }

    fn put_out(&mut self, on: bool) {
        self.is_out = on;
    }

    fn put_again(&mut self, steps: usize, now: Option<&[WStep]>, back: &[WStep]) {
        if steps == 0 {
            self.remade.clear();
            self.kept.clear();
            return;
        }
        self.remade.extend((0..steps).map(|i| Some(now?[i].clone())).enumerate().map(|(i, now)| {
            let back = if i == 0 { back.to_vec() } else { Vec::new() };
            (back, now)
        }));
    }

    fn follow(&mut self, extra: &Value, back: &[WStep], steps: &[WStep], settled: bool) {
        self.comments_follow(extra, back, steps, settled);
    }

    fn inverse(&self, step: &WStep) -> WStep {
        step.inverse()
    }

    fn take_back(&mut self, step: &WStep, whole: bool) -> Back<WStep> {
        let mut exact = self.send_step(step);
        if let WStep::Style(s) = step {
            let now = crate::style_markup(&self.doc, &s.id).map(|(_, el)| el);
            if styles::same(now.as_ref(), s.after.as_ref()) {
                return Back::Gone;
            }
            if !styles::same(now.as_ref(), s.before.as_ref()) {
                // Someone changed it since: what they did stays.
                let (false, Some(was), Some(now), Some(to)) = (whole, &s.before, &now, &s.after) else { return Back::Stays };
                let Some(merged) = styles::merge(was, now, to, false) else { return Back::Stays };
                if merged.same_content(now) {
                    return Back::Gone;
                }
                exact["before"] = json!(style_fingerprint(&Some(now.clone())));
                exact["after"] = json!(merged.to_xml_string());
            }
            return self.take_step(&exact, None).map_or(Back::Stays, Back::Done);
        }
        let WStep::Text(story, s) = step else {
            return self.take_step(&exact, None).map_or(Back::Stays, Back::Done);
        };
        let story = *story;
        // Not back into a style that's been deleted since.
        let mut s = s.clone();
        let Splice { removed, inserted, .. } = &mut s;
        self.without_missing(inserted, removed);
        let s = &s;
        exact["after"] = send_content(&s.removed, &s.inserted);
        if merge::same(&s.removed[..], &s.inserted[..]) {
            return Back::Gone;
        }
        // What it puts back is there already when the change that took it out was lost.
        let new = s.inserted.iter().filter_map(block_id).filter(|id| !s.removed.iter().any(|b| block_id(b) == Some(id)));
        if new.into_iter().any(|id| self.para_path_in(story, id).is_some()) {
            return if s.removed.is_empty() { Back::Gone } else { Back::Stays };
        }
        if let Some((container, at)) = self.blocks_now(story, s) {
            // Just as it was, wherever it is now, or merged.
            exact["at"] = json!(container);
            exact["index"] = json!(at.start);
            // The same paragraphs, that is: one beside them that says the same is someone else's.
            let list = pos::blocks_at(self.blocks(story), &container).unwrap_or(&[]);
            let same = list[at.clone()].iter().map(block_id).eq(s.removed.iter().map(block_id));
            // And end sections that say the same, which the comparison of what they say leaves out.
            let end = super::section_edit::ends_section;
            let same = same && list[at.clone()].iter().zip(&s.removed).all(|(a, b)| styles::same(end(a), end(b)));
            return match same.then(|| self.take_text(&exact, Some(&[]))).flatten() {
                Some(done) => Back::Done(done),
                None if whole => Back::Stays,
                None => self.merge_back(story, s, container, at),
            };
        }
        // Someone took its paragraphs out. Another may say the same, and isn't it.
        if s.removed.iter().any(|b| block_id(b).is_some()) {
            return Back::Stays;
        }
        // Nothing names these blocks: only where the history has them, not one like them nearby.
        self.take_text(&exact, Some(&[])).map_or(Back::Stays, Back::Done)
    }

    fn apart(&self, a: &WStep, b: &WStep) -> bool {
        let (WStep::Text(sa, a), WStep::Text(sb, b)) = (a, b) else {
            return match (a, b) {
                (WStep::Style(a), WStep::Style(b)) => a.id != b.id,
                (WStep::Style(_), _) | (_, WStep::Style(_)) => true,
                _ => false,
            };
        };
        let ids = |s: &Splice| s.removed.iter().chain(&s.inserted).map(|b| block_id(b).map(str::to_string)).collect::<Option<Vec<_>>>();
        sa != sb || matches!((ids(a), ids(b)), (Some(a), Some(b)) if !a.iter().any(|id| b.contains(id)))
    }

    fn history_past(&mut self, others: &[WStep], _own: &[WStep], was: &[WStep]) {
        self.history.others_changed();
        let mut was = was.to_vec();
        for by in others.iter().flat_map(Moved::of) {
            // Past what's made here after it, which has seen only those of the change before it.
            let by = was.iter_mut().fold(vec![by], |by, own| Moved::all_over(by, own, false));
            self.history.past(by, |step, by, done| Some(Moved::all_over(by, step, done)), |sel, by| Moved::carry(sel, by));
        }
    }

    fn history_lost(&mut self, lost: &[WStep]) {
        self.history.others_changed();
        for step in lost.iter().rev() {
            let mut by = Moved::of(&step.inverse());
            if by.is_empty() {
                continue;
            }
            self.history
                .left_past(false, by.clone(), |steps, by, done| Some(steps.iter_mut().fold(by, |by, s| Moved::all_over(by, s, done))));
            for s in self.history.to_undo().rev().flat_map(|steps| steps.iter_mut().rev()) {
                if same_place(s, step) {
                    // It changes nothing now, and what was made before it never saw it.
                    if let WStep::Text(_, s) = s {
                        s.inserted.clone_from(&s.removed);
                        s.sides = None;
                    }
                    break;
                }
                by = Moved::all_over(by, s, true);
            }
        }
    }

    fn revert_step(&mut self, step: &WStep) {
        self.change.clear();
        self.undo_step(step);
        self.note_step(step, true);
        self.unrecorded = false;
        self.revisions_unchecked = false;
        self.stale = true;
    }

    fn mark(&self) -> Mark {
        let said = |p: &Pos| {
            let para = pos::para(self.blocks(self.story), &p.path)?;
            Some((para_id(para)?.to_string(), text::flat(para).text))
        };
        let anchor = said(&self.sel.anchor);
        let focus = if self.sel.focus.path == self.sel.anchor.path { anchor.clone() } else { said(&self.sel.focus) };
        Mark { story: self.story, sel: self.sel.clone(), said: [anchor, focus] }
    }

    fn restore(&mut self, mark: Mark, through: &[WStep]) {
        let Mark { story, sel: was, said } = mark;
        let mut sel = was.clone();
        for step in through {
            if let WStep::Text(st, s) = step {
                if *st == story {
                    carry_past(&mut sel.anchor, s);
                    carry_past(&mut sel.focus, s);
                }
            }
        }
        self.story = if self.has_story(story) { story } else { StoryId::Body };
        if self.story == story {
            let blocks = self.blocks(story);
            for ((now, was), said) in [&mut sel.anchor, &mut sel.focus].into_iter().zip([&was.anchor, &was.focus]).zip(&said) {
                let same = said.as_ref().and_then(|(id, text)| self.place_in_text(&now.path, id, text, was.offset));
                if let Some(same) = same {
                    *now = same;
                } else if pos::para(blocks, &now.path).is_none() {
                    // Nothing's there any more: the end of what's before it.
                    let before = now.path.0.split_last().and_then(|(at, list)| pos::last_para_upto(blocks, list, *at));
                    if let Some(path) = before {
                        let end = pos::para(blocks, &path).map_or(0, text::len);
                        *now = Pos::new(path, end);
                    }
                }
            }
        }
        if !self.editing_box() {
            self.open = None;
        } else if self.open.is_none() {
            self.settle_box();
        }
        self.sel = self.clamp(sel);
    }

    fn send_extra(&mut self) -> Value {
        if self.collab_extra.is_empty() {
            return Value::Null;
        }
        Value::Array(std::mem::take(&mut self.collab_extra))
    }

    fn take_extra(&mut self, extra: &Value) {
        self.change.clear();
        self.change_styles.clear();
        let mut changed = false;
        for e in extra.as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
            if let (Some(id), Some(kind)) = (e["list"].as_str(), e["kind"].as_str()) {
                let has = word(&self.doc).is_some_and(|w| w.numbering.levels(id).is_some());
                if !has {
                    let kind = if kind == "numbers" { ListKind::Numbers } else { ListKind::Bullets };
                    // The definition's id goes along, as steps that change it name it. Older journals have neither step nor id.
                    let abs = e["abstract"].as_u64().and_then(|a| u32::try_from(a).ok());
                    crate::add_list_from(&mut self.doc, kind, abs.zip(id.parse().ok()));
                    changed = true;
                }
            }
            // A list started again partway, or a picture for bullets.
            if let Some(el) = e["numbering"].as_str().and_then(|x| parse_element(x).ok()) {
                changed |= crate::add_numbering(&mut self.doc, el);
            }
            if let (Some(id), Ok(kind), Ok(blocks)) = (
                e["note"].as_str(),
                serde_json::from_value::<NoteKind>(e["kind"].clone()),
                serde_json::from_value::<Vec<Block>>(e["blocks"].clone()),
            ) {
                if self.note_index(kind, id).is_none() {
                    self.take_note(kind, id, blocks);
                    changed = true;
                }
            }
            if let Some(id) = e["style"].as_str() {
                changed |= crate::ensure_style(&mut self.doc, id);
            }
            if let Some(on) = e["track"].as_bool() {
                self.take_tracking(on);
            }
            if e.get("protect").is_some() {
                self.take_restriction(e["protect"].as_str().and_then(|x| parse_element(x).ok()).map(styles::plain));
            }
            if let (Some(part), Some(id), Some(kind), Some(to)) =
                (e["relate"].as_str(), e["id"].as_str(), e["type"].as_str(), e["to"].as_str())
            {
                let external = e["external"] == true;
                let r = office_core::opc::rels::Relationship { id: id.into(), rel_type: kind.into(), target: to.into(), external };
                // A picture put in there: its bytes came as the document's others do.
                let sent = e["media"].as_str().and_then(|id| self.doc.media(id)).map(|m| m.content_type.clone());
                if let (Some(kind), Ok(bytes)) = (sent, self.doc.media_bytes(e["media"].as_str().unwrap_or_default())) {
                    self.put_part(&office_core::opc::names::resolve(part, to), &bytes, &kind);
                }
                self.relate(part, r);
            }
            if let Some(kind) = e["kind"].as_str().filter(|_| !e["story"].is_null()) {
                let kind = if kind == "footer" { StoryKind::Footer } else { StoryKind::Header };
                let mark = serde_json::from_value(e["mark"].clone()).ok().flatten();
                match (e["story"].as_str(), e["story"].as_u64()) {
                    (Some(part), _) => changed |= self.add_story(kind, mark, part).is_some(),
                    // From a recovery journal of before the section went as a step: its place among them.
                    (_, Some(i)) if word(&self.doc).is_some_and(|w| w.headers.len() == i as usize) => {
                        let section = e["section"].as_u64().unwrap_or_default() as usize;
                        self.new_story(kind, mark).and_then(|i| self.give_header(section, "default", i));
                        changed = true;
                    }
                    _ => {}
                }
            }
        }
        // A toggle made here and not sent yet is the latest word on it here, whatever older
        // change was just done again.
        if let Some(on) = self.collab_extra.iter().rev().find_map(|e| e["track"].as_bool()) {
            self.take_tracking(on);
        }
        if let Some(e) = self.collab_extra.iter().rev().find(|e| e.get("protect").is_some()).cloned() {
            self.take_restriction(e["protect"].as_str().and_then(|x| parse_element(x).ok()).map(styles::plain));
        }
        if changed {
            // Only another copy's change does anything here: this copy's own was done already.
            self.others_changed = true;
            self.revisions_changed();
            self.styles_changed();
        }
    }
}

/// The body paragraph a step edited, by Word paragraph id, and what it made of it: nothing for a step
/// that isn't to text, and `None` for one that changed a style or anything but one paragraph.
#[allow(clippy::type_complexity)]
fn edited(step: &WStep) -> Option<Option<(&str, &Paragraph)>> {
    let WStep::Text(story, sp) = step else { return if matches!(step, WStep::Style(_)) { None } else { Some(None) } };
    let (StoryId::Body, [Block::Paragraph(was)], [Block::Paragraph(mine)]) = (story, sp.removed.as_slice(), sp.inserted.as_slice()) else {
        return None;
    };
    Some(Some((para_id(mine).or(para_id(was))?, mine)))
}

/// What a lost change was, as [`WordView::collab_lost`] tells it but for `restore`.
fn quote(l: &Lost<WStep>) -> Value {
    #[cfg(test)]
    tests::QUOTED.set(tests::QUOTED.get() + 1);
    let style = |s: &WStep| if let WStep::Style(s) = s { s.after.clone().or(s.before.clone()) } else { None };
    if let Some(style) = l.steps.iter().find_map(style) {
        if style.is(ns::W, "sectPr") || style.is(ns::W, "evenAndOddHeaders") {
            return json!({ "id": l.id, "what": "section" });
        }
        if !style.is(ns::W, "style") {
            return json!({ "id": l.id, "what": "list" });
        }
        let name = style.child(ns::W, "name").and_then(|n| n.attr_ns(ns::W, "val")).unwrap_or_default();
        return json!({ "id": l.id, "what": "style", "text": super::state::display_name(name) });
    }
    let story = l.steps.iter().find_map(|s| match s {
        WStep::Text(st, _) => Some(*st),
        _ => None,
    });
    let what = match story {
        Some(StoryId::Story(_)) => "header",
        Some(StoryId::Note(_)) => "note",
        _ => "paragraph",
    };
    let quotes: Vec<&str> = l.cuts.quotes.iter().map(|t| t.trim()).filter(|t| !t.is_empty()).collect();
    match l.cuts.told {
        Told::Cuts => return json!({ "id": l.id, "what": what, "text": "", "deleted": quotes, "more": l.cuts.more }),
        Told::CutSome => return json!({ "id": l.id, "what": what, "text": "", "deleted": [] }),
        Told::Undid => return json!({ "id": l.id, "what": what, "text": "" }),
        Told::Nothing | Told::Else => {}
    }
    // What each paragraph said last: a later step on one is the later word.
    let mut text: Vec<(String, String)> = Vec::new();
    for (n, s) in l.steps.iter().enumerate() {
        let WStep::Text(_, sp) = s else { continue };
        for (k, b) in sp.inserted.iter().enumerate() {
            let Block::Paragraph(p) = b else { continue };
            let key = para_id(p).map_or_else(|| format!("{n}:{k}"), str::to_string);
            text.retain(|(id, _)| *id != key);
            text.push((key, text::flat(p).text));
        }
    }
    let text: Vec<String> = text.into_iter().map(|(_, t)| t).collect();
    json!({ "id": l.id, "what": what, "text": text.join("\n") })
}

/// Whether a tracked change has an inline deleted: it's still there, and taken out all the same.
fn struck(i: &Inline) -> bool {
    matches!(i, Inline::Text(r) if r.tracked.deleted.is_some())
}

/// What a step did to the text. `caret` is where a deletion at the caret left it, which says which of
/// two like words went.
fn did(step: &WStep, caret: Option<&Pos>) -> Did {
    let WStep::Text(story, s) = step else { return Did::Else };
    if !s.removed.iter().chain(&s.inserted).all(|b| matches!(b, Block::Paragraph(_))) {
        return Did::Else;
    }
    let paras = |blocks: &'_ [Block]| {
        blocks.iter().filter_map(|b| if let Block::Paragraph(p) = b { Some(p.clone()) } else { None }).collect::<Vec<_>>()
    };
    let kept = |b: &Block| -> usize {
        let Block::Paragraph(p) = b else { return 0 };
        p.content.iter().filter(|i| !struck(i)).map(|i| text::inline_len(i) as usize).sum()
    };
    // Paragraph marks count as the line feed they're quoted as. Most steps are typing: that's all of it.
    let len = |blocks: &[Block]| blocks.iter().map(kept).sum::<usize>() + blocks.len().saturating_sub(1);
    let Some(n) = len(&s.removed).checked_sub(len(&s.inserted)) else { return Did::Else };
    let said = |blocks: &[Block]| -> String {
        let mut paras = paras(blocks);
        paras.iter_mut().for_each(|p| p.content.retain(|i| !struck(i)));
        paras.iter().map(|p| text::flat(p).text).collect::<Vec<_>>().join("\n")
    };
    let (was, now) = (said(&s.removed), said(&s.inserted));
    if n == 0 {
        return if was == now { Did::Nothing } else { Did::Else };
    }
    // What's gone if it went from `at` on.
    let gone = |at: usize| -> Option<&str> {
        let fits = was.get(..at)? == now.get(..at)? && was.get(at + n..)? == now.get(at..)?;
        fits.then(|| was.get(at..at + n)).flatten()
    };
    let same = was.bytes().zip(now.bytes()).take_while(|(a, b)| a == b).count();
    let end = was.bytes().rev().zip(now.bytes().rev()).take_while(|(a, b)| a == b).count();
    if same + end < now.len() {
        return Did::Else;
    }
    let caret = caret.filter(|c| c.path.container() == s.container && c.path.0.last() == Some(&s.index));
    let at = match (caret, s.inserted.first()) {
        // Where the caret is, in the text without what's marked deleted.
        (Some(caret), Some(Block::Paragraph(p))) => {
            let mut left = caret.offset as usize;
            let before = p.content.iter().map(|i| {
                let n = (text::inline_len(i) as usize).min(left);
                left -= n;
                if struck(i) {
                    0
                } else {
                    n
                }
            });
            Some(before.sum())
        }
        _ => None,
    };
    match at.and_then(|at| Some((at, gone(at)?))) {
        Some((at, text)) => Did::Cut { place: format!("{story:?} {:?} {}", s.container, s.index), at, text: text.to_string() },
        None => Did::CutSome,
    }
}

pub(super) fn block_id(b: &Block) -> Option<&str> {
    if let Block::Paragraph(p) = b {
        para_id(p)
    } else {
        None
    }
}

/// Merges two changes to neighboring blocks, for undo: `ours` is what `base` became since, and
/// `theirs` what undoing makes of `base`. Each paragraph is told by its Word id, and one that's in
/// all three merges as two changes at once do. `None` when someone changed what undoing takes
/// away, or the same words.
fn merge_blocks(base: &[Block], ours: &[Block], theirs: &[Block]) -> Option<Vec<Block>> {
    let one = |b: &Block, o: &Block, t: &Block| match (b, o, t) {
        (Block::Paragraph(b), Block::Paragraph(o), Block::Paragraph(t)) => {
            super::section_edit::merge_paragraph(b, o, t).map(Block::Paragraph)
        }
        _ => merge::pick(b, o, t, false),
    };
    if let ([b], [o], [t]) = (base, ours, theirs) {
        return Some(vec![one(b, o, t)?]);
    }
    // A table or other block has no id: it's told by what it is.
    let mut rest: Vec<&Block> = Vec::new();
    for b in base.iter().chain(ours).chain(theirs).filter(|b| block_id(b).is_none()) {
        if !rest.iter().any(|r| merge::same(*r, b)) {
            rest.push(b);
        }
    }
    let key = |b: &Block| match block_id(b) {
        Some(id) => id.to_string(),
        None => rest.iter().position(|r| merge::same(*r, b)).map_or_else(String::new, |i| format!("#{i}")),
    };
    // Undoing that moves text between paragraphs, splitting or joining them, needs just those: with
    // one gone its text may be elsewhere already, and another between them leaves no place for it.
    let has = |list: &[Block], b: &Block| list.iter().any(|x| key(x) == key(b));
    let others = ours.iter().any(|b| !has(base, b)) || base.iter().any(|b| !has(ours, b));
    let moves = base.iter().any(|b| theirs.iter().any(|t| key(t) == key(b) && !merge::same(t, b)));
    if others && moves {
        return None;
    }
    merge::keyed(base, ours, theirs, key, one, false)
}

/// [`merge_blocks`] where text went from one paragraph to another: someone typed in a half of one that's put
/// back together, or split the one that was typed in. That's when all of it is still there, on into the
/// paragraphs after it. Returns where what's merged is in `list`.
fn merge_moved(
    base: &[Block],
    list: &[Block],
    at: std::ops::Range<usize>,
    theirs: &[Block],
    split_off: &VecDeque<(String, String)>,
) -> Option<(std::ops::Range<usize>, Vec<Block>)> {
    let all = |blocks: &'_ [Block]| blocks.iter().map(|b| block_id(b).map(str::to_string)).collect::<Option<Vec<_>>>();
    let (was, now) = (all(base)?, all(list.get(at.clone())?)?);
    if was != now {
        return None;
    }
    let (base, undone): (Vec<&Block>, Vec<&Block>) = (base.iter().collect(), theirs.iter().collect());
    // (Only typing goes on into those after it, and only into those split off from it.)
    let on = if all(theirs)? == was { SPLIT_OVER as usize } else { 0 };
    for more in 0..=on {
        let to = at.start..at.end + more;
        let ours: Vec<&Block> = list.get(to.clone())?.iter().collect();
        if more > 0 {
            let [.., above, new] = &ours[..] else { return None };
            if !split_off.iter().any(|(id, from)| Some(id.as_str()) == block_id(new) && Some(from.as_str()) == block_id(above)) {
                return None;
            }
            if !merge::put_in(&base, &ours) {
                continue;
            }
        }
        if let Some(mut merged) = merge::blocks(&base, &ours, &undone, para_id, false) {
            super::gaps::breaks_once(&base, [&ours, &undone], &mut merged);
            return Some((to, merged));
        }
    }
    None
}

/// Whether two steps are copies of one: the same blocks taken out and put in, in the same place.
fn same_place(a: &WStep, b: &WStep) -> bool {
    let (WStep::Text(sa, a), WStep::Text(sb, b)) = (a, b) else { return false };
    let same = |a: &[Block], b: &[Block]| a.iter().map(block_id).eq(b.iter().map(block_id));
    sa == sb && a.container == b.container && a.index == b.index && same(&a.removed, &b.removed) && same(&a.inserted, &b.inserted)
}

/// Which blocks of a splice are there before it, after it, or both, in order. They're told by their Word
/// ids. What it took out comes before what it put in its place.
fn sides(s: &Splice) -> Vec<Side> {
    if let Some(sides) = &s.sides {
        return sides.clone();
    }
    let mut places: HashMap<Option<&str>, Vec<usize>> = HashMap::new();
    for (i, b) in s.inserted.iter().enumerate() {
        places.entry(block_id(b)).or_default().push(i);
    }
    let mut out = Vec::with_capacity(s.removed.len().max(s.inserted.len()));
    let mut next = 0;
    for b in &s.removed {
        let same = places.get(&block_id(b)).and_then(|at| at.get(at.partition_point(|&i| i < next)));
        match same {
            Some(&at) => {
                out.extend(std::iter::repeat_n(Side::After, at - next));
                out.push(Side::Both);
                next = at + 1;
            }
            None => out.push(Side::Before),
        }
    }
    out.extend(std::iter::repeat_n(Side::After, s.inserted.len() - next));
    out
}

/// Whether a block is there after a step that's `done`, or before one that isn't.
fn is_here(side: Side, done: bool) -> bool {
    side != if done { Side::Before } else { Side::After }
}

/// How many blocks a step has on this side, and on the other.
fn counts(s: &Splice, done: bool) -> (i64, i64) {
    let (before, after) = match &s.sides {
        Some(sides) => {
            let count = |done| sides.iter().filter(|side| is_here(**side, done)).count();
            (count(false), count(true))
        }
        None => (s.removed.len(), s.inserted.len()),
    };
    let (before, after) = (before as i64, after as i64);
    if done {
        (after, before)
    } else {
        (before, after)
    }
}

/// Blocks someone else added in one place, or took out, for moving where this copy's history says its
/// steps are.
#[derive(Clone)]
struct Moved {
    story: StoryId,
    container: Vec<u32>,
    at: i64,
    /// How many, less than none when they were taken out.
    n: i64,
}

impl Moved {
    /// What a step added and took out, one after another.
    fn of(step: &WStep) -> Vec<Moved> {
        let WStep::Text(story, s) = step else { return Vec::new() };
        let mut out: Vec<Moved> = Vec::new();
        let mut at = i64::from(s.index) + s.removed.len() as i64;
        // From the last, so each is where the ones after it in the list left it.
        for side in sides(s).into_iter().rev() {
            let n = match side {
                Side::Both => 0,
                Side::Before => -1,
                Side::After => 1,
            };
            if side != Side::After {
                at -= 1;
            }
            match out.last_mut() {
                _ if n == 0 => {}
                Some(last) if last.at == at + i64::from(n < 0) && last.n.signum() == n => (last.at, last.n) = (at, last.n + n),
                _ => out.push(Moved { story: *story, container: s.container.clone(), at, n }),
            }
        }
        out
    }

    /// Moves a selection the history keeps past these blocks, to the same text.
    fn carry(sel: &mut (StoryId, Selection), by: &[Moved]) {
        for by in by.iter().filter(|by| by.story == sel.0) {
            let level = by.container.len();
            for p in [&mut sel.1.anchor, &mut sel.1.focus] {
                let Some(at) = p.path.0.get(level).map(|at| i64::from(*at)).filter(|_| p.path.0.starts_with(&by.container)) else {
                    continue;
                };
                p.path.0[level] = if by.n > 0 && at >= by.at { at + by.n } else { at.min(by.at.max(at + by.n)) } as u32;
            }
        }
    }

    /// [`Self::over`] for several, one after another.
    fn all_over(by: Vec<Moved>, step: &mut WStep, done: bool) -> Vec<Moved> {
        let mut out: Vec<Moved> = Vec::new();
        for by in by.into_iter().flat_map(|by| by.over(step, done)) {
            match out.last_mut() {
                // What was in two parts here may not be any more: each would go past all there is.
                Some(last)
                    if last.n < 0 && by.n < 0 && last.at == by.at - by.n && last.story == by.story && last.container == by.container =>
                {
                    (last.at, last.n) = (by.at, last.n + by.n);
                }
                _ => out.push(by),
            }
        }
        out
    }

    /// Moves a step in the history past these blocks, and gives them as they are on its other side, one
    /// after another: before a step that's `done`, or after one that isn't.
    fn over(mut self, step: &mut WStep, done: bool) -> Vec<Moved> {
        let WStep::Text(story, s) = step else { return vec![self] };
        let (level, own) = (self.container.len(), s.container.len());
        if *story != self.story {
            return vec![self];
        }
        // It's in one of the blocks of their list, or they're in one of its.
        if own > level && s.container.starts_with(&self.container) {
            let at = i64::from(s.container[level]);
            s.container[level] = if self.n > 0 && at >= self.at { at + self.n } else { at.min(self.at.max(at + self.n)) } as u32;
            return vec![self];
        }
        let (from, (here, there)) = (i64::from(s.index), counts(s, done));
        let to = from + here;
        if own < level && self.container.starts_with(&s.container) {
            let at = i64::from(self.container[own]);
            if at >= to {
                self.container[own] = (at + there - here) as u32;
            } else if at >= from {
                let sides = sides(s);
                let i = nth_here(&sides, (at - from) as usize, done);
                if sides.get(i) != Some(&Side::Both) {
                    return Vec::new();
                }
                self.container[own] = (from + there_before(&sides[..i], done)) as u32;
            }
            return vec![self];
        }
        if s.container != self.container {
            return vec![self];
        }
        if self.n > 0 {
            if self.at <= from {
                s.index = (from + self.n) as u32;
            } else if self.at >= to {
                self.at += there - here;
            } else {
                // Among its own, right after the one above.
                let mut sides = sides(s);
                let i = nth_here(&sides, (self.at - from - 1) as usize, done) + 1;
                self.at = from + there_before(&sides[..i], done);
                sides.splice(i..i, std::iter::repeat_n(Side::Both, self.n as usize));
                s.sides = Some(sides);
            }
            return vec![self];
        }
        // Below its own, among them and above, in that order.
        let end = self.at - self.n;
        let mut out = Vec::new();
        if end > to {
            let at = self.at.max(to);
            out.push(Moved { at: at + there - here, n: at - end, ..self.clone() });
        }
        let (first, last) = (self.at.max(from), end.min(to));
        if first < last {
            let mut sides = sides(s);
            for k in (first..last).rev() {
                let i = nth_here(&sides, (k - from) as usize, done);
                if sides[i] == Side::Both {
                    out.push(Moved { at: from + there_before(&sides[..i], done), n: -1, ..self.clone() });
                }
                sides.remove(i);
            }
            s.sides = Some(sides);
        }
        if self.at < from {
            let n = self.at - from.min(end);
            s.index = (from + n) as u32;
            out.push(Moved { n, ..self });
        }
        out
    }
}

/// Where the `n`th block that's on this side of a step is in `sides`.
fn nth_here(sides: &[Side], n: usize, done: bool) -> usize {
    sides.iter().enumerate().filter(|(_, s)| is_here(**s, done)).nth(n).map_or(sides.len(), |(i, _)| i)
}

/// How many of `sides` are on the other side of a step.
fn there_before(sides: &[Side], done: bool) -> i64 {
    sides.iter().filter(|s| is_here(**s, !done)).count() as i64
}

/// Where the person is, with the ids of the paragraphs the selection's ends are in and what those say.
pub struct Mark {
    story: StoryId,
    sel: Selection,
    said: [Option<(String, String)>; 2],
}

/// How many letters two texts share from the start on, and then from the end back.
fn shared_ends(a: &str, b: &str) -> (usize, usize) {
    let same = a.bytes().zip(b.bytes()).take_while(|(a, b)| a == b).count();
    let rest = a.len().min(b.len()) - same;
    (same, a.bytes().rev().zip(b.bytes().rev()).take(rest).take_while(|(a, b)| a == b).count())
}

/// The paragraphs among which text that moved out of one is looked for: how many after it.
const SPLIT_OVER: u32 = 4;

/// How many of the paragraphs others split off are known as that, for undo.
const SPLITS_KEPT: usize = 256;

/// Moves a position past a splice, as [`map_pos`], also where that splits, joins or takes out paragraphs.
fn carry_past(p: &mut Pos, s: &Splice) {
    let level = s.container.len();
    let inside = p.path.0.len() == level + 1 && p.path.0.starts_with(&s.container);
    let at = inside.then(|| p.path.0[level].checked_sub(s.index)).flatten().map(|at| at as usize).filter(|at| *at < s.removed.len());
    let said = |blocks: &[Block]| {
        let text = |b: &Block| if let Block::Paragraph(p) = b { Some(text::flat(p).text) } else { None };
        blocks.iter().map(text).collect::<Option<Vec<_>>>()
    };
    let (Some(at), Some(was), Some(now)) =
        (at.filter(|_| s.removed.len() != 1 || s.inserted.len() != 1), said(&s.removed), said(&s.inserted))
    else {
        return map_pos(p, s);
    };
    if now.is_empty() {
        // What's after it is where it was.
        (p.path.0[level], p.offset) = (s.index, 0);
        return;
    }
    let mut at = was[..at].iter().map(|t| t.len() + 1).sum::<usize>() + p.offset as usize;
    let (was, all) = (was.join("\n"), now.join("\n"));
    let (same, _) = shared_ends(&was, &all);
    if at > same {
        at = (at + all.len()).saturating_sub(was.len()).max(same);
    }
    let mut i = 0;
    while i + 1 < now.len() && at > now[i].len() {
        at -= now[i].len() + 1;
        i += 1;
    }
    (p.path.0[level], p.offset) = (s.index + i as u32, at as u32);
}

/// Where a step as sent goes: the list, the first block it replaced and how many those were. It's from another
/// copy, so not trusted: numbers past any list's length are malformed.
fn place(step: &Value) -> Option<(Vec<u32>, usize, usize)> {
    let number = |v: &Value| u32::try_from(v.as_u64()?).ok().map(|n| n as usize);
    Some((serde_json::from_value(step["at"].clone()).ok()?, number(&step["index"])?, number(&step["n"])?))
}

/// Where the caret goes in the story of `step` after it: the end of what it put in, in its last paragraph.
pub(crate) fn caret_after(step: &WStep) -> Option<Pos> {
    let WStep::Text(_, s) = step else { return None };
    let last = s.inserted.len().checked_sub(1)?;
    let Block::Paragraph(p) = &s.inserted[last] else { return None };
    let now = text::flat(p).text;
    let was = match s.removed.last() {
        Some(Block::Paragraph(p)) => text::flat(p).text,
        _ => String::new(),
    };
    let same = was.chars().rev().zip(now.chars().rev()).take_while(|(a, b)| a == b).map(|(c, _)| c.len_utf8()).sum::<usize>();
    let mut path = s.container.clone();
    path.push(s.index + last as u32);
    Some(Pos::new(Path(path), (now.len() - same) as u32))
}

/// Moves a position past a splice: down when blocks were added above it, along when text was
/// typed before it in its own paragraph.
pub(super) fn map_pos(p: &mut Pos, s: &Splice) {
    let level = s.container.len();
    if p.path.0.len() <= level || p.path.0[..level] != s.container[..] {
        return;
    }
    let b = p.path.0[level];
    let end = s.index + s.removed.len() as u32;
    if b >= end {
        p.path.0[level] = (b as i64 + s.inserted.len() as i64 - s.removed.len() as i64).max(0) as u32;
    } else if b >= s.index && p.path.0.len() == level + 1 && s.removed.len() == 1 && s.inserted.len() == 1 {
        if let (Block::Paragraph(old), Block::Paragraph(new)) = (&s.removed[0], &s.inserted[0]) {
            let (was, now) = (text::flat(old).text, text::flat(new).text);
            let same = was.bytes().zip(now.bytes()).take_while(|(x, y)| x == y).count() as u32;
            if p.offset > same {
                p.offset = (p.offset as i64 + now.len() as i64 - was.len() as i64).max(same as i64) as u32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use office_core::model::{Body, Document, Paragraph};
    use office_core::{Compiler, Kind};
    use office_engine::pos::Path;

    use super::*;
    use crate::Words;
    use collab::TestNet;
    use office_engine::testing::each_case;

    fn bytes(paras: &[&str]) -> Vec<u8> {
        let mut doc = Document::new(Kind::Word);
        doc.body = Body::Flow { blocks: paras.iter().map(|t| Block::Paragraph(Paragraph::text(*t))).collect() };
        Compiler::new().with_layer(Words).write_as::<office_core::Docx>(&doc).unwrap()
    }

    impl collab::TestPeer for WordView {
        fn collab_start(&mut self, client: &str) {
            WordView::collab_start(self, client);
        }
        fn collab_take(&mut self) -> Option<Value> {
            WordView::collab_take(self)
        }
        fn collab_receive(&mut self, op: &Value) -> bool {
            WordView::collab_receive(self, op)
        }
        fn collab_receive_all(&mut self, ops: &[Value]) -> bool {
            WordView::collab_receive_all(self, ops)
        }
        fn collab_unsent(&mut self) -> Value {
            WordView::collab_unsent(self)
        }
        fn collab_put_back(&mut self, changes: &Value, count: u64) -> usize {
            WordView::collab_put_back(self, changes, count)
        }
        fn collab_adopt(&mut self, ops: &[Value], unsent: &Value, count: u64) -> usize {
            WordView::collab_adopt(self, ops, unsent, count)
        }
    }

    /// Copies of one document, and a relay that orders what they send.
    struct Room(collab::TestRoom<WordView>);

    impl std::ops::Deref for Room {
        type Target = collab::TestRoom<WordView>;
        fn deref(&self) -> &Self::Target {
            &self.0
        }
    }

    impl std::ops::DerefMut for Room {
        fn deref_mut(&mut self) -> &mut Self::Target {
            &mut self.0
        }
    }

    impl Room {
        fn new(paras: &[&str], n: usize) -> Room {
            let b = bytes(paras);
            Room(collab::TestRoom::from_views((0..n).map(|_| WordView::open(&b).unwrap()).collect()))
        }

        fn texts(&self, i: usize) -> Vec<String> {
            texts(&self.views[i])
        }

        fn agree(&self) -> Vec<String> {
            let first = self.texts(0);
            for i in 1..self.views.len() {
                assert_eq!(self.texts(i), first, "copy {i} differs");
            }
            let mut seen = std::collections::HashSet::new();
            let twice = self.views[0].blocks(StoryId::Body).iter().filter_map(block_id).find(|id| !seen.insert(*id));
            assert_eq!(twice, None, "two paragraphs have one id");
            first
        }
    }

    fn texts(v: &WordView) -> Vec<String> {
        v.blocks(StoryId::Body)
            .iter()
            .map(|b| match b {
                Block::Paragraph(p) => text::flat(p).text,
                _ => "[block]".into(),
            })
            .collect()
    }

    fn caret(v: &mut WordView, block: u32, offset: u32) {
        v.set_selection(Selection::caret(Pos::new(Path::top(block), offset)));
    }

    #[test]
    fn multi_line_paste_shifts_the_following_caret_and_survives_recovery() {
        let mut room = Room::new(&["abcd", "after"], 2);
        caret(&mut room.views[0], 0, 2);
        caret(&mut room.views[1], 1, 3);
        room.views[0].paste("ONE\n\ntwo", None);
        room.sync();
        assert_eq!(room.agree(), ["abONE", "", "twocd", "after"]);
        assert_eq!(room.views[1].sel.focus, Pos::new(Path::top(3), 3));
        assert_eq!(room.views[0].paragraph_states(), room.views[1].paragraph_states());
        assert!(room.views[0].undo());
        room.sync();
        assert_eq!(room.agree(), ["abcd", "after"]);

        let b = bytes(&["abcd", "after"]);
        let mut v = WordView::open(&b).unwrap();
        v.recovery_start();
        caret(&mut v, 0, 2);
        v.paste("ONE\n\ntwo", None);
        let collab::JournalTake::Delta(op) = v.recovery_take() else { panic!() };
        let mut recovered = WordView::open(&b).unwrap();
        assert!(recovered.recovery_apply(&op));
        assert_eq!(texts(&recovered), ["abONE", "", "twocd", "after"]);
        assert_eq!(recovered.paragraph_states(), v.paragraph_states());
    }

    #[test]
    fn deleting_blocks_leaves_the_ones_around_them_as_they_were() {
        let mut room = Room::new(&["Title", "Body", "Next"], 2);
        // The first paragraph looks different from the second, on both copies.
        for v in &mut room.views {
            let Body::Flow { blocks } = &mut v.doc.body else { panic!() };
            let Block::Paragraph(p) = &mut blocks[0] else { panic!() };
            p.props.align = Some(office_core::model::Align::Center);
        }
        let second = room.views[1].body()[1].clone();
        assert_eq!(room.views[0].delete_blocks(&[], 0, 0), Ok(()));
        room.sync();
        assert_eq!(room.agree(), ["Body", "Next"]);
        assert_eq!(room.views[1].body()[0], second);
        // Undo puts it back, on every copy.
        assert!(room.views[0].undo());
        room.sync();
        assert_eq!(room.agree(), ["Title", "Body", "Next"]);
        // A list is never emptied, and blocks that aren't there aren't deleted.
        assert_eq!(room.views[0].delete_blocks(&[], 0, 2), Err("all"));
        assert_eq!(room.views[0].delete_blocks(&[], 2, 5), Err("missing"));
        // Nor is a paragraph that ends a section, which holds its page setup.
        let Body::Flow { blocks } = &mut room.views[0].doc.body else { panic!() };
        let Block::Paragraph(p) = &mut blocks[1] else { panic!() };
        let origin = office_core::xml::parse_element(
            r#"<w:p xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:pPr><w:sectPr/></w:pPr></w:p>"#,
        )
        .unwrap();
        p.origin = office_core::model::Origin::new(origin);
        assert_eq!(room.views[0].delete_blocks(&[], 1, 1), Err("section"));
        assert_eq!(room.views[0].delete_blocks(&[], 0, 2), Err("section"));
    }

    #[test]
    fn two_copies_deleting_the_last_blocks_at_once_leave_one() {
        for first in [0, 1] {
            let mut room = Room::new(&["One", "Two"], 2);
            assert_eq!(room.views[0].delete_blocks(&[], 0, 0), Ok(()));
            assert_eq!(room.views[1].delete_blocks(&[], 1, 1), Ok(()));
            room.send(first);
            room.send(1 - first);
            room.sync();
            let left = room.agree();
            assert_eq!(left.len(), 1, "{left:?}");
        }
    }

    #[test]
    fn two_copies_adding_paragraphs_at_the_end_at_once_keep_both() {
        for first in [0, 1] {
            let mut room = Room::new(&["Title", "Body"], 2);
            let mine = [("Ada's".to_string(), None)];
            let theirs = [("Bo's".to_string(), Some("Heading1".to_string())), ("More".to_string(), None)];
            assert_eq!(room.views[0].insert_paragraphs(&[], 2, &[1], &mine), Ok(()));
            // Past the end means at the end.
            assert_eq!(room.views[1].insert_paragraphs(&[], u32::MAX, &[1], &theirs), Ok(()));
            room.send(first);
            room.send(1 - first);
            room.sync();
            let all = room.agree();
            assert_eq!(all.len(), 5, "{all:?}");
            assert_eq!(&all[..2], ["Title", "Body"]);
            for t in ["Ada's", "Bo's", "More"] {
                assert!(all.iter().any(|x| x == t), "{all:?}");
            }
            // Each keeps its own style, and the one without takes the paragraph before's.
            let style = |t: &str| {
                room.views[0].body().iter().find_map(|b| match b {
                    Block::Paragraph(p) if text::flat(p).text == t => Some(p.props.style.clone()),
                    _ => None,
                })
            };
            assert_eq!(style("Bo's"), Some(Some("Heading1".into())));
            assert_eq!(style("More"), style("Body"));
        }
    }

    #[test]
    fn typing_reaches_every_copy() {
        let mut room = Room::new(&["One", "Two"], 2);
        caret(&mut room.views[0], 0, 3);
        room.views[0].insert_text("!");
        room.sync();
        assert_eq!(room.agree(), ["One!", "Two"]);
        // Origins come along, so the copies save the same file.
        let a = room.views[0].save().unwrap();
        let b = room.views[1].save().unwrap();
        let part = |b: &[u8]| office_core::opc::Package::read(b).unwrap().part("word/document.xml").unwrap().to_vec();
        assert_eq!(String::from_utf8(part(&a)).unwrap(), String::from_utf8(part(&b)).unwrap());
    }

    #[test]
    fn two_people_typing_in_one_paragraph_both_keep_their_text() {
        let mut room = Room::new(&["Hello world", "Other"], 2);
        // Copy 0 types at the start, copy 1 at the end, each word by word, sending as they go
        // and seeing the other's only later.
        caret(&mut room.views[0], 0, 0);
        caret(&mut room.views[1], 0, 11);
        for (a, b) in [("Oh, ", " and"), ("hi ", " more"), ("there ", "!")] {
            room.views[0].insert_text(a);
            room.views[1].insert_text(b);
            room.send(0);
            room.send(1);
            room.deliver();
        }
        room.sync();
        assert_eq!(room.agree(), ["Oh, hi there Hello world and more!", "Other"]);
        // Each caret is still where its person was typing.
        assert_eq!(room.views[0].sel.focus, Pos::new(Path::top(0), 13));
        assert_eq!(room.views[1].sel.focus, Pos::new(Path::top(0), 34));
    }

    #[test]
    fn changing_the_same_words_tells_the_loser_who_can_put_theirs_back() {
        let mut room = Room::new(&["one two three"], 2);
        let select = |v: &mut WordView| v.set_selection(Selection { anchor: Pos::new(Path::top(0), 4), focus: Pos::new(Path::top(0), 7) });
        select(&mut room.views[0]);
        room.views[0].insert_text("2");
        select(&mut room.views[1]);
        room.views[1].insert_text("too");
        room.sync();
        assert_eq!(room.agree(), ["one 2 three"]);
        assert_eq!(room.views[0].collab_lost(), json!([]));
        let lost = room.views[1].collab_lost();
        assert_eq!(lost, json!([{ "id": 1, "what": "paragraph", "text": "one too three", "restore": true }]));
        assert!(room.views[1].collab_restore(1));
        assert_eq!(room.views[1].collab_lost(), json!([]));
        room.sync();
        assert_eq!(room.agree(), ["one too three"]);
        // Putting it back is a change of its own, which undo takes back.
        assert!(room.views[1].undo());
        room.sync();
        assert_eq!(room.agree(), ["one 2 three"]);
    }

    #[test]
    fn pending_changes_survive_others_arriving() {
        let mut room = Room::new(&["One", "Two"], 2);
        caret(&mut room.views[0], 1, 3);
        room.views[0].insert_text("x");
        room.send(0);
        // Copy 0 keeps typing before its first change comes back.
        room.views[0].insert_text("y");
        caret(&mut room.views[1], 0, 0);
        room.views[1].insert_text(">");
        room.send(1);
        room.send(0);
        room.sync();
        assert_eq!(room.agree(), [">One", "Twoxy"]);
    }

    #[test]
    fn undo_takes_back_only_your_change_where_it_is_now() {
        let mut room = Room::new(&["One", "Two"], 2);
        caret(&mut room.views[0], 1, 3);
        room.views[0].insert_text(" more");
        room.sync();
        caret(&mut room.views[1], 0, 0);
        room.views[1].enter();
        room.sync();
        assert_eq!(room.agree(), ["", "One", "Two more"]);
        assert!(room.views[0].undo());
        room.sync();
        assert_eq!(room.agree(), ["", "One", "Two"]);
    }

    #[test]
    fn others_changes_stay_unsaved_after_sharing_stops() {
        let mut room = Room::new(&["One"], 2);
        caret(&mut room.views[1], 0, 3);
        room.views[1].insert_text("!");
        room.sync();
        room.views[0].collab_stop();
        assert!(room.views[0].is_dirty());
    }

    /// Three copies typing, splitting and joining paragraphs at random, sending and receiving
    /// in a random order: they always end up the same.
    #[test]
    fn random_edits_converge() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n.max(1)
        };
        for _ in 0..40 {
            let mut room = Room::new(&["Alpha", "", "Beta", "", "Gamma"], 3);
            for _ in 0..60 {
                let i = next(3) as usize;
                match next(6) {
                    0..=2 => {
                        let v = &mut room.views[i];
                        let paras = v.blocks(StoryId::Body).len() as u64;
                        let p = next(paras) as u32;
                        let len = match &v.blocks(StoryId::Body)[p as usize] {
                            Block::Paragraph(para) => text::len(para) as u64,
                            _ => 0,
                        };
                        caret(v, p, next(len + 1) as u32);
                        match next(4) {
                            0 => v.enter(),
                            1 => v.backspace(false),
                            _ => v.insert_text(["a", "b", "c"][next(3) as usize]),
                        }
                    }
                    3 => room.send(i),
                    4 => {
                        if !room.queue.is_empty() {
                            let op = room.queue.remove(0);
                            for v in &mut room.views {
                                v.collab_receive(&op);
                            }
                        }
                    }
                    _ => {
                        let _ = room.views[i].undo();
                    }
                }
            }
            room.sync();
            room.sync();
            room.agree();
        }
    }

    #[test]
    fn enter_before_text_with_tracking_on_gives_every_copy_the_same_ids() {
        let mut room = Room::new(&["Gamma"], 2);
        room.views[0].set_tracking(true);
        caret(&mut room.views[0], 0, 0);
        room.views[0].enter();
        room.sync();
        let ids = |v: &WordView| v.blocks(StoryId::Body).iter().map(|b| block_id(b).unwrap_or_default().to_string()).collect::<Vec<_>>();
        assert_eq!(room.agree(), ["", "Gamma"]);
        assert_eq!(ids(&room.views[0]), ids(&room.views[1]));
    }

    /// Copies quit with changes nobody has yet, and go on with them in another run: what they had is what
    /// they have, and nothing typed is lost on the way.
    #[test]
    fn random_copies_that_quit_go_on_where_they_were() {
        each_case(TestNet::rounds(120), |round| {
            let mut next = super::super::layout_tests::random(u64::from(round) + 3);
            let mut host = office_engine::measure::FixedMeasurer::default();
            let b = bytes(&["Alpha", "", "Beta", "", "Gamma"]);
            let mut room = Room::new(&["Alpha", "", "Beta", "", "Gamma"], 3);
            for step in 0..50 {
                let i = next(3) as usize;
                let v = &mut room.views[i];
                let paras = v.blocks(StoryId::Body).len() as u32;
                let p = next(paras);
                let len = match &v.blocks(StoryId::Body)[p as usize] {
                    Block::Paragraph(para) => text::len(para),
                    _ => 0,
                };
                caret(v, p, next(len + 1));
                match next(16) {
                    0..=2 => v.enter(),
                    3 => v.backspace(false),
                    4 => v.list(Some([ListKind::Bullets, ListKind::Numbers][next(2) as usize])),
                    5 => {
                        v.edit_header_footer(0, [StoryKind::Header, StoryKind::Footer][next(2) as usize]);
                        v.insert_text("h");
                        v.exit_header_footer();
                    }
                    6 => {
                        _ = v.insert_note(&mut host, [NoteKind::Footnote, NoteKind::Endnote][next(2) as usize]);
                        v.exit_header_footer();
                    }
                    7 => _ = v.undo(),
                    8 => v.set_tracking(next(2) == 0),
                    9 => room.send(i),
                    10 => room.deliver(),
                    11 | 12 => {
                        let was = room.texts(i);
                        let fresh = WordView::open(&b).unwrap();
                        room.restart(i, fresh);
                        assert_eq!(room.texts(i), was, "round {round}, step {step}");
                    }
                    _ => v.insert_text(["a", "b", "c"][next(3) as usize]),
                }
            }
            room.sync();
            room.sync();
            room.agree();
            let whole =
                |v: &WordView| v.blocks(StoryId::Body).iter().map(|b| blocks_fingerprint(std::slice::from_ref(b))).collect::<Vec<_>>();
            for v in &room.views[1..] {
                assert_eq!(whole(v), whole(&room.views[0]), "round {round}");
            }
        });
    }

    /// Copies split, both sides type on, and then come together: everyone ends up the same, and every word that
    /// anyone had heard or typed is there once, unless someone is told that it didn't fit.
    #[test]
    fn random_histories_that_split_come_together() {
        let b = bytes(&["Alpha one two", "Beta", "Gamma three four", "Delta"]);
        // One letter each, so nothing can be typed in the middle.
        let words = |v: &WordView| -> Vec<char> { texts(v).concat().chars().filter(|c| *c >= '\u{4e00}').collect() };
        each_case(TestNet::rounds(300), |round| {
            let (mut typed, mut heard) = (0, std::collections::BTreeSet::new());
            let edit = |v: &mut WordView, _: usize, next: collab::TestDice| {
                let p = next(v.blocks(StoryId::Body).len() as u32);
                if next(3) == 0 {
                    let text = &texts(v)[p as usize];
                    caret(v, p, text.floor_char_boundary(next(text.len() as u32 + 1) as usize) as u32);
                }
                if next(8) == 0 {
                    v.enter();
                } else {
                    typed += 1;
                    v.insert_text(&char::from_u32(0x4e00 + typed).unwrap().to_string());
                }
            };
            let mut next = super::super::layout_tests::random(u64::from(round) + 11);
            let room =
                collab::TestSplit::story(&mut next, || WordView::open(&b).unwrap(), edit, |room, i| heard.extend(words(&room.views[i])));
            for v in &room.views[1..] {
                assert_eq!(whole(v), whole(&room.views[0]), "round {round}");
            }
            assert!(room.views.iter().all(|v| !v.collab_pending()), "round {round}");
            let lost: Vec<String> = room.views.iter().map(|v| v.collab_lost().to_string()).chain(room.told).collect();
            let mut there = words(&room.views[0]);
            there.sort_unstable();
            let twice: Vec<char> = there.windows(2).filter(|w| w[0] == w[1]).map(|w| w[0]).collect();
            assert!(twice.is_empty(), "round {round}: {twice:?} are there twice\n{:#?}", texts(&room.views[0]));
            for w in heard {
                let times = words(&room.views[0]).iter().filter(|t| **t == w).count();
                let told = lost.iter().any(|l| l.contains(w));
                assert!(times == 1 || times == 0 && told, "round {round}: {w} is there {times} times\n{:#?}", texts(&room.views[0]));
            }
        });
    }

    /// Two letters went as one change, and their author crashed with only the first on disk and went on elsewhere with
    /// that. Whoever comes there with both can't bring the second any more, so they're told, and can put it back.
    #[test]
    fn a_change_that_is_there_in_part_is_told() {
        let mut room = collab::TestSplit::new((0..3).map(|_| WordView::open(&bytes(&["One"])).unwrap()).collect());
        let types = |v: &mut WordView, what: &str| {
            caret(v, 0, text::len(pos::para(v.blocks(StoryId::Body), &Path::top(0)).unwrap()));
            v.insert_text(what);
        };
        types(&mut room.views[0], "x");
        room.send(0);
        types(&mut room.views[0], "a");
        room.note(0);
        types(&mut room.views[0], "b");
        room.arrive(0);
        room.hear(0, 1);
        room.send(0);
        room.arrive(0);
        assert_eq!(room.lines[0].len(), 2);
        room.hear(1, 2);
        assert_eq!(texts(&room.views[1]), ["Onexab"]);
        room.crash(0, WordView::open(&bytes(&["One"])).unwrap());
        assert_eq!(texts(&room.views[0]), ["Onexa"]);
        room.split(&[0, 2]);
        room.send(0);
        room.arrive(0);
        room.over(1, WordView::open(&bytes(&["One"])).unwrap(), 0);
        assert_eq!(texts(&room.views[1]), ["Onexab"]);
        room.settle();
        assert!(room.views.iter().all(|v| texts(v) == ["Onexa"]), "{:?}", room.views.iter().map(texts).collect::<Vec<_>>());
        let lost = room.views[1].collab_lost();
        assert_eq!((lost.as_array().unwrap().len(), &lost[0]["text"]), (1, &json!("Onexab")), "{lost}");
        assert!(room.views[1].collab_restore(lost[0]["id"].as_u64().unwrap()));
        room.settle();
        assert!(room.views.iter().all(|v| texts(v) == ["Onexab"]), "{:?}", room.views.iter().map(texts).collect::<Vec<_>>());
    }

    /// What someone types after they went back has other numbers than what they bring of their own, also when their clock
    /// went back too, which new numbers go by. Else it's taken for a part of that, and gone.
    #[test]
    fn typing_after_going_back_is_new() {
        let mut room = collab::TestSplit::new((0..2).map(|_| WordView::open(&bytes(&["One"])).unwrap()).collect());
        let types = |v: &mut WordView, what: &str| {
            caret(v, 0, text::len(pos::para(v.blocks(StoryId::Body), &Path::top(0)).unwrap()));
            v.insert_text(what);
        };
        let goes = |room: &mut collab::TestSplit<WordView>| {
            room.send(0);
            room.arrive(0);
        };
        types(&mut room.views[0], "x");
        room.send(0);
        for letter in ["a", "b"] {
            types(&mut room.views[0], letter);
            room.views[0].collab_stage();
        }
        room.arrive(0);
        room.hear(0, 1);
        goes(&mut room);
        assert_eq!(room.lines[0][1]["steps"]["own"], json!([2, 3]));
        room.hear(0, 1);
        let unsent = room.views[0].collab_unsent();
        let mut v = WordView::open(&bytes(&["One"])).unwrap();
        v.collab_start("c0");
        v.collab_receive(&room.lines[0][0]);
        v.collab_adopt(&room.lines[0][1..], &unsent, 0);
        types(&mut v, "z");
        room.lines[0].truncate(1);
        room.got[0] = 1;
        room.views[0] = v;
        room.settle();
        assert!(room.views.iter().all(|v| texts(v) == ["Onexabz"]), "{:?}", room.views.iter().map(texts).collect::<Vec<_>>());
    }

    /// The same with everything else people do in the same few paragraphs.
    #[test]
    fn random_histories_of_all_kinds_come_together() {
        let b = bytes(&["The quick brown fox", "", "jumps over"]);
        each_case(TestNet::rounds(200), |round| {
            let edit = |v: &mut WordView, i: usize, next: collab::TestDice| {
                let mut host = office_engine::measure::FixedMeasurer::default();
                let p = next(v.blocks(StoryId::Body).len() as u32);
                let len = match &v.blocks(StoryId::Body)[p as usize] {
                    Block::Paragraph(para) => text::len(para),
                    _ => 0,
                };
                if next(3) == 0 {
                    caret(v, p, next(len + 1));
                }
                match next(14) {
                    0 => v.enter(),
                    1 => _ = v.undo(),
                    2 => _ = v.redo(),
                    3 if len > 3 => {
                        v.set_selection(Selection { anchor: Pos::new(Path::top(p), 0), focus: Pos::new(Path::top(p), 3) });
                        v.format(&|r| r.bold = Some(true));
                    }
                    4 | 5 => v.backspace(false),
                    6 => v.list(Some([ListKind::Bullets, ListKind::Numbers][next(2) as usize])),
                    7 => {
                        v.edit_header_footer(0, [StoryKind::Header, StoryKind::Footer][next(2) as usize]);
                        v.insert_text("h");
                        v.exit_header_footer();
                    }
                    8 => {
                        _ = v.insert_note(&mut host, [NoteKind::Footnote, NoteKind::Endnote][next(2) as usize]);
                        v.exit_header_footer();
                    }
                    9 => v.set_tracking(next(2) == 0),
                    _ => v.insert_text(["a", "b", "c", "d", "e"][i]),
                }
            };
            let mut next = super::super::layout_tests::random(u64::from(round) + 77);
            let room = collab::TestSplit::story(&mut next, || WordView::open(&b).unwrap(), edit, |_, _| {});
            for v in &room.views[1..] {
                assert_eq!(whole(v), whole(&room.views[0]), "round {round}");
            }
            assert!(room.views.iter().all(|v| !v.collab_pending()), "round {round}");
        });
    }

    fn whole(v: &WordView) -> Vec<String> {
        v.blocks(StoryId::Body).iter().map(|b| blocks_fingerprint(std::slice::from_ref(b))).collect()
    }

    /// What a copy shows, with `|` where its caret is.
    fn shown(v: &WordView) -> Vec<String> {
        let mut all = texts(v);
        let at = &v.selection().focus;
        all[at.path.block() as usize].insert(at.offset as usize, '|');
        all
    }

    /// One presses Enter and types on, the other types: whoever is first, both have it all, and each
    /// caret is still behind what its person typed.
    #[test]
    fn enter_and_typing_in_one_paragraph_both_count() {
        for first in [0, 1] {
            for (enter_at, type_at, enters, types) in [
                (5, 5, ["OmegaWho", "Hi|"], ["OmegaWho|", "Hi"]),
                (2, 5, ["Om", "Hi|egaWho"], ["Om", "HiegaWho|"]),
                (5, 2, ["OmWhoega", "Hi|"], ["OmWho|ega", "Hi"]),
                (2, 2, ["OmWho", "Hi|ega"], ["OmWho|", "Hiega"]),
            ] {
                let mut room = Room::new(&["Alpha", "Omega", "End"], 2);
                caret(&mut room.views[0], 1, enter_at);
                room.views[0].enter();
                room.views[0].insert_text("Hi");
                caret(&mut room.views[1], 1, type_at);
                ["W", "h", "o"].iter().for_each(|c| room.views[1].insert_text(c));
                room.send(first);
                room.send(1 - first);
                room.sync();
                room.agree();
                let case = format!("enter at {enter_at}, typing at {type_at}, copy {first} first");
                assert_eq!(shown(&room.views[0])[1..3], enters, "{case}");
                assert_eq!(shown(&room.views[1])[1..3], types, "{case}");
                assert_eq!(texts(&room.views[0]).len(), 4, "{case}");
                for v in &room.views {
                    assert_eq!(v.collab_lost(), json!([]), "{case}");
                }
                // Each takes back their own, and only that.
                for (i, left) in [(1, vec!["Alpha", "Omega", "End"]), (0, vec!["Alpha", "Omega", "End"])] {
                    while room.views[i].undo() {}
                    room.sync();
                    let now = room.agree();
                    if i == 0 {
                        assert_eq!(now, left, "{case}");
                    } else {
                        assert!(!now.concat().contains("Who"), "{case}: {now:?}");
                    }
                }
            }
        }
    }

    /// The same at the start of the paragraph: the typing goes along with the text it's before.
    #[test]
    fn enter_and_typing_at_the_start_of_a_paragraph_both_count() {
        for first in [0, 1] {
            let mut room = Room::new(&["Alpha", "Omega"], 2);
            caret(&mut room.views[0], 1, 0);
            room.views[0].enter();
            caret(&mut room.views[1], 1, 0);
            room.views[1].insert_text("Who");
            room.send(first);
            room.send(1 - first);
            room.sync();
            assert_eq!(room.agree(), ["Alpha", "", "WhoOmega"]);
            assert_eq!(shown(&room.views[1]), ["Alpha", "", "Who|Omega"]);
        }
    }

    #[test]
    fn two_people_splitting_one_paragraph_both_count() {
        for (a, b, both) in [(2, 4, ["Al", "ph", "a"]), (4, 2, ["Al", "ph", "a"]), (3, 3, ["Alp", "", "ha"])] {
            let mut room = Room::new(&["Alpha"], 2);
            for (i, at) in [(0, a), (1, b)] {
                caret(&mut room.views[i], 0, at);
                room.views[i].enter();
            }
            room.sync();
            assert_eq!(room.agree(), both);
        }
    }

    /// What's left of a text doesn't say which of two spaces went, or which `<`.
    #[test]
    fn two_deletions_beside_each_other_leave_nothing_of_either() {
        for (first, one, other) in
            [(0, (3, 7), (7, 11)), (1, (3, 7), (7, 11)), (0, (7, 11), (3, 7)), (0, (4, 8), (3, 11)), (0, (3, 7), (3, 7))]
        {
            let mut room = Room::new(&["the cat sat."], 2);
            for (i, (from, to)) in [(0, one), (1, other)] {
                room.views[i].set_selection(Selection { anchor: Pos::new(Path::top(0), from), focus: Pos::new(Path::top(0), to) });
                room.views[i].delete_forward(false);
            }
            room.send(first);
            room.send(1 - first);
            room.sync();
            assert_eq!(room.agree(), [if one == other { "the sat." } else { "the." }]);
        }
        // One can look as if it was within the other.
        for (text, one, other, left) in [("a a baab", (2, 6), (6, 7), "a b"), ("abbbaaaaa ", (6, 7), (8, 10), "abbbaaa")] {
            for first in [0, 1] {
                let mut room = Room::new(&[text], 2);
                for (i, (from, to)) in [(0, one), (1, other)] {
                    room.views[i].set_selection(Selection { anchor: Pos::new(Path::top(0), from), focus: Pos::new(Path::top(0), to) });
                    room.views[i].delete_forward(false);
                }
                room.send(first);
                room.send(1 - first);
                room.sync();
                assert_eq!(room.agree(), [left]);
            }
        }
        let mut room = Room::new(&["ab"], 2);
        caret(&mut room.views[0], 0, 1);
        room.views[0].insert_text("<x>");
        room.sync();
        caret(&mut room.views[1], 0, 4);
        room.views[1].insert_text("<y>");
        room.sync();
        room.views.iter_mut().for_each(|v| assert!(v.undo()));
        room.sync();
        assert_eq!(room.agree(), ["ab"]);
    }

    /// Backspace at the start of a paragraph, against typing in either half and splitting the second.
    #[test]
    fn joining_two_paragraphs_and_editing_them_both_count() {
        for first in [0, 1] {
            for (block, at, word, both) in [
                (0, 3, Some("X"), vec!["OneXTwo"]),
                (0, 1, Some("X"), vec!["OXneTwo"]),
                (1, 0, Some("X"), vec!["OneXTwo"]),
                (1, 3, Some("X"), vec!["OneTwoX"]),
                (1, 1, None, vec!["OneT", "wo"]),
                (0, 1, None, vec!["O", "neTwo"]),
            ] {
                let mut room = Room::new(&["One", "Two"], 2);
                caret(&mut room.views[0], 1, 0);
                room.views[0].backspace(false);
                caret(&mut room.views[1], block, at);
                match word {
                    Some(word) => room.views[1].insert_text(word),
                    None => room.views[1].enter(),
                }
                room.send(first);
                room.send(1 - first);
                room.sync();
                assert_eq!(room.agree(), both, "{word:?} in {block} at {at}, copy {first} first");
            }
        }
    }

    /// Making several paragraphs a list, while someone types in one of them.
    #[test]
    fn formatting_paragraphs_and_typing_in_one_both_count() {
        for first in [0, 1] {
            let mut room = Room::new(&["One", "Two", "Three"], 2);
            room.views[0].set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(2), 5) });
            room.views[0].list(Some(ListKind::Bullets));
            caret(&mut room.views[1], 1, 3);
            room.views[1].insert_text("!");
            room.send(first);
            room.send(1 - first);
            room.sync();
            assert_eq!(room.agree(), ["One", "Two!", "Three"]);
            for v in &room.views {
                let listed = |b: &Block| matches!(b, Block::Paragraph(p) if crate::list_of(&v.doc, p).is_some());
                assert!(v.blocks(StoryId::Body).iter().all(listed));
            }
        }
    }

    /// A change that can't merge leaves the caret where it was made, not at the start of the document.
    #[test]
    fn the_caret_of_a_lost_change_stays_near_it() {
        let mut room = Room::new(&["Alpha", "one two three", "Omega"], 2);
        caret(&mut room.views[0], 1, 7);
        room.views[0].backspace(true);
        room.views[0].insert_text("2");
        room.send(0);
        // Over the same word, and then a new paragraph at the end.
        let v = &mut room.views[1];
        v.set_selection(Selection { anchor: Pos::new(Path::top(1), 4), focus: Pos::new(Path::top(1), 7) });
        v.insert_text("zwei");
        v.enter();
        v.insert_text("Hi");
        room.sync();
        assert_eq!(room.agree(), ["Alpha", "one 2 three", "Omega"]);
        assert_eq!(room.views[1].selection().focus.path, Path::top(1), "{:?}", shown(&room.views[1]));
    }

    /// Three people in the same few paragraphs, typing words, splitting and joining, on connections of
    /// different speeds: every word is there once, unless its author hears that it isn't.
    #[test]
    fn random_words_and_new_paragraphs_all_count() {
        each_case(TestNet::rounds(300), |round| {
            let mut next = super::super::layout_tests::random(u64::from(round) + 29);
            let mut room = Room::new(&["Alpha beta", "Gamma"], 3);
            let mut net = TestNet::new(&[1.0, 40.0, 150.0]);
            let mut words: Vec<(usize, String)> = Vec::new();
            let mut merged = 0;
            for step in 0..40u32 {
                let i = next(3) as usize;
                let v = &mut room.views[i];
                let p = next(v.blocks(StoryId::Body).len() as u32);
                let said = texts(v)[p as usize].clone();
                // Not inside a word.
                let gaps: Vec<u32> = (0..=said.len())
                    .filter(|&i| said[..i].matches('<').count() == said[..i].matches('>').count())
                    .map(|i| i as u32)
                    .collect();
                let at = gaps[next(gaps.len() as u32) as usize];
                caret(v, p, at);
                match next(6) {
                    0 | 1 => v.enter(),
                    2 => {
                        caret(v, p, 0);
                        v.backspace(false);
                    }
                    _ => {
                        for part in ["<", &format!("{i}-{step}"), ">"] {
                            v.insert_text(part);
                        }
                        words.push((i, format!("<{i}-{step}>")));
                    }
                }
                net.flush(&mut room, i);
                net.until(&mut room, net.now + f64::from(next(60)));
                merged += usize::from(room.views.iter().any(|v| v.collab_pending()));
            }
            net.settle(&mut room);
            let there = room.agree().join("\n");
            for (i, word) in &words {
                let lost = room.views[*i].collab_lost().to_string();
                let n = there.matches(word.as_str()).count();
                assert!(n == 1 || n == 0 && lost != "[]", "round {round}: {word} is there {n} times\n{there}\n{lost}");
            }
            assert!(merged > 0);
        });
    }

    /// A change that was on its way when the connection was lost goes again as it is by then, when the others made
    /// more changes meanwhile than copies keep.
    #[test]
    fn a_change_that_comes_very_late_still_counts() {
        let mut room = Room::new(&["One", "Two", "Three"], 3);
        caret(&mut room.views[0], 1, 3);
        room.views[0].insert_text("!");
        assert!(room.views[0].collab_take().is_some());
        // (Nobody gets that. What's typed after it waits.)
        room.views[0].insert_text("?");
        caret(&mut room.views[1], 0, 0);
        room.views[1].enter();
        room.sync();
        caret(&mut room.views[1], 3, 5);
        for _ in 0..600 {
            room.views[1].insert_text("x");
            room.send(1);
            room.deliver();
        }
        let out = room.views[0].collab_out().unwrap();
        room.seq += 1;
        let op = json!({ "seq": room.seq, "client": "c0", "id": out["id"], "base": out["base"], "steps": out["steps"] });
        room.queue.push(op);
        room.sync();
        let texts = room.agree();
        assert_eq!(texts[..3], ["", "One", "Two!?"]);
        assert_eq!(room.views[0].collab_lost(), json!([]));
    }

    /// A copy whose connection was down catches up with `n` changes someone made meanwhile, all over `paras`
    /// paragraphs, with a change of its own out with the relay and more waiting. Returns how much work that was.
    fn catch_up(n: usize, paras: u32) -> usize {
        let text = "the quick brown fox jumps over the lazy dog ".repeat(4);
        let mut room = Room::new(&vec![text.as_str(); paras as usize], 2);
        caret(&mut room.views[0], 0, 9);
        room.views[0].insert_text("(out)");
        assert!(room.views[0].collab_take().is_some());
        for i in 1..5 {
            caret(&mut room.views[0], i % paras, 20);
            room.views[0].insert_text("(waiting)");
            room.views[0].collab_stage();
        }
        let mut next = super::super::layout_tests::random(5);
        let mut missed = Vec::new();
        for _ in 0..n {
            caret(&mut room.views[1], next(paras), next(170));
            room.views[1].insert_text("x");
            let mut op = room.views[1].collab_take().unwrap();
            room.seq += 1;
            (op["seq"], op["client"]) = (json!(room.seq), json!("c1"));
            room.views[1].collab_receive(&op);
            missed.push(op);
        }
        let before = super::super::gaps::WORK.get();
        missed.iter().for_each(|op| _ = room.views[0].collab_receive(op));
        let now = texts(&room.views[0]).join(" ");
        assert!(now.contains("(out)") && now.matches("(waiting)").count() == 4, "{now}");
        super::super::gaps::WORK.get() - before
    }

    /// Nothing made here is lost however much the others did to the same paragraph. And each change that comes in
    /// is as much work as the one before it: the one that's out has gone past those already.
    #[test]
    fn catching_up_costs_the_same_for_each_change() {
        for (n, paras) in [(300, 1), (300, 50)] {
            let work = catch_up(n, paras);
            assert!(work < n * 20, "{n} in {paras}: {work}");
        }
    }

    /// A crash right after changes went out: the disk still has them as waiting.
    #[test]
    fn nothing_is_made_twice_when_the_disk_was_behind() {
        each_case(TestNet::rounds(200), |round| {
            let mut next = super::super::layout_tests::random(u64::from(round) + 11);
            let (paras, b) = (["Alpha", "Beta", "Gamma"], bytes(&["Alpha", "Beta", "Gamma"]));
            let mut room = Room::new(&paras, 3);
            let mut net = TestNet::new(&[1.0, 40.0, 60.0]);
            let mut noted = (0, serde_json::json!([]));
            // Words made nowhere else, and whether they have to be there in the end, unless their maker
            // heard that someone else's change took their place: `None` before they're on its disk.
            let mut words: Vec<(String, Option<bool>)> = Vec::new();
            let mut lost = String::new();
            for step in 0..40u32 {
                let i = next(3) as usize;
                let v = &mut room.views[i];
                let p = next(v.blocks(StoryId::Body).len() as u32);
                let Block::Paragraph(para) = &v.blocks(StoryId::Body)[p as usize] else { continue };
                let len = text::len(para);
                caret(v, p, if next(2) == 0 { len } else { 0 });
                if next(6) == 0 {
                    v.enter();
                } else {
                    let word = format!("<{step}>");
                    v.insert_text(&word);
                    words.push((word, (i != 1).then_some(true)));
                }
                net.flush(&mut room, i);
                net.until(&mut room, net.now + f64::from(next(50)));
                match next(8) {
                    0 | 1 => {
                        noted = net.note(&mut room, 1);
                        words.iter_mut().for_each(|w| _ = w.1.get_or_insert(true));
                    }
                    2 => {
                        words.iter_mut().for_each(|w| _ = w.1.get_or_insert(false));
                        // Those that had lost already, and weren't told of yet.
                        let here = room.texts(1).join("\n");
                        words.iter_mut().filter(|w| !here.contains(&w.0)).for_each(|w| w.1 = Some(false));
                        lost += &room.views[1].collab_lost().to_string();
                        net.crash(&mut room, 1, WordView::open(&b).unwrap(), &noted);
                        if next(2) == 0 {
                            let word = format!("<{step}!>");
                            caret(&mut room.views[1], 0, 0);
                            room.views[1].insert_text(&word);
                            words.push((word, Some(true)));
                        }
                        noted = net.note(&mut room, 1);
                        net.back(&mut room, 1);
                    }
                    _ => {}
                }
            }
            net.settle(&mut room);
            room.agree();
            let all = room.texts(0).join("\n");
            room.views.iter().for_each(|v| lost += &v.collab_lost().to_string());
            for (word, there) in &words {
                let n = all.matches(word.as_str()).count();
                let told = lost.contains(word.as_str());
                assert!(
                    n == 1 || n == 0 && (told || *there != Some(true)),
                    "round {round}: {word} is there {n} times, told {told}, in\n{all}"
                );
            }
        });
    }

    #[test]
    fn typing_lands_where_it_was_made_past_several_changes() {
        let mut room = Room::new(&["Alpha", "Bravo", "Charlie", "Delta", "Same", "Same"], 2);
        // Copy 0 joins Charlie and Delta, then splits Alpha.
        caret(&mut room.views[0], 3, 0);
        room.views[0].backspace(false);
        room.send(0);
        caret(&mut room.views[0], 0, 2);
        room.views[0].enter();
        room.send(0);
        // Before either arrives, copy 1 splits Bravo and types in the first Same.
        caret(&mut room.views[1], 1, 2);
        room.views[1].enter();
        room.send(1);
        caret(&mut room.views[1], 5, 4);
        room.views[1].insert_text("!");
        room.send(1);
        room.sync();
        room.sync();
        let texts = room.agree();
        assert_eq!(texts[texts.len() - 2..], ["Same!", "Same"]);
    }

    /// Each copy's tracked changes: (kind, author, text).
    fn changes(v: &WordView) -> Vec<(crate::RevisionKind, String, String)> {
        v.revisions().into_iter().map(|r| (r.kind, r.author, r.text)).collect()
    }

    #[test]
    fn tracked_changes_and_accepting_them_reach_the_other_copies() {
        let mut room = Room::new(&["Payment is due on delivery.", "Either party may end it."], 2);
        room.views[0].set_author("Ann");
        room.views[1].set_author("Bob");
        // Turning tracking on is the document's setting: the other copy follows.
        room.views[0].set_tracking(true);
        room.sync();
        assert!(room.views[1].tracking());

        // Both edit at once, each change marked with its author.
        caret(&mut room.views[0], 0, 15);
        room.views[0].insert_text("in full ");
        room.views[1].set_selection(Selection { anchor: Pos::new(Path::top(1), 17), focus: Pos::new(Path::top(1), 24) });
        room.views[1].backspace(false);
        room.views[1].set_selection(Selection { anchor: Pos::new(Path::top(1), 0), focus: Pos::new(Path::top(1), 6) });
        room.views[1].toggle(super::super::Toggle::Bold);
        room.send(0);
        room.send(1);
        room.reorder();
        room.sync();
        room.agree();
        let both = changes(&room.views[0]);
        assert_eq!(both, changes(&room.views[1]));
        assert_eq!(
            both,
            vec![
                (crate::RevisionKind::Insertion, "Ann".into(), "in full ".into()),
                (crate::RevisionKind::Formatting, "Bob".into(), String::new()),
                (crate::RevisionKind::Deletion, "Bob".into(), "end it.".into()),
            ]
        );
        // The copies save the same marks.
        let xml = |v: &mut WordView| {
            let bytes = v.save().unwrap();
            let pkg = office_core::opc::Package::read(&bytes).unwrap();
            String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap()
        };
        let a = xml(&mut room.views[0]);
        assert_eq!(a, xml(&mut room.views[1]));
        assert!(a.contains(r#"w:author="Ann""#) && a.contains(r#"<w:del "#) && a.contains("rPrChange"), "{a}");

        // Accepting one in one copy and rejecting another in the other: both see both.
        assert_eq!(room.views[1].resolve_revision(0, true), 1);
        room.send(1);
        assert_eq!(room.views[0].resolve_revision(2, false), 1);
        room.send(0);
        room.sync();
        room.agree();
        assert_eq!(changes(&room.views[0]), changes(&room.views[1]));
        assert_eq!(changes(&room.views[0]).iter().map(|c| c.0).collect::<Vec<_>>(), vec![crate::RevisionKind::Formatting]);
        assert_eq!(room.texts(0), vec!["Payment is due in full on delivery.", "Either party may end it."]);

        // Undo in a shared copy takes its tracked edit back everywhere.
        caret(&mut room.views[0], 1, 24);
        room.views[0].insert_text(" Today.");
        room.sync();
        assert!(room.views[0].undo());
        room.sync();
        room.agree();
        assert_eq!(room.texts(1)[1], "Either party may end it.");
    }

    /// A shared copy with two Word paragraphs of markup.
    fn marked_room(body: &str) -> Room {
        let bytes = bytes(&[]);
        let mut pkg = office_core::opc::Package::read(&bytes).unwrap();
        let text = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
        let text = text.replacen("<w:body>", &format!("<w:body>{body}"), 1);
        pkg.replace("word/document.xml", text.into_bytes()).unwrap();
        let b = pkg.to_bytes().unwrap();
        Room(collab::TestRoom::from_views((0..2).map(|_| WordView::open(&b).unwrap()).collect()))
    }

    #[test]
    fn undoing_an_accepted_change_leaves_anothers_decision_alone() {
        let body = r#"<w:p><w:r><w:rPr><w:b/><w:rPrChange w:id="1" w:author="X"><w:rPr/></w:rPrChange></w:rPr><w:t>one</w:t></w:r><w:r><w:t xml:space="preserve"> </w:t></w:r><w:r><w:rPr><w:i/><w:rPrChange w:id="2" w:author="X"><w:rPr/></w:rPrChange></w:rPr><w:t>two</w:t></w:r></w:p>"#;
        let mut room = marked_room(body);
        assert_eq!(room.views[0].resolve_revision(0, true), 1);
        room.sync();
        assert_eq!(room.views[1].resolve_revision(0, true), 1);
        room.sync();
        // Ann's undo would bring back Bob's decision too: it no longer fits, so nothing changes.
        room.views[0].undo();
        room.sync();
        room.agree();
        assert!(changes(&room.views[0]).is_empty(), "{:?}", changes(&room.views[0]));
        assert!(changes(&room.views[1]).is_empty());
    }

    #[test]
    fn turning_tracking_back_on_holds_while_others_edit() {
        let mut room = Room::new(&["One", "Two"], 2);
        room.views[0].set_tracking(true);
        room.sync();
        room.views[0].set_tracking(false);
        room.send(0);
        room.views[0].set_tracking(true);
        // Someone else's edit arrives before the relay has the first toggle back.
        caret(&mut room.views[1], 1, 3);
        room.views[1].insert_text("!");
        room.send(1);
        room.reorder();
        room.deliver();
        assert!(room.views[0].tracking());
        room.sync();
        assert!(room.views[0].tracking() && room.views[1].tracking());
    }

    #[test]
    fn waiting_list_change_behind_typing_conflicts_with_remote_list_change() {
        let mut room = Room::new(&["Keep", "Target"], 2);
        caret(&mut room.views[0], 1, 6);
        room.views[0].list(Some(ListKind::Bullets));
        room.sync();
        room.agree();

        caret(&mut room.views[1], 1, 6);
        room.views[1].insert_text("!");
        room.send(1);
        room.views[1].list(None);

        caret(&mut room.views[0], 1, 6);
        room.views[0].list(Some(ListKind::Numbers));
        room.send(0);
        room.reorder();
        room.sync();
        room.agree();
        assert_eq!(room.texts(0)[1], "Target!");
        assert_eq!(room.views[0].collab_lost(), json!([]));
        assert_eq!(room.views[1].collab_lost().as_array().unwrap().len(), 1);
    }

    /// Copy 0 is a person's and copy 1 an agent's.
    fn with_agent(paras: &[&str]) -> Room {
        let mut room = Room::new(paras, 2);
        room.views[0].collab_watch("c1");
        room
    }

    fn undo_agent(room: &mut Room) -> (u64, u64) {
        let r = room.views[0].collab_undo("c1", 0, false);
        room.sync();
        room.agree();
        (r.changed as u64, r.kept as u64)
    }

    fn insert(v: &mut WordView, at: u32, paras: &[&str]) {
        let like = [at.saturating_sub(1)];
        let paras: Vec<(String, Option<String>)> = paras.iter().map(|t| (t.to_string(), None)).collect();
        v.insert_paragraphs(&[], at, &like, &paras).unwrap();
    }

    #[test]
    fn undoing_an_agents_changes_keeps_the_persons() {
        let mut room = with_agent(&["One", "Two", "Three"]);
        caret(&mut room.views[0], 0, 3);
        room.views[0].insert_text("!");
        room.sync();
        // The agent adds paragraphs, changes one and deletes one.
        insert(&mut room.views[1], 1, &["Agent A", "Agent B"]);
        room.sync();
        caret(&mut room.views[1], 3, 0);
        room.views[1].insert_text("Really ");
        room.sync();
        room.views[1].delete_blocks(&[], 4, 4).unwrap();
        room.sync();
        assert_eq!(room.agree(), ["One!", "Agent A", "Agent B", "Really Two"]);
        // The person goes on: in a paragraph the agent changed, and with one of their own.
        caret(&mut room.views[0], 3, 10);
        room.views[0].insert_text(" and a half");
        room.sync();
        insert(&mut room.views[0], 2, &["Mine"]);
        room.sync();
        assert_eq!(room.agree(), ["One!", "Agent A", "Mine", "Agent B", "Really Two and a half"]);

        assert_eq!(undo_agent(&mut room).1, 0);
        assert_eq!(room.agree(), ["One!", "Mine", "Two and a half", "Three"]);
        assert_eq!(undo_agent(&mut room), (0, 0));

        // It's the person's own change, which undo takes back, and then it can be done again.
        assert!(room.views[0].undo());
        room.sync();
        assert_eq!(room.agree(), ["One!", "Agent A", "Mine", "Agent B", "Really Two and a half"]);
        undo_agent(&mut room);
        assert_eq!(room.agree(), ["One!", "Mine", "Two and a half", "Three"]);
    }

    /// The agent's empty paragraph goes and the person's comes back in its place, which nobody can see.
    /// It goes to the others as an undo, which gives way to what a person changed at the same time, also when
    /// this copy quit before it went, or brings it from a history that isn't followed any more.
    #[test]
    fn an_undo_of_an_agents_changes_stays_one_in_another_run() {
        let mut room = with_agent(&["One"]);
        insert(&mut room.views[1], 1, &["Added"]);
        room.sync();
        assert_eq!(room.views[0].collab_undo("c1", 0, false).changed, 1);
        let unsent = room.views[0].collab_unsent();
        assert_eq!(unsent[0]["steps"]["undo"], json!(true));
        room.restart(0, WordView::open(&bytes(&["One"])).unwrap());
        let out = room.views[0].collab_take().unwrap();
        assert_eq!(out["steps"]["undo"], json!(true));
        let mut fresh = WordView::open(&bytes(&["One"])).unwrap();
        fresh.collab_start("c2");
        fresh.collab_adopt(&[room.had[0].clone(), out], &json!([]), 1000);
        let first = fresh.collab_take().unwrap();
        assert_eq!((&first["steps"]["undo"], &first["was"]["client"]), (&Value::Null, &room.had[0]["client"]));
        assert_eq!(fresh.collab_unsent()[1]["steps"]["undo"], json!(true));
    }

    #[test]
    fn undoing_an_agents_changes_that_leave_the_text_as_it_is_is_no_change() {
        let mut room = with_agent(&["One"]);
        caret(&mut room.views[1], 0, 3);
        room.views[1].enter();
        room.sync();
        caret(&mut room.views[0], 1, 0);
        room.views[0].enter();
        room.sync();
        room.views[1].delete_blocks(&[], 2, 2).unwrap();
        room.sync();
        caret(&mut room.views[0], 0, 0);
        room.views[0].insert_text("Mine ");
        room.sync();
        assert_eq!(room.agree(), ["Mine One", ""]);
        // Undoing it as a change would take "Mine" along.
        assert_eq!(undo_agent(&mut room), (0, 0));
        assert_eq!(room.agree(), ["Mine One", ""]);
    }

    #[test]
    fn an_agents_cells_go_and_the_persons_stay() {
        let mut room = with_agent(&["Before"]);
        caret(&mut room.views[0], 0, 6);
        room.views[0].insert_table(2, 2);
        room.sync();
        let table = room.views[0].blocks(StoryId::Body).iter().position(|b| matches!(b, Block::Table(_))).unwrap() as u32;
        let cell = |v: &mut WordView, r: u32, c: u32, t: &str| {
            v.set_selection(Selection::caret(Pos::new(Path(vec![table, r, c, 0]), 0)));
            v.insert_text(t);
        };
        let read = |v: &WordView| -> Vec<String> {
            let Block::Table(t) = &v.blocks(StoryId::Body)[table as usize] else { panic!("a table") };
            t.rows
                .iter()
                .flat_map(|r| r.cells.iter())
                .map(|c| c.blocks.iter().map(|b| if let Block::Paragraph(p) = b { text::flat(p).text } else { "?".into() }).collect())
                .collect()
        };
        cell(&mut room.views[1], 0, 0, "agent");
        room.sync();
        cell(&mut room.views[0], 1, 1, "mine");
        room.sync();
        cell(&mut room.views[1], 0, 1, "agent too");
        room.sync();
        assert_eq!(undo_agent(&mut room), (1, 0));
        assert_eq!(read(&room.views[0]), ["", "", "", "mine"]);
    }

    /// What a waiting change has to bring back goes before it, with a later number. The two around that number don't
    /// become one change then: the relay would think it had it, and drop it.
    #[test]
    fn changes_around_what_one_brings_back_keep_numbers_of_their_own() {
        let mut room = Room::new(&["alpha", "beta"], 3);
        room.views[0].collab_watch("c1");
        insert(&mut room.views[1], 2, &["The agent wrote"]);
        room.sync();
        caret(&mut room.views[2], 0, 5);
        room.views[2].insert_text(" first");
        room.send(2);
        caret(&mut room.views[2], 2, 15);
        room.views[2].insert_text(" x");
        room.views[0].collab_undo("c1", 0, false);
        room.send(0);
        room.deliver();
        assert_eq!(texts(&room.views[2]), ["alpha first", "beta", "The agent wrote x"]);
        room.views[2].insert_text("y");
        room.sync();
        assert_eq!(room.agree(), ["alpha first", "beta", "The agent wrote xy"]);
    }

    /// People type while undos of an agent's changes are on their way: nothing typed goes, and
    /// every copy agrees.
    #[test]
    fn random_typing_across_an_undo_stays() {
        each_case(0..rounds(), |round| {
            let mut seed = (round + 1).wrapping_mul(0x9e37_79b9);
            let mut random = |n: u32| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                (seed >> 16) % n
            };
            let mut room = Room::new(&["alpha", "beta", "gamma"], 3);
            room.views[0].collab_watch("c1");
            let mut typed = Vec::new();
            for step in 0..16 {
                let who = random(3) as usize;
                let word = format!("w{who}-{step}.");
                if who == 0 && random(3) == 0 {
                    room.views[0].collab_undo("c1", 0, false);
                } else {
                    let v = &mut room.views[who];
                    let block = random(v.blocks(StoryId::Body).len() as u32);
                    if random(3) == 0 {
                        insert(v, block + 1, &[&word]);
                    } else {
                        let end = texts(v)[block as usize].len() as u32;
                        caret(v, block, end);
                        v.insert_text(&format!(" {word}"));
                    }
                    if who != 1 {
                        typed.push((who, word));
                    }
                }
                match random(4) {
                    0 => room.sync(),
                    1 => room.send(random(3) as usize),
                    2 => room.deliver(),
                    _ => {}
                }
            }
            room.sync();
            let there = room.agree().join(" ");
            for (who, word) in typed {
                let lost = room.views[who].collab_lost().to_string();
                assert!(there.contains(&word) || lost.contains(&word), "round {round}: {word} is gone\n{there}\n{lost}");
            }
        });
    }

    /// How many random rounds to go through: more with `ROUNDS`, to look for rare cases.
    fn rounds() -> u32 {
        std::env::var("ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(400)
    }

    /// Whatever people and an agent do, undoing the agent's changes leaves the words people
    /// typed, and undoing that brings everything back.
    #[test]
    fn random_changes_keep_the_persons() {
        each_case(0..rounds() * 2, |round| {
            let mut seed = (round + 1).wrapping_mul(0x9e37_79b9);
            let mut random = |n: u32| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                (seed >> 16) % n
            };
            let mut room = with_agent(&["alpha beta gamma", "delta epsilon", "zeta eta theta iota"]);
            for step in 0..14 {
                let who = random(2) as usize;
                let v = &mut room.views[who];
                let n = v.blocks(StoryId::Body).len() as u32;
                let block = random(n);
                let text = texts(v)[block as usize].clone();
                // Between words, so none is typed into another.
                let spaces: Vec<u32> = text.match_indices(' ').map(|(i, _)| i as u32).chain([0, text.len() as u32]).collect();
                let at = spaces[random(spaces.len() as u32) as usize];
                caret(v, block, at);
                match random(8) {
                    0 => insert(v, block + 1, &[&format!(" w{who}-{step}a. "), &format!(" w{who}-{step}b. ")]),
                    1 if n > 1 => drop(v.delete_blocks(&[], block, block)),
                    2 => v.enter(),
                    3 => {
                        v.set_selection(Selection {
                            anchor: Pos::new(Path::top(block), 0),
                            focus: Pos::new(Path::top(block), text.len() as u32),
                        });
                        v.insert_text(&format!(" w{who}-{step}. "));
                    }
                    4 if block > 0 => {
                        let end = texts(v)[block as usize - 1].len() as u32;
                        v.set_selection(Selection { anchor: Pos::new(Path::top(block - 1), end), focus: Pos::new(Path::top(block), 0) });
                        v.insert_text(" ");
                    }
                    _ => v.insert_text(&format!(" w{who}-{step}. ")),
                }
                if random(3) > 0 {
                    room.sync();
                }
            }
            room.sync();
            let before = room.agree();
            // Two words typed over the same one at once can merge into one nobody typed.
            let typed = |w: &String| (0..14).any(|n| ["", "a", "b"].iter().any(|x| *w == format!("w0-{n}{x}.")));
            let words = |t: &[String], who: &str| -> Vec<String> {
                t.iter().flat_map(|t| t.split_inclusive('.')).map(str::trim).filter(|w| w.starts_with(who)).map(str::to_string).collect()
            };
            let (changed, kept) = undo_agent(&mut room);
            let after = room.agree();
            for w in words(&before, "w0-").into_iter().filter(typed) {
                assert!(after.iter().any(|t| t.contains(&w)), "round {round}: {w}\n{before:#?}\n{after:#?}");
            }
            if kept == 0 {
                assert!(changed > 0 || before == after);
            }
            if changed > 0 {
                assert!(room.views[0].undo());
                room.sync();
                assert_eq!(room.agree(), before, "round {round}");
            }
        });
    }

    #[test]
    fn two_people_adding_footnotes_at_once_keep_their_own_text() {
        let mut host = office_engine::measure::FixedMeasurer::default();
        let mut room = Room::new(&["one", "two"], 2);
        for (i, text) in [(0usize, "first note"), (1, "second note")] {
            let v = &mut room.views[i];
            v.set_selection(Selection::caret(Pos::new(Path::top(i as u32), 3)));
            assert!(v.insert_note(&mut host, NoteKind::Footnote));
            v.insert_text(text);
        }
        room.sync();
        room.agree();
        for v in &mut room.views {
            v.layout(&mut host);
            let notes: Vec<String> = v.pages[0]
                .footnotes
                .iter()
                .map(|s| office_core::model::blocks_text(&word(&v.doc).unwrap().notes[s.note].blocks).replace('\u{fffc}', ""))
                .collect();
            assert_eq!(notes, [" first note", " second note"]);
        }
    }

    /// The ids of a file's footnotes, without the separators, and of the references to them.
    fn note_ids(bytes: &[u8]) -> (Vec<i64>, Vec<i64>) {
        fn below(el: &Element, local: &str, out: &mut Vec<i64>) {
            if el.is(ns::W, local) && el.attr_ns(ns::W, "type").is_none() {
                out.push(el.attr_ns(ns::W, "id").unwrap().parse().unwrap());
            }
            el.elements().for_each(|e| below(e, local, out));
        }
        let pkg = office_core::opc::Package::read(bytes).unwrap();
        let (mut notes, mut refs) = (Vec::new(), Vec::new());
        below(&pkg.xml("word/footnotes.xml").unwrap().root, "footnote", &mut notes);
        below(&pkg.xml("word/document.xml").unwrap().root, "footnoteReference", &mut refs);
        (notes, refs)
    }

    /// Two copies with a footnote each, the first one's after the second one's.
    fn noted_together() -> Room {
        let mut host = office_engine::measure::FixedMeasurer::default();
        let mut room = Room::new(&["one", "two"], 2);
        for (i, at, text) in [(0usize, 1, "in two"), (1, 0, "in one")] {
            let v = &mut room.views[i];
            v.set_selection(Selection::caret(Pos::new(Path::top(at), 3)));
            assert!(v.insert_note(&mut host, NoteKind::Footnote));
            v.insert_text(text);
            v.exit_header_footer();
            room.sync();
        }
        room.agree();
        room
    }

    #[test]
    fn notes_made_while_sharing_have_ids_word_takes_in_the_file() {
        let mut room = noted_together();
        let made = word(&room.views[0].doc).unwrap().notes.iter().map(|n| n.id.clone()).collect::<Vec<_>>();
        assert!(made.iter().any(|id| id.parse::<i64>().unwrap() > crate::stories::MAX_NOTE_ID), "{made:?}");
        let bytes = room.views[0].save().unwrap();
        assert_eq!(note_ids(&bytes), (vec![1, 2], vec![1, 2]));
        let texts = |v: &WordView| {
            let notes = word(&v.doc).unwrap().notes.iter();
            notes.map(|n| office_core::model::blocks_text(&n.blocks).replace('\u{fffc}', "").trim().to_string()).collect::<Vec<_>>()
        };
        assert_eq!(texts(&WordView::open(&bytes).unwrap()), ["in one", "in two"]);
        // The copies go on knowing them as they did.
        assert_eq!(word(&room.views[0].doc).unwrap().notes.iter().map(|n| n.id.clone()).collect::<Vec<_>>(), made);
        room.views[1].set_selection(Selection::caret(Pos::new(Path::top(0), 1)));
        room.views[1].insert_text("n");
        room.sync();
        room.agree();

        // Sharing that ends while a file is being written leaves it with ids that aren't the copy's, which edits kept to go on
        // top of it would name. The whole document is kept instead, until they're the same.
        let v = &mut room.views[0];
        v.collab_stop();
        v.recovery_start();
        assert!(matches!(v.recovery_take(), collab::JournalTake::Invalidated));
        v.save().unwrap();
        v.recovery_start();
        assert!(matches!(v.recovery_take(), collab::JournalTake::Empty));

        // A file Writan saved with the high ones is right again once it's saved, and so is recovery from then on.
        let mut pkg = office_core::opc::Package::read(&bytes).unwrap();
        for part in ["word/footnotes.xml", "word/document.xml"] {
            let kind = pkg.content_type(part).unwrap().to_string();
            let xml = String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap();
            let high = |xml: String, tag: &str| xml.replace(&format!("<w:{tag} w:id=\"2\""), &format!("<w:{tag} w:id=\"456304\""));
            pkg.put(part, high(high(xml, "footnote"), "footnoteReference").into_bytes(), &kind);
        }
        let old = pkg.to_bytes().unwrap();
        assert_eq!(note_ids(&old), (vec![1, 456304], vec![1, 456304]));
        let mut old = WordView::open(&old).unwrap();
        assert_eq!(note_ids(&old.save().unwrap()), (vec![1, 2], vec![1, 2]));
        assert_eq!(word(&old.doc).unwrap().notes.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), ["1", "2"]);
    }

    #[test]
    #[ignore = "needs dotnet"]
    fn documents_fit_offices_formats() {
        office_engine::testing::fits_office("document.docx", &noted_together().views[0].save().unwrap());
    }

    #[test]
    fn recovery_starts_over_when_a_footnote_the_saved_file_lacks_comes_back() {
        let mut host = office_engine::measure::FixedMeasurer::default();
        let mut v = WordView::open(&bytes(&["one"])).unwrap();
        assert!(v.insert_note(&mut host, NoteKind::Footnote));
        v.insert_text("kept");
        v.exit_header_footer();
        v.backspace(false);
        // Saved without the note, which nothing references now.
        v.save().unwrap();
        v.recovery_start();
        assert!(v.undo());
        assert!(matches!(v.recovery_take(), collab::JournalTake::Invalidated));
    }

    /// Three copies on connections of their own speeds type runs, delete, add lines, format and
    /// undo, in the same few paragraphs: they always end up the same, markup and all.
    #[test]
    fn random_edits_on_slow_connections_converge() {
        each_case(TestNet::rounds(400), |round| {
            let mut seed = (u64::from(round) + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut next = |n: u64| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed % n.max(1)
            };
            let mut room = Room::new(&["The quick brown fox", "", "jumps over"], 3);
            let delays = [0.1, 10.0 + next(100) as f64, 100.0 + next(400) as f64];
            let mut net = TestNet::new(&delays);
            let mut away = false;
            for _ in 0..60 {
                net.until(&mut room, net.now + next(120) as f64);
                let i = next(3) as usize;
                // In every other round, one is offline for a while.
                if round % 2 == 1 && next(10) == 0 {
                    if away {
                        net.back(&mut room, 2);
                    } else {
                        net.leave(2);
                    }
                    away = !away;
                }
                let v = &mut room.views[i];
                let p = next(v.blocks(StoryId::Body).len() as u64) as u32;
                let len = texts(v)[p as usize].len() as u64;
                // Often on from where it was, as people type.
                if next(3) == 0 {
                    caret(v, p, next(len + 1) as u32);
                }
                let mut keys = 1;
                match next(10) {
                    0 => v.enter(),
                    1 => _ = v.undo(),
                    2 => _ = v.redo(),
                    3 if len > 3 => {
                        v.set_selection(Selection { anchor: Pos::new(Path::top(p), 0), focus: Pos::new(Path::top(p), 3) });
                        v.format(&|r| r.bold = Some(true));
                    }
                    4 | 5 => {
                        keys = 1 + next(6);
                        v.backspace(false);
                    }
                    _ => {
                        keys = 1 + next(12);
                        v.insert_text("k");
                    }
                }
                let deletes = keys > 1 && next(4) == 0;
                net.flush(&mut room, i);
                for k in 1..keys {
                    net.until(&mut room, net.now + 30.0);
                    let v = &mut room.views[i];
                    if deletes {
                        v.backspace(false);
                    } else {
                        v.insert_text(&char::from(b'a' + k as u8).to_string());
                    }
                    net.flush(&mut room, i);
                }
            }
            if away {
                net.back(&mut room, 2);
            }
            net.settle(&mut room);
            room.agree();
            let whole =
                |v: &WordView| v.blocks(StoryId::Body).iter().map(|b| blocks_fingerprint(std::slice::from_ref(b))).collect::<Vec<_>>();
            for v in &room.views[1..] {
                assert_eq!(whole(v), whole(&room.views[0]), "round {round}");
            }
            assert!(room.views.iter().all(|v| !v.collab_pending()), "round {round}");
        });
    }

    fn select(v: &mut WordView, from: (u32, u32), to: (u32, u32)) {
        v.set_selection(Selection { anchor: Pos::new(Path::top(from.0), from.1), focus: Pos::new(Path::top(to.0), to.1) });
    }

    /// What `v`'s first lost change says was deleted, after someone else's change to `block`.
    fn lost_deletion(room: &mut Room, block: u32, delete: impl FnOnce(&mut WordView)) -> Value {
        let len = room.texts(0)[block as usize].len() as u32;
        select(&mut room.views[0], (block, 0), (block, len));
        room.views[0].insert_text("theirs");
        delete(&mut room.views[1]);
        room.send(0);
        room.send(1);
        room.sync();
        room.views[1].collab_lost()[0]["deleted"].clone()
    }

    #[test]
    fn a_deletion_is_quoted_as_it_was_made() {
        let cut = |v: &mut WordView, from: u32, to: u32| {
            select(v, (0, from), (0, to));
            v.backspace(false);
        };
        // No spaces between the words, and the same one on both sides.
        let text = "東京と大阪と京都";
        let quoted = lost_deletion(&mut Room::new(&[text, "end"], 2), 0, |v| {
            cut(v, 0, 9);
            cut(v, 6, 15);
        });
        assert_eq!(quoted, json!(["東京と", "と京都"]));
        // Which of two readings of what's left it was: "the cat", not "cat the".
        let quoted = lost_deletion(&mut Room::new(&["the cat the dog", "end"], 2), 0, |v| cut(v, 0, 8));
        assert_eq!(quoted, json!(["the cat"]));
        // Two far apart in a very long paragraph, and typing after them.
        let long = format!("first {}last", "word ".repeat(40_000));
        let mut room = Room::new(&[&long, "end"], 2);
        let start = std::time::Instant::now();
        let quoted = lost_deletion(&mut room, 0, |v| {
            cut(v, 0, 5);
            let len = long.len() as u32 - 5;
            cut(v, len - 4, len);
        });
        assert_eq!(quoted, json!(["first", "last"]));
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
        // Something typed in place of it isn't a deletion, though its letters were all there.
        let quoted = lost_deletion(&mut Room::new(&["backgrounds", "end"], 2), 0, |v| {
            cut(v, 0, 11);
            v.insert_text("cons");
        });
        assert_eq!(quoted, json!(null));
    }

    thread_local! {
        /// How many times a lost change's quote was worked out.
        pub(super) static QUOTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// And how many times its paragraphs were searched for.
        pub(super) static SEARCHED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    #[test]
    fn typing_with_a_lost_change_showing_costs_nothing_extra() {
        let mut room = Room::new(&["one two three", "end"], 2);
        let before = QUOTED.get();
        assert_eq!(
            lost_deletion(&mut room, 0, |v| {
                select(v, (0, 4), (0, 7));
                v.backspace(false);
            }),
            json!(["two"])
        );
        assert_eq!(room.views[1].collab_lost()[0]["restore"], json!(true));
        let searched = SEARCHED.get();
        caret(&mut room.views[1], 1, 3);
        for _ in 0..50 {
            room.views[1].insert_text("x");
            room.sync();
            assert_eq!(room.views[1].collab_lost()[0]["deleted"], json!(["two"]));
        }
        assert_eq!((QUOTED.get(), SEARCHED.get()), (before + 1, searched));
        // It's followed when it moves, and told when it goes and comes back.
        let restore = |room: &Room| room.views[1].collab_lost()[0]["restore"].clone();
        insert(&mut room.views[0], 0, &["above"]);
        room.sync();
        assert_eq!(restore(&room), json!(true));
        room.views[0].delete_blocks(&[], 1, 1).unwrap();
        room.sync();
        assert_eq!(restore(&room), json!(false));
        let searched = SEARCHED.get();
        room.views[1].insert_text("y");
        assert_eq!((restore(&room), SEARCHED.get()), (json!(false), searched));
        assert!(room.views[0].undo());
        room.sync();
        assert_eq!(restore(&room), json!(true));
    }

    /// Types `s` at `offset` of `block`, as one change.
    fn type_at(v: &mut WordView, block: u32, offset: u32, s: &str) {
        caret(v, block, offset);
        v.insert_text(s);
    }

    #[test]
    fn a_lost_change_doesnt_use_up_an_undo() {
        let mut room = Room::new(&["One two three", "Other"], 2);
        type_at(&mut room.views[1], 1, 5, " mine");
        room.sync();
        for (i, word) in [(0, "TWO"), (1, "2")] {
            room.views[i].set_selection(Selection { anchor: Pos::new(Path::top(0), 4), focus: Pos::new(Path::top(0), 7) });
            room.views[i].insert_text(word);
        }
        room.send(0);
        room.send(1);
        room.sync();
        assert_eq!(room.agree(), ["One TWO three", "Other mine"]);
        assert!(room.views[1].undo());
        room.sync();
        assert_eq!(room.agree(), ["One TWO three", "Other"]);
    }

    /// What waits, and each step of a change, goes where it was made past what someone put in meanwhile,
    /// also right above it.
    #[test]
    fn what_follows_in_a_change_or_waits_goes_past_what_someone_put_in() {
        // Not at 2: in the middle of what's deleted, which keeps it.
        for (at, one) in [0, 1, 3, 4, 5, 6].into_iter().flat_map(|at| [(at, false), (at, true)]) {
            let mut room = Room::new(&["A", "B", "C", "D", "E", "F"], 2);
            let v = &mut room.views[1];
            let wait = |v: &mut WordView| {
                if !one {
                    v.collab_stage()
                }
            };
            v.delete_blocks(&[], 1, 2).unwrap();
            wait(v);
            type_at(v, 1, 1, "1");
            wait(v);
            type_at(v, 1, 0, "0");
            wait(v);
            insert(v, 2, &["y"]);
            insert(&mut room.views[0], at, &["x"]);
            room.send(0);
            room.sync();
            let said = room.agree();
            assert_eq!(room.views[1].collab_lost(), json!([]), "{at} {one} {said:?}");
            let mine: Vec<&str> = said.iter().map(String::as_str).filter(|t| *t != "x").collect();
            assert_eq!(mine, ["A", "0D1", "y", "E", "F"], "{at} {one} {said:?}");
            let below = said.iter().skip_while(|t| *t != "x").find(|t| "ABCDEF".contains(t.trim_matches(['0', '1'])));
            let next = ["A", "0D1", "0D1", "0D1", "E", "F"].get(at as usize);
            assert_eq!(below.map(String::as_str), next.copied(), "{at} {one} {said:?}");
        }
    }

    /// Deleted paragraphs come back between the ones they were between, whatever else someone adds or
    /// deletes, also among those added since, and whether or not the deletion has been sent by then.
    #[test]
    fn random_undo_of_deleted_paragraphs_keeps_their_order() {
        each_case(0..u64::from(rounds()) * 10, |round| {
            let mut seed = (round + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut next = |n: u64| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed % n) as u32
            };
            let mut room = Room::new(&["A", "B", "C", "D", "E", "F", "G", "H", "I"], 2);
            let mut said = String::new();
            for _ in 0..1 + next(4) {
                let at = next(texts(&room.views[1]).len() as u64);
                if next(3) == 0 {
                    let many = 1 + next(3) as usize;
                    said += &format!("1 adds {many} at {at}; ");
                    insert(&mut room.views[1], at, &vec!["y"; many]);
                } else {
                    said += &format!("1 deletes {at}; ");
                    room.views[1].delete_blocks(&[], at, at).unwrap();
                }
                match next(3) {
                    0 => room.sync(),
                    1 => room.send(1),
                    _ => {}
                }
            }
            for _ in 0..1 + next(4) {
                if next(3) == 0 {
                    room.sync();
                }
                let n = texts(&room.views[0]).len() as u64;
                if next(2) == 0 {
                    let (at, many) = (next(n + 1), 1 + next(3) as usize);
                    said += &format!("0 adds {many} at {at}; ");
                    insert(&mut room.views[0], at, &vec!["x"; many]);
                } else {
                    let at = next(n);
                    let to = (at + next(2)).min(n as u32 - 1);
                    if to - at + 1 < n as u32 {
                        said += &format!("0 deletes {at}-{to}; ");
                        room.views[0].delete_blocks(&[], at, to).unwrap();
                    }
                }
            }
            room.sync();
            let before = room.agree().concat();
            while room.views[1].undo() {}
            room.sync();
            let after = room.agree().concat();
            let letters: Vec<char> = after.chars().filter(|c| c.is_uppercase()).collect();
            assert!(letters.is_sorted(), "round {round}: {said}{before} -> {after}");
            while room.views[1].redo() {}
            room.sync();
            assert_eq!(room.agree().concat(), before, "round {round}: {said}{after}");
        });
    }

    /// Whatever two people do at once, undoing everything one of them did leaves every word the
    /// other typed, takes all of theirs unless it says something stays, and redoing it converges.
    #[test]
    fn random_undo_leaves_what_others_typed() {
        let first = std::env::var("FIRST").ok().and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
        each_case(first..first + u64::from(rounds()), |round| {
            let mut seed = (round + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut next = |n: u64| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed % n.max(1)) as u32
            };
            let mut room = Room::new(&["alpha beta gamma", "delta epsilon", "zeta eta theta iota"], 2);
            // Paragraphs person 0 put in that say what another did: their ids, and what they said.
            let copies = std::cell::RefCell::new(std::collections::BTreeMap::<String, String>::new());
            let mut edit = |v: &mut WordView, who: usize, step: usize| {
                let block = next(v.blocks(StoryId::Body).len() as u64);
                if who == 0 && next(5) == 0 {
                    let text = texts(v)[block as usize].clone();
                    if text.contains("w1-") && !text.contains("w0-") {
                        let at = (block + next(3) + 1).min(texts(v).len() as u32);
                        insert(v, at, &[&text]);
                        let id = block_id(&v.blocks(StoryId::Body)[at as usize]).unwrap().to_string();
                        copies.borrow_mut().insert(id, text);
                        if next(2) == 0 {
                            v.delete_blocks(&[], block, block).unwrap();
                        }
                        return next(3);
                    }
                }
                let text = texts(v)[block as usize].clone();
                let spaces: Vec<u32> = text.match_indices(' ').map(|(i, _)| i as u32).chain([0, text.len() as u32]).collect();
                caret(v, block, spaces[next(spaces.len() as u64) as usize]);
                match next(8) {
                    0 => insert(v, block + 1, &[&format!(" w{who}-{step}a. "), &format!(" w{who}-{step}b. ")]),
                    1 | 2 => v.enter(),
                    3 => {
                        let end = text.len() as u32;
                        v.set_selection(Selection { anchor: Pos::new(Path::top(block), end), focus: Pos::new(Path::top(block), end) });
                        v.insert_text(&format!(" w{who}-{step}."));
                    }
                    _ => v.insert_text(&format!(" w{who}-{step}. ")),
                }
                next(3)
            };
            for step in 0..12 {
                let who = step % 2;
                let v = &mut room.views[who];
                match edit(v, who, step) {
                    0 => {}
                    1 => room.send(who),
                    _ => room.sync(),
                }
            }
            room.sync();
            let before = room.agree().join("\n");
            // Two words typed over the same one at once can merge into one nobody typed.
            let typed =
                |w: &String| w[3..].trim_end_matches(['.', 'a', 'b']).parse::<usize>().is_ok_and(|n| n < 12 || n < 40 && n % 3 == 0);
            let words = |text: &str, who: &str| -> Vec<String> {
                text.split_inclusive('.').filter_map(|w| w.find(who).map(|i| w[i..].to_string())).filter(typed).collect()
            };
            // The copies nobody has changed: they're person 0's, words and all.
            let copied: Vec<String> = {
                let v = &room.views[0];
                let says =
                    |id: &str| v.blocks(StoryId::Body).iter().zip(room.texts(0)).find(|(b, _)| block_id(b) == Some(id)).map(|(_, t)| t);
                copies.borrow().iter().filter(|(id, text)| says(id).as_ref() == Some(*text)).map(|(_, t)| t.clone()).collect()
            };
            // Person 0 comments on words of their own: undo leaves the comments on them.
            let mut commented: Vec<(String, String)> = Vec::new();
            for (block, text) in texts(&room.views[0]).into_iter().enumerate() {
                let Some(at) = text.find("w0-").filter(|_| text.is_ascii()) else { continue };
                let word = text[at..].split_inclusive('.').next().unwrap().to_string();
                let on = json!({ "path": [block], "start": at, "end": at + word.len() });
                let op = json!({ "do": "add", "author": "Ada", "date": "2026-12-22T10:00:00Z", "text": "Hm", "at": on });
                commented.push((room.views[0].comment(op).unwrap(), word));
            }
            room.sync();
            // Undoing, with the other person typing on meanwhile.
            let (mut stays, mut n) = (false, 12);
            while room.views[1].undo() {
                stays |= room.views[1].undo_stays() != Stays::Nothing;
                n += 1;
                if n % 3 == 0 {
                    edit(&mut room.views[0], 0, n);
                    room.send(0);
                }
                if n % 2 == 0 {
                    room.sync();
                }
            }
            stays |= room.views[1].undo_stays() != Stays::Nothing;
            room.sync();
            let after = room.agree().join("\n");
            for w in copied.iter().flat_map(|t| words(t, "w1-")).collect::<std::collections::BTreeSet<_>>() {
                let copies = copied.iter().filter(|t| t.contains(&w)).count();
                assert!(after.matches(&w).count() >= copies, "round {round}: a copy lost {w}\n{before}\n--\n{after}");
            }
            for w in words(&before, "w0-") {
                assert!(after.matches(&w).count() == before.matches(&w).count(), "round {round}: {w}\n{before}\n--\n{after}");
            }
            for v in &room.views {
                let all = v.comments().unwrap();
                for (id, word) in commented.iter().filter(|(_, w)| before.matches(w).count() == 1) {
                    let c = all.as_array().unwrap().iter().find(|c| c["id"] == **id).unwrap();
                    assert_eq!((&c["text"], &c["lost"]), (&json!(word), &json!(false)), "round {round}: {before}\n--\n{after}");
                }
            }
            let mut left = words(&after, "w1-");
            left.retain(|w| !copies.borrow().iter().any(|(_, t)| t.contains(w)));
            assert!(stays || left.is_empty() || room.views[1].collab_lost() != json!([]), "round {round}: {left:?}\n{before}\n--\n{after}");
            while room.views[1].redo() {}
            room.sync();
            let again = room.agree().join("\n");
            // Those as they were before: two that had merged come apart, and together again.
            for w in words(&before, "w0-") {
                assert!(again.matches(&w).count() == before.matches(&w).count(), "round {round}: {w}\n{after}\n--\n{again}");
            }
        });
    }

    #[test]
    fn undo_never_changes_another_paragraph_that_says_the_same() {
        for whole in [false, true] {
            let mut room = Room::new(&["same", "between", "same"], 2);
            type_at(&mut room.views[1], 0, 4, " mine");
            room.sync();
            // Someone types the same in the other, and deletes that one or, else, changes its words.
            type_at(&mut room.views[0], 2, 4, " mine");
            if whole {
                room.views[0].delete_blocks(&[], 0, 0).unwrap();
            } else {
                select_block(&mut room.views[0], 0);
                room.views[0].insert_text("theirs");
            }
            room.sync();
            let before = room.agree();
            assert!(!room.views[1].undo());
            assert_eq!(room.views[1].undo_stays(), Stays::All);
            room.sync();
            assert_eq!(room.agree(), before);
        }
    }

    fn select_block(v: &mut WordView, block: u32) {
        let len = texts(v)[block as usize].len() as u32;
        v.set_selection(Selection { anchor: Pos::new(Path::top(block), 0), focus: Pos::new(Path::top(block), len) });
    }

    /// Enter in a list is two changes: the split, and the new item's number.
    #[test]
    fn undoing_enter_in_a_list_leaves_others_words() {
        // Where Enter was, which item someone types in, and what's there after undo.
        let cases: [(u32, u32, &[&str]); 3] = [(0, 1, &["one two theirs"]), (3, 0, &["one theirs two"]), (3, 1, &["one two theirs"])];
        for (at, block, after) in cases {
            let mut room = Room::new(&["one two"], 2);
            caret(&mut room.views[0], 0, 0);
            room.views[0].list(Some(ListKind::Numbers));
            room.sync();
            caret(&mut room.views[1], 0, at);
            room.views[1].enter();
            room.sync();
            let end = texts(&room.views[0])[block as usize].len() as u32;
            type_at(&mut room.views[0], block, end, " theirs");
            room.sync();
            assert!(room.views[1].undo(), "{at} {block}");
            room.sync();
            assert_eq!(room.agree(), after);
            let doc = &room.views[0].doc;
            assert!(crate::paragraphs(doc).into_iter().all(|p| crate::list_of(doc, p).is_some()), "{at} {block}");
        }
    }

    /// Two copies of "one", both in the story `n` says, with `lines` more in it than it starts with: 0 is
    /// the page's own text, and then a header, a footer, a footnote and an endnote.
    fn room_in(n: usize, lines: &[&str]) -> (Room, StoryId) {
        let mut host = office_engine::measure::FixedMeasurer::default();
        let mut room = Room::new(&["one"], 2);
        let v = &mut room.views[0];
        caret(v, 0, 3);
        v.layout(&mut host);
        assert!(match n {
            0 => true,
            1 => v.edit_header_footer(0, StoryKind::Header),
            2 => v.edit_header_footer(0, StoryKind::Footer),
            3 => v.insert_note(&mut host, NoteKind::Footnote),
            _ => v.insert_note(&mut host, NoteKind::Endnote),
        });
        for line in lines {
            v.enter();
            v.insert_text(line);
        }
        let story = v.story;
        room.sync();
        room.views[1].story = story;
        (room, story)
    }

    fn texts_in(v: &WordView, story: StoryId) -> Vec<String> {
        v.blocks(story).iter().map(|b| if let Block::Paragraph(p) = b { text::flat(p).text } else { String::new() }).collect()
    }

    /// The last paragraph `v` has in the story it's in, with the caret `back` letters before its end.
    fn at_last(v: &mut WordView, back: u32) {
        let last = texts_in(v, v.story).len() as u32 - 1;
        let end = texts_in(v, v.story)[last as usize].len() as u32;
        caret(v, last, end - back);
    }

    #[test]
    fn undo_in_every_story_takes_back_only_your_change() {
        for n in 0..5 {
            for back in [false, true] {
                let (mut room, story) = room_in(n, &["alpha beta"]);
                at_last(&mut room.views[1], 0);
                room.views[1].insert_text(" mine");
                if back {
                    room.sync();
                }
                // Someone types in front of it, and puts a paragraph above it.
                at_last(&mut room.views[0], if back { 9 } else { 4 });
                room.views[0].insert_text("their ");
                let end = texts_in(&room.views[0], story)[0].len() as u32;
                caret(&mut room.views[0], 0, end);
                room.views[0].enter();
                room.send(0);
                room.sync();
                let said = |room: &Room| {
                    let now = texts_in(&room.views[0], story);
                    assert_eq!(texts_in(&room.views[1], story), now, "{n} {back}");
                    assert_eq!(now.len(), 3, "{n} {back}");
                    now[2].clone()
                };
                assert_eq!(said(&room), "alpha their beta mine", "{n} {back}");
                assert!(room.views[1].undo(), "{n} {back}");
                assert_eq!(room.views[1].undo_stays(), Stays::Nothing);
                // The caret is where the text was, in the same story.
                assert_eq!((room.views[1].story, room.views[1].sel.focus.path.clone()), (story, Path::top(2)), "{n} {back}");
                room.sync();
                assert_eq!(said(&room), "alpha their beta", "{n} {back}");
                assert!(room.views[1].redo());
                room.sync();
                assert_eq!(said(&room), "alpha their beta mine", "{n} {back}");
            }
        }
    }
}
