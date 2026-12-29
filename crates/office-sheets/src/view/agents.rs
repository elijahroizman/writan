//! Undoing an agent's changes in a workbook (see `office_engine::trail`).
//!
//! A copy of the workbook is taken back to before the agent's first change, and everyone else's
//! changes are made to it again: cells one by one, content and format apart, with their
//! addresses and formulas moved to where they'd be without the rows, columns and sheet names the
//! agent changed. A sheet where that can't be worked out, such as one where a person filled in rows
//! the agent inserted, is adopted: it stays exactly as it is now, with the sheets whose
//! references moved with it. Then what's different is changed back.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use office_core::formats::xlsx::{frames, header_pictures};
use office_core::model::{CellRef, Chart, Document, Origin, Range, Sheet, SheetCell};
use office_core::xml::{ns, Attr, Element, Node};
use office_engine::collab;
use office_engine::merge::same;
use office_engine::trail::{Undoes, Undone};

use super::charts::RefMove;
use super::collab::{cell_past, lines_back, pushes_off, Moved};
use super::commands::{
    adjust_formula_on, apply_row_origin, clear_attr, formula_references_sheet, overlaps, put_cell, rename_sheet_references,
    sheet_origin_references_sheet, sheet_references_sheet, shift_span, Axis, SheetRename,
};
use super::follow::{NameMove, RuleMove};
use super::{CStep, SheetsView, Shift};
use crate::rules::WORKSHEET;

/// A sheet, told apart from the others however it's renamed or moved.
type Id = usize;

/// The whole workbook has to stay as it is.
struct Stays;

impl Shift {
    /// The shift that takes this one back. Rows deleted come back with what was in them, which
    /// isn't only a shift.
    pub(crate) fn inverse(self) -> Option<Shift> {
        (self.n > 0).then_some(Shift { n: -self.n, with: -self.with, ..self })
    }

    pub(super) fn axis(&self) -> Axis {
        if self.rows {
            Axis::Row
        } else {
            Axis::Col
        }
    }

    /// Where a row or column after this shift was before it: `None` for one it put in.
    fn before(&self, i: u32) -> Option<u32> {
        let (i, at, n) = (i64::from(i), i64::from(self.at), self.n);
        let was = match n {
            _ if i < at => i,
            n if n > 0 && i < at + n => return None,
            n => i - n,
        };
        u32::try_from(was).ok()
    }

    fn cell_before(&self, c: CellRef) -> Option<CellRef> {
        Some(if self.rows { CellRef::new(self.before(c.row)?, c.col) } else { CellRef::new(c.row, self.before(c.col)?) })
    }

    /// Where a cell from before this shift is after it: `None` for one it took out.
    pub(super) fn cell_after(&self, c: CellRef) -> Option<CellRef> {
        Shift { n: -self.n, ..*self }.cell_before(c)
    }

    /// Where a range from before this shift is after it: `None` when it's all taken out.
    fn range_after(&self, mut r: Range) -> Option<Range> {
        if self.rows {
            (r.start.row, r.end.row) = shift_span(r.start.row, r.end.row, self.at, self.n, crate::MAX_ROWS)?;
        } else {
            (r.start.col, r.end.col) = shift_span(r.start.col, r.end.col, self.at, self.n, crate::MAX_COLS)?;
        }
        Some(r)
    }

    /// `later`, made after this shift, as if it had been made before it, and this shift as it is
    /// after that. `None` when the two touch the same rows or columns.
    pub(super) fn past(self, later: Shift) -> Option<(Shift, Shift)> {
        if self.rows != later.rows {
            return Some((later, self));
        }
        let (at, p) = (i64::from(self.at), i64::from(later.at));
        let moved = |to: i64| u32::try_from(to).ok();
        if later.n > 0 {
            if p <= at {
                return Some((later, Shift { at: moved(at + later.n)?, ..self }));
            }
            if self.n > 0 && p < at + self.n {
                return None;
            }
            return Some((Shift { at: moved(p - self.n)?, ..later }, self));
        }
        let end = p - later.n;
        if end <= at {
            return Some((later, Shift { at: moved(at + later.n)?, ..self }));
        }
        let own_end = at + self.n.max(0);
        if p >= own_end {
            return Some((Shift { at: moved(p - self.n)?, ..later }, self));
        }
        // Only rows this one put in: nothing without it.
        (p >= at && end <= own_end).then_some((Shift { n: 0, ..later }, Shift { n: self.n + later.n, ..self }))
    }

    /// This shift, not made yet, and `first`, made from the same sheet, one after the other:
    /// `first` as it is after this one, and this one as it is after `first`. `None` when the two
    /// touch the same rows or columns.
    pub(super) fn over(self, first: Shift) -> Option<(Shift, Shift)> {
        if self.rows != first.rows {
            return Some((first, self));
        }
        let end = |s: Shift| i64::from(s.at) + (-s.n).max(0);
        let moved = |s: Shift, by: i64| u32::try_from(i64::from(s.at) + by).ok().map(|at| Shift { at, ..s });
        if end(first) <= i64::from(self.at) {
            Some((first, moved(self, first.n)?))
        } else if end(self) <= i64::from(first.at) {
            Some((moved(first, self.n)?, self))
        } else {
            None
        }
    }
}

pub(super) fn same_origin(a: &Origin, b: &Origin) -> bool {
    a.id() == b.id() || a.get().map(Element::to_xml_string) == b.get().map(Element::to_xml_string)
}

/// [`same_origin`] for rows, whose markup can also say where they are.
pub(super) fn same_row(a: &Origin, b: &Origin) -> bool {
    let bare = |o: &Origin| super::commands::clear_attr(&super::commands::clear_attr(o, "r"), "spans").get().cloned();
    let says = |e: Option<Element>| e.filter(|e| !super::hide::says_nothing(e)).map(|e| e.to_xml_string());
    same_origin(a, b) || says(bare(a)) == says(bare(b))
}

/// Whether two cells hold the same thing. A formula's result doesn't count: it's worked out again.
pub(super) fn same_content(a: Option<&SheetCell>, b: Option<&SheetCell>) -> bool {
    let empty = SheetCell::default();
    // What an array put there is no more the cell's own than a formula's result.
    let own = |c: &Option<&SheetCell>| c.is_some_and(|c| !c.spilled.yes() || crate::cell_has_formula(c));
    let (a, b) = (a.filter(|_| own(&a)).unwrap_or(&empty), b.filter(|_| own(&b)).unwrap_or(&empty));
    let (fa, fb) = (crate::cell_has_formula(a), crate::cell_has_formula(b));
    fa == fb
        && a.formula == b.formula
        && if fa {
            a.formula.is_some() || same_origin(&a.origin, &b.origin)
        } else {
            a.value == b.value && a.inline_str.0 == b.inline_str.0
        }
}

pub(super) fn same_cell(a: Option<&SheetCell>, b: Option<&SheetCell>) -> bool {
    same_content(a, b) && a.and_then(|c| c.style) == b.and_then(|c| c.style)
}

fn every_cell(s: &Sheet) -> Vec<CellRef> {
    s.rows.iter().flat_map(|r| r.cells.iter().map(|c| CellRef::new(r.index, c.col))).collect()
}

/// What a cell is once `was`, what it was made, is undone to `to`, when it's `now`. Its content and
/// its format each go back if nobody has changed them since. `None` when someone has.
pub(super) fn cell_back(was: Option<&SheetCell>, now: Option<&SheetCell>, to: Option<&SheetCell>) -> Option<Option<SheetCell>> {
    let style = |c: Option<&SheetCell>| c.and_then(|c| c.style);
    if same_cell(now, was) || same_cell(now, to) {
        return Some(to.cloned());
    }
    let content = if same_content(was, to) || same_content(now, to) {
        now
    } else if same_content(now, was) {
        to
    } else {
        return None;
    };
    let style = if style(was) == style(to) || style(now) == style(to) {
        style(now)
    } else if style(now) == style(was) {
        style(to)
    } else {
        return None;
    };
    let mut cell = content.or(now).or(to).cloned()?;
    if content.is_none() {
        cell = SheetCell { col: cell.col, ..Default::default() };
    }
    cell.style = style;
    Some((crate::cell_has_formula(&cell) || !cell.value.is_empty() || cell.style.is_some()).then_some(cell))
}

/// What two changes at once make of a cell that was `was`: `live` by the one that counts first, and `made`. `None` when both
/// put something in it, unless what's there was only `filled` in. One that puts something in keeps the format it came with, if
/// any.
pub(super) fn cell_beside(
    was: Option<&SheetCell>,
    live: Option<&SheetCell>,
    made: Option<&SheetCell>,
    filled: bool,
) -> Option<Option<SheetCell>> {
    if let Some(both) = cell_back(was, live, made) {
        return Some(both);
    }
    let puts = !same_content(made, was) && (filled || same_content(live, was));
    puts.then(|| {
        let mut cell = made.cloned()?;
        if cell.style == was.and_then(|c| c.style) {
            cell.style = live.and_then(|c| c.style);
        }
        Some(cell)
    })
}

