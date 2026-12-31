//! A presentation shared with other copies (see `office_engine::collab`).
//!
//! Steps go as what a change replaced — a slide, a slide's notes, or the whole list of slides —
//! by fingerprint, and what replaced it. A slide changed while another copy added or moved
//! slides is found by looking for the nearest slide with the fingerprint.
//!
//! When another copy changed the same slide first, the two changes merge ([`merge_slide`]):
//! frames by id, so two people editing different shapes both keep their changes, and text
//! typed in one shape by both merges by paragraph, and a table by cell. Two copies changing the list of slides at
//! once merge the same way, slides by part. What can't merge is dropped, and the copy that
//! made it can put it back ([`SlidesView::collab_restore`]).
//!
//! Some changes touch the layer's own tables, outside the undo steps: duplicating a slide also
//! copies its speaker notes, which live by slide part name. They're sent along with the change
//! (`extra`), and doing it again is a no-op where it's been done.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use office_core::drawing::shape::SP_PR;
use office_core::drawing::{ShapeProps, Xfrm};
use office_core::model::{Block, Cell, Document, Frame, FrameContent, Origin, Paragraph, Row, Slide};
use office_core::units::Emu;
use office_core::xml::{ns, Element, Node};
use office_engine::collab::{self, fingerprint, send_content, take_content, Back, Lost, Replica, Shared, Stays};
use office_engine::merge;
use office_engine::trail::Trail;
use serde_json::{json, Value};

use super::comments;
use super::footers::kind_of;
use super::painter::{shape_markup, SHAPE};
use super::{SStep, Sel, SlidesView, DESIGNS};

/// What a slide is once a change to it is taken back: as it was, but for its part if it got one, as others may have
/// linked to it since.
pub(super) fn taken_back(before: &Slide, after: &Slide) -> Slide {
    Slide { part: before.part.clone().or_else(|| after.part.clone()), ..before.clone() }
}

impl SStep {
    /// The step that takes the change back.
    pub(crate) fn inverse(&self) -> SStep {
        match self {
            SStep::Slide { index, before, after } => {
                SStep::Slide { index: *index, before: Arc::clone(after), after: Arc::new(taken_back(before, after)) }
            }
            SStep::InsertSlides { at, slides } => {
                SStep::RemoveSlides { removed: slides.iter().enumerate().map(|(k, s)| (at + k, s.clone())).collect(), fallback: None }
            }
            SStep::RemoveSlides { removed, fallback } => {
                // Only contiguous removals without a fallback invert into InsertSlides; otherwise
                // keep the exact structure in apply(undo = true).
                let _ = (removed, fallback);
                SStep::Deck { before: Vec::new(), after: Vec::new() }
            }
            SStep::MoveSlide { from, to } => SStep::MoveSlide { from: *to, to: *from },
            SStep::SetHidden { changes } => SStep::SetHidden { changes: changes.iter().map(|&(i, b, a)| (i, a, b)).collect() },
            SStep::Deck { before, after } => SStep::Deck { before: after.clone(), after: before.clone() },
            SStep::Notes { index, before, after, part, .. } => {
                SStep::Notes { index: *index, before: after.clone(), after: before.clone(), part: part.clone(), named: false }
            }
            SStep::Design { before, after } => SStep::Design { before: after.clone(), after: before.clone() },
            SStep::Resize { change, before, after, .. } => {
                SStep::Resize { change: change.back(), before: after.clone(), after: before.clone(), exact: true }
            }
            SStep::Place { layout, kind, parts, back } => SStep::Place {
                layout: layout.clone(),
                kind: kind.clone(),
                parts: Arc::new(parts.iter().map(|(part, was, now)| (part.clone(), now.clone(), was.clone())).collect()),
                back: !back,
            },
            SStep::Sections { before, after, slides } => SStep::Sections {
                before: after.clone(),
                after: before.clone(),
                slides: slides.iter().map(|(i, part, was, now)| (*i, part.clone(), now.clone(), was.clone())).collect(),
            },
            SStep::Template { before, after } => SStep::Template { before: after.clone(), after: before.clone() },
            SStep::Layout { before, after } => SStep::Layout { before: after.clone(), after: before.clone() },
            SStep::Master { before, after } => SStep::Master { before: after.clone(), after: before.clone() },
            SStep::Theme { part, key, before, after } => {
                SStep::Theme { part: part.clone(), key: key.clone(), before: after.clone(), after: before.clone() }
            }
            SStep::Setting { name, before, after } => SStep::Setting { name: name.clone(), before: after.clone(), after: before.clone() },
        }
    }
}

impl SlidesView {
    /// Starts sharing: from now on changes are kept to send, and undo goes through the checks.
    pub fn collab_start(&mut self, client: &str) {
        self.replica = Some(Replica::new(client, &self.doc));
        self.journal = None;
        self.history = Default::default();
        self.trail = Some(Default::default());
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
        collab::out(self)
    }

    /// Makes another run's `collab_unsent` this copy's own changes. Returns how many of them it took.
    pub fn collab_put_back(&mut self, changes: &Value, count: u64) -> usize {
        let taken = collab::put_back(self, changes, count);
        self.others_changed |= taken > 0;
        self.sync_caret();
        taken
    }

    /// Takes the changes of a history that isn't followed any more as this copy's own (`collab::adopt`).
    pub fn collab_adopt(&mut self, ops: &[Value], unsent: &Value, count: u64) -> usize {
        let taken = collab::adopt(self, ops, unsent, count);
        self.others_changed |= taken > 0 || !ops.is_empty();
        self.sync_caret();
        taken
    }

    pub fn collab_receive(&mut self, op: &Value) -> bool {
        self.collab_receive_all(std::slice::from_ref(op))
    }

    pub fn collab_receive_all(&mut self, ops: &[Value]) -> bool {
        let changed = collab::receive(self, ops);
        if self.replica.as_mut().is_some_and(|r| r.take_changed_by_others()) {
            self.others_changed = true;
        }
        if changed {
            if let Some(j) = &mut self.journal {
                j.invalidate();
            }
            self.goal_x = None;
            self.sync_caret();
        }
        changed
    }

    pub fn collab_pending(&self) -> bool {
        self.replica.as_ref().is_some_and(|r| r.has_pending())
    }

    /// Changes made here that another copy's change to the same thing beat, oldest first:
    /// `[{ id, what, slide, restore }]`. `what` is `slide`, `notes`, `size` or `slides` (the
    /// list of them), `slide` the number of the slide it was on, and `restore` whether
    /// [`SlidesView::collab_restore`] can put it back.
    pub fn collab_lost(&self) -> Value {
        let Some(r) = &self.replica else { return json!([]) };
        let lost = r.lost().map(|l| {
            let since = r.applied_since(l);
            let at = |index: usize| since.as_deref().and_then(|s| moved(index, s)).filter(|&i| i < self.slides().len());
            let (what, slide) = match l.steps.iter().find(|s| !matches!(s, SStep::Place { .. })) {
                Some(SStep::Slide { index, before, .. }) => ("slide", self.lost_slide(before, *index, &at)),
                Some(SStep::Notes { index, part, named, .. }) => ("notes", self.notes_slide(part, *named, *index, &at)),
                Some(SStep::Resize { .. }) => ("size", None),
                Some(SStep::Template { .. } | SStep::Layout { .. } | SStep::Master { .. } | SStep::Theme { .. }) => ("layout", None),
                _ => ("slides", None),
            };
            json!({ "id": l.id, "what": what, "slide": slide.map(|i| i + 1), "restore": self.put_back(l).is_some() })
        });
        Value::Array(lost.collect())
    }

    /// Puts a lost change back over what's there now, as a new change of this copy's (which
    /// undo takes back): what it changed wins over what others changed. Returns whether the
    /// document changed.
    pub fn collab_restore(&mut self, id: u64) -> bool {
        let Some(lost) = self.replica.as_mut().and_then(|r| r.take_lost(id)) else { return false };
        let Some(mut steps) = self.put_back(&lost) else { return false };
        let sel = self.sel.clone();
        for step in &lost.steps {
            if let SStep::Place { layout, kind, .. } = step {
                self.place_footer(layout, kind);
            }
        }
        for step in &mut steps {
            self.apply(step, false);
            if let SStep::Notes { index, part, .. } = step {
                *part = self.slides().get(*index).and_then(|s| s.part.clone());
            }
        }
        self.slides_meta_ver += 1;
        self.record(steps, sel, None);
        // Its boxes go back as they were.
        self.to_fit.clear();
        self.clamp_sel();
        true
    }

    /// Forgets a lost change, without putting it back.
    pub fn collab_dismiss(&mut self, id: u64) {
        if let Some(r) = &mut self.replica {
            r.take_lost(id);
        }
    }

    /// The steps that would put a lost change back where things are now, or `None` when what it
    /// changed is gone. Each step's merge comes out the same as the document is now, so they
    /// are worked out against it one by one.
    fn put_back(&self, lost: &Lost<SStep>) -> Option<Vec<SStep>> {
        if lost.undo {
            return None;
        }
        // Where its slides are now: slides added, removed or moved since move them.
        let since = self.replica.as_ref()?.applied_since(lost);
        let at = |index: usize| since.as_deref().and_then(|s| moved(index, s)).filter(|&i| i < self.slides().len());
        // One step per thing: changes to a slide, its notes or the list of slides followed by
        // more to the same are one change.
        let mut steps: Vec<SStep> = Vec::new();
        for step in &lost.steps {
            match (steps.last_mut(), step) {
                (Some(SStep::Slide { after: last, .. }), SStep::Slide { before, after, .. }) if merge::same(&**last, &**before) => {
                    *last = after.clone();
                }
                (Some(SStep::Notes { index: i, after: last, .. }), SStep::Notes { index, after, .. }) if i == index => {
                    *last = after.clone();
                }
                (Some(SStep::Deck { after: last, .. }), SStep::Deck { before, after }) if merge::same(last, before) => {
                    *last = after.clone();
                }
                (Some(SStep::Template { after: last, .. }), SStep::Template { before, after }) if merge::same(&**last, &**before) => {
                    *last = after.clone();
                }
                _ => steps.push(step.clone()),
            }
        }
        let mut out = Vec::new();
        for step in &steps {
            out.push(match step {
                SStep::Resize { change, .. } => self.resize_to(change.to, change.fill)?,
                // Added again first, if it has to be.
                SStep::Place { .. } => continue,
                SStep::Slide { index, before, after } => {
                    let at = self.lost_slide(before, *index, &at)?;
                    let live = self.slides()[at].clone();
                    let merged = merge_slide(before, &live, after, true)?;
                    SStep::Slide { index: at, before: Arc::new(live), after: Arc::new(merged) }
                }
                SStep::Notes { index, after, part, named, .. } => {
                    let index = self.notes_slide(part, *named, *index, &at)?;
                    let live = crate::notes(&self.doc, index);
                    let slide_part = self.slides()[index].part.clone();
                    let named = slide_part.is_none();
                    SStep::Notes { index, before: live, after: after.clone(), part: slide_part, named }
                }
                SStep::Deck { before, after } => {
                    let live = self.slides().to_vec();
                    let merged = merge_deck(before, &live, after, true)?;
                    SStep::Deck { before: live, after: merged }
                }
                SStep::Template { before, after } => {
                    let live = self.slide(DESIGNS + self.design_index(before.part.as_deref()?)?)?.clone();
                    let merged = merge_slide(before, &live, after, true)?;
                    SStep::Template { before: Arc::new(live), after: Arc::new(merged) }
                }
                // Moving or deleting it as it is now.
                SStep::Layout { before: Some(l), after } => {
                    let now = self.layout_part(DESIGNS + self.design_index(&l.part)?)?;
                    if after.is_none() && !self.can_delete(&now) {
                        return None;
                    }
                    let after = after.as_ref().map(|to| Box::new(super::designs::LayoutPart { at: to.at, ..now.clone() }));
                    SStep::Layout { before: Some(Box::new(now)), after }
                }
                _ => return None,
            });
        }
        // Each step is worked out against the document as it is now, so steps that touch the
        // same slide can't all be.
        let mut slides = HashSet::new();
        let apart = out.iter().all(|s| matches!(s, SStep::Slide { index, .. } if slides.insert(*index)));
        (out.len() == 1 || apart).then_some(out)
    }

    pub fn recovery_start(&mut self) {
        if self.replica.is_some() {
            self.journal = None;
            return;
        }
        self.journal = Some(collab::Journal::new(&self.doc));
        let added = |m: &office_core::model::Media| matches!(m.data, office_core::model::MediaData::Bytes(_)).then(|| m.id.clone());
        self.snapshot_media = self.doc.media.iter().filter_map(added).collect();
        let big =
            |m: &&office_core::model::Media| matches!(&m.data, office_core::model::MediaData::Bytes(b) if b.len() > collab::MOST_LOGGED);
        let mut lacks: Vec<String> = self.doc.media.iter().filter(big).map(|m| m.id.clone()).collect();
        if !lacks.is_empty() {
            let mut named = Vec::new();
            self.all_slides().flat_map(|(_, s)| &s.frames).for_each(|f| named.extend(super::clips::media_in(f)));
            lacks.retain(|id| !named.contains(id));
        }
        self.snapshot_lacks = lacks;
    }

    /// Whether a layout has a chart that was edited, or that's in a part named by its bytes.
    fn edits_a_chart(&self, layout: &Slide) -> bool {
        fn any(frames: &[Frame], is: &dyn Fn(&Frame) -> bool) -> bool {
            frames.iter().any(|f| is(f) || matches!(&f.content, FrameContent::Group { frames } if any(frames, is)))
        }
        any(&layout.frames, &|f| {
            let FrameContent::Raw { xml, chart_part, edits } = &f.content else { return false };
            let pkg = self.doc.package.as_ref();
            let part = pkg.and_then(|p| office_core::formats::pptx::chart_source(p, layout.part.as_deref(), xml, chart_part.as_deref()));
            !edits.is_empty() || part.is_some_and(|p| office_core::formats::common::named_by_bytes(&p))
        })
    }

    /// Whether `slide` shows a picture added since the file was opened that the snapshot has: it's by another
    /// name there, so the slide isn't quite the same.
    fn renamed_in_snapshot(&self, slide: &Slide) -> bool {
        if self.snapshot_media.is_empty() {
            return false;
        }
        let mut named = Vec::new();
        slide.frames.iter().for_each(|f| super::commands::named_media(f, &mut named));
        named.extend(super::background::picture(slide));
        if crate::timing::has(slide) {
            named.extend(crate::timing::sounds_named(slide));
        }
        named.iter().any(|id| self.snapshot_media.contains(id))
    }

    pub fn recovery_take(&mut self) -> collab::JournalTake {
        // Layouts and masters are kept whole, with the pictures they name.
        let (mut named, mut lacks) = (Vec::new(), false);
        for step in self.journal.iter().flat_map(|j| j.steps()) {
            let after = match step {
                SStep::Template { after, .. } => after,
                SStep::Slide { before, after, .. } if self.renamed_in_snapshot(before) || self.renamed_in_snapshot(after) => after,
                _ => continue,
            };
            // A chart as it was before its edits can be gone from the snapshot, which keeps the one shown.
            lacks |= matches!(step, SStep::Template { .. }) && self.edits_a_chart(after);
            after.frames.iter().for_each(|f| super::commands::named_media(f, &mut named));
            named.extend(super::background::picture(after));
            if crate::timing::has(after) {
                named.extend(crate::timing::sounds_named(after));
            }
        }
        lacks |= named.iter().any(|id| self.snapshot_lacks.contains(id));
        named.retain(|id| self.doc.media(id).is_some_and(|m| matches!(m.data, office_core::model::MediaData::Bytes(_))));
        if let Some(j) = &mut self.journal {
            named.iter().for_each(|id| j.resend(id));
            if lacks {
                j.invalidate();
            }
        }
        self.taking_recovery = true;
        let taken = collab::journal_take(self);
        self.taking_recovery = false;
        taken
    }

    pub fn recovery_apply(&mut self, op: &Value) -> bool {
        if !collab::journal_apply(self, op) {
            return false;
        }
        self.others_changed = true;
        self.goal_x = None;
        self.clamp_sel();
        self.sync_caret();
        true
    }

    /// Notes steps made here for sending, when shared, and for local crash recovery.
    pub(crate) fn shared_made(&mut self, steps: &[SStep]) {
        if let Some(r) = &mut self.replica {
            r.made(steps.iter().cloned());
        }
        collab::made_alone(self, steps);
        if let Some(j) = &mut self.journal {
            j.made(steps.iter().cloned());
        }
    }

