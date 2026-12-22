//! Undoing an agent's changes in a Word document (see `office_engine::trail`).
//!
//! Each story the changes touched is followed as a list of slots, one per block: what's there
//! now and what would be there without the agent's changes. A paragraph a person changed after the
//! agent merges as two people's changes at once do ([`merge::paragraph`]); where that can't be
//! done, it stays as the person left it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use office_core::model::{Block, Cell, Origin, Paragraph, Table};
use office_core::xml::{ns, Element};
use office_engine::collab;
use office_engine::edit::Splice;
use office_engine::merge::{self, same};
use office_engine::pos::blocks_at;
use office_engine::text;
use office_engine::trail::Undoes;
use serde_json::{json, Value};

use super::history::para_id;
use super::{StoryId, WStep, WordView};

/// The most block pairs compared to find which blocks a change left in place.
const MAX_PAIRS: usize = 1_000_000;

/// One block, as it is now and as it would be without the agent's changes. `None` where there's
/// no such block.
struct Slot {
    without: Option<Block>,
    now: Option<Block>,
    /// The agent's changes touched it.
    touched: bool,
    /// The agent's changes that split it, or joined others into it: text went between these
    /// blocks, so they stay or go back together.
    groups: Vec<usize>,
    /// The one of them that took it away, and what it was then.
    gone: Option<(usize, Block)>,
}

impl Slot {
    fn person(b: Block) -> Slot {
        Slot { without: Some(b.clone()), now: Some(b), touched: false, groups: Vec::new(), gone: None }
    }
}

struct Story {
    id: StoryId,
    slots: Vec<Slot>,
    /// Places where the agent's changes stay, since a person changed the same thing after.
    kept: usize,
    /// Changes of the agent's that split or joined blocks, and those among them that stay.
    groups: usize,
    stay: HashSet<usize>,
}

fn same_block(a: &Block, b: &Block) -> bool {
    a == b || matches!((a, b), (Block::Paragraph(a), Block::Paragraph(b)) if para_id(a).is_some() && para_id(a) == para_id(b))
}

