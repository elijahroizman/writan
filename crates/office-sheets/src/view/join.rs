//! Conditional formatting rules that are one rule in pieces, and joining those. Copying cells and putting in rows
//! splits a rule in other apps, until one is dozens.
//!
//! **Joining mustn't change how any cell looks,** there or in another app, so what can't be told isn't offered:
//! - Only rules that look at one cell at a time. What the others say depends on all the cells they're on.
//! - A joined rule goes where one of the pieces was among the others, and past none that's on the cells of a piece.
//! - Writan counts a rule's relative references from its first range, and Excel from the top left corner of them
//!   all. So both have to be the same cell, in the pieces and in what they become.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::rc::Rc;

use office_core::model::{CellRef, Range};
use office_core::xml::{Element, Node};
use serde::Serialize;

use super::carried::on_cells;
use super::commands::overlaps;
use super::follow::{keeps_order, ranks, Place, RuleMove};
use super::SheetsView;
use crate::rules::sqref;

/// The kinds of rules that look at one cell at a time.
const EACH_CELL: &[&str] = &[
    "expression",
    "cellIs",
    "containsText",
    "notContainsText",
    "beginsWith",
    "endsWith",
    "containsBlanks",
    "notContainsBlanks",
    "containsErrors",
    "notContainsErrors",
    "timePeriod",
];

/// A rule in pieces.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SplitRule {
    /// The id of one of them ([`crate::rules::RuleView`]), which says what they all do.
    pub id: String,
    pub pieces: usize,
    /// The cells of them all, and the first of those.
    pub range: String,
    pub row: u32,
    pub col: u32,
}

/// One of a sheet's rules.
struct Piece<'a> {
    id: String,
    place: Place,
    /// What it's in, which has its cells and can have other rules: which of its kind that is, and which rule of it this is.
    list: usize,
    nth: usize,
    el: &'a Element,
    rule: &'a Element,
    area: Rc<Vec<Range>>,
    rank: i64,
    /// What it does, whatever cells it's on: the same number for the same. `None` for one that can't be joined.
    says: Option<usize>,
}

/// Ranges by row, to find those near others.
struct ByRow {
    all: Vec<(Range, usize)>,
    /// The last row of each and those before it.
    reach: Vec<u32>,
}

impl ByRow {
    fn new<'a>(areas: impl Iterator<Item = (usize, &'a [Range])>) -> ByRow {
        let mut all: Vec<(Range, usize)> = areas.flat_map(|(i, area)| area.iter().map(move |r| (*r, i))).collect();
        all.sort_by_key(|(r, _)| r.start.row);
        let reach = all.iter().scan(0, |last, (r, _)| {
            *last = r.end.row.max(*last);
            Some(*last)
        });
        ByRow { reach: reach.collect(), all }
    }

    /// Whose ranges share a cell with `r`.
    fn on(&self, r: Range) -> impl Iterator<Item = usize> + '_ {
        let end = self.all.partition_point(|(o, _)| o.start.row <= r.end.row);
        let near = (0..end).rev().take_while(move |&i| self.reach[i] >= r.start.row);
        near.filter(move |&i| overlaps(&self.all[i].0, &r)).map(|i| self.all[i].1)
    }
}

/// `r` with the cells right above and below it, and with those on its left and right.
fn beside(r: Range) -> [Range; 2] {
    let (mut tall, mut wide) = (r, r);
    (tall.start.row, tall.end.row) = (r.start.row.saturating_sub(1), r.end.row + 1);
    (wide.start.col, wide.end.col) = (r.start.col.saturating_sub(1), r.end.col + 1);
    [tall, wide]
}

/// The cells of `ranges`, in as few ranges as going by columns or by rows gives, the leftmost first.
fn united(ranges: &[Range]) -> Vec<Range> {
    let turned = |r: &Range| Range { start: CellRef::new(r.start.col, r.start.row), end: CellRef::new(r.end.col, r.end.row) };
    let columns = by_columns(ranges.to_vec());
    let rows = by_columns(ranges.iter().map(turned).collect());
    let mut out = if rows.len() < columns.len() { rows.iter().map(turned).collect() } else { columns };
    out.sort_by_key(|r| (r.start.col, r.start.row));
    out
}