    pub(crate) fn journal_made(&mut self, steps: impl IntoIterator<Item = SStep>) {
        if let Some(j) = &mut self.journal {
            j.made(steps);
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

    /// Sends the speaker notes copied slides take with them, when shared or journaling (see `take_extra`).
    pub(crate) fn share_copied_notes(&mut self, parts: &[Option<String>]) {
        if self.replica.is_none() && self.journal.is_none() {
            return;
        }
        for part in parts.iter().flatten() {
            let paras = crate::notes_for_part(&self.doc, part);
            if paras.is_empty() {
                continue;
            }
            self.shared_extra(json!({ "notes": part, "after": send_content(&Vec::<Paragraph>::new(), &paras) }));
        }
    }

    /// Adds a picture, under an id unique among the copies when shared.
    pub(crate) fn add_media(&mut self, content_type: &str, bytes: impl Into<std::sync::Arc<[u8]>>) -> String {
        collab::add_media(&mut self.doc, self.replica.as_ref(), content_type, bytes)
    }

    /// Undoes or redoes an entry's steps where the document is now, and returns them as applied:
    /// none when nothing of the entry is left to take back. What stays because someone else
    /// changed it since is noted (`undo_stays`).
    pub(crate) fn shared_replay(&mut self, steps: Vec<SStep>, whole: bool) -> Vec<SStep> {
        let collab::Replayed { done, stays } = collab::replay(self, &steps, whole);
        if stays {
            self.undo_stays = self.undo_stays.max(if done.is_empty() { Stays::All } else { Stays::Some });
        }
        self.shared_made(&done);
        done
    }

    /// A seed for naming new slide parts, when shared: this copy's name, so another copy's part
    /// names can't collide with it (see `crate::free_part_in`), and a number that only goes up, so
    /// a slide never gets the name of one that's gone, which someone may still be changing.
    pub(crate) fn new_part_seed(&self) -> Option<String> {
        self.replica.as_ref().map(|r| format!("new-{}-{}", r.tag(), self.next_revision))
    }

    /// The part a new slide gets while shared, so that every copy knows it as the same slide.
    /// Otherwise saving names it.
    pub(crate) fn new_part(&self) -> Option<String> {
        self.new_part_seed().map(|seed| crate::free_part_in(&self.doc, &[], Some(&seed)))
    }

    /// While shared, what picks this copy's range of ids for new frames (see
    /// [`super::new_frame_id`]).
    pub(crate) fn frame_seed(&self) -> Option<u32> {
        let r = self.replica.as_ref()?;
        let mut h = office_engine::Fnv::default();
        h.write_bytes(r.client().as_bytes());
        Some(h.0 as u32)
    }

    /// A seed for naming a partless slide's part, when shared: the slide itself, which is the
    /// same on every copy the change lands on, so every copy picks the same name.
    pub(crate) fn notes_part_seed(&self, index: usize) -> Option<String> {
        self.replica.as_ref()?;
        self.slides().get(index).map(fingerprint)
    }

    /// The slide a step points at: `index`, or the nearest slide holding its `before`
    /// fingerprint when slides were added or moved since.
    fn slide_at(&self, index: usize, before: &str) -> Option<usize> {
        let n = self.slides().len();
        (0..n)
            .flat_map(|d| [index.saturating_add(d), index.wrapping_sub(d)])
            .find(|&i| self.slides().get(i).is_some_and(|s| fingerprint(s) == before))
    }

    /// The slide whose notes a step points at, located like `slide_at` but by their fingerprint.
    fn notes_at(&self, index: usize, before: &str) -> Option<usize> {
        let n = self.slides().len();
        (0..n)
            .flat_map(|d| [index.saturating_add(d), index.wrapping_sub(d)])
            .find(|&i| self.slides().get(i).is_some() && fingerprint(&crate::notes(&self.doc, i)) == before)
    }

    /// Where a lost notes change's slide is now: by its part when it had one (`None` if that's
    /// gone), or else where its index moved to.
    fn notes_slide(&self, part: &Option<String>, named: bool, index: usize, at: &dyn Fn(usize) -> Option<usize>) -> Option<usize> {
        match (!named).then_some(part.as_ref()).flatten() {
            Some(p) => self.slides().iter().position(|s| s.part.as_ref() == Some(p)),
            None => at(index),
        }
    }

    /// Where a lost change's slide is now: by its part, or else where its index moved to.
    fn lost_slide(&self, before: &Slide, index: usize, at: &dyn Fn(usize) -> Option<usize>) -> Option<usize> {
        match before.part {
            Some(_) => self.slide_of(before, 0),
            None => self.slide_of(before, at(index)?),
        }
    }

    /// Where the slide `base` is now, after other changes to it: the slide from the same part,
    /// or the one at `index` when it has none.
    fn slide_of(&self, base: &Slide, index: usize) -> Option<usize> {
        match &base.part {
            Some(part) => self.slides().iter().position(|s| s.part.as_ref() == Some(part)),
            None => (index < self.slides().len()).then_some(index),
        }
    }

    fn take_slide(&mut self, step: &Value, since: Option<&[(bool, &SStep)]>) -> Option<SStep> {
        let index = step["index"].as_u64()? as usize;
        if let Some(whole) = step.get("whole") {
            let after = take_content(&(), whole)?;
            return (index < self.slides().len()).then(|| self.put_slide(index, after));
        }
        let before = step["before"].as_str()?;
        // The slide was another size when this was made, so it's resized as the slide has been.
        let resized = super::resize::resized(since);
        let resize = |slide: Slide| resized.iter().fold(slide, |s, change| change.slide(&s));
        // A footer this copy added and took away again, where someone else added one first: theirs stays.
        let leave = |base: &Slide, mut slide: Slide| {
            let steps = || since.into_iter().flatten();
            for (_, theirs) in steps().filter(|(own, _)| !own) {
                let here = matches!(theirs, SStep::Slide { after, .. } if after.part == base.part);
                let over = steps().filter(|(own, _)| here && *own).map(|(_, s)| s.footers_over(theirs)).find(|over| !over.is_empty());
                for f in over.into_iter().flatten() {
                    if kind_of(&f).is_some_and(|k| has_footer(base, k) && !has_footer(&slide, k)) {
                        slide.frames.push(f);
                    }
                }
            }
            slide
        };
        // Found where it was, unless another copy changed only its markup first (which the
        // fingerprint leaves out): then it merges below like any other change.
        let marked = |at: usize| {
            let live = &self.slides()[at];
            since.into_iter().flatten().any(|(own, s)| {
                let slides: &[Slide] = match (own, s) {
                    (false, SStep::Slide { before: b, .. }) => std::slice::from_ref(&**b),
                    (false, SStep::Deck { before: b, .. }) => b,
                    (false, SStep::Resize { before: b, .. }) => &b.slides,
                    (true, SStep::Slide { after: a, .. }) => std::slice::from_ref(&**a),
                    (true, SStep::Deck { after: a, .. }) => a,
                    (true, SStep::Resize { after: a, .. }) => &a.slides,
                    _ => &[],
                };
                slides.iter().any(|s| s.part == live.part && fingerprint(s) == before && !merge::same(s, live))
            })
        };
        let (at, after) = match self.slide_at(index, before).filter(|&at| !marked(at)) {
            Some(at) => {
                let live = &self.slides()[at];
                (at, resize(leave(live, take_content(live, &step["after"])?)))
            }
            // Someone changed it first: what it was is among the steps this one's moved past.
            None => {
                let since = since?;
                let base = since
                    .iter()
                    .rev()
                    .find_map(|(own, s)| match s {
                        // This copy's own earlier step: what the slide was after it.
                        SStep::Slide { after: a, .. } if *own => Some(&**a).filter(|x| fingerprint(*x) == before).cloned(),
                        SStep::Deck { after: a, .. } if *own => a.iter().find(|x| fingerprint(*x) == before).cloned(),
                        SStep::Resize { after: a, .. } if *own => a.slides.iter().find(|x| fingerprint(*x) == before).cloned(),
                        _ => None,
                    })
                    .or_else(|| {
                        since.iter().find_map(|(own, s)| match s {
                            // Another copy's step: what the slide was before it.
                            SStep::Slide { before: b, .. } if !own => Some(&**b).filter(|x| fingerprint(*x) == before).cloned(),
                            SStep::Deck { before: b, .. } if !own => b.iter().find(|x| fingerprint(*x) == before).cloned(),
                            SStep::Resize { before: b, .. } if !own => b.slides.iter().find(|x| fingerprint(*x) == before).cloned(),
                            _ => None,
                        })
                    })?;
                // A slide without a part is found by index, moved past others' changes to the
                // list when this copy has none of its own in the way.
                let index = match since.iter().any(|(own, s)| *own && matches!(s, SStep::Deck { .. })) {
                    false => moved(index, &since.iter().filter(|(own, _)| !own).map(|(_, s)| *s).collect::<Vec<_>>())?,
                    true => index,
                };
                let at = self.slide_of(&base, index)?;
                let theirs: Slide = resize(leave(&base, take_content(&base, &step["after"])?));
                let base = resize(base);
                (at, merge_slide(&base, &self.slides()[at], &theirs, false)?)
            }
        };
        Some(self.put_slide(at, after))
    }

    /// Makes slide `at` be `after`, as a step.
    fn put_slide(&mut self, at: usize, mut after: Slide) -> SStep {
        let live = self.slides()[at].clone();
        // Which section it's in is a change of its own ([`SStep::Sections`]).
        after.section.clone_from(&live.section);
        self.on_layout(&mut after, live.layout.as_deref());
        if super::commands::slide_meta_changed(&live, &after) {
            self.slides_meta_ver += 1;
        }
        self.slides_mut()[at] = after.clone();
        self.touch(at);
        SStep::Slide { index: at, before: Arc::new(live), after: Arc::new(after) }
    }

    /// Undoes or redoes with `step`, whose notes or list of slides someone changed since:
    /// the two changes merge, as two at once do.
    fn merge_back(&mut self, step: &SStep) -> Back<SStep> {
        match step {
            SStep::Deck { before, after } => {
                let live = self.slides();
                let merged = merge_deck(before, live, after, false).map(|mut merged| {
                    merged.iter_mut().for_each(|s| self.on_layout(s, None));
                    merged
                });
                match merged {
                    // Someone else took out the slides it would.
                    Some(merged) if merge::same(&merged[..], live) && before.iter().any(|b| !after.iter().any(|a| a.part == b.part)) => {
                        Back::Stays
                    }
                    Some(merged) if merge::same(&merged[..], live) => Back::Gone,
                    Some(merged) => {
                        let before = std::mem::replace(self.slides_mut(), merged.clone());
                        self.touch_all();
                        Back::Done(SStep::Deck { before, after: merged })
                    }
                    None => Back::Stays,
                }
            }
            SStep::Notes { before, after, part: Some(part), .. } => {
                let Some(at) = self.slides().iter().position(|s| s.part.as_ref() == Some(part)) else { return Back::Stays };
                let live = crate::notes(&self.doc, at);
                // No notes at all are an empty paragraph, as they're typed.
                let full = |p: &[Paragraph]| if p.is_empty() { vec![Paragraph::default()] } else { p.to_vec() };
                let (b, o, t) = (full(before), full(&live), full(after));
                let same_count = b.len() == o.len() && b.len() == t.len();
                let merge = || b.iter().zip(&o).zip(&t).map(|((b, o), t)| merge::paragraph(b, o, t)).collect::<Option<Vec<_>>>();
                match same_count.then(merge).flatten() {
                    Some(merged) if merge::same(&merged, &live) => Back::Gone,
                    Some(merged) => {
                        crate::set_notes_in(&mut self.doc, at, merged.clone(), None);
                        self.last_slide_arc = None;
                        self.touch(at);
                        self.slides_meta_ver += 1;
                        Back::Done(SStep::Notes { index: at, before: live, after: merged, part: Some(part.clone()), named: false })
                    }
                    None => Back::Stays,
                }
            }
            _ => Back::Stays,
        }
    }

    fn take_deck(&mut self, step: &Value, since: Option<&[(bool, &SStep)]>) -> Option<SStep> {
        let fp = step["before"].as_str()?;
        let before = self.slides().to_vec();
        let resized = super::resize::resized(since);
        let resize = |slides: Vec<Slide>| -> Vec<Slide> {
            slides.into_iter().map(|slide| resized.iter().fold(slide, |s, change| change.slide(&s))).collect()
        };
        // What the slides were before other copies' steps: this copy's own last deck step, or
        // else all of the others' steps taken back, last first.
        let own_base = since.and_then(|s| {
            s.iter().rev().find_map(|(own, step)| match step {
                SStep::Deck { after: a, .. } if *own && fingerprint(a) == fp => Some(a.clone()),
                SStep::Resize { after: a, .. } if *own && fingerprint(&a.slides) == fp => Some(a.slides.clone()),
                _ => None,
            })
        });
        let rebuilt = since.filter(|s| !s.iter().any(|(own, _)| *own)).map(|since| {
            let mut base = before.clone();
            for (_, s) in since.iter().rev() {
                match s {
                    SStep::Deck { before: b, .. } => base = b.clone(),
                    SStep::Resize { before: b, .. } => base = b.slides.clone(),
                    SStep::Slide { index, before: b, .. } if *index < base.len() => base[*index] = (**b).clone(),
                    _ => {}
                }
            }
            base
        });
        // Another copy changed only the slides' markup first (which the fingerprint leaves out):
        // merged like any other change.
        let marked = own_base.clone().or(rebuilt).filter(|base| fingerprint(base) == fp && !merge::same(base, &before));
        let after: Vec<Slide> = if let Some(base) = marked {
            let theirs = resize(take_content(&base, &step["after"])?);
            merge_deck(&resize(base), &before, &theirs, false)?
        } else if fingerprint(&before) == fp {
            resize(take_content(&before, &step["after"])?)
        } else {
            // Someone changed the slides first: merged by part, if what they were is known. That's
            // a list of slides a step moved past had before or after it (this copy's own earlier
            // change, say), or the slides now with the others' steps taken back, last first,
            // until they match.
            let since = since?;
            let exact = own_base.or_else(|| {
                since.iter().find_map(|(own, s)| match s {
                    SStep::Deck { before: b, .. } if !own && fingerprint(b) == fp => Some(b.clone()),
                    SStep::Resize { before: b, .. } if !own && fingerprint(&b.slides) == fp => Some(b.slides.clone()),
                    _ => None,
                })
            });
            let exact = exact.or_else(|| before_resizing(since).filter(|b| fingerprint(b) == fp));
            let mut base = exact.clone().unwrap_or_else(|| before.clone());
            let mut found = exact.is_some();
            for (own, s) in since.iter().rev().filter(|_| !found) {
                if *own {
                    continue;
                }
                match s {
                    SStep::Deck { before: b, .. } => base = b.clone(),
                    SStep::Resize { before: b, .. } => base = b.slides.clone(),
                    SStep::Slide { index, before: b, .. } if *index < base.len() => base[*index] = (**b).clone(),
                    _ => {}
                }
                if fingerprint(&base) == fp {
                    found = true;
                    break;
                }
            }
            found.then_some(())?;
            let theirs = resize(take_content(&base, &step["after"])?);
            merge_deck(&resize(base), &before, &theirs, false)?
        };
        if after.is_empty() {
            return None;
        }
        let mut after = after;
        super::sections::keep_sections(&before, &mut after, &step["sections"]);
        after.iter_mut().for_each(|s| self.on_layout(s, None));
        *self.slides_mut() = after.clone();
        self.touch_all();
        Some(SStep::Deck { before, after })
    }

    fn take_notes(&mut self, step: &Value, since: Option<&[(bool, &SStep)]>) -> Option<SStep> {
        let index = step["index"].as_u64()? as usize;
        let before = step["before"].as_str()?;
        let at = match (step["part"].as_str(), since) {
            // The slide it was on, by its part when it had one (the step goes if that slide has):
            // empty notes all look alike, so looking for them by fingerprint could find another
            // slide's.
            (Some(part), _) => self
                .slides()
                .iter()
                .position(|s| s.part.as_deref() == Some(part))
                .filter(|&at| fingerprint(&crate::notes(&self.doc, at)) == before)?,
            // A slide without a part: moved past the slides others added or moved, and checked
            // only there.
            (None, Some(since)) => {
                let others: Vec<&SStep> = since.iter().filter(|(own, _)| !own).map(|(_, s)| *s).collect();
                let at = moved(index, &others).filter(|&i| i < self.slides().len())?;
                (fingerprint(&crate::notes(&self.doc, at)) == before).then_some(at)?
            }
            (None, None) => self.notes_at(index, before)?,
        };
        let live = crate::notes(&self.doc, at);
        let after: Vec<Paragraph> = take_content(&live, &step["after"])?;
        let named = self.slides().get(at).is_some_and(|s| s.part.is_none());
        // The replica is out of the view while a change applies, so seed from the slide itself:
        // partless slides agree on every copy, so every copy names the part the same.
        let seed = self.slides().get(at).map(fingerprint);
        crate::set_notes_in(&mut self.doc, at, after.clone(), seed.as_deref());
        self.last_slide_arc = None;
        let part = self.slides().get(at).and_then(|s| s.part.clone());
        self.touch(at);
        self.slides_meta_ver += 1;
        Some(SStep::Notes { index: at, before: live, after, part, named })
    }
}

impl Shared for SlidesView {
    type Step = SStep;
    /// What's picked, and the part of the layout or master it's on.
    type Mark = (Sel, Option<String>);

    fn replica(&mut self) -> &mut Option<Replica<SStep>> {
        &mut self.replica
    }

    fn journal(&mut self) -> &mut Option<collab::Journal<SStep>> {
        &mut self.journal
    }

    fn trail(&mut self) -> &mut Option<Trail<SStep>> {
        &mut self.trail
    }

    fn doc(&mut self) -> &mut Document {
        &mut self.doc
    }

    fn send_step(&self, step: &SStep) -> Value {
        match step {
            // Replayed one after another, a slide is where it was.
            SStep::Slide { index, before, after }
                if self.taking_recovery && (self.renamed_in_snapshot(before) || self.renamed_in_snapshot(after)) =>
            {
                json!({ "k": "slide", "index": index, "whole": send_content(&(), after) })
            }
            SStep::Slide { index, before, after } => json!({
                "k": "slide",
                "index": index,
                "before": fingerprint(&**before),
                "after": send_content(&**before, &**after),
            }),
            // A slide gets a part when it's saved, so a saved copy wouldn't find these by theirs. Shared,
            // each has one.
            SStep::Deck { before, .. } if before.iter().any(|s| s.part.is_none()) => Value::Null,
            SStep::Deck { before, .. } if self.taking_recovery && before.iter().any(|s| self.renamed_in_snapshot(s)) => Value::Null,
            SStep::Deck { before, after } => json!({
                "k": "deck",
                "before": fingerprint(before),
                "sections": super::sections::moved_between(before, after),
                "after": send_content(before, after),
            }),
            SStep::Notes { index, before, after, part, named } => json!({
                "k": "notes",
                "index": index,
                "part": (!named).then_some(part.as_deref()).flatten(),
                "before": fingerprint(before),
                "after": send_content(before, after),
            }),
            SStep::Resize { change, before, after, exact } => self.send_resize(change, before, after, *exact),
            SStep::Place { layout, kind, parts, back } => Self::send_place(layout, kind, parts, *back),
            SStep::Sections { before, after, slides } => Self::send_sections(before, after, slides),
            SStep::Template { before, after } => self.send_template(before, after),
            SStep::Layout { before, after } => Self::send_layout(before, after),
            SStep::Master { before, after } => Self::send_master(before, after),
            SStep::Theme { part, key, after, .. } => json!({ "k": "theme", "part": part, "key": key, "after": after }),
            SStep::Setting { name, before, after } => json!({ "k": "setting", "name": name, "before": before, "after": after }),
            SStep::Design { .. }
            | SStep::InsertSlides { .. }
            | SStep::RemoveSlides { .. }
            | SStep::MoveSlide { .. }
            | SStep::SetHidden { .. } => Value::Null,
        }
    }

    fn take_step(&mut self, step: &Value, since: Option<&[(bool, &SStep)]>) -> Option<SStep> {
        match step["k"].as_str()? {
            "slide" => self.take_slide(step, since),
            "deck" => self.take_deck(step, since),
            "notes" => self.take_notes(step, since),
            "resize" => self.take_resize(step, since),
            "place" => self.take_place(step),
            "sections" => self.take_sections(step),
            "template" => self.take_template(step, since),
            "layout" => self.take_layout(step, since),
            "master" => self.take_master(step, since),
            "theme" => self.take_theme(step),
            "setting" => self.take_setting(step),
            _ => None,
        }
    }

    fn undermines(&self, steps: &[SStep], others: &[&SStep]) -> bool {
        steps.iter().any(|s| {
            let SStep::Deck { before, after } = s else { return false };
            let gone =
                |part: &Option<String>| part.is_some() && before.iter().any(|b| b.part == *part) && !after.iter().any(|a| a.part == *part);
            others.iter().any(|o| matches!(o, SStep::Notes { part, .. } if gone(part)))
        })
    }

    fn inverse(&self, step: &SStep) -> SStep {
        step.inverse()
    }

    fn take_back(&mut self, step: &SStep, whole: bool) -> Back<SStep> {
        if let SStep::Slide { index, before, after } = step {
            let Some(at) = self.slide_of(before, *index) else { return Back::Stays };
            let live = &self.slides()[at];
            return match () {
                _ if merge::same(live, &**before) => Back::Done(self.put_slide(at, (**after).clone())),
                _ if whole => Back::Stays,
                _ => match merge_slide(before, live, after, false) {
                    Some(merged) if merge::same(&merged, live) => Back::Gone,
                    Some(merged) => Back::Done(self.put_slide(at, merged)),
                    None => Back::Stays,
                },
            };
        }
        match step {
            SStep::Resize { change, before, after, .. } => {
                return self.resize_back(*change, before, after, whole).map_or(Back::Stays, Back::Done);
            }
            // Someone may use it by now.
            SStep::Place { .. } => return Back::Gone,
            SStep::Sections { before, after, slides } => return self.sections_back(before, after, slides, whole),
            SStep::Template { before, after } => return self.template_back(before, after, whole),
            SStep::Layout { before, after } => return self.layout_back(before, after, whole),
            SStep::Master { before, after } => return self.master_back(before, after),
            SStep::Theme { part, key, before, after } => return self.theme_back(part, key, before, after),
            SStep::Setting { name, before, .. } if self.setting(name) != before.as_deref() => return Back::Stays,
            _ => {}
        }
        let SStep::Deck { before, after } = step else {
            let sent = self.send_step(step);
            return match self.take_step(&sent, None) {
                Some(done) => Back::Done(done),
                None if whole => Back::Stays,
                None => self.merge_back(step),
            };
        };
        // A slide someone put in another section since stays in it.
        let mut to = after.clone();
        super::sections::keep_moved(self.slides(), before, &mut to);
        let step = SStep::Deck { before: before.clone(), after: to };
        let sent = self.send_step(&step);
        // Moving a whole section puts the list in order in a step of its own.
        let fits = self.in_sections(self.slides()) && self.in_sections(after);
        let back = match self.take_step(&sent, None) {
            Some(done) => Back::Done(done),
            None if whole => Back::Stays,
            None => self.merge_back(&step),
        };
        match back {
            // The slides can't be in this order and in the sections others have given them.
            Back::Done(done) if fits && !self.in_sections(self.slides()) => {
                self.revert_step(&done);
                Back::Stays
            }
            back => back,
        }
    }

    fn apart(&self, a: &SStep, b: &SStep) -> bool {
        match (a, b) {
            (SStep::Slide { before: a, .. }, SStep::Slide { before: b, .. }) => a.part.is_some() && b.part.is_some() && a.part != b.part,
            (SStep::Notes { part: a, .. }, SStep::Notes { part: b, .. }) => a.is_some() && b.is_some() && a != b,
            (SStep::Slide { .. }, SStep::Notes { .. }) | (SStep::Notes { .. }, SStep::Slide { .. }) => true,
            _ => false,
        }
    }

    fn history_past(&mut self, others: &[SStep], _own: &[SStep], was: &[SStep]) {
        // Slides are found by their part, wherever they are.
        self.history.others_changed();
        for step in others {
            match step {
                SStep::Resize { change, before, after, exact } => {
                    let exact = exact.then_some((&**before, &**after));
                    self.history.each_step(&mut |s| s.resize(*change, exact));
                    self.resize_design_history(*change, exact);
                }
                // Their footers, added just before this copy's of the same kinds, are what undo leaves,
                // or redo when this copy's came back by undoing.
                SStep::Slide { .. } => {
                    for own in was {
                        let theirs = own.footers_over(step);
                        if theirs.is_empty() {
                            continue;
                        }
                        let back = own.inverse();
                        let redo = self.history.to_redo().rev().flat_map(|steps| steps.iter_mut()).find(|s| s.does(&back));
                        if let Some(SStep::Slide { after, .. }) = redo {
                            std::sync::Arc::make_mut(after).frames.extend(theirs);
                            continue;
                        }
                        let undo = self.history.to_undo().rev().flat_map(|steps| steps.iter_mut().rev()).find(|s| s.does(own));
                        if let Some(SStep::Slide { before, .. }) = undo {
                            std::sync::Arc::make_mut(before).frames.extend(theirs);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn revert_step(&mut self, step: &SStep) {
        self.apply(step, true);
    }

    fn mark(&self) -> Self::Mark {
        let part = self.shown().filter(|_| self.sel.active >= DESIGNS).and_then(|s| s.part.clone());
        (self.sel.clone(), part)
    }

    fn restore(&mut self, (mut sel, design): Self::Mark, through: &[SStep]) {
        for step in through {
            // Keep the selection on the same slide when slides were added or removed before it.
            if let SStep::Deck { before, after } = step {
                if let Some(was) = before.get(sel.active) {
                    sel.active =
                        after.iter().position(|s| if was.part.is_some() { s.part == was.part } else { s == was }).unwrap_or(sel.active);
                }
            }
        }
        // The same layout, wherever it is now. If it's gone, what took its place is shown.
        if sel.active >= DESIGNS {
            match design.and_then(|part| self.design_index(&part)).filter(|at| self.slide(DESIGNS + at).is_some()) {
                Some(at) => sel.active = DESIGNS + at,
                None => sel = self.sel.clone(),
            }
        }
        self.sel = sel;
        self.clamp_sel();
    }

    fn send_extra(&mut self) -> Value {
        if self.collab_extra.is_empty() {
            return Value::Null;
        }
        Value::Array(std::mem::take(&mut self.collab_extra))
    }

    fn take_extra(&mut self, extra: &Value) {
        for e in extra.as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
            if e["parts"].is_array() {
                self.take_parts(e);
            }
            if let Some(part) = e["notes"].as_str() {
                let paras: Option<Vec<Paragraph>> = take_content(&Vec::<Paragraph>::new(), &e["after"]);
                if let Some(paras) = paras {
                    crate::put_notes(&mut self.doc, part.to_string(), paras);
                    if let Some(i) = self.slides().iter().position(|s| s.part.as_deref() == Some(part)) {
                        self.touch(i);
                        self.slides_meta_ver += 1;
                    }
                }
            }
        }
    }
}

fn has_footer(slide: &Slide, kind: &str) -> bool {
    slide.frames.iter().any(|f| kind_of(f) == Some(kind))
}

impl SStep {
    /// The footers `theirs` added to a slide of the kinds this adds there too.
    fn footers_over(&self, theirs: &SStep) -> Vec<Frame> {
        let (SStep::Slide { before, after, .. }, SStep::Slide { before: b, after: a, .. }) = (self, theirs) else { return Vec::new() };
        if a.part.is_none() || a.part != after.part {
            return Vec::new();
        }
        let new = |f: &&Frame| kind_of(f).is_some_and(|k| !has_footer(b, k) && !has_footer(before, k) && has_footer(after, k));
        a.frames.iter().filter(new).cloned().collect()
    }

    /// Whether this makes the same change to the same slide as `other`.
    fn does(&self, other: &SStep) -> bool {
        let (SStep::Slide { before, after, .. }, SStep::Slide { before: b, after: a, .. }) = (self, other) else { return false };
        before.part == b.part && merge::same(before, b) && merge::same(after, a)
    }
}

/// The slides without what others did in `since`, when that has a new slide size among it. Taking that
/// back from the slides as they are now would round, so it goes on from before it.
fn before_resizing(since: &[(bool, &SStep)]) -> Option<Vec<Slide>> {
    let (at, deck) = since.iter().enumerate().find_map(|(i, (own, s))| match s {
        SStep::Resize { before, .. } if !own => Some((i, before)),
        _ => None,
    })?;
    let mut slides = deck.slides.clone();
    for (_, s) in since[..at].iter().rev().filter(|(own, _)| !own) {
        match s {
            SStep::Deck { before, .. } => slides = before.clone(),
            SStep::Slide { index, before, .. } => *slides.get_mut(*index)? = (**before).clone(),
            _ => {}
        }
    }
    for (_, s) in since.iter().filter(|(own, _)| *own) {
        match s {
            SStep::Deck { after, .. } => slides = after.clone(),
            SStep::Resize { after, .. } => slides = after.slides.clone(),
            SStep::Slide { after, .. } => *slides.iter_mut().find(|x| x.part == after.part)? = (**after).clone(),
            _ => {}
        }
    }
    Some(slides)
}

/// Where the slide at `index` is after `since`: lists of slides changed move it, to where the
/// same slide (by part) is after; `None` when it's gone.
fn moved(index: usize, since: &[&SStep]) -> Option<usize> {
    let mut i = index;
    for s in since {
        let SStep::Deck { before, after } = s else { continue };
        let was = before.get(i)?;
        i = after.iter().position(|s| if was.part.is_some() { s.part == was.part } else { s == was })?;
    }
    Some(i)
}

/// Merges two changes to one slide. Its own settings merge as a whole, its comments and animations one by
/// one, and its frames by id, each frame as a whole except the text in a shape, which merges paragraph by paragraph, and a
/// table, which merges cell by cell. Frames both copies added under the same id stay apart: theirs gets a new id.
pub(crate) fn merge_slide(base: &Slide, ours: &Slide, theirs: &Slide, prefer: bool) -> Option<Slide> {
    // Moved to another section, whatever else changed.
    let section = if theirs.section == base.section { &ours.section } else { &theirs.section };
    let bare = |s: &Slide| Slide { frames: Vec::new(), section: section.clone(), origin: comments::silent(s), ..s.clone() };
    let meta = merge::pick(&bare(base), &bare(ours), &bare(theirs), prefer)?;
    let mut theirs_frames = apart(base, ours, theirs);
    let mut ours_frames = ours.frames.clone();
    // A footer both added is one, and says what the second has it say.
    for f in ours_frames.iter_mut() {
        let Some(kind) = kind_of(f).filter(|k| !base.frames.iter().any(|b| kind_of(b) == Some(k))) else { continue };
        if let Some(t) = theirs_frames.iter_mut().find(|t| kind_of(t) == Some(kind)) {
            t.id = f.id;
            *f = t.clone();
        }
    }
    // Each shape one of them moved took the lines attached to it along, which is no change to those.
    let [ours_frames, theirs_frames] = [ours_frames, theirs_frames].map(|side| super::connect::before_following(&base.frames, side));
    let mut frames = merge::keyed(&base.frames, &ours_frames, &theirs_frames, |f| f.id, |b, o, t| merge_frame(b, o, t, prefer), prefer)?;
    if super::connect::any_attached(&frames) {
        super::connect::follow(&base.frames, &mut frames, [&|f| f.shape.xfrm.clone(), &|f| f.shape.xfrm.clone()]);
    }
    let has_timing = crate::timing::has(base) || crate::timing::has(ours) || crate::timing::has(theirs);
    let timing = if has_timing { crate::timing::merged(base, ours, theirs, &frames, prefer)? } else { None };
    let mut slide = Slide { frames, ..meta };
    if timing.is_some() {
        crate::timing::put(&mut slide, timing);
    }
    comments::merged(base, ours, theirs, &mut slide);
    Some(slide)
}

/// Theirs' frames, with a new id for each one added under an id ours also added a frame under.
fn apart(base: &Slide, ours: &Slide, theirs: &Slide) -> Vec<Frame> {
    let old: HashSet<u32> = base.frames.iter().map(|f| f.id).collect();
    let ours_new: HashMap<u32, &Frame> = ours.frames.iter().filter(|f| !old.contains(&f.id)).map(|f| (f.id, f)).collect();
    let mut next = [base, ours, theirs].iter().map(|s| super::free_id(&s.frames)).max().unwrap_or(2);
    let mut given = Vec::new();
    let mut frames: Vec<Frame> = theirs
        .frames
        .iter()
        .map(|f| {
            let mut f = f.clone();
            if !old.contains(&f.id) && ours_new.get(&f.id).is_some_and(|o| !merge::same(*o, &f)) {
                if f.name == format!("Shape {}", f.id) {
                    f.name = format!("Shape {next}");
                }
                given.push((f.id, next));
                f.id = next;
                next += 1;
            }
            f
        })
        .collect();
    // Only their own changes attach a line to one of their new shapes.
    if !given.is_empty() {
        frames.iter_mut().for_each(|f| super::connect::moved_ids(f, &given));
    }
    frames
}

/// Merges two changes to one frame: whole, a table by cell ([`table_of_both`]), or the text in a shape by
/// paragraph when that's all both changed and neither added or removed paragraphs.
fn merge_frame(base: &Frame, ours: &Frame, theirs: &Frame, prefer: bool) -> Option<Frame> {
    if let Some(f) = merge::pick(base, ours, theirs, false) {
        return Some(f);
    }
    if let Some(f) = table_of_both(base, ours, theirs, prefer) {
        return Some(f);
    }
    let paras = |f: &Frame| match &f.content {
        FrameContent::Shape { text: Some(t), .. } => Some(t.paragraphs.clone()),
        FrameContent::Shape { text: None, .. } | FrameContent::Picture { .. } => Some(Vec::new()),
        _ => None,
    };
    let bare = |f: &Frame| {
        let mut f = f.clone();
        if let FrameContent::Shape { text: Some(t), .. } = &mut f.content {
            t.paragraphs.clear();
        }
        f
    };
    let text = || {
        let (b, o, t) = (paras(base)?, paras(ours)?, paras(theirs)?);
        if b.len() != o.len() || b.len() != t.len() {
            return None;
        }
        let (mut b0, mut o0, mut t0) = (bare(base), bare(ours), bare(theirs));
        // Typing can resize a box (`autofit`), and that's no reason to lose it: both changes to its
        // place and size count.
        let held = (!same_holder(&b0, &o0), !same_holder(&b0, &t0));
        let typed = (b != o || held.0, b != t || held.1);
        if typed.0 || typed.1 {
            if let Some(x) = place_of_both(&b0, &o0, &t0, typed) {
                (o0.shape.xfrm, t0.shape.xfrm) = (Some(x.clone()), Some(x));
            }
        }
        // So does how the box holds its text, such as in columns.
        if held.0 != held.1 {
            let from = if held.0 { o0.clone() } else { t0.clone() };
            [&mut b0, &mut o0, &mut t0].into_iter().for_each(|f| set_holder(f, &from));
        }
        // So do changes to different parts of how it looks.
        if let Some(el) = markup_of_both(&b0, &o0, &t0) {
            let props = el.child(ns::P, "spPr").map(ShapeProps::parse).unwrap_or_default();
            for f in [&mut o0, &mut t0] {
                (f.shape, f.origin) = (props.clone(), Origin::new(el.clone()));
            }
        }
        let mut merged = merge::pick(&b0, &o0, &t0, false)?;
        let text: Vec<Paragraph> = b.iter().zip(&o).zip(&t).map(|((b, o), t)| merge::paragraph(b, o, t)).collect::<Option<_>>()?;
        if let FrameContent::Shape { text: Some(body), .. } = &mut merged.content {
            body.paragraphs = text;
        }
        Some(merged)
    };
    text().or_else(|| prefer.then(|| theirs.clone()))
}

/// A table with two changes to it, when neither added, removed, merged or split any of its cells: each cell, and
/// what each row and the table itself say besides, as the one who changed that has it.
fn table_of_both(base: &Frame, ours: &Frame, theirs: &Frame, prefer: bool) -> Option<Frame> {
    /// The frame without its table's rows, and those.
    fn parts(f: &Frame) -> Option<(Frame, Vec<Row>)> {
        let mut f = f.clone();
        let FrameContent::Table { table } = &mut f.content else { return None };
        let rows = std::mem::take(&mut table.rows);
        Some((f, rows))
    }
    fn grid(rows: &[Row]) -> Vec<Vec<(u32, u32, bool)>> {
        rows.iter().map(|r| r.cells.iter().map(|c| (c.row_span, c.col_span, c.covered)).collect()).collect()
    }
    let ((b, b_rows), (o, o_rows), (t, t_rows)) = (parts(base)?, parts(ours)?, parts(theirs)?);
    if grid(&o_rows) != grid(&b_rows) || grid(&t_rows) != grid(&b_rows) {
        return None;
    }
    let bare = |r: &Row| Row { cells: Vec::new(), ..r.clone() };
    let row = |((b, o), t): ((&Row, &Row), &Row)| {
        let cells = b.cells.iter().zip(&o.cells).zip(&t.cells).map(|((b, o), t)| cell_of_both(b, o, t, prefer));
        Some(Row { cells: cells.collect::<Option<_>>()?, ..merge::pick(&bare(b), &bare(o), &bare(t), prefer)? })
    };
    let rows = b_rows.iter().zip(&o_rows).zip(&t_rows).map(row).collect::<Option<_>>()?;
    let mut merged = merge::pick(&b, &o, &t, prefer)?;
    if let FrameContent::Table { table } = &mut merged.content {
        table.rows = rows;
    }
    Some(merged)
}

/// A table's cell with two changes to it: whole, or its text paragraph by paragraph apart from its look.
fn cell_of_both(base: &Cell, ours: &Cell, theirs: &Cell, prefer: bool) -> Option<Cell> {
    if let Some(cell) = merge::pick(base, ours, theirs, false) {
        return Some(cell);
    }
    let bare = |c: &Cell| Cell { blocks: Vec::new(), ..c.clone() };
    let text = || {
        let (b, o, t) = (&base.blocks, &ours.blocks, &theirs.blocks);
        if let Some(blocks) = merge::pick(b, o, t, false) {
            return Some(blocks);
        }
        if b.len() != o.len() || b.len() != t.len() {
            return None;
        }
        let paragraph = |((b, o), t): ((&Block, &Block), &Block)| match (b, o, t) {
            (Block::Paragraph(b), Block::Paragraph(o), Block::Paragraph(t)) => merge::paragraph(b, o, t).map(Block::Paragraph),
            _ => None,
        };
        b.iter().zip(o).zip(t).map(paragraph).collect()
    };
    let blocks = text().or_else(|| prefer.then(|| theirs.blocks.clone()))?;
    Some(Cell { blocks, ..merge::pick(&bare(base), &bare(ours), &bare(theirs), prefer)? })
}

/// What a shape's text says besides its paragraphs: its `a:bodyPr` and list styles.
fn holder(f: &Frame) -> Option<&Origin> {
    match &f.content {
        FrameContent::Shape { text: Some(t), .. } => Some(&t.origin),
        _ => None,
    }
}

fn same_holder(a: &Frame, b: &Frame) -> bool {
    match (holder(a).and_then(Origin::get), holder(b).and_then(Origin::get)) {
        (Some(a), Some(b)) => merge::alike(a, b),
        (a, b) => a.is_none() && b.is_none(),
    }
}

fn set_holder(f: &mut Frame, from: &Frame) {
    if let (FrameContent::Shape { text: Some(t), .. }, Some(origin)) = (&mut f.content, holder(from)) {
        t.origin = origin.clone();
    }
}

/// A shape's, line's or picture's markup with two changes to it: its place, geometry, fill, line, effects, style and
/// the rest of it each as the one who changed that has it. `None` when both changed the same one, or only one changed any.
fn markup_of_both(base: &Frame, ours: &Frame, theirs: &Frame) -> Option<Element> {
    /// The side that changed a part of it, or `None` when both did.
    fn pick(parts: [Vec<Element>; 3]) -> Option<Vec<Element>> {
        let same = |a: &[Element], b: &[Element]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| merge::alike(a, b));
        let [b, o, t] = parts;
        if same(&b, &t) || same(&o, &t) {
            Some(o)
        } else {
            same(&b, &o).then_some(t)
        }
    }
    let all = [shape_markup(base)?, shape_markup(ours)?, shape_markup(theirs)?];
    if merge::alike(&all[1], &all[0]) || merge::alike(&all[2], &all[0]) {
        return None;
    }
    let find = |el: Option<&Element>, of: &[&str]| -> Vec<Element> {
        el.into_iter().flat_map(|el| el.elements()).filter(|e| of.contains(&e.local.as_str())).cloned().collect()
    };
    let rest = all.each_ref().map(|el| {
        let mut el = el.clone();
        el.remove_children(ns::P, "style");
        if let Some(props) = el.child_mut(ns::P, "spPr") {
            props.children.clear();
        }
        vec![el]
    });
    let mut el = pick(rest)?.pop()?;
    let props = el.child_mut(ns::P, "spPr")?;
    for slot in SP_PR {
        props.children.extend(pick(all.each_ref().map(|el| find(el.child(ns::P, "spPr"), slot)))?.into_iter().map(Node::Element));
    }
    let style = pick(all.each_ref().map(|el| find(Some(el), &["style"])))?;
    style.into_iter().for_each(|e| el.place(e, SHAPE));
    Some(el)
}

/// Where a frame is with two changes to its place and size, when both changed only those. `typed` is
/// whose text changed.
fn place_of_both(base: &Frame, ours: &Frame, theirs: &Frame, typed: (bool, bool)) -> Option<Xfrm> {
    let (o, t) = (ours.shape.xfrm.as_ref()?, theirs.shape.xfrm.as_ref()?);
    let b = base.shape.xfrm.as_ref();
    if Some(o) == b || Some(t) == b || o == t {
        return None;
    }
    // Only one can have turned or flipped it.
    let turned = |x: &Xfrm| b.is_some_and(|b| (x.rotation, x.flip_h, x.flip_v) != (b.rotation, b.flip_h, b.flip_v));
    let rest = match (turned(o), turned(t)) {
        (true, true) => return None,
        (true, false) => Some(o),
        (false, true) => Some(t),
        _ => None,
    };
    let place = match b.filter(|b| !(o.width < b.width && t.width < b.width || o.height < b.height && t.height < b.height)) {
        Some(b) => {
            let both = |v: fn(&Xfrm) -> Emu| Emu(v(o).0 + v(t).0 - v(b).0);
            let sized = |v: fn(&Xfrm) -> Emu| Emu(both(v).0.max(1));
            Xfrm { x: both(|x| x.x), y: both(|x| x.y), width: sized(|x| x.width), height: sized(|x| x.height), ..rest.unwrap_or(b).clone() }
        }
        // Two boxes that shrank to their text, or got their first size from it, have nothing to add up:
        // the one set by hand stays, or the bigger one. It fits both texts at the next change to them.
        None => {
            let area = |x: &Xfrm| x.width.0 as i128 * x.height.0 as i128;
            let ours = match typed {
                (true, false) => false,
                (false, true) => true,
                _ => area(o) >= area(t),
            };
            let at = if ours { o } else { t };
            Xfrm { x: at.x, y: at.y, width: at.width, height: at.height, ..rest.unwrap_or(at).clone() }
        }
    };
    Some(place)
}

/// Merges two changes to the list of slides: slides by part (every slide has to have one),
/// each slide by [`merge_slide`].
pub(crate) fn merge_deck(base: &[Slide], ours: &[Slide], theirs: &[Slide], prefer: bool) -> Option<Vec<Slide>> {
    if [base, ours, theirs].iter().any(|list| list.iter().any(|s| s.part.is_none())) {
        return prefer.then(|| theirs.to_vec());
    }
    let merged = merge::keyed(base, ours, theirs, |s| s.part.clone(), |b, o, t| merge_slide(b, o, t, prefer), prefer)?;
    (!merged.is_empty()).then_some(merged)
}

#[cfg(test)]
mod tests {
    use office_core::drawing::Xfrm;
    use office_core::model::{Body, Document, Frame, FrameContent, Paragraph, Slide};
    use office_core::units::Emu;
    use office_core::{Compiler, Kind};
    use office_engine::pos::{Path, Pos, Selection};

    use super::*;
    use crate::Decks;
    use collab::TestNet;
    use office_engine::testing::each_case;

    fn deck(texts: &[&[&str]]) -> Vec<u8> {
        let mut doc = Document::new(Kind::Slides);
        let slides = texts
            .iter()
            .map(|frames| Slide {
                frames: frames
                    .iter()
                    .enumerate()
                    .map(|(i, t)| {
                        Frame::text_box(
                            i as u32 + 2,
                            Xfrm {
                                x: Emu::from_inches(1.0),
                                y: Emu::from_inches(1.0 + i as f64 * 1.5),
                                width: Emu::from_inches(6.0),
                                height: Emu::from_inches(1.0),
                                ..Default::default()
                            },
                            vec![Paragraph::text(*t)],
                        )
                    })
                    .collect(),
                ..Default::default()
            })
            .collect();
        doc.body = Body::Slides { size: Default::default(), slides };
        Compiler::new().with_layer(Decks).write_as::<office_core::Pptx>(&doc).unwrap()
    }

    // A red 1x1 PNG.
    const PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
        0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63,
        0xF8, 0xCF, 0xC0, 0xF0, 0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44,
        0xAE, 0x42, 0x60, 0x82,
    ];

    impl collab::TestPeer for SlidesView {
        fn collab_start(&mut self, client: &str) {
            SlidesView::collab_start(self, client);
        }
        fn collab_take(&mut self) -> Option<Value> {
            SlidesView::collab_take(self)
        }
        fn collab_receive(&mut self, op: &Value) -> bool {
            SlidesView::collab_receive(self, op)
        }
        fn collab_receive_all(&mut self, ops: &[Value]) -> bool {
            SlidesView::collab_receive_all(self, ops)
        }
        fn collab_unsent(&mut self) -> Value {
            SlidesView::collab_unsent(self)
        }
        fn collab_put_back(&mut self, changes: &Value, count: u64) -> usize {
            SlidesView::collab_put_back(self, changes, count)
        }
        fn collab_adopt(&mut self, ops: &[Value], unsent: &Value, count: u64) -> usize {
            SlidesView::collab_adopt(self, ops, unsent, count)
        }
    }

    /// Copies of one presentation, and a relay that orders what they send.
    struct Room(collab::TestRoom<SlidesView>);

    impl std::ops::Deref for Room {
        type Target = collab::TestRoom<SlidesView>;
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
        fn new(texts: &[&[&str]], n: usize) -> Room {
            let b = deck(texts);
            Room(collab::TestRoom::from_views((0..n).map(|_| SlidesView::open(&b).unwrap()).collect()))
        }

        fn texts(&self, i: usize) -> Vec<String> {
            texts(&self.views[i])
        }

        /// Every copy holds the same slides (parts included) and the same notes.
        fn agree(&self) -> Vec<String> {
            let first = state(&self.views[0]);
            for (i, v) in self.views.iter().enumerate().skip(1) {
                assert_eq!(state(v), first, "copy {i} differs");
            }
            self.texts(0)
        }
    }

    /// Each slide's frame text, paragraphs on their own lines.
    fn texts(v: &SlidesView) -> Vec<String> {
        v.slides()
            .iter()
            .map(|s| s.frames.iter().flat_map(|f| f.paragraphs()).map(|p| p.plain_text()).collect::<Vec<_>>().join("\n"))
            .collect()
    }

    /// Each slide's part, text and notes, for comparing copies.
    fn state(v: &SlidesView) -> Vec<String> {
        v.slides()
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let notes = crate::notes(&v.doc, i).iter().map(|p| p.plain_text()).collect::<Vec<_>>().join("\n");
                format!("{}|{}|{}", s.part.as_deref().unwrap_or(""), texts(v)[i], notes)
            })
            .collect()
    }

    /// Puts a caret in `slide`'s frame `frame` at `offset` in its first paragraph and types.
    fn type_in(v: &mut SlidesView, slide: usize, frame: u32, offset: u32, s: &str) {
        v.set_active(slide);
        assert!(v.select_text(frame, Selection::caret(Pos::new(Path::top(0), offset))));
        v.insert_text(s);
    }

    #[test]
    fn typing_in_a_text_box_reaches_every_copy() {
        let mut room = Room::new(&[&["Hello"], &["Second"]], 2);
        type_in(&mut room.views[0], 0, 2, 5, "!");
        room.sync();
        assert_eq!(room.agree(), ["Hello!", "Second"]);
        // Origins come along, so the copies save the same file.
        let a = room.views[0].save().unwrap();
        let b = room.views[1].save().unwrap();
        let part = |b: &[u8]| office_core::opc::Package::read(b).unwrap().part("ppt/slides/slide1.xml").unwrap().to_vec();
        assert_eq!(String::from_utf8(part(&a)).unwrap(), String::from_utf8(part(&b)).unwrap());
    }

    #[test]
    fn two_people_typing_in_one_text_box_both_keep_their_text() {
        let mut room = Room::new(&[&["Same"], &["Other"]], 2);
        type_in(&mut room.views[0], 0, 2, 4, "A");
        type_in(&mut room.views[1], 0, 2, 0, "B");
        room.sync();
        assert_eq!(room.agree(), ["BSameA", "Other"]);
        assert!(!room.views[1].collab_pending());
    }

    /// Makes the first slide's first text box one that fits its text.
    fn fit_first(v: &mut SlidesView) {
        v.set_active(0);
        let Body::Slides { slides, .. } = &mut v.doc.body else { panic!() };
        let FrameContent::Shape { text: Some(t), .. } = &mut slides[0].frames[0].content else { panic!() };
        let pr = r#"<p:txBody xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:bodyPr><a:spAutoFit/></a:bodyPr></p:txBody>"#;
        t.origin = office_core::model::Origin::new(office_core::xml::parse_element(pr).unwrap());
    }

    #[test]
    fn a_tall_box_two_people_type_in_shrinks_to_the_text_not_to_nothing() {
        let mut host = office_engine::measure::FixedMeasurer::default();
        let mut room = Room::new(&[&["Same"], &["Other"]], 2);
        for v in &mut room.views {
            fit_first(v);
            let Body::Slides { slides, .. } = &mut v.doc.body else { panic!() };
            slides[0].frames[0].shape.xfrm.as_mut().unwrap().height = Emu::from_inches(3.0);
        }
        let height = |v: &SlidesView| v.slides()[0].frames[0].shape.xfrm.as_ref().unwrap().height.0;
        for (i, words) in [(0, 1), (1, 40)] {
            type_in(&mut room.views[i], 0, 2, 4, &" more".repeat(words));
            room.views[i].fit_text(&mut host);
        }
        let (a, b) = (height(&room.views[0]), height(&room.views[1]));
        assert!(a < b && b < Emu::from_inches(3.0).0, "{a} {b}");
        room.sync();
        assert_eq!(room.agree()[0].len(), 4 + 5 * 41);
        assert_eq!((height(&room.views[0]), height(&room.views[1])), (b, b));
    }

    #[test]
    fn a_line_stays_attached_to_two_shapes_moved_at_once() {
        let mut host = office_engine::measure::FixedMeasurer::default();
        let mut room = Room::new(&[&["Title"]], 2);
        let v = &mut room.views[0];
        let shapes = [100.0, 400.0].map(|x| {
            let id = v.insert_shape("rect", true, [false; 2]);
            v.set_box(&mut host, id, super::super::Boxed { x, y: 100.0, w: 100.0, h: 100.0, ..Default::default() });
            id
        });
        let line = v.insert_shape("line", false, [false; 2]);
        assert!(v.set_end(line, 0, [0.0; 2], Some((shapes[0], 3))) && v.set_end(line, 1, [0.0; 2], Some((shapes[1], 1))));
        room.sync();
        room.views[0].move_frames(&mut host, &[shapes[0]], 0.0, 50.0);
        room.views[1].move_frames(&mut host, &[shapes[1]], 30.0, 0.0);
        room.sync();
        room.agree();
        let x = room.views[1].frame(line).unwrap().shape.xfrm.clone().unwrap();
        assert_eq!([x.x, x.y, x.width, x.height].map(|v| v.0 / 9525), [200, 150, 230, 50]);
        assert!(x.flip_v && !x.flip_h);
        // One makes it an elbow while the other moves a shape.
        room.views[0].select_frames(vec![line]);
        room.views[0].change_shape("bentConnector3");
        room.views[1].move_frames(&mut host, &[shapes[1]], 0.0, 100.0);
        room.sync();
        room.agree();
        let f = room.views[1].frame(line).unwrap();
        let x = f.shape.xfrm.clone().unwrap();
        assert_eq!((f.shape.preset.as_deref(), x.width.0 / 9525, x.height.0 / 9525), (Some("bentConnector3"), 230, 50));
        // One lets an end go while the other moves the shape at the other end.
        assert!(room.views[0].set_end(line, 0, [50.0, 20.0], None));
        room.views[1].move_frames(&mut host, &[shapes[1]], 10.0, 0.0);
        room.sync();
        room.agree();
        let b = super::super::Boxed::of(room.views[1].frame(line).unwrap().shape.xfrm.as_ref().unwrap());
        let ends = [b.place(0.0, 0.0), b.place(b.w, b.h)].map(|(x, y)| (x.round(), y.round()));
        assert_eq!(ends, [(50.0, 20.0), (440.0, 250.0)]);
        // One deletes the line while the other moves a shape.
        room.views[0].select_frames(vec![line]);
        room.views[0].delete_frames();
        // Turned, the shape has the line go another way.
        let preset = room.views[1].frame(line).unwrap().shape.preset.clone();
        let at = super::super::Boxed { x: 450.0, y: 300.0, w: 100.0, h: 100.0, rot: 180.0, ..Default::default() };
        room.views[1].set_box(&mut host, shapes[1], at);
        assert_ne!(room.views[1].frame(line).unwrap().shape.preset, preset);
        room.sync();
        room.agree();
        assert!(room.views[1].frame(line).is_none());
        assert_eq!(room.views[0].frame(shapes[1]).unwrap().shape.xfrm.as_ref().unwrap().x.0 / 9525, 450);
    }

    #[test]
    fn a_line_and_its_shape_deleted_at_once_are_both_gone() {
        let mut host = office_engine::measure::FixedMeasurer::default();
        let mut room = Room::new(&[&["Title"]], 2);
        let v = &mut room.views[0];
        let shapes = [100.0, 400.0].map(|x| {
            let id = v.insert_shape("rect", true, [false; 2]);
            v.set_box(&mut host, id, super::super::Boxed { x, y: 100.0, w: 100.0, h: 100.0, ..Default::default() });
            id
        });
        let line = v.insert_shape("bentConnector3", false, [false; 2]);
        // Its markup has an older place than it is in after each of these.
        assert!(v.set_end(line, 0, [0.0; 2], Some((shapes[0], 3))) && v.set_end(line, 1, [0.0; 2], Some((shapes[1], 1))));
        room.sync();
        for (i, id) in [(0, line), (1, shapes[1])] {
            room.views[i].select_frames(vec![id]);
            room.views[i].delete_frames();
        }
        room.sync();
        room.agree();
        let left: Vec<u32> = room.views[1].slides()[0].frames[1..].iter().map(|f| f.id).collect();
        assert_eq!(left, [shapes[0]]);
    }

    #[test]
    fn typing_at_once_in_a_placeholder_that_gets_a_size_keeps_both_texts() {
        // A placeholder's box is its layout's until typing resizes it.
        let sized = |text: &str, height: Option<f64>| {
            let mut f = Frame::text_box(2, Xfrm::default(), vec![Paragraph::text(text)]);
            f.shape.xfrm = height.map(|h| Xfrm { width: Emu::from_inches(4.0), height: Emu::from_inches(h), ..Default::default() });
            f
        };
        let merge = |ours: &Frame, theirs: &Frame| {
            let f = merge_frame(&sized("Same", None), ours, theirs, false).expect("both changes count");
            (f.paragraphs()[0].plain_text(), f.shape.xfrm.unwrap().height)
        };
        assert_eq!(merge(&sized("Same A", Some(1.0)), &sized("B Same", Some(2.0))), ("B Same A".into(), Emu::from_inches(2.0)));
        // A flip counts beside the other's smaller box.
        let tall = sized("Same", Some(3.0));
        let mut flipped = sized("Same A", Some(1.0));
        flipped.shape.xfrm.as_mut().unwrap().flip_h = true;
        let x = merge_frame(&tall, &flipped, &sized("B Same", Some(2.0)), false).unwrap().shape.xfrm.unwrap();
        assert!(x.flip_h && x.height == Emu::from_inches(2.0));
        // One set by hand stays as it was set.
        let mut set = sized("Same", Some(1.0));
        set.shape.xfrm.as_mut().unwrap().flip_h = true;
        for f in [
            merge_frame(&sized("Same", None), &sized("Same A", Some(2.0)), &set, false),
            merge_frame(&sized("Same", None), &set, &sized("Same A", Some(2.0)), false),
        ] {
            let f = f.unwrap();
            assert_eq!((f.paragraphs()[0].plain_text(), f.shape.xfrm.as_ref()), ("Same A".into(), set.shape.xfrm.as_ref()));
        }
    }

    #[test]
    fn two_people_changing_one_table_both_keep_what_they_did_to_different_cells() {
        fn type_at(v: &mut SlidesView, table: u32, (r, c): (u32, u32), offset: u32, s: &str) {
            v.set_active(0);
            assert!(v.select_text(table, Selection::caret(Pos::new(Path(vec![0, r, c, 0]), offset))));
            v.insert_text(s);
        }
        let mut room = Room::new(&[&["Title"]], 2);
        let id = room.views[0].insert_table(2, 2);
        room.sync();
        let cells = |room: &Room| room.agree()[0].split('\n').skip(1).map(str::to_string).collect::<Vec<_>>();
        let lost = |room: &Room| [0, 1].map(|i: usize| room.views[i].collab_lost().as_array().unwrap().len());

        // Different cells, one of them with a new paragraph, and then the same one.
        type_at(&mut room.views[0], id, (0, 0), 0, "Ada");
        room.views[0].enter();
        type_at(&mut room.views[1], id, (1, 1), 0, "Bo");
        room.sync();
        assert_eq!(cells(&room), ["Ada", "", "", "", "Bo"]);
        type_at(&mut room.views[0], id, (1, 1), 0, "Hi ");
        type_at(&mut room.views[1], id, (1, 1), 2, "!");
        room.sync();
        assert_eq!((cells(&room)[4].as_str(), lost(&room)), ("Hi Bo!", [0, 0]));

        // One moves the table and turns its bands off while the other types.
        let x = |v: &SlidesView| v.frame(id).unwrap().shape.xfrm.as_ref().unwrap().x.0;
        let was = x(&room.views[1]);
        room.views[0].select_frames(vec![id]);
        room.views[0].table_op("banded", None);
        room.views[0].move_frames(&mut office_engine::measure::FixedMeasurer::default(), &[id], 10.0, 0.0);
        type_at(&mut room.views[1], id, (0, 1), 0, "Cy");
        room.sync();
        assert_eq!((cells(&room)[2].as_str(), x(&room.views[1]) - was, lost(&room)), ("Cy", 95_250, [0, 0]));

        // Two ways to say one word: the second is lost, and putting it back takes only its own cells.
        let word = |v: &mut SlidesView, s: &str| {
            let at = |offset| Pos::new(Path(vec![0, 0, 1, 0]), offset);
            assert!(v.select_text(id, Selection { anchor: at(0), focus: at(2) }));
            v.insert_text(s);
        };
        word(&mut room.views[0], "Di");
        type_at(&mut room.views[0], id, (1, 0), 0, "Ed");
        word(&mut room.views[1], "Flo");
        room.sync();
        assert_eq!((cells(&room)[2..4].to_vec(), lost(&room)), (vec!["Di".to_string(), "Ed".into()], [0, 1]));
        let id_lost = room.views[1].collab_lost()[0]["id"].as_u64().unwrap();
        assert!(room.views[1].collab_restore(id_lost));
        room.sync();
        assert_eq!(cells(&room)[2..4], ["Flo", "Ed"]);

        // A row less for one: the other's typing there can't be kept.
        room.views[0].select_frames(vec![id]);
        room.views[0].table_op("rows", Some("1"));
        type_at(&mut room.views[1], id, (1, 0), 2, "die");
        room.sync();
        assert_eq!((cells(&room).len(), lost(&room)), (3, [0, 1]));
    }

    #[test]
    fn two_people_typing_in_a_box_that_grows_both_keep_their_text() {
        let mut host = office_engine::measure::FixedMeasurer::default();
        let mut room = Room::new(&[&["Same"], &["Other"]], 2);
        room.views.iter_mut().for_each(fit_first);
        let height = |v: &SlidesView| v.slides()[0].frames[0].shape.xfrm.as_ref().unwrap().height.0;
        let was = height(&room.views[0]);
        type_in(&mut room.views[0], 0, 2, 4, &" more".repeat(40));
        room.views[0].fit_text(&mut host);
        type_in(&mut room.views[1], 0, 2, 0, &"less ".repeat(60));
        room.views[1].fit_text(&mut host);
        let (a, b) = (height(&room.views[0]), height(&room.views[1]));
        assert!(a > was && b > a, "{was} {a} {b}");
        room.sync();
        assert_eq!(room.agree()[0].len(), 4 + 5 * 100);
        assert_eq!((height(&room.views[0]), height(&room.views[1])), (a + b - was, a + b - was));
        // Turned by one while the other's typing makes it grow.
        let at = crate::view::Boxed::of(room.views[0].slides()[0].frames[0].shape.xfrm.as_ref().unwrap());
        room.views[0].set_box(&mut host, 2, crate::view::Boxed { rot: 30.0, ..at });
        type_in(&mut room.views[1], 0, 2, 0, &"even ".repeat(60));
        room.views[1].fit_text(&mut host);
        room.sync();
        room.agree();
        let x = room.views[1].slides()[0].frames[0].shape.xfrm.clone().unwrap();
        assert!(x.rotation.degrees() == 30.0 && x.height.0 > a + b - was, "{x:?}");
        assert_eq!(room.views[1].collab_lost(), json!([]));
    }

    /// Each frame's id and position on slide `i`.
    fn places(v: &SlidesView, i: usize) -> Vec<(u32, i64, i64)> {
        v.slides()[i]
            .frames
            .iter()
            .map(|f| {
                let x = f.shape.xfrm.clone().unwrap_or_default();
                (f.id, x.x.0, x.y.0)
            })
            .collect()
    }

    #[test]
    fn two_people_editing_different_shapes_on_one_slide_both_keep_their_changes() {
        let mut host = office_engine::measure::FixedMeasurer::default();
        let mut room = Room::new(&[&["Title", "Body"]], 2);
        // Copy 0 types in the first box while copy 1 moves the second.
        type_in(&mut room.views[0], 0, 2, 5, "!");
        room.views[1].set_active(0);
        room.views[1].move_frames(&mut host, &[3], 10.0, 0.0);
        room.sync();
        assert_eq!(room.agree(), ["Title!\nBody"]);
        let moved = places(&room.views[0], 0);
        assert_ne!(moved[1].1, places(&SlidesView::open(&deck(&[&["Title", "Body"]])).unwrap(), 0)[1].1);
        assert_eq!(places(&room.views[1], 0), moved);
        assert_eq!(room.views[0].collab_lost(), json!([]));
        assert_eq!(room.views[1].collab_lost(), json!([]));
    }

    #[test]
    fn another_shape_and_its_adjustments_reach_every_copy_and_undo() {
        let mut room = Room::new(&[&["Hi"]], 2);
        let id = room.views[0].insert_shape("rect", false, [false; 2]);
        room.sync();
        room.views[0].select_frames(vec![id]);
        room.views[0].change_shape("chevron");
        assert!(room.views[0].adjust(id, &[("adj".into(), 20_000.0)]));
        // At once, someone types elsewhere on the slide.
        type_in(&mut room.views[1], 0, 2, 2, "!");
        room.sync();
        assert_eq!(room.agree(), ["Hi!\n"]);
        for v in &room.views {
            assert_eq!(v.adjustments(id, None), [("adj".to_string(), 20_000.0)]);
        }
        room.views[0].undo();
        room.views[0].undo();
        room.sync();
        assert_eq!(room.agree(), ["Hi!\n"]);
        assert!(room.views.iter().all(|v| v.frame(id).unwrap().shape.preset.as_deref() == Some("rect")));
    }

    #[test]
    fn changes_to_different_parts_of_one_shapes_look_both_count() {
        let looks = |v: &mut SlidesView, id: u32, patch: Value| {
            v.select_frames(vec![id]);
            assert!(v.set_looks(&serde_json::from_value(patch).unwrap()));
        };
        let mut room = Room::new(&[&["Hi"]], 2);
        let id = room.views[0].insert_shape("rect", false, [false; 2]);
        room.sync();
        looks(&mut room.views[0], id, serde_json::json!({ "fill": { "kind": "color", "hex": "#FFFFFF" } }));
        looks(&mut room.views[1], id, serde_json::json!({ "effects": { "soft": 5 }, "line": { "dash": "dash" } }));
        room.views[1].move_frames(&mut office_engine::measure::FixedMeasurer::default(), &[id], 10.0, 0.0);
        room.sync();
        room.agree();
        let files: Vec<_> = room.views.iter_mut().map(|v| crate::view::tests::slide_xml(&v.save().unwrap(), 0)).collect();
        assert_eq!(files[0], files[1]);
        for part in [
            r#"<a:srgbClr val="FFFFFF"/>"#,
            r#"<a:prstDash val="dash"/>"#,
            r#"<a:softEdge rad="63500"/>"#,
            r#"<a:schemeClr val="dk1"/></a:fontRef>"#,
        ] {
            assert!(files[0].contains(part), "{part} in {}", files[0]);
        }
        // A line's, which has no text, do too.
        let line = room.views[0].insert_shape("line", false, [false; 2]);
        room.sync();
        looks(&mut room.views[0], line, serde_json::json!({ "line": { "width": 7 } }));
        looks(&mut room.views[1], line, serde_json::json!({ "effects": { "glow": { "color": "#FF0000", "size": 5 } } }));
        room.sync();
        let xml = crate::view::tests::slide_xml(&room.views[1].save().unwrap(), 0);
        assert!(xml.contains(r#"w="88900""#) && xml.contains("a:glow"), "{xml}");
        // Each takes back only their own: the line stays, as the other changed it since.
        assert!(room.views[0].undo() && room.views[0].undo());
        room.sync();
        let xml = crate::view::tests::slide_xml(&room.views[1].save().unwrap(), 0);
        assert!(!xml.contains("FFFFFF") && xml.contains("softEdge"), "{xml}");
    }

    #[test]
    fn two_people_adding_shapes_to_one_slide_both_keep_them() {
        let mut room = Room::new(&[&["Title"]], 2);
        room.views[0].set_active(0);
        room.views[1].set_active(0);
        room.views[0].insert_text_box();
        room.views[1].insert_text_box();
        room.sync();
        room.agree();
        let ids: Vec<u32> = places(&room.views[0], 0).iter().map(|p| p.0).collect();
        assert_eq!(ids.len(), 3);
        assert_eq!(ids.iter().collect::<HashSet<_>>().len(), 3, "each frame has its own id");
        assert_eq!(places(&room.views[1], 0), places(&room.views[0], 0));
    }

    #[test]
    fn moving_one_shape_two_ways_tells_the_loser_who_can_put_theirs_back() {
        let mut host = office_engine::measure::FixedMeasurer::default();
        let mut room = Room::new(&[&["Title"], &["Other"]], 2);
        room.views[0].set_active(0);
        room.views[0].move_frames(&mut host, &[2], 10.0, 0.0);
        room.views[1].set_active(0);
        room.views[1].move_frames(&mut host, &[2], 0.0, 20.0);
        room.sync();
        room.agree();
        let first = places(&room.views[0], 0);
        assert_eq!(room.views[0].collab_lost(), json!([]));
        assert_eq!(room.views[1].collab_lost(), json!([{ "id": 1, "what": "slide", "slide": 1, "restore": true }]));
        assert!(room.views[1].collab_restore(1));
        room.sync();
        room.agree();
        let second = places(&room.views[0], 0);
        assert_ne!(second, first);
        assert_eq!(places(&room.views[1], 0), second);
        // Putting it back is a change of its own, which undo takes back.
        assert!(room.views[1].undo());
        room.sync();
        room.agree();
        assert_eq!(places(&room.views[0], 0), first);
    }

    #[test]
    fn notes_put_back_find_their_slide_after_slides_move() {
        let mut room = Room::new(&[&["One"], &["Two"]], 2);
        room.views[0].set_notes(1, "first");
        room.views[1].set_notes(1, "second");
        room.sync();
        assert_eq!(room.views[1].collab_lost()[0]["slide"], 2);
        room.views[0].add_slide(0, None);
        room.sync();
        assert_eq!(room.views[1].collab_lost()[0]["slide"], 3);
        assert!(room.views[1].collab_restore(1));
        room.sync();
        room.agree();
        let notes = |v: &SlidesView, i: usize| crate::notes(&v.doc, i).iter().map(|p| p.plain_text()).collect::<Vec<_>>().join("\n");
        assert_eq!(notes(&room.views[0], 2), "second");
        assert_eq!(notes(&room.views[0], 1), "");
    }

    #[test]
    fn bullets_turned_on_while_someone_types_keep_both() {
        let mut room = Room::new(&[&["Hello"]], 2);
        type_in(&mut room.views[0], 0, 2, 5, "!");
        type_in(&mut room.views[1], 0, 2, 0, "");
        room.views[1].toggle_bullets("bullet");
        room.sync();
        assert_eq!(room.agree(), ["Hello!"]);
        let (a, b) = (&room.views[0].slides()[0].frames[0], &room.views[1].slides()[0].frames[0]);
        assert!(office_engine::merge::same(a, b), "the copies' markup agrees too");
        // The bullet is kept only in the paragraph's markup; it isn't dropped.
        let bulleted = a.paragraphs()[0].origin.get().is_some_and(|e| e.to_xml_string().contains("buChar"));
        assert!(bulleted);
        assert_eq!(room.views[1].collab_lost(), json!([]));
    }

    #[test]
    fn two_people_adding_slides_at_once_both_keep_them() {
        let mut room = Room::new(&[&["One"], &["Two"]], 2);
        room.views[0].add_slide(0, None);
        room.views[1].add_slide(1, None);
        room.sync();
        let texts = room.agree();
        assert_eq!(texts.len(), 4);
        assert_eq!(texts[0], "One");
        assert!(texts.contains(&"Two".to_string()));
        assert_eq!(room.views[1].collab_lost(), json!([]));
    }

    #[test]
    fn a_slide_added_elsewhere_moves_typing_to_the_right_slide() {
        let mut room = Room::new(&[&["One"], &["Two"], &["Three"]], 2);
        // Copy 0 adds a slide after the first; copy 1 types into the second, neither having
        // seen the other's change.
        room.views[0].add_slide(0, None);
        type_in(&mut room.views[1], 1, 2, 3, "!");
        room.sync();
        let texts = room.agree();
        assert_eq!(texts.len(), 4);
        assert_eq!([texts[0].as_str(), texts[2].as_str(), texts[3].as_str()], ["One", "Two!", "Three"]);
        // Copy 1's caret followed its slide down.
        assert_eq!(room.views[1].sel.active, 2);
    }

    /// Not connected, a copy adds a picture and quits, twice.
    #[test]
    fn a_picture_that_waited_over_a_restart_shows_up_on_the_other() {
        let b = deck(&[&["One"]]);
        let mut room = Room::new(&[&["One"]], 2);
        let frame = room.views[0].insert_image(PNG.to_vec(), "image/png", 10.0, 10.0, "Picture");
        for _ in 0..2 {
            room.restart(0, SlidesView::open(&b).unwrap());
        }
        let media = match &room.views[0].slides()[0].frames.iter().find(|f| f.id == frame).unwrap().content {
            FrameContent::Picture { image } => image.media.clone(),
            _ => unreachable!(),
        };
        room.sync();
        for v in &mut room.views {
            assert_eq!(&*v.media(&media).unwrap(), PNG);
        }
    }

    #[test]
    fn a_picture_inserted_on_one_copy_shows_up_on_the_other() {
        let mut room = Room::new(&[&["One"]], 2);
        let frame = room.views[0].insert_image(PNG.to_vec(), "image/png", 10.0, 10.0, "Picture");
        let media = match &room.views[0].slides()[0].frames.iter().find(|f| f.id == frame).unwrap().content {
            FrameContent::Picture { image } => image.media.clone(),
            _ => unreachable!(),
        };
        room.sync();
        assert_eq!(&*room.views[1].media(&media).unwrap(), PNG);
        assert!(matches!(room.views[1].slides()[0].frames.last().map(|f| &f.content), Some(FrameContent::Picture { .. })));
    }

    /// Every copy has to know a new slide as the same one, before it's saved too.
    #[test]
    fn a_new_slide_has_a_part_of_its_own_on_every_copy() {
        let mut room = Room::new(&[&["One"], &["Two"]], 2);
        room.views[0].duplicate_slides(&[0, 1]);
        room.views[1].duplicate_slides(&[0, 1]);
        room.sync();
        let parts = |v: &SlidesView| v.slides().iter().map(|s| s.part.clone().unwrap()).collect::<Vec<_>>();
        assert_eq!(room.agree().len(), 6);
        assert_eq!(parts(&room.views[0]).into_iter().collect::<HashSet<_>>().len(), 6);
        // Deleting them all leaves a blank one.
        let old = parts(&room.views[0]);
        room.views[0].delete_slides(&[0, 1, 2, 3, 4, 5]);
        room.sync();
        assert_eq!(room.agree(), [""]);
        assert!(!old.contains(&parts(&room.views[1])[0]));
    }

    /// Copy 0 is a person's and copy 1 an agent's.
    fn with_agent(texts: &[&[&str]]) -> Room {
        let mut room = Room::new(texts, 2);
        room.views[0].collab_watch("c1");
        room
    }

    fn undo_agent(room: &mut Room) -> (u64, u64) {
        let r = room.views[0].collab_undo("c1", 0, false);
        room.sync();
        room.agree();
        (r.changed as u64, r.kept as u64)
    }

    fn write(v: &mut SlidesView, slide: usize, frame: usize, text: &str) {
        v.change_slide(slide, None, |s| {
            if let FrameContent::Shape { text: Some(t), .. } = &mut s.frames[frame].content {
                t.paragraphs = text.lines().map(Paragraph::text).collect();
            }
        });
    }

    #[test]
    fn an_agents_changes_can_be_undone_after_it_left() {
        let mut room = with_agent(&[&["One"], &["Two"], &["Three"]]);
        write(&mut room.views[1], 1, 0, "Agent");
        room.sync();
        let v = &mut room.views[0];
        v.collab_stop();
        // Every kind of change to the list of slides a person can make alone, some undone.
        v.add_slide(0, None);
        v.move_slide(3, 0);
        v.delete_slides(&[1]);
        assert!(v.undo());
        v.toggle_hidden(&[1]);
        v.duplicate_slides(&[1]);
        assert!(v.undo());
        assert_eq!(texts(v)[0], "Three");
        let before = texts(v);
        let agent = "c1";
        assert_eq!(v.collab_undo(agent, 0, false), office_engine::trail::Undone { changed: 1, kept: 0 });
        let after: Vec<String> = before.iter().map(|t| t.replace("Agent", "Two")).collect();
        assert_ne!(before, after);
        assert_eq!(texts(v), after);
        assert!(v.undo());
        assert_eq!(texts(v), before);
    }

    /// How many random rounds to go through: more with `ROUNDS`, to look for rare cases.
    fn rounds() -> u32 {
        std::env::var("ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(100)
    }

    /// Whatever people and an agent do, undoing the agent's changes leaves what people wrote,
    /// and undoing that brings everything back.
    #[test]
    fn random_changes_keep_the_persons() {
        each_case(0..rounds(), |round| {
            let mut seed = (round + 1).wrapping_mul(0x9e37_79b9);
            let mut random = |n: u32| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                ((seed >> 16) % n) as usize
            };
            let mut room = with_agent(&[&["One", "Body"], &["Two", "Body"], &["Three", "Body"]]);
            let mut copied = [false; 2];
            for step in 0..12 {
                let who = random(2);
                let v = &mut room.views[who];
                let n = v.slides().len();
                let slide = random(n as u32);
                match random(8) {
                    0 => {
                        // A copy is whoever's made it, whatever is on it.
                        copied[who] = true;
                        v.duplicate_slides(&[slide]);
                    }
                    1 if n > 1 => v.delete_slides(&[slide]),
                    2 => v.move_slide(slide, random(n as u32)),
                    3 => v.toggle_hidden(&[slide]),
                    4 => v.set_notes(slide, &format!("n{who}-{step}.")),
                    _ if !v.slides()[slide].frames.is_empty() => write(v, slide, random(2), &format!("w{who}-{step}.")),
                    _ => {}
                }
                if random(3) > 0 {
                    room.sync();
                }
            }
            room.sync();
            room.agree();
            let before = state(&room.views[0]);
            // Two texts typed over the same one at once can merge into one nobody typed.
            let typed = |w: &&str| (0..12).any(|n| *w == format!("w0-{n}.") || *w == format!("n0-{n}."));
            let words = |t: &[String]| -> HashSet<String> {
                t.iter().flat_map(|t| t.split(['|', '\n'])).filter(typed).map(str::to_string).collect()
            };
            let (changed, kept) = undo_agent(&mut room);
            let after = state(&room.views[0]);
            assert!(copied[1] || words(&before).is_subset(&words(&after)), "round {round}\n{before:#?}\n{after:#?}");
            if kept == 0 && !copied[0] {
                assert!(!after.iter().any(|t| t.contains("w1-") || t.contains("n1-")), "round {round}\n{before:#?}\n{after:#?}");
            }
            if changed > 0 {
                assert!(room.views[0].undo());
                room.sync();
                room.agree();
                assert_eq!(state(&room.views[0]), before, "round {round}");
            }
        });
    }

    /// Whatever an agent does to layouts, masters, themes, the slide size and which layout slides are on,
    /// undoing it gives back what was, and undoing that brings it all back.
    #[test]
    fn random_redesigns_by_an_agent_are_undone() {
        let standard = super::super::tests::standard();
        each_case(TestNet::rounds(60), |round| {
            let mut host = office_engine::measure::FixedMeasurer::default();
            let mut seed = (u64::from(round) + 7).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut next = |n: usize| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed % n.max(1) as u64) as usize
            };
            let mut room = with_agent(&[&["One", "Body"], &["Two", ""], &["Three", "More"]]);
            room.views.iter_mut().for_each(|v| v.load_designs());
            let v = &mut room.views[0];
            assert!(v.new_master(&standard).unwrap() && v.add_layout(DESIGNS + 1, true) && v.add_layout(DESIGNS + 1, false));
            room.sync();
            let looks = |v: &SlidesView| {
                let themes: Vec<_> = crate::ppt(&v.doc).unwrap().templates.iter().map(|t| (t.part.clone(), t.theme.clone())).collect();
                (designs(v), themes, v.slide_size(), v.slides().to_vec())
            };
            let before = looks(&room.views[0]);
            let mut deleted = HashSet::<String>::new();
            let (mut theirs, mut agents) = (Vec::<(String, u32)>::new(), Vec::<(String, u32)>::new());
            // The masters of layouts someone worked on: deleting one takes along those the agent deleted.
            let mut masters = HashMap::new();
            let has = |v: &SlidesView, part: &str, id| {
                v.design_index(part).and_then(|at| v.slide(DESIGNS + at)).is_some_and(|s| s.frames.iter().any(|f| f.id == id))
            };
            for _ in 0..1 + next(12) {
                let v = &mut room.views[1];
                let list = v.design_infos();
                let pick = |n: usize| list[n].index;
                let at = pick(next(list.len()));
                match next(11) {
                    0 | 1 => {
                        v.set_active(at);
                        agents.push((v.slide(at).unwrap().part.clone().unwrap(), v.insert_shape("rect", false, [false; 2])));
                    }
                    2 => {
                        v.set_active(at);
                        if let Some(id) = v.slide(at).unwrap().frames.last().map(|f| f.id) {
                            v.move_frames(&mut host, &[id], 10.0, 5.0);
                        }
                    }
                    3 => _ = v.add_layout(at, next(2) == 0),
                    4 => _ = v.delete_layout(at),
                    5 => v.move_layout(at, next(5)),
                    6 => _ = v.copy_master(DESIGNS),
                    7 => _ = v.delete_master(at) || v.move_master(at, next(3)),
                    8 => _ = v.set_theme_color(at, ["accent1", "accent2"][next(2)], ["#FF0000", "#00FF00"][next(2)]),
                    9 => {
                        let (w, h) = [(9_144_000, 6_858_000), (12_192_000, 6_858_000), (6_096_000, 3_429_000)][next(3)];
                        v.set_size(w, h, next(2) == 0);
                    }
                    _ => {
                        let layouts: Vec<_> = list.iter().filter(|d| !d.master).map(|d| d.id.clone()).collect();
                        v.set_active(next(3));
                        v.apply_layout(&layouts[next(layouts.len())]);
                    }
                }
                // Someone else works on them too, every other time.
                if round % 2 == 1 && next(3) == 0 {
                    let v = &mut room.views[0];
                    let at = DESIGNS + next(v.design_infos().len());
                    match next(5) {
                        4 => {
                            let mut parts: Vec<_> = v.slide(at).unwrap().part.clone().into_iter().collect();
                            parts.extend(v.layouts_of(&parts[0]).into_iter().map(|l| l.part));
                            if v.delete_master(at) {
                                deleted.extend(parts);
                            }
                        }
                        0 => {
                            let part = v.slide(at).unwrap().part.clone().unwrap();
                            masters.extend(v.layout_part(at).map(|l| (part.clone(), l.master)));
                            v.set_active(at);
                            theirs.push((part, v.insert_shape("star5", false, [false; 2])));
                        }
                        1 => _ = v.set_theme_color(at, "accent1", "#0000FF"),
                        2 => _ = v.add_layout(at, true),
                        _ => {
                            let part = v.slide(at).unwrap().part.clone().unwrap();
                            if v.delete_layout(at) {
                                deleted.insert(part);
                            }
                        }
                    }
                }
                room.sync();
            }
            room.agree();
            let after = looks(&room.views[0]);
            // Even what the agent deleted since.
            let gone = |p: &String| deleted.contains(p) || masters.get(p).is_some_and(|m| deleted.contains(m));
            let was: Vec<_> = theirs.iter().filter(|(p, _)| !gone(p)).cloned().collect();
            let (changed, kept) = undo_agent(&mut room);
            // But for a list's ids, and roundings in what was resized and back.
            let near = |a: &str, b: &str| {
                let parts = |s: &str| -> Vec<String> {
                    let ids = |t: &&str| !(t.starts_with("p:sldLayoutId ") || t.starts_with("p:sldMasterId "));
                    s.split('<').filter(ids).flat_map(|t| t.split('"')).map(str::to_string).collect()
                };
                let number = |s: &str| s.parse::<i64>().ok();
                let close = |a: &String, b: &String| a == b || number(a).zip(number(b)).is_some_and(|(a, b)| (a - b).abs() <= 4);
                let (a, b) = (parts(a), parts(b));
                a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| close(a, b))
            };
            let same = |a: &(Vec<String>, _, _, Vec<Slide>), b: &(Vec<String>, _, _, Vec<Slide>)| {
                let alike = a.0.len() == b.0.len() && a.0.iter().zip(&b.0).all(|(a, b)| near(a, b));
                alike && (&a.1, a.2) == (&b.1, b.2) && merge::same(&a.3, &b.3)
            };
            for v in &room.views {
                assert!(same(&looks(v), &looks(&room.views[0])), "round {round}: not the same");
                let there = |s: &Slide| s.layout.as_deref().is_some_and(|l| v.design_index(l).is_some());
                assert!(v.slides().iter().all(there), "round {round}: a slide's layout is gone");
                assert!(was.iter().all(|(p, id)| has(v, p, *id)), "round {round}: a person's work is gone");
                assert!(!agents.iter().any(|(p, id)| has(v, p, *id)), "round {round}: the agent's work is left");
                if round % 2 == 0 {
                    assert!(kept == 0 && same(&looks(v), &before), "round {round}: not as it was");
                }
            }
            if changed > 0 {
                assert!(room.views[0].undo(), "round {round}");
                room.sync();
                room.agree();
                for v in &room.views {
                    assert!(same(&looks(v), &after), "round {round}: not brought back");
                }
            }
        });
    }

    /// Anything people do in a presentation. Returns how many keys to type on after it, in the notes of which slide if not
    /// in its text.
    fn random_edit(v: &mut SlidesView, next: collab::TestDice, round: u32) -> (Option<usize>, u32) {
        let host = &mut office_engine::measure::FixedMeasurer::default();
        let standard = super::super::tests::standard();
        let n = v.slides().len() as u32;
        let slide = next(n) as usize;
        let mut keys = 1;
        let mut note = None;
        match next(19) {
            0 => _ = v.undo(),
            1 => _ = v.redo(),
            12 => {
                let (w, h) = [(9_144_000, 6_858_000), (12_192_000, 6_858_000), (6_858_000, 9_144_000)][next(3) as usize];
                v.set_size(w, h, next(2) == 0);
            }
            16 | 17 => {
                v.load_designs();
                let list = v.design_infos();
                let at = list[next(list.len() as u32) as usize].index;
                v.set_active(at);
                match v.slide(at).unwrap().frames.last().map(|f| f.id) {
                    Some(id) if next(2) == 0 => v.move_frames(host, &[id], 10.0, next(9) as f64),
                    Some(id) if next(3) == 0 => v.set_link(id, Some(&format!("https://{}.example/", next(3)))),
                    Some(_) if next(3) == 0 => _ = v.insert_placeholder("body"),
                    _ => _ = v.insert_shape("rect", false, [false; 2]),
                }
                v.set_active(slide);
            }
            18 => {
                v.load_designs();
                let list: Vec<_> = v.design_infos().into_iter().filter(|d| !d.master).collect();
                let at = list[next(list.len() as u32) as usize].index;
                match next(6) {
                    3 => _ = v.set_theme_color(at, "accent1", ["#FF0000", "#00FF00", "#0000FF"][next(3) as usize]),
                    4 if v.design_infos().len() < 16 => {
                        _ = if next(2) == 0 { v.copy_master(DESIGNS) } else { v.new_master(&standard).unwrap() }
                    }
                    5 => {
                        let masters: Vec<_> = v.design_infos().into_iter().filter(|d| d.master).collect();
                        let at = masters[next(masters.len() as u32) as usize].index;
                        match next(2) {
                            0 => v.move_master(at, next(masters.len() as u32) as usize),
                            _ => v.delete_master(at),
                        };
                    }
                    0 if list.len() > 1 => _ = v.delete_layout(at),
                    1 => v.move_layout(at, next(list.len() as u32) as usize),
                    _ if list.len() < 5 => _ = v.add_layout(at, next(2) == 0),
                    _ => {}
                }
                v.set_active(slide);
            }
            14 => _ = v.add_section(slide, Some(&format!("s{round}"))),
            15 => {
                let list = v.sections();
                if let Some(s) = list.get(next(list.len() as u32) as usize) {
                    match next(3) {
                        0 => v.rename_section(&s.id, "renamed"),
                        1 => v.move_section(&s.id, next(list.len() as u32) as usize),
                        _ => v.remove_section(&s.id, false),
                    }
                }
            }
            13 => {
                let show = json!({ "number": next(3) > 0, "footer": format!("f{round}") });
                v.set_footers(&[slide], &serde_json::from_value(show).unwrap());
            }
            2 if n < 6 => v.duplicate_slides(&[slide]),
            3 if n > 1 => v.delete_slides(&[slide]),
            4 => v.move_slide(slide, next(n) as usize),
            5 => {
                v.set_active(slide);
                if let Some(id) = v.slides()[slide].frames.first().map(|f| f.id) {
                    v.move_frames(host, &[id], next(20) as f64, 5.0);
                }
            }
            6 | 7 => {
                keys = 1 + next(8);
                note = Some(slide);
                v.set_notes(slide, "n");
            }
            k => {
                // Often on from where it was, as people type.
                if next(3) == 0 || k == 8 {
                    v.set_active(slide);
                    let frames = v.slides()[slide].frames.len() as u32;
                    if let Some(f) = v.slides()[slide].frames.get(next(frames) as usize) {
                        let (id, len) = (f.id, f.paragraphs().first().map_or(0, |p| p.plain_text().len()) as u32);
                        v.select_text(id, Selection::caret(Pos::new(Path::top(0), next(len + 1))));
                    }
                }
                if k == 9 {
                    v.enter();
                }
                keys = 1 + next(12);
                v.insert_text("k");
            }
        }
        (note, keys)
    }

    /// Copies split, both sides go on, and then come together (`collab::adopt`): they all end up the same.
    #[test]
    fn random_histories_that_split_come_together() {
        let texts: &[&[&str]] = &[&["One", "Body text"], &["Two", ""], &["Three", "More"]];
        let b = deck(texts);
        each_case(TestNet::rounds(60), |round| {
            let mut seed = (u64::from(round) + 7).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut next = |n: u32| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed % u64::from(n.max(1))) as u32
            };
            let edit = |v: &mut SlidesView, _: usize, next: collab::TestDice| _ = random_edit(v, next, round);
            let room = collab::TestSplit::story(&mut next, || SlidesView::open(&b).unwrap(), edit, |_, _| {});
            for v in &room.views[1..] {
                assert_eq!(state(v), state(&room.views[0]), "round {round}");
            }
            assert!(room.views.iter().all(|v| !v.collab_pending()), "round {round}");
        });
    }

