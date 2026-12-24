//! Undo and redo. Each layer has its own kind of step (text splices, moved shapes, changed
//! cells) and its own kind of selection; the history keeps them in entries, joins a run of
//! typing into one entry, and tells which version of the document is showing, so "unsaved
//! changes" can follow undo back to the saved state.

use std::collections::VecDeque;

use office_core::model::{Block, Inline, Paragraph};

/// Default maximum total estimated bytes retained in the undo stack (32 MiB).
pub const DEFAULT_MAX_BYTES: usize = 32 * 1024 * 1024;
/// Minimum recent undo entries kept even when large snapshots exceed the byte budget.
pub const MIN_UNDO_ENTRIES: usize = 5;

/// A step that can join the step before it (typing a character after a character).
pub trait Step: Clone {
    fn absorb(&mut self, _next: &Self) -> bool {
        false
    }

    /// Takes in a later step that carries on in the same place, so the two go to the other copies
    /// as one. A change someone else makes meanwhile must collide with the joined step only where
    /// it would with this one.
    fn follow(&mut self, _next: &Self) -> bool {
        false
    }

    /// Rough heap + inline memory footprint in bytes, used to enforce History's byte budget.
    fn approx_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
    }
}

pub fn approx_para_bytes(p: &Paragraph) -> usize {
    let mut bytes = std::mem::size_of::<Paragraph>();
    for inline in &p.content {
        bytes += std::mem::size_of::<Inline>();
        match inline {
            Inline::Text(run) => bytes += run.text.capacity(),
            Inline::Image(img) => {
                bytes += img.media.capacity() + img.name.capacity() + img.description.as_ref().map_or(0, String::capacity);
            }
            Inline::Break { .. } => {}
            Inline::Raw { xml } => bytes += 128 + xml.children.len() * 64,
        }
    }
    bytes
}

pub fn approx_blocks_bytes(blocks: &[Block]) -> usize {
    let mut bytes = std::mem::size_of_val(blocks);
    for block in blocks {
        match block {
            Block::Paragraph(p) => bytes += approx_para_bytes(p),
            Block::Table(t) => {
                bytes += t.rows.len() * 128;
                for row in &t.rows {
                    for cell in &row.cells {
                        bytes += approx_blocks_bytes(&cell.blocks);
                    }
                }
            }
            Block::Raw { xml, preview } => {
                bytes += 128 + xml.children.len() * 64 + approx_blocks_bytes(preview);
            }
        }
    }
    bytes
}

impl Step for crate::edit::Splice {
    fn absorb(&mut self, next: &Self) -> bool {
        crate::edit::Splice::absorb(self, next)
    }

    fn approx_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.container.capacity() * std::mem::size_of::<u32>()
            + approx_blocks_bytes(&self.removed)
            + approx_blocks_bytes(&self.inserted)
    }
}

#[derive(Clone, Debug)]
pub struct Entry<S, Sel> {
    pub steps: Vec<S>,
    /// The selection before the change, restored by undo.
    pub before: Sel,
    /// The selection after it, restored by redo.
    pub after: Sel,
    /// The agents' changes it takes back, when it's an undo of theirs (see [`crate::trail`]).
    pub undoes: Option<crate::trail::Undoes>,
    kind: Option<&'static str>,
    version: u64,
    bytes: usize,
}

impl<S: Step, Sel> Entry<S, Sel> {
    fn measure(steps: &[S]) -> usize {
        std::mem::size_of::<Self>() + steps.iter().map(Step::approx_bytes).sum::<usize>()
    }
}

pub struct History<S, Sel> {
    undo: VecDeque<Entry<S, Sel>>,
    redo: Vec<Entry<S, Sel>>,
    /// The last entry takes no more steps of its kind (the caret moved, or time passed).
    sealed: bool,
    group: Option<Entry<S, Sel>>,
    /// How many [`History::begin_group`] calls are still open: a command that groups its own
    /// steps can run inside a caller's group without closing it.
    group_depth: usize,
    /// The version showing when every entry left is undone: 0 until the limit drops the oldest
    /// entry, then that entry's, since the state before it can't be reached any more.
    floor: u64,
    next_version: u64,
    limit: usize,
    max_bytes: usize,
    undo_bytes: usize,
    redo_bytes: usize,
    /// Entries from before this version have other copies' changes after them (see
    /// [`History::others_changed`]).
    mixed: u64,
}