/// Undoing rows or columns deleted from a sheet, which left `base` of `to`, when it's `now`: `to`
/// with what differs now from `base`, moved to where it was. `None` when more than cells, row
/// heights, column widths and merges differ, or when both can't be kept. `lines` put the rows or
/// columns back, one after another on the sheet called `name`: this one, the `on`th, or another,
/// whose formulas may be about them.
pub(super) fn put_rows_back((on, name): (usize, &str), base: &Sheet, now: &Sheet, to: &Sheet, lines: &[Shift]) -> Option<Sheet> {
    let here: Vec<Shift> = lines.iter().filter(|s| s.sheet == on).copied().collect();
    let place = |at: CellRef| cell_past(&here, on, at);
    // All of them at once, from the first.
    let all = here.iter().copied().reduce(|a, b| Shift { at: a.at.min(b.at), n: a.n + b.n, ..a });
    // Widths are the only markup that differs without saying anything about rows or columns that move.
    let markup = |s: &Sheet| -> Vec<String> {
        let all = s.origin.get().into_iter().flat_map(Element::elements);
        all.filter(|e| !matches!(&*e.local, "cols" | "sheetData")).map(Element::to_xml_string).collect()
    };
    let rest = |s: &Sheet| Sheet { rows: Vec::new(), merges: Vec::new(), origin: Origin::default(), ..s.clone() };
    if all.is_some_and(|s| pushes_off(now, s))
        || base.part != now.part
        || !same_sheet(&rest(base), &rest(now))
        || markup(base) != markup(now)
    {
        return None;
    }
    let mut out = to.clone();
    let mut kept = 0;
    // Columns where they are once those that went are back.
    let columns = |origin: &Origin| match (origin.get(), here.iter().any(|s| !s.rows)) {
        (Some(root), true) => {
            let mut root = root.clone();
            for s in here.iter().filter(|s| !s.rows) {
                super::commands::shift_columns(&mut root, s.at, s.n);
            }
            Origin::new(root)
        }
        _ => origin.clone(),
    };
    out.origin = merge_markup(&columns(&base.origin), &to.origin, &columns(&now.origin), &mut kept);
    if kept > 0 {
        return None;
    }
    for (row, _, height) in different_rows(base, now) {
        let to = place(CellRef::new(row, 0))?.row;
        // What a row's markup says about where it is only holds where it was.
        let height = height.map(|o| if to == row { o } else { clear_attr(&o, "r") });
        apply_row_origin(&mut out, to, height.as_ref());
    }
    for at in different_cells(base, now) {
        let mut cell = now.cell(at).cloned();
        let at_back = place(at)?;
        if let Some(c) = &mut cell {
            match to.cell(at_back).filter(|_| same_content(base.cell(at), Some(c))) {
                // Only its look changed: a reference the deletion broke is whole again.
                Some(was) => *c = SheetCell { style: c.style, ..was.clone() },
                None if c.formula.is_none() && crate::cell_has_formula(c) => return None,
                None => {
                    if let Some(f) = c.formula.take() {
                        let moved = |f: String, s: &Shift| adjust_formula_on(&f, name, s.sheet == on, s.axis(), s.at, s.n);
                        super::commands::rewrite_formula(c, lines.iter().fold(*f, moved));
                    }
                    // The cells an array says it fills are where it goes.
                    if crate::spill::is_array(c) {
                        c.origin = crate::spill::moved(c, at_back);
                    }
                }
            }
            c.col = at_back.col;
        }
        put_cell(&mut out, at_back, cell);
    }
    let gone = lines_back(&here);
    let past = |lines: &[Shift], m: Range| lines.iter().try_fold(m, |m, s| s.range_after(m));
    out.merges = merges_back(&base.merges, &now.merges, &to.merges, |m| past(&gone, m), |m| past(&here, m))?;
    // Merged cells show only the first: nothing may end up under them.
    let under = covered(to);
    covered(&out).is_subset(&under).then_some(out)
}

/// The merged cells `to`, of which deleted rows or columns left `base`, with what someone did to those:
/// `now`. `left` tells what was left of one, and `back` where one of theirs is with the rows or columns
/// back. `None` when one of theirs runs into one that's there again.
pub(super) fn merges_back(
    base: &[Range],
    now: &[Range],
    to: &[Range],
    left: impl Fn(Range) -> Option<Range>,
    back: impl Fn(Range) -> Option<Range>,
) -> Option<Vec<Range>> {
    let apart = |m: &Range| left(*m).is_some_and(|m| base.contains(&m) && !now.contains(&m));
    let mut out: Vec<Range> = to.iter().filter(|m| !apart(m)).copied().collect();
    for m in now.iter().filter(|m| !base.contains(m)) {
        let m = back(*m)?;
        if out.iter().any(|o| overlaps(o, &m)) {
            return None;
        }
        out.push(m);
    }
    Some(out)
}

/// The cells with something in them that merged cells hide.
fn covered(s: &Sheet) -> BTreeSet<CellRef> {
    let mut out = BTreeSet::new();
    for m in &s.merges {
        let from = s.rows.partition_point(|r| r.index < m.start.row);
        for r in s.rows[from..].iter().take_while(|r| r.index <= m.end.row) {
            let filled = r.cells.iter().filter(|c| crate::cell_has_formula(c) || !c.value.is_empty());
            let here = filled.filter(|c| (m.start.col..=m.end.col).contains(&c.col)).map(|c| CellRef::new(r.index, c.col));
            out.extend(here.filter(|at| *at != m.start));
        }
    }
    out
}

/// What's typed in a cell, when it's not a formula, to compare.
fn typed(c: &SheetCell) -> Option<String> {
    (!crate::cell_has_formula(c) && !c.value.is_empty()).then(|| format!("{:?}", c.value))
}

/// Every cell in either of two sheets that's not the same in both.
fn different_cells(a: &Sheet, b: &Sheet) -> Vec<CellRef> {
    let mut all = every_cell(a);
    all.extend(every_cell(b));
    all.sort_unstable();
    all.dedup();
    all.retain(|&at| !same_cell(a.cell(at), b.cell(at)));
    all
}

/// Each row whose own settings (its height) differ.
fn different_rows(a: &Sheet, b: &Sheet) -> Vec<super::RowChange> {
    let mut rows: BTreeMap<u32, (Option<Origin>, Option<Origin>)> = BTreeMap::new();
    for r in &a.rows {
        rows.entry(r.index).or_default().0 = Some(r.origin.clone());
    }
    for r in &b.rows {
        rows.entry(r.index).or_default().1 = Some(r.origin.clone());
    }
    let none = Origin::default();
    rows.into_iter()
        .filter(|(_, (a, b))| !same_row(a.as_ref().unwrap_or(&none), b.as_ref().unwrap_or(&none)))
        .map(|(i, (a, b))| (i, a, b))
        .collect()
}

pub(super) fn same_charts(a: &[Chart], b: &[Chart]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
}

pub(super) fn same_sheet(a: &Sheet, b: &Sheet) -> bool {
    a.name == b.name
        && a.merges == b.merges
        && a.hidden == b.hidden
        && a.size == b.size
        && same_charts(&a.charts, &b.charts)
        && same_origin(&a.origin, &b.origin)
        && different_rows(a, b).is_empty()
        && different_cells(a, b).is_empty()
}

/// What a sheet's markup says of each of its columns, and the markup that says it.
fn by_column(cols: Option<&Element>) -> BTreeMap<u32, Element> {
    let n = |c: &Element, k: &str| c.attr(k).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    let mut out = BTreeMap::new();
    for c in cols.into_iter().flat_map(|c| c.children_named(ns::X, "col")) {
        let mut says = c.clone();
        says.remove_attr("", "min");
        says.remove_attr("", "max");
        out.extend((n(c, "min").max(1)..=n(c, "max").min(crate::MAX_COLS)).map(|i| (i, says.clone())));
    }
    out
}

fn from_columns(says: &BTreeMap<u32, Element>) -> Element {
    let mut out: Vec<(u32, u32, &Element)> = Vec::new();
    for (&i, c) in says {
        match out.last_mut() {
            Some((_, last, like)) if *last + 1 == i && *like == c => *last = i,
            _ => out.push((i, i, c)),
        }
    }
    let mut cols = Element::new(ns::X, "cols");
    for (min, max, c) in out {
        cols.push(c.clone().with_attr("", "min", min.to_string()).with_attr("", "max", max.to_string()));
    }
    cols
}