    /// Three copies on connections of their own speeds type in text boxes and notes, move shapes
    /// and slides, and undo: they always end up the same, markup and all.
    #[test]
    fn random_edits_on_slow_connections_converge() {
        each_case(TestNet::rounds(60), |round| {
            let mut seed = (u64::from(round) + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut next = |n: u64| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed % n.max(1)
            };
            let texts: &[&[&str]] = &[&["One", "Body text"], &["Two", ""], &["Three", "More"]];
            let b = deck(texts);
            let mut room = Room(collab::TestRoom::from_views((0..3).map(|_| SlidesView::open(&b).unwrap()).collect()));
            let delays = [0.1, 10.0 + next(100) as f64, 100.0 + next(400) as f64];
            let mut net = TestNet::new(&delays);
            let mut noted = (0, json!([]));
            let mut away = false;
            for _ in 0..40 {
                net.until(&mut room, net.now + next(120) as f64);
                let i = next(3) as usize;
                // In some rounds, one is offline for a while.
                if round % 4 == 2 && next(10) == 0 {
                    if away {
                        net.back(&mut room, 2);
                    } else {
                        net.leave(2);
                    }
                    away = !away;
                }
                // Every other round, copies quit in the middle of it all and go on where they were.
                if round % 2 == 1 && next(8) == 0 {
                    let was = state(&room.views[i]);
                    net.restart(&mut room, i, SlidesView::open(&b).unwrap());
                    assert_eq!(state(&room.views[i]), was, "round {round}");
                }
                // In the others one crashes, with what it had unsent a while before.
                if round % 4 == 0 {
                    match next(8) {
                        0 => noted = net.note(&mut room, 1),
                        1 => {
                            net.crash(&mut room, 1, SlidesView::open(&b).unwrap(), &noted);
                            noted = net.note(&mut room, 1);
                            net.back(&mut room, 1);
                        }
                        _ => {}
                    }
                }
                let (note, keys) = random_edit(&mut room.views[i], &mut |n| next(u64::from(n)) as u32, round);
                net.flush(&mut room, i);
                for k in 1..keys {
                    net.until(&mut room, net.now + 30.0);
                    let v = &mut room.views[i];
                    let c = char::from(b'a' + k as u8).to_string();
                    match note {
                        Some(slide) if slide < v.slides().len() => v.set_notes(slide, &format!("n{c}{round}")),
                        Some(_) => {}
                        None if next(6) == 0 => v.backspace(false),
                        None => v.insert_text(&c),
                    }
                    net.flush(&mut room, i);
                }
            }
            if away {
                net.back(&mut room, 2);
            }
            net.settle(&mut room);
            room.agree();
            for v in &room.views[1..] {
                assert!(merge::same(v.slides(), room.views[0].slides()), "round {round}");
                assert_eq!(v.slide_size(), room.views[0].slide_size(), "round {round}");
                assert_eq!(designs(v), designs(&room.views[0]), "round {round}");
                let themes = |v: &SlidesView| crate::ppt(&v.doc).unwrap().templates.iter().map(|t| t.theme.clone()).collect::<Vec<_>>();
                assert_eq!(themes(v), themes(&room.views[0]), "round {round}");
                assert_eq!(v.section_list(), room.views[0].section_list(), "round {round}");
            }
            assert!(room.views.iter().all(|v| !v.collab_pending()), "round {round}");
        });
    }