impl<S: Step, Sel: Clone> Default for History<S, Sel> {
    fn default() -> Self {
        History {
            undo: VecDeque::new(),
            redo: Vec::new(),
            sealed: true,
            group: None,
            group_depth: 0,
            floor: 0,
            next_version: 1,
            limit: 500,
            max_bytes: DEFAULT_MAX_BYTES,
            undo_bytes: 0,
            redo_bytes: 0,
            mixed: 0,
        }
    }
}

impl<S: Step, Sel: Clone> History<S, Sel> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_limits(limit: usize, max_bytes: usize) -> Self {
        Self { limit: limit.max(1), max_bytes, ..Self::default() }
    }

    pub fn undo_bytes(&self) -> usize {
        self.undo_bytes
    }

    pub fn redo_bytes(&self) -> usize {
        self.redo_bytes
    }

    fn enforce_budget(&mut self) {
        let min_keep = MIN_UNDO_ENTRIES.min(self.limit);
        while self.undo.len() > self.limit || (self.undo.len() > min_keep && self.undo_bytes > self.max_bytes) {
            let Some(dropped) = self.undo.pop_front() else {
                break;
            };
            self.undo_bytes = self.undo_bytes.saturating_sub(dropped.bytes);
            self.floor = dropped.version;
        }
    }

    /// Records a change. A change of the same `kind` as the last (`"typing"`) joins it until
    /// [`History::seal`] is called.
    pub fn record(&mut self, steps: Vec<S>, before: Sel, after: Sel, kind: Option<&'static str>) {
        if steps.is_empty() {
            return;
        }
        // A new change: what was undone can't be redone on top of it.
        self.redo.clear();
        self.redo_bytes = 0;
        if let Some(group) = &mut self.group {
            push_steps(&mut group.steps, steps);
            group.after = after;
            return;
        }
        if !self.sealed && kind.is_some() {
            if let Some(last) = self.undo.back_mut() {
                if last.kind == kind {
                    let old_bytes = last.bytes;
                    push_steps(&mut last.steps, steps);
                    last.after = after;
                    last.version = self.next_version;
                    last.bytes = Entry::<S, Sel>::measure(&last.steps);
                    self.undo_bytes = self.undo_bytes.saturating_sub(old_bytes).saturating_add(last.bytes);
                    self.next_version += 1;
                    self.enforce_budget();
                    return;
                }
            }
        }
        let version = self.next_version;
        self.next_version += 1;
        let bytes = Entry::<S, Sel>::measure(&steps);
        self.undo_bytes = self.undo_bytes.saturating_add(bytes);
        self.undo.push_back(Entry { steps, before, after, undoes: None, kind, version, bytes });
        self.enforce_budget();
        self.sealed = kind.is_none();
    }

    /// Adds what the last change brought about (a text box growing with its text) to its entry.
    pub fn join(&mut self, steps: Vec<S>) {
        if let Some(e) = self.group.as_mut().or(self.undo.back_mut()) {
            self.undo_bytes = self.undo_bytes.saturating_sub(e.bytes);
            push_steps(&mut e.steps, steps);
            e.bytes = if e.version == 0 { 0 } else { Entry::<S, Sel>::measure(&e.steps) };
            self.undo_bytes = self.undo_bytes.saturating_add(e.bytes);
            // (Saved in between, it's changed again.)
            if e.version != 0 {
                e.version = self.next_version;
                self.next_version += 1;
            }
        }
    }

    /// Marks the last entry as an undo of agents' changes.
    pub fn mark_undoes(&mut self, undoes: crate::trail::Undoes) {
        if let Some(e) = self.undo.back_mut() {
            e.undoes = Some(undoes);
        }
        self.sealed = true;
    }

    /// Changes every step kept, for a change that has to reach what undo and redo put back too.
    pub fn each_step(&mut self, f: &mut dyn FnMut(&mut S)) {
        for e in self.undo.iter_mut().chain(&mut self.redo).chain(&mut self.group) {
            e.steps.iter_mut().for_each(&mut *f);
        }
    }

    /// Ends the current run of typing, so the next change is undone on its own.
    pub fn seal(&mut self) {
        self.sealed = true;
    }

    /// Starts collecting changes into one entry, until the matching [`History::end_group`].
    /// Groups nest: only the outermost one's end makes the entry.
    pub fn begin_group(&mut self, before: Sel) {
        self.group_depth += 1;
        if self.group.is_none() {
            self.group =
                Some(Entry { steps: Vec::new(), before: before.clone(), after: before, undoes: None, kind: None, version: 0, bytes: 0 });
        }
    }

    pub fn end_group(&mut self) {
        self.group_depth = self.group_depth.saturating_sub(1);
        if self.group_depth == 0 {
            self.close_group();
        }
    }

    /// Ends every open group at once.
    fn close_group(&mut self) {
        self.group_depth = 0;
        if let Some(g) = self.group.take() {
            self.record(g.steps, g.before, g.after, None);
            self.sealed = true;
        }
    }

    /// Takes the last change off the undo stack for the layer to reverse (its steps in reverse
    /// order), and keeps it for redo.
    pub fn undo(&mut self) -> Option<Entry<S, Sel>> {
        self.close_group();
        let e = self.undo.pop_back()?;
        self.undo_bytes = self.undo_bytes.saturating_sub(e.bytes);
        self.redo_bytes = self.redo_bytes.saturating_add(e.bytes);
        self.redo.push(e.clone());
        self.sealed = true;
        Some(e)
    }

    pub fn redo(&mut self) -> Option<Entry<S, Sel>> {
        self.close_group();
        let e = self.redo.pop()?;
        self.redo_bytes = self.redo_bytes.saturating_sub(e.bytes);
        self.undo_bytes = self.undo_bytes.saturating_add(e.bytes);
        self.undo.push_back(e.clone());
        self.enforce_budget();
        self.sealed = true;
        Some(e)
    }

    /// Notes what an undo came to: `steps`, in the order that makes the change again, are what
    /// redo has to do. With none, nothing was undone and there's nothing to redo.
    pub fn undone(&mut self, steps: Vec<S>) {
        if let Some(mut e) = self.redo.pop() {
            self.redo_bytes = self.redo_bytes.saturating_sub(e.bytes);
            if !steps.is_empty() {
                e.bytes = Entry::<S, Sel>::measure(&steps);
                e.steps = steps;
                self.redo_bytes = self.redo_bytes.saturating_add(e.bytes);
                self.redo.push(e);
            }
        }
    }

    /// Notes what a redo came to: `steps`, as they were made again.
    pub fn redone(&mut self, steps: Vec<S>) {
        if let Some(mut e) = self.undo.pop_back() {
            self.undo_bytes = self.undo_bytes.saturating_sub(e.bytes);
            if !steps.is_empty() {
                e.bytes = Entry::<S, Sel>::measure(&steps);
                e.steps = steps;
                self.undo_bytes = self.undo_bytes.saturating_add(e.bytes);
                self.undo.push_back(e);
            }
        }
    }

    /// Another copy changed the document: what's here now may not be where it was any more, also
    /// once sharing has stopped.
    pub fn others_changed(&mut self) {
        self.mixed = self.next_version;
    }

    /// Whether another copy changed the document since this entry was made.
    pub fn is_mixed(&self, e: &Entry<S, Sel>) -> bool {
        e.version < self.mixed
    }

    /// Moves the steps kept here past a change `by` someone else, now the last one made. `f` moves
    /// one step past it, and it past the step: to before the step when the step is done (`true`),
    /// or to after when it's undone. `None` ends it there. `sel` moves an entry's selections past it.
    pub fn past<M: Clone>(&mut self, by: M, f: impl Fn(&mut S, M, bool) -> Option<M>, sel: impl Fn(&mut Sel, &M)) {
        self.undo.iter_mut().rev().try_fold(by.clone(), |by, e| {
            sel(&mut e.after, &by);
            let by = e.steps.iter_mut().rev().try_fold(by, |by, s| f(s, by, true))?;
            sel(&mut e.before, &by);
            Some(by)
        });
        self.redo.iter_mut().rev().try_fold(by, |by, e| {
            sel(&mut e.before, &by);
            let by = e.steps.iter_mut().try_fold(by, |by, s| f(s, by, false))?;
            sel(&mut e.after, &by);
            Some(by)
        });
    }

    /// [`Self::past`] with an entry's steps at once, for a layer whose steps go with one another.
    pub fn entries_past<M: Clone>(&mut self, by: M, f: impl Fn(&mut [S], M, bool) -> Option<M>) {
        self.left_past(true, by.clone(), &f);
        self.left_past(false, by, &f);
    }

    /// [`Self::entries_past`] for what's left to undo, or to redo, only.
    pub fn left_past<M>(&mut self, undo: bool, by: M, f: impl Fn(&mut [S], M, bool) -> Option<M>) {
        if undo {
            self.undo.iter_mut().rev().try_fold(by, |by, e| f(&mut e.steps, by, true));
        } else {
            self.redo.iter_mut().rev().try_fold(by, |by, e| f(&mut e.steps, by, false));
        }
    }

    /// The steps of each entry left to undo, oldest first.
    pub fn to_undo(&mut self) -> impl DoubleEndedIterator<Item = &mut Vec<S>> + ExactSizeIterator {
        self.undo.iter_mut().map(|e| &mut e.steps)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty() || self.group.as_ref().is_some_and(|g| !g.steps.is_empty())
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Which version of the document is showing: compare with the version when it was saved.
    pub fn version(&self) -> u64 {
        self.undo.back().map_or(self.floor, |e| e.version)
    }
}