/// Someone's change to columns, `base` to `theirs`, made to `ours` a column at a time.
fn merge_columns(base: Option<&Element>, ours: Option<&Element>, theirs: Option<&Element>, kept: &mut usize) -> Option<Element> {
    let (b, mut o, t) = (by_column(base), by_column(ours), by_column(theirs));
    // Nothing else is in one, and its prefix can differ between copies.
    let same = |a: Option<&Element>, b: Option<&Element>| a.map(|c| &c.attrs) == b.map(|c| &c.attrs);
    let mut clash = false;
    for i in b.keys().chain(t.keys()).copied().collect::<BTreeSet<_>>() {
        let (was, now) = (b.get(&i), t.get(&i));
        if same(was, now) || same(o.get(&i), now) {
            continue;
        }
        clash |= !same(o.get(&i), was);
        match now {
            Some(c) => _ = o.insert(i, c.clone()),
            None => _ = o.remove(&i),
        }
    }
    *kept += usize::from(clash);
    (!o.is_empty()).then(|| from_columns(&o))
}

/// Parts of a sheet's markup that say several things, each of them someone's own to change.
const SEVERAL: [&str; 7] = ["sheetPr", "printOptions", "pageMargins", "pageSetup", "headerFooter", header_pictures::LIST, frames::LIST];
/// The order of what's in those.
const INSIDE: &[&[&str]] = &[
    &["tabColor"],
    &["outlinePr"],
    &["pageSetUpPr"],
    &["oddHeader"],
    &["oddFooter"],
    &["evenHeader"],
    &["evenFooter"],
    &["firstHeader"],
    &["firstFooter"],
];

/// A change to an element, `base` to `theirs`, made to `ours` an attribute and a child at a time. `None` when
/// both changed the same one.
fn merge_element(base: Option<&Element>, ours: &Element, theirs: Option<&Element>) -> Option<Element> {
    let mut out = ours.clone();
    let of = |e: Option<&Element>| e.map(|e| e.attrs.clone()).unwrap_or_default();
    let (was, now) = (of(base), of(theirs));
    for a in was.iter().chain(&now) {
        let is = |b: &Attr| b.local == a.local && b.ns == a.ns;
        let value = |list: &[Attr]| list.iter().find(|b| is(b)).map(|b| b.value.clone());
        let (old, new, live) = (value(&was), value(&now), value(&out.attrs));
        if old == new || live == new {
            continue;
        }
        if live != old {
            return None;
        }
        match (new, out.attrs.iter().position(is)) {
            (Some(new), Some(i)) => out.attrs[i].value = new,
            (Some(_), None) => out.attrs.extend(now.iter().find(|b| is(b)).cloned()),
            (None, _) => out.attrs.retain(|b| !is(b)),
        }
    }
    let same = |a: &Element, b: &Element| a.local == b.local && a.attr("place") == b.attr("place");
    let find = |e: Option<&Element>, like: &Element| e?.elements().find(|c| same(c, like)).cloned();
    let text = |e: &Option<Element>| e.as_ref().map(Element::to_xml_string);
    for c in [base, theirs].into_iter().flatten().flat_map(Element::elements) {
        let (old, mut new, live) = (find(base, c), find(theirs, c), find(Some(&out), c));
        if text(&old) == text(&new) || text(&live) == text(&new) {
            continue;
        }
        if text(&live) != text(&old) {
            if !matches!(c.local.as_str(), "outlinePr" | "pageSetUpPr") {
                return None;
            }
            let empty = Element::new(ns::X, c.local.as_str());
            new = Some(merge_element(old.as_ref(), live.as_ref().unwrap_or(&empty), new.as_ref())?).filter(|e| !e.attrs.is_empty());
        }
        let at = out.children.iter().position(|n| matches!(n, Node::Element(e) if same(e, c)));
        match (new, at) {
            (Some(new), Some(i)) => out.children[i] = Node::Element(new),
            (Some(new), None) => out.place(new, INSIDE),
            (None, Some(i)) => _ = out.children.remove(i),
            (None, None) => {}
        }
    }
    Some(out)
}

/// A person's change to a sheet's markup, `base` to `theirs`, made to `ours`: columns one by one, page setup
/// an option at a time, and conditional formatting and the like each as a whole. `kept` counts those that
/// hold something of the agent's too.
pub(super) fn merge_markup(base: &Origin, ours: &Origin, theirs: &Origin, kept: &mut usize) -> Origin {
    if same_origin(ours, base) || same_origin(ours, theirs) {
        return theirs.clone();
    }
    let (Some(o), Some(t)) = (ours.get(), theirs.get()) else {
        *kept += 1;
        return theirs.clone();
    };
    let kinds = |e: &Element| -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for c in e.elements() {
            if !out.iter().any(|k| **k == *c.local) {
                out.push(c.local.to_string());
            }
        }
        out
    };
    let of = |e: Option<&Element>, kind: &str| -> Vec<Element> {
        e.into_iter().flat_map(Element::elements).filter(|c| *c.local == *kind).cloned().collect()
    };
    let text = |list: &[Element]| list.iter().map(Element::to_xml_string).collect::<Vec<_>>();
    let mut out = o.clone();
    out.attrs = t.attrs.clone();
    let order = kinds(t);
    for kind in order.iter().cloned().chain(base.get().map(kinds).unwrap_or_default()).collect::<BTreeSet<_>>() {
        let (b, o, mut t) = (of(base.get(), &kind), of(Some(&out), &kind), of(Some(t), &kind));
        if text(&b) == text(&t) || text(&o) == text(&t) {
            continue;
        }
        if text(&b) != text(&o) {
            if kind == "cols" {
                t = merge_columns(b.first(), o.first(), t.first(), kept).into_iter().collect();
            } else {
                let empty = Element::new(ns::X, kind.as_str());
                let several = SEVERAL.contains(&kind.as_str());
                match several.then(|| merge_element(b.first(), o.first().unwrap_or(&empty), t.first())).flatten() {
                    Some(both) => t = Some(both).filter(|e| !e.attrs.is_empty() || e.elements().next().is_some()).into_iter().collect(),
                    None => *kept += 1,
                }
            }
        }
        let is = |n: &Node, kind: &str| matches!(n, Node::Element(e) if *e.local == *kind);
        // Where the agent's were, or where a file has them, or else after what comes before them in the person's.
        let slot = |kind: &str| WORKSHEET.iter().position(|names| names.contains(&kind));
        let later = |n: &Node| matches!(n, Node::Element(e) if slot(&e.local) > slot(&kind));
        let there = out.children.iter().position(|n| is(n, &kind));
        let there = there.or_else(|| out.children.iter().position(later).filter(|_| slot(&kind).is_some()));
        let at = there.unwrap_or_else(|| {
            let before = order.iter().take_while(|k| **k != kind);
            before.filter_map(|k| out.children.iter().rposition(|n| is(n, k))).max().map_or(0, |i| i + 1)
        });
        out.children.retain(|n| !is(n, &kind));
        let at = at.min(out.children.len());
        out.children.splice(at..at, t.into_iter().map(Node::Element));
    }
    if out.child(ns::X, header_pictures::LIST).is_none() && [o, t].iter().any(|e| e.child(ns::X, header_pictures::LIST).is_some()) {
        out.push(Element::new(ns::X, header_pictures::LIST));
    }
    // One took out the last picture it had as the other put one in: they're in the same drawing.
    if out.child(ns::X, header_pictures::LIST).is_some() && out.child(ns::X, header_pictures::DRAWING).is_none() {
        let was = [Some(o), base.get(), Some(t)].into_iter().flatten().find_map(|e| e.child(ns::X, header_pictures::DRAWING));
        was.into_iter().for_each(|d| out.place(d.clone(), WORKSHEET));
    }
    header_pictures::settle(&mut out, WORKSHEET);
    Origin::new(out)
}

/// A name for sheet `id` in what people wrote until it's known what it's called. No sheet can have
/// it: names don't take question marks.
fn token(id: Id) -> String {
    format!("?{id}")
}

struct Walk {
    /// The workbook without the agent's changes, and which sheet each of its sheets is.
    without: SheetsView,
    ids: Vec<Id>,
    /// The sheets there are now, and their names.
    now: Vec<Id>,
    names: HashMap<Id, String>,
    /// Sheets deleted since: their names may be another sheet's now.
    gone: BTreeSet<Id>,
    next: Id,
    /// Rows and columns the agent's changes moved, in order.
    shifts: HashMap<Id, Vec<Shift>>,
    /// Sheets the agent's changes replaced whole, in a way that can't be told.
    replaced: BTreeSet<Id>,
    /// The agent's changes moved rows or columns in a way that isn't in `shifts`.
    unclear: bool,
    /// Which chart is which, now and without the agent's changes.
    charts: HashMap<Id, (Vec<usize>, Vec<usize>)>,
    chart: usize,
    adopted: BTreeSet<Id>,
    /// Sheets that turned out to need adopting: the walk starts over with them.
    adopt: BTreeSet<Id>,
    names_changed: bool,
    parts: BTreeSet<String>,
    /// The tables' columns the agent's changes call something else, in order.
    columns: Vec<(String, super::headers::Renamed)>,
    /// Those the person's change being followed does.
    renaming: Vec<super::headers::Renamed>,
    kept: usize,
}