fn by_columns(mut ranges: Vec<Range>) -> Vec<Range> {
    ranges.sort_by_key(|r| r.start.row);
    let mut edges: Vec<u32> = ranges.iter().flat_map(|r| [r.start.col, r.end.col + 1]).collect();
    edges.sort_unstable();
    edges.dedup();
    let (mut out, mut last) = (Vec::new(), Vec::<Range>::new());
    for edge in edges.windows(2) {
        let (from, to) = (edge[0], edge[1] - 1);
        let mut here: Vec<Range> = Vec::new();
        for r in ranges.iter().filter(|r| r.start.col <= from && r.end.col >= to) {
            match here.last_mut() {
                Some(above) if r.start.row <= above.end.row + 1 => above.end.row = above.end.row.max(r.end.row),
                _ => here.push(Range { start: CellRef::new(r.start.row, from), end: CellRef::new(r.end.row, to) }),
            }
        }
        let rows = |all: &[Range]| all.iter().map(|r| (r.start.row, r.end.row)).collect::<Vec<_>>();
        if rows(&here) == rows(&last) {
            last.iter_mut().for_each(|r| r.end.col = to);
        } else {
            out.append(&mut last);
            last = here;
        }
    }
    out.append(&mut last);
    out
}

fn formulas(e: &Element, out: &mut Vec<String>) {
    if matches!(e.local.as_str(), "formula" | "f") {
        out.push(e.text());
    }
    e.elements().for_each(|e| formulas(e, out));
}

/// Whether what a rule's formulas are about is clear when it's on `area`.
fn clear(rule: &Element, area: &[Range]) -> bool {
    use crate::formula::shift;
    let first = area[0].start;
    let corner = area.iter().all(|r| r.start.row >= first.row && r.start.col >= first.col);
    // Where `SheetsView::rule_says` reads them.
    let middle = (i64::from(crate::MAX_ROWS / 2) - i64::from(first.row), i64::from(crate::MAX_COLS / 2) - i64::from(first.col));
    let broken = |f: &str| f.matches("#REF!").count();
    let mut all = Vec::new();
    formulas(rule, &mut all);
    all.iter().all(|f| match (shift(f, middle.0, middle.1), shift(f, 1, 1)) {
        (Ok(there), Ok(next)) => broken(&there) == broken(f) && (corner || next == *f),
        _ => false,
    })
}

/// `list` with only some of its rules.
fn with_rules(list: &Element, keep: impl Fn(usize) -> bool) -> Element {
    let (mut list, mut n) = (list.clone(), 0);
    list.children.retain(|c| {
        let rule = matches!(c, Node::Element(e) if e.local == "cfRule");
        n += usize::from(rule);
        !rule || keep(n - 1)
    });
    list
}

/// `bare`, a list without rules, with one. In the 2010 extension that goes before its cells.
fn with_rule(bare: &Element, rule: &Element) -> Element {
    let mut list = bare.clone();
    list.children.insert(0, Node::Element(rule.clone()));
    list
}

impl SheetsView {
    /// The rules of a sheet that are in pieces, at most `limit`.
    pub fn split_rules(&self, sheet: usize, limit: usize) -> Vec<SplitRule> {
        super::on_demand::split_rules(self, sheet, limit)
    }

    pub(super) fn split_rules_inner(&self, sheet: usize, limit: usize) -> Vec<SplitRule> {
        self.joins(sheet, limit, None).into_iter().map(|j| j.0).collect()
    }

    /// Joins the pieces of the rule that [`Self::split_rules`] gave as `id`.
    pub fn join_rule(&mut self, sheet: usize, id: &str) -> Result<(), String> {
        super::on_demand::join_rule(self, sheet, id)
    }

    pub(super) fn join_rule_inner(&mut self, sheet: usize, id: &str) -> Result<(), String> {
        self.editable_rules()?;
        let (_, rule) = self.joins(sheet, 1, Some(id)).pop().ok_or("That rule changed meanwhile")?;
        let before = self.sel;
        let step = self.followed(&[], &[rule]);
        self.changed(Some(sheet));
        self.record(vec![step], before);
        Ok(())
    }