fn push_steps<S: Step>(into: &mut Vec<S>, steps: Vec<S>) {
    for s in steps {
        if let Some(last) = into.last_mut() {
            if last.absorb(&s) {
                continue;
            }
        }
        into.push(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, PartialEq)]
    struct Add(i32);
    impl Step for Add {}

    #[derive(Clone, Debug, PartialEq)]
    struct Heavy(usize);
    impl Step for Heavy {
        fn approx_bytes(&self) -> usize {
            self.0
        }
    }

    #[test]
    fn typing_joins_until_sealed() {
        let mut h: History<Add, u32> = History::new();
        h.record(vec![Add(1)], 0, 1, Some("typing"));
        h.record(vec![Add(2)], 1, 2, Some("typing"));
        h.seal();
        h.record(vec![Add(3)], 2, 3, Some("typing"));
        let e = h.undo().unwrap();
        assert_eq!(e.steps, vec![Add(3)]);
        let e = h.undo().unwrap();
        assert_eq!((e.steps.len(), e.before, e.after), (2, 0, 2));
        assert!(!h.can_undo());
        assert_eq!(h.redo().unwrap().after, 2);
    }

    #[test]
    fn versions_follow_undo() {
        let mut h: History<Add, ()> = History::new();
        assert_eq!(h.version(), 0);
        h.record(vec![Add(1)], (), (), None);
        let saved = h.version();
        h.record(vec![Add(2)], (), (), None);
        assert_ne!(h.version(), saved);
        h.undo();
        assert_eq!(h.version(), saved);
        h.undo();
        assert_eq!(h.version(), 0);
    }

    #[test]
    fn groups_are_one_entry() {
        let mut h: History<Add, u8> = History::new();
        h.begin_group(0);
        h.record(vec![Add(1)], 0, 1, None);
        h.record(vec![Add(2)], 1, 2, None);
        h.end_group();
        let e = h.undo().unwrap();
        assert_eq!((e.steps.len(), e.before, e.after), (2, 0, 2));
    }

    #[test]
    fn nested_groups_close_with_the_outermost() {
        let mut h: History<Add, u8> = History::new();
        h.begin_group(0);
        h.record(vec![Add(1)], 0, 1, None);
        h.begin_group(1);
        h.record(vec![Add(2)], 1, 2, None);
        h.end_group();
        h.record(vec![Add(3)], 2, 3, None);
        h.end_group();
        let e = h.undo().unwrap();
        assert_eq!((e.steps.len(), e.before, e.after), (3, 0, 3));
        assert!(!h.can_undo());
    }

    #[test]
    fn undoing_past_the_limit_stays_unsaved() {
        let mut h: History<Add, ()> = History::new();
        for i in 0..501 {
            h.record(vec![Add(i)], (), (), None);
        }
        while h.undo().is_some() {}
        assert_ne!(h.version(), 0, "the first edit can't be undone, so the document isn't the saved one");
    }

    #[test]
    fn byte_budget_evicts_oldest_while_preserving_min_entries() {
        // Budget of 10 KiB with 2 KiB steps should keep ~5 entries and stay bounded well below 500 entries.
        let mut h: History<Heavy, ()> = History::with_limits(500, 10 * 1024);
        for _ in 0..200 {
            h.record(vec![Heavy(2 * 1024)], (), (), None);
        }
        assert!(h.undo.len() <= 6 && h.undo.len() >= MIN_UNDO_ENTRIES);
        assert!(h.undo_bytes() <= 15 * 1024);

        // Even when each single entry exceeds the budget, MIN_UNDO_ENTRIES recent steps are kept.
        let mut huge: History<Heavy, ()> = History::with_limits(500, 10 * 1024);
        for _ in 0..20 {
            huge.record(vec![Heavy(50 * 1024)], (), (), None);
        }
        assert_eq!(huge.undo.len(), MIN_UNDO_ENTRIES);
        let mut undone = 0;
        while huge.undo().is_some() {
            undone += 1;
        }
        assert_eq!(undone, MIN_UNDO_ENTRIES);
        assert_eq!(huge.undo_bytes(), 0);
        assert_ne!(huge.version(), 0);
    }
}