impl Walk {
    fn at(&self, id: Id) -> Option<usize> {
        self.ids.iter().position(|i| *i == id)
    }

    /// Where a sheet goes among those there'd be: after the nearest one before it now.
    fn place(&self, now: usize) -> usize {
        self.now[..now].iter().rev().find_map(|&id| self.at(id)).map_or(0, |i| i + 1)
    }

    fn shifts(&self, id: Id) -> &[Shift] {
        self.shifts.get(&id).map_or(&[], Vec::as_slice)
    }

    /// The sheet a person's change goes to, or `None` if it's adopted (or has to be).
    fn sheet(&mut self, id: Id) -> Option<usize> {
        if self.adopted.contains(&id) {
            return None;
        }
        let at = self.at(id).filter(|_| !self.replaced.contains(&id));
        if at.is_none() {
            self.adopt.insert(id);
        }
        at
    }

    fn cell_before(&self, id: Id, at: CellRef) -> Option<CellRef> {
        self.shifts(id).iter().rev().try_fold(at, |at, s| s.cell_before(at))
    }

    /// What a person's change calls sheet `id` while the walk goes on: its name without the
    /// agent's changes, or [`token`] when it would have none, or keeps the one it has now.
    fn called(&self, id: Id) -> String {
        match self.at(id).filter(|_| !self.adopted.contains(&id)) {
            Some(at) => self.without.sheets()[at].name.clone(),
            None => token(id),
        }
    }

    /// The sheets a person's change calls something else than it would be called.
    fn renames(&self) -> Vec<(Id, &str, String)> {
        let there = self.names.iter().filter(|(id, _)| !self.gone.contains(id));
        there.map(|(id, now)| (*id, now.as_str(), self.called(*id))).filter(|(_, now, to)| now != to).collect()
    }

    /// A formula or reference a person wrote on sheet `on`, as it would be without the agent's
    /// shifts and sheet names. `None` when it uses cells the agent put in, whose sheet is then adopted.
    fn reference(&mut self, on: Id, f: &str) -> Option<String> {
        let mut f = f.to_string();
        let shifted: Vec<Id> = self.shifts.iter().filter(|(i, s)| !s.is_empty() && !self.adopted.contains(i)).map(|(i, _)| *i).collect();
        for sheet in shifted {
            let broken = f.matches("#REF!").count();
            for s in self.shifts(sheet).iter().rev() {
                f = adjust_formula_on(&f, &self.names[&sheet], sheet == on, s.axis(), s.at, -s.n);
            }
            if f.matches("#REF!").count() > broken {
                self.adopt.insert(sheet);
                return None;
            }
        }
        // Through names no sheet has, so that two sheets that traded names aren't mixed up.
        let renames = self.renames();
        let between = |id: Id| format!("??{id}");
        for (id, now, _) in &renames {
            f = SheetRename::new(now, &between(*id)).formula(&f).unwrap_or(f);
        }
        for (id, _, to) in &renames {
            f = SheetRename::new(&between(*id), to).formula(&f).unwrap_or(f);
        }
        Some(f)
    }

    /// [`Walk::reference`] for a cell's formula.
    fn formula(&mut self, id: Id, at: CellRef, cell: &mut SheetCell) -> Option<()> {
        let Some(was) = cell.formula.as_deref().cloned() else {
            // One that shares another cell's formula stays with it.
            return (!crate::cell_has_formula(cell) || (self.renames().is_empty() && self.shifts.values().all(Vec::is_empty)))
                .then_some(());
        };
        let mut f = self.reference(id, &was)?;
        for (part, renamed) in self.columns.iter().rev() {
            // By where the table is without the agent's changes, as the cell is.
            let pkg = self.without.doc.package.as_ref();
            let range = pkg.and_then(|pkg| crate::tables::range(&pkg.xml_shared(part).ok()?.root));
            let inside = self.without.table_sheet(part) == self.at(id) && range.is_some_and(|r| r.contains(at));
            f = renamed.clone().back().formula(&f, inside).unwrap_or(f);
        }
        if f != was {
            super::commands::rewrite_formula(cell, f);
        }
        Some(())
    }

    fn cells(&mut self, id: Id, cells: &[(CellRef, Option<SheetCell>, Option<SheetCell>)]) -> Option<()> {
        let sheet = self.sheet(id)?;
        for (at, before, after) in cells {
            let Some(at) = self.cell_before(id, *at) else {
                self.adopt.insert(id);
                return None;
            };
            let ours = self.without.sheets()[sheet].cell(at).cloned();
            let (b, t) = (before.as_ref(), after.as_ref());
            // One that only follows a column's new name does so with the column (see [`Walk::part`]).
            let follows = self.renaming.iter().any(|r| r.is_all(b, t));
            // What's in the cell and how it looks are told apart.
            let mut cell = if follows || same_content(b, t) {
                ours.clone()
            } else {
                let mut new = after.clone();
                if let Some(c) = &mut new {
                    if self.formula(id, at, c).is_none() {
                        self.adopt.insert(id);
                        return None;
                    }
                }
                new
            };
            let style = |c: Option<&SheetCell>| c.and_then(|c| c.style);
            let look = if style(b) == style(t) { style(ours.as_ref()) } else { style(t) };
            if cell.as_ref().and_then(|c| c.style) != look {
                cell.get_or_insert_with(SheetCell::default).style = look;
            }
            if let Some(c) = &mut cell {
                c.col = at.col;
            }
            put_cell(&mut self.without.sheets_mut()[sheet], at, cell);
        }
        Some(())
    }

    /// The ids of a sheet's charts, from how many there were before the change being followed.
    fn charts(&mut self, id: Id, now: usize) -> &mut (Vec<usize>, Vec<usize>) {
        let without = self.at(id).map_or(0, |i| self.without.sheets()[i].charts.len());
        let next = &mut self.chart;
        self.charts.entry(id).or_insert_with(|| {
            // Nothing has changed them yet, so they're the same ones.
            let ids: Vec<usize> = (*next..*next + now.max(without)).collect();
            *next += ids.len();
            (ids[..now].to_vec(), ids[..without].to_vec())
        })
    }

    /// Notes which charts a change left: each keeps its id, in place or past one deleted.
    fn change_charts(&mut self, id: Id, before: &[Chart], after: &[Chart]) -> Vec<usize> {
        let mut ids = self.charts(id, before.len()).0.clone();
        if after.len() < before.len() {
            let mut from = 0;
            let mut left = Vec::new();
            for (k, a) in after.iter().enumerate() {
                let gone = before.len() - from - (after.len() - k);
                let i = (from..=from + gone).find(|&i| same(&before[i], a)).unwrap_or(from);
                left.push(ids[i]);
                from = i + 1;
            }
            ids = left;
        }
        while ids.len() < after.len() {
            ids.push(self.chart);
            self.chart += 1;
        }
        self.charts.entry(id).or_default().0 = ids.clone();
        ids
    }

    /// A person's cut and paste moved these references: the agent's changes to the charts stay out of it.
    fn chart_refs(&mut self, id: Id, moves: &[RefMove]) -> Option<()> {
        let sheet = self.sheet(id)?;
        let count = self.without.sheets()[sheet].charts.len();
        let (now, ours) = self.charts(id, count).clone();
        for m in moves {
            let Some(chart) = now.get(m.chart).and_then(|i| ours.iter().position(|o| o == i)) else { continue };
            let (Some(from), Some(to)) = (self.reference(id, &m.from), self.reference(id, &m.to)) else { continue };
            RefMove { chart, from, to, ..*m }.apply(&mut self.without.sheets_mut()[sheet].charts, false);
        }
        Some(())
    }

    fn persons_charts(&mut self, id: Id, before: &[Chart], after: &[Chart]) -> Option<()> {
        let sheet = self.sheet(id)?;
        if !self.shifts(id).is_empty() {
            self.adopt.insert(id);
            return None;
        }
        let was = self.charts(id, before.len()).0.clone();
        let ids = self.change_charts(id, before, after);
        let mut ours = self.charts[&id].1.clone();
        let mut charts = self.without.sheets()[sheet].charts.clone();
        if ours.len() != charts.len() || was.len() != before.len() {
            self.adopt.insert(id);
            return None;
        }
        for gone in was.iter().filter(|i| !ids.contains(i)) {
            if let Some(k) = ours.iter().position(|i| i == gone) {
                ours.remove(k);
                charts.remove(k);
            }
        }
        for (i, new) in ids.iter().zip(after) {
            let old = was.iter().position(|w| w == i).map(|k| &before[k]);
            if old.is_some_and(|old| same(old, new)) {
                continue;
            }
            let mut new = new.clone();
            for f in new.refs_mut() {
                let Some(to) = self.reference(id, f) else {
                    self.adopt.insert(id);
                    return None;
                };
                *f = to;
            }
            match (ours.iter().position(|o| o == i), old) {
                (Some(k), Some(old)) => {
                    if !same(&charts[k], old) {
                        self.kept += 1;
                    }
                    charts[k] = new.clone();
                }
                (Some(k), None) => charts[k] = new.clone(),
                (None, old) => {
                    // A new one of the person's, or the agent's, which the person has changed.
                    self.kept += usize::from(old.is_some());
                    ours.push(*i);
                    charts.push(new.clone());
                }
            }
        }
        self.without.sheets_mut()[sheet].charts = charts;
        self.charts.entry(id).or_default().1 = ours;
        Some(())
    }