    fn text_box(v: &mut SlidesView, text: &str) {
        let id = v.insert_text_box();
        v.select_text(id, Selection::caret(Pos::new(Path::top(0), 0)));
        v.insert_text(text);
        v.history.seal();
    }

    /// Someone copies a slide and goes on in the original: the copy is what's just as it was.
    #[test]
    fn undo_leaves_a_copy_of_the_slide_alone() {
        for new in [true, false] {
            // On a duplicated slide, which isn't saved yet, and on one from the file.
            let mut room = Room::new(&[&["One"], &["Two"]], 2);
            if new {
                room.views[1].duplicate_slides(&[0]);
                room.sync();
            }
            let at = 1;
            room.views[1].set_active(at);
            text_box(&mut room.views[1], "Mine");
            room.sync();
            room.views[0].duplicate_slides(&[at]);
            room.views[0].set_active(at);
            text_box(&mut room.views[0], "Theirs");
            room.sync();
            // Its text, and then the box.
            assert!(room.views[1].undo());
            assert_eq!(room.views[1].undo_stays(), Stays::Nothing);
            room.sync();
            let now = room.agree();
            assert!(now[at + 1].contains("Mine") && !now[at + 1].contains("Theirs"), "{now:?}");
            assert!(!now[at].contains("Mine") && now[at].contains("Theirs"), "{now:?}");
        }
        // The same for adding the slide, which they went on in or deleted.
        for deleted in [false, true] {
            let mut room = Room::new(&[&["One"], &["Two"]], 2);
            room.views[1].duplicate_slides(&[0]);
            room.sync();
            room.views[0].duplicate_slides(&[1]);
            if deleted {
                room.views[0].delete_slides(&[1]);
            } else {
                type_in(&mut room.views[0], 1, 2, 3, " theirs");
            }
            room.sync();
            let before = room.agree();
            assert_eq!(before.len(), if deleted { 3 } else { 4 });
            assert!(!room.views[1].undo());
            assert_eq!(room.views[1].undo_stays(), Stays::All);
            room.sync();
            assert_eq!(room.agree(), before);
        }
    }

