//! A Word document shared with other copies (see `office_engine::collab`).
//!
//! Steps go as the blocks a splice replaced (by fingerprint) and the blocks that replaced them.
//! A splice made before someone else's splice above it in the same list moves down past it,
//! the way an index in a list moves when items are added before it. Two copies changing one
//! paragraph at once both count where the changes merge ([`office_engine::merge::paragraph`]).
//!
//! Some changes touch the layer's own tables, outside the undo steps: a new list's numbering,
//! a built-in style first used, a new header or footer. They're sent along with the change as
//! what to do again (`extra`), and doing it again is a no-op where it's been done. Comments go
//! that way too, and are kept beside the document (see `comments`).

use std::collections::HashMap;

use office_core::model::{Block, Body, Inline, Origin, Paragraph};
use office_core::xml::parse_element;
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

use super::history::para_id;
use super::{to_page, Dirty, Overlay, StoryId, WStep, WordView};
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
            WStep::Origin { block, before, after } => WStep::Origin { block: *block, before: after.clone(), after: before.clone() },
            WStep::External(payload) => WStep::External(payload.clone()),
        }
    }
}

/// A story as sent. Notes go by id (`nf12`, `ne3`): two copies adding notes at once have them in
/// different orders.
pub(super) fn story_name(doc: &office_core::model::Document, s: StoryId) -> String {
    match s {
        StoryId::Body => "b".into(),
        StoryId::Story(i) => format!("s{i}"),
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
        (_, Some("s"), n) => n.parse().ok().map(StoryId::Story),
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

fn origin_xml(o: &Origin) -> Value {
    o.get().map(|e| Value::String(e.to_xml_string())).unwrap_or(Value::Null)
}

impl WordView {
    /// Starts sharing: from now on changes are kept to send, and undo goes through the checks.
    pub fn collab_start(&mut self, client: &str) {
        self.replica = Some(Replica::new(client, &self.doc));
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

    pub fn collab_receive(&mut self, op: &Value) -> bool {
        let comments = self.comments_now();
        let changed = collab::receive(self, op);
        // Someone else's comment is a change to save, like their typing.
        let own = self.replica.as_ref().is_some_and(|r| op["client"] == r.client());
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
        self.recovery_marked = None;
        if self.replica.is_some() {
            self.journal = None;
            return;
        }
        self.journal = Some(collab::Journal::new(&self.doc));
    }

    /// The page has changed the comments, and writes their markers only into the copies it saves:
    /// in the paragraphs `ids`, and beside or in place of those the document has. An edit to such
    /// a paragraph doesn't fit the copy recovery starts from, so it takes a new one.
    pub fn recovery_marked(&mut self, ids: Vec<String>) {
        self.recovery_marked = Some(ids);
    }

    fn changes_marked(&self, steps: &[WStep]) -> bool {
        let Some(ids) = &self.recovery_marked else { return false };
        let known = |p: &Paragraph| para_id(p).is_some_and(|id| ids.iter().any(|x| x == id));
        let marked = |b: &Block| super::comments::any_in(b, &known, &super::comments::has_a_marker);
        // In a note, a header or a footer too: deleting a comment there takes its markers out.
        steps.iter().any(|s| matches!(s, WStep::Text(_, s) if s.removed.iter().any(marked)))
    }

    pub fn recovery_take(&mut self) -> collab::JournalTake {
        collab::journal_take(self)
    }

    pub fn recovery_apply(&mut self, op: &Value) -> bool {
        if !collab::journal_apply(self, op) {
            return false;
        }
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
        let marked = self.changes_marked(steps);
        self.comments_made(steps);
        if let Some(j) = &mut self.journal {
            if marked || steps.iter().any(|s| matches!(s, WStep::External(_))) {
                j.invalidate();
            } else {
                j.made(steps.iter().cloned());
            }
        }
    }

    /// Notes steps undone or redone while not shared.
    pub(crate) fn replayed_alone(&mut self, steps: &[WStep]) {
        collab::made_alone(self, steps);
        if self.changes_marked(steps) {
            self.journal_invalidate();
        }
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
        let mut container: Vec<u32> = serde_json::from_value(step["at"].clone()).ok()?;
        // From another copy, so not trusted: numbers past any list's length are malformed.
        let mut index = i64::from(u32::try_from(step["index"].as_u64()?).ok()?);
        let n = u32::try_from(step["n"].as_u64()?).ok()? as usize;
        let before = step["before"].as_str()?;
        // Past what others changed before it, in the same list or a list above. A splice over the
        // same blocks, or over a table they're in, means this one comes second and is dropped.
        let known = since.is_some();
        let since = since.unwrap_or(&[]);
        // The paragraph both changes started from, when another copy changed it first.
        let mut base: Option<Block> = None;
        let mut skipped = false;
        let (sent_container, sent_index) = (container.clone(), index);
        let frames = self.change.as_deref().unwrap_or_default();
        for (i, (own, s)) in since.iter().enumerate() {
            let WStep::Text(st, s) = s else { continue };
            if *own || *st != story {
                continue;
            }
            let Some((start, end)) = frames.get(i).copied().flatten() else {
                // This copy's own earlier change touched the same blocks: it went on past this.
                skipped |= s.container == container;
                continue;
            };
            let delta = s.inserted.len() as i64 - s.removed.len() as i64;
            if s.container == container {
                if end <= index {
                    index += delta;
                } else if n == 1 && start == index && end == index + 1 && s.inserted.len() == 1 {
                    // The same paragraph, changed first by another copy: merged below.
                    if base.is_none() {
                        if blocks_fingerprint(&s.removed) != before {
                            return None;
                        }
                        base = s.removed.first().cloned();
                    }
                } else if start < index + n as i64 || (n == 0 && start < index) {
                    return None;
                }
            } else if container.len() > s.container.len() && container[..s.container.len()] == s.container[..] {
                let at = &mut container[s.container.len()];
                if end <= *at as i64 {
                    *at = (*at as i64 + delta).max(0) as u32;
                } else if start <= *at as i64 {
                    return None;
                }
            }
        }
        let list = pos::blocks_at(self.blocks(story), &container)?;
        let fits = |i: i64| {
            let Ok(i) = usize::try_from(i) else { return false };
            i.checked_add(n).is_some_and(|end| end <= list.len()) && blocks_fingerprint(&list[i..i + n]) == before
        };
        // Another copy changed the paragraph first, if only its markup (a list, say), which the
        // fingerprint leaves out: merged, so neither change is lost without a word.
        if known && n == 1 && (base.is_some() || skipped || !fits(index)) {
            // A change of this copy's made after its own earlier change to the same paragraph,
            // which merged with another copy's: it started from that earlier change.
            let base = base.or_else(|| {
                since.iter().rev().find_map(|(own, s)| match s {
                    WStep::Text(st, e)
                        if *own
                            && *st == story
                            && e.container == sent_container
                            && i64::from(e.index) == sent_index
                            && e.removed.len() == 1
                            && e.inserted.len() == 1
                            && blocks_fingerprint(&e.inserted) == before =>
                    {
                        e.inserted.first().cloned()
                    }
                    _ => None,
                })
            });
            match base {
                Some(base) => return self.merge_text(story, container, index, step, base),
                None if !fits(index) => return None,
                None => {}
            }
        }
        let index = if n == 0 {
            Some(index.clamp(0, list.len() as i64)).filter(|&i| fits(i))?
        } else if known {
            Some(index).filter(|&i| fits(i))?
        } else {
            // Undo: other copies may have moved it since, by an unknown amount.
            (0..=NEAR).flat_map(|d| [index + d, index - d]).find(|&i| fits(i))?
        } as usize;
        let old = list[index..index + n].to_vec();
        let inserted: Vec<Block> = take_content(&old, &step["after"])?;
        // Two copies deleting a list's last blocks at once (each leaving one) would leave it empty.
        if inserted.is_empty() && n > 0 && n == list.len() {
            return None;
        }
        let root = self.blocks_mut(story);
        let list = pos::blocks_at_mut(root, &container)?;
        let removed: Vec<Block> = list.splice(index..index + n, inserted.iter().cloned()).collect();
        let s = Splice { container, index: index as u32, removed, inserted, sides: None };
        self.noted(story, s)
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
        let now = &list[at.clone()];
        let Some(merged) = merge_blocks(&s.removed, now, &s.inserted) else { return Back::Stays };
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

    /// Notes a splice just applied, as a step.
    fn noted(&mut self, story: StoryId, s: Splice) -> Option<WStep> {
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

    /// Applies a step to one paragraph that another copy changed first, both changes merged:
    /// `base` is the paragraph both started from, and what's at `index` now is that paragraph
    /// with the other change.
    fn merge_text(&mut self, story: StoryId, container: Vec<u32>, index: i64, step: &Value, base: Block) -> Option<WStep> {
        let index = usize::try_from(index).ok()?;
        let base = vec![base];
        let list = pos::blocks_at(self.blocks(story), &container)?;
        let ours = list.get(index)?.clone();
        let theirs: Vec<Block> = take_content(&base, &step["after"])?;
        let (Block::Paragraph(b), Block::Paragraph(o), [Block::Paragraph(t)]) = (&base[0], &ours, theirs.as_slice()) else { return None };
        let merged = office_engine::merge::paragraph(b, o, t)?;
        let root = self.blocks_mut(story);
        let list = pos::blocks_at_mut(root, &container)?;
        let removed: Vec<Block> = list.splice(index..index + 1, [Block::Paragraph(merged.clone())]).collect();
        let s = Splice { container, index: index as u32, removed, inserted: vec![Block::Paragraph(merged)], sides: None };
        self.noted(story, s)
    }

    fn take_origin(&mut self, step: &Value) -> Option<WStep> {
        let block = match &step["block"] {
            Value::Null => None,
            b => Some(u32::try_from(b.as_u64()?).ok()?),
        };
        // A paragraph's origin: there has to be one there.
        if let Some(b) = block {
            let Body::Flow { blocks } = &self.doc.body else { return None };
            if !matches!(blocks.get(b as usize), Some(Block::Paragraph(_))) {
                return None;
            }
        }
        let now = self.origin_of(block);
        if fingerprint(&origin_xml(&now)) != step["before"].as_str()? {
            return None;
        }
        let after = match step["after"].as_str() {
            Some(x) => Origin::new(parse_element(x).ok()?),
            None => Origin::default(),
        };
        let s = WStep::Origin { block, before: now, after };
        self.redo_step(&s);
        self.note_step(&s, false);
        Some(s)
    }
}

impl Shared for WordView {
    type Step = WStep;
    type Mark = (StoryId, Selection);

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
            WStep::Origin { block, before, after } => json!({
                "k": "origin",
                "block": block,
                "before": fingerprint(&origin_xml(before)),
                "after": origin_xml(after),
            }),
            // Never sent: shared_made filters these out. Null is only a satisfier for exhaustive matching.
            WStep::External(_) => Value::Null,
        }
    }

    fn take_step(&mut self, step: &Value, since: Option<&[(bool, &WStep)]>) -> Option<WStep> {
        let known = since.is_some();
        let s = match step["k"].as_str()? {
            "text" => {
                let since = since.unwrap_or(&[]);
                self.change.get_or_insert_with(|| frames(since));
                let s = self.take_text(step, known.then_some(since));
                if let (Some(WStep::Text(story, s)), Some(frames)) = (&s, &mut self.change) {
                    let at: Vec<u32> = serde_json::from_value(step["at"].clone()).ok()?;
                    let index = step["index"].as_i64()?;
                    for (frame, (_, by)) in frames.iter_mut().zip(since) {
                        if matches!(by, WStep::Text(st, by) if st == story && by.container == at) {
                            *frame = frame.and_then(|f| past_own(f, index, s));
                        }
                    }
                }
                s
            }
            "origin" => self.take_origin(step),
            _ => None,
        };
        if s.is_some() {
            self.stale = true;
        }
        s
    }

    fn follow(&mut self, extra: &Value, back: &[WStep], steps: &[WStep], settled: bool) {
        self.comments_follow(extra, back, steps, settled);
    }

    fn inverse(&self, step: &WStep) -> WStep {
        step.inverse()
    }

    fn take_back(&mut self, step: &WStep, whole: bool) -> Back<WStep> {
        let mut exact = self.send_step(step);
        let WStep::Text(story, s) = step else {
            return self.take_step(&exact, None).map_or(Back::Stays, Back::Done);
        };
        let story = *story;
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
        let (WStep::Text(sa, a), WStep::Text(sb, b)) = (a, b) else { return false };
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
        self.change = None;
        self.undo_step(step);
        self.note_step(step, true);
        self.unrecorded = false;
        self.revisions_unchecked = false;
        self.stale = true;
    }

    fn mark(&self) -> (StoryId, Selection) {
        (self.story, self.sel.clone())
    }

    fn restore(&mut self, (story, sel): (StoryId, Selection), through: &[WStep]) {
        let mut sel = sel;
        for step in through {
            if let WStep::Text(st, s) = step {
                if *st == story {
                    map_pos(&mut sel.anchor, s);
                    map_pos(&mut sel.focus, s);
                }
            }
        }
        self.story = if self.has_story(story) { story } else { StoryId::Body };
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
        self.change = None;
        let mut changed = false;
        for e in extra.as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
            if let (Some(id), Some(kind)) = (e["list"].as_str(), e["kind"].as_str()) {
                let has = word(&self.doc).is_some_and(|w| w.numbering.levels(id).is_some());
                if !has {
                    crate::add_list(&mut self.doc, if kind == "numbers" { ListKind::Numbers } else { ListKind::Bullets });
                    changed = true;
                }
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
            if let (Some(index), Some(section), Some(kind)) = (e["story"].as_u64(), e["section"].as_u64(), e["kind"].as_str()) {
                if word(&self.doc).is_some_and(|w| w.headers.len() == index as usize) {
                    let mark = serde_json::from_value(e["mark"].clone()).ok().flatten();
                    self.add_story(section as usize, if kind == "footer" { StoryKind::Footer } else { StoryKind::Header }, mark);
                    changed = true;
                }
            }
        }
        // A toggle made here and not sent yet is the latest word on it here, whatever older
        // change was just done again.
        if let Some(on) = self.collab_extra.iter().rev().find_map(|e| e["track"].as_bool()) {
            self.take_tracking(on);
        }
        if changed {
            // Only another copy's change does anything here: this copy's own was done already.
            self.others_changed = true;
            self.revisions_changed();
            self.reread_extras();
            self.specs.clear();
            self.story_cache.clear();
            self.dirty = Dirty::Full;
            self.stale = true;
        }
    }
}

/// The body paragraph a step edited, by Word paragraph id, and what it made of it: nothing for a step
/// that isn't to text, and `None` for one that changed anything but one paragraph.
#[allow(clippy::type_complexity)]
fn edited(step: &WStep) -> Option<Option<(&str, &Paragraph)>> {
    let WStep::Text(story, sp) = step else { return Some(None) };
    let (StoryId::Body, [Block::Paragraph(was)], [Block::Paragraph(mine)]) = (story, sp.removed.as_slice(), sp.inserted.as_slice()) else {
        return None;
    };
    Some(Some((para_id(mine).or(para_id(was))?, mine)))
}

/// What a lost change was, as [`WordView::collab_lost`] tells it but for `restore`.
fn quote(l: &Lost<WStep>) -> Value {
    #[cfg(test)]
    tests::QUOTED.set(tests::QUOTED.get() + 1);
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

fn block_id(b: &Block) -> Option<&str> {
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
        (Block::Paragraph(b), Block::Paragraph(o), Block::Paragraph(t)) => merge::paragraph(b, o, t).map(Block::Paragraph),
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

/// Where another copy's step replaced blocks, `start..end`, for a step of this copy's. `None` when one of
/// this copy's before that changed the same blocks, or it isn't another copy's.
pub(crate) type Frame = Option<(i64, i64)>;

/// Where each of the others' steps in `since` replaced blocks, in the frame this copy's own steps there
/// (`true`) were made in. Those were made one after another, starting from the document the others were
/// applied to, so each moves past them in turn.
fn frames(since: &[(bool, &WStep)]) -> Vec<Frame> {
    let frame = |(i, (mine, s)): (usize, &(bool, &WStep))| {
        let WStep::Text(story, s) = s else { return None };
        if *mine {
            return None;
        }
        let at = (i64::from(s.index), i64::from(s.index) + s.removed.len() as i64);
        since[i + 1..].iter().filter(|(own, _)| *own).try_fold(at, |at, (_, p)| match p {
            WStep::Text(st, p) if st == story && p.container == s.container => past_own(at, p.index.into(), p),
            _ => Some(at),
        })
    };
    since.iter().enumerate().map(frame).collect()
}

/// Moves a frame past the next of this copy's steps, `p`, made at `index`.
fn past_own((start, end): (i64, i64), index: i64, p: &Splice) -> Frame {
    let removed = p.removed.len() as i64;
    if index + removed <= start && index < start {
        let delta = p.inserted.len() as i64 - removed;
        return Some((start + delta, end + delta));
    }
    (index >= end).then_some((start, end))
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
    fn undo_puts_the_caret_where_the_text_is_now() {
        let mut room = Room::new(&["one", "two", "three", "four"], 2);
        caret(&mut room.views[1], 2, 5);
        room.views[1].insert_text(" more");
        room.sync();
        // Someone takes a paragraph out above it, then adds two.
        room.views[0].set_selection(Selection { anchor: Pos::new(Path::top(0), 3), focus: Pos::new(Path::top(1), 3) });
        room.views[0].backspace(false);
        room.sync();
        assert!(room.views[1].undo());
        assert_eq!(room.views[1].sel.focus, Pos::new(Path::top(1), 5));
        room.sync();
        caret(&mut room.views[0], 0, 0);
        room.views[0].enter();
        room.views[0].enter();
        room.sync();
        assert!(room.views[1].redo());
        assert_eq!(room.views[1].sel.focus, Pos::new(Path::top(3), 10));
        room.sync();
        assert_eq!(room.agree(), ["", "", "one", "three more", "four"]);
    }

    #[test]
    fn a_new_paragraph_has_the_same_id_in_every_copy() {
        let mut room = Room::new(&["Hello world"], 2);
        caret(&mut room.views[0], 0, 5);
        room.views[0].enter();
        room.sync();
        let a = room.views[0].paragraph_states();
        assert_eq!(a.len(), 2);
        assert_eq!(room.views[1].paragraph_states(), a);
        room.views[0].save().unwrap();
        room.views[1].save().unwrap();
        assert_eq!(room.views[1].paragraph_states(), room.views[0].paragraph_states());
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
    fn others_see_the_caret_and_selection_where_they_are() {
        let mut host = office_engine::measure::FixedMeasurer::default();
        let mut room = Room::new(&["One", "Two words"], 2);
        room.views[1].set_selection(Selection { anchor: Pos::new(Path::top(1), 1), focus: Pos::new(Path::top(1), 6) });
        let presence = room.views[1].collab_presence();
        let own = room.views[1].overlay(&mut host);
        let seen = room.views[0].remote_overlay(&mut host, &presence);
        assert_eq!(seen.caret, own.caret);
        assert!(!seen.rects.is_empty());
        assert_eq!(seen.rects, own.rects);
        // It travels as JSON.
        let seen = room.views[0].remote_overlay(&mut host, &serde_json::from_str(&presence.to_string()).unwrap());
        assert_eq!(seen.caret, own.caret);

        // A paragraph this copy doesn't have yet hides it; an offset past the end stops there.
        let ahead = json!({ "s": "b", "a": [[5], 0], "f": [[5], 0] });
        assert!(room.views[0].remote_overlay(&mut host, &ahead).caret.is_none());
        let past = json!({ "s": "b", "a": [[0], 99], "f": [[0], 99] });
        room.views[1].set_selection(Selection::caret(Pos::new(Path::top(0), 3)));
        assert_eq!(room.views[0].remote_overlay(&mut host, &past).caret, room.views[1].overlay(&mut host).caret);
        // Only the body is drawn.
        assert!(room.views[0].remote_overlay(&mut host, &json!({ "s": "s0", "a": [[0], 0], "f": [[0], 0] })).caret.is_none());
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
        p.origin = Origin::new(origin);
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
    fn a_paragraph_insertion_requires_the_empty_block_fingerprint() {
        let mut room = Room::new(&["One"], 3);
        assert_eq!(room.views[0].insert_paragraphs(&[], 1, &[0], &[("Two".to_string(), None)]), Ok(()));
        let mut change = room.views[0].collab_take().unwrap();
        change["client"] = json!("c0");
        change["seq"] = json!(1);
        let mut malformed = change.clone();
        let step = &mut malformed["steps"]["steps"][0];
        assert_eq!(step["n"], 0);
        step["before"] = json!("0");

        room.views[1].collab_receive(&malformed);
        assert_eq!(room.texts(1), ["One"]);

        room.views[2].collab_receive(&change);
        assert_eq!(room.texts(2), ["One", "Two"]);
    }

    #[test]
    fn a_paragraph_put_in_with_right_to_left_text_reads_right_to_left() {
        let mut room = Room::new(&["Hello"], 1);
        let paras = [("שלום".to_string(), None), ("Hi".to_string(), None)];
        assert_eq!(room.views[0].insert_paragraphs(&[], 1, &[0], &paras), Ok(()));
        let rtl: Vec<_> = room.views[0].body().iter().map(|b| matches!(b, Block::Paragraph(p) if p.props.rtl == Some(true))).collect();
        assert_eq!(rtl, [false, true, false]);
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
    fn a_paragraph_added_above_moves_typing_down() {
        let mut room = Room::new(&["", "", "Third"], 2);
        // Copy 1 adds a paragraph at the top, copy 0 types into the second empty paragraph,
        // neither having seen the other's change.
        caret(&mut room.views[1], 0, 0);
        room.views[1].enter();
        caret(&mut room.views[0], 1, 0);
        room.views[0].insert_text("typed");
        room.send(1);
        room.send(0);
        room.sync();
        assert_eq!(room.agree(), ["", "", "typed", "Third"]);
        // Copy 0's caret followed its paragraph down.
        assert_eq!(room.views[0].sel.focus, Pos::new(Path::top(2), 5));
    }

    #[test]
    fn two_people_typing_at_one_place_both_keep_their_text() {
        let mut room = Room::new(&["Same"], 2);
        caret(&mut room.views[0], 0, 4);
        room.views[0].insert_text("A");
        caret(&mut room.views[1], 0, 4);
        room.views[1].insert_text("B");
        room.sync();
        assert_eq!(room.agree(), ["SameAB"]);
        assert!(!room.views[1].collab_pending());
        assert_eq!(room.views[1].collab_lost(), json!([]));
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
    fn typing_lost_keystroke_by_keystroke_is_one_loss() {
        let mut room = Room::new(&["one two three"], 2);
        room.views[1].set_selection(Selection { anchor: Pos::new(Path::top(0), 4), focus: Pos::new(Path::top(0), 7) });
        // Copy 1 types a letter at a time; the first is out with the relay, the rest wait.
        for c in ["t", "o", "o"] {
            room.views[1].insert_text(c);
            room.send(1);
        }
        room.views[0].set_selection(Selection { anchor: Pos::new(Path::top(0), 4), focus: Pos::new(Path::top(0), 7) });
        room.views[0].insert_text("2");
        room.send(0);
        room.reorder();
        room.sync();
        assert_eq!(room.agree(), ["one 2 three"]);
        assert_eq!(room.views[1].collab_lost(), json!([{ "id": 1, "what": "paragraph", "text": "one too three", "restore": true }]));
        assert!(room.views[1].collab_restore(1));
        room.sync();
        assert_eq!(room.agree(), ["one too three"]);
    }

    #[test]
    fn typing_on_while_the_first_letter_is_out_merges_too() {
        let mut room = Room::new(&["Hello world"], 2);
        // Copy 1's first letter is out with the relay; the rest wait behind it.
        caret(&mut room.views[1], 0, 11);
        room.views[1].insert_text("!");
        room.send(1);
        room.views[1].insert_text("!");
        caret(&mut room.views[0], 0, 0);
        room.views[0].insert_text("Oh, ");
        room.send(0);
        room.reorder();
        room.sync();
        assert_eq!(room.agree(), ["Oh, Hello world!!"]);
        assert_eq!(room.views[1].collab_lost(), json!([]));
    }

    #[test]
    fn a_waiting_edit_doesnt_merge_into_the_paragraph_that_took_its_place() {
        let mut room = Room::new(&["Hello", "Other"], 2);
        // Copy 1 adds a paragraph above and sends it, then types in "Hello" (waiting).
        caret(&mut room.views[1], 0, 0);
        room.views[1].enter();
        room.send(1);
        caret(&mut room.views[1], 1, 5);
        room.views[1].insert_text("!");
        // Copy 0 deletes "Hello", and the relay puts that first.
        room.views[0].set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(1), 0) });
        room.views[0].backspace(false);
        room.send(0);
        room.reorder();
        room.sync();
        let texts = room.agree();
        assert!(texts.iter().all(|t| !t.contains("Other!")), "{texts:?}");
    }

    #[test]
    fn making_a_list_while_someone_types_in_it_keeps_both() {
        let mut room = Room::new(&["Hello"], 2);
        caret(&mut room.views[0], 0, 5);
        room.views[0].insert_text("!");
        caret(&mut room.views[1], 0, 0);
        room.views[1].list(Some(ListKind::Bullets));
        room.sync();
        assert_eq!(room.agree(), ["Hello!"]);
        let listed = |v: &WordView| match &v.blocks(StoryId::Body)[0] {
            Block::Paragraph(p) => crate::list_of(&v.doc, p).is_some(),
            _ => false,
        };
        assert!(listed(&room.views[0]) && listed(&room.views[1]));
        assert_eq!(room.views[1].collab_lost(), json!([]));
    }

    #[test]
    fn changing_a_list_two_ways_at_once_tells_the_loser() {
        let mut room = Room::new(&["Item A", "Target"], 2);
        caret(&mut room.views[0], 1, 0);
        room.views[0].list(Some(ListKind::Bullets));
        room.sync();
        caret(&mut room.views[0], 1, 0);
        room.views[0].list(Some(ListKind::Numbers));
        caret(&mut room.views[1], 1, 0);
        room.views[1].list(None);
        room.sync();
        room.agree();
        assert_eq!(room.views[1].collab_lost().as_array().map(|a| a.len()), Some(1));
    }

    #[test]
    fn a_new_list_brings_its_numbering() {
        let mut room = Room::new(&["Item"], 2);
        caret(&mut room.views[0], 0, 0);
        room.views[0].list(Some(ListKind::Numbers));
        room.sync();
        let num = |v: &WordView| match &v.blocks(StoryId::Body)[0] {
            Block::Paragraph(p) => crate::list_of(&v.doc, p).map(|(n, _)| n),
            _ => None,
        };
        let n = num(&room.views[0]).expect("a list");
        assert_eq!(num(&room.views[1]).as_deref(), Some(n.as_str()));
        assert!(word(&room.views[1].doc).unwrap().numbering.levels(&n).is_some());
    }

    #[test]
    fn others_changes_are_unsaved_changes() {
        let mut room = Room::new(&["One"], 2);
        caret(&mut room.views[1], 0, 3);
        room.views[1].insert_text("!");
        room.sync();
        assert!(room.views[0].is_dirty());
        room.views[0].mark_saved();
        assert!(!room.views[0].is_dirty());
    }

    #[test]
    fn the_losing_edit_to_an_empty_paragraph_doesnt_land_on_its_neighbor() {
        let mut room = Room::new(&["", "", "Third"], 2);
        caret(&mut room.views[0], 1, 0);
        room.views[0].insert_text("A");
        caret(&mut room.views[1], 1, 0);
        room.views[1].insert_text("B");
        room.sync();
        assert_eq!(room.agree(), ["", "AB", "Third"]);
    }

    #[test]
    fn typing_on_a_new_line_survives_an_edit_below_it() {
        let mut room = Room::new(&["One", "Two"], 2);
        caret(&mut room.views[1], 1, 3);
        room.views[1].insert_text("!");
        room.send(1);
        // Copy 0 splits the first paragraph and types on the new line, both before copy 1's
        // edit arrives; its typing has the same index copy 1's edit had.
        caret(&mut room.views[0], 0, 3);
        room.views[0].enter();
        room.send(0);
        room.views[0].insert_text("x");
        room.send(0);
        room.sync();
        assert_eq!(room.agree(), ["One", "x", "Two!"]);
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

    #[test]
    fn typing_in_a_paragraph_someone_joined_is_dropped() {
        let mut room = Room::new(&["One", "Same", "Same"], 2);
        // Copy 0 joins the first "Same" onto "One" while copy 1 types in it.
        caret(&mut room.views[0], 1, 0);
        room.views[0].backspace(false);
        caret(&mut room.views[1], 1, 4);
        room.views[1].insert_text("!");
        room.sync();
        assert_eq!(room.agree(), ["OneSame", "Same"]);
        // The paragraph it was typed in is gone, so its text can only be copied.
        assert_eq!(room.views[1].collab_lost(), json!([{ "id": 1, "what": "paragraph", "text": "Same!", "restore": false }]));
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

    /// Three copies typing and deleting at random places in the same two paragraphs, sending
    /// and receiving in a random order: they end up the same, and nothing typed is lost
    /// without the copy that typed it knowing.
    #[test]
    fn random_typing_in_one_paragraph_converges() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n.max(1)
        };
        for _ in 0..40 {
            let mut room = Room::new(&["The quick brown fox", "jumps"], 3);
            for _ in 0..80 {
                let i = next(3) as usize;
                match next(5) {
                    0..=2 => {
                        let v = &mut room.views[i];
                        let p = next(v.blocks(StoryId::Body).len() as u64) as u32;
                        let len = match &v.blocks(StoryId::Body)[p as usize] {
                            Block::Paragraph(para) => text::len(para) as u64,
                            _ => 0,
                        };
                        caret(v, p, next(len + 1) as u32);
                        match next(3) {
                            0 => v.backspace(false),
                            _ => v.insert_text(["a", "b", "c"][next(3) as usize]),
                        }
                    }
                    3 => room.send(i),
                    _ => {
                        if !room.queue.is_empty() {
                            let op = room.queue.remove(0);
                            for v in &mut room.views {
                                v.collab_receive(&op);
                            }
                        }
                    }
                }
            }
            room.sync();
            room.sync();
            room.agree();
        }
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

    #[test]
    fn typing_queued_after_a_lost_edit_goes_with_it() {
        let mut room = Room::new(&["Same", "Same"], 2);
        // Copy 0's edit to the first paragraph is out; its typing in the second waits.
        caret(&mut room.views[0], 0, 4);
        room.views[0].insert_text("a");
        room.send(0);
        caret(&mut room.views[0], 1, 4);
        room.views[0].insert_text("b");
        // Copy 1 splits the first paragraph at its start, and the relay puts that first.
        caret(&mut room.views[1], 0, 0);
        room.views[1].enter();
        room.send(1);
        room.reorder();
        room.sync();
        // Copy 0's edits are dropped, not put on the paragraph that looks like the first.
        assert_eq!(room.agree(), ["", "Same", "Same"]);
    }

    #[test]
    fn a_dropped_changes_new_style_still_reaches_the_others() {
        let mut room = Room::new(&["One", "Two"], 2);
        caret(&mut room.views[0], 0, 3);
        room.views[0].insert_text("a");
        room.send(0);
        // Waiting behind it: a style used for the first time, on the same paragraph.
        room.views[0].set_style("Title");
        // Copy 1's edit to that paragraph is ordered first, so both of copy 0's are dropped.
        caret(&mut room.views[1], 0, 0);
        room.views[1].insert_text(">");
        room.send(1);
        room.reorder();
        room.sync();
        room.agree();
        assert!(word(&room.views[1].doc).unwrap().styles.get("Title").is_some());
    }

    /// Each copy's tracked changes: (kind, author, text).
    fn changes(v: &WordView) -> Vec<(crate::RevisionKind, String, String)> {
        v.revisions().into_iter().map(|r| (r.kind, r.author, r.text)).collect()
    }

    #[test]
    fn a_name_given_late_signs_the_change_in_every_copy() {
        let mut room = Room::new(&["Payment is due on delivery.", "Either party may end it."], 2);
        room.views[1].set_author("Bob");
        room.views[0].set_tracking(true);
        room.sync();
        caret(&mut room.views[0], 0, 15);
        room.views[0].insert_text("in full ");
        room.send(0);
        // Bob types elsewhere while copy 0 is being asked for a name.
        caret(&mut room.views[1], 1, 0);
        room.views[1].insert_text("Now ");
        room.send(1);
        room.sync();
        assert!(room.views[0].state().unsigned);
        room.views[0].set_author("Ann");
        room.send(0);
        room.sync();
        room.agree();
        let ann = (crate::RevisionKind::Insertion, "Ann".to_string(), "in full ".to_string());
        assert!(room.views.iter().all(|v| changes(v).contains(&ann)), "{:?}", changes(&room.views[1]));
        assert!(room.views.iter().all(|v| changes(v).iter().all(|c| c.1 != "Author")));
        // It's still one change to undo, and Bob's stays.
        room.views[0].undo();
        room.send(0);
        room.sync();
        assert_eq!(room.agree(), ["Payment is due on delivery.", "Now Either party may end it."]);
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
    fn accepting_all_and_typing_between_the_changes_both_count() {
        let body = r#"<w:p><w:ins w:id="1" w:author="X"><w:r><w:t>one</w:t></w:r></w:ins></w:p><w:p><w:r><w:t>middle</w:t></w:r></w:p><w:p><w:del w:id="2" w:author="X"><w:r><w:delText>three</w:delText></w:r></w:del></w:p>"#;
        let mut room = marked_room(body);
        caret(&mut room.views[1], 1, 6);
        room.views[1].insert_text("!");
        room.send(1);
        assert_eq!(room.views[0].resolve_revisions(true), 2);
        room.send(0);
        room.sync();
        room.agree();
        assert!(changes(&room.views[0]).is_empty());
        assert_eq!(room.texts(0), vec!["one", "middle!", ""]);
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
    fn accepting_all_that_joins_paragraphs_and_typing_between_both_count() {
        let body = r#"<w:p><w:pPr><w:rPr><w:del w:id="1" w:author="X"/></w:rPr></w:pPr><w:r><w:t>one</w:t></w:r></w:p><w:p><w:r><w:t>two</w:t></w:r></w:p><w:p><w:r><w:t>middle</w:t></w:r></w:p><w:p><w:ins w:id="2" w:author="X"><w:r><w:t>four</w:t></w:r></w:ins></w:p>"#;
        let mut room = marked_room(body);
        caret(&mut room.views[1], 2, 6);
        room.views[1].insert_text("!");
        room.send(1);
        assert_eq!(room.views[0].resolve_revisions(true), 2);
        room.send(0);
        room.sync();
        room.agree();
        assert!(changes(&room.views[0]).is_empty());
        assert_eq!(room.texts(0), vec!["onetwo", "middle!", "four"]);
    }

    #[test]
    fn a_toggle_queued_behind_a_change_that_lost_still_holds() {
        let mut room = Room::new(&["One", "Two"], 2);
        room.views[0].set_tracking(true);
        room.sync();
        // Off, with an edit to the second paragraph, sent; then back on, queued.
        room.views[0].set_tracking(false);
        caret(&mut room.views[0], 1, 3);
        room.views[0].insert_text("?");
        room.send(0);
        room.views[0].set_tracking(true);
        // The other copy's edit to the same paragraph gets to the relay first.
        caret(&mut room.views[1], 1, 3);
        room.views[1].insert_text("!");
        room.send(1);
        room.reorder();
        room.deliver();
        assert!(room.views[0].tracking());
        room.sync();
        room.agree();
        assert!(room.views[0].tracking() && room.views[1].tracking());
    }

    #[test]
    fn an_edit_after_a_lost_one_and_a_toggle_is_kept() {
        let mut room = Room::new(&["One", "Two", "Three"], 2);
        room.views[0].set_tracking(true);
        room.sync();
        room.views[0].set_tracking(false);
        caret(&mut room.views[0], 1, 3);
        room.views[0].insert_text("?");
        room.send(0);
        room.views[0].set_tracking(true);
        caret(&mut room.views[1], 1, 3);
        room.views[1].insert_text("!");
        room.send(1);
        room.reorder();
        // The conflicting edit arrives; then this copy types elsewhere before its own comes back.
        let first = room.queue.remove(0);
        for v in &mut room.views {
            v.collab_receive(&first);
        }
        caret(&mut room.views[0], 2, 5);
        room.views[0].insert_text("Z");
        room.sync();
        room.agree();
        assert_eq!(room.texts(0)[2], "ThreeZ");
        assert!(room.views[0].tracking() && room.views[1].tracking());
    }

    #[test]
    fn accepting_many_joins_and_typing_after_them_both_count() {
        let mut body = String::new();
        for i in 0..70 {
            body.push_str(&format!(
                r#"<w:p><w:pPr><w:rPr><w:del w:id="{}" w:author="X"/></w:rPr></w:pPr><w:r><w:t>p{i}</w:t></w:r></w:p>"#,
                i + 1
            ));
        }
        body.push_str(r#"<w:p><w:r><w:t>end</w:t></w:r></w:p><w:p><w:r><w:t>middle</w:t></w:r></w:p><w:p><w:ins w:id="99" w:author="X"><w:r><w:t>last</w:t></w:r></w:ins></w:p>"#);
        let mut room = marked_room(&body);
        caret(&mut room.views[1], 71, 6);
        room.views[1].insert_text("!");
        room.send(1);
        assert_eq!(room.views[0].resolve_revisions(true), 71);
        room.send(0);
        room.sync();
        room.agree();
        assert!(changes(&room.views[0]).is_empty());
        assert_eq!(room.texts(0).len(), 3);
        assert_eq!(room.texts(0)[1], "middle!");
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

    #[test]
    fn revisions_version_follows_changes_from_other_copies() {
        let mut room = Room::new(&["Alpha beta", "Gamma"], 2);
        let start = room.views[1].revisions_version();
        // Plain typing from another copy leaves the version.
        caret(&mut room.views[0], 1, 5);
        room.views[0].insert_text("!");
        room.sync();
        assert_eq!(room.agree(), ["Alpha beta", "Gamma!"]);
        assert_eq!(room.views[1].revisions_version(), start);
        // Their tracked typing changes it, and the list matches theirs.
        room.views[0].set_author("Ann");
        room.views[0].set_tracking(true);
        caret(&mut room.views[0], 0, 5);
        room.views[0].insert_text(" new");
        room.sync();
        let tracked = room.views[1].revisions_version();
        assert_ne!(tracked, start);
        assert_eq!(room.views[1].revisions(), room.views[0].revisions());
        assert_eq!(room.views[1].revisions().len(), 1);
        // Typing here, untracked, after their change leaves it.
        room.views[1].set_tracking(false);
        room.sync();
        caret(&mut room.views[1], 1, 6);
        room.views[1].insert_text("?");
        assert_eq!(room.views[1].revisions_version(), tracked);
        // Their accepting it, and undoing that, change it each time.
        room.views[0].resolve_revisions(true);
        room.sync();
        let accepted = room.views[1].revisions_version();
        assert_ne!(accepted, tracked);
        assert!(room.views[1].revisions().is_empty());
        assert!(room.views[0].undo());
        room.sync();
        assert_ne!(room.views[1].revisions_version(), accepted);
        assert_eq!(room.views[1].revisions(), room.views[0].revisions());
        assert_eq!(room.views[1].revisions().len(), 1);
        // Undo here, shared, goes through the replica.
        assert!(room.views[1].undo());
        room.sync();
        assert_eq!(room.views[0].revisions(), room.views[1].revisions());
        room.views[0].check_revisions_version();
        room.views[1].check_revisions_version();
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

    #[test]
    fn an_agents_paragraph_the_person_changed_stays() {
        let mut room = with_agent(&["One"]);
        insert(&mut room.views[1], 1, &["Agent A", "Agent B", "Agent C"]);
        room.sync();
        caret(&mut room.views[0], 2, 7);
        room.views[0].insert_text(", edited");
        room.sync();
        assert_eq!(undo_agent(&mut room), (2, 1));
        assert_eq!(room.agree(), ["One", "Agent B, edited"]);
    }

    #[test]
    fn a_persons_fix_inside_an_agents_rewrite_stays() {
        let mut room = with_agent(&["The first draft"]);
        room.views[1].set_selection(Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(0), 15) });
        room.views[1].insert_text("A new sentence");
        room.sync();
        caret(&mut room.views[0], 0, 5);
        room.views[0].insert_text("er");
        room.sync();
        assert_eq!(undo_agent(&mut room), (0, 1));
        assert_eq!(room.agree(), ["A newer sentence"]);
    }

    #[test]
    fn a_change_the_relay_hasnt_sent_back_stays() {
        let mut room = with_agent(&["One", "Two"]);
        caret(&mut room.views[1], 1, 3);
        room.views[1].insert_text(" by the agent");
        room.sync();
        // Typed here and not back from the relay when the undo is made.
        caret(&mut room.views[0], 1, 0);
        room.views[0].insert_text("Number ");
        assert_eq!(undo_agent(&mut room), (1, 0));
        assert_eq!(room.agree(), ["One", "Number Two"]);
    }

    #[test]
    fn an_agents_changes_can_be_undone_after_a_late_name() {
        let mut room = with_agent(&["One", "Two"]);
        room.views[1].set_author("Agent");
        caret(&mut room.views[1], 1, 3);
        room.views[1].insert_text(" by the agent");
        room.sync();
        room.views[0].set_tracking(true);
        caret(&mut room.views[0], 0, 3);
        room.views[0].insert_text(" mine");
        room.sync();
        room.views[0].set_author("Ann");
        room.sync();
        assert_eq!(undo_agent(&mut room), (1, 0));
        assert_eq!(room.agree(), ["One mine", "Two"]);
        assert_eq!(changes(&room.views[1]), [(crate::RevisionKind::Insertion, "Ann".to_string(), " mine".to_string())]);
    }

    #[test]
    fn only_the_agents_later_changes_go() {
        let mut room = with_agent(&["One", "Two"]);
        caret(&mut room.views[1], 0, 3);
        room.views[1].insert_text(" first");
        room.sync();
        let from = room.seq + 1;
        caret(&mut room.views[1], 1, 3);
        room.views[1].insert_text(" second");
        room.sync();
        let agent = "c1";
        assert_eq!(room.views[0].collab_undo(agent, from, true).changed, 1);
        assert_eq!(room.agree(), ["One first", "Two second"], "asking changes nothing");
        room.views[0].collab_undo(agent, from, false);
        room.sync();
        assert_eq!(room.agree(), ["One first", "Two"]);
        assert_eq!(room.views[0].collab_undo(agent, from, true).changed, 0);
        undo_agent(&mut room);
        assert_eq!(room.agree(), ["One", "Two"]);
    }

    #[test]
    fn an_agents_changes_can_be_undone_after_it_left() {
        let mut room = with_agent(&["One", "Two"]);
        insert(&mut room.views[1], 1, &["Agent"]);
        room.sync();
        let v = &mut room.views[0];
        v.collab_stop();
        insert(v, 0, &["Mine"]);
        caret(v, 3, 3);
        v.insert_text("!");
        caret(v, 0, 0);
        v.insert_text("x");
        assert!(v.undo());
        let agent = "c1";
        assert_eq!(v.collab_undo(agent, 0, false), office_engine::trail::Undone { changed: 1, kept: 0 });
        assert_eq!(texts(v), ["Mine", "One", "Two!"]);
        assert!(v.undo());
        assert_eq!(texts(v), ["Mine", "One", "Agent", "Two!"]);
        assert!(v.redo());
        assert_eq!(texts(v), ["Mine", "One", "Two!"]);
    }

    #[test]
    fn another_persons_changes_stay_too() {
        let mut room = Room::new(&["One", "Two"], 3);
        room.views[0].collab_watch("c1");
        caret(&mut room.views[1], 0, 3);
        room.views[1].insert_text(" agent");
        room.sync();
        caret(&mut room.views[2], 0, 0);
        room.views[2].insert_text("Guest ");
        room.sync();
        undo_agent(&mut room);
        assert_eq!(room.agree(), ["Guest One", "Two"]);
    }

    #[test]
    fn a_new_document_an_agent_filled_is_empty_again() {
        let mut room = with_agent(&[""]);
        room.views[1].insert_text("Title");
        room.sync();
        insert(&mut room.views[1], 1, &["Body"]);
        room.sync();
        room.views[1].delete_blocks(&[], 0, 0).unwrap();
        room.sync();
        undo_agent(&mut room);
        assert_eq!(room.agree(), [""]);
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

    #[test]
    fn typing_in_an_agents_paragraph_before_seeing_it_undone_brings_it_back() {
        for undo_first in [true, false] {
            let mut room = Room::new(&["One"], 3);
            room.views[0].collab_watch("c1");
            insert(&mut room.views[1], 1, &["Agent A", "Agent B"]);
            room.sync();
            room.views[0].collab_undo("c1", 0, false);
            caret(&mut room.views[2], 2, 7);
            room.views[2].insert_text(" and mine");
            room.send(if undo_first { 0 } else { 2 });
            caret(&mut room.views[0], 0, 3);
            room.views[0].insert_text(" more");
            room.sync();
            let texts = room.agree();
            assert!(texts.contains(&"Agent B and mine".to_string()) && texts[0] == "One more", "{undo_first}: {texts:?}");
        }
    }

    /// People type while undos of an agent's changes are on their way: nothing typed goes, and
    /// every copy agrees.
    #[test]
    fn random_typing_across_an_undo_stays() {
        let mut seed = 23u32;
        let mut random = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) % n
        };
        for round in 0..rounds() {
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
        }
    }

    #[test]
    fn typing_over_a_dropped_undo_stays_in_its_paragraph() {
        let mut room = Room::new(&["Heading", "Repeated", "Tail"], 3);
        room.views[0].collab_watch("c1");
        insert(&mut room.views[1], 1, &["Repeated", "Agent"]);
        room.sync();
        assert_eq!(room.agree(), ["Heading", "Repeated", "Agent", "Repeated", "Tail"]);
        caret(&mut room.views[2], 2, 5);
        room.views[2].insert_text(" edited");
        room.send(2);
        assert!(room.views[0].collab_undo("c1", 0, false).changed > 0);
        assert_eq!(texts(&room.views[0]), ["Heading", "Repeated", "Tail"]);
        room.send(0);
        caret(&mut room.views[0], 1, 8);
        room.views[0].insert_text(" mine");
        room.sync();
        assert_eq!(room.agree(), ["Heading", "Repeated", "Agent edited", "Repeated mine", "Tail"]);
    }

    /// How many random rounds to go through: more with `ROUNDS`, to look for rare cases.
    fn rounds() -> u32 {
        std::env::var("ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(400)
    }

    /// Whatever people and an agent do, undoing the agent's changes leaves the words people
    /// typed, and undoing that brings everything back.
    #[test]
    fn random_changes_keep_the_persons() {
        let mut seed = 11u32;
        let mut random = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) % n
        };
        for round in 0..rounds() * 2 {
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
        }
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

    #[test]
    fn a_footnote_comes_back_from_the_recovery_journal() {
        let mut host = office_engine::measure::FixedMeasurer::default();
        let b = bytes(&["one"]);
        let mut v = WordView::open(&b).unwrap();
        v.recovery_start();
        assert!(v.insert_note(&mut host, NoteKind::Footnote));
        v.insert_text("kept");
        let collab::JournalTake::Delta(delta) = v.recovery_take() else { panic!("a delta") };
        let mut back = WordView::open(&b).unwrap();
        assert!(back.recovery_apply(&delta));
        assert_eq!(office_core::model::blocks_text(&word(&back.doc).unwrap().notes[0].blocks).replace('\u{fffc}', ""), " kept");
        back.layout(&mut host);
        assert_eq!(back.pages[0].footnotes.len(), 1);
    }

    #[test]
    fn recovery_starts_over_when_a_paragraph_the_page_marked_changes() {
        // The second is marked in the saved copy only, and the third has the file's own comment.
        let mut doc = Document::new(Kind::Word);
        doc.body = Body::Flow { blocks: ["One", "Two", "Three"].iter().map(|t| Block::Paragraph(Paragraph::text(*t))).collect() };
        crate::add_comment(&mut doc, 2, "Wes", None, None, "Hm").unwrap();
        let b = Compiler::new().with_layer(Words).write_as::<office_core::Docx>(&doc).unwrap();
        let taken = |block: u32, marked: bool, undo: bool| {
            let mut v = WordView::open(&b).unwrap();
            caret(&mut v, block, 0);
            if undo {
                v.insert_text("x");
            }
            let id = v.paragraph_states()[1].0.clone();
            v.recovery_start();
            if marked {
                v.recovery_marked(vec![id]);
            }
            if undo {
                assert!(v.undo());
            } else {
                v.insert_text("x");
            }
            matches!(v.recovery_take(), collab::JournalTake::Delta(_))
        };
        for undo in [false, true] {
            assert_eq!([0, 1, 2].map(|i| taken(i, true, undo)), [true, false, false], "undo: {undo}");
            assert_eq!([0, 1, 2].map(|i| taken(i, false, undo)), [true; 3], "undo: {undo}");
        }
    }

    #[test]
    fn recovery_starts_over_when_a_comment_starts_in_a_link() {
        // It ends in the next paragraph, where its reference is.
        let body = r#"<w:p><w:hyperlink w:anchor="x"><w:commentRangeStart w:id="0"/><w:r><w:t>One</w:t></w:r></w:hyperlink></w:p><w:p><w:r><w:t>Two</w:t></w:r><w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r></w:p><w:p><w:r><w:t>Three</w:t></w:r></w:p>"#;
        for (block, delta) in [(0, false), (1, false), (2, true)] {
            let v = &mut marked_room(body).0.views.remove(0);
            v.collab_stop();
            v.recovery_start();
            v.recovery_marked(Vec::new());
            caret(v, block, 0);
            v.insert_text("x");
            assert_eq!(matches!(v.recovery_take(), collab::JournalTake::Delta(_)), delta, "paragraph {block}");
        }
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

    #[test]
    fn an_agents_footnote_can_be_undone_after_saving_gave_the_ids_out_again() {
        let mut host = office_engine::measure::FixedMeasurer::default();
        let mut room = with_agent(&["One", "Two"]);
        let add = |v: &mut WordView, block: u32, text: &str| {
            let mut host = office_engine::measure::FixedMeasurer::default();
            caret(v, block, 3);
            assert!(v.insert_note(&mut host, NoteKind::Footnote));
            v.insert_text(text);
            v.exit_header_footer();
        };
        add(&mut room.views[1], 1, "agent's");
        room.sync();
        let v = &mut room.views[0];
        v.collab_stop();
        add(v, 0, "mine");
        v.save().unwrap();
        let mut shown = |v: &mut WordView| -> Vec<String> {
            v.layout(&mut host);
            let notes = &word(&v.doc).unwrap().notes;
            let text = |n: usize| office_core::model::blocks_text(&notes[n].blocks).replace('\u{fffc}', "").trim().to_string();
            v.pages[0].footnotes.iter().map(|s| text(s.note)).collect()
        };
        assert_eq!(shown(v), ["mine", "agent's"]);
        assert!(v.collab_undo("c1", 0, false).changed > 0);
        assert_eq!(shown(v), ["mine"]);
        assert!(v.undo());
        assert_eq!(shown(v), ["mine", "agent's"]);
    }

    /// Three copies on connections of their own speeds type runs, delete, add lines, format and
    /// undo, in the same few paragraphs: they always end up the same, markup and all.
    #[test]
    fn random_edits_on_slow_connections_converge() {
        for round in TestNet::rounds(400) {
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
            for _ in 0..60 {
                net.until(&mut room, net.now + next(120) as f64);
                let i = next(3) as usize;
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
            net.settle(&mut room);
            room.agree();
            let whole =
                |v: &WordView| v.blocks(StoryId::Body).iter().map(|b| blocks_fingerprint(std::slice::from_ref(b))).collect::<Vec<_>>();
            for v in &room.views[1..] {
                assert_eq!(whole(v), whole(&room.views[0]), "round {round}");
            }
            assert!(room.views.iter().all(|v| !v.collab_pending()), "round {round}");
        }
    }

    /// The guest types a sentence, 15 characters a second, half a second away from the relay.
    #[test]
    fn typing_on_a_slow_connection_arrives_as_its_typed() {
        const LINE: &str = "Most learners live within a ten minute walk.";
        let mut room = Room::new(&["Intro.", "Body: ", "End"], 2);
        let mut net = TestNet::new(&[0.1, 200.0]);
        caret(&mut room.views[1], 1, 6);
        for c in LINE.chars() {
            room.views[1].insert_text(&c.to_string());
            net.flush(&mut room, 1);
            net.until(&mut room, net.now + 1000.0 / 15.0);
        }
        // The change on its way when the last key came, and the one with the rest.
        assert!(net.settle(&mut room) < 850.0);
        assert_eq!(room.agree()[1], format!("Body: {LINE}"));
        assert!(net.sent[1] <= 10, "{} changes", net.sent[1]);
        // It's still one run of typing to undo at each space, and undo reaches the others.
        while room.views[1].undo() {
            net.settle(&mut room);
        }
        assert_eq!(room.agree()[1], "Body: ");
    }

    /// How many changes go out for what `edit` does while another change is on its way.
    fn changes_after(paras: &[&str], edit: impl FnOnce(&mut dyn FnMut(&mut dyn FnMut(&mut WordView)))) -> (usize, Vec<String>) {
        let mut room = Room::new(paras, 2);
        let mut net = TestNet::new(&[0.1, 200.0]);
        caret(&mut room.views[1], 0, 0);
        room.views[1].insert_text("x");
        net.flush(&mut room, 1);
        edit(&mut |f| {
            f(&mut room.views[1]);
            net.flush(&mut room, 1);
        });
        net.settle(&mut room);
        (net.sent[1] - 1, room.agree())
    }

    #[test]
    fn only_typing_that_carries_on_goes_as_one_change() {
        // Typing, and taking back some of what was just typed.
        let (n, text) = changes_after(&["One", "Two"], |step| {
            step(&mut |v| caret(v, 1, 3));
            "abcd".chars().for_each(|c| step(&mut |v| v.insert_text(&c.to_string())));
            step(&mut |v| v.backspace(false));
        });
        assert_eq!((n, text), (1, vec!["xOne".to_string(), "Twoabc".into()]));
        // Two places in a paragraph: someone may be changing what's between them.
        let (n, text) = changes_after(&["One", "Two words"], |step| {
            for (at, c) in [(9, "a"), (10, "b"), (0, "c"), (1, "d")] {
                step(&mut |v| caret(v, 1, at));
                step(&mut |v| v.insert_text(c));
            }
        });
        assert_eq!((n, text), (2, vec!["xOne".to_string(), "cdTwo wordsab".into()]));
        // Typing merges with a change elsewhere in its paragraph, and Enter doesn't. What's typed
        // on the new line goes with it.
        let (n, text) = changes_after(&["One", "Two"], |step| {
            step(&mut |v| caret(v, 1, 3));
            step(&mut |v| v.insert_text("a"));
            step(&mut |v| v.insert_text("b"));
            step(&mut |v| v.enter());
            step(&mut |v| v.insert_text("c"));
            step(&mut |v| v.insert_text("d"));
        });
        assert_eq!((n, text), (2, vec!["xOne".to_string(), "Twoab".into(), "cd".into()]));
        // But not deleting what it took along, or typing in the first half.
        let (n, text) = changes_after(&["One", "Two words"], |step| {
            step(&mut |v| caret(v, 1, 3));
            step(&mut |v| v.enter());
            step(&mut |v| v.insert_text("c"));
            step(&mut |v| v.delete_forward(false));
            step(&mut |v| caret(v, 1, 3));
            step(&mut |v| v.insert_text("!"));
        });
        assert_eq!((n, text), (3, vec!["xOne".to_string(), "Two!".into(), "cwords".into()]));
        // Deleting back into what was there takes more of it with each key.
        let (n, text) = changes_after(&["One", "Two"], |step| {
            step(&mut |v| caret(v, 1, 3));
            (0..3).for_each(|_| step(&mut |v| v.backspace(false)));
        });
        assert_eq!((n, text), (3, vec!["xOne".to_string(), String::new()]));
        // Formatting isn't typing.
        let (n, _) = changes_after(&["One", "Two"], |step| {
            step(&mut |v| caret(v, 1, 3));
            step(&mut |v| v.insert_text("a"));
            step(&mut |v| v.list(Some(crate::ListKind::Bullets)));
        });
        assert_eq!(n, 2);
    }

    #[test]
    fn a_long_time_offline_goes_out_a_batch_at_a_time() {
        let mut room = Room::new(&["One", "Two"], 2);
        let mut net = TestNet::new(&[0.1, 10.0]);
        let typed: String = "a sentence typed offline, again and again. ".chars().cycle().take(3000).collect();
        caret(&mut room.views[1], 1, 3);
        for c in typed.chars() {
            room.views[1].insert_text(&c.to_string());
            room.views[1].collab_stage();
        }
        let first = room.views[1].collab_take().unwrap();
        let sent = first["steps"]["steps"][0]["after"].to_string().len();
        assert!((250..450).contains(&sent), "{sent}");
        // Back online, the rest follows as each comes back.
        room.seq += 1;
        let op = json!({ "seq": room.seq, "client": "c1", "id": first["id"], "base": first["base"], "steps": first["steps"] });
        for v in &mut room.views {
            v.collab_receive(&op);
        }
        net.settle(&mut room);
        assert!((12..30).contains(&net.sent[1]), "{}", net.sent[1]);
        assert_eq!(room.agree(), ["One".to_string(), format!("Two{typed}")]);
    }

    fn select(v: &mut WordView, from: (u32, u32), to: (u32, u32)) {
        v.set_selection(Selection { anchor: Pos::new(Path::top(from.0), from.1), focus: Pos::new(Path::top(to.0), to.1) });
    }

    #[test]
    fn a_deletion_that_loses_says_what_it_would_have_deleted() {
        // From inside a paragraph up to the next heading, while someone changes a word there.
        for tracked in [false, true] {
            let mut room = Room::new(&["Aim. The project builds on it", "2. Statement of Need", "End"], 2);
            if tracked {
                room.views[1].set_tracking(true);
                room.sync();
            }
            select(&mut room.views[1], (0, 5), (1, 0));
            room.views[1].backspace(false);
            select(&mut room.views[0], (0, 9), (0, 16));
            room.views[0].insert_text("plan");
            room.send(0);
            room.send(1);
            room.sync();
            // With tracking on, what each took out is still there, marked.
            assert_eq!(room.agree()[0], if tracked { "Aim. The projectplan builds on it" } else { "Aim. The plan builds on it" });
            let lost = room.views[1].collab_lost();
            assert_eq!(
                (&lost[0]["text"], &lost[0]["deleted"]),
                (&json!(""), &json!(["The project builds on it"])),
                "tracked {tracked}: {lost}"
            );
        }
    }

    #[test]
    fn a_deletion_a_key_at_a_time_and_whole_paragraphs_say_what_went() {
        let mut room = Room::new(&["one two three", "gone", "end"], 2);
        caret(&mut room.views[1], 0, 7);
        for _ in 0..3 {
            room.views[1].backspace(false);
        }
        select(&mut room.views[0], (0, 4), (0, 7));
        room.views[0].insert_text("TWO");
        room.send(0);
        room.send(1);
        room.sync();
        assert_eq!(room.views[1].collab_lost()[0]["deleted"], json!(["two"]));
        room.views[1].collab_dismiss(1);

        room.views[1].delete_blocks(&[], 1, 1).unwrap();
        caret(&mut room.views[0], 1, 4);
        room.views[0].insert_text("!");
        room.send(0);
        room.send(1);
        room.sync();
        assert_eq!(room.views[1].collab_lost()[0]["deleted"], json!([]));
        room.views[1].collab_dismiss(2);

        // Typing over a word is still what was typed.
        for (i, word) in [(0, "un"), (1, "fin")] {
            select(&mut room.views[i], (2, 0), (2, 3));
            room.views[i].insert_text(word);
        }
        room.send(0);
        room.send(1);
        room.sync();
        let lost = room.views[1].collab_lost();
        assert_eq!((&lost[0]["text"], &lost[0]["deleted"]), (&json!("fin"), &json!(null)));
    }

    #[test]
    fn two_deletions_in_one_paragraph_are_both_quoted() {
        for (first, second, said) in [((0, 4), (5, 10), ["red", "blue"]), ((9, 14), (0, 4), ["blue", "red"])] {
            let mut room = Room::new(&["red green blue", "end"], 2);
            for (from, to) in [first, second] {
                select(&mut room.views[1], (0, from), (0, to));
                room.views[1].backspace(false);
            }
            assert_eq!(room.texts(1)[0], "green");
            select(&mut room.views[0], (0, 0), (0, 14));
            room.views[0].insert_text("yellow");
            room.send(0);
            room.send(1);
            room.sync();
            assert_eq!(room.agree()[0], "yellow");
            let lost = room.views[1].collab_lost();
            assert_eq!((&lost[0]["text"], &lost[0]["deleted"]), (&json!(""), &json!(said)), "{lost}");
        }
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

    #[test]
    fn a_lost_undo_or_an_uncertain_deletion_has_no_quote() {
        // Undoing typing takes text out, but it isn't a deletion the person made.
        let mut room = Room::new(&["one", "end"], 2);
        caret(&mut room.views[1], 0, 3);
        room.views[1].insert_text(" two");
        room.sync();
        assert_eq!(lost_deletion(&mut room, 0, |v| assert!(v.undo())), json!(null));
        assert_eq!(room.views[1].collab_lost()[0]["text"], json!(""));
        // Which "a" went isn't known without the caret there.
        let from = |t: &str| Block::Paragraph(Paragraph::text(t));
        let step = WStep::Text(
            StoryId::Body,
            Splice { container: vec![], index: 0, removed: vec![from("aab")], inserted: vec![from("ab")], sides: None },
        );
        let at = |block: u32, offset: u32| Pos::new(Path::top(block), offset);
        assert!(matches!(did(&step, None), Did::CutSome));
        assert!(matches!(did(&step, Some(&at(1, 0))), Did::CutSome));
        assert!(matches!(did(&step, Some(&at(0, 1))), Did::Cut { at: 1, .. }));
        assert!(matches!(did(&step, Some(&at(0, 9))), Did::CutSome));
        // Rejecting a tracked insertion leaves the caret where it was, at the other "cat ".
        let mut room = Room::new(&["cat sat", "end"], 2);
        room.views[1].set_tracking(true);
        caret(&mut room.views[1], 0, 0);
        room.views[1].insert_text("cat ");
        room.sync();
        let quoted = lost_deletion(&mut room, 0, |v| {
            caret(v, 0, 4);
            assert_eq!(v.resolve_revisions(false), 1);
        });
        assert_eq!(quoted, json!([]));
        // Cutting leaves it where the words were.
        let quoted = lost_deletion(&mut Room::new(&["cat cat sat", "end"], 2), 0, |v| {
            select(v, (0, 4), (0, 8));
            v.cut();
        });
        assert_eq!(quoted, json!(["cat"]));
    }

    /// Typed where a word was just deleted, on a slow connection: they go as one change, which isn't
    /// told as a deletion.
    #[test]
    fn typing_joined_to_a_deletion_is_quoted_as_typed() {
        let mut room = Room::new(&["one two three", "end"], 2);
        let mut net = TestNet::new(&[0.1, 100.0]);
        caret(&mut room.views[1], 1, 0);
        room.views[1].insert_text("x");
        net.flush(&mut room, 1);
        select(&mut room.views[1], (0, 4), (0, 7));
        room.views[1].backspace(false);
        net.flush(&mut room, 1);
        room.views[1].insert_text("2");
        net.flush(&mut room, 1);
        net.until(&mut room, 210.0);
        assert_eq!(net.sent[1], 2);
        select(&mut room.views[0], (0, 0), (0, 13));
        room.views[0].insert_text("theirs");
        net.settle(&mut room);
        let lost = room.views[1].collab_lost();
        assert_eq!((&lost[0]["text"], &lost[0]["deleted"]), (&json!("one 2 three"), &json!(null)));
    }

    #[test]
    fn put_back_is_offered_again_when_a_paragraph_in_a_table_returns() {
        use office_core::model::Table;
        let mut doc = Document::new(Kind::Word);
        let table = Table::from_text(&[vec!["cell one".into()], vec!["second".into()]], Default::default());
        doc.body = Body::Flow { blocks: vec![Block::Table(table), Block::Paragraph(Paragraph::text("end"))] };
        let b = Compiler::new().with_layer(Words).write_as::<office_core::Docx>(&doc).unwrap();
        let mut room = Room(collab::TestRoom::from_views((0..2).map(|_| WordView::open(&b).unwrap()).collect()));
        let cell = |a: u32, f: u32| {
            let at = |o| Pos::new(Path(vec![0, 0, 0, 0]), o);
            Selection { anchor: at(a), focus: at(f) }
        };
        for (i, word) in [(0, "theirs"), (1, "mine")] {
            room.views[i].set_selection(cell(0, 4));
            room.views[i].insert_text(word);
        }
        room.send(0);
        room.send(1);
        room.sync();
        let restore = |room: &Room| room.views[1].collab_lost()[0]["restore"].clone();
        assert_eq!(restore(&room), json!(true));
        // The row goes and comes back, and the body has as many blocks all along.
        room.views[0].set_selection(cell(0, 0));
        room.views[0].table_op(super::super::TableOp::DeleteRow);
        room.sync();
        assert_eq!(restore(&room), json!(false));
        assert!(room.views[0].undo());
        room.sync();
        assert_eq!(restore(&room), json!(true));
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
    fn undo_works_in_a_paragraph_someone_typed_in_since() {
        // Before the change came back from the relay, and after.
        for back in [false, true] {
            let mut room = Room::new(&["One two", "Other"], 2);
            type_at(&mut room.views[1], 0, 7, " mine");
            if back {
                room.sync();
            }
            type_at(&mut room.views[0], 0, 0, "Theirs ");
            room.send(0);
            room.sync();
            assert_eq!(room.agree()[0], "Theirs One two mine");
            assert!(room.views[1].undo());
            assert_eq!(room.views[1].undo_stays(), Stays::Nothing);
            room.sync();
            assert_eq!(room.agree()[0], "Theirs One two");
            // Redo puts it back where it belongs, though they've typed more.
            type_at(&mut room.views[0], 0, 0, "Oh ");
            room.sync();
            assert!(room.views[1].redo());
            room.sync();
            assert_eq!(room.agree()[0], "Oh Theirs One two mine");
            assert!(room.views[1].undo());
            assert!(!room.views[1].can_undo());
            room.sync();
            assert_eq!(room.agree()[0], "Oh Theirs One two");
        }
    }

    #[test]
    fn undo_goes_on_to_the_last_change_that_can_be_and_says_so() {
        let mut room = Room::new(&["Base", "Other"], 2);
        type_at(&mut room.views[1], 1, 5, " first");
        type_at(&mut room.views[1], 0, 4, " second");
        room.sync();
        // Someone rewrites part of the second.
        room.views[0].set_selection(Selection { anchor: Pos::new(Path::top(0), 6), focus: Pos::new(Path::top(0), 11) });
        room.views[0].insert_text("ECON");
        room.sync();
        assert_eq!(room.agree(), ["Base sECON", "Other first"]);
        assert!(room.views[1].undo());
        assert_eq!(room.views[1].undo_stays(), Stays::All);
        room.sync();
        assert_eq!(room.agree(), ["Base sECON", "Other"]);
        // With nothing left, it says no, and that nothing's in the way.
        assert!(!room.views[1].undo());
        assert_eq!(room.views[1].undo_stays(), Stays::Nothing);
        // What it let go isn't offered to redo either.
        assert!(room.views[1].redo());
        assert!(!room.views[1].can_redo());
        room.sync();
        assert_eq!(room.agree(), ["Base sECON", "Other first"]);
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

    #[test]
    fn undoing_a_split_joins_what_someone_typed_in_since() {
        let mut room = Room::new(&["One two", "Other"], 2);
        caret(&mut room.views[1], 0, 3);
        room.views[1].enter();
        room.sync();
        type_at(&mut room.views[0], 0, 0, "Theirs ");
        // And a paragraph above it all.
        insert(&mut room.views[0], 0, &["Above"]);
        room.sync();
        assert_eq!(room.agree(), ["Above", "Theirs One", " two", "Other"]);
        assert!(room.views[1].undo());
        room.sync();
        assert_eq!(room.agree(), ["Above", "Theirs One two", "Other"]);
        assert!(room.views[1].redo());
        room.sync();
        assert_eq!(room.agree(), ["Above", "Theirs One", " two", "Other"]);
        // Typing in the second half can't be told from the join: it stays, and the person hears.
        type_at(&mut room.views[0], 2, 4, " theirs");
        room.sync();
        assert!(!room.views[1].undo());
        assert_eq!(room.views[1].undo_stays(), Stays::All);
        room.sync();
        assert_eq!(room.agree(), ["Above", "Theirs One", " two theirs", "Other"]);
    }

    #[test]
    fn undo_finds_a_paragraph_someone_moved_down_or_put_another_into() {
        let mut room = Room::new(&["One", "Two three"], 2);
        type_at(&mut room.views[1], 0, 3, " mine");
        caret(&mut room.views[1], 1, 3);
        room.views[1].enter();
        room.sync();
        // Enter at the start of the first, and a paragraph between the halves of the second.
        caret(&mut room.views[0], 0, 0);
        room.views[0].enter();
        type_at(&mut room.views[0], 1, 8, " theirs");
        insert(&mut room.views[0], 3, &["Between"]);
        room.sync();
        assert_eq!(room.agree(), ["", "One mine theirs", "Two", "Between", " three"]);
        // The split can't be undone around it, and what was typed before it can.
        assert!(room.views[1].undo());
        assert_eq!(room.views[1].undo_stays(), Stays::All);
        room.sync();
        assert_eq!(room.agree(), ["", "One theirs", "Two", "Between", " three"]);
    }

    #[test]
    fn undoing_a_deletion_or_split_that_was_lost_puts_nothing_in_twice() {
        let mut room = Room::new(&["A", "B words", "C", "D words"], 2);
        room.views[1].delete_blocks(&[], 1, 1).unwrap();
        caret(&mut room.views[1], 2, 1);
        room.views[1].enter();
        type_at(&mut room.views[0], 1, 7, " theirs");
        type_at(&mut room.views[0], 3, 1, " theirs");
        room.send(0);
        room.send(1);
        room.sync();
        assert_eq!(room.agree(), ["A", "B words theirs", "C", "D theirs words"]);
        assert!(!room.views[1].undo());
        room.sync();
        assert_eq!(room.agree(), ["A", "B words theirs", "C", "D theirs words"]);
    }

    #[test]
    fn undo_puts_deleted_paragraphs_back_where_they_were() {
        for back in [false, true] {
            let mut room = Room::new(&["A", "B", "C", "D"], 2);
            room.views[1].delete_blocks(&[], 2, 2).unwrap();
            if back {
                room.sync();
            }
            insert(&mut room.views[0], 1, &["x", "y"]);
            room.sync();
            assert_eq!(room.agree(), ["A", "x", "y", "B", "D"]);
            assert!(room.views[1].undo());
            room.sync();
            assert_eq!(room.agree(), ["A", "x", "y", "B", "C", "D"], "back {back}");
        }
    }

    #[test]
    fn undo_takes_back_the_parts_of_a_change_that_it_can() {
        let mut room = Room::new(&["cat", "cat", "cat"], 2);
        room.views[1].begin_group();
        for i in 0..3 {
            type_at(&mut room.views[1], i, 3, "alog");
        }
        room.views[1].end_group();
        room.sync();
        room.views[0].set_selection(Selection { anchor: Pos::new(Path::top(1), 3), focus: Pos::new(Path::top(1), 5) });
        room.views[0].insert_text("ch");
        room.sync();
        assert_eq!(room.agree(), ["catalog", "catchog", "catalog"]);
        assert!(room.views[1].undo());
        assert_eq!(room.views[1].undo_stays(), Stays::Some);
        room.sync();
        assert_eq!(room.agree(), ["cat", "catchog", "cat"]);
        assert!(room.views[1].redo());
        room.sync();
        assert_eq!(room.agree(), ["catalog", "catchog", "catalog"]);
    }

    #[test]
    fn undo_after_sharing_stops_finds_what_it_undoes() {
        let mut room = Room::new(&["One", "Two"], 2);
        type_at(&mut room.views[1], 1, 3, " mine");
        room.sync();
        insert(&mut room.views[0], 0, &["Above", "it"]);
        type_at(&mut room.views[0], 3, 0, "Their ");
        room.sync();
        let v = &mut room.views[1];
        v.collab_stop();
        type_at(v, 2, 3, " alone");
        assert_eq!(texts(v), ["Above", "it", "One alone", "Their Two mine"]);
        assert!(v.undo());
        assert_eq!(texts(v), ["Above", "it", "One", "Their Two mine"]);
        assert!(v.undo());
        assert_eq!(texts(v), ["Above", "it", "One", "Their Two"]);
        assert!(v.redo() && v.redo());
        assert_eq!(texts(v), ["Above", "it", "One alone", "Their Two mine"]);
    }

    /// Typing in what an agent's undone change put in, late, brings it back where it was, though another of its
    /// changes was undone after.
    #[test]
    fn typing_after_two_undos_of_an_agents_changes_is_kept() {
        for at in 0..=7 {
            let mut room = Room::new(&["P0", "P1", "P2", "P3", "P4"], 3);
            room.views[0].collab_watch("c1");
            insert(&mut room.views[1], 1, &["N1", "N2"]);
            room.sync();
            let second = room.seq + 1;
            insert(&mut room.views[1], 5, &["M"]);
            room.sync();
            type_at(&mut room.views[2], 5, 1, " typed");
            // Copy 2 hears of the others' changes, and they of its, last.
            let mut held = Vec::new();
            let mut send = |room: &mut Room, i: usize| {
                while let Some(op) = room.views[i].collab_take() {
                    room.seq += 1;
                    let op =
                        json!({ "seq": room.seq, "client": format!("c{i}"), "id": op["id"], "base": op["base"], "steps": op["steps"] });
                    room.views[..2].iter_mut().for_each(|v| _ = v.collab_receive(&op));
                    held.push(op);
                }
            };
            room.views[0].collab_undo("c1", second, false);
            send(&mut room, 0);
            insert(&mut room.views[0], at, &["x"]);
            send(&mut room, 0);
            room.views[0].collab_undo("c1", 0, false);
            send(&mut room, 0);
            let typed = room.views[2].collab_take().unwrap();
            room.seq += 1;
            let typed = json!({ "seq": room.seq, "client": "c2", "id": typed["id"], "base": typed["base"], "steps": typed["steps"] });
            room.views[..2].iter_mut().for_each(|v| _ = v.collab_receive(&typed));
            held.into_iter().chain([typed]).for_each(|op| _ = room.views[2].collab_receive(&op));
            room.sync();
            let said = room.agree();
            let place = |t: &str| said.iter().position(|s| s == t).unwrap_or(usize::MAX);
            assert!(place("P2") < place("M typed") && place("M typed") < place("P3"), "{at}: {said:?} {}", room.views[2].collab_lost());
        }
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
        for round in 0..u64::from(rounds()) * 10 {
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
        }
    }

    /// Whatever two people do at once, undoing everything one of them did leaves every word the
    /// other typed, takes all of theirs unless it says something stays, and redoing it converges.
    #[test]
    fn random_undo_leaves_what_others_typed() {
        let first = std::env::var("FIRST").ok().and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
        for round in first..first + u64::from(rounds()) {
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
        }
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

    #[test]
    fn two_people_putting_the_same_in_one_place_undo_only_their_own() {
        for (mine, theirs) in [(1, 0), (0, 1)] {
            let mut room = Room::new(&["one", "end"], 2);
            for v in &mut room.views {
                insert(v, 1, &["same"]);
            }
            room.sync();
            assert_eq!(room.agree(), ["one", "same", "same", "end"]);
            caret(&mut room.views[theirs], 1, 4);
            let ids = |v: &WordView| v.blocks(StoryId::Body).iter().map(|b| block_id(b).map(str::to_string)).collect::<Vec<_>>();
            let before = ids(&room.views[0]);
            assert_ne!(before[1], before[2]);
            assert!(room.views[mine].undo());
            room.sync();
            assert_eq!(room.agree(), ["one", "same", "end"]);
            assert!(room.views[theirs].undo());
            room.sync();
            assert_eq!(room.agree(), ["one", "end"]);
        }
    }

    #[test]
    fn enter_in_front_of_text_leaves_its_id_with_it() {
        let mut room = Room::new(&["one"], 2);
        type_at(&mut room.views[0], 0, 3, " two");
        room.sync();
        let id = block_id(&room.views[0].blocks(StoryId::Body)[0]).unwrap().to_string();
        caret(&mut room.views[1], 0, 0);
        room.views[1].enter();
        room.sync();
        for v in &room.views {
            let ids: Vec<_> = v.blocks(StoryId::Body).iter().map(|b| block_id(b).unwrap()).collect();
            assert_eq!(ids[1], id);
            assert_ne!(ids[0], id);
        }
        assert!(room.views[1].undo());
        room.sync();
        assert_eq!(room.agree(), ["one two"]);
        assert_eq!(block_id(&room.views[0].blocks(StoryId::Body)[0]), Some(id.as_str()));
    }

    /// Enter in a list is two changes: the split, and the new item's number.
    #[test]
    fn undoing_enter_in_a_list_leaves_others_words() {
        // Where Enter was, which item someone types in, and what's there after undo.
        let cases: [(u32, u32, &[&str]); 3] = [(0, 1, &["one two theirs"]), (3, 0, &["one theirs two"]), (3, 1, &["one", " two theirs"])];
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
            // The text Enter moved can't go back with someone's words in it.
            let stays = after.len() == 2;
            assert_eq!(room.views[1].undo(), !stays, "{at} {block}");
            assert_eq!(room.views[1].undo_stays() == Stays::All, stays);
            room.sync();
            assert_eq!(room.agree(), after);
            let doc = &room.views[0].doc;
            assert!(crate::paragraphs(doc).into_iter().all(|p| crate::list_of(doc, p).is_some()), "{at} {block}");
        }
    }

    #[test]
    fn undo_leaves_a_copy_beside_what_it_takes_out() {
        let mut room = Room::new(&["one", "end"], 2);
        insert(&mut room.views[1], 1, &["first", "second"]);
        room.sync();
        // Someone puts the second in again, and takes the one there was out.
        insert(&mut room.views[0], 3, &["second"]);
        room.views[0].delete_blocks(&[], 2, 2).unwrap();
        room.sync();
        assert_eq!(room.agree(), ["one", "first", "second", "end"]);
        assert!(room.views[1].undo());
        room.sync();
        assert_eq!(room.agree(), ["one", "second", "end"]);
    }

    #[test]
    fn undo_in_a_footnote_leaves_a_line_that_says_the_same() {
        let mut host = office_engine::measure::FixedMeasurer::default();
        let mut room = Room::new(&["one"], 2);
        let line = |v: &mut WordView, line: u32, offset: u32, s: &str| {
            v.story = StoryId::Note(0);
            caret(v, line, offset);
            v.insert_text(s);
        };
        let notes = |v: &WordView| -> Vec<String> {
            word(&v.doc).unwrap().notes[0]
                .blocks
                .iter()
                .map(|b| if let Block::Paragraph(p) = b { text::flat(p).text } else { String::new() })
                .collect()
        };
        caret(&mut room.views[0], 0, 3);
        assert!(room.views[0].insert_note(&mut host, NoteKind::Footnote));
        room.views[0].enter();
        room.views[0].enter();
        room.sync();
        line(&mut room.views[0], 1, 0, "x");
        room.sync();
        line(&mut room.views[1], 2, 0, "x");
        room.sync();
        line(&mut room.views[0], 2, 1, "y");
        room.sync();
        assert_eq!(notes(&room.views[1])[1..], ["x", "xy"]);
        // Only the x typed there goes: not the line above, nor what's been typed after it since.
        assert!(room.views[1].undo());
        assert_eq!(room.views[1].undo_stays(), Stays::Nothing);
        room.sync();
        assert_eq!(notes(&room.views[0])[1..], ["x", "y"]);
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

    #[test]
    fn undo_in_every_story_never_changes_another_paragraph_that_says_the_same() {
        for n in 0..5 {
            for gone in [false, true] {
                let (mut room, story) = room_in(n, &[]);
                // Two more lines, each made by the other copy, that say the same.
                for i in [0, 1] {
                    at_last(&mut room.views[i], 0);
                    room.views[i].enter();
                    room.views[i].insert_text("same");
                    room.sync();
                }
                at_last(&mut room.views[1], 0);
                room.views[1].insert_text(" mine");
                room.sync();
                // The first says what the second did, and the second is gone, or says something else.
                caret(&mut room.views[0], 1, 4);
                room.views[0].insert_text(" mine");
                let (from, to) = (if gone { Pos::new(Path::top(1), 9) } else { Pos::new(Path::top(2), 0) }, Pos::new(Path::top(2), 9));
                room.views[0].set_selection(Selection { anchor: from, focus: to });
                if gone {
                    room.views[0].delete_forward(false);
                } else {
                    room.views[0].insert_text("theirs");
                }
                room.sync();
                let before = texts_in(&room.views[0], story);
                assert_eq!(before[1..], if gone { vec!["same mine"] } else { vec!["same mine", "theirs"] }, "{n}");
                room.views[1].undo();
                assert_ne!(room.views[1].undo_stays(), Stays::Nothing, "{n} {gone}");
                room.sync();
                for v in &room.views {
                    assert_eq!(texts_in(v, story), before, "{n} {gone}");
                }
            }
        }
    }

    /// Ids sharing gives a header are for undo: a file nobody changed there is saved with it as it was.
    #[test]
    fn sharing_writes_no_story_nobody_changed() {
        let header = |bytes: &[u8]| office_core::opc::Package::read(bytes).unwrap().part("word/header1.xml").unwrap().to_vec();
        let mut host = office_engine::measure::FixedMeasurer::default();
        let mut v = WordView::open(&bytes(&["one"])).unwrap();
        v.layout(&mut host);
        assert!(v.edit_header_footer(0, StoryKind::Header));
        v.insert_text("Top");
        let saved = v.save().unwrap();
        // As a program that gives paragraphs no ids would write it.
        let xml = String::from_utf8(header(&saved)).unwrap();
        assert!(xml.contains("mc:Ignorable=\"w14\""), "{xml}");
        let id = format!(r#" w14:paraId="{}""#, block_id(&v.blocks(StoryId::Story(0))[0]).unwrap());
        assert!(xml.contains(&id), "{xml}");
        let mut pkg = office_core::opc::Package::read(&saved).unwrap();
        let kind = pkg.content_type("word/header1.xml").unwrap().to_string();
        pkg.put("word/header1.xml", xml.replace(&id, "").into_bytes(), &kind);
        let without = pkg.to_bytes().unwrap();
        let mut v = WordView::open(&without).unwrap();
        assert_eq!(block_id(&v.blocks(StoryId::Story(0))[0]), None);
        v.collab_start("a");
        assert!(block_id(&v.blocks(StoryId::Story(0))[0]).is_some());
        assert_eq!(header(&v.save().unwrap()), header(&without));
    }
}