    fn merges(&mut self, id: Id, before: &[Range], after: &[Range]) -> Option<()> {
        let sheet = self.sheet(id)?;
        let to = |w: &Walk, r: &Range| Some(Range { start: w.cell_before(id, r.start)?, end: w.cell_before(id, r.end)? });
        for r in before.iter().filter(|r| !after.contains(r)) {
            if let Some(r) = to(self, r) {
                self.without.sheets_mut()[sheet].merges.retain(|m| *m != r);
            }
        }
        for r in after.iter().filter(|r| !before.contains(r)) {
            let Some(r) = to(self, r) else {
                self.adopt.insert(id);
                return None;
            };
            let merges = &mut self.without.sheets_mut()[sheet].merges;
            merges.retain(|m| m.end.row < r.start.row || m.start.row > r.end.row || m.end.col < r.start.col || m.start.col > r.end.col);
            merges.push(r);
        }
        Some(())
    }

    /// A person inserted or deleted rows or columns: so they do without the agent's changes.
    fn shift(&mut self, id: Id, mut s: Shift) -> Option<()> {
        let sheet = self.sheet(id)?;
        let mut shifts = self.shifts(id).to_vec();
        for own in shifts.iter_mut().rev() {
            let Some((before, after)) = own.past(s) else {
                self.adopt.insert(id);
                return None;
            };
            (s, *own) = (before, after);
        }
        shifts.retain(|s| s.n != 0);
        self.shifts.insert(id, shifts);
        match s.n {
            0 => {}
            n if s.rows => self.without.shift_rows(sheet, s.at, n),
            n => self.without.shift_cols(sheet, s.at, n),
        }
        Some(())
    }

    fn part(&mut self, name: &str, before: &[u8], after: &[u8]) -> Result<(), Stays> {
        self.parts.insert(name.to_string());
        let pkg = self.without.doc.package.as_mut().ok_or(Stays)?;
        let without = part_bytes(pkg, name);
        // A slicer's says what the column is called too, which goes with the column.
        let (before, after) = [before, after].map(|part| super::headers::slicer_of(name, part, &without)).into();
        let (before, after) = (&*before, &*after);
        let after = if without == before {
            after.to_vec()
        } else {
            // The agent called some of the table's columns something else. What a person calls one counts.
            super::headers::beside(before, &without, after, true).ok_or(Stays)?
        };
        super::rules::put_part(pkg, name, &after);
        if let Some(renamed) = super::headers::Renamed::of(&without, &after) {
            let on = self.without.table_sheet(name);
            for (i, s) in self.without.sheets_mut().iter_mut().enumerate() {
                renamed.follow(i, on, s);
            }
        }
        // A slicer made of a column the agent renamed.
        for (table, _) in &self.columns {
            self.without.name_slicers(table);
        }
        Ok(())
    }

    fn set_names(&mut self, step: &CStep) -> Result<(), Stays> {
        let CStep::Names { before, after } = step else { return Ok(()) };
        self.names_changed = true;
        // As they'd be with the columns called what they were.
        let without = |names: &(Vec<crate::DefinedName>, Origin)| {
            Box::new(self.columns.iter().rev().fold(names.clone(), |names, (_, renamed)| renamed.clone().back().names(&names)))
        };
        let (before, after) = (without(before), without(after));
        let doc = &self.without.doc;
        if crate::names(doc) != before.0 || !same_origin(&doc.origin, &before.1) {
            return Err(Stays);
        }
        self.without.apply(&CStep::Names { before, after }, false);
        Ok(())
    }

