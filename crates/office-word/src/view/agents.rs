//! Undoing an agent's changes in a Word document (see `office_engine::trail`).
//!
//! Each story the changes touched is followed as a list of slots, one per block: what's there
//! now and what would be there without the agent's changes. A paragraph a person changed after the
//! agent merges as two people's changes at once do ([`merge::paragraph`]); where that can't be
//! done, it stays as the person left it.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use office_core::model::{Block, Origin, Paragraph, Table};
use office_core::sort::sort_by;
use office_core::xml::{ns, Element};
use office_engine::collab;
use office_engine::edit::Splice;
use office_engine::merge::{self, same};
use office_engine::pos::blocks_at;
use office_engine::text;
use office_engine::trail::{Undoes, Undone};
use serde_json::Value;

use super::history::para_id;
use super::style_edit::{base_of, take_all, uses, StyleStep};
use super::{StoryId, WStep, WordView};
use crate::styles;
use crate::word;

/// The most block pairs compared to find which blocks a change left in place.
const MAX_PAIRS: usize = 1_000_000;

/// One block, as it is now and as it would be without the agent's changes. `None` where there's
/// no such block.
struct Slot {
    without: Option<Rc<Block>>,
    now: Option<Rc<Block>>,
    /// The agent's changes touched it.
    touched: bool,
    /// The agent's changes that split it, or joined others into it: text went between these
    /// blocks, so they stay or go back together.
    groups: Vec<usize>,
    /// The one of them that took it away, and what it was then.
    gone: Option<(usize, Rc<Block>)>,
}

impl Slot {
    fn person(b: Block) -> Slot {
        let b = Rc::new(b);
        Slot { without: Some(b.clone()), now: Some(b), touched: false, groups: Vec::new(), gone: None }
    }
}

struct Story {
    id: StoryId,
    slots: Vec<Slot>,
    /// Places where the agent's changes stay, since a person changed the same thing after.
    kept: usize,
    /// For each change of the agent's that split or joined blocks (0 is none), whether it stays.
    stay: Vec<bool>,
}

fn same_block(a: &Block, b: &Block) -> bool {
    a == b || matches!((a, b), (Block::Paragraph(a), Block::Paragraph(b)) if para_id(a).is_some() && para_id(a) == para_id(b))
}