    #[test]
    fn two_people_duplicating_a_new_slide_at_once_both_keep_theirs() {
        let mut room = Room::new(&[&["One"], &["Two"]], 2);
        room.views[0].duplicate_slides(&[0]);
        room.sync();
        room.views[0].duplicate_slides(&[1]);
        room.views[1].duplicate_slides(&[1]);
        room.sync();
        assert_eq!(room.agree(), ["One", "One", "One", "One", "Two"]);
        assert!(room.views.iter().all(|v| v.collab_lost() == json!([])));
    }

    /// Two people type words in shapes and notes, copy, move and delete slides: undoing all that one
    /// did leaves what the other typed, and every copy the same.
    #[test]
    fn random_undo_leaves_what_others_typed() {
        let first = std::env::var("FIRST").ok().and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
        each_case(first..first + u64::from(rounds()), |round| {
            let mut seed = (round + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut next = |n: u64| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed % n.max(1)) as usize
            };
            let mut room = Room::new(&[&["One", "Body"], &["Two", "Body"], &["Three", "Body"]], 2);
            // Person 1's words on the copies person 0 made, by the copy's part.
            let copied = std::cell::RefCell::new(Vec::<(String, String)>::new());
            let mine = |v: &SlidesView, slide: usize| -> Vec<String> {
                texts(v)[slide].split_inclusive('.').filter_map(|w| w.find("w1-").map(|i| w[i..].to_string())).collect()
            };
            let mut edit = |v: &mut SlidesView, who: usize, step: usize| {
                let n = v.slides().len();
                let slide = next(n as u64);
                let word = format!("w{who}-{step}.");
                match next(9) {
                    0 if n < 7 => {
                        v.duplicate_slides(&[slide]);
                        if who == 0 {
                            let part = v.slides()[slide + 1].part.clone().unwrap();
                            copied.borrow_mut().extend(mine(v, slide).into_iter().map(|w| (part.clone(), w)));
                        }
                    }
                    // Only one's own way of working: what's deleted is meant to go.
                    1 if n > 2 && who == 1 && !texts(v)[slide].contains("w0-") => v.delete_slides(&[slide]),
                    2 => v.move_slide(slide, next(n as u64)),
                    3 => v.toggle_hidden(&[slide]),
                    _ => {
                        v.set_active(slide);
                        let f = &v.slides()[slide].frames[next(2)];
                        let (id, len) = (f.id, f.paragraphs()[0].plain_text().len() as u32);
                        v.select_text(id, Selection::caret(Pos::new(Path::top(0), if next(2) == 0 { 0 } else { len })));
                        v.insert_text(&word);
                    }
                }
                next(3)
            };
            for step in 0..12 {
                let who = step % 2;
                match edit(&mut room.views[who], who, step) {
                    0 => {}
                    1 => room.send(who),
                    _ => room.sync(),
                }
            }
            room.sync();
            let before = room.agree().join("\n");
            let on =
                |v: &SlidesView, part: &str| v.slides().iter().position(|s| s.part.as_deref() == Some(part)).map(|i| texts(v)[i].clone());
            // A copy can be lost to another change, or deleted.
            copied.borrow_mut().retain(|(part, _)| on(&room.views[0], part).is_some());
            let mut n = 12;
            while room.views[1].undo() {
                n += 1;
                if n % 3 == 0 {
                    edit(&mut room.views[0], 0, n);
                    room.send(0);
                }
                if n % 2 == 0 {
                    room.sync();
                }
            }
            room.sync();
            let after = room.agree().join("\n");
            // A slide person 0 copied is theirs, words and all.
            for (part, w) in copied.borrow().iter() {
                let there = on(&room.views[0], part).is_some_and(|t| t.contains(w.as_str()));
                assert!(there, "round {round}: a copy lost {w}\n{before}\n--\n{after}");
            }
            for k in 0..12 {
                let w = format!("w0-{k}.");
                assert!(!before.contains(&w) || after.contains(&w), "round {round}: {w}\n{before}\n--\n{after}");
            }
            while room.views[1].redo() {}
            room.sync();
            room.agree();
            assert!(merge::same(room.views[0].slides(), room.views[1].slides()), "round {round}");
        });
    }

    /// The markup of every layout and master, and of the presentation.
    fn designs(v: &SlidesView) -> Vec<String> {
        let pkg = v.doc.package.as_ref().unwrap();
        let parts = crate::ppt(&v.doc).unwrap().templates.iter().map(|t| pkg.xml(&t.part).unwrap().root.to_xml_string());
        parts.chain([v.doc.origin.get().unwrap().to_xml_string()]).collect()
    }

    /// What two people do at once, in either order.
    fn at_once(room: &mut Room, first: usize) {
        room.send(first);
        room.send(1 - first);
        room.sync();
        room.agree();
        assert_eq!(designs(&room.views[0]), designs(&room.views[1]));
        assert!(merge::same(room.views[0].slides(), room.views[1].slides()));
    }

    fn show(v: &mut SlidesView, slide: usize, what: Value) {
        v.set_footers(&[slide], &serde_json::from_value(what).unwrap());
    }

    #[test]
    fn footers_added_at_once_make_the_same_layouts() {
        for first in [0, 1] {
            let mut room = Room::new(&[&["One"], &["Two"]], 2);
            show(&mut room.views[0], 0, json!({ "number": true }));
            show(&mut room.views[1], 1, json!({ "footer": "Draft" }));
            at_once(&mut room, first);
            // Another kind, as the size changes.
            narrower(&mut room.views[0]);
            show(&mut room.views[1], 1, json!({ "date": { "text": "Today" } }));
            at_once(&mut room, first);
            // The same kind on one slide is one footer.
            show(&mut room.views[0], 0, json!({ "footer": "Mine" }));
            show(&mut room.views[1], 0, json!({ "footer": "Yours" }));
            at_once(&mut room, first);
            let footers = room.views[0].slides()[0].frames.iter().filter(|f| kind_of(f) == Some("ftr")).count();
            assert_eq!((footers, room.agree()[0].contains(["Yours", "Mine"][first])), (1, true));
        }
    }

    #[test]
    fn undo_goes_back_past_someone_elses_slide_size() {
        let mut host = office_engine::measure::FixedMeasurer::default();
        let mut room = Room::new(&[&["Same"], &["Other"]], 2);
        let frames = |v: &SlidesView| v.slides()[0].frames.iter().map(|f| f.shape.xfrm.clone().unwrap()).collect::<Vec<_>>();
        type_in(&mut room.views[0], 0, 2, 4, "!");
        room.views[0].end_edit();
        room.views[0].move_frames(&mut host, &[2], 40.0, 0.0);
        room.views[0].insert_shape("rect", false, [false; 2]);
        room.sync();
        narrower(&mut room.views[1]);
        room.sync();
        let moved = frames(&room.views[0])[0].x.0;
        for left in [(1, moved, "Same!"), (1, 685_800, "Same!"), (1, 685_800, "Same")] {
            assert!(room.views[0].undo());
            assert_eq!(room.views[0].undo_stays(), Stays::Nothing);
            room.sync();
            assert_eq!((frames(&room.views[1]).len(), frames(&room.views[1])[0].x.0, room.agree()[0].as_str()), left);
        }
        assert!(room.views[1].undo());
        room.sync();
        for _ in 0..3 {
            assert!(room.views[0].redo());
        }
        room.sync();
        assert_eq!((frames(&room.views[1]).len(), frames(&room.views[1])[0].x.0), (2, 914_400 + 381_000));
        room.agree();
    }

    #[test]
    fn undoing_an_agents_footers_and_size_takes_their_settings_and_text_along() {
        let mut room = with_agent(&[&["Title", "Subtitle"], &["Two"]]);
        room.views[1].set_first_number(5);
        room.views[1].set_title_footers(false);
        narrower(&mut room.views[1]);
        write(&mut room.views[1], 0, 0, "By the agent");
        room.sync();
        // Someone changes the subtitle before they hear of the undo.
        write(&mut room.views[1], 0, 1, "Changed");
        room.send(1);
        assert!(room.views[0].collab_undo("c1", 0, false).changed > 0);
        room.sync();
        assert_eq!(room.agree()[0], "Title\nChanged");
        for v in &room.views {
            assert_eq!((v.first_number(), v.on_titles(), sized(v).0), (1, true, 12_192_000));
        }
    }

    #[test]
    fn undoing_a_footer_leaves_the_one_someone_added_just_before() {
        let mut room = Room::new(&[&["One"]], 2);
        show(&mut room.views[0], 0, json!({ "footer": "Mine", "date": { "text": "Monday" } }));
        show(&mut room.views[1], 0, json!({ "footer": "Yours", "date": { "text": "Friday" } }));
        at_once(&mut room, 0);
        assert_eq!(room.agree(), ["One\nFriday\nYours"]);
        assert!(room.views[1].undo());
        room.sync();
        assert_eq!(room.agree(), ["One\nMonday\nMine"]);
        assert!(room.views[1].redo());
        room.sync();
        assert_eq!(room.agree(), ["One\nFriday\nYours"]);
    }

    #[test]
    fn a_footer_undone_before_someone_elses_arrives_leaves_theirs() {
        let mut room = Room::new(&[&["One"]], 2);
        show(&mut room.views[0], 0, json!({ "footer": "Mine" }));
        show(&mut room.views[1], 0, json!({ "footer": "Yours" }));
        room.send(0);
        room.send(1);
        assert!(room.views[1].undo());
        room.views[1].collab_stage();
        room.sync();
        assert_eq!(room.agree(), ["One\nMine"]);
        assert_eq!(designs(&room.views[0]), designs(&room.views[1]));
    }

    #[test]
    fn a_footer_someone_took_away_and_brought_back_is_still_undone() {
        let mut room = Room::new(&[&["One"]], 2);
        show(&mut room.views[0], 0, json!({ "footer": "Mine" }));
        room.sync();
        show(&mut room.views[1], 0, json!({ "footer": null }));
        room.sync();
        assert!(room.views[1].undo());
        room.sync();
        assert_eq!(room.agree(), ["One\nMine"]);
        assert!(room.views[0].undo());
        room.sync();
        assert_eq!(room.agree(), ["One"]);
    }

    #[test]
    fn a_footer_added_again_by_redo_leaves_someone_elses_when_its_undone() {
        let mut room = Room::new(&[&["One"]], 2);
        show(&mut room.views[1], 0, json!({ "footer": "Yours" }));
        room.sync();
        show(&mut room.views[1], 0, json!({ "footer": null }));
        room.sync();
        assert!(room.views[1].undo() && room.views[1].undo());
        room.sync();
        assert_eq!(room.agree(), ["One"]);
        show(&mut room.views[0], 0, json!({ "footer": "Mine" }));
        assert!(room.views[1].redo());
        at_once(&mut room, 0);
        assert_eq!(room.agree(), ["One\nYours"]);
        assert!(room.views[1].undo());
        room.sync();
        assert_eq!(room.agree(), ["One\nMine"]);
    }

    /// Each section's name and how many slides it has.
    fn sections(v: &SlidesView) -> Vec<(String, usize)> {
        v.sections().into_iter().map(|s| (s.name, s.count)).collect()
    }

    fn section_id(v: &SlidesView, name: &str) -> String {
        v.sections().into_iter().find(|s| s.name == name).unwrap().id
    }

    #[test]
    fn sections_and_slides_changed_at_once_both_count() {
        let named = |list: &[(&str, usize)]| list.iter().map(|(n, c)| (n.to_string(), *c)).collect::<Vec<_>>();
        for first in [0, 1] {
            let mut room = Room::new(&[&["One"], &["Two"], &["Three"], &["Four"]], 2);
            room.views[0].add_section(2, Some("End"));
            type_in(&mut room.views[1], 2, 2, 5, "!");
            at_once(&mut room, first);
            assert_eq!(room.agree()[2], "Three!");
            for v in &room.views {
                assert_eq!(sections(v), named(&[("Default Section", 2), ("End", 2)]));
            }
            // A section moved while someone adds to it.
            let end = section_id(&room.views[0], "End");
            room.views[0].move_section(&end, 0);
            room.views[1].duplicate_slides(&[3]);
            at_once(&mut room, first);
            for v in &room.views {
                assert_eq!(sections(v), named(&[("End", 3), ("Default Section", 2)]));
            }
            assert_eq!(room.agree(), ["Three!", "Four", "Four", "One", "Two"]);
            // One renamed while another is taken away, and undone.
            room.views[0].rename_section(&end, "Start");
            let default = section_id(&room.views[1], "Default Section");
            room.views[1].remove_section(&default, false);
            at_once(&mut room, first);
            assert_eq!(sections(&room.views[0]), named(&[("Start", 5)]));
            assert!(room.views[1].undo());
            room.sync();
            assert_eq!(sections(&room.views[0]), named(&[("Start", 3), ("Default Section", 2)]));
        }
    }

    /// Four slides, all in a section "A".
    fn one_section() -> Room {
        let mut room = Room::new(&[&["One"], &["Two"], &["Three"], &["Four"]], 2);
        room.views[0].add_section(0, Some("A"));
        room.sync();
        room
    }

    #[test]
    fn undoing_a_change_to_sections_leaves_what_others_did_since() {
        let mut room = one_section();
        let named = |v: &SlidesView| sections(v).iter().map(|(n, c)| format!("{n} {c}")).collect::<Vec<_>>().join(", ");
        room.views[0].add_section(1, Some("B"));
        room.sync();
        room.views[1].add_section(2, Some("C"));
        room.sync();
        assert!(room.views[0].undo());
        room.sync();
        room.agree();
        assert_eq!(named(&room.views[1]), "A 2, C 2");
        let c = section_id(&room.views[0], "C");
        room.views[0].rename_section(&c, "Mine");
        room.sync();
        room.views[1].rename_section(&c, "Theirs");
        room.sync();
        // Nothing of the renaming is left, and the first section stays for the slides that aren't in theirs.
        assert!(!room.views[0].undo());
        room.sync();
        assert!(room.views.iter().all(|v| named(v) == "A 2, Theirs 2"));
    }

    /// Two copies with their layouts read, and one more layout than they had, at `DESIGNS + 2`.
    fn with_layouts() -> Room {
        let mut room = Room::new(&[&["One"], &["Two"]], 2);
        room.views.iter_mut().for_each(|v| v.load_designs());
        assert!(room.views[0].add_layout(DESIGNS + 1, true));
        room.sync();
        room.views.iter_mut().for_each(|v| v.set_active(DESIGNS + 2));
        room
    }

    #[test]
    fn links_and_placeholders_put_on_a_layout_at_once() {
        for first in [0, 1] {
            let mut room = with_layouts();
            for (v, url) in room.views.iter_mut().zip(["https://a.example/", "https://b.example/"]) {
                let id = v.insert_shape("rect", false, [false; 2]);
                v.set_link(id, Some(url));
            }
            at_once(&mut room, first);
            // A placeholder each, in two places, is two on the slides made on it.
            let mut host = office_engine::measure::FixedMeasurer::default();
            for (i, kind) in [(0, "pic"), (1, "body")] {
                let v = &mut room.views[i];
                let id = v.insert_placeholder(kind).unwrap();
                v.move_frames(&mut host, &[id], 100.0 * i as f64, 50.0);
            }
            at_once(&mut room, first);
            let v = &mut room.views[0];
            let layout = v.slide(DESIGNS + 2).unwrap().part.clone().unwrap();
            v.add_slide(1, Some(&layout));
            let slide = &v.slides()[2];
            let at: Vec<i64> = slide.frames.iter().rev().take(2).map(|f| crate::resolve_xfrm(&v.doc, slide, f).unwrap().x.0).collect();
            assert_ne!(at[0], at[1]);
        }
    }

    #[test]
    fn masters_and_themes_changed_at_once() {
        for first in [0, 1] {
            let mut room = with_layouts();
            // A color and a font each keep theirs; of one color, the last counts.
            assert!(room.views[0].set_theme_color(0, "accent1", "#FF0000") && room.views[1].set_theme_font(0, "body", "Georgia"));
            assert!(room.views[0].set_theme_color(0, "accent2", "#111111") && room.views[1].set_theme_color(0, "accent2", "#222222"));
            at_once(&mut room, first);
            let theme = |v: &SlidesView| v.theme_at(0).unwrap().clone();
            assert_eq!(theme(&room.views[0]), theme(&room.views[1]));
            assert_eq!(theme(&room.views[0]).fonts.minor.latin, "Georgia");
            assert_eq!(theme(&room.views[0]).scheme_color("accent2").unwrap().hex(), ["222222", "111111"][first]);
            // Two masters at once, one of them with a slide put on it as it's deleted.
            assert!(room.views[0].new_master(&super::super::tests::standard()).unwrap() && room.views[1].copy_master(DESIGNS));
            at_once(&mut room, first);
            let masters = |v: &SlidesView| v.design_infos().into_iter().filter(|d| d.master).collect::<Vec<_>>();
            assert_eq!(masters(&room.views[0]).len(), 3);
            let last = masters(&room.views[0])[2].index;
            let layout = room.views[0].slide(last + 1).unwrap().part.clone().unwrap();
            room.views[0].set_active(0);
            room.views[0].apply_layout(&layout);
            assert!(room.views[1].delete_master(last));
            at_once(&mut room, first);
            assert!(room.views.iter().all(|v| crate::template(&v.doc, v.slides()[0].layout.as_deref()).is_some()), "{first}");
            assert_eq!(masters(&room.views[0]).len(), if first == 0 { 3 } else { 2 });
        }
    }

    #[test]
    fn undoing_an_agents_layouts_and_theme_leaves_what_others_did() {
        let mut room = with_agent(&[&["One"], &["Two"]]);
        room.views.iter_mut().for_each(|v| v.load_designs());
        assert!(room.views[0].add_layout(DESIGNS + 1, true));
        room.sync();
        let before = designs(&room.views[0]);
        let theme = room.views[0].theme_at(0).cloned();
        // The agent's: a shape on a layout, two more layouts, a master, and colors.
        let v = &mut room.views[1];
        v.set_active(DESIGNS + 1);
        v.insert_shape("rect", false, [false; 2]);
        assert!(v.add_layout(DESIGNS + 1, true) && v.add_layout(DESIGNS + 1, true) && v.copy_master(DESIGNS));
        assert!(v.set_theme_color(0, "accent1", "#FF0000") && v.set_theme_color(0, "accent2", "#00FF00"));
        room.sync();
        assert!(undo_agent(&mut room).0 > 0);
        room.agree();
        assert_eq!(designs(&room.views[0]), before);
        assert_eq!(room.views[0].theme_at(0).cloned(), theme);
        // Undone and brought back, it's all there again, and then someone builds on it.
        assert!(room.views[0].undo());
        room.sync();
        room.agree();
        assert_ne!(designs(&room.views[0]), before);
        let mut room = with_agent(&[&["One"], &["Two"]]);
        room.views.iter_mut().for_each(|v| v.load_designs());
        assert!(room.views[1].add_layout(DESIGNS + 1, true) && room.views[1].set_theme_color(0, "accent1", "#FF0000"));
        room.sync();
        let layout = room.views[0].slide(DESIGNS + 2).unwrap().part.clone().unwrap();
        room.views[0].set_active(0);
        room.views[0].apply_layout(&layout);
        room.views[0].set_theme_color(0, "accent1", "#0000FF");
        room.sync();
        undo_agent(&mut room);
        room.agree();
        assert_eq!(room.views[0].slides()[0].layout.as_deref(), Some(layout.as_str()));
        assert!(room.views[0].design_index(&layout).is_some());
        assert_eq!(room.views[0].theme_at(0).unwrap().scheme_color("accent1").unwrap().hex(), "0000FF");
    }

    #[test]
    fn undoing_an_agents_redesign_takes_all_of_it_back() {
        // On a layout before and after a change of size, a draft thrown away, and a layout deleted once its slide
        // is on another.
        for resize in [false, true] {
            let mut room = with_agent(&[&["One"], &["Two"]]);
            room.views.iter_mut().for_each(|v| v.load_designs());
            assert!(room.views[0].add_layout(DESIGNS + 1, true) && room.views[0].add_layout(DESIGNS + 1, true));
            let used = room.views[0].slide(DESIGNS + 2).unwrap().part.clone().unwrap();
            room.views[0].set_active(1);
            room.views[0].apply_layout(&used);
            room.sync();
            let before = designs(&room.views[0]);
            let first = room.views[0].slide(DESIGNS + 1).unwrap().part.clone().unwrap();
            let v = &mut room.views[1];
            v.set_active(DESIGNS + 1);
            v.insert_shape("rect", false, [false; 2]);
            if resize {
                assert!(v.set_size(6_096_000, 3_429_000, false));
            }
            v.set_active(DESIGNS + 1);
            v.insert_shape("ellipse", false, [false; 2]);
            assert!(v.add_layout(DESIGNS + 1, true));
            let draft = v.sel.active;
            assert!(v.delete_layout(draft) && v.copy_master(DESIGNS));
            let master = v.sel.active;
            assert!(v.delete_master(master));
            v.set_active(1);
            v.apply_layout(&first);
            let at = v.design_index(&used).unwrap();
            assert!(v.delete_layout(DESIGNS + at));
            room.sync();
            let (changed, kept) = undo_agent(&mut room);
            assert!(changed > 0 && kept == 0, "{changed} {kept}");
            assert_eq!(designs(&room.views[0]), before, "{resize}");
            assert_eq!(designs(&room.views[1]), before, "{resize}");
            assert!(room.views.iter().all(|v| v.slides()[1].layout.as_deref() == Some(used.as_str())), "{resize}");
        }
    }

    #[test]
    fn slides_and_work_on_an_agents_layouts_outlive_a_cleanup() {
        // A slide the agent moved to its own layout, once someone deletes the one it was on.
        let mut room = with_agent(&[&["One"], &["Two"]]);
        room.views.iter_mut().for_each(|v| v.load_designs());
        assert!(room.views[0].add_layout(DESIGNS + 1, true));
        let old = room.views[0].slide(DESIGNS + 2).unwrap().part.clone().unwrap();
        room.views[0].set_active(0);
        room.views[0].apply_layout(&old);
        room.sync();
        let v = &mut room.views[1];
        assert!(v.add_layout(DESIGNS + 1, false));
        let new = v.slide(v.sel.active).unwrap().part.clone().unwrap();
        v.set_active(0);
        v.apply_layout(&new);
        room.sync();
        let at = room.views[0].design_index(&old).unwrap();
        assert!(room.views[0].delete_layout(DESIGNS + at));
        room.sync();
        undo_agent(&mut room);
        for v in &room.views {
            let layout = v.slides()[0].layout.clone().unwrap();
            assert!(v.design_index(&layout).is_some(), "{layout}");
        }
        assert_eq!(designs(&room.views[0]), designs(&room.views[1]));
        // Or its master, which takes along a layout the agent had deleted.
        let mut room = with_agent(&[&["One"], &["Two"]]);
        room.views.iter_mut().for_each(|v| v.load_designs());
        assert!(room.views[0].copy_master(DESIGNS));
        let master = room.views[0].slide(room.views[0].sel.active).unwrap().part.clone().unwrap();
        let at = DESIGNS + room.views[0].design_index(&master).unwrap() + 1;
        assert!(room.views[0].add_layout(at, true));
        let old = room.views[0].layouts_of(&master)[0].part.clone();
        room.views[0].set_active(0);
        room.views[0].apply_layout(&old);
        room.sync();
        let v = &mut room.views[1];
        assert!(v.add_layout(DESIGNS + 1, false));
        let new = v.slide(v.sel.active).unwrap().part.clone().unwrap();
        v.set_active(0);
        v.apply_layout(&new);
        assert!(v.delete_layout(DESIGNS + v.design_index(&old).unwrap()));
        room.sync();
        let at = room.views[0].design_index(&master).unwrap();
        assert!(room.views[0].delete_master(DESIGNS + at));
        room.sync();
        // Right away, not only once the others' copies have it.
        room.views[0].collab_undo("c1", 0, false);
        assert_eq!(room.views[0].slides()[0].layout.as_ref(), Some(&new));
        room.sync();
        room.agree();
        for v in &room.views {
            assert_eq!(v.slides()[0].layout.as_ref(), Some(&new));
            assert!(v.design_index(&new).is_some());
            assert!(v.design_index(&master).is_none() && v.design_index(&old).is_none());
        }
        // Someone's shape on a layout the agent added, and then deleted.
        let mut room = with_agent(&[&["One"], &["Two"]]);
        room.views.iter_mut().for_each(|v| v.load_designs());
        assert!(room.views[1].add_layout(DESIGNS + 1, true));
        room.sync();
        room.views[0].set_active(DESIGNS + 2);
        let star = room.views[0].insert_shape("star5", false, [false; 2]);
        room.sync();
        assert!(room.views[1].delete_layout(DESIGNS + 2));
        room.sync();
        undo_agent(&mut room);
        for v in &room.views {
            assert!(v.slide(DESIGNS + 2).is_some_and(|s| s.frames.iter().any(|f| f.id == star)));
        }
    }

    #[test]
    fn a_chart_on_an_agents_layout_outlives_its_change_of_size() {
        use super::super::tests::{chart_deck, lists, CHART_SERIES};
        let sized = r#"<c:legend><c:txPr><a:bodyPr/><a:p><a:pPr><a:defRPr sz="1400"/></a:pPr></a:p></c:txPr></c:legend>"#;
        let deck = chart_deck(&format!("<c:barChart>{CHART_SERIES}</c:barChart>{sized}"), false);
        let mut room = Room(collab::TestRoom::from_views((0..2).map(|_| SlidesView::open(&deck).unwrap()).collect()));
        room.views[0].collab_watch("c1");
        room.views.iter_mut().for_each(|v| v.load_designs());
        let v = &mut room.views[1];
        let size = v.slide_size();
        assert!(v.set_size(size.width.0 / 2, size.height.0 / 2, false) && v.add_layout(DESIGNS + 1, true));
        let at = v.sel.active;
        room.sync();
        let v = &mut room.views[0];
        v.set_active(0);
        v.select_frames(vec![20]);
        let copied = v.copy_frames();
        v.set_active(at);
        assert!(v.paste_frames(&copied));
        room.sync();
        undo_agent(&mut room);
        for v in &mut room.views {
            assert_eq!(v.slide_size(), size);
            let id = v.slide(at).unwrap().frames.last().unwrap().id;
            assert!(v.chart_info(at, id).is_some());
            assert_eq!(lists(&v.save().unwrap()).1, Vec::<String>::new());
        }
    }

    #[test]
    fn what_someone_builds_on_an_agents_design_stays() {
        let mut room = with_agent(&[&["One"], &["Two"]]);
        room.views.iter_mut().for_each(|v| v.load_designs());
        let v = &mut room.views[1];
        assert!(v.copy_master(DESIGNS));
        let master = v.sel.active;
        assert!(v.set_theme_color(master, "accent2", "#00FF00"));
        room.sync();
        room.views[0].rename_master(master, "Mine");
        room.views[0].set_theme_color(master, "accent1", "#FF0000");
        room.views[0].set_active(master + 1);
        let star = room.views[0].insert_shape("star5", false, [false; 2]);
        room.sync();
        room.views[1].set_active(master + 1);
        let rect = room.views[1].insert_shape("rect", false, [false; 2]);
        room.sync();
        assert!(undo_agent(&mut room).1 > 0);
        for v in &room.views {
            let theme = v.theme_at(master).unwrap();
            assert_eq!((theme.name.as_str(), theme.scheme_color("accent1").unwrap().hex().as_str()), ("Mine", "FF0000"));
            assert_ne!(theme.scheme_color("accent2").unwrap().hex(), "00FF00");
            let ids: Vec<u32> = v.slide(master + 1).unwrap().frames.iter().map(|f| f.id).collect();
            assert!(ids.contains(&star) && !ids.contains(&rect));
        }
    }

    #[test]
    fn undoing_an_agents_layouts_keeps_their_order_both_ways() {
        let list = |v: &SlidesView| v.design_infos().into_iter().map(|d| d.id).collect::<Vec<_>>();
        // Moved and then deleted: back where it was at first.
        let mut room = with_agent(&[&["One"], &["Two"]]);
        room.views.iter_mut().for_each(|v| v.load_designs());
        for _ in 0..3 {
            assert!(room.views[0].add_layout(DESIGNS + 1, true));
        }
        assert!(room.views[0].copy_master(DESIGNS));
        let added = room.views[0].sel.active;
        assert!(room.views[0].move_master(added, 0));
        room.sync();
        let before = list(&room.views[0]);
        let unused = room.views[1].design_infos().into_iter().filter(|d| !d.master && d.slides == 0).map(|d| d.index).next().unwrap();
        let v = &mut room.views[1];
        let part = v.slide(unused).unwrap().part.clone().unwrap();
        v.move_layout(unused, 3);
        let at = v.design_index(&part).unwrap();
        assert!(v.delete_layout(DESIGNS + at) && v.move_master(DESIGNS, 1));
        room.sync();
        assert!(undo_agent(&mut room).0 > 0);
        assert_eq!(list(&room.views[0]), before);
        // A copied master with a color of its own, undone and brought back.
        room.views[1].copy_master(DESIGNS);
        let new = room.views[1].sel.active;
        assert!(room.views[1].set_theme_color(new, "accent1", "#FF0000"));
        room.sync();
        let (after, look) = (list(&room.views[0]), designs(&room.views[0]));
        let from = 0;
        assert!(room.views[0].collab_undo("c1", from, false).changed > 0);
        room.sync();
        assert!(room.views[0].undo());
        room.sync();
        room.agree();
        assert_eq!(list(&room.views[0]), after);
        assert_eq!(designs(&room.views[0]), look);
        assert_eq!(room.views[1].theme_at(new).unwrap().scheme_color("accent1").unwrap().hex(), "FF0000");
    }

    #[test]
    fn a_master_someone_is_changing_isnt_deleted() {
        for theme in [false, true] {
            let mut room = with_layouts();
            assert!(room.views[0].copy_master(DESIGNS));
            room.sync();
            let master = room.views[0].sel.active;
            match theme {
                true => assert!(room.views[0].set_theme_color(master, "accent1", "#FF0000")),
                false => _ = room.views[0].insert_shape("rect", false, [false; 2]),
            }
            assert!(room.views[1].delete_master(master));
            at_once(&mut room, 0);
            assert!(room.views.iter().all(|v| v.slide(master).is_some()));
            assert_eq!(room.views[1].collab_lost().as_array().unwrap().len(), 1);
        }
    }

    #[test]
    fn a_change_to_a_layout_that_lost_is_put_back() {
        let mut room = with_layouts();
        let mut host = office_engine::measure::FixedMeasurer::default();
        let shape = room.views[0].insert_shape("ellipse", false, [false; 2]);
        room.sync();
        room.views[0].move_frames(&mut host, &[shape], 10.0, 0.0);
        room.views[1].move_frames(&mut host, &[shape], 90.0, 0.0);
        at_once(&mut room, 0);
        let x =
            |v: &SlidesView| v.slide(DESIGNS + 2).unwrap().frames.iter().find(|f| f.id == shape).unwrap().shape.xfrm.as_ref().unwrap().x;
        let theirs = x(&room.views[1]);
        let lost = room.views[1].collab_lost();
        assert!(room.views[1].collab_restore(lost[0]["id"].as_u64().unwrap()), "{lost}");
        room.sync();
        assert_ne!(x(&room.views[0]), theirs);
        assert_eq!(x(&room.views[0]), x(&room.views[1]));
    }

    #[test]
    fn a_layout_someone_is_changing_isnt_deleted() {
        for first in [0, 1] {
            let mut room = with_layouts();
            room.views[0].insert_shape("rect", false, [false; 2]);
            assert!(room.views[1].delete_layout(DESIGNS + 2));
            at_once(&mut room, first);
            // Whoever comes second hears of it.
            assert_eq!(room.views[1 - first].collab_lost().as_array().unwrap().len(), 1, "{first}");
            assert_eq!(room.views[0].slide(DESIGNS + 2).is_some(), first == 0);
            // Put back, a deletion is made after all.
            if first == 0 {
                let lost = &room.views[1].collab_lost()[0];
                assert_eq!((&lost["what"], &lost["restore"]), (&json!("layout"), &json!(true)));
                assert!(room.views[1].collab_restore(lost["id"].as_u64().unwrap()));
                room.sync();
                assert!(room.views.iter().all(|v| v.slide(DESIGNS + 2).is_none()));
            }
        }
    }

    #[test]
    fn changes_to_layouts_go_with_someone_elses_change_of_size() {
        for first in [0, 1] {
            // Made before it, and undone after it.
            let mut room = with_layouts();
            let was = designs(&room.views[0]);
            let id = room.views[0].insert_shape("rect", false, [false; 2]);
            room.views[0].move_frames(&mut office_engine::measure::FixedMeasurer::default(), &[id], 30.0, 30.0);
            assert!(room.views[0].add_layout(DESIGNS + 2, true));
            room.sync();
            assert!(room.views[1].set_size(6_096_000, 3_429_000, false));
            room.sync();
            assert!(room.views[0].undo() && room.views[0].undo() && room.views[0].undo());
            at_once(&mut room, first);
            assert!(room.views[1].undo());
            at_once(&mut room, first);
            assert_eq!(designs(&room.views[0]), was);
            // At the same time.
            room.views[0].set_active(DESIGNS + 2);
            room.views[0].insert_shape("ellipse", false, [false; 2]);
            assert!(room.views[0].add_layout(DESIGNS + 1, true));
            assert!(room.views[1].set_size(6_096_000, 3_429_000, false));
            at_once(&mut room, first);
            assert_eq!(room.views[0].collab_lost(), json!([]));
            let v = &room.views[0];
            let shape = v.slide(DESIGNS + 3).unwrap().frames.last().unwrap().shape.xfrm.clone().unwrap();
            assert!(shape.x.0 + shape.width.0 <= 6_096_000);
            let widths = |at: usize| v.slide(at).unwrap().frames.iter().filter_map(|f| f.shape.xfrm.as_ref()).map(|x| x.width.0).max();
            assert_eq!(widths(DESIGNS + 2), widths(DESIGNS + 1));
        }
    }

    #[test]
    fn new_and_deleted_layouts_go_with_someone_elses_change_of_size() {
        // The size is changed first, as a copy of a layout is on its way and a change to it waits.
        let mut room = with_layouts();
        room.views[0].insert_shape("rect", false, [false; 2]);
        room.sync();
        assert!(room.views[1].set_size(6_096_000, 3_429_000, false));
        room.send(1);
        assert!(room.views[0].add_layout(DESIGNS + 2, true));
        room.send(0);
        room.views[0].insert_shape("ellipse", false, [false; 2]);
        at_once(&mut room, 0);
        assert_eq!(room.views[0].collab_lost(), json!([]));
        assert_eq!(room.views[1].slide(DESIGNS + 3).unwrap().frames.len(), room.views[1].slide(DESIGNS + 2).unwrap().frames.len() + 1);
        // One changed and then deleted before it, and both undone after.
        let mut room = with_layouts();
        let was = designs(&room.views[0]);
        room.views[0].insert_shape("rect", false, [false; 2]);
        assert!(room.views[0].delete_layout(DESIGNS + 2));
        room.sync();
        assert!(room.views[1].set_size(6_096_000, 3_429_000, false));
        room.sync();
        assert!(room.views[0].undo() && room.views[0].undo());
        room.sync();
        assert!(room.views[1].undo());
        at_once(&mut room, 0);
        assert_eq!(designs(&room.views[0]), was);
    }

    #[test]
    fn a_layout_stays_shown_as_others_change_the_list() {
        let mut room = Room::new(&[&["One"], &["Two"]], 2);
        for v in &mut room.views {
            v.load_designs();
        }
        assert!(room.views[1].add_layout(DESIGNS + 1, true) && room.views[1].add_layout(DESIGNS + 2, true));
        room.sync();
        let shown = |v: &SlidesView| v.shown().and_then(|s| s.part.clone());
        room.views[0].set_active(DESIGNS + 2);
        let part = shown(&room.views[0]);
        room.views[1].move_layout(DESIGNS + 2, 0);
        room.sync();
        assert_eq!((room.views[0].sel.active, shown(&room.views[0])), (DESIGNS + 1, part.clone()));
        room.views[0].insert_shape("rect", false, [false; 2]);
        room.sync();
        room.views[1].move_layout(DESIGNS + 1, 2);
        room.sync();
        room.views[0].set_active(DESIGNS + 1);
        assert!(room.views[0].undo());
        assert_eq!(shown(&room.views[0]), part);
        // One made here, undone after another was deleted: still a layout.
        let last = room.views[0].design_infos().last().unwrap().index;
        room.views[0].set_active(last);
        assert!(room.views[0].add_layout(last, true));
        room.sync();
        let other = |d: &&super::super::designs::DesignInfo| !d.master && d.slides == 0 && d.index < last && Some(&d.id) != part.as_ref();
        let other = room.views[1].design_infos().iter().find(other).unwrap().index;
        assert!(room.views[1].delete_layout(other));
        room.sync();
        assert!(room.views[0].undo());
        assert!(room.views[0].sel.active >= DESIGNS && room.views[0].shown().is_some());
        room.sync();
        let at = room.views[0].design_index(part.as_deref().unwrap()).unwrap();
        room.views[0].set_active(DESIGNS + at);
        // Deleted, another one is shown, with nothing in it picked.
        room.sync();
        let at = room.views[1].design_index(part.as_deref().unwrap()).unwrap();
        assert!(room.views[1].delete_layout(DESIGNS + at));
        room.sync();
        let v = &room.views[0];
        assert!(v.sel.active >= DESIGNS && v.shown().is_some() && v.sel.frames.is_empty());
    }

    #[test]
    fn a_slide_brought_back_isnt_on_a_layout_deleted_since() {
        let mut room = Room::new(&[&["One"], &["Two"], &["Three"]], 2);
        assert!(room.views[0].add_layout(DESIGNS + 1, true));
        let part = room.views[0].slide(DESIGNS + 2).unwrap().part.clone().unwrap();
        room.views[0].set_active(2);
        room.views[0].apply_layout(&part);
        room.sync();
        room.views[0].delete_slides(&[2]);
        room.sync();
        room.views[1].set_active(0);
        room.views[1].insert_shape("rect", false, [false; 2]);
        assert!(room.views[1].delete_layout(DESIGNS + 2));
        room.sync();
        assert!(room.views[0].undo());
        let there = |v: &SlidesView| crate::template(&v.doc, v.slides()[2].layout.as_deref()).is_some();
        assert!(there(&room.views[0]));
        room.sync();
        room.agree();
        assert!(room.views.iter().all(there));
    }

    #[test]
    fn layouts_changed_at_once_are_the_same_on_every_copy() {
        let shape = |v: &mut SlidesView, at: usize| {
            v.set_active(super::super::DESIGNS + at);
            v.insert_shape("rect", false, [false; 2]);
        };
        for first in [0, 1] {
            let mut room = Room::new(&[&["One"], &["Two"]], 2);
            for v in &mut room.views {
                v.load_designs();
            }
            // On one layout, and a slide made on it.
            shape(&mut room.views[0], 1);
            shape(&mut room.views[1], 1);
            at_once(&mut room, first);
            assert_eq!(room.views[0].slide(super::super::DESIGNS + 1).unwrap().frames.len(), 2);
            // A new one, as the master changes, and a footer needs a place.
            assert!(room.views[0].add_layout(super::super::DESIGNS + 1, true));
            shape(&mut room.views[1], 0);
            at_once(&mut room, first);
            show(&mut room.views[0], 0, json!({ "number": true }));
            shape(&mut room.views[1], 2);
            at_once(&mut room, first);
            assert!(room.views[1].undo() && room.views[1].undo());
            room.sync();
            room.agree();
            assert_eq!(designs(&room.views[0]), designs(&room.views[1]));
            // Used by one as another deletes it: it stays.
            let part = room.views[0].slide(super::super::DESIGNS + 2).unwrap().part.clone().unwrap();
            room.views[0].set_active(0);
            room.views[0].apply_layout(&part);
            assert!(room.views[1].delete_layout(super::super::DESIGNS + 2));
            room.send(first);
            room.send(1 - first);
            room.sync();
            assert_eq!(designs(&room.views[0]), designs(&room.views[1]));
            assert!(room.views.iter().all(|v| crate::template(&v.doc, v.slides()[0].layout.as_deref()).is_some()), "first: {first}");
        }
    }

    #[test]
    fn undoing_a_move_leaves_the_sections_others_changed_since() {
        let is = |v: &SlidesView| sections(v).iter().map(|(n, c)| format!("{n} {c}")).collect::<Vec<_>>().join(", ");
        // A slide moved into a section, where someone then starts another.
        let mut room = one_section();
        room.views[0].add_section(2, Some("B"));
        let a = section_id(&room.views[0], "A");
        room.views[0].move_slide_to(2, 2, Some(&a));
        room.sync();
        room.views[1].add_section(2, Some("C"));
        room.sync();
        assert_eq!(is(&room.views[0]), "A 2, C 1, B 1");
        room.views[0].undo();
        room.sync();
        room.agree();
        assert_eq!(is(&room.views[1]), "A 2, C 1, B 1");
        // One moved past others, which can't go back and stay in the new section.
        let mut room = one_section();
        room.views[0].add_section(2, Some("B"));
        let a = section_id(&room.views[0], "A");
        room.views[0].move_slide_to(3, 2, Some(&a));
        room.sync();
        room.views[1].add_section(2, Some("C"));
        room.sync();
        room.views[0].undo();
        room.sync();
        // So it's B that's undone, and its slide goes to the one before.
        assert_eq!(room.agree(), ["One", "Two", "Four", "Three"]);
        assert_eq!(is(&room.views[1]), "A 2, C 2");
        // The same for one that would take the slides after it along.
        let mut room = one_section();
        room.views[0].move_slide(0, 3);
        room.sync();
        room.views[1].add_section(3, Some("B"));
        room.sync();
        room.views[0].undo();
        room.sync();
        assert_eq!(room.agree(), ["Two", "Three", "Four", "One"]);
        assert_eq!(is(&room.views[1]), "A 3, B 1");
        // And for a section started on a slide added since.
        let mut room = one_section();
        room.views[0].add_section(2, Some("B"));
        let a = section_id(&room.views[0], "A");
        room.views[0].move_slide_to(3, 2, Some(&a));
        room.sync();
        room.views[1].duplicate_slides(&[2]);
        room.views[1].add_section(3, Some("C"));
        room.sync();
        assert_eq!(is(&room.views[0]), "A 3, C 1, B 1");
        room.views[0].undo();
        room.sync();
        room.agree();
        assert!(is(&room.views[1]).contains("C 2"), "{}", is(&room.views[1]));
        // A deleted slide comes back though its section is gone.
        let mut room = one_section();
        room.views[0].add_section(2, Some("B"));
        room.views[0].delete_slides(&[3]);
        room.sync();
        let b = section_id(&room.views[1], "B");
        room.views[1].remove_section(&b, false);
        room.sync();
        assert!(room.views[0].undo());
        room.sync();
        assert_eq!(room.agree(), ["One", "Two", "Three", "Four"]);
        assert_eq!(is(&room.views[1]), "A 4");
        // A section moved, and another renamed.
        let mut room = one_section();
        room.views[0].add_section(3, Some("B"));
        let (a, b) = (section_id(&room.views[0], "A"), section_id(&room.views[0], "B"));
        room.views[0].move_section(&b, 0);
        room.sync();
        room.views[1].rename_section(&a, "Theirs");
        room.sync();
        assert!(room.views[0].undo());
        room.sync();
        assert_eq!(room.agree(), ["One", "Two", "Three", "Four"]);
        assert_eq!(is(&room.views[1]), "Theirs 3, B 1");
        assert!(room.views[0].redo());
        room.sync();
        assert_eq!(room.agree(), ["Four", "One", "Two", "Three"]);
        assert_eq!(is(&room.views[1]), "B 1, Theirs 3");
    }

    #[test]
    fn undoing_an_agents_removed_section_puts_its_slides_back() {
        let mut room = one_section();
        room.views[0].add_section(2, Some("B"));
        room.sync();
        room.views[0].collab_watch("c1");
        let (a, b) = (section_id(&room.views[1], "A"), section_id(&room.views[1], "B"));
        room.views[1].rename_section(&a, "Agent");
        room.views[1].remove_section(&b, false);
        room.sync();
        assert_eq!(undo_agent(&mut room).1, 0);
        assert_eq!(sections(&room.views[1]), [("A".to_string(), 2), ("B".to_string(), 2)]);
    }

    #[test]
    fn the_first_sections_started_at_once_both_keep_their_slides() {
        for first in [0, 1] {
            let mut room = Room::new(&[&["One"], &["Two"], &["Three"], &["Four"]], 2);
            room.views[0].add_section(0, Some("A"));
            room.views[1].add_section(3, Some("B"));
            at_once(&mut room, first);
            for v in &room.views {
                assert_eq!(sections(v), [("A".to_string(), 3), ("B".to_string(), 1)], "first: {first}");
            }
        }
    }

    #[test]
    fn two_sections_started_at_once_both_keep_their_slides() {
        for first in [0, 1] {
            let mut room = one_section();
            room.views[0].add_section(1, Some("B"));
            room.views[1].add_section(2, Some("C"));
            at_once(&mut room, first);
            for v in &room.views {
                assert_eq!(sections(v), [("A".to_string(), 1), ("B".to_string(), 1), ("C".to_string(), 2)], "first: {first}");
            }
        }
    }

    #[test]
    fn a_section_added_while_someone_undoes_a_slide_size_keeps_its_slides() {
        for first in [0, 1] {
            let mut room = Room::new(&[&["One"], &["Two"]], 2);
            narrower(&mut room.views[0]);
            room.sync();
            assert!(room.views[0].undo());
            room.views[1].add_section(1, Some("B"));
            at_once(&mut room, first);
            assert_eq!(sections(&room.views[0]), [("Default Section".to_string(), 1), ("B".to_string(), 1)]);
        }
    }

    #[test]
    fn an_agents_section_someone_renamed_keeps_its_slides() {
        let mut room = with_agent(&[&["One"], &["Two"]]);
        room.views[1].add_section(1, Some("Agent"));
        room.sync();
        let id = section_id(&room.views[0], "Agent");
        room.views[0].rename_section(&id, "Ours");
        room.sync();
        let (_, kept) = undo_agent(&mut room);
        assert_eq!((kept, sections(&room.views[1]).last().cloned()), (1, Some(("Ours".to_string(), 1))));
    }

    #[test]
    fn undoing_an_agents_sections_keeps_a_slide_someone_added_to_them() {
        let mut room = with_agent(&[&["One"], &["Two"], &["Three"]]);
        room.views[1].add_section(1, Some("Agent"));
        write(&mut room.views[1], 1, 0, "By the agent");
        room.sync();
        room.views[0].duplicate_slides(&[2]);
        room.sync();
        assert!(undo_agent(&mut room).0 > 0);
        assert_eq!(room.agree(), ["One", "Two", "Three", "Three"]);
        assert!(room.views.iter().all(|v| v.sections().is_empty()));
        assert!(room.views[0].undo());
        room.sync();
        assert_eq!(sections(&room.views[1]), [("Default Section".to_string(), 1), ("Agent".to_string(), 3)]);
    }

    #[test]
    fn undoing_an_agents_slide_size_leaves_others_footers_and_undo_alone() {
        let mut room = with_agent(&[&["Title", "Subtitle"], &["Two"]]);
        narrower(&mut room.views[1]);
        write(&mut room.views[1], 0, 0, "Agent Title");
        room.sync();
        type_in(&mut room.views[0], 0, 2, 11, "!");
        room.views[0].end_edit();
        room.sync();
        show(&mut room.views[0], 0, json!({ "number": true }));
        room.sync();
        // And once more, with the number's place there.
        assert!(room.views[1].set_size(6_858_000, 9_144_000, false));
        room.sync();
        assert!(undo_agent(&mut room).0 > 0);
        for v in &room.views {
            let s = &v.slides()[0];
            assert_eq!(sized(v).0, 12_192_000);
            assert!(crate::resolve_xfrm(&v.doc, s, s.frames.last().unwrap()).is_some());
        }
        assert_eq!(room.agree()[0].split('\n').next(), Some("Title!"));
        // The undo of the agent's, the number, and then the typing.
        for _ in 0..3 {
            assert!(room.views[0].undo());
        }
        room.sync();
        assert!(!room.agree()[0].contains('!'), "{:?}", room.agree());
    }

    #[test]
    fn undoing_a_slide_size_restores_small_text_beside_what_someone_changed() {
        let mut room = Room::new(&[&["Small", "Body"]], 2);
        let size = |v: &SlidesView| v.slides()[0].frames[0].paragraphs()[0].runs().next().unwrap().props.size.unwrap().points();
        room.views[0].select_frames(vec![2]);
        room.views[0].text_style(&serde_json::from_value(json!({ "fontSize": 8 })).unwrap());
        room.sync();
        assert!(room.views[0].set_size(914_400, 914_400, false));
        room.sync();
        assert_eq!(size(&room.views[1]), 1.0);
        write(&mut room.views[1], 0, 1, "Changed");
        room.send(1);
        assert!(room.views[0].undo());
        room.sync();
        assert_eq!(room.agree(), ["Small\nChanged"]);
        assert_eq!(size(&room.views[1]), 8.0);
    }

    /// 16:9 to 4:3.
    fn narrower(v: &mut SlidesView) {
        assert!(v.set_size(9_144_000, 6_858_000, false));
    }

    /// The slide size, and the first text box's place and size on slide 0.
    fn sized(v: &SlidesView) -> (i64, Xfrm) {
        (v.slide_size().width.0, v.slides()[0].frames[0].shape.xfrm.clone().unwrap())
    }

    #[test]
    fn a_new_slide_size_keeps_what_others_did_at_the_same_moment() {
        for resize_first in [true, false] {
            let mut room = Room::new(&[&["Same"], &["Other"]], 3);
            narrower(&mut room.views[0]);
            type_in(&mut room.views[1], 0, 2, 4, "!");
            room.views[2].set_active(1);
            room.views[2].insert_shape("rect", false, [false; 2]);
            room.views[2].collab_stage();
            room.views[2].add_slide(1, None);
            for i in if resize_first { [0, 1, 2] } else { [2, 1, 0] } {
                room.send(i);
            }
            room.sync();
            assert_eq!(room.agree(), ["Same!", "Other\n", ""], "resize first: {resize_first}");
            let (width, at) = sized(&room.views[0]);
            assert_eq!((width, at.width.0), (9_144_000, 4_114_800));
            // The new shape was in the middle of the slide, and still is.
            for v in &room.views {
                assert_eq!(v.slides(), room.views[0].slides());
                let shape = v.slides()[1].frames[1].shape.xfrm.clone().unwrap();
                assert_eq!(shape.x.0 + shape.width.0 / 2, 9_144_000 / 2);
                assert!(v.collab_lost().as_array().unwrap().is_empty());
            }
            // Undo takes back the size, and leaves the typing.
            assert!(room.views[0].undo());
            room.sync();
            assert_eq!(room.agree(), ["Same!", "Other\n", ""]);
            let (width, at) = sized(&room.views[2]);
            assert_eq!((width, at.width.0, at.x.0), (12_192_000, 5_486_400, 914_400));
            assert!(room.views[0].redo());
            room.sync();
            room.agree();
            assert_eq!(sized(&room.views[1]).0, 9_144_000);
        }
    }

    #[test]
    fn of_two_slide_sizes_picked_at_once_the_first_counts() {
        let mut room = Room::new(&[&["Same"]], 2);
        narrower(&mut room.views[0]);
        assert!(room.views[1].set_size(7_772_400, 10_058_400, false));
        room.send(0);
        room.sync();
        room.agree();
        assert_eq!(sized(&room.views[1]).0, 9_144_000);
        let lost = room.views[1].collab_lost();
        assert_eq!((lost[0]["what"].as_str(), lost[0]["restore"].as_bool()), (Some("size"), Some(true)));
        assert!(room.views[1].collab_restore(lost[0]["id"].as_u64().unwrap()));
        room.sync();
        assert_eq!(room.agree(), ["Same"]);
        assert_eq!(sized(&room.views[0]), sized(&room.views[1]));
        assert_eq!(sized(&room.views[0]).0, 7_772_400);
    }

    #[test]
    fn undoing_an_agents_slide_size_keeps_what_someone_typed_since() {
        let mut room = Room::new(&[&["Same"], &["Other"]], 2);
        room.views[0].collab_watch("c1");
        narrower(&mut room.views[1]);
        type_in(&mut room.views[1], 1, 2, 0, "By the agent ");
        room.sync();
        type_in(&mut room.views[0], 0, 2, 4, "!");
        room.sync();
        let r = room.views[0].collab_undo("c1", 0, false);
        assert!(r.changed > 0);
        room.sync();
        assert_eq!(room.agree(), ["Same!", "Other"]);
        for v in &room.views {
            let (width, at) = sized(v);
            assert_eq!((width, at.width.0, at.x.0), (12_192_000, 5_486_400, 914_400));
        }
        assert!(room.views[0].undo());
        room.sync();
        assert_eq!(room.agree(), ["Same!", "By the agent Other"]);
        assert_eq!(sized(&room.views[1]).0, 9_144_000);
    }

    #[test]
    fn footers_reach_every_copy_with_their_places() {
        let mut room = Room::new(&[&["One"], &["Two"]], 2);
        let show = |json: Value| serde_json::from_value::<super::super::Footers>(json).unwrap();
        room.views[0].set_footers(&[0, 1], &show(json!({ "number": true })));
        room.views[1].set_footers(&[1], &show(json!({ "footer": "Draft" })));
        room.sync();
        {
            let mut lines: Vec<String> = room.agree()[1].split('\n').map(str::to_string).collect();
            lines.sort();
            assert_eq!(lines, ["", "Draft", "Two"]);
        }
        for v in &mut room.views {
            let v = SlidesView::open(&v.save().unwrap()).unwrap();
            for f in &v.slides()[1].frames[1..] {
                assert!(crate::resolve_xfrm(&v.doc, &v.slides()[1], f).is_some(), "{} has a place", f.name);
            }
        }
        room.views[1].add_slide(1, None);
        room.sync();
        room.agree();
        assert!(super::super::footers::shown(&room.views[0].slides()[2]).number);
    }

    #[test]
    fn a_box_moved_while_its_text_goes_in_columns_does_both() {
        let mut room = Room::new(&[&["One"]], 2);
        let id = room.views[0].slides()[0].frames[0].id;
        room.views[0].select_frames(vec![id]);
        room.views[0].set_columns(Some(2), None);
        room.views[1].move_frames(&mut office_engine::measure::FixedMeasurer::default(), &[id], 50.0, 20.0);
        room.sync();
        room.agree();
        let f = room.views[1].slides()[0].frames[0].clone();
        let pr = f.content.clone();
        let FrameContent::Shape { text: Some(body), .. } = pr else { panic!() };
        assert_eq!(body.origin.get().unwrap().child(ns::A, "bodyPr").unwrap().attr("numCol"), Some("2"));
        assert_eq!(f.shape.xfrm.unwrap().x, Emu::from_inches(1.0) + super::super::commands::px_emu(50.0));
        // And going back takes only the columns.
        assert!(room.views[0].undo());
        room.sync();
        room.agree();
        assert_eq!(
            room.views[1].slides()[0].frames[0].shape.xfrm.clone().unwrap().x,
            Emu::from_inches(1.0) + super::super::commands::px_emu(50.0)
        );
    }
}