    /// Goes through one change, the agent's or someone else's.
    fn change(&mut self, steps: &[CStep], agent: bool) -> Result<(), Stays> {
        self.renaming = if agent { Vec::new() } else { steps.iter().filter_map(super::headers::Renamed::by).collect() };
        // Which steps only move references with a shift or a sheet's new name.
        let mut with: Vec<Option<usize>> = vec![None; steps.len()];
        for (i, s) in steps.iter().enumerate() {
            let n = match s {
                CStep::Sheet { shift: Some(s), .. } | CStep::Book { shift: Some(s), .. } => s.with,
                CStep::RenameSheet { with, .. } => *with,
                // Rows the agent took back itself or did again, or deleted through a filter.
                CStep::Sheet { moved: Some(lines), .. } | CStep::Book { moved: Some(lines), .. } if agent => {
                    lines.iter().map(|s| s.with).sum()
                }
                _ => 0,
            };
            let n = i64::from(n);
            let (from, to) = if n < 0 { (i as i64 + n, i as i64) } else { (i as i64 + 1, i as i64 + 1 + n) };
            for k in from.max(0)..to.min(steps.len() as i64) {
                // Rows on another sheet that go back with the same steps aren't one of them.
                if !matches!(steps[k as usize], CStep::Sheet { .. }) {
                    with[k as usize] = Some(i);
                }
            }
        }
        for (step, main) in steps.iter().zip(with) {
            let id = |w: &Walk, sheet: usize| w.now.get(sheet).copied().ok_or(Stays);
            if let Some(main) = main {
                let (sheet, shift) = match &steps[main] {
                    CStep::Sheet { sheet, .. } => (*sheet, true),
                    CStep::Book { shift: Some(s), .. } => (s.sheet, true),
                    CStep::Book { moved: Some(lines), .. } => (lines.first().ok_or(Stays)?.sheet, true),
                    CStep::RenameSheet { sheet, .. } => (*sheet, false),
                    _ => return Err(Stays),
                };
                let adopted = self.adopted.contains(&id(self, sheet)?);
                match step {
                    // An adopted sheet keeps the agent's rows, so what refers to them does too.
                    CStep::Names { .. } | CStep::Part { .. } if agent && adopted => {}
                    CStep::Cells { sheet, .. } if agent && adopted && shift => {
                        let id = id(self, *sheet)?;
                        if !self.adopted.contains(&id) {
                            self.adopt.insert(id);
                        }
                        continue;
                    }
                    // The rows, or the sheet's old name, come back, and so does what these said about them.
                    CStep::Names { .. } if agent => {
                        self.names_changed = true;
                        continue;
                    }
                    CStep::Part { name, .. } if agent => {
                        self.parts.insert(name.clone());
                        self.columns.extend(super::headers::Renamed::by(step).map(|r| (name.clone(), r)));
                        continue;
                    }
                    _ if agent || !adopted => continue,
                    _ => {}
                }
                match step {
                    CStep::Names { .. } => self.set_names(step)?,
                    CStep::Part { name, before, after } => self.part(name, before, after)?,
                    CStep::Cells { sheet, cells } => {
                        let id = id(self, *sheet)?;
                        self.cells(id, cells);
                    }
                    _ => return Err(Stays),
                }
                continue;
            }
            match step {
                CStep::InsertSheet { index, sheet } => {
                    let new = self.next;
                    self.next += 1;
                    if *index > self.now.len() {
                        return Err(Stays);
                    }
                    self.names.insert(new, sheet.name.clone());
                    if !agent {
                        // One that isn't empty (a deleted sheet put back) says what it says now.
                        if !sheet.rows.is_empty() && !self.adopted.contains(&new) {
                            self.adopt.insert(new);
                        }
                        if self.without.sheets().iter().any(|s| s.name.eq_ignore_ascii_case(&sheet.name)) {
                            return Err(Stays);
                        }
                        let at = self.place(*index);
                        self.ids.insert(at, new);
                        self.without.sheets_mut().insert(at, (**sheet).clone());
                        self.without.names_follow(&Moved::Inserted(at));
                    }
                    self.now.insert(*index, new);
                }
                CStep::RemoveSheet { index, .. } => {
                    let id = id(self, *index)?;
                    self.now.remove(*index);
                    self.gone.insert(id);
                    if let Some(at) = self.at(id).filter(|_| !agent) {
                        self.ids.remove(at);
                        self.without.sheets_mut().remove(at);
                        self.without.names_follow(&Moved::Removed(at));
                    }
                }
                CStep::MoveSheet { from, to } => {
                    let id = id(self, *from)?;
                    self.now.remove(*from);
                    self.now.insert((*to).min(self.now.len()), id);
                    if let Some(at) = self.at(id).filter(|_| !agent) {
                        self.ids.remove(at);
                        let s = self.without.sheets_mut().remove(at);
                        let to = self.place(*to);
                        self.ids.insert(to, id);
                        self.without.sheets_mut().insert(to, s);
                        self.without.names_follow(&Moved::Sheet(at, to));
                    }
                }
                CStep::RenameSheet { sheet, after, .. } => {
                    let id = id(self, *sheet)?;
                    if !agent {
                        if let Some(at) = self.sheet(id) {
                            self.without.rename_sheet(at, after);
                            if self.without.sheets()[at].name != *after {
                                return Err(Stays);
                            }
                        }
                    }
                    self.names.insert(id, after.clone());
                }
                CStep::Names { .. } if agent => self.names_changed = true,
                // An agent's comments stay when its changes are undone, as in Word.
                CStep::Follow { names, rules, .. }
                    if agent && !matches!(rules.as_slice(), [r] if r.is_comment() && (r.to.is_empty() || r.is_comment_change())) =>
                {
                    self.names_changed |= !names.is_empty();
                }
                // A person's cut and paste moved what these say.
                CStep::Follow { names, rules, .. } => {
                    let said = |n: &NameMove| crate::names(&self.without.doc).iter().any(|d| d.name == n.name && d.formula == n.from);
                    // On a sheet the agent renamed, or put rows in, they'd say where that is now.
                    let moved = self.shifts.iter().filter(|(_, s)| !s.is_empty()).filter_map(|(id, _)| self.names.get(id).cloned());
                    let about: Vec<String> = self.renames().iter().map(|(_, now, _)| now.to_string()).chain(moved).collect();
                    if !names.iter().all(|n| said(n) && !about.iter().any(|s| formula_references_sheet(&n.to, s))) {
                        return Err(Stays);
                    }
                    self.names_changed |= !names.is_empty();
                    self.without.follow(names, &[], false);
                    for r in rules {
                        let id = id(self, r.sheet)?;
                        if self.adopted.contains(&id) {
                            continue;
                        }
                        if r.is_comment() {
                            // Where its cell is without the agent's rows and columns.
                            let shifts = super::collab::lines_back(self.shifts(id));
                            let mut own = vec![r.clone()];
                            super::follow::through(&mut own, |_, s| {
                                shifts.iter().fold(s, |s, by| super::collab::moved_sheet(s, *by, "", true))
                            });
                            let done = self.sheet(id).is_some_and(|sheet| {
                                own.iter_mut().for_each(|r| r.sheet = sheet);
                                // With nothing left to do, someone replied to what's deleted, or it's in a row that isn't there.
                                !own.is_empty() && !self.without.follow(&[], &own, false).1.is_empty()
                            });
                            // The agent's own goes with its rows.
                            if !done && !agent {
                                self.adopt.insert(id);
                            }
                            continue;
                        }
                        let at = self.sheet(id).filter(|_| self.shifts(id).is_empty() && !about.iter().any(|s| r.refers(s)));
                        let done =
                            at.is_some_and(|sheet| !self.without.follow(&[], &[RuleMove { sheet, ..r.clone() }], false).1.is_empty());
                        if !done {
                            self.adopt.insert(id);
                        }
                    }
                }
                CStep::Names { after, .. } => {
                    let elsewhere = |now: &str| after.0.iter().any(|n| formula_references_sheet(&n.formula, now));
                    if self.renames().iter().any(|(_, now, _)| elsewhere(now)) || self.shifts.values().any(|s| !s.is_empty()) {
                        return Err(Stays);
                    }
                    self.set_names(step)?;
                }
                CStep::Part { name, .. } if agent => {
                    self.parts.insert(name.clone());
                    self.columns.extend(super::headers::Renamed::by(step).map(|r| (name.clone(), r)));
                }
                CStep::Part { name, before, after } => self.part(name, before, after)?,
                CStep::Book { before, after, shift, moved, .. } => match shift {
                    Some(s) => {
                        let id = id(self, s.sheet)?;
                        if self.adopted.contains(&id) {
                            // Every sheet's references may have moved with it.
                            return Err(Stays);
                        }
                        if agent {
                            self.shifts.entry(id).or_default().push(*s);
                        } else {
                            self.shift(id, *s);
                        }
                    }
                    // Several rows, and nothing else.
                    None if agent && moved.as_ref().is_some_and(|l| super::collab::only_moves_all(before, after, l)) => {
                        let lines = moved.as_deref().unwrap_or_default();
                        let id = id(self, lines.first().ok_or(Stays)?.sheet)?;
                        if self.adopted.contains(&id) {
                            return Err(Stays);
                        }
                        self.shifts.entry(id).or_default().extend_from_slice(lines);
                    }
                    None if agent => {
                        self.unclear |= moved.as_ref().is_none_or(|lines| !lines.is_empty());
                        let was = std::mem::take(&mut self.now);
                        for s in after {
                            let old = before.iter().position(|b| if b.part.is_some() { b.part == s.part } else { b.name == s.name });
                            let id = old.and_then(|i| was.get(i).copied()).unwrap_or(self.next);
                            self.next += usize::from(id == self.next);
                            self.names.insert(id, s.name.clone());
                            self.now.push(id);
                            if !old.is_some_and(|i| before[i] == *s && same_sheet(&before[i], s)) {
                                self.replaced.insert(id);
                            }
                        }
                    }
                    None => {
                        let same = self.ids == self.now
                            && before.len() == after.len()
                            && before.len() == self.ids.len()
                            && self.without.sheets().iter().zip(before).all(|(a, b)| same_sheet(a, b));
                        if !same {
                            return Err(Stays);
                        }
                        *self.without.sheets_mut() = after.clone();
                        for (id, s) in self.now.iter().zip(after) {
                            self.names.insert(*id, s.name.clone());
                        }
                    }
                },
                CStep::Sheet { sheet, before, after, shift, moved } => {
                    let id = id(self, *sheet)?;
                    match shift {
                        _ if self.adopted.contains(&id) => {}
                        Some(s) if agent => self.shifts.entry(id).or_default().push(*s),
                        Some(s) => {
                            self.shift(id, *s);
                        }
                        None if agent => {
                            self.unclear |= moved.as_ref().is_none_or(|lines| !lines.is_empty());
                            self.replaced.insert(id);
                        }
                        None => {
                            if let Some(at) = self.sheet(id) {
                                if self.shifts(id).is_empty() && same_sheet(&self.without.sheets()[at], before) {
                                    self.without.sheets_mut()[at] = (**after).clone();
                                    self.charts.remove(&id);
                                } else {
                                    self.adopt.insert(id);
                                }
                            }
                        }
                    }
                }
                // Only in the undo history, not in what an agent's change is walked through by.
                CStep::Results(_) | CStep::Grow(_) => {}
                CStep::Charts { sheet, before, after } => {
                    let id = id(self, *sheet)?;
                    if agent {
                        self.change_charts(id, before, after);
                    } else {
                        self.persons_charts(id, before, after);
                    }
                }
                _ if agent => {}
                CStep::Shapes { sheet, shapes } => {
                    let id = id(self, *sheet)?;
                    if !self.shifts(id).is_empty() {
                        self.adopt.insert(id);
                    } else if let Some(at) = self.sheet(id) {
                        self.without.put_shapes(at, shapes, super::shape_steps::With::Others);
                    }
                }
                CStep::HideSheet { sheet, after, .. } => {
                    let id = id(self, *sheet)?;
                    if let Some(at) = self.sheet(id) {
                        self.without.sheets_mut()[at].hidden = *after;
                    }
                }
                CStep::Cells { sheet, cells } => {
                    let id = id(self, *sheet)?;
                    self.cells(id, cells);
                }
                CStep::Merges { sheet, before, after } => {
                    let id = id(self, *sheet)?;
                    self.merges(id, before, after);
                }
                CStep::ChartRefs { sheet, moves } => {
                    let id = id(self, *sheet)?;
                    self.chart_refs(id, moves);
                }
                CStep::Rows { sheet, rows } => {
                    let id = id(self, *sheet)?;
                    if let Some(at) = self.sheet(id) {
                        // Columns put in at the start say nothing about the row.
                        let before = |row: u32| {
                            self.cell_before(id, CellRef::new(row, 0)).or_else(|| {
                                self.shifts(id).iter().filter(|s| s.rows).rev().try_fold(CellRef::new(row, 0), |c, s| s.cell_before(c))
                            })
                        };
                        let there: Vec<_> = rows.iter().filter_map(|(row, _, is)| Some((before(*row)?.row, None, is.clone()))).collect();
                        if there.len() < rows.len() {
                            self.adopt.insert(id);
                        }
                        super::commands::put_rows(&mut self.without.sheets_mut()[at], &there, false);
                    }
                }
                CStep::SheetMeta { sheet, before_origin, after_origin, before_size, after_size } => {
                    let id = id(self, *sheet)?;
                    let elsewhere = self.renames().iter().any(|(_, now, _)| sheet_origin_references_sheet(after_origin, now));
                    if (elsewhere || !self.shifts(id).is_empty()) && !self.adopted.contains(&id) {
                        self.adopt.insert(id);
                    } else if let Some(at) = self.sheet(id) {
                        let mut kept = 0;
                        let s = &mut self.without.sheets_mut()[at];
                        s.origin = merge_markup(before_origin, &s.origin, after_origin, &mut kept);
                        if before_size != after_size {
                            s.size = *after_size;
                        }
                        self.kept += kept;
                    }
                }
            }
        }
        Ok(())
    }