/// Which of `new` each of `old` became, in order: the same block or paragraph id, then blocks
/// between those one for one where as many went as came.
fn align<T>(old: &[T], new: &[T], eq: impl Fn(&T, &T) -> bool) -> Vec<Option<usize>> {
    let mut out = vec![None; old.len()];
    let prefix = old.iter().zip(new).take_while(|(a, b)| eq(a, b)).count();
    let suffix = old[prefix..].iter().rev().zip(new[prefix..].iter().rev()).take_while(|(a, b)| eq(a, b)).count();
    let (o, n) = (&old[prefix..old.len() - suffix], &new[prefix..new.len() - suffix]);
    (0..prefix).for_each(|i| out[i] = Some(i));
    (0..suffix).for_each(|i| out[old.len() - 1 - i] = Some(new.len() - 1 - i));
    if !o.is_empty() && !n.is_empty() && o.len().saturating_mul(n.len()) <= MAX_PAIRS {
        // The longest run of blocks in both, in order.
        let w = n.len() + 1;
        let mut len = vec![0u32; (o.len() + 1) * w];
        let mut eqs = vec![false; o.len() * n.len()];
        for i in (0..o.len()).rev() {
            for j in (0..n.len()).rev() {
                let e = eq(&o[i], &n[j]);
                eqs[i * n.len() + j] = e;
                len[i * w + j] = if e { len[(i + 1) * w + j + 1] + 1 } else { len[(i + 1) * w + j].max(len[i * w + j + 1]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < o.len() && j < n.len() {
            if eqs[i * n.len() + j] {
                out[prefix + i] = Some(prefix + j);
                i += 1;
                j += 1;
            } else if len[(i + 1) * w + j] >= len[i * w + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    let (mut i, mut last) = (0, 0);
    while i < old.len() {
        if let Some(j) = out[i] {
            last = j + 1;
            i += 1;
            continue;
        }
        let end = (i..old.len()).find(|&k| out[k].is_some()).unwrap_or(old.len());
        let next = out.get(end).copied().flatten().unwrap_or(new.len());
        if end - i == next - last {
            (i..end).for_each(|k| out[k] = Some(last + k - i));
        }
        i = end;
    }
    out
}

/// `theirs`, a person's change to `base`, made to `ours` instead, which is `base` without the
/// agent's changes. Where they can't be told apart, theirs whole, and one more is `kept`.
fn merge_block(base: &Block, ours: &Block, theirs: &Block, kept: &mut usize) -> Block {
    if let Some(b) = merge::pick(base, ours, theirs, false) {
        return b;
    }
    let merged = match (base, ours, theirs) {
        (Block::Paragraph(b), Block::Paragraph(o), Block::Paragraph(t)) => merge::paragraph(b, o, t).map(Block::Paragraph),
        (Block::Table(b), Block::Table(o), Block::Table(t)) => merge_table(b, o, t, kept).map(Block::Table),
        _ => None,
    };
    merged.unwrap_or_else(|| {
        *kept += 1;
        theirs.clone()
    })
}

fn merge_blocks(base: &[Block], ours: &[Block], theirs: &[Block], kept: &mut usize) -> Vec<Block> {
    if let Some(b) = merge::pick(&base.to_vec(), &ours.to_vec(), &theirs.to_vec(), false) {
        return b;
    }
    if base.len() == ours.len() && base.len() == theirs.len() {
        return base.iter().zip(ours).zip(theirs).map(|((b, o), t)| merge_block(b, o, t, kept)).collect();
    }
    *kept += 1;
    theirs.to_vec()
}

/// A table merges cell by cell when the person's change left its rows and columns alone; rows the
/// agent added or deleted are matched by what's in them.
fn merge_table(base: &Table, ours: &Table, theirs: &Table, kept: &mut usize) -> Option<Table> {
    let shell = |t: &Table| Table { rows: Vec::new(), ..t.clone() };
    let bare = merge::pick(&shell(base), &shell(ours), &shell(theirs), false)?;
    let cells = |a: &[Cell], b: &[Cell]| a.len() == b.len();
    if base.rows.len() != theirs.rows.len() || base.rows.iter().zip(&theirs.rows).any(|(a, b)| !cells(&a.cells, &b.cells)) {
        return None;
    }
    let at = align(&ours.rows, &base.rows, |a, b| a == b);
    if at.iter().enumerate().any(|(i, j)| j.is_some_and(|j| !cells(&ours.rows[i].cells, &base.rows[j].cells))) {
        return None;
    }
    let mut rows = Vec::new();
    // Rows only the agent's changes put in go, unless the person changed something in them.
    let agents = |from: usize, to: usize, rows: &mut Vec<_>, kept: &mut usize| {
        for k in from..to {
            if !same(&base.rows[k], &theirs.rows[k]) {
                *kept += 1;
                rows.push(theirs.rows[k].clone());
            }
        }
    };
    let mut next = 0;
    for (o, j) in ours.rows.iter().zip(&at) {
        let Some(j) = *j else {
            rows.push(o.clone());
            continue;
        };
        agents(next, j, &mut rows, kept);
        next = j + 1;
        let (b, t) = (&base.rows[j], &theirs.rows[j]);
        let empty = |r: &office_core::model::Row| office_core::model::Row { cells: Vec::new(), ..r.clone() };
        let mut row = merge::pick(&empty(b), &empty(o), &empty(t), true)?;
        for ((b, o), t) in b.cells.iter().zip(&o.cells).zip(&t.cells) {
            let empty = |c: &Cell| Cell { blocks: Vec::new(), ..c.clone() };
            let mut cell = merge::pick(&empty(b), &empty(o), &empty(t), true)?;
            cell.blocks = merge_blocks(&b.blocks, &o.blocks, &t.blocks, kept);
            row.cells.push(cell);
        }
        rows.push(row);
    }
    agents(next, base.rows.len(), &mut rows, kept);
    (!rows.is_empty()).then_some(Table { rows, ..bare })
}

impl Story {
    /// The slot of the `index`th block there is now; past the last, the end.
    fn slot(&self, index: usize) -> usize {
        self.slots.iter().enumerate().filter(|(_, s)| s.now.is_some()).nth(index).map_or(self.slots.len(), |(i, _)| i)
    }

    /// The slots from `start` on of blocks the agent's changes deleted that are `blocks`, all of
    /// them in order, or none.
    fn gone_after(&self, start: usize, blocks: &[Block]) -> Vec<usize> {
        let mut gone = self.slots.iter().enumerate().skip(start).take_while(|(_, s)| s.now.is_none());
        let is = |s: &Slot, b: &Block| s.without.as_ref().is_some_and(|w| same_block(w, b));
        blocks.iter().map(|b| gone.find(|(_, s)| is(s, b)).map(|(i, _)| i)).collect::<Option<_>>().unwrap_or_default()
    }

    /// A slot's block becomes `new`, by the agent or someone else.
    fn change(&mut self, slot: usize, new: Block, agent: bool) {
        let s = &mut self.slots[slot];
        if agent {
            s.touched = true;
        } else {
            let was = s.now.as_ref().expect("a block there now");
            s.without = match &s.without {
                Some(o) => {
                    let kept = self.kept;
                    let b = merge_block(was, o, &new, &mut self.kept);
                    if self.kept > kept {
                        self.stay.extend(&s.groups);
                    }
                    Some(b)
                }
                // The agent's own block, which a person has changed since: theirs now.
                None if same(was, &new) => None,
                None => {
                    self.kept += 1;
                    self.stay.extend(&s.groups);
                    Some(new.clone())
                }
            };
        }
        s.now = Some(new);
    }

    fn splice(&mut self, s: &Splice, agent: bool) -> Option<()> {
        if let Some((&top, rest)) = s.container.split_first() {
            // In a table: a change to that table.
            let slot = self.slot(top as usize);
            let mut tmp = vec![self.slots.get(slot)?.now.clone()?];
            let inner = Splice { container: [&[0], rest].concat(), ..s.clone() };
            blocks_at(&tmp, &inner.container)?;
            inner.apply(&mut tmp);
            self.change(slot, tmp.pop()?, agent);
            return Some(());
        }
        let (index, n) = (s.index as usize, s.removed.len());
        let start = self.slot(index);
        let end = if n == 0 { start } else { self.slot(index + n - 1) + 1 };
        let at = align(&s.removed, &s.inserted, same_block);
        let mut placed: Vec<bool> = vec![false; s.inserted.len()];
        at.iter().flatten().for_each(|&j| placed[j] = true);
        // Blocks a person only moved keep what they'd be without the agent's changes.
        let mut moved: Vec<Option<Slot>> = s.inserted.iter().map(|_| None).collect();
        let slots: Vec<Slot> = self.slots.splice(start..end, []).collect();
        let mut out: Vec<Slot> = Vec::with_capacity(slots.len() + s.inserted.len());
        let mut plan: Vec<(Slot, Option<usize>, bool)> = Vec::with_capacity(slots.len());
        let mut i = 0;
        for slot in slots {
            if slot.now.is_none() {
                plan.push((slot, None, true));
                continue;
            }
            let to = at[i];
            if to.is_none() && !agent {
                if let Some(j) = (0..s.inserted.len()).find(|&j| !placed[j] && same_block(&s.removed[i], &s.inserted[j])) {
                    placed[j] = true;
                    moved[j] = Some(slot);
                    i += 1;
                    continue;
                }
            }
            plan.push((slot, to, false));
            i += 1;
        }
        let mut next = 0;
        // A change that leaves more blocks or fewer, and one of them different, may have moved
        // text between them. So may one that puts another paragraph in one's place.
        let differs = |(i, j): (usize, &Option<usize>)| j.is_some_and(|j| s.removed[i] != s.inserted[j]);
        let other = |(i, j): (usize, &Option<usize>)| {
            j.is_some_and(|j| match (&s.removed[i], &s.inserted[j]) {
                (Block::Paragraph(a), Block::Paragraph(b)) => para_id(a) != para_id(b),
                _ => false,
            })
        };
        let moves = if n == s.inserted.len() { n > 1 && at.iter().enumerate().any(other) } else { at.iter().enumerate().any(differs) };
        let regroups = agent && moves;
        self.groups += usize::from(regroups);
        let group = regroups.then_some(self.groups);
        let mut add = |from: usize, to: usize, out: &mut Vec<Slot>, story: &mut Story| {
            for j in from..to {
                let new = s.inserted[j].clone();
                // A block the agent's changes deleted that's put back where it was: its undo.
                if agent {
                    let gone = |s: &&mut Slot| s.without.as_ref().is_some_and(|w| same_block(w, &new));
                    let before = if out.iter().all(|s| s.now.is_none()) { &mut story.slots[..start] } else { &mut [] };
                    let mut near = out.iter_mut().rev().chain(before.iter_mut().rev()).take_while(|s| s.now.is_none());
                    if let Some(slot) = near.find(gone) {
                        slot.now = Some(new);
                        continue;
                    }
                }
                out.push(match moved[j].take() {
                    Some(slot) => {
                        story.slots.push(slot);
                        let last = story.slots.len() - 1;
                        story.change(last, new, false);
                        story.slots.pop().expect("just pushed")
                    }
                    None if agent => Slot { without: None, now: Some(new), touched: true, groups: group.into_iter().collect(), gone: None },
                    None => Slot::person(new),
                });
            }
        };
        for (slot, to, gone) in plan {
            match to {
                _ if gone => out.push(slot),
                Some(j) => {
                    add(next, j, &mut out, self);
                    next = j + 1;
                    self.slots.push(slot);
                    let last = self.slots.len() - 1;
                    self.change(last, s.inserted[j].clone(), agent);
                    let mut slot = self.slots.pop().expect("just pushed");
                    slot.groups.extend(group);
                    out.push(slot);
                }
                // Deleted by the agent: it would still be there. By a person: it's gone either way.
                None if agent && (slot.without.is_some() || !slot.groups.is_empty()) => {
                    let gone = slot.now.map(|b| (group.unwrap_or(0), b));
                    out.push(Slot { now: None, touched: true, gone, ..slot });
                }
                None if !agent => self.stay.extend(&slot.groups),
                None => {}
            }
        }
        // Deleted blocks can be just past the end too, when what's before them changed with them.
        let ahead = if agent { self.gone_after(start, &s.inserted[next..]) } else { Vec::new() };
        if ahead.is_empty() {
            add(next, s.inserted.len(), &mut out, self);
        }
        for (slot, new) in ahead.into_iter().zip(&s.inserted[next..]) {
            self.slots[slot].now = Some(new.clone());
        }
        self.slots.splice(start..start, out);
        Some(())
    }
}

/// `p` with the section settings `now` has: headers and footers are added to them outside the
/// undo steps, so what the steps say may be behind.
fn with_section(mut p: Paragraph, now: &Paragraph) -> Paragraph {
    let section = |p: &Paragraph| p.origin.get().and_then(|o| o.path(ns::W, &["pPr", "sectPr"])).cloned();
    let (was, is) = (section(&p), section(now));
    if was.as_ref().map(Element::to_xml_string) == is.as_ref().map(Element::to_xml_string) {
        return p;
    }
    let mut root = p.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "p"));
    if root.child(ns::W, "pPr").is_none() {
        root.children.insert(0, office_core::xml::Node::Element(Element::new(ns::W, "pPr")));
    }
    if let Some(ppr) = root.child_mut(ns::W, "pPr") {
        ppr.children.retain(|n| !matches!(n, office_core::xml::Node::Element(e) if e.is(ns::W, "sectPr")));
        if let Some(is) = is {
            // Before the paragraph's own formatting change, which comes last.
            let at = ppr.children.iter().position(|n| matches!(n, office_core::xml::Node::Element(e) if e.is(ns::W, "pPrChange")));
            ppr.children.insert(at.unwrap_or(ppr.children.len()), office_core::xml::Node::Element(is));
        }
    }
    p.origin = Origin::new(root);
    p
}

impl WordView {
    /// Changes by copy `client`, an agent's, can be undone here from now on.
    pub fn collab_watch(&mut self, client: &str) {
        self.trail.get_or_insert_default().watch(client);
    }

    /// Takes back the changes agents' copies `clients` made, from the relay's number `from` on,
    /// as one change of this copy's; everyone else's stay. With `dry`, only says what it would
    /// do: `{ changed, kept }`, where `kept` counts the places that stay because someone else
    /// changed the same thing after.
    pub fn collab_undo(&mut self, clients: &[String], from: u64, dry: bool) -> Value {
        let trail = collab::trail_since(self, clients, from);
        let (steps, kept) = self.without(&trail).unwrap_or_default();
        let changed = steps.len();
        if changed > 0 && !dry {
            let undoes = Undoes { clients: clients.to_vec(), from };
            collab::undoing(self, Some(undoes.clone()), |v| v.take_back(steps));
            self.history.mark_undoes(undoes);
        }
        json!({ "changed": changed, "kept": kept })
    }

    fn take_back(&mut self, steps: Vec<WStep>) {
        let before = (self.story, self.sel.clone());
        self.pending = None;
        for step in &steps {
            self.redo_step(step);
            self.note_step(step, false);
        }
        self.unrecorded = false;
        self.revisions_unchecked = false;
        self.revisions_changed();
        collab::Shared::restore(self, before.clone(), &steps);
        self.shared_made(&steps);
        self.history.record(steps, before, (self.story, self.sel.clone()), None);
        self.stale = true;
        self.goal_x = None;
        self.caret_near = None;
    }

    /// The steps from the document as it is to what it would be without the agent's changes in
    /// `trail`, and how many places stay as they are. `None` if the document isn't where the
    /// changes left it.
    fn without(&self, trail: &[(bool, Arc<Vec<WStep>>)]) -> Option<(Vec<WStep>, usize)> {
        let steps: Vec<(bool, &WStep)> = trail.iter().flat_map(|(agent, steps)| steps.iter().map(|s| (*agent, s))).collect();
        // Only the stories the agent touched. What a section's settings are is in the body.
        let mut ids: Vec<StoryId> = Vec::new();
        for (agent, s) in &steps {
            let id = match s {
                WStep::Text(id, _) => *id,
                WStep::Origin { block: Some(_), .. } => StoryId::Body,
                _ => continue,
            };
            if *agent && !ids.contains(&id) {
                ids.push(id);
            }
        }
        let mut out = Vec::new();
        let mut kept = 0;
        for id in ids {
            let story = self.follow(id, &steps)?;
            let stays = story.kept;
            let back = self.back(story, &steps);
            // However the changes went together, only what the agent wrote may go.
            if self.loses_words(id, &steps, &back) {
                kept += stays.max(1);
                continue;
            }
            kept += stays;
            out.extend(back);
        }
        // The last section's settings, which the document holds.
        let (mut without, mut now) = (None::<Origin>, None::<Origin>);
        for (agent, s) in &steps {
            let WStep::Origin { block: None, before, after } = s else { continue };
            let was = without.get_or_insert_with(|| before.clone());
            if !agent {
                if !same_origin(was, before) && !same_origin(before, after) {
                    kept += 1;
                }
                if !same_origin(before, after) {
                    *was = after.clone();
                }
            }
            now = Some(after.clone());
        }
        if let (Some(without), Some(now)) = (without, now) {
            // A header added since is in the settings but not in the steps.
            if same_origin(&now, &self.doc.origin) && !same_origin(&now, &without) {
                out.push(WStep::Origin { block: None, before: self.doc.origin.clone(), after: without });
            }
        }
        Some((out, kept))
    }

    /// Whether `back` would take a word out of a story that isn't one the agent put in.
    fn loses_words(&self, id: StoryId, steps: &[(bool, &WStep)], back: &[WStep]) -> bool {
        let mut left: HashMap<String, i64> = HashMap::new();
        // Only the blocks that change can lose any.
        for s in back {
            if let WStep::Text(_, s) = s {
                words(&s.removed, 1, &mut left);
                words(&s.inserted, -1, &mut left);
            }
        }
        for (agent, s) in steps {
            match s {
                WStep::Text(st, s) if *agent && *st == id => {
                    let mut new = HashMap::new();
                    words(&s.inserted, 1, &mut new);
                    words(&s.removed, -1, &mut new);
                    for (word, n) in new.into_iter().filter(|(_, n)| *n > 0) {
                        if let Some(left) = left.get_mut(&word) {
                            *left -= n;
                        }
                    }
                }
                _ => {}
            }
        }
        left.values().any(|n| *n > 0)
    }

    /// Follows one story from before the first change to now.
    fn follow(&self, id: StoryId, steps: &[(bool, &WStep)]) -> Option<Story> {
        let mut blocks = self.blocks(id).to_vec();
        for (_, s) in steps.iter().rev() {
            match s {
                WStep::Text(st, s) if *st == id => {
                    let (i, n) = (s.index as usize, s.inserted.len());
                    if blocks_at(&blocks, &s.container)?.get(i..i + n)? != s.inserted {
                        return None;
                    }
                    s.undo(&mut blocks);
                }
                WStep::Origin { block: Some(b), before, .. } if id == StoryId::Body => {
                    if let Block::Paragraph(p) = blocks.get_mut(*b as usize)? {
                        p.origin = before.clone();
                    }
                }
                _ => {}
            }
        }
        let mut story = Story { id, slots: blocks.into_iter().map(Slot::person).collect(), kept: 0, groups: 0, stay: HashSet::new() };
        for (agent, s) in steps {
            match s {
                WStep::Text(st, s) if *st == id => story.splice(s, *agent)?,
                WStep::Origin { block: Some(b), after, .. } if id == StoryId::Body => {
                    let slot = story.slot(*b as usize);
                    let Some(Block::Paragraph(p)) = story.slots.get(slot).and_then(|s| s.now.clone()) else { continue };
                    story.change(slot, Block::Paragraph(Paragraph { origin: after.clone(), ..p }), *agent);
                }
                _ => {}
            }
        }
        Some(story)
    }

    /// The splices from a story as it is to what it would be, in order.
    fn back(&self, story: Story, steps: &[(bool, &WStep)]) -> Vec<WStep> {
        let live = self.blocks(story.id);
        // A block that stays keeps every block it traded text with.
        let mut stay = story.stay;
        loop {
            let more: Vec<usize> = story
                .slots
                .iter()
                .filter(|s| match &s.gone {
                    // Taken into a block that stays, so it isn't coming back whole.
                    Some((g, _)) if s.now.is_none() => stay.contains(g),
                    _ => s.now.is_some() && s.groups.iter().any(|g| stay.contains(g)),
                })
                .flat_map(|s| s.groups.iter().copied())
                .filter(|g| !stay.contains(g))
                .collect();
            if more.is_empty() {
                break;
            }
            stay.extend(more);
        }
        let stays = |groups: &[usize]| groups.iter().any(|g| stay.contains(g));
        // A paragraph the agent moved and a person then changed is where the agent put it, and
        // only there.
        let id = |b: &Option<Block>| match b {
            Some(Block::Paragraph(p)) => para_id(p).map(str::to_string),
            _ => None,
        };
        let there: HashSet<String> = story.slots.iter().filter(|s| s.touched && s.now.is_some()).filter_map(|s| id(&s.without)).collect();
        let sections = steps.iter().any(|(agent, s)| *agent && matches!(s, WStep::Origin { block: Some(_), .. }));
        let mut out: Vec<Splice> = Vec::new();
        let (mut now, mut without) = (0usize, 0usize);
        let mut open = false;
        let mut last = None;
        for s in story.slots {
            let is = s.now.is_some().then(|| live.get(now).cloned()).flatten();
            let was = match (s.without, &is) {
                (w, None) if id(&w).is_some_and(|id| there.contains(&id)) => None,
                _ if s.now.is_some() && stays(&s.groups) => is.clone(),
                // What was in it is in a block that stays.
                (_, None) if s.gone.as_ref().is_some_and(|(g, _)| stay.contains(g)) => None,
                // Its other half stays, and the agent took it away later.
                (None, None) if stays(&s.groups) => s.gone.map(|(_, b)| b),
                (Some(Block::Paragraph(p)), Some(Block::Paragraph(n))) if s.touched && !sections => {
                    Some(Block::Paragraph(with_section(p, n)))
                }
                (w, _) => w,
            };
            let changed = s.touched
                && match (&was, &is) {
                    (Some(a), Some(b)) => !same(a, b),
                    (None, None) => false,
                    _ => true,
                };
            if changed {
                if !open {
                    out.push(Splice { container: Vec::new(), index: without as u32, removed: Vec::new(), inserted: Vec::new() });
                }
                let splice = out.last_mut().expect("just opened");
                splice.removed.extend(is.clone());
                splice.inserted.extend(was.clone());
            }
            // A block that's in neither doesn't come between two that changed.
            open = changed || (open && is.is_none() && was.is_none());
            now += usize::from(is.is_some());
            if was.is_some() {
                without += 1;
                last = was;
            }
        }
        // A story is never empty, and ends with a paragraph.
        if !out.is_empty() && !matches!(last, Some(Block::Paragraph(_))) {
            let end = out.last_mut().expect("a splice");
            if end.index as usize + end.inserted.len() == without {
                end.inserted.push(Block::Paragraph(Paragraph::default()));
            } else {
                out.push(Splice {
                    container: Vec::new(),
                    index: without as u32,
                    removed: Vec::new(),
                    inserted: vec![Block::Paragraph(Paragraph::default())],
                });
            }
        }
        out.into_iter().map(|s| WStep::Text(story.id, s)).collect()
    }
}

/// Adds `by` for each time each word is in `blocks`.
fn words(blocks: &[Block], by: i64, into: &mut HashMap<String, i64>) {
    for b in blocks {
        match b {
            Block::Paragraph(p) => {
                for w in text::flat(p).text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
                    *into.entry(w.to_string()).or_default() += by;
                }
            }
            Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).for_each(|c| words(&c.blocks, by, into)),
            _ => {}
        }
    }
}

fn same_origin(a: &Origin, b: &Origin) -> bool {
    a.id() == b.id() || a.get().map(Element::to_xml_string) == b.get().map(Element::to_xml_string)
}