    /// The rules that are in pieces, or only `id`, and what joins each.
    fn joins(&self, sheet: usize, limit: usize, id: Option<&str>) -> Vec<(SplitRule, RuleMove)> {
        let Some(root) = self.sheets().get(sheet).and_then(|s| s.origin.get()) else { return Vec::new() };
        let Some(all) = self.pieces(root) else { return Vec::new() };
        let mut same: HashMap<usize, Vec<usize>> = HashMap::new();
        for (i, p) in all.iter().enumerate() {
            if let Some(says) = p.says {
                same.entry(says).or_default().push(i);
            }
        }
        let mut same: Vec<Vec<usize>> = same.into_values().filter(|s| s.len() > 1).collect();
        if same.is_empty() {
            return Vec::new();
        }
        same.sort_unstable();
        let rules = ByRow::new(all.iter().enumerate().map(|(i, p)| (i, p.area.as_slice())));
        // Between which of the other rules on its cells each is.
        let between = |i: usize| {
            let p = &all[i];
            let others = p.area.iter().flat_map(|r| rules.on(*r)).filter(|&o| all[o].says.is_none() || all[o].says != p.says);
            others.fold((i64::MIN, i64::MAX), |(above, below), o| match all[o].rank {
                rank if rank < p.rank => (above.max(rank), below),
                rank => (above, below.min(rank)),
            })
        };
        let mut out = Vec::new();
        for same in same {
            let near = ByRow::new(same.iter().map(|&i| (i, all[i].area.as_slice())));
            // Each is asked about once for every rule it's beside.
            let room: HashMap<usize, (i64, i64)> = same.iter().map(|&i| (i, between(i))).collect();
            let mut left: BTreeSet<usize> = same.iter().copied().collect();
            while let Some(first) = left.pop_first() {
                // One after another, those that touch what there is and have room for it in the order.
                let (mut joined, mut next) = (vec![first], VecDeque::from([first]));
                let (mut above, mut below) = room[&first];
                let mut places = BTreeSet::from([all[first].rank]);
                while let Some(i) = next.pop_front() {
                    for o in all[i].area.iter().flat_map(|r| beside(*r)).flat_map(|r| near.on(r)) {
                        if !left.contains(&o) {
                            continue;
                        }
                        let (a, b) = room[&o];
                        let (a, b) = (a.max(above), b.min(below));
                        let rank = all[o].rank;
                        if !places.iter().chain([&rank]).any(|&r| a < r && r < b) {
                            continue;
                        }
                        (above, below) = (a, b);
                        places.insert(rank);
                        left.remove(&o);
                        joined.push(o);
                        next.push_back(o);
                    }
                }
                let Some(rank) = places.into_iter().find(|&r| above < r && r < below).filter(|_| joined.len() > 1) else { continue };
                joined.sort_unstable();
                let pieces: Vec<&Piece> = joined.iter().map(|&i| &all[i]).collect();
                out.extend(self.joined_as(sheet, root, &pieces, rank).filter(|j| id.is_none_or(|id| j.0.id == id)));
                if out.len() == limit {
                    return out;
                }
            }
        }
        out
    }