    /// Puts the adopted sheets in as they are now, and finds what else has to stay with them.
    fn finish(&mut self, live: &SheetsView) -> Result<(), Stays> {
        // Their names first, which the sheets that don't stay follow, then what's in them, which
        // already says what the names are now.
        let mut sheets = Vec::new();
        for id in self.adopted.clone() {
            // One the agent deleted after a person changed it isn't there to adopt.
            let i = self.now.iter().position(|n| *n == id).ok_or(Stays)?;
            let sheet = live.sheets().get(i).ok_or(Stays)?;
            if let Some(at) = self.at(id) {
                self.without.rename_sheet(at, &sheet.name);
                if self.without.sheets()[at].name != sheet.name {
                    return Err(Stays);
                }
            } else if self.without.sheets().iter().any(|s| s.name.eq_ignore_ascii_case(&sheet.name)) {
                return Err(Stays);
            }
            sheets.push((id, i, sheet.clone()));
        }
        for (id, i, sheet) in sheets {
            match self.at(id) {
                Some(at) => self.without.sheets_mut()[at] = sheet,
                None => {
                    let at = self.place(i);
                    self.ids.insert(at, id);
                    self.without.sheets_mut().insert(at, sheet);
                }
            }
        }
        // What people wrote about a sheet that stays, or isn't there without the agent's changes.
        let names: Vec<(Id, String)> = self.names.iter().map(|(id, name)| (*id, name.clone())).collect();
        for (id, name) in names {
            let token = token(id);
            if !self.without.sheets().iter().any(|s| sheet_references_sheet(s, &token)) {
                continue;
            }
            // The sheet itself, or once it's deleted, whichever has its name now.
            let by_name = |now: &&Id| self.names[*now].eq_ignore_ascii_case(&name);
            let read = if self.now.contains(&id) { Some(id) } else { self.now.iter().find(by_name).copied() };
            // One the agent added that they use has to stay.
            if let Some(read) = read.filter(|r| self.at(*r).is_none()) {
                self.adopt.insert(read);
                continue;
            }
            let name = read.and_then(|r| self.at(r)).map_or(name, |at| self.without.sheets()[at].name.clone());
            let rename = SheetRename::new(&token, &name);
            for (i, s) in self.without.sheets_mut().iter_mut().enumerate() {
                rename_sheet_references(i, s, &rename);
            }
        }
        // What an adopted sheet says about the others has to stay true too.
        for (i, id) in self.now.clone().into_iter().enumerate() {
            let name = live.sheets().get(i).ok_or(Stays)?.name.clone();
            if self.adopted.contains(&id) {
                continue;
            }
            let used = self.adopted.iter().filter_map(|a| self.at(*a)).any(|a| sheet_references_sheet(&self.without.sheets()[a], &name));
            if !used {
                continue;
            }
            let same = self.at(id).is_some_and(|at| self.without.sheets()[at].name == name);
            if !same || !self.shifts(id).is_empty() || self.replaced.contains(&id) {
                self.adopt.insert(id);
            }
        }
        if self.without.sheets().iter().all(|s| s.hidden) {
            return Err(Stays);
        }
        Ok(())
    }

    /// The sheets holding something that would be gone though the agent didn't write it, as when it
    /// sorted rows and a person then typed over one of them: those stay as they are.
    fn losing(&self, live: &SheetsView, trail: &[(bool, Arc<Vec<CStep>>)]) -> Result<Vec<Id>, Stays> {
        let mut left: HashMap<String, i64> = HashMap::new();
        let mut held: Vec<(Id, String)> = Vec::new();
        for (id, a) in self.now.iter().zip(live.sheets()).filter(|(id, _)| !self.adopted.contains(id)) {
            let b = self.at(*id).map(|at| &self.without.sheets()[at]);
            // Only cells that differ can lose anything, unless they all moved.
            let cells = match b {
                Some(b) if self.shifts(*id).is_empty() => different_cells(a, b),
                _ => every_cell(a),
            };
            for at in cells {
                if let Some(text) = a.cell(at).and_then(typed) {
                    *left.entry(text.clone()).or_default() += 1;
                    held.push((*id, text));
                }
            }
            let Some(b) = b else { continue };
            let cells = if self.shifts(*id).is_empty() { different_cells(a, b) } else { every_cell(b) };
            for text in cells.into_iter().filter_map(|at| b.cell(at).and_then(typed)) {
                *left.entry(text).or_default() -= 1;
            }
        }
        if !left.values().any(|n| *n > 0) {
            return Ok(Vec::new());
        }
        for id in self.ids.iter().filter(|id| !self.now.contains(id)) {
            let s = &self.without.sheets()[self.at(*id).ok_or(Stays)?];
            for text in s.rows.iter().flat_map(|r| &r.cells).filter_map(typed) {
                *left.entry(text).or_default() -= 1;
            }
        }
        // What each of the agent's changes wrote that wasn't there before it.
        for (_, steps) in trail.iter().filter(|(agent, _)| *agent) {
            let mut new: HashMap<String, i64> = HashMap::new();
            for (_, before, after) in steps.iter().flat_map(|s| match s {
                CStep::Cells { cells, .. } => cells.as_slice(),
                _ => &[],
            }) {
                if let Some(text) = after.as_ref().and_then(typed) {
                    *new.entry(text).or_default() += 1;
                }
                if let Some(text) = before.as_ref().and_then(typed) {
                    *new.entry(text).or_default() -= 1;
                }
            }
            for (text, n) in new.into_iter().filter(|(_, n)| *n > 0) {
                if let Some(left) = left.get_mut(&text) {
                    *left -= n;
                }
            }
        }
        let mut out: Vec<Id> = held.into_iter().filter(|(_, text)| left[text] > 0).map(|(id, _)| id).collect();
        out.sort_unstable();
        out.dedup();
        Ok(out)
    }

    /// The steps that put the list of sheets back: which there are, their order and names.
    fn back_list(&self, live: &SheetsView) -> Option<Vec<CStep>> {
        let mut out = Vec::new();
        let without = self.without.sheets();
        let mut now = self.now.clone();
        let mut names: Vec<String> = live.sheets().iter().map(|s| s.name.clone()).collect();
        let free = |names: &[String], name: &str| !names.iter().any(|n| n.eq_ignore_ascii_case(name));
        for (i, id) in self.ids.iter().enumerate().filter(|(_, id)| !self.now.contains(id)) {
            let index = self.ids[..i].iter().rev().find_map(|p| now.iter().position(|n| n == p)).map_or(0, |k| k + 1);
            if !free(&names, &without[i].name) {
                return None;
            }
            now.insert(index, *id);
            names.insert(index, without[i].name.clone());
            out.push(CStep::InsertSheet { index, sheet: Arc::new(without[i].clone()) });
        }
        for (i, id) in self.now.iter().enumerate().filter(|(_, id)| !self.ids.contains(id)) {
            let index = now.iter().position(|n| n == id)?;
            now.remove(index);
            names.remove(index);
            out.push(CStep::RemoveSheet { index, sheet: Arc::new(live.sheets().get(i)?.clone()) });
        }
        for (to, id) in self.ids.iter().enumerate() {
            let from = now.iter().position(|n| n == id)?;
            if from != to {
                now.remove(from);
                now.insert(to, *id);
                let name = names.remove(from);
                names.insert(to, name);
                out.push(CStep::MoveSheet { from, to });
            }
        }
        for (sheet, s) in without.iter().enumerate() {
            if s.name == names[sheet] {
                continue;
            }
            let before = std::mem::take(&mut names[sheet]);
            if !free(&names, &s.name) {
                return None;
            }
            names[sheet] = s.name.clone();
            out.push(CStep::RenameSheet { sheet, before, after: s.name.clone(), with: 0 });
        }
        Some(out)
    }

