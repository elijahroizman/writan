//! A presentation shared with other copies (see `office_engine::collab`).
//!
//! Steps go as what a change replaced — a slide, a slide's notes, or the whole list of slides —
//! by fingerprint, and what replaced it. A slide changed while another copy added or moved
//! slides is found by looking for the nearest slide with the fingerprint.
//!
//! When another copy changed the same slide first, the two changes merge ([`merge_slide`]):
//! frames by id, so two people editing different shapes both keep their changes, and text
//! typed in one shape by both merges by paragraph. Two copies changing the list of slides at
//! once merge the same way, slides by part. What can't merge is dropped, and the copy that
//! made it can put it back ([`SlidesView::collab_restore`]).
//!
//! Some changes touch the layer's own tables, outside the undo steps: duplicating a slide also
//! copies its speaker notes, which live by slide part name. They're sent along with the change
//! (`extra`), and doing it again is a no-op where it's been done.

use std::collections::{HashMap, HashSet};

use office_core::drawing::Xfrm;
use office_core::model::{Document, Frame, FrameContent, Paragraph, Slide};
use office_core::units::Emu;
use office_engine::collab::{self, fingerprint, send_content, take_content, Back, Lost, Replica, Shared, Stays};
use office_engine::merge;
use office_engine::trail::Trail;
use serde_json::{json, Value};

use super::{SStep, Sel, SlidesView};