    /// A sheet's rules. `None` when it can't be told where one of them is.
    fn pieces<'a>(&self, root: &'a Element) -> Option<Vec<Piece<'a>>> {
        let mut all = Vec::new();
        for place in [Place::Format, Place::ExtFormat] {
            let (kind, before) = (if place == Place::Format { 'm' } else { 'x' }, all.len());
            for (list, el) in place.all(root).into_iter().enumerate() {
                let area = Rc::new(place.area(el));
                for (nth, (rule, rank)) in el.elements().filter(|e| e.local == "cfRule").zip(ranks(el)).enumerate() {
                    if area.is_empty() {
                        return None;
                    }
                    let id = format!("{kind}{}", all.len() - before);
                    all.push(Piece { id, place, list, nth, el, rule, area: area.clone(), rank: rank.unwrap_or(i64::MAX), says: None });
                }
            }
        }
        // Of two with one number, other apps can take either first.
        let mut times: HashMap<i64, usize> = HashMap::from([(i64::MAX, 2)]);
        all.iter().for_each(|p| *times.entry(p.rank).or_default() += 1);
        let mut said: HashMap<(bool, String), usize> = HashMap::new();
        for list in all.chunk_by_mut(|a, b| (a.place, a.list) == (b.place, b.list)) {
            let (place, el) = (list[0].place, list[0].el);
            let known = el.attr("pivot").is_none() && el.elements().all(|e| matches!(e.local.as_str(), "cfRule" | "sqref"));
            if !known || list.iter().any(|p| times[&p.rank] > 1) {
                continue;
            }
            let bare = with_rules(el, |_| false);
            for p in list {
                let next = said.len();
                p.says = self.piece_says(p, &bare).map(|says| *said.entry((place == Place::Format, says)).or_insert(next));
            }
        }
        Some(all)
    }

    /// What a rule does, if that's for each cell on its own and everything about it is known. `bare` is its list
    /// without rules.
    fn piece_says(&self, p: &Piece, bare: &Element) -> Option<String> {
        let known = p.rule.attr("type").is_some_and(|t| EACH_CELL.contains(&t))
            && p.rule.elements().all(|e| matches!(e.local.as_str(), "formula" | "f" | "dxf"));
        if !known || !clear(p.rule, &p.area) {
            return None;
        }
        Some(self.one_says(p.place, &with_rule(bare, p.rule)))
    }

    /// [`Self::rule_says`] for a list with one rule, whichever id that has.
    fn one_says(&self, place: Place, list: &Element) -> String {
        let mut list = list.clone();
        list.elements_mut().filter(|e| e.local == "cfRule").for_each(|e| _ = e.remove_attr("", "id"));
        self.rule_says(place, &list)
    }

    /// One rule in place of `pieces`, with `rank` among the others.
    fn joined_as(&self, sheet: usize, root: &Element, pieces: &[&Piece], rank: i64) -> Option<(SplitRule, RuleMove)> {
        let ranges: Vec<Range> = pieces.iter().flat_map(|p| p.area.iter().copied()).collect();
        let area = united(&ranges);
        let at = area[0].start;
        let like = *pieces.iter().find(|p| p.area[0].start == at).unwrap_or(&pieces[0]);
        let alone = with_rule(&with_rules(like.el, |_| false), like.rule);
        let mut one = on_cells(like.place, &alone, &area);
        // A list that keeps another rule keeps this too.
        one.attrs.retain(|a| a.local != "uid");
        let rule = one.elements_mut().find(|e| e.local == "cfRule")?;
        rule.set_attr("", "priority", rank.to_string());
        if area.len() > ranges.len() || !clear(rule, &area) || self.one_says(like.place, &one) != self.one_says(like.place, &alone) {
            return None;
        }
        let mut lists: Vec<(usize, &Element, Vec<usize>)> = Vec::new();
        for p in pieces {
            match lists.last_mut().filter(|l| l.0 == p.list) {
                Some(list) => list.2.push(p.nth),
                None => lists.push((p.list, p.el, vec![p.nth])),
            }
        }
        let others = lists.iter().map(|(_, el, gone)| with_rules(el, |n| gone.binary_search(&n).is_err()));
        let others = others.filter(|list| list.elements().any(|e| e.local == "cfRule"));
        let to: Vec<Element> = std::iter::once(one).chain(others).collect();
        let from: Vec<Element> = lists.iter().map(|l| l.1.clone()).collect();
        let split = SplitRule { id: like.id.clone(), pieces: pieces.len(), range: sqref(&area), row: at.row, col: at.col };
        let step = RuleMove { sheet, place: like.place, at: None, from, to, set: false };
        keeps_order(root, step.place, &step.from, &step.to).then_some((split, step))
    }
}

#[cfg(test)]
#[path = "join_tests.rs"]
mod tests;