    /// The steps that put sheet `id`, `a` now, back as `b`.
    fn back_sheet(&self, id: Id, sheet: usize, a: &Sheet, b: &Sheet, out: &mut Vec<CStep>) {
        if !self.shifts(id).is_empty() || self.replaced.contains(&id) {
            if !same_sheet(a, b) {
                let shifts: Vec<Shift> = self.shifts(id).iter().map(|s| Shift { sheet, with: 0, ..*s }).collect();
                let moved = (!self.unclear).then(|| super::collab::lines_back(&shifts));
                out.push(CStep::Sheet { sheet, before: Box::new(a.clone()), after: Box::new(b.clone()), shift: None, moved });
            }
            return;
        }
        let cells: Vec<_> = different_cells(a, b).into_iter().map(|at| (at, a.cell(at).cloned(), b.cell(at).cloned())).collect();
        if !cells.is_empty() {
            out.push(CStep::Cells { sheet, cells });
        }
        let mut rows = different_rows(a, b);
        for (row, before, _) in rows.iter_mut().filter(|r| r.1.is_none()) {
            // The row is there while it holds cells, whether it has settings or not.
            let holds = b.rows.binary_search_by_key(row, |r| r.index).is_ok_and(|i| !b.rows[i].cells.is_empty());
            *before = holds.then(Origin::default);
        }
        if !rows.is_empty() {
            out.push(CStep::Rows { sheet, rows });
        }
        if a.merges != b.merges {
            out.push(CStep::Merges { sheet, before: a.merges.clone(), after: b.merges.clone() });
        }
        if !same_origin(&a.origin, &b.origin) || a.size != b.size {
            out.push(CStep::SheetMeta {
                sheet,
                before_origin: a.origin.clone(),
                after_origin: b.origin.clone(),
                before_size: a.size,
                after_size: b.size,
            });
        }
        let shapes = super::shape_steps::changes_between(&a.pictures, &b.pictures, &[]);
        if !shapes.is_empty() {
            out.push(CStep::Shapes { sheet, shapes });
        }
        if !same_charts(&a.charts, &b.charts) {
            out.push(CStep::Charts { sheet, before: a.charts.clone(), after: b.charts.clone() });
        }
    }

    /// The steps from the workbook as it is to what it would be.
    fn back(&self, live: &SheetsView) -> Vec<CStep> {
        let mut out = Vec::new();
        // What's in the sheets, or refers to them, once they're all there.
        let mut rest = Vec::new();
        let without = self.without.sheets();
        match self.back_list(live) {
            // Names that would clash on the way: the whole list at once.
            None => {
                out.push(CStep::Book { before: live.sheets().to_vec(), after: without.to_vec(), shift: None, moved: None, stale: false })
            }
            Some(steps) => {
                // Shown first, and hidden once the rest is back, so there's always one showing.
                let without_of = |id: &Id| self.at(*id).map(|at| &without[at]);
                for (sheet, (id, a)) in self.now.iter().zip(live.sheets()).enumerate() {
                    if a.hidden && without_of(id).is_some_and(|b| !b.hidden) {
                        out.push(CStep::HideSheet { sheet, before: true, after: false });
                    }
                }
                out.extend(steps);
                for (sheet, (b, id)) in without.iter().zip(&self.ids).enumerate() {
                    let Some(at) = self.now.iter().position(|n| n == id).filter(|_| !self.adopted.contains(id)) else { continue };
                    let a = &live.sheets()[at];
                    if b.hidden && !a.hidden {
                        out.push(CStep::HideSheet { sheet, before: false, after: true });
                    }
                    // Its name is already back, and whether it shows.
                    if a.name == b.name && a.hidden == b.hidden {
                        self.back_sheet(*id, sheet, a, b, &mut rest);
                    } else {
                        self.back_sheet(*id, sheet, &Sheet { name: b.name.clone(), hidden: b.hidden, ..a.clone() }, b, &mut rest);
                    }
                }
            }
        }
        let names = |doc: &Document| (crate::names(doc).to_vec(), doc.origin.clone());
        let (a, b) = (names(&live.doc), names(&self.without.doc));
        if self.names_changed && (a.0 != b.0 || !same_origin(&a.1, &b.1)) {
            rest.push(CStep::Names { before: Box::new(a), after: Box::new(b) });
        }
        for name in &self.parts {
            if let (Some(a), Some(b)) = (&live.doc.package, &self.without.doc.package) {
                let (before, after) = (part_bytes(a, name), part_bytes(b, name));
                if before != after {
                    rest.push(CStep::Part { name: name.clone(), before, after });
                }
            }
        }
        // Rows or columns go back first, with how many steps after them say where things are once they
        // have.
        rest.sort_by_key(|s| !matches!(s, CStep::Sheet { moved: Some(lines), .. } if !lines.is_empty()));
        let n = rest.len();
        for (i, step) in rest.iter_mut().enumerate() {
            if let CStep::Sheet { moved: Some(lines), .. } = step {
                if let Some(first) = lines.first_mut() {
                    first.with = (n - i - 1) as i32;
                }
            }
        }
        out.extend(rest);
        out
    }
}

fn part_bytes(pkg: &office_core::opc::Package, name: &str) -> Vec<u8> {
    if pkg.has(name) {
        pkg.part(name).map(<[u8]>::to_vec).unwrap_or_default()
    } else {
        Vec::new()
    }
}

impl SheetsView {
    /// Changes by copy `client`, an agent's, can be undone here from now on.
    pub fn collab_watch(&mut self, client: &str) {
        self.trail.get_or_insert_default().watch(client);
    }

    /// Takes back the changes agents' copies `clients` (one a line) made, from the relay's number `from` on,
    /// as one change of this copy's; everyone else's stay. With `dry`, only says what it would
    /// do, where `kept` counts the sheets and settings that stay because
    /// someone else changed the same thing after.
    pub fn collab_undo(&mut self, clients: &str, from: u64, dry: bool) -> Undone {
        let trail = collab::trail_since(self, clients, from);
        let (steps, kept) = self.without(&trail).unwrap_or_default();
        let changed = steps.len();
        if changed > 0 && !dry {
            let undoes = Undoes { clients: clients.to_string(), from };
            self.pending_cut = None;
            collab::undoing(self, Some(undoes.clone()), |v| {
                let sel = v.sel;
                for step in &steps {
                    v.apply(step, false);
                }
                v.sel.sheet = v.sel.sheet.min(v.sheets().len().saturating_sub(1));
                v.record(steps, sel);
            });
            self.history.mark_undoes(undoes);
            self.calc = None;
            self.recalculate();
            self.changed(None);
        }
        Undone { changed, kept }
    }

    /// The steps from the workbook as it is to what it would be without the agent's changes in
    /// `trail`, and how much stays. `None` if the workbook isn't where the changes left it.
    fn without(&self, trail: &[(bool, Arc<Vec<CStep>>)]) -> Option<(Vec<CStep>, usize)> {
        if trail.is_empty() {
            return None;
        }
        let mut start = SheetsView::scratch(self.doc.clone(), self.kind);
        for s in trail.iter().rev().flat_map(|(_, steps)| steps.iter().rev()) {
            if let CStep::Cells { sheet, cells } = s {
                let there = start.sheets().get(*sheet)?;
                if cells.iter().any(|(at, _, new)| !same_cell(there.cell(*at), new.as_ref())) {
                    return None;
                }
            }
            start.apply(s, true);
        }
        let start = start.doc;
        let mut adopted = BTreeSet::new();
        // Each time around adopts a sheet more, so it ends.
        loop {
            let without = SheetsView::scratch(start.clone(), self.kind);
            let ids: Vec<Id> = (0..without.sheets().len()).collect();
            let mut walk = Walk {
                names: ids.iter().map(|&i| (i, without.sheets()[i].name.clone())).collect(),
                next: ids.len(),
                now: ids.clone(),
                ids,
                without,
                shifts: HashMap::new(),
                replaced: BTreeSet::new(),
                unclear: false,
                charts: HashMap::new(),
                chart: 0,
                adopted: std::mem::take(&mut adopted),
                adopt: BTreeSet::new(),
                gone: BTreeSet::new(),
                names_changed: false,
                parts: BTreeSet::new(),
                columns: Vec::new(),
                renaming: Vec::new(),
                kept: 0,
            };
            let done = trail.iter().try_for_each(|(agent, steps)| walk.change(steps, *agent)).and_then(|()| {
                if walk.adopt.is_empty() {
                    walk.finish(self)
                } else {
                    Ok(())
                }
            });
            if done.is_err() {
                return Some((Vec::new(), 1));
            }
            if walk.adopt.is_subset(&walk.adopted) {
                match walk.losing(self, trail) {
                    Ok(sheets) => walk.adopt.extend(sheets),
                    Err(Stays) => return Some((Vec::new(), 1)),
                }
            }
            if walk.adopt.is_subset(&walk.adopted) {
                return Some((walk.back(self), walk.kept + walk.adopted.len()));
            }
            adopted = std::mem::take(&mut walk.adopted);
            adopted.append(&mut walk.adopt);
        }
    }
}
