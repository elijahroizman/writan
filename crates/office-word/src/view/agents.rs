//! Undoing an agent's changes in a Word document (see `office_engine::trail`).
//!
//! Each story the changes touched is followed as a list of slots, one per block: what's there
//! now and what would be there without the agent's changes. A paragraph a person changed after the
//! agent merges as two people's changes at once do ([`merge::paragraph`]); where that can't be
//! done, it stays as the person left it.

use std::rc::Rc;
use std::sync::Arc;

use office_core::model::{Block, Cell, Origin, Paragraph, Row, Table};
use office_core::xml::{ns, Element};
use office_engine::collab;
use office_engine::edit::Splice;
use office_engine::merge::{self, same};
use office_engine::pos::blocks_at;
use office_engine::text;
use office_engine::trail::{Undoes, Undone};
use serde_json::Value;

use super::history::para_id;
use super::{StoryId, WStep, WordView};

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
        (Block::Paragraph(b), Block::Paragraph(o), Block::Paragraph(t)) => merge::paragraph(b, o, t).map(Block::Paragraph),
        (Block::Table(b), Block::Table(o), Block::Table(t)) => merge_table(b, o, t, kept).map(Block::Table),
        _ => None,
    };
    merged.unwrap_or_else(|| {
        *kept += 1;
        theirs.clone()
    })
}

/// [`merge::pick`] for a table, or a row or cell put in one by itself.
fn pick(base: Table, ours: Table, theirs: Table, prefer: bool) -> Option<Table> {
    match merge::pick(&Block::Table(base), &Block::Table(ours), &Block::Table(theirs), prefer)? {
        Block::Table(t) => Some(t),
        _ => None,
    }
}

fn of_row(row: Row) -> Table {
    Table { rows: vec![row], ..Default::default() }
}

fn of_cell(cell: &Cell) -> Table {
    of_row(Row { cells: vec![Cell { blocks: Vec::new(), ..cell.clone() }], ..Default::default() })
}

fn merge_blocks(base: &[Block], ours: &[Block], theirs: &[Block], kept: &mut usize) -> Vec<Block> {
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
    let bare = pick(shell(base), shell(ours), shell(theirs), false)?;
    let cells = |a: &[Cell], b: &[Cell]| a.len() == b.len();
    if base.rows.len() != theirs.rows.len() || base.rows.iter().zip(&theirs.rows).any(|(a, b)| !cells(&a.cells, &b.cells)) {
        return None;
    }
    let at = align(ours.rows.len(), base.rows.len(), &|i, j| ours.rows[i] == base.rows[j]);
    if at.iter().enumerate().any(|(i, j)| j.is_some_and(|j| !cells(&ours.rows[i].cells, &base.rows[j].cells))) {
        return None;
    }
    let mut rows = Vec::new();
    // Rows only the agent's changes put in go, unless the person changed something in them.
    let agents = |from: usize, to: usize, rows: &mut Vec<_>, kept: &mut usize| {
        for k in from..to {
            if !same(&Block::Table(of_row(base.rows[k].clone())), &Block::Table(of_row(theirs.rows[k].clone()))) {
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
        let empty = |r: &Row| of_row(Row { cells: Vec::new(), ..r.clone() });
        let mut row = pick(empty(b), empty(o), empty(t), true)?.rows.pop()?;
        for ((b, o), t) in b.cells.iter().zip(&o.cells).zip(&t.cells) {
            let mut cell = pick(of_cell(b), of_cell(o), of_cell(t), true)?.rows.pop()?.cells.pop()?;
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

    /// Takes back the changes agents' copies `clients` made, from the relay's number `from` on,
    /// as one change of this copy's; everyone else's stay. With `dry`, only says what it would
    /// do, where `kept` counts the places that stay because someone else
    /// changed the same thing after.
    pub fn collab_undo(&mut self, clients: &[String], from: u64, dry: bool) -> Undone {
        let trail = collab::trail_since(self, clients, from);
        let (steps, kept) = self.without(&trail).unwrap_or_default();
        let changed = steps.len();
        if changed > 0 && !dry {
            let undoes = Undoes { clients: clients.to_vec(), from };
            collab::undoing(self, Some(undoes.clone()), |v| v.take_back(steps));
            self.history.mark_undoes(undoes);
        }
        Undone { changed, kept }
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
        Some((out, kept))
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
                    for word in new.0.keys() {
                        keeps.count(word, new.of(word).saturating_sub(old.of(word)));
                    }
                }
                _ => {}
            }
        }
        had.0.keys().any(|word| had.of(word) > keeps.of(word))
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
        // only there.
        fn id(b: &Option<Rc<Block>>) -> Option<&str> {
            match b.as_deref() {
                Some(Block::Paragraph(p)) => para_id(p),
                _ => None,
            }
        }
        let kept = |slot: &Slot| slot.touched && slot.now.is_some();
        let there: Vec<String> = story.slots.iter().filter(|s| kept(s)).filter_map(|s| id(&s.without)).map(str::to_string).collect();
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
                    out.push(Splice { container: Vec::new(), index: at as u32, removed: Vec::new(), inserted: Vec::new() });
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
