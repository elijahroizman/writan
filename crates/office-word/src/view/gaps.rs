//! Where a list of blocks isn't the same in two copies of a document, for taking a change one of them made
//! into the other (see `collab`).
//!
//! The copy that made a change had changes of its own before it, and didn't have some of the others'. So a
//! list of blocks (a story's, a cell's) is the same there as here but for some gaps: blocks that someone else
//! changed here, or that its own earlier change came out differently in. A change outside them only has to
//! move by how much longer the gaps before it are here. One that touches some merges with what they became,
//! step by step ([`Gaps::merge`]).

use std::ops::Range;
use std::sync::Arc;

use office_core::model::Block;
use office_engine::edit::Splice;
use office_engine::merge;

use super::collab::block_id;
use super::history::para_id;
use super::section_edit::{ends_section, merge_paragraph, set_section_end};

/// A change to text as it was in the copy that made the step being taken, and as it is here: nothing where
/// it isn't there.
pub(super) type Done<'a> = (Option<&'a Splice>, Option<&'a Splice>);

/// Where in a list some blocks are: the first, and how many.
type At = Option<(usize, usize)>;

type Blocks = Vec<Arc<Block>>;

/// The most steps from what some blocks were to what they are that are kept apart. What someone else did to the
/// same paragraph is lost past more, unless it's all in one place.
const MOST_STEPS: usize = 2048;

/// Blocks in one place of a list that aren't here as they are there.
#[derive(Clone)]
struct Gap {
    there: usize,
    here: usize,
    /// What they are there, and then after each change that's only here: the last is what they are here.
    steps: Vec<Blocks>,
}

impl Gap {
    fn was(&self) -> &Blocks {
        &self.steps[0]
    }

    fn now(&self) -> &Blocks {
        &self.steps[self.steps.len() - 1]
    }
}

/// All of those in a list, in order.
#[derive(Clone)]
pub(crate) struct Gaps(Vec<Gap>);

/// Blocks a step changes, with the gaps it's in: where they are there and here.
pub(crate) struct Touched {
    gaps: Range<usize>,
    pub there: Range<usize>,
    pub here: Range<usize>,
}

impl Touched {
    pub fn no_gap(&self) -> bool {
        self.gaps.is_empty()
    }
}

fn refs(blocks: &[Arc<Block>]) -> Vec<&Block> {
    blocks.iter().map(|b| &**b).collect()
}

/// Whether two blocks are the same, ids and all.
pub(super) fn same(a: &Block, b: &Block) -> bool {
    block_id(a) == block_id(b) && a == b && merge::same(a, b)
}

fn all_same(a: &[Arc<Block>], b: &[Arc<Block>]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| Arc::ptr_eq(a, b) || same(a, b))
}