impl SStep {
    /// The step that takes the change back.
    pub(crate) fn inverse(&self) -> SStep {
        match self {
            SStep::Slide { index, before, after } => SStep::Slide { index: *index, before: after.clone(), after: before.clone() },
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

    pub fn collab_receive(&mut self, op: &Value) -> bool {
        let changed = collab::receive(self, op);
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
    /// `[{ id, what, slide, restore }]`. `what` is `slide`, `notes` or `slides` (the list of
    /// them), `slide` the number of the slide it was on, and `restore` whether
    /// [`SlidesView::collab_restore`] can put it back.
    pub fn collab_lost(&self) -> Value {
        let Some(r) = &self.replica else { return json!([]) };
        let lost = r.lost().map(|l| {
            let since = r.applied_since(l);
            let at = |index: usize| since.as_deref().and_then(|s| moved(index, s)).filter(|&i| i < self.slides().len());
            let (what, slide) = match l.steps.first() {
                Some(SStep::Slide { index, before, .. }) => ("slide", self.lost_slide(before, *index, &at)),
                Some(SStep::Notes { index, part, named, .. }) => ("notes", self.notes_slide(part, *named, *index, &at)),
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
                _ => steps.push(step.clone()),
            }
        }
        let mut out = Vec::new();
        for step in &steps {
            out.push(match step {
                SStep::Slide { index, before, after } => {
                    let at = self.lost_slide(before, *index, &at)?;
                    let live = self.slides()[at].clone();
                    let merged = merge_slide(before, &live, after, true)?;
                    SStep::Slide { index: at, before: Box::new(live), after: Box::new(merged) }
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
    }

    pub fn recovery_take(&mut self) -> collab::JournalTake {
        collab::journal_take(self)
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
    /// `mixed` is whether someone else has changed something since.
    pub(crate) fn shared_replay(&mut self, steps: Vec<SStep>, whole: bool, mixed: bool) -> Vec<SStep> {
        self.mixed = mixed;
        let collab::Replayed { done, stays } = collab::replay(self, &steps, whole);
        if stays {
            self.undo_stays = self.undo_stays.max(if done.is_empty() { Stays::All } else { Stays::Some });
        }
        self.shared_made(&done);
        done
    }

    /// A seed for naming new slide parts, when shared: this copy's name, so another copy's part
    /// names can't collide with it (see `crate::free_part_in`).
    pub(crate) fn new_part_seed(&self) -> Option<String> {
        self.replica.as_ref().map(|r| format!("new-{}", r.tag()))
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
        let before = step["before"].as_str()?;
        // Found where it was, unless another copy changed only its markup first (which the
        // fingerprint leaves out): then it merges below like any other change.
        let marked = |at: usize| {
            let live = &self.slides()[at];
            since.into_iter().flatten().any(|(own, s)| {
                let slides: &[Slide] = match (own, s) {
                    (false, SStep::Slide { before: b, .. }) => std::slice::from_ref(&**b),
                    (false, SStep::Deck { before: b, .. }) => b,
                    (true, SStep::Slide { after: a, .. }) => std::slice::from_ref(&**a),
                    (true, SStep::Deck { after: a, .. }) => a,
                    _ => &[],
                };
                slides.iter().any(|s| s.part == live.part && fingerprint(s) == before && !merge::same(s, live))
            })
        };
        let (at, after) = match self.slide_at(index, before).filter(|&at| !marked(at)) {
            Some(at) => {
                let live = &self.slides()[at];
                (at, take_content(live, &step["after"])?)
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
                        _ => None,
                    })
                    .or_else(|| {
                        since.iter().find_map(|(own, s)| match s {
                            // Another copy's step: what the slide was before it.
                            SStep::Slide { before: b, .. } if !own => Some(&**b).filter(|x| fingerprint(*x) == before).cloned(),
                            SStep::Deck { before: b, .. } if !own => b.iter().find(|x| fingerprint(*x) == before).cloned(),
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
                let theirs: Slide = take_content(&base, &step["after"])?;
                (at, merge_slide(&base, &self.slides()[at], &theirs, false)?)
            }
        };
        Some(self.put_slide(at, after))
    }

    /// The slide that `was`, which undoing or redoing makes `to`, is now: by its part, or the one at
    /// `index` when nobody else has changed anything since. Otherwise one without a part is told by
    /// what it takes back being on it, if only one slide has that: a copy can't be told apart. It may
    /// have got a part since, so any slide counts, but for one with a part that's as `to` has it.
    fn slide_with(&self, was: &Slide, to: &Slide, index: usize) -> Option<usize> {
        if was.part.is_some() || !self.mixed {
            return self.slide_of(was, index);
        }
        let mine: Vec<&Frame> = was.frames.iter().filter(|f| !to.frames.iter().any(|t| merge::same(t, *f))).collect();
        let on = |s: &Slide, f: &&Frame| s.frames.iter().any(|l| l.id == f.id && related(f, l));
        let could = |s: &Slide| match mine.as_slice() {
            // It only puts something on it, or changes the slide itself: any with something it had.
            [] => merge::same(s, was) || was.frames.iter().any(|f| on(s, &f)),
            mine => mine.iter().all(|f| on(s, f)),
        };
        let back: Vec<&Frame> = to.frames.iter().filter(|f| !was.frames.iter().any(|w| merge::same(w, *f))).collect();
        let undone = |s: &Slide| !back.is_empty() && back.iter().all(|f| s.frames.iter().any(|l| merge::same(l, *f)));
        let could = |s: &Slide| could(s) && (s.part.is_none() || !undone(s));
        let mut found = self.slides().iter().enumerate().filter(|(_, s)| could(s)).map(|(i, _)| i);
        found.next().filter(|_| found.next().is_none())
    }

    /// Makes slide `at` be `after`, as a step.
    fn put_slide(&mut self, at: usize, after: Slide) -> SStep {
        let live = self.slides()[at].clone();
        if super::commands::slide_meta_changed(&live, &after) {
            self.slides_meta_ver += 1;
        }
        self.slides_mut()[at] = after.clone();
        self.touch(at);
        SStep::Slide { index: at, before: Box::new(live), after: Box::new(after) }
    }

    /// Undoes or redoes with `step`, whose notes or list of slides someone changed since:
    /// the two changes merge, as two at once do.
    fn merge_back(&mut self, step: &SStep) -> Back<SStep> {
        match step {
            SStep::Deck { before, after } => {
                let live = self.slides();
                match undo_deck(before, live, after) {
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
        // What the slides were before other copies' steps: this copy's own last deck step, or
        // else all of the others' steps taken back, last first.
        let own_base = since.and_then(|s| {
            s.iter().rev().find_map(|(own, step)| match step {
                SStep::Deck { after: a, .. } if *own && fingerprint(a) == fp => Some(a.clone()),
                _ => None,
            })
        });
        let rebuilt = since.filter(|s| !s.iter().any(|(own, _)| *own)).map(|since| {
            let mut base = before.clone();
            for (_, s) in since.iter().rev() {
                match s {
                    SStep::Deck { before: b, .. } => base = b.clone(),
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
            let theirs: Vec<Slide> = take_content(&base, &step["after"])?;
            merge_deck(&base, &before, &theirs, false)?
        } else if fingerprint(&before) == fp {
            take_content(&before, &step["after"])?
        } else {
            // Someone changed the slides first: merged by part, if what they were is known. That's
            // a list of slides a step moved past had before or after it (this copy's own earlier
            // change, say), or the slides now with the others' steps taken back, last first,
            // until they match.
            let since = since?;
            let exact = own_base.or_else(|| {
                since.iter().find_map(|(own, s)| match s {
                    SStep::Deck { before: b, .. } if !own && fingerprint(b) == fp => Some(b.clone()),
                    _ => None,
                })
            });
            let mut base = exact.clone().unwrap_or_else(|| before.clone());
            let mut found = exact.is_some();
            for (own, s) in since.iter().rev().filter(|_| !found) {
                if *own {
                    continue;
                }
                match s {
                    SStep::Deck { before: b, .. } => base = b.clone(),
                    SStep::Slide { index, before: b, .. } if *index < base.len() => base[*index] = (**b).clone(),
                    _ => {}
                }
                if fingerprint(&base) == fp {
                    found = true;
                    break;
                }
            }
            found.then_some(())?;
            let theirs: Vec<Slide> = take_content(&base, &step["after"])?;
            merge_deck(&base, &before, &theirs, false)?
        };
        if after.is_empty() {
            return None;
        }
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
        let part = self.slides().get(at).and_then(|s| s.part.clone());
        self.touch(at);
        self.slides_meta_ver += 1;
        Some(SStep::Notes { index: at, before: live, after, part, named })
    }
}

impl Shared for SlidesView {
    type Step = SStep;
    type Mark = Sel;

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
            SStep::Slide { index, before, after } => json!({
                "k": "slide",
                "index": index,
                "before": fingerprint(&**before),
                "after": send_content(&**before, &**after),
            }),
            SStep::Deck { before, after } => json!({
                "k": "deck",
                "before": fingerprint(before),
                "after": send_content(before, after),
            }),
            SStep::Notes { index, before, after, part, named } => json!({
                "k": "notes",
                "index": index,
                "part": (!named).then_some(part.as_deref()).flatten(),
                "before": fingerprint(before),
                "after": send_content(before, after),
            }),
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
            let Some(at) = self.slide_with(before, after, *index) else { return Back::Stays };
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
        let sent = self.send_step(step);
        match self.take_step(&sent, None) {
            Some(done) => Back::Done(done),
            None if whole => Back::Stays,
            None => self.merge_back(step),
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

    fn history_past(&mut self, _others: &[SStep], _own: &[SStep]) {
        // Slides are found by their part, wherever they are.
        self.history.others_changed();
    }

    fn revert_step(&mut self, step: &SStep) {
        self.apply(step, true);
    }

    fn mark(&self) -> Sel {
        self.sel.clone()
    }

    fn restore(&mut self, mark: Sel, through: &[SStep]) {
        let mut sel = mark;
        for step in through {
            // Keep the selection on the same slide when slides were added or removed before it.
            if let SStep::Deck { before, after } = step {
                if let Some(was) = before.get(sel.active) {
                    sel.active =
                        after.iter().position(|s| if was.part.is_some() { s.part == was.part } else { s == was }).unwrap_or(sel.active);
                }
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

/// Merges two changes to one slide. Its own settings merge as a whole and its frames by id,
/// each frame as a whole except the text in a shape, which merges paragraph by paragraph. Frames
/// both copies added under the same id stay apart: theirs gets a new id.
pub(crate) fn merge_slide(base: &Slide, ours: &Slide, theirs: &Slide, prefer: bool) -> Option<Slide> {
    let bare = |s: &Slide| Slide { frames: Vec::new(), ..s.clone() };
    let meta = merge::pick(&bare(base), &bare(ours), &bare(theirs), prefer)?;
    let theirs_frames = apart(base, ours, theirs);
    let frames = merge::keyed(&base.frames, &ours.frames, &theirs_frames, |f| f.id, |b, o, t| merge_frame(b, o, t, prefer), prefer)?;
    Some(Slide { frames, ..meta })
}

/// Theirs' frames, with a new id for each one added under an id ours also added a frame under.
fn apart(base: &Slide, ours: &Slide, theirs: &Slide) -> Vec<Frame> {
    let old: HashSet<u32> = base.frames.iter().map(|f| f.id).collect();
    let ours_new: HashMap<u32, &Frame> = ours.frames.iter().filter(|f| !old.contains(&f.id)).map(|f| (f.id, f)).collect();
    let mut next = [base, ours, theirs].iter().map(|s| super::free_id(&s.frames)).max().unwrap_or(2);
    theirs
        .frames
        .iter()
        .map(|f| {
            let mut f = f.clone();
            if !old.contains(&f.id) && ours_new.get(&f.id).is_some_and(|o| !merge::same(*o, &f)) {
                if f.name == format!("Shape {}", f.id) {
                    f.name = format!("Shape {next}");
                }
                f.id = next;
                next += 1;
            }
            f
        })
        .collect()
}

/// Merges two changes to one frame: whole, or the text in a shape by paragraph when that's all
/// both changed and neither added or removed paragraphs.
fn merge_frame(base: &Frame, ours: &Frame, theirs: &Frame, prefer: bool) -> Option<Frame> {
    if let Some(f) = merge::pick(base, ours, theirs, false) {
        return Some(f);
    }
    let paras = |f: &Frame| match &f.content {
        FrameContent::Shape { text: Some(t), .. } => Some(t.paragraphs.clone()),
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
        let (b0, mut o0, mut t0) = (bare(base), bare(ours), bare(theirs));
        // Typing can resize a box (`autofit`), and that's no reason to lose it: both changes to its
        // place and size count.
        if b != o || b != t {
            if let Some(x) = place_of_both(&b0, &o0, &t0) {
                (o0.shape.xfrm, t0.shape.xfrm) = (Some(x.clone()), Some(x));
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

/// Where a frame is with two changes to its place and size, when both changed only those.
fn place_of_both(base: &Frame, ours: &Frame, theirs: &Frame) -> Option<Xfrm> {
    let (b, o, t) = (base.shape.xfrm.as_ref()?, ours.shape.xfrm.as_ref()?, theirs.shape.xfrm.as_ref()?);
    if o == b || t == b || o == t {
        return None;
    }
    let both = |v: fn(&Xfrm) -> Emu| Emu(v(o).0 + v(t).0 - v(b).0);
    let sized = |v: fn(&Xfrm) -> Emu| Emu(both(v).0.max(1));
    // Only one can have turned or flipped it.
    let turned = |x: &Xfrm| Xfrm { x: b.x, y: b.y, width: b.width, height: b.height, ..x.clone() } != *b;
    let rest = match (turned(o), turned(t)) {
        (true, true) => return None,
        (true, false) => o,
        _ => t,
    };
    Some(Xfrm { x: both(|x| x.x), y: both(|x| x.y), width: sized(|x| x.width), height: sized(|x| x.height), ..rest.clone() })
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

/// Whether `now` can be what became of `was`, a frame: the same, or with some of its text left.
fn related(was: &Frame, now: &Frame) -> bool {
    let paras = |f: &Frame| -> Vec<Paragraph> { f.paragraphs().into_iter().filter(|p| !p.plain_text().is_empty()).cloned().collect() };
    merge::same(was, now) || paras(was).iter().any(|w| paras(now).iter().any(|n| merge::shares_text(w, n)))
}

/// Merges undoing a change to the list of slides, from `base` to `theirs`, with what the list is
/// now. As [`merge_deck`] does, but slides without a part, as new ones have none, are told by what's
/// on them.
fn undo_deck(base: &[Slide], ours: &[Slide], theirs: &[Slide]) -> Option<Vec<Slide>> {
    // By its part, by being the same, or by something on it.
    fn test(how: usize, b: &Slide, s: &Slide) -> bool {
        match how {
            0 => b.part.is_some() && b.part == s.part,
            1 => b.part.is_none() && merge::same(b, s),
            _ => {
                b.part.is_none() && b.layout == s.layout && b.frames.iter().any(|f| s.frames.iter().any(|g| f.id == g.id && related(f, g)))
            }
        }
    }
    // Which slide of `base` each of `list` is, if any.
    fn find(base: &[Slide], list: &[Slide]) -> Vec<Option<usize>> {
        let mut out: Vec<Option<usize>> = vec![None; list.len()];
        for how in 0..3 {
            for (i, s) in list.iter().enumerate() {
                if out[i].is_none() {
                    out[i] = (0..base.len()).find(|k| !out.contains(&Some(*k)) && test(how, &base[*k], s));
                }
            }
        }
        out
    }
    // One without a part that it takes out or changes has to be the only one it could be, or one of as
    // many as there were: any other can be someone's copy. It may have got a part since.
    let new = |s: &Slide| s.part.is_none() || !base.iter().any(|b| b.part == s.part);
    let like = |list: &[Slide], b: &Slide| list.iter().filter(|s| new(s) && (0..3).any(|how| test(how, b, s))).count();
    let kept = |b: &Slide| theirs.iter().any(|t| merge::same(t, b));
    if base.iter().filter(|b| b.part.is_none() && !kept(b)).any(|b| ![0, like(base, b)].contains(&like(ours, b))) {
        return None;
    }
    let with = |list: &[Slide], key: &dyn Fn(usize) -> String| -> Vec<(String, Slide)> {
        list.iter().enumerate().map(|(i, s)| (key(i), s.clone())).collect()
    };
    let (now, undone, there) = (find(base, ours), find(base, theirs), find(ours, theirs));
    let now_key = |i: usize| now[i].map_or_else(|| format!("now {i}"), |k| format!("base {k}"));
    let base_keyed = with(base, &|k| format!("base {k}"));
    let ours_keyed = with(ours, &now_key);
    // One it puts back may be there already, when the change that took it out was lost.
    let theirs_keyed = with(theirs, &|i| match (undone[i], there[i]) {
        (Some(k), _) => format!("base {k}"),
        (None, Some(o)) if now[o].is_none() => now_key(o),
        _ => format!("undone {i}"),
    });
    let item = |b: &(String, Slide), o: &(String, Slide), t: &(String, Slide)| Some((b.0.clone(), merge_slide(&b.1, &o.1, &t.1, false)?));
    let merged = merge::keyed(&base_keyed, &ours_keyed, &theirs_keyed, |s| s.0.clone(), item, false)?;
    (!merged.is_empty()).then(|| merged.into_iter().map(|s| s.1).collect())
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
    fn others_see_the_frames_picked_and_the_caret_in_text() {
        let mut host = office_engine::measure::FixedMeasurer::default();
        let mut room = Room::new(&[&["Hello world", "Below"], &["Second"]], 2);
        room.views[1].set_active(0);
        room.views[1].select_frames(vec![3]);
        let presence = room.views[1].collab_presence();
        let seen = room.views[0].remote_overlay(&mut host, &presence);
        let own = room.views[1].selected_boxes(&mut host);
        assert_eq!(seen.boxes.len(), 1);
        assert_eq!((seen.boxes[0].id.as_str(), seen.boxes[0].x, seen.boxes[0].y), ("3", own[0].1.x, own[0].1.y));
        assert!(seen.text.is_none());

        // Editing text: the caret or selection shows where it does on that copy.
        assert!(room.views[1].select_text(2, Selection { anchor: Pos::new(Path::top(0), 2), focus: Pos::new(Path::top(0), 7) }));
        let presence = room.views[1].collab_presence();
        let own = room.views[1].text_overlay(&mut host).unwrap();
        let seen = room.views[0].remote_overlay(&mut host, &serde_json::from_str(&presence.to_string()).unwrap());
        let text = seen.text.unwrap();
        assert_eq!((text.frame.as_str(), text.rects.clone()), ("2", own.rects));
        assert!(!text.rects.is_empty());

        // Someone on another slide isn't drawn on this one.
        room.views[1].set_active(1);
        let presence = room.views[1].collab_presence();
        let seen = room.views[0].remote_overlay(&mut host, &presence);
        assert!(seen.boxes.is_empty() && seen.text.is_none());
        room.views[0].set_active(1);
        assert_eq!(room.views[0].remote_overlay(&mut host, &presence).boxes.len(), 0);
        assert_eq!(presence["slide"], json!(room.views[0].slide_id(1)));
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
    fn edits_to_different_slides_both_survive() {
        let mut room = Room::new(&[&["One"], &["Two"]], 2);
        type_in(&mut room.views[0], 0, 2, 3, "!");
        type_in(&mut room.views[1], 1, 2, 3, "~");
        room.sync();
        assert_eq!(room.agree(), ["One!", "Two~"]);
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

    #[test]
    fn a_box_that_grows_in_a_group_is_the_same_for_everyone() {
        let mut host = office_engine::measure::FixedMeasurer::default();
        let mut room = Room::new(&[&["One", "Two", "Apart"]], 2);
        room.views.iter_mut().for_each(fit_first);
        room.views[0].select_frames(vec![2, 3]);
        room.views[0].group(&mut host);
        room.sync();
        let grow = |v: &mut SlidesView, host: &mut office_engine::measure::FixedMeasurer, id: u32, text: &str| {
            assert!(v.replace_text(id, Pos::new(Path::top(0), 0), Pos::new(Path::top(0), 0), text));
            v.fit_text(host);
        };
        let height = |v: &SlidesView, id: u32| v.frame(id).unwrap().shape.xfrm.as_ref().unwrap().height.0;
        let group = room.views[0].slides()[0].frames.iter().find(|f| matches!(f.content, FrameContent::Group { .. })).unwrap().id;
        let was = height(&room.views[0], group);
        // One in the group, the other beside it: both count.
        grow(&mut room.views[0], &mut host, 2, &"more ".repeat(120));
        type_in(&mut room.views[1], 0, 4, 0, "Far ");
        let tall = height(&room.views[0], group);
        assert!(tall > was);
        room.sync();
        assert!(room.agree()[0].contains("Far Apart") && room.agree()[0].contains("more more"));
        assert_eq!((height(&room.views[0], group), height(&room.views[1], group)), (tall, tall));
        // Both in the group: as ever, a group is one thing, and whoever's change is lost is told.
        grow(&mut room.views[0], &mut host, 2, &"again ".repeat(80));
        grow(&mut room.views[1], &mut host, 3, "Second ");
        room.sync();
        room.agree();
        assert!(merge::same(&room.views[0].slides()[0], &room.views[1].slides()[0]));
        assert!(room.views.iter().any(|v| v.collab_lost() != json!([])));
        // Taking it back takes the group's size back with it.
        assert!(room.views[0].undo());
        room.sync();
        room.agree();
        assert_eq!((height(&room.views[0], group), height(&room.views[1], group)), (tall, tall));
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
    fn adding_a_slide_while_someone_types_on_one_keeps_both_either_way() {
        for first in [0, 1] {
            let mut room = Room::new(&[&["One"], &["Two"]], 2);
            type_in(&mut room.views[0], 0, 2, 3, "!");
            room.views[1].add_slide(1, None);
            room.send(first);
            room.send(1 - first);
            room.sync();
            let texts = room.agree();
            assert_eq!(texts.len(), 3, "{texts:?}");
            assert_eq!(texts[0], "One!");
            assert_eq!(room.views[1].collab_lost(), json!([]));
        }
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

    fn notes_of(v: &SlidesView) -> Vec<String> {
        (0..v.slides().len()).map(|i| crate::notes(&v.doc, i).iter().map(|p| p.plain_text()).collect::<Vec<_>>().join("\n")).collect()
    }

    #[test]
    fn notes_waiting_behind_an_added_slide_stay_on_their_slide() {
        let mut room = Room::new(&[&["One"], &["Two"], &["Three"]], 2);
        room.views[1].add_slide(0, None);
        room.send(1);
        room.views[1].set_notes(2, "note for Two");
        room.views[0].move_slide(2, 0);
        room.send(0);
        room.reorder();
        room.sync();
        let texts = room.agree();
        let two = texts.iter().position(|t| t == "Two").unwrap();
        assert_eq!(notes_of(&room.views[0])[two], "note for Two");
        assert_eq!(notes_of(&room.views[0]).iter().filter(|n| !n.is_empty()).count(), 1);
    }

    #[test]
    fn lost_notes_behind_an_added_slide_go_back_on_their_slide() {
        let mut room = Room::new(&[&["One"], &["Two"], &["Three"]], 2);
        room.views[1].add_slide(0, None);
        room.send(1);
        room.views[1].set_notes(2, "mine");
        room.views[0].set_notes(1, "theirs");
        room.send(0);
        room.reorder();
        room.sync();
        let texts = room.agree();
        let two = texts.iter().position(|t| t == "Two").unwrap();
        assert_eq!(room.views[1].collab_lost()[0]["slide"], two + 1);
        assert!(room.views[1].collab_restore(1));
        room.sync();
        room.agree();
        assert_eq!(notes_of(&room.views[0])[two], "mine");
    }

    #[test]
    fn a_slide_added_behind_another_still_counts_when_someone_adds_one_first() {
        let mut room = Room::new(&[&["One"], &["Two"]], 2);
        room.views[1].add_slide(1, None);
        room.send(1);
        room.views[1].add_slide(2, None);
        room.views[0].add_slide(0, None);
        room.send(0);
        room.reorder();
        room.sync();
        assert_eq!(room.agree().len(), 5);
        assert_eq!(room.views[1].collab_lost(), json!([]));
    }

    #[test]
    fn notes_lost_keystroke_by_keystroke_can_go_back() {
        let mut room = Room::new(&[&["One"]], 2);
        room.views[1].set_notes(0, "a");
        room.send(1);
        room.views[1].set_notes(0, "ab");
        room.views[0].set_notes(0, "x");
        room.send(0);
        room.reorder();
        room.sync();
        room.agree();
        assert_eq!(room.views[1].collab_lost()[0]["restore"], true);
        assert!(room.views[1].collab_restore(1));
        room.sync();
        room.agree();
        assert_eq!(notes_of(&room.views[0])[0], "ab");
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

    #[test]
    fn undo_takes_back_only_your_change_where_it_is_now() {
        let mut room = Room::new(&[&["One"], &["Two"]], 2);
        type_in(&mut room.views[0], 0, 2, 3, " more");
        room.sync();
        room.views[1].add_slide(0, None);
        room.views[1].move_slide(1, 0);
        room.sync();
        assert_eq!(room.agree()[1..], ["One more", "Two"]);
        assert!(room.views[0].undo());
        room.sync();
        assert_eq!(room.agree()[1..], ["One", "Two"]);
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

    #[test]
    fn notes_reach_the_other_copy() {
        let mut room = Room::new(&[&["One"], &["Two"]], 2);
        room.views[0].set_notes(1, "Remember the demo");
        room.sync();
        room.agree();
        let notes = |v: &SlidesView| crate::notes(&v.doc, 1).iter().map(|p| p.plain_text()).collect::<Vec<_>>();
        assert_eq!(notes(&room.views[1]), ["Remember the demo"]);
    }

    #[test]
    fn a_partless_slide_names_its_part_the_same_on_every_copy() {
        let mut room = Room::new(&[&["One"]], 2);
        // Deleting the only slide leaves a blank one, which has no part name until it needs one.
        room.views[0].delete_slides(&[0]);
        room.sync();
        assert!(room.views[0].slides()[0].part.is_none());
        room.views[0].set_notes(0, "First notes");
        room.sync();
        room.agree();
        assert!(room.views[1].slides()[0].part.is_some());
    }

    #[test]
    fn a_duplicated_slide_keeps_its_notes() {
        let mut room = Room::new(&[&["One"], &["Two"]], 2);
        room.views[0].set_notes(0, "Copy me");
        room.sync();
        room.views[0].duplicate_slides(&[0]);
        room.sync();
        assert_eq!(room.agree().len(), 3);
        let notes = |v: &SlidesView| crate::notes(&v.doc, 1).iter().map(|p| p.plain_text()).collect::<Vec<_>>();
        assert_eq!(notes(&room.views[1]), ["Copy me"]);
    }

    #[test]
    fn three_copies_converge_when_two_edit_different_shapes_at_once() {
        let mut room = Room::new(&[&["Hello", "World"]], 3);
        type_in(&mut room.views[0], 0, 2, 5, "!");
        type_in(&mut room.views[1], 0, 3, 5, "?");
        room.sync();
        assert_eq!(room.agree(), ["Hello!\nWorld?"]);
        assert_eq!(room.views[0].collab_lost(), json!([]));
        assert_eq!(room.views[1].collab_lost(), json!([]));
        assert_eq!(room.views[2].collab_lost(), json!([]));
    }

    #[test]
    fn deleting_and_adding_different_slides_converges() {
        let mut room = Room::new(&[&["One"], &["Two"], &["Three"]], 2);
        room.views[0].delete_slides(&[1]);
        room.views[1].add_slide(0, None);
        room.sync();
        assert_eq!(room.agree(), ["One", "", "Three"]);
        assert_eq!(room.views[0].collab_lost(), json!([]));
        assert_eq!(room.views[1].collab_lost(), json!([]));
    }

    #[test]
    fn conflicting_bullet_changes_on_one_slide_tell_the_loser() {
        let mut room = Room::new(&[&["Item"]], 2);
        room.views[0].set_active(0);
        assert!(room.views[0].select_text(2, Selection::caret(Pos::new(Path::top(0), 4))));
        room.views[0].toggle_bullets("bullet");
        room.sync();
        room.agree();

        room.views[0].set_active(0);
        assert!(room.views[0].select_text(2, Selection::caret(Pos::new(Path::top(0), 4))));
        room.views[0].toggle_bullets("numbered");
        room.views[1].set_active(0);
        assert!(room.views[1].select_text(2, Selection::caret(Pos::new(Path::top(0), 4))));
        room.views[1].toggle_bullets("bullet");
        room.sync();
        room.agree();
        assert_eq!(room.views[0].collab_lost(), json!([]));
        assert_eq!(room.views[1].collab_lost().as_array().unwrap().len(), 1);
    }

    #[test]
    fn waiting_notes_for_a_deleted_slide_dont_land_on_another() {
        let mut room = Room::new(&[&["One"], &["Two"], &["Three"]], 2);
        room.views[1].add_slide(0, None);
        room.send(1);
        room.views[1].set_notes(2, "note for Two");
        room.views[0].delete_slides(&[1]);
        room.send(0);
        room.reorder();
        room.sync();
        room.agree();
        assert!(notes_of(&room.views[0]).iter().all(|n| n.is_empty()));
        assert_eq!(room.views[1].collab_lost().as_array().unwrap().len(), 1);
        assert_eq!(room.views[1].collab_lost()[0]["restore"], false);
    }

    #[test]
    fn undoing_notes_after_their_slide_was_deleted_leaves_other_notes_alone() {
        let mut room = Room::new(&[&["One"], &["Two"]], 2);
        room.views[0].set_notes(0, "same");
        room.views[1].set_notes(1, "same");
        room.sync();
        room.agree();
        room.views[1].delete_slides(&[0]);
        room.sync();
        room.agree();
        assert!(!room.views[0].undo());
        room.sync();
        room.agree();
        assert_eq!(notes_of(&room.views[0]), ["same"]);
    }

    #[test]
    fn notes_on_a_partless_slide_and_editing_it_at_once_both_count() {
        let mut room = Room::new(&[&["One"]], 2);
        room.views[0].duplicate_slides(&[0]);
        room.sync();
        room.agree();
        assert!(room.views[0].slides()[1].part.is_none());

        type_in(&mut room.views[0], 1, 2, 3, "!");
        room.views[1].set_notes(1, "hello");
        room.sync();
        assert_eq!(room.agree(), ["One", "One!"]);
        assert_eq!(notes_of(&room.views[0])[1], "hello");
        assert_eq!(room.views[1].collab_lost(), json!([]));
    }

    #[test]
    fn editing_a_deleted_partless_slide_behind_another_edit_doesnt_land_on_neighbor() {
        let mut room = Room::new(&[&["One"], &["Two"]], 2);
        room.views[0].duplicate_slides(&[0]);
        room.sync();
        room.agree();
        assert!(room.views[0].slides()[1].part.is_none());

        type_in(&mut room.views[1], 0, 2, 3, "!");
        room.send(1);
        room.views[1].set_active(1);
        room.views[1].insert_text_box();
        room.views[0].delete_slides(&[1]);
        room.send(0);
        room.reorder();
        room.sync();
        let texts = room.agree();
        assert_eq!(texts, ["One!", "Two"]);
        assert_eq!(room.views[0].slides()[1].frames.len(), 1);
        assert_eq!(room.views[1].collab_lost().as_array().unwrap().len(), 1);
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
    fn undoing_an_agents_changes_keeps_the_persons() {
        let mut room = with_agent(&[&["Title", "Body"], &["Second", "More"]]);
        write(&mut room.views[1], 0, 0, "Agent title");
        room.sync();
        room.views[1].add_slide(0, None);
        room.sync();
        // The person changes another shape on the same slide, and moves the one the agent wrote in.
        write(&mut room.views[0], 0, 1, "My body");
        room.sync();
        room.views[0].change_slide(0, None, |s| {
            if let FrameContent::Shape { .. } = &s.frames[0].content {
                s.frames[0].name = "Mine".into();
            }
        });
        room.sync();
        write(&mut room.views[0], 2, 0, "My second");
        room.sync();
        assert_eq!(room.agree().len(), 3);
        assert_eq!(undo_agent(&mut room), (1, 0));
        assert_eq!(room.agree(), ["Title\nMy body", "My second\nMore"]);
        assert_eq!(room.views[0].slides()[0].frames[0].name, "Mine");
        assert_eq!(undo_agent(&mut room), (0, 0));
        assert!(room.views[0].undo());
        room.sync();
        assert_eq!(room.agree().len(), 3);
        undo_agent(&mut room);
        assert_eq!(room.agree(), ["Title\nMy body", "My second\nMore"]);
    }

    #[test]
    fn an_agents_slide_the_person_changed_stays() {
        let mut room = with_agent(&[&["Title"]]);
        room.views[1].duplicate_slides(&[0]);
        room.sync();
        room.views[1].duplicate_slides(&[0]);
        room.sync();
        write(&mut room.views[0], 1, 0, "Mine");
        room.sync();
        assert_eq!(undo_agent(&mut room), (1, 1));
        assert_eq!(room.agree(), ["Title", "Mine"]);
    }

    #[test]
    fn slides_an_agent_deleted_come_back() {
        let mut room = with_agent(&[&["One"], &["Two"], &["Three"]]);
        room.views[1].delete_slides(&[1]);
        room.sync();
        write(&mut room.views[0], 1, 0, "Mine");
        room.sync();
        assert_eq!(undo_agent(&mut room), (1, 0));
        assert_eq!(room.agree(), ["One", "Two", "Mine"]);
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

    #[test]
    fn an_agents_notes_go_and_the_persons_stay() {
        let mut room = with_agent(&[&["One"], &["Two"]]);
        room.views[1].set_notes(0, "Agent notes");
        room.sync();
        room.views[0].set_notes(1, "My notes");
        room.sync();
        assert_eq!(undo_agent(&mut room).0, 1);
        let notes = |i| crate::notes(&room.views[0].doc, i).iter().map(|p| p.plain_text()).collect::<String>();
        assert_eq!((notes(0), notes(1)), (String::new(), "My notes".to_string()));
    }

    #[test]
    fn notes_on_the_way_when_an_agents_slide_is_undone_keep_it() {
        let mut room = Room::new(&[&["One"]], 3);
        room.views[0].collab_watch("c1");
        room.views[1].duplicate_slides(&[0]);
        room.sync();
        // Someone else's notes reach the relay before the undo, which was made without them.
        room.views[2].set_notes(1, "Not lost");
        room.send(2);
        assert_eq!(room.views[0].collab_undo("c1", 0, false).changed, 1);
        room.sync();
        assert_eq!(room.agree().len(), 2);
        assert_eq!(crate::notes(&room.views[0].doc, 1)[0].plain_text(), "Not lost");
        let lost = room.views[0].collab_lost();
        assert_eq!((lost[0]["what"].as_str(), lost[0]["restore"].as_bool()), (Some("slides"), Some(false)), "{lost}");
    }

    #[test]
    fn notes_made_before_seeing_an_agents_slide_undone_bring_it_back() {
        let mut room = Room::new(&[&["One"]], 3);
        room.views[0].collab_watch("c1");
        room.views[1].duplicate_slides(&[0]);
        room.sync();
        // The undo reaches the relay first.
        assert_eq!(room.views[0].collab_undo("c1", 0, false).changed, 1);
        room.send(0);
        room.views[2].set_notes(1, "Not lost");
        room.send(2);
        room.views[2].set_notes(1, "Not lost either");
        room.sync();
        assert_eq!(room.agree().len(), 2);
        assert_eq!(crate::notes(&room.views[0].doc, 1)[0].plain_text(), "Not lost either");
        assert_eq!(room.views[0].collab_lost()[0]["restore"], false, "whoever undid it is told");
        assert_eq!(room.views[2].collab_lost(), json!([]));
    }

    /// How many random rounds to go through: more with `ROUNDS`, to look for rare cases.
    fn rounds() -> u32 {
        std::env::var("ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(100)
    }

    /// Whatever people and an agent do, undoing the agent's changes leaves what people wrote,
    /// and undoing that brings everything back.
    #[test]
    fn random_changes_keep_the_persons() {
        let mut seed = 5u32;
        let mut random = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            ((seed >> 16) % n) as usize
        };
        for round in 0..rounds() {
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
        }
    }

    #[test]
    fn typing_on_a_slow_connection_goes_as_a_few_changes() {
        let mut room = Room::new(&[&["Title", "Body"], &["Two"]], 2);
        let mut net = TestNet::new(&[0.1, 200.0]);
        let mut key = |room: &mut Room, f: &mut dyn FnMut(&mut SlidesView)| {
            f(&mut room.views[1]);
            net.flush(room, 1);
        };
        // The first goes at once, and what's typed until it's back goes together.
        key(&mut room, &mut |v| type_in(v, 0, 2, 5, "a"));
        "bcd".chars().for_each(|c| key(&mut room, &mut |v| v.insert_text(&c.to_string())));
        // Another shape is another change, and so is each slide's notes, however they're typed.
        key(&mut room, &mut |v| type_in(v, 0, 3, 4, "e"));
        key(&mut room, &mut |v| v.insert_text("f"));
        for t in ["S", "Sa", "Say"] {
            key(&mut room, &mut |v| v.set_notes(1, t));
        }
        // Enter changes the number of paragraphs, so the shape's text no longer merges.
        key(&mut room, &mut |v| type_in(v, 1, 2, 3, "g"));
        key(&mut room, &mut |v| v.enter());
        key(&mut room, &mut |v| v.insert_text("h"));
        net.settle(&mut room);
        assert_eq!(room.agree(), ["Titleabcd\nBodyef", "Twog\nh"]);
        assert_eq!(notes_of(&room.views[0]), ["", "Say"]);
        assert_eq!(net.sent[1], 6);

        // In a box that grows with each line, it's as many changes as in one that doesn't.
        let mut host = office_engine::measure::FixedMeasurer::default();
        let mut sent = |fits: bool| {
            let mut room = Room::new(&[&["Title"]], 2);
            if fits {
                room.views.iter_mut().for_each(fit_first);
            }
            let mut net = TestNet::new(&[0.1, 200.0]);
            type_in(&mut room.views[1], 0, 2, 5, "a");
            for c in "word ".repeat(40).chars() {
                room.views[1].insert_text(&c.to_string());
                room.views[1].fit_text(&mut host);
                net.flush(&mut room, 1);
            }
            net.settle(&mut room);
            room.agree();
            net.sent[1]
        };
        assert_eq!(sent(true), sent(false));
    }

    #[test]
    fn deleting_older_text_doesnt_join_a_split_in_a_text_box_or_a_table() {
        type Step<'a> = &'a mut dyn FnMut(&mut dyn FnMut(&mut SlidesView));
        let changes = |edit: &dyn Fn(Step)| {
            let mut room = Room::new(&[&["Title", "Two words"], &["Two"]], 2);
            let table = room.views[0].insert_table(2, 2);
            room.sync();
            let mut net = TestNet::new(&[0.1, 200.0]);
            type_in(&mut room.views[1], 1, 2, 0, "x");
            net.flush(&mut room, 1);
            room.views[1].set_active(0);
            edit(&mut |f| {
                f(&mut room.views[1]);
                net.flush(&mut room, 1);
            });
            net.settle(&mut room);
            room.agree();
            (net.sent[1] - 1, texts(&room.views[0])[0].clone(), table)
        };
        let (n, text, _) = changes(&|step| {
            step(&mut |v| assert!(v.select_text(3, Selection::caret(Pos::new(Path::top(0), 3)))));
            step(&mut |v| v.enter());
            step(&mut |v| v.insert_text("c"));
            step(&mut |v| v.insert_text("d"));
            step(&mut |v| v.delete_forward(false));
        });
        assert!(text.starts_with("Title\nTwo\ncdwords"), "{text}");
        assert_eq!(n, 2);
        // Typing on in one cell of a table goes together, and in another it doesn't.
        let mut table = 0;
        changes(&|_| {});
        for (second, want) in [(vec![0, 0, 0, 0], 1), (vec![0, 0, 1, 0], 2)] {
            let (n, text, id) = changes(&|step| {
                step(&mut |v| {
                    let id = v.slides()[0].frames.iter().find(|f| matches!(f.content, FrameContent::Table { .. })).unwrap().id;
                    assert!(v.select_text(id, Selection::caret(Pos::new(Path(vec![0, 0, 0, 0]), 0))));
                    v.insert_text("a");
                });
                step(&mut |v| {
                    let id = v.slides()[0].frames.iter().find(|f| matches!(f.content, FrameContent::Table { .. })).unwrap().id;
                    let end = u32::from(second[2] == 0);
                    assert!(v.select_text(id, Selection::caret(Pos::new(Path(second.clone()), end))));
                    v.insert_text("b");
                });
            });
            table = id;
            assert!(text.contains('b'), "{text}");
            assert_eq!(n, want, "{second:?}");
        }
        assert_ne!(table, 0);
    }

    /// Three copies on connections of their own speeds type in text boxes and notes, move shapes
    /// and slides, and undo: they always end up the same, markup and all.
    #[test]
    fn random_edits_on_slow_connections_converge() {
        let mut host = office_engine::measure::FixedMeasurer::default();
        for round in TestNet::rounds(60) {
            let mut seed = (u64::from(round) + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut next = |n: u64| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed % n.max(1)
            };
            let mut room = Room::new(&[&["One", "Body text"], &["Two", ""], &["Three", "More"]], 3);
            let delays = [0.1, 10.0 + next(100) as f64, 100.0 + next(400) as f64];
            let mut net = TestNet::new(&delays);
            for _ in 0..40 {
                net.until(&mut room, net.now + next(120) as f64);
                let i = next(3) as usize;
                let v = &mut room.views[i];
                let n = v.slides().len() as u64;
                let slide = next(n) as usize;
                let mut keys = 1;
                let mut note = None;
                match next(12) {
                    0 => _ = v.undo(),
                    1 => _ = v.redo(),
                    2 if n < 6 => v.duplicate_slides(&[slide]),
                    3 if n > 1 => v.delete_slides(&[slide]),
                    4 => v.move_slide(slide, next(n) as usize),
                    5 => {
                        v.set_active(slide);
                        if let Some(id) = v.slides()[slide].frames.first().map(|f| f.id) {
                            v.move_frames(&mut host, &[id], next(20) as f64, 5.0);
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
                            let frames = v.slides()[slide].frames.len() as u64;
                            if let Some(f) = v.slides()[slide].frames.get(next(frames) as usize) {
                                let (id, len) = (f.id, f.paragraphs().first().map_or(0, |p| p.plain_text().len()) as u64);
                                v.select_text(id, Selection::caret(Pos::new(Path::top(0), next(len + 1) as u32)));
                            }
                        }
                        if k == 9 {
                            v.enter();
                        }
                        keys = 1 + next(12);
                        v.insert_text("k");
                    }
                }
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
            net.settle(&mut room);
            room.agree();
            for v in &room.views[1..] {
                assert!(merge::same(v.slides(), room.views[0].slides()), "round {round}");
            }
            assert!(room.views.iter().all(|v| !v.collab_pending()), "round {round}");
        }
    }

    #[test]
    fn undo_works_on_a_slide_someone_changed_since() {
        for back in [false, true] {
            let mut room = Room::new(&[&["One", "Body"], &["Two"]], 2);
            type_in(&mut room.views[1], 0, 2, 3, " mine");
            if back {
                room.sync();
            }
            // Another shape, and the same text, and a slide before it.
            type_in(&mut room.views[0], 0, 3, 4, " theirs");
            type_in(&mut room.views[0], 0, 2, 0, "Their ");
            room.sync();
            room.views[0].move_slide(1, 0);
            room.sync();
            assert_eq!(room.agree(), ["Two", "Their One mine\nBody theirs"]);
            assert!(room.views[1].undo());
            assert_eq!(room.views[1].undo_stays(), Stays::Nothing);
            room.sync();
            assert_eq!(room.agree(), ["Two", "Their One\nBody theirs"]);
            assert!(room.views[1].redo());
            room.sync();
            assert_eq!(room.agree(), ["Two", "Their One mine\nBody theirs"]);
        }
    }

    #[test]
    fn undo_goes_on_past_what_someone_changed_and_says_so() {
        let mut host = office_engine::measure::FixedMeasurer::default();
        let mut room = Room::new(&[&["One", "Body"], &["Two"]], 2);
        type_in(&mut room.views[1], 1, 2, 3, " mine");
        room.views[1].set_active(0);
        room.views[1].move_frames(&mut host, &[2], 30.0, 0.0);
        room.sync();
        room.views[0].set_active(0);
        room.views[0].move_frames(&mut host, &[2], 0.0, 30.0);
        room.sync();
        assert!(room.views[1].undo());
        assert_eq!(room.views[1].undo_stays(), Stays::All);
        room.sync();
        assert_eq!(room.agree(), ["One\nBody", "Two"]);
        assert!(!room.views[1].undo());
        assert_eq!(room.views[1].undo_stays(), Stays::Nothing);
    }

    #[test]
    fn undoing_a_new_slide_leaves_others_slides_and_what_they_wrote_on_it() {
        let mut room = Room::new(&[&["One"], &["Two"]], 2);
        room.views[1].duplicate_slides(&[0]);
        room.sync();
        room.views[0].duplicate_slides(&[2]);
        room.sync();
        assert_eq!(room.agree(), ["One", "One", "Two", "Two"]);
        assert!(room.views[1].undo());
        room.sync();
        assert_eq!(room.agree(), ["One", "Two", "Two"]);
        assert!(room.views[1].redo());
        room.sync();
        type_in(&mut room.views[0], 1, 2, 3, " theirs");
        room.sync();
        assert!(!room.views[1].undo());
        assert_eq!(room.views[1].undo_stays(), Stays::All);
        assert_eq!(room.agree(), ["One", "One theirs", "Two", "Two"]);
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
            // On a duplicated slide, which has no part yet, and on one that has.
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
            let undone = room.views[1].undo();
            room.sync();
            let now = room.agree();
            assert!(now[at + 1].contains("Mine") && !now[at + 1].contains("Theirs"), "{now:?}");
            assert_eq!((undone, room.views[1].undo_stays() == Stays::All), (!new, new), "{now:?}");
            assert_eq!(now[at].contains("Mine"), new, "{now:?}");
        }
        // The same for adding the slide.
        let mut room = Room::new(&[&["One"], &["Two"]], 2);
        room.views[1].duplicate_slides(&[0]);
        room.sync();
        room.views[0].duplicate_slides(&[1]);
        type_in(&mut room.views[0], 1, 2, 3, " theirs");
        room.sync();
        assert_eq!(room.agree(), ["One", "One theirs", "One", "Two"]);
        assert!(!room.views[1].undo());
        assert_eq!(room.views[1].undo_stays(), Stays::All);
        room.sync();
        assert_eq!(room.agree(), ["One", "One theirs", "One", "Two"]);
    }

    /// Notes give a new slide a part. When that's the original, the copy isn't the only one left.
    #[test]
    fn undo_leaves_a_copy_alone_when_the_original_got_a_part() {
        for added in [false, true] {
            let mut room = Room::new(&[&["One"], &["Two"]], 2);
            room.views[1].duplicate_slides(&[0]);
            if !added {
                room.views[1].set_active(1);
                text_box(&mut room.views[1], "Mine");
            }
            room.sync();
            room.views[0].duplicate_slides(&[1]);
            room.views[0].set_notes(1, "Theirs");
            room.sync();
            assert!(room.views[1].slides()[1].part.is_some() && room.views[1].slides()[2].part.is_none());
            let before = room.agree();
            assert!(!room.views[1].undo(), "added {added}");
            assert_eq!(room.views[1].undo_stays(), Stays::All);
            room.sync();
            assert_eq!(room.agree(), before);
        }
        // A slide the new one was made from, just as undo would have it, is no doubt.
        let mut room = Room::new(&[&["One"], &["Two"]], 2);
        room.views[1].duplicate_slides(&[0]);
        type_in(&mut room.views[1], 1, 2, 3, " mine");
        room.sync();
        type_in(&mut room.views[0], 2, 2, 3, " theirs");
        room.sync();
        assert!(room.views[1].undo());
        room.sync();
        assert_eq!(room.agree(), ["One", "One", "Two theirs"]);
    }

    /// With nobody else changing anything, slides that look alike are no doubt.
    #[test]
    fn undo_among_slides_of_ones_own_that_look_alike() {
        let mut room = Room::new(&[&["One"], &["Two"]], 2);
        room.views[1].duplicate_slides(&[0]);
        room.views[1].duplicate_slides(&[1]);
        type_in(&mut room.views[1], 2, 2, 3, " mine");
        room.sync();
        assert!(room.views[1].undo());
        assert_eq!(texts(&room.views[1]), ["One", "One", "One", "Two"]);
        room.sync();
        // Someone types on another slide: they're as many as there were.
        type_in(&mut room.views[0], 3, 2, 3, " theirs");
        room.sync();
        assert!(room.views[1].undo());
        room.sync();
        assert_eq!(room.agree(), ["One", "One", "Two theirs"]);
    }

    #[test]
    fn undo_works_in_notes_someone_wrote_in_since() {
        let mut room = Room::new(&[&["One"]], 2);
        room.views[1].set_notes(0, "Mine.");
        room.sync();
        room.views[0].set_notes(0, "Theirs. Mine.");
        room.sync();
        assert!(room.views[1].undo());
        room.sync();
        room.agree();
        assert_eq!(notes_of(&room.views[0]), ["Theirs. "]);
    }

    /// Two people type words in shapes and notes, copy, move and delete slides: undoing all that one
    /// did leaves what the other typed, and every copy the same.
    #[test]
    fn random_undo_leaves_what_others_typed() {
        let first = std::env::var("FIRST").ok().and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
        for round in first..first + u64::from(rounds()) {
            let mut seed = (round + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut next = |n: u64| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed % n.max(1)) as usize
            };
            let mut room = Room::new(&[&["One", "Body"], &["Two", "Body"], &["Three", "Body"]], 2);
            // Person 1's words on slides copied, by whom and whether from one without a part, and
            // on those person 1 deleted.
            let (copied, deleted) =
                (std::cell::RefCell::new(Vec::<(usize, String, bool)>::new()), std::cell::RefCell::new(Vec::<String>::new()));
            let there =
                |v: &SlidesView, w: &str| v.slides().iter().zip(texts(v)).filter(|(s, t)| s.part.is_none() && t.contains(w)).count();
            let mine = |v: &SlidesView, slide: usize| -> Vec<String> {
                texts(v)[slide].split_inclusive('.').filter_map(|w| w.find("w1-").map(|i| w[i..].to_string())).collect()
            };
            let mut edit = |v: &mut SlidesView, who: usize, step: usize| {
                let n = v.slides().len();
                let slide = next(n as u64);
                let word = format!("w{who}-{step}.");
                match next(9) {
                    0 if n < 7 => {
                        let new = v.slides()[slide].part.is_none();
                        copied.borrow_mut().extend(mine(v, slide).into_iter().map(|w| (who, w, new)));
                        v.duplicate_slides(&[slide]);
                    }
                    // Only one's own way of working: what's deleted is meant to go.
                    1 if n > 2 && who == 1 && !texts(v)[slide].contains("w0-") => {
                        deleted.borrow_mut().extend(mine(v, slide));
                        v.delete_slides(&[slide]);
                    }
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
            // Those whose copies are all there still, with the slide the word was typed on, and how many
            // are person 0's. Two people's copies made at once can become one, as much person 1's.
            let mut kept: std::collections::BTreeMap<String, usize> = Default::default();
            for (_, w, first_new) in copied.borrow().iter() {
                if !kept.contains_key(w) {
                    let of: Vec<usize> = copied.borrow().iter().filter(|c| c.1 == *w).map(|c| c.0).collect();
                    let all = there(&room.views[0], w) == of.len() + usize::from(*first_new);
                    kept.insert(w.clone(), if all { of.iter().filter(|who| **who == 0).count() } else { 0 });
                }
            }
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
            for (w, n) in kept.iter().filter(|(w, _)| !deleted.borrow().contains(w)) {
                assert!(after.matches(w.as_str()).count() >= *n, "round {round}: a copy lost {w}\n{before}\n--\n{after}");
            }
            for k in 0..12 {
                let w = format!("w0-{k}.");
                assert!(!before.contains(&w) || after.contains(&w), "round {round}: {w}\n{before}\n--\n{after}");
            }
            while room.views[1].redo() {}
            room.sync();
            room.agree();
            assert!(merge::same(room.views[0].slides(), room.views[1].slides()), "round {round}");
        }
    }
}