/// Which of `new` each of `old` became, in order: the same block or paragraph id, then blocks
/// between those one for one where as many went as came.
///
/// Not generic, as everything here is compiled into a module every document loads.
fn align(old: usize, new: usize, eq: &dyn Fn(usize, usize) -> bool) -> Vec<Option<usize>> {
    let mut out = vec![None; old];
    let least = old.min(new);
    let mut prefix = 0;
    while prefix < least && eq(prefix, prefix) {
        out[prefix] = Some(prefix);
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < least - prefix && eq(old - 1 - suffix, new - 1 - suffix) {
        out[old - 1 - suffix] = Some(new - 1 - suffix);
        suffix += 1;
    }
    let (o, n) = (old - prefix - suffix, new - prefix - suffix);
    if o > 0 && n > 0 && o.saturating_mul(n) <= MAX_PAIRS {
        // The longest run of blocks in both, in order.
        let w = n + 1;
        let mut len = vec![0u32; (o + 1) * w];
        let mut eqs = vec![0u32; o * n];
        for i in (0..o).rev() {
            for j in (0..n).rev() {
                let e = eq(prefix + i, prefix + j);
                eqs[i * n + j] = u32::from(e);
                len[i * w + j] = if e { len[(i + 1) * w + j + 1] + 1 } else { len[(i + 1) * w + j].max(len[i * w + j + 1]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < o && j < n {
            if eqs[i * n + j] != 0 {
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
    while i < old {
        if let Some(j) = out[i] {
            last = j + 1;
            i += 1;
            continue;
        }
        let end = (i..old).find(|&k| out[k].is_some()).unwrap_or(old);
        let next = out.get(end).copied().flatten().unwrap_or(new);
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
        // The person put back what the agent changed: that's not typing it twice.
        (_, Block::Paragraph(o), Block::Paragraph(t)) if merge::same_paragraph(o, t) => return ours.clone(),
        (Block::Paragraph(b), Block::Paragraph(o), Block::Paragraph(t)) => merge::paragraph(b, o, t).map(Block::Paragraph),
        (Block::Table(b), Block::Table(o), Block::Table(t)) => merge_table(b, o, t).map(Block::Table),
        _ => None,
    };
    merged.unwrap_or_else(|| {
        *kept += 1;
        theirs.clone()
    })
}

/// A table merges cell by cell when it has the same rows and columns all along: a cell the person
/// left alone is as it'd be without the agent's changes.
fn merge_table(base: &Table, ours: &Table, theirs: &Table) -> Option<Table> {
    let mut out = theirs.clone();
    if base.rows.len() != ours.rows.len() || base.rows.len() != theirs.rows.len() {
        return None;
    }
    for ((b, o), t) in base.rows.iter().zip(&ours.rows).zip(&mut out.rows) {
        if b.cells.len() != o.cells.len() || b.cells.len() != t.cells.len() {
            return None;
        }
        for ((b, o), t) in b.cells.iter().zip(&o.cells).zip(&mut t.cells) {
            if b.blocks.len() == t.blocks.len() && b.blocks.iter().zip(&t.blocks).all(|(b, t)| same(b, t)) {
                t.blocks.clone_from(&o.blocks);
            }
        }
    }
    Some(out)
}

impl Story {
    /// The slot of the `index`th block there is now; past the last, the end.
    fn slot(&self, index: usize) -> usize {
        self.slots.iter().enumerate().filter(|(_, s)| s.now.is_some()).nth(index).map_or(self.slots.len(), |(i, _)| i)
    }

    /// A slot's block becomes `new`, by the agent or someone else.
    fn change(&mut self, slot: usize, new: Block, agent: bool) {
        let s = &mut self.slots[slot];
        let new = Rc::new(new);
        if agent {
            s.touched = true;
        } else {
            let was = s.now.as_ref().expect("a block there now");
            let kept = self.kept;
            s.without = match &s.without {
                Some(o) => Some(Rc::new(merge_block(was, o, &new, &mut self.kept))),
                // The agent's own block, which a person has changed since: theirs now.
                None if same(&**was, &*new) => None,
                None => {
                    self.kept += 1;
                    Some(new.clone())
                }
            };
            if self.kept > kept {
                s.groups.iter().for_each(|&g| self.stay[g] = true);
            }
        }
        s.now = Some(new);
    }

    /// Puts block `j` of a splice in at the end.
    fn put(&mut self, s: &Splice, j: usize, agent: bool, group: Option<usize>) {
        let new = &s.inserted[j];
        if !agent {
            return self.slots.push(Slot::person(new.clone()));
        }
        // A block the agent's changes deleted that's put back where it was: its undo.
        for slot in self.slots.iter_mut().rev() {
            if slot.now.is_some() {
                break;
            }
            if slot.without.as_ref().is_some_and(|w| same_block(w, new)) {
                slot.now = Some(Rc::new(new.clone()));
                return;
            }
        }
        let groups = group.into_iter().collect();
        self.slots.push(Slot { without: None, now: Some(Rc::new(new.clone())), touched: true, groups, gone: None });
    }

    fn splice(&mut self, s: &Splice, agent: bool) -> Option<()> {
        if let Some((&top, rest)) = s.container.split_first() {
            // In a table: a change to that table.
            let slot = self.slot(top as usize);
            let mut tmp = vec![Block::clone(self.slots.get(slot)?.now.as_ref()?)];
            let inner = Splice { container: [&[0], rest].concat(), ..s.clone() };
            blocks_at(&tmp, &inner.container)?;
            inner.apply(&mut tmp);
            self.change(slot, tmp.pop()?, agent);
            return Some(());
        }
        let (index, n, m) = (s.index as usize, s.removed.len(), s.inserted.len());
        let start = self.slot(index);
        let end = if n == 0 { start } else { self.slot(index + n - 1) + 1 };
        let mut old = self.slots.split_off(start);
        let mut after = old.split_off(end - start);
        let at = align(n, m, &|i, j| same_block(&s.removed[i], &s.inserted[j]));

        // A change that leaves more blocks or fewer, and one of them different, may have moved
        // text between them. So may one that puts another paragraph in one's place.
        let mut group = None;
        if agent {
            let traded = |(i, j): (usize, &Option<usize>)| {
                let Some(j) = *j else { return false };
                match (&s.removed[i], &s.inserted[j]) {
                    (Block::Paragraph(a), Block::Paragraph(b)) if n == m => n > 1 && para_id(a) != para_id(b),
                    (a, b) => n != m && a != b,
                }
            };
            if at.iter().enumerate().any(traded) {
                group = Some(self.stay.len());
                self.stay.push(false);
            }
        }
        let (mut i, mut next) = (0, 0);
        for mut slot in old {
            if slot.now.is_none() {
                self.slots.push(slot);
                continue;
            }
            i += 1;
            match at[i - 1] {
                Some(j) => {
                    while next < j {
                        self.put(s, next, agent, group);
                        next += 1;
                    }
                    next = j + 1;
                    slot.groups.extend(group);
                    self.slots.push(slot);
                    self.change(self.slots.len() - 1, s.inserted[j].clone(), agent);
                }
                // Deleted by the agent: it would still be there. By a person: it's gone either way.
                None if agent && (slot.without.is_some() || !slot.groups.is_empty()) => {
                    slot.gone = slot.now.take().map(|b| (group.unwrap_or(0), b));
                    slot.touched = true;
                    self.slots.push(slot);
                }
                None if !agent => slot.groups.iter().for_each(|&g| self.stay[g] = true),
                None => {}
            }
        }
        // Deleted blocks can be just past the end too, when what's before them changed with them.
        let mut ahead = Vec::new();
        for (k, slot) in after.iter().enumerate().take_while(|(_, slot)| agent && slot.now.is_none()) {
            let new = s.inserted.get(next + ahead.len());
            if new.is_some_and(|new| slot.without.as_ref().is_some_and(|w| same_block(w, new))) {
                ahead.push(k);
            }
        }
        if ahead.len() == m - next {
            for (k, new) in ahead.into_iter().zip(&s.inserted[next..]) {
                after[k].now = Some(Rc::new(new.clone()));
            }
        } else {
            for j in next..m {
                self.put(s, j, agent, group);
            }
        }
        self.slots.append(&mut after);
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

    /// Takes back the changes agents' copies `clients` (one a line) made, from the relay's number `from` on,
    /// as one change of this copy's; everyone else's stay. With `dry`, only says what it would
    /// do, where `kept` counts the places that stay because someone else
    /// changed the same thing after.
    pub fn collab_undo(&mut self, clients: &str, from: u64, dry: bool) -> Undone {
        let trail = collab::trail_since(self, clients, from);
        let (steps, kept) = self.without(&trail).unwrap_or_default();
        let changed = steps.len();
        if changed > 0 && !dry {
            let undoes = Undoes { clients: clients.to_string(), from };
            collab::undoing(self, Some(undoes.clone()), |v| v.take_back(steps));
            self.history.mark_undoes(undoes);
        }
        Undone { changed, kept }
    }

    fn take_back(&mut self, mut steps: Vec<WStep>) {
        let before = (self.story, self.sel.clone());
        self.pending = None;
        self.drop_repeated_ids(&mut steps);
        for step in &steps {
            self.redo_step(step);
            self.note_step(step, false);
        }
        for step in &mut steps {
            if let WStep::Text(story, s) = step {
                self.give_new_paragraphs_ids(*story, std::slice::from_mut(s));
            }
        }
        self.unrecorded = false;
        self.revisions_unchecked = false;
        self.revisions_changed();
        collab::Shared::restore(self, before.clone(), &steps);
        let restored = steps.iter().any(|s| self.restores_note(s, false));
        self.shared_made(&steps);
        self.undid();
        if restored {
            self.journal_invalidate();
        }
        self.history.record(steps, before, (self.story, self.sel.clone()), None);
        self.stale = true;
        self.goal_x = None;
        self.caret_near = None;
    }

    /// Text takes its paragraph's id along, so one that comes back may have the id of another that's there
    /// by now. It gets one of its own, as undo finds paragraphs by them.
    fn drop_repeated_ids(&self, steps: &mut [WStep]) {
        fn ids(blocks: &[Block]) -> impl Iterator<Item = String> + '_ {
            blocks.iter().filter_map(|b| if let Block::Paragraph(p) = b { para_id(p).map(str::to_string) } else { None })
        }
        let mut there: HashMap<StoryId, HashSet<String>> = HashMap::new();
        for step in steps.iter() {
            if let WStep::Text(id, _) = step {
                there.entry(*id).or_insert_with(|| ids(self.blocks(*id)).collect());
            }
        }
        for step in steps {
            let WStep::Text(id, s) = step else { continue };
            let there = there.entry(*id).or_default();
            // Those it changes keep theirs.
            for id in ids(&s.removed) {
                there.remove(&id);
            }
            for b in &mut s.inserted {
                let Block::Paragraph(p) = b else { continue };
                if para_id(p).is_some_and(|id| !there.insert(id.to_string())) {
                    if let Some(mut el) = p.origin.get().cloned() {
                        el.remove_attr(ns::W14, "paraId");
                        p.origin = Origin::new(el);
                    }
                }
            }
        }
    }

    /// The steps from the document as it is to what it would be without the agent's changes in
    /// `trail`, and how many places stay as they are. `None` if the document isn't where the
    /// changes left it.
    fn without(&self, trail: &[(bool, Arc<Vec<WStep>>)]) -> Option<(Vec<WStep>, usize)> {
        let steps: Vec<(bool, &WStep)> = trail.iter().flat_map(|(agent, steps)| steps.iter().map(|s| (*agent, s))).collect();
        // Only the stories the agent touched. Agents have no tool that changes a section's settings,
        // so those steps are only gone through for what's in the paragraphs that hold them.
        let mut ids: Vec<StoryId> = Vec::new();
        for (agent, s) in &steps {
            if let WStep::Text(id, _) = s {
                if *agent && !ids.contains(id) {
                    ids.push(*id);
                }
            }
        }
        let mut out = Vec::new();
        let mut kept = 0;
        for id in ids {
            let story = self.follow(id, &steps)?;
            let stays = story.kept;
            let back = self.back(story);
            // However the changes went together, only what the agent wrote may go.
            if self.loses_words(id, &steps, &back) {
                kept += stays.max(1);
                continue;
            }
            kept += stays;
            out.extend(back);
        }
        kept += self.styles_without(&steps, &mut out);
        Some((out, kept))
    }

    /// Adds to `out` what puts the styles agents changed back as they'd be without that. Returns how many
    /// stay, since people changed the same settings, or put something in a style an agent made.
    fn styles_without(&self, steps: &[(bool, &WStep)], out: &mut Vec<WStep>) -> usize {
        let of = |s: &WStep| if let WStep::Style(s) = s { Some(s.clone()) } else { None };
        let changes: Vec<(bool, Box<StyleStep>)> = steps.iter().filter_map(|(agent, s)| Some((*agent, of(s)?))).collect();
        let mut ids: Vec<&str> = changes.iter().filter(|(agent, _)| *agent).map(|(_, s)| s.id.as_str()).collect();
        sort_by(&mut ids, Ord::cmp);
        ids.dedup();
        let mut kept = 0;
        let mut back: Vec<StyleStep> = Vec::new();
        for id in ids {
            let mut its = changes.iter().filter(|(_, s)| s.id == id).peekable();
            let Some(mut without) = its.peek().map(|(_, s)| s.before.clone()) else { continue };
            let mut clear = true;
            for (_, s) in its.filter(|(agent, _)| !agent) {
                without = match (&s.before, &without, &s.after) {
                    (was, now, to) if styles::same(was.as_ref(), now.as_ref()) => to.clone(),
                    (Some(was), Some(now), Some(to)) => styles::merge(was, now, to, false),
                    _ => None,
                };
                clear &= without.is_some() || s.after.is_none();
            }
            let now = crate::style_markup(&self.doc, id);
            let (at, before) = now.map_or((u32::MAX as usize, None), |(at, el)| (at, Some(el)));
            if styles::same(before.as_ref(), without.as_ref()) {
                continue;
            }
            if clear {
                back.push(StyleStep { id: id.to_string(), at, before, after: without });
            } else {
                kept += 1;
            }
        }
        // One stays that something is in once the text is as it would be, or that another style is based on.
        let Some(w) = word(&self.doc) else { return kept };
        let needed = |id: &str, back: &[StyleStep]| {
            let mut n: i64 = self.stories().map(|s| uses(self.blocks(s), id) as i64).sum();
            for s in out.iter() {
                if let WStep::Text(_, s) = s {
                    n += uses(&s.inserted, id) as i64 - uses(&s.removed, id) as i64;
                }
            }
            n > 0
                || back.iter().any(|s| s.after.as_ref().is_some_and(|s| base_of(s) == Some(id)))
                || w.styles.styles.iter().any(|s| s.based_on.as_deref() == Some(id) && !back.iter().any(|b| b.id == s.id))
        };
        // So does what an agent did to one whose base a person has deleted.
        let stays = |s: &StyleStep, back: &[StyleStep]| match &s.after {
            None => needed(&s.id, back),
            Some(after) => {
                base_of(after).is_some_and(|b| w.styles.get(b).is_none() && !back.iter().any(|o| o.id == b && o.after.is_some()))
            }
        };
        let mut lacking = Vec::new();
        while let Some(i) = back.iter().position(|s| stays(s, &back)) {
            let s = back.remove(i);
            kept += 1;
            if s.before.is_none() {
                lacking.push(s.id);
            }
        }
        // Nothing goes in a style that isn't put back.
        for step in out.iter_mut() {
            if let WStep::Text(_, s) = step {
                take_all(&mut s.inserted, &|id| lacking.iter().any(|l| l == id));
            }
        }
        // Each goes after the change to what it'll be based on, so none is ever based on itself, and is taken out
        // after what was based on it. What's put back or changed goes before the text, what's taken out after.
        let mut puts = 0;
        // Styles that are based on nothing for now, since each of a ring waits for the next.
        let mut loose: Vec<String> = Vec::new();
        while !back.is_empty() {
            let waits = |s: &StyleStep| {
                back.iter().any(|o| match &s.after {
                    // Through the styles between them that stay as they are.
                    Some(after) => {
                        let base = base_of(after).unwrap_or_default();
                        o.id != s.id
                            && o.after.is_some()
                            && !loose.contains(&o.id)
                            && (base == o.id || w.styles.chain(base).iter().any(|b| b.id == o.id))
                    }
                    None => o.before.as_ref().is_some_and(|o| base_of(o) == Some(&s.id)),
                })
            };
            let Some(i) = back.iter().position(|s| !waits(s)) else {
                // One is taken off its base first, and put on its new one in its turn.
                let ring = back.iter_mut().find(|s| s.after.is_some() && s.before.is_some() && !loose.contains(&s.id));
                let Some((s, mut off)) = ring.and_then(|s| s.after.clone().map(|a| (s, a))) else { break };
                off.clear(ns::W, &["basedOn"]);
                out.insert(puts, WStep::Style(Box::new(StyleStep { after: Some(off.clone()), ..s.clone() })));
                puts += 1;
                loose.push(s.id.clone());
                s.before = Some(off);
                continue;
            };
            let s = back.remove(i);
            let at = if s.after.is_some() { puts } else { out.len() };
            puts += usize::from(s.after.is_some());
            out.insert(at, WStep::Style(Box::new(s)));
        }
        kept
    }

    /// Whether `back` would take a word out of a story that isn't one the agent put in.
    fn loses_words(&self, id: StoryId, steps: &[(bool, &WStep)], back: &[WStep]) -> bool {
        // Only the blocks that change can lose any.
        let (mut had, mut keeps) = (Words::default(), Words::default());
        for s in back {
            if let WStep::Text(_, s) = s {
                had.add(&s.removed);
                keeps.add(&s.inserted);
            }
        }
        // What each of the agent's changes put in that wasn't there before it.
        for (agent, s) in steps {
            match s {
                WStep::Text(st, s) if *agent && *st == id => {
                    let (mut old, mut new) = (Words::default(), Words::default());
                    old.add(&s.removed);
                    new.add(&s.inserted);
                    for (word, _) in &new.0 {
                        keeps.count(word, new.of(word).saturating_sub(old.of(word)));
                    }
                }
                _ => {}
            }
        }
        had.0.iter().any(|(word, _)| had.of(word) > keeps.of(word))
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
        let mut story = Story { id, slots: blocks.into_iter().map(Slot::person).collect(), kept: 0, stay: vec![false] };
        for (agent, s) in steps {
            match s {
                WStep::Text(st, s) if *st == id => story.splice(s, *agent)?,
                WStep::Origin { block: Some(b), after, .. } if id == StoryId::Body => {
                    let slot = story.slot(*b as usize);
                    let Some(Block::Paragraph(p)) = story.slots.get(slot).and_then(|s| s.now.as_deref()) else { continue };
                    let new = Paragraph { origin: after.clone(), ..p.clone() };
                    story.change(slot, Block::Paragraph(new), *agent);
                }
                _ => {}
            }
        }
        Some(story)
    }

    /// The splices from a story as it is to what it would be, in order.
    fn back(&self, story: Story) -> Vec<WStep> {
        let live = self.blocks(story.id);
        // A block that stays keeps every block it traded text with.
        let mut stay = story.stay;
        let mut more = true;
        while more {
            more = false;
            for s in &story.slots {
                // One taken into a block that stays isn't coming back whole.
                let kept = match &s.gone {
                    Some((g, _)) if s.now.is_none() => stay[*g],
                    _ => s.now.is_some() && s.groups.iter().any(|&g| stay[g]),
                };
                for &g in s.groups.iter().filter(|_| kept) {
                    more |= !stay[g];
                    stay[g] = true;
                }
            }
        }
        let stays = |groups: &[usize]| groups.iter().any(|&g| stay[g]);
        // A paragraph the agent moved and a person then changed is where the agent put it, and
        // only there. So is one the agent took out and a person put back.
        fn id(b: &Option<Rc<Block>>) -> Option<&str> {
            match b.as_deref() {
                Some(Block::Paragraph(p)) => para_id(p),
                _ => None,
            }
        }
        let there: Vec<String> =
            story.slots.iter().filter(|s| s.now.is_some()).filter_map(|s| id(&s.without)).map(str::to_string).collect();
        let mut out: Vec<Splice> = Vec::new();
        let (mut now, mut without) = (0usize, 0usize);
        let mut open = false;
        // Whether the last block there'd be is a paragraph.
        let mut last = false;
        for s in story.slots {
            if !s.touched {
                // Whatever people did to it is there either way.
                if let Some(b) = &s.now {
                    (now, without, open) = (now + 1, without + 1, false);
                    last = matches!(**b, Block::Paragraph(_));
                }
                continue;
            }
            let is = if s.now.is_some() { live.get(now).cloned() } else { None };
            let there_too = is.is_none() && id(&s.without).is_some_and(|id| there.iter().any(|t| t == id));
            let taken = is.is_none() && s.gone.as_ref().is_some_and(|(g, _)| stay[*g]);
            let was = if s.now.is_some() && stays(&s.groups) {
                is.clone()
            } else if there_too || taken {
                // What was in it is in a block that stays.
                None
            } else {
                // Or its other half stays, and the agent took it away later.
                let half = if is.is_none() && stays(&s.groups) { s.gone.map(|(_, b)| b) } else { None };
                match (s.without.or(half).as_deref(), &is) {
                    (Some(Block::Paragraph(p)), Some(Block::Paragraph(n))) => Some(Block::Paragraph(with_section(p.clone(), n))),
                    (w, _) => w.cloned(),
                }
            };
            let changed = match (&was, &is) {
                (Some(a), Some(b)) => !same(a, b),
                (None, None) => false,
                _ => true,
            };
            now += usize::from(is.is_some());
            let (there_now, at) = (is.is_some(), without);
            if let Some(b) = &was {
                without += 1;
                last = matches!(b, Block::Paragraph(_));
            }
            let either = there_now || was.is_some();
            if changed {
                if !open {
                    out.push(Splice { container: Vec::new(), index: at as u32, removed: Vec::new(), inserted: Vec::new(), sides: None });
                }
                let splice = out.last_mut().expect("just opened");
                splice.removed.extend(is);
                splice.inserted.extend(was);
            }
            // A block that's in neither doesn't come between two that changed.
            open = changed || (open && !either);
        }
        // A story is never empty, and ends with a paragraph.
        if !out.is_empty() && !last {
            let end = out.last_mut().expect("a splice");
            if end.index as usize + end.inserted.len() == without {
                end.inserted.push(Block::Paragraph(Paragraph::default()));
            } else {
                out.push(Splice {
                    container: Vec::new(),
                    index: without as u32,
                    removed: Vec::new(),
                    inserted: vec![Block::Paragraph(Paragraph::default())],
                    sides: None,
                });
            }
        }
        out.into_iter().map(|s| WStep::Text(story.id, s)).collect()
    }
}

/// How many times each word is there. In a JSON map, whose code is there already: all of this is in
/// the module every document loads.
#[derive(Default)]
struct Words(serde_json::Map<String, Value>);

impl Words {
    fn of(&self, word: &str) -> u64 {
        self.0.get(word).and_then(Value::as_u64).unwrap_or(0)
    }

    fn count(&mut self, word: &str, times: u64) {
        let n = self.of(word) + times;
        self.0.insert(word.to_string(), n.into());
    }

    fn add(&mut self, blocks: &[Block]) {
        for b in blocks {
            match b {
                Block::Paragraph(p) => {
                    for w in text::flat(p).text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
                        self.count(w, 1);
                    }
                }
                Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).for_each(|c| self.add(&c.blocks)),
                _ => {}
            }
        }
    }
}