#[cfg(test)]
thread_local! {
    /// How often a list went past a step, or two changes to blocks were merged.
    pub(super) static WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Merges two changes to some neighboring blocks, each made from `base`. What both took out counts `once`, or else
/// they don't merge.
fn merge_changes(base: &[Arc<Block>], ours: &[Arc<Block>], theirs: &[Arc<Block>], once: bool) -> Option<Blocks> {
    #[cfg(test)]
    WORK.set(WORK.get() + 1);
    let ids = |all: &[Arc<Block>]| all.iter().map(|b| block_id(b).map(str::to_string)).collect::<Vec<_>>();
    let laid_out = || {
        let mut all = merge::blocks(&refs(base), &refs(ours), &refs(theirs), para_id, once)?;
        breaks_once(&refs(base), [&refs(ours), &refs(theirs)], &mut all);
        Some(all.into_iter().map(Arc::new).collect())
    };
    let was = ids(base);
    if ids(ours) != was || ids(theirs) != was {
        return laid_out();
    }
    let one = |((b, o), t): ((&Arc<Block>, &Arc<Block>), &Arc<Block>)| match (&**b, &**o, &**t) {
        _ if Arc::ptr_eq(b, o) => Some(t.clone()),
        _ if Arc::ptr_eq(b, t) => Some(o.clone()),
        (Block::Paragraph(b), Block::Paragraph(o), Block::Paragraph(t)) => merge_paragraph(b, o, t).map(|p| Arc::new(Block::Paragraph(p))),
        (b, o, t) => merge::pick(b, o, t, false).map(Arc::new),
    };
    base.iter().zip(ours).zip(theirs).map(one).collect::<Option<_>>().or_else(laid_out)
}

/// A section break goes along with the end of the paragraph that's split, or joined to another. When both sides of a
/// merge did that it went to two places in `merged`, and stays in the last. One that's gone on one side is gone.
pub(super) fn breaks_once(base: &[&Block], sides: [&[&Block]; 2], merged: &mut [Block]) {
    let ends = |all: &[&Block], id: Option<&str>| all.iter().any(|b| block_id(b) == id && ends_section(b).is_some());
    for was in base {
        let Some(end) = ends_section(was) else { continue };
        if sides.iter().any(|side| ends(side, block_id(was))) {
            continue;
        }
        let new = |b: &&&Block| ends_section(b).is_some_and(|e| e.same_content(end)) && !ends(base, block_id(b));
        let went = sides.map(|side| side.iter().find(new).and_then(|b| block_id(b)));
        let is = |b: &Block| ends_section(b).is_some() && block_id(b).is_some_and(|id| went.contains(&Some(id)));
        let all: Vec<usize> = (0..merged.len()).filter(|&i| is(&merged[i])).collect();
        let stays = all.last().filter(|_| went.iter().all(Option::is_some)).copied();
        for i in all.into_iter().filter(|i| Some(*i) != stays) {
            if let Block::Paragraph(p) = &mut merged[i] {
                set_section_end(p, None);
            }
        }
    }
}

/// What `theirs`, a change to the first of `steps`, is after each of them. They're gone past one at a time: a letter
/// that's typed twice, before a word and after it, can't be told from the word's own once both are there. `before` is
/// how far that got the last time, for steps this may start with.
fn past(steps: &[Blocks], theirs: Blocks, once: bool, before: Option<Went>) -> (Went, bool) {
    let mut went = before.filter(|w| w.once == once && all_same(&w.theirs[0], &theirs)).unwrap_or(Went {
        once,
        steps: Vec::new(),
        theirs: vec![theirs],
    });
    let same = went.steps.iter().zip(steps).take_while(|(a, b)| all_same(a, b)).count();
    went.steps.truncate(same);
    went.theirs.truncate(same.max(1));
    went.steps.extend(steps[..went.theirs.len()].iter().skip(same).cloned());
    while went.theirs.len() < steps.len() {
        let at = went.theirs.len();
        let Some(next) = merge_changes(&steps[at - 1], &steps[at], &went.theirs[at - 1], once) else { return (went, false) };
        went.theirs.push(next);
        went.steps.push(steps[at].clone());
    }
    (went, true)
}

/// How far a change to some blocks got: past each of those steps, and what it was after each.
pub(crate) struct Went {
    once: bool,
    steps: Vec<Blocks>,
    theirs: Vec<Blocks>,
}

/// `all` with the blocks a step replaced, `at` from its first on, replaced.
fn replaced(all: &[Arc<Block>], at: usize, s: &Splice) -> Option<Blocks> {
    let mut out = all.get(..at)?.to_vec();
    out.extend(s.inserted.iter().cloned().map(Arc::new));
    out.extend_from_slice(all.get(at + s.removed.len()..)?);
    Some(out)
}

/// Where a list was in the copy that made a step before each change that was made since the list is there, and where
/// it was here at the first of them.
pub(super) struct Followed {
    /// The first of those changes.
    pub from: usize,
    /// (Empty for a change that copy didn't have.)
    there: Vec<Vec<u32>>,
    here: Vec<u32>,
}

/// A list here, `past` some of the changes, and the gaps it has by then.
#[derive(Clone)]
pub(crate) struct Behind {
    pub list: Vec<u32>,
    pub gaps: Gaps,
    pub past: usize,
}

/// How far down `list` is in one of the blocks of `s`'s own list.
fn inside(s: &Splice, list: &[u32]) -> Option<usize> {
    (list.len() > s.container.len() && list.starts_with(&s.container)).then_some(s.container.len())
}

impl Followed {
    /// Follows the list that's `list` in the copy that made a step after all that was `done` back to where both had
    /// it. `None` when it isn't here.
    pub fn back(done: &[Done], list: &[u32]) -> Option<Followed> {
        let mut list = list.to_vec();
        let mut there = vec![Vec::new(); done.len()];
        for (i, (p, q)) in done.iter().enumerate().rev() {
            if let Some((p, level)) = p.and_then(|p| Some((p, inside(p, &list)?))) {
                let (at, start) = (list[level] as usize, p.index as usize);
                if let Some(block) = at.checked_sub(start).and_then(|k| p.inserted.get(k)) {
                    // That step put it in, here as well.
                    let q = (*q)?;
                    let k = q.inserted.iter().position(|b| b == block)?;
                    let mut here = q.container.clone();
                    here.push(q.index + k as u32);
                    here.extend(&list[level + 1..]);
                    return Some(Followed { from: i + 1, there, here });
                }
                if at >= start {
                    list[level] = (at + p.removed.len() - p.inserted.len()) as u32;
                }
            }
            if p.is_some() {
                there[i].clone_from(&list);
            }
        }
        Some(Followed { from: 0, there, here: list })
    }

    /// The list before all of them.
    pub fn start(&self) -> Behind {
        Behind { list: self.here.clone(), gaps: Gaps(Vec::new()), past: self.from }
    }

    /// Takes `behind`, which this list was at some of what was `done`, past the rest. With `apart`, each change of
    /// that copy's makes a gap. `None` when something the list is in was changed.
    pub fn go_on(&self, behind: &mut Behind, done: &[Done], apart: bool) -> Option<()> {
        let Behind { list, gaps, past } = behind;
        for ((p, q), there) in done.iter().zip(&self.there).skip(*past) {
            if let Some((q, level)) = q.and_then(|q| Some((q, inside(q, list)?))) {
                let (at, end) = (list[level] as usize, q.index as usize + q.removed.len());
                if at >= end {
                    list[level] = (at + q.inserted.len() - q.removed.len()) as u32;
                } else if at >= q.index as usize {
                    return None;
                }
            }
            let (p, q) = (p.filter(|p| p.container == *there), q.filter(|q| q.container == *list));
            if p.is_some() || q.is_some() {
                gaps.note(p, q, apart)?;
            }
        }
        *past = done.len();
        Some(())
    }
}

/// How many lists are kept at once: the ones this copy's waiting changes are in.
const LISTS_KEPT: usize = 8;

/// How far some lists are behind, kept while this copy's changes are put on again one after another: each has seen
/// the same as the one before it, and that one. And while one is out with the relay, which goes past the same changes
/// again, and one more, each time.
#[derive(Default)]
pub(crate) struct Kept {
    lists: Vec<(Key, Behind)>,
    went: Vec<Went>,
}

/// Which list it is, and past which of the others' changes: how many, and where the first and last are, which are
/// the same ones for as long as this is kept.
#[derive(Clone)]
pub(crate) struct Key {
    pub story: super::StoryId,
    pub others: usize,
    pub first: usize,
    pub last: usize,
    pub from: usize,
    pub start: Vec<u32>,
}

impl Kept {
    pub fn clear(&mut self) {
        *self = Kept::default();
    }

    /// The same list, past those changes or the first of them. `place` is where each is.
    pub fn take(&mut self, key: &Key, place: impl Fn(usize) -> usize) -> Option<Behind> {
        let starts = |k: &Key| k.others <= key.others && k.first == key.first && (k.others == 0 || k.last == place(k.others - 1));
        let at = self.lists.iter().position(|(k, _)| k.story == key.story && k.from == key.from && k.start == key.start && starts(k))?;
        Some(self.lists.swap_remove(at).1)
    }

    pub fn put(&mut self, key: Key, behind: Behind) {
        if self.lists.len() == LISTS_KEPT {
            self.lists.remove(0);
        }
        self.lists.push((key, behind));
    }

    /// [`past`], from where it got before.
    fn past(&mut self, steps: &[Blocks], theirs: Blocks, once: bool) -> Option<Blocks> {
        let before = self.went.iter().position(|w| all_same(&w.theirs[0], &theirs) && all_same(&w.steps[0], &steps[0]));
        let before = before.map(|at| self.went.swap_remove(at));
        let (went, all) = past(steps, theirs, once, before);
        let last = went.theirs.last().filter(|_| all).cloned();
        if self.went.len() == LISTS_KEPT {
            self.went.remove(0);
        }
        self.went.push(went);
        last
    }
}

impl Gaps {
    /// What a step there to `n` blocks from `index` on changes.
    pub fn at(&self, index: usize, n: usize) -> Touched {
        self.around(self.touched(Some((index, n)), None), Some((index, n)), None)
    }

    /// The blocks `at` a step there, as they are there and here, and `make` of them, a change to those there, as it
    /// is here. It also says whether what someone else took out as well counts once, or stands in the way.
    /// `list` is the list here. `None` when that isn't what the gaps say, or the changes don't merge.
    pub fn merge(
        &self,
        at: &Touched,
        list: &[Block],
        kept: &mut Kept,
        make: impl FnOnce(&[Arc<Block>]) -> Option<(Blocks, bool)>,
    ) -> Option<Blocks> {
        let steps = self.steps(&at.gaps, at.there.clone(), |_, i| list.get(i))?;
        let ours = list.get(at.here.clone())?;
        let last = steps.last()?;
        if last.len() != ours.len() || last.iter().zip(ours).any(|(a, b)| block_id(a) != block_id(b) || **a != *b) {
            return None;
        }
        let (theirs, once) = make(&steps[0])?;
        // Something that was changed and changed back is in nobody's way.
        kept.past(&steps, theirs.clone(), once).or_else(|| merge_changes(&steps[0], last, &theirs, once))
    }

    /// The gaps that a step to these blocks changes something in: `there`, `here` or in both.
    fn touched(&self, there: At, here: At) -> Range<usize> {
        let above =
            |g: &Gap| there.is_none_or(|(i, _)| g.there + g.was().len() <= i) && here.is_none_or(|(i, _)| g.here + g.now().len() <= i);
        let below = |g: &Gap| there.is_none_or(|(i, n)| g.there >= i + n) && here.is_none_or(|(i, n)| g.here >= i + n);
        let from = self.0.iter().take_while(|g| above(g)).count();
        from..self.0[from..].iter().rposition(|g| !below(g)).map_or(from, |k| from + k + 1)
    }

    /// From the first to the last block of such a step's and of those `gaps`.
    fn around(&self, gaps: Range<usize>, there: At, here: At) -> Touched {
        let more = |gaps: &[Gap]| gaps.iter().map(|g| g.now().len() as i64 - g.was().len() as i64).sum::<i64>();
        let inside = &self.0[gaps.clone()];
        let before = more(&self.0[..gaps.start]);
        let after = before + more(inside);
        let of = |(i, n): (usize, usize)| (i as i64, (i + n) as i64);
        let ends = there.map(of).into_iter();
        let ends = ends.chain(here.map(of).map(|(from, to)| (from - before, to - after)));
        let ends = ends.chain(inside.iter().map(|g| of((g.there, g.was().len()))));
        let (from, to) = ends.reduce(|(a, b), (c, d)| (a.min(c), b.max(d))).unwrap_or_default();
        let place = |n: i64| n.max(0) as usize;
        Touched { gaps, there: place(from)..place(to), here: place(from + before)..place(to + after) }
    }

    /// The blocks in a stretch around some gaps, as [`Gap::steps`]. `same` gives one that's in none of them, by its
    /// place there and here.
    fn steps<'a>(&self, gaps: &Range<usize>, there: Range<usize>, same: impl Fn(usize, usize) -> Option<&'a Block>) -> Option<Vec<Blocks>> {
        let gaps = &self.0[gaps.clone()];
        // What's between them, and before the first and after the last.
        let mut between = Vec::with_capacity(gaps.len() + 1);
        let mut at = there.start;
        let mut on = self.0.iter().take_while(|g| g.there < there.start).map(|g| g.now().len() as i64 - g.was().len() as i64).sum::<i64>();
        if let Some(first) = gaps.first() {
            on = first.here as i64 - first.there as i64;
        }
        let ends = gaps.iter().map(Some).chain([None]);
        for g in ends {
            let to = g.map_or(there.end, |g| g.there);
            let all = (at..to).map(|i| same(i, usize::try_from(i as i64 + on).ok()?).cloned().map(Arc::new));
            between.push(all.collect::<Option<Blocks>>()?);
            if let Some(g) = g {
                at = to + g.was().len();
                on += g.now().len() as i64 - g.was().len() as i64;
            }
        }
        // They're apart, so it's all the same whose steps come first.
        let mut step = vec![0; gaps.len()];
        let all = |step: &[usize]| {
            let mut out = between[0].clone();
            for ((g, step), after) in gaps.iter().zip(step).zip(&between[1..]) {
                out.extend_from_slice(&g.steps[*step]);
                out.extend_from_slice(after);
            }
            out
        };
        let mut out = vec![all(&step)];
        for (i, g) in gaps.iter().enumerate() {
            for k in 1..g.steps.len() {
                step[i] = k;
                out.push(all(&step));
            }
        }
        Some(out)
    }

    /// Goes past a step to this list, made `there`, `here` or in both.
    fn note(&mut self, there: Option<&Splice>, here: Option<&Splice>, apart: bool) -> Option<()> {
        #[cfg(test)]
        WORK.set(WORK.get() + 1);
        let at = |s: Option<&Splice>| s.map(|s| (s.index as usize, s.removed.len()));
        let grows = |s: Option<&Splice>| s.map_or(0, |s| s.inserted.len() as i64 - s.removed.len() as i64);
        let mut touched = self.touched(at(there), at(here));
        // What's put in where something was taken out may be that again: someone's change to it brought it back.
        if let (None, Some(s)) = (there, here.filter(|s| s.removed.is_empty())) {
            let i = s.index as usize;
            let back = |g: &Gap| g.was().iter().filter_map(|b| block_id(b)).any(|id| s.inserted.iter().any(|b| block_id(b) == Some(id)));
            let again = |g: &Gap| (g.here..=g.here + g.now().len()).contains(&i) && (g.now().is_empty() || back(g));
            if let (Some(first), Some(last)) = (self.0.iter().position(again), self.0.iter().rposition(again)) {
                touched = if touched.is_empty() { first..last + 1 } else { touched.start.min(first)..touched.end.max(last + 1) };
            }
        }
        let window = self.around(touched.clone(), at(there), at(here));
        let is = |s: Option<&Splice>, all: &Range<usize>| at(s) == Some((all.start, all.len()));
        let alone = touched.is_empty() && is(there, &window.there) && is(here, &window.here) && grows(there) == grows(here);
        let mut gap = None;
        if apart || !alone {
            let of = |s: Option<&'_ Splice>, i: usize| s.and_then(|s| Some((s.index as usize, i.checked_sub(s.index as usize)?)));
            let same = |i: usize, k: usize| {
                let there = there.filter(|_| of(there, i).is_some()).and_then(|s| s.removed.get(i - s.index as usize));
                there.or_else(|| here.filter(|_| of(here, k).is_some()).and_then(|s| s.removed.get(k - s.index as usize)))
            };
            let mut steps = self.steps(&touched, window.there.clone(), same)?;
            match (there, here) {
                (Some(there), here) => {
                    let was = replaced(&steps[0], there.index as usize - window.there.start, there)?;
                    match here {
                        // Not here any more: what's here goes back to before it, and on from there.
                        None => steps.insert(0, was),
                        Some(here) => {
                            let now = replaced(steps.last()?, here.index as usize - window.here.start, here)?;
                            steps = match past(&steps, was.clone(), true, None) {
                                (Went { theirs, .. }, true)
                                    if theirs.len() > 1 && theirs.last().is_some_and(|last| all_same(last, &now)) =>
                                {
                                    theirs
                                }
                                _ => vec![was, now],
                            };
                        }
                    }
                }
                (None, Some(here)) => {
                    let now = replaced(steps.last()?, here.index as usize - window.here.start, here)?;
                    push_step(&mut steps, now);
                }
                (None, None) => {}
            }
            let nothing = steps.first().is_some_and(|b| b.is_empty()) && steps.last().is_some_and(|b| b.is_empty());
            gap = (!nothing).then_some(Gap { there: window.there.start, here: window.here.start, steps });
        }
        for g in &mut self.0[touched.end..] {
            g.there = (g.there as i64 + grows(there)) as usize;
            g.here = (g.here as i64 + grows(here)) as usize;
        }
        self.0.splice(touched, gap);
        Some(())
    }
}

/// Adds what some blocks became. Typing goes on as one step.
fn push_step(steps: &mut Vec<Blocks>, now: Blocks) {
    fn paras(all: &[Arc<Block>]) -> Option<Vec<&office_core::model::Paragraph>> {
        all.iter().map(|b| if let Block::Paragraph(p) = &**b { Some(p) } else { None }).collect()
    }
    if let [.., base, mid] = &steps[..] {
        let goes_on = matches!((paras(base), paras(mid), paras(&now)), (Some(b), Some(m), Some(n)) if merge::carries_on(&b, &m, &n));
        if goes_on || steps.len() > MOST_STEPS {
            steps.pop();
        }
    }
    steps.push(now);
}
