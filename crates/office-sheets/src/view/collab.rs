//! A workbook shared with other copies (see `office_engine::collab`).
//!
//! Steps go as a fingerprint of what they replaced and the new content, the way the Word layer
//! sends them: cells one by one (a step of cells applies only if every one still matches), a
//! sheet or the whole book as its JSON, a package part as its bytes. Cell references are
//! absolute, so a step isn't moved to where earlier changes put its content; what no longer
//! matches is dropped, on every copy alike. A cell has one value, so two copies typing in it at
//! once can't merge: the copy whose change was dropped is told, and can put its cells back
//! ([`SheetsView::collab_restore`]).
//!
//! A cell's `style` is an index into the workbook's style sheet, which grows as formats are
//! added, outside the undo steps. So two copies can give the same new index to different
//! formats. An index from before sharing started is the same on every copy and goes as it is,
//! which keeps the file's own style entries exactly. A newer one goes as its [`CellFormat`],
//! and the receiver finds or adds that format. A row's `s` and a column's `style` are indexes
//! too, and a newer one goes in the markup as the format's JSON (`style="#{…}"`). A conditional
//! formatting rule's `dxfId` is an index into the style sheet's differential formats, which
//! grow the same way, so a newer one goes as the format's markup (`dxfId="#<dxf…/>"`) and the
//! receiver finds or adds it.
//!
//! A formula's result isn't part of the check: every copy works results out again after each
//! change, but not between taking back a pending change and checking the next one.

use std::collections::HashMap;
use std::sync::Arc;

use office_core::formats::xlsx::{comments, frames, header_pictures};
use office_core::model::{CellRef, Chart, Document, Origin, Range, Sheet, SheetCell, SheetPicture, SheetRow};
use office_core::xml::{ns, Element, Node, XmlDoc};
use office_engine::collab::Lost;
use office_engine::collab::{self, fingerprint, send_content, take_content, Back, Replica, Shared, Stays};
use office_engine::trail::Trail;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::charts::RefMove;
use super::commands::{adjust_formula_on, put_cell, CellChange, SheetRename};
use super::follow::{self, NameMove, Place, RuleMove};
use super::grow::{Growing, Growth, Wanted};
use super::headers::{self, Renamed};
use super::shape_steps::{ShapeChange, With};
use super::{CStep, Lines, SheetSel, SheetsView, Shift};
use crate::CellFormat;

impl CStep {
    pub(crate) fn inverse(&self) -> CStep {
        match self {
            CStep::Cells { sheet, cells } => {
                CStep::Cells { sheet: *sheet, cells: cells.iter().map(|(at, old, new)| (*at, new.clone(), old.clone())).collect() }
            }
            CStep::SheetMeta { sheet, before_origin, after_origin, before_size, after_size } => CStep::SheetMeta {
                sheet: *sheet,
                before_origin: after_origin.clone(),
                after_origin: before_origin.clone(),
                before_size: *after_size,
                after_size: *before_size,
            },
            CStep::Rows { sheet, rows } => {
                CStep::Rows { sheet: *sheet, rows: rows.iter().map(|(row, old, new)| (*row, new.clone(), old.clone())).collect() }
            }
            CStep::Merges { sheet, before, after } => CStep::Merges { sheet: *sheet, before: after.clone(), after: before.clone() },
            CStep::InsertSheet { index, sheet } => CStep::RemoveSheet { index: *index, sheet: Arc::clone(sheet) },
            CStep::RemoveSheet { index, sheet } => CStep::InsertSheet { index: *index, sheet: Arc::clone(sheet) },
            CStep::MoveSheet { from, to } => CStep::MoveSheet { from: *to, to: *from },
            CStep::HideSheet { sheet, before, after } => CStep::HideSheet { sheet: *sheet, before: *after, after: *before },
            CStep::RenameSheet { sheet, before, after, with } => {
                CStep::RenameSheet { sheet: *sheet, before: after.clone(), after: before.clone(), with: -with }
            }
            CStep::Sheet { sheet, before, after, shift, moved } => CStep::Sheet {
                sheet: *sheet,
                before: after.clone(),
                after: before.clone(),
                shift: shift.and_then(Shift::inverse),
                moved: moved.as_deref().map(lines_back),
            },
            CStep::Book { before, after, shift, moved, stale } => CStep::Book {
                before: after.clone(),
                after: before.clone(),
                shift: shift.and_then(Shift::inverse),
                moved: moved.as_deref().map(lines_back),
                stale: *stale,
            },
            CStep::Charts { sheet, before, after } => CStep::Charts { sheet: *sheet, before: after.clone(), after: before.clone() },
            CStep::Shapes { sheet, shapes } => CStep::Shapes { sheet: *sheet, shapes: shapes.iter().map(ShapeChange::inverse).collect() },
            CStep::ChartRefs { sheet, moves } => {
                let back = |m: &RefMove| RefMove { from: m.to.clone(), to: m.from.clone(), ..*m };
                CStep::ChartRefs { sheet: *sheet, moves: moves.iter().map(back).collect() }
            }
            CStep::Follow { names, rules, whole } => CStep::Follow {
                whole: whole.inverse(),
                names: names.iter().map(|n| NameMove { name: n.name.clone(), from: n.to.clone(), to: n.from.clone() }).collect(),
                rules: rules.iter().rev().map(RuleMove::inverse).collect(),
            },
            CStep::Names { before, after } => CStep::Names { before: after.clone(), after: before.clone() },
            CStep::Part { name, before, after } => CStep::Part { name: name.clone(), before: after.clone(), after: before.clone() },
            CStep::Grow(growth) => CStep::Grow(Growth { undone: !growth.undone, ..growth.clone() }),
            CStep::Results(results) => {
                CStep::Results(results.iter().map(|(key, before, after)| (*key, after.clone(), before.clone())).collect())
            }
        }
    }
}

/// Sheet metadata sent without rows or cells (column widths, CF/validation rules, shown size).
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SentSheetMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    size: Option<(u32, u32)>,
    #[serde(default, skip_serializing_if = "office_core::model::wire::off", with = "office_core::model::wire::origin")]
    origin: Origin,
}

/// One row's XML origin as sent on the wire.
#[derive(Serialize, Deserialize)]
struct SentRowOrigin {
    #[serde(default, skip_serializing_if = "office_core::model::wire::off", with = "office_core::model::wire::origin")]
    origin: Origin,
}

/// A cell's style as it's sent: an index every copy has (one from before sharing started), or
/// the format a newer index resolves to (see the module notes).
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum SentStyle {
    Index(u32),
    Format(Box<CellFormat>),
}

/// A cell as it's sent: the model's JSON, but `style` is a [`SentStyle`].
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SentCell {
    col: u32,
    value: office_core::model::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    formula: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    style: Option<SentStyle>,
    #[serde(default, skip_serializing_if = "office_core::model::wire::off", with = "office_core::model::wire::origin")]
    origin: Origin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    inline_str: Option<bool>,
    /// What an array that can't be worked out came to, apart from `origin` so that an app from
    /// before it doesn't write it in a file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    held: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SentRow {
    index: u32,
    cells: Vec<SentCell>,
    #[serde(default, skip_serializing_if = "office_core::model::wire::off", with = "office_core::model::wire::origin")]
    origin: Origin,
}

/// A sheet as it's sent, cells and all.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SentSheet {
    name: String,
    rows: Vec<SentRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    merges: Vec<Range>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    hidden: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    charts: Vec<Chart>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pictures: Vec<SheetPicture>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    size: Option<(u32, u32)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    part: Option<String>,
    #[serde(default, skip_serializing_if = "office_core::model::wire::off", with = "office_core::model::wire::origin")]
    origin: Origin,
}

/// Rules or links that followed cells, each side as a sheet's markup with only those.
#[derive(Serialize, Deserialize)]
struct SentRules {
    sheet: usize,
    place: Place,
    at: Option<usize>,
    from: Option<String>,
    to: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    set: bool,
}

/// A defined name, which the model keeps without serde.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SentName {
    name: String,
    /// The sheet it belongs to, by position.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sheet: Option<usize>,
    formula: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    hidden: bool,
}

/// The workbook's defined names with the workbook markup they're saved in.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SentNames {
    names: Vec<SentName>,
    #[serde(default, skip_serializing_if = "office_core::model::wire::off", with = "office_core::model::wire::origin")]
    origin: Origin,
}

/// The same sheet on two steps' books: the part it was read from stays with it through
/// renames and moves; a new sheet (no part) goes by name.
fn same_sheet(a: &Sheet, b: &Sheet) -> bool {
    match (&a.part, &b.part) {
        (Some(x), Some(y)) => x == y,
        _ => a.name == b.name,
    }
}

/// Whether a step's new content introduces or leaves a reference to `sheet_name`.
fn step_references_sheet(step: &CStep, sheet_name: &str) -> bool {
    match step {
        CStep::Cells { cells, .. } => {
            cells.iter().any(|(_, _, after)| after.as_ref().is_some_and(|c| super::commands::cell_references_sheet(c, sheet_name)))
        }
        CStep::Charts { after, .. } => super::commands::charts_reference_sheet(after, sheet_name),
        CStep::SheetMeta { after_origin, .. } => super::commands::sheet_origin_references_sheet(after_origin, sheet_name),
        CStep::Sheet { after, .. } => super::commands::sheet_references_sheet(after, sheet_name),
        CStep::InsertSheet { sheet, .. } => super::commands::sheet_references_sheet(sheet, sheet_name),
        CStep::Book { after, .. } => after.iter().any(|s| super::commands::sheet_references_sheet(s, sheet_name)),
        CStep::Names { after, .. } => after.0.iter().any(|n| super::commands::formula_references_sheet(&n.formula, sheet_name)),
        CStep::Part { after, .. } => super::commands::part_bytes_reference_sheet(after, sheet_name),
        CStep::Rows { .. }
        | CStep::Merges { .. }
        | CStep::Shapes { .. }
        | CStep::ChartRefs { .. }
        | CStep::Follow { .. }
        | CStep::RemoveSheet { .. }
        | CStep::MoveSheet { .. }
        | CStep::HideSheet { .. }
        | CStep::Results(_)
        | CStep::Grow(_)
        | CStep::RenameSheet { .. } => false,
    }
}

/// Whether a step put a reference to the sheet at `index`, called `name`, in anything outside it.
fn step_refers_from_elsewhere(step: &CStep, index: usize, name: &str) -> bool {
    step_sheet(step) != Some(index) && step_references_sheet(step, name)
}

/// Whether something outside the sheet at `index`, called `name`, followed cells that were cut and pasted in it.
fn followed_to(step: &CStep, index: usize, name: &str) -> bool {
    match step {
        CStep::ChartRefs { sheet, moves } => {
            *sheet != index && moves.iter().any(|m| super::commands::formula_references_sheet(&m.to, name))
        }
        CStep::Follow { names, rules, .. } => {
            names.iter().any(|n| super::commands::formula_references_sheet(&n.to, name))
                || rules.iter().any(|r| r.sheet != index && r.refers(name))
        }
        _ => false,
    }
}

/// The sheet a step changes something in.
fn step_sheet(step: &CStep) -> Option<usize> {
    match step {
        CStep::Cells { sheet, .. }
        | CStep::SheetMeta { sheet, .. }
        | CStep::Rows { sheet, .. }
        | CStep::Merges { sheet, .. }
        | CStep::Charts { sheet, .. }
        | CStep::Shapes { sheet, .. }
        | CStep::ChartRefs { sheet, .. }
        | CStep::Sheet { sheet, .. } => Some(*sheet),
        _ => None,
    }
}

/// Sheet renames `(before, after)` carried by a step (including legacy `Book` steps).
fn step_renames(step: &CStep) -> Vec<(&str, &str)> {
    match step {
        CStep::RenameSheet { before, after, .. } if before != after => vec![(before.as_str(), after.as_str())],
        CStep::Book { before, after, .. } => before
            .iter()
            .filter_map(|b| {
                let a = after.iter().find(|a| same_sheet(a, b))?;
                (a.name != b.name).then_some((b.name.as_str(), a.name.as_str()))
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Which rows or columns a sent step inserted or deleted, if that's all it did.
fn sent_shift(step: &Value) -> Option<Shift> {
    Shift::deserialize(&step["shift"]).ok().filter(possible)
}

/// Every insertion and deletion of rows or columns in a sent step, on `sheet` or, for the whole
/// workbook, any of its `sheets`. `None` when it doesn't say, or what it says can't be: it isn't
/// known then where anything on those sheets went.
fn sent_lines(step: &Value, sheet: Option<usize>, sheets: usize) -> Lines {
    let lines = match sent_shift(step) {
        Some(s) => vec![s],
        None => Vec::<Shift>::deserialize(&step["moved"]).ok()?,
    };
    lines.iter().all(|s| possible(s) && sheet.map_or(s.sheet < sheets, |i| s.sheet == i)).then_some(lines)
}

/// Every insertion and deletion a sent step for the whole workbook made, in order, if that's all it did:
/// one, deletions of several rows on one sheet, or any on one sheet when it's sent without what came of it.
fn sent_shifts(step: &Value) -> Option<Vec<Shift>> {
    if let Some(s) = sent_shift(step) {
        return Some(vec![s]);
    }
    let lines = sent_lines(step, None, usize::MAX)?;
    let first = *lines.first()?;
    let all = step["after"].is_null();
    lines.iter().all(|s| (all || s.n < 0) && s.sheet == first.sheet && s.rows == first.rows).then_some(lines)
}

/// Where a cell is after `shifts`, those of them on its sheet. `None` when one took it out.
pub(super) fn cell_past(shifts: &[Shift], sheet: usize, at: CellRef) -> Option<CellRef> {
    shifts.iter().filter(|s| s.sheet == sheet).try_fold(at, |at, s| s.cell_after(at))
}

fn possible(s: &Shift) -> bool {
    let max = u64::from(if s.rows { crate::MAX_ROWS } else { crate::MAX_COLS });
    s.n != 0 && s.n.unsigned_abs() <= max && u64::from(s.at) + s.n.min(0).unsigned_abs() <= max
}

/// Puts a step that inserts or deletes rows or columns, or renames a sheet, before those that go with it,
/// where undo has it after them, as it's made: the others do it anew from the first (`take_shift`), or
/// move the rest past it (`Made`). New columns' header cells are emptied before the columns go, as a change
/// of its own.
fn main_first(steps: &mut [CStep]) {
    let at = |s: &CStep| match s {
        CStep::Sheet { shift: Some(s), .. } | CStep::Book { shift: Some(s), .. } => usize::try_from(-i64::from(s.with)).ok(),
        CStep::Sheet { moved: Some(lines), .. } => usize::try_from(-with_all(lines)).ok(),
        // Several rows deleted, which put back would hold what was in them.
        CStep::Book { shift: None, moved: Some(lines), .. } if lines.iter().all(|s| s.n < 0) => usize::try_from(-with_all(lines)).ok(),
        CStep::RenameSheet { with, .. } => usize::try_from(-i64::from(*with)).ok(),
        _ => None,
    };
    // An agent's rows on several sheets go back with the same steps.
    while let Some((i, with)) = steps.iter().enumerate().find_map(|(i, s)| Some((i, at(s).filter(|w| *w > 0 && *w <= i)?))) {
        let on = match &steps[i] {
            CStep::Sheet { sheet, shift: Some(_), .. } => Some(*sheet),
            CStep::Book { shift: Some(s), .. } => Some(s.sheet),
            _ => None,
        };
        // Nothing else that goes with them is on their own sheet.
        let emptied = usize::from(matches!(&steps[i - with], CStep::Cells { sheet, .. } if Some(*sheet) == on));
        match &mut steps[i] {
            CStep::Sheet { shift, moved, .. } | CStep::Book { shift, moved, .. } => {
                let count = |s: &mut Shift| s.with = -s.with - emptied as i32;
                shift.iter_mut().chain(moved.iter_mut().flatten()).for_each(count);
            }
            CStep::RenameSheet { with, .. } => *with = -*with,
            _ => {}
        }
        steps[i - with + emptied..=i].rotate_right(1);
    }
}

/// Some of the steps that go with rows or columns in `steps` may have had nothing left to do, and aren't
/// `done`: those don't count any more, or the ones after would be taken for them.
fn count_with(done: &mut [CStep], steps: &[CStep]) {
    let with = goes_with;
    let same = |a: &CStep, b: &CStep| match (a, b) {
        (CStep::Part { name: a, .. }, CStep::Part { name: b, .. }) => a == b,
        _ => same_place(a, b),
    };
    for i in 0..done.len() {
        let Some(at) = steps.iter().position(|s| with(s) > 0 && same(s, &done[i])) else { continue };
        let there = |s: &&CStep| done[i + 1..].iter().any(|d| same(s, d));
        let left = steps[at + 1..].iter().take(with(&steps[at])).filter(there).count() as i32;
        if let CStep::Sheet { shift: Some(s), moved, .. } | CStep::Book { shift: Some(s), moved, .. } = &mut done[i] {
            s.with = left;
            *moved = Some(vec![*s]);
        } else if let CStep::Book { moved: Some(lines), .. } = &mut done[i] {
            lines.iter_mut().enumerate().for_each(|(i, s)| s.with = if i == 0 { left } else { 0 });
        }
    }
}

/// How many steps after one go with the rows or columns it inserted or deleted.
fn goes_with(step: &CStep) -> usize {
    match step {
        CStep::Sheet { shift: Some(s), .. } | CStep::Book { shift: Some(s), .. } => usize::try_from(s.with).unwrap_or(0),
        CStep::Book { moved: Some(lines), .. } => usize::try_from(with_all(lines)).unwrap_or(0),
        _ => 0,
    }
}

/// How many steps go with all of `lines`.
fn with_all(lines: &[Shift]) -> i64 {
    lines.iter().map(|s| i64::from(s.with)).sum()
}

/// What puts rows and columns back where they were.
pub(super) fn lines_back(lines: &[Shift]) -> Vec<Shift> {
    lines.iter().rev().map(|s| Shift { n: -s.n, with: -s.with, ..*s }).collect()
}

fn sent_name(n: &crate::DefinedName) -> SentName {
    SentName { name: n.name.clone(), sheet: n.sheet, formula: n.formula.clone(), hidden: n.hidden }
}

fn real_name(n: SentName) -> crate::DefinedName {
    crate::DefinedName { name: n.name, sheet: n.sheet, formula: n.formula, hidden: n.hidden }
}

impl SheetsView {
    /// Starts sharing: from now on changes are kept to send, and undo goes through the checks.
    pub fn collab_start(&mut self, client: &str) {
        self.replica = Some(Replica::new(client, &self.doc));
        self.journal = None;
        self.shared_styles = crate::excel(&self.doc).map_or(0, |x| x.styles.len());
        self.shared_dxfs = crate::excel(&self.doc).map_or(0, |x| x.styles.dxf_count());
        self.history = Default::default();
        self.trail = Some(Default::default());
    }

    pub fn collab_stop(&mut self) {
        collab::stop(self);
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
        self.calc = None;
        self.recalculate();
        self.changed(None);
        taken
    }

    /// Takes the changes of a history that isn't followed any more as this copy's own (`collab::adopt`).
    pub fn collab_adopt(&mut self, ops: &[Value], unsent: &Value, count: u64) -> usize {
        let taken = collab::adopt(self, ops, unsent, count);
        self.others_changed |= taken > 0 || !ops.is_empty();
        self.calc = None;
        self.recalculate();
        self.changed(None);
        taken
    }

    pub fn collab_receive(&mut self, op: &Value) -> bool {
        self.collab_receive_all(std::slice::from_ref(op))
    }

    /// Applies changes the relay ordered, then works the formulas out again, as a local
    /// change does.
    pub fn collab_receive_all(&mut self, ops: &[Value]) -> bool {
        let changed = collab::receive(self, ops);
        self.removed.clear();
        if self.replica.as_mut().is_some_and(|r| r.take_changed_by_others()) {
            self.others_changed = true;
        }
        if changed {
            if let Some(j) = &mut self.journal {
                j.invalidate();
            }
            self.pending_cut = None;
            self.calc = None;
            self.recalculate();
            self.changed(None);
        }
        changed
    }

    pub fn collab_pending(&self) -> bool {
        self.replica.as_ref().is_some_and(|r| r.has_pending())
    }

    /// Changes made here that another copy's change to the same cells beat, oldest first:
    /// `[{ id, what, sheet, at, cells, restore, gone?, text? }]`. `what` is `cells` or `sheet` (anything
    /// bigger), `sheet` the sheet's name, `at` the first cell and `cells` how many, and `restore`
    /// whether [`SheetsView::collab_restore`] can put them back. `text` is what was typed, when the first
    /// is `gone` or what a formula in them refers to is.
    pub fn collab_lost(&self) -> Value {
        let Some(r) = &self.replica else { return json!([]) };
        let item = |l: &Lost<CStep>| {
            let since = r.applied_since(l);
            let sheet =
                |i: usize| since.as_deref().and_then(|s| self.map_sheet(i, s)).and_then(|i| self.sheets().get(i)).map(|s| s.name.clone());
            // What was typed, and not what undoing a table's growing did before it.
            let typed = without_shrinking(&l.steps.iter().collect::<Vec<_>>());
            match if typed.is_empty() { l.steps.iter().collect() } else { typed }.as_slice() {
                steps @ [CStep::Cells { sheet: i, cells }, ..] => {
                    let count: usize = steps.iter().map(|s| if let CStep::Cells { cells, .. } = s { cells.len() } else { 0 }).sum();
                    // Where the first is now, or what was typed when it's gone, which can't go back.
                    let others: Vec<(bool, &CStep)> = since.iter().flatten().map(|s| (false, *s)).collect();
                    let now = cells.first().map(|c| (c.0, self.cells_now(*i, vec![(c.0, None, None)], &others).map(|n| n.1[0].0)));
                    let mut out = json!({ "id": l.id, "what": "cells", "sheet": sheet(*i), "at": now.map(|(was, now)| now.unwrap_or(was).to_string()), "cells": count, "restore": self.put_back(l).is_some() });
                    if since.is_some() && matches!(now, Some((_, None))) {
                        out["gone"] = json!(true);
                        out["text"] = json!(self.typed_text(l));
                    } else if !l.undo && self.lost_breaks(l, &others) {
                        out["text"] = json!(self.typed_text(l));
                    }
                    out
                }
                [CStep::Sheet { sheet: i, .. }
                | CStep::SheetMeta { sheet: i, .. }
                | CStep::Rows { sheet: i, .. }
                | CStep::Merges { sheet: i, .. }
                | CStep::RenameSheet { sheet: i, .. }
                | CStep::HideSheet { sheet: i, .. }
                | CStep::Charts { sheet: i, .. }
                | CStep::Shapes { sheet: i, .. }, ..] => {
                    json!({ "id": l.id, "what": "sheet", "sheet": sheet(*i), "restore": false })
                }
                [CStep::Follow { rules, .. }] if matches!(rules.as_slice(), [r] if r.is_comment_change()) => {
                    json!({ "id": l.id, "what": "comment", "sheet": sheet(rules[0].sheet), "restore": false, "text": rules[0].comment_text() })
                }
                _ => json!({ "id": l.id, "what": "sheet", "sheet": null, "restore": false }),
            }
        };
        Value::Array(r.lost().map(item).collect())
    }

    /// Whether a formula a lost change left in its cells would lose something it refers to where it goes
    /// now. What was typed over since doesn't count.
    fn lost_breaks(&self, lost: &Lost<CStep>, others: &[(bool, &CStep)]) -> bool {
        let mut seen = std::collections::HashSet::new();
        lost.steps.iter().rev().any(|step| {
            let CStep::Cells { sheet, cells } = step else { return false };
            let last: Vec<CellChange> = cells.iter().filter(|c| seen.insert((*sheet, c.0))).map(|c| (c.0, None, c.2.clone())).collect();
            self.cells_now(*sheet, last.clone(), others).is_some_and(|(_, now)| breaks(&last, &now))
        })
    }

    /// What a lost change typed in its cells, as copied from them: a tab between cells and a line
    /// for each row.
    fn typed_text(&self, lost: &Lost<CStep>) -> String {
        let mut said: std::collections::BTreeMap<(u32, u32), String> = Default::default();
        for step in &lost.steps {
            let CStep::Cells { cells, .. } = step else { continue };
            for (at, _, new) in cells {
                let text = match new {
                    Some(SheetCell { formula: Some(f), .. }) => format!("={f}"),
                    Some(c) => c.value.display().to_string(),
                    None => String::new(),
                };
                said.insert((at.row, at.col), text);
            }
        }
        let mut out = String::new();
        let mut row = None;
        for ((r, _), text) in said {
            if let Some(last) = row {
                out.push(if last == r { '\t' } else { '\n' });
            }
            row = Some(r);
            out.push_str(&text);
        }
        out
    }

    /// Puts a lost change's cells back over what's in them now, as a new change of this copy's
    /// (which undo takes back). Returns whether the document changed.
    pub fn collab_restore(&mut self, id: u64) -> bool {
        let lost = self.replica.as_ref().and_then(|r| r.lost().find(|l| l.id == id));
        let Some(steps) = lost.and_then(|l| self.put_back(l)) else { return false };
        self.collab_dismiss(id);
        let before = self.sel;
        for step in &steps {
            if let CStep::Cells { sheet, cells } = step {
                for (at, _, cell) in cells {
                    put_cell(&mut self.sheets_mut()[*sheet], *at, cell.clone());
                }
                let at: Vec<CellRef> = cells.iter().map(|c| c.0).collect();
                self.cells_changed(*sheet, &at);
            }
        }
        let new: Vec<_> = steps.iter().filter_map(|s| Some((step_sheet(s)?, s))).map(|(on, s)| (on, super::grow::filled(s, on))).collect();
        self.record(steps, before);
        new.iter().for_each(|(sheet, new)| self.grow_tables(*sheet, new, false));
        true
    }

    /// Which entry of the undo history has each deletion of rows, columns or a sheet in `made`, steps of this
    /// copy's that are, or were, on their way.
    fn deletions(&mut self, made: &[CStep]) -> Vec<Deletion> {
        let mut out = vec![Deletion::No; made.len()];
        // What put some back, and which entry, and where in it, the last one found was.
        let (mut back, mut last) = (Vec::new(), (usize::MAX, usize::MAX));
        for (i, step) in made.iter().enumerate().rev() {
            let n = match step {
                CStep::RemoveSheet { .. } => 1,
                CStep::InsertSheet { .. } => {
                    back.push(i);
                    continue;
                }
                CStep::Sheet { moved: Some(lines), .. } | CStep::Book { moved: Some(lines), .. } if !lines.is_empty() => {
                    if lines.iter().all(|s| s.n > 0) {
                        back.push(i);
                    }
                    if lines.iter().any(|s| s.n > 0) {
                        continue;
                    }
                    1 + usize::try_from(with_all(lines)).unwrap_or(0)
                }
                _ => continue,
            };
            if let Some(k) = back.pop_if(|k| puts_back(&made[*k], step)) {
                (out[i], out[k]) = (Deletion::Undone, Deletion::Undone);
                continue;
            }
            // The two are copies of one, so this is quick.
            let alike = |s: &Sheet, t: &Sheet| s == t && super::agents::same_origin(&s.origin, &t.origin);
            let same = |s: &CStep| match (s, step) {
                (CStep::RemoveSheet { index: a, sheet: s }, CStep::RemoveSheet { index: b, sheet: t }) => a == b && Arc::ptr_eq(s, t),
                (CStep::Sheet { sheet: a, before: s, moved: l, .. }, CStep::Sheet { sheet: b, before: t, moved: m, .. }) => {
                    a == b && l == m && alike(s, t)
                }
                (CStep::Book { before: s, moved: l, .. }, CStep::Book { before: t, moved: m, .. }) => {
                    l == m && s.len() == t.len() && s.iter().zip(t).all(|(s, t)| alike(s, t))
                }
                _ => false,
            };
            let entry = self.history.to_undo().enumerate().rev().find_map(|(k, steps)| {
                let at = (0..steps.len()).rev().find(|at| (k, *at) < last && same(&steps[*at]))?;
                (at + n <= steps.len() && i + n <= made.len()).then_some((k, at))
            });
            if let Some((entry, at)) = entry {
                last = (entry, at);
                out[i] = Deletion::In { entry, at, n };
            }
        }
        out
    }

    /// Forgets a lost change, without putting it back.
    pub fn collab_dismiss(&mut self, id: u64) {
        if let Some(r) = &mut self.replica {
            r.take_lost(id);
        }
    }

    /// Steps that make a lost change's cells say what this copy had in them again: `None` when
    /// it changed more than cells, or a sheet that's gone, or nothing would change.
    fn put_back(&self, lost: &Lost<CStep>) -> Option<Vec<CStep>> {
        if lost.undo {
            return None;
        }
        // Where its sheets are now: sheets added, removed or moved since move them.
        let since = self.replica.as_ref()?.applied_since(lost)?;
        let others: Vec<(bool, &CStep)> = since.iter().map(|s| (false, *s)).collect();
        if self.lost_breaks(lost, &others) {
            return None;
        }
        // What each cell had here last, by sheet: a later step on a cell is the later word.
        let mut mine: Vec<(usize, CellValues)> = Vec::new();
        // A header cell put back renames its column again, with all that says its name now.
        let renames: Vec<Renamed> = lost.steps.iter().filter_map(Renamed::by).collect();
        let goes = |s: &&CStep| match s {
            CStep::ChartRefs { .. } | CStep::Follow { .. } => true,
            CStep::Names { .. } | CStep::Part { .. } => !renames.is_empty(),
            _ => false,
        };
        // What a table did about what was typed isn't what's put back.
        let mut grew = 0;
        let typed = lost.steps.iter().enumerate().filter(|(i, _)| {
            grew = grew.max(i + growth_steps(&lost.steps, *i));
            *i >= grew
        });
        let typed: Vec<&CStep> = typed.map(|(_, s)| s).collect();
        for step in without_shrinking(&typed).into_iter().filter(|s| !goes(s)) {
            let CStep::Cells { sheet, cells } = step else { return None };
            let written = *sheet;
            let sheet = &self.map_sheet(written, &since)?;
            let at = match mine.iter().position(|(s, _)| s == sheet) {
                Some(at) => at,
                None => {
                    mine.push((*sheet, Vec::new()));
                    mine.len() - 1
                }
            };
            for (cell, _, value) in cells.iter().filter(|(_, old, new)| !renames.iter().any(|r| r.is_all(old.as_ref(), new.as_ref()))) {
                let (cell, _, value) = self.cells_now(written, vec![(*cell, None, value.clone())], &others)?.1.remove(0);
                let list = &mut mine[at].1;
                list.retain(|(c, _)| *c != cell);
                list.push((cell, value));
            }
        }
        let renames: Vec<(&str, &str)> = since.iter().flat_map(|s| step_renames(s)).collect();
        let columns = self.renames(&others);
        let mut out = Vec::new();
        for (sheet, cells) in mine {
            let s = self.sheets().get(sheet)?;
            let cells: Vec<_> = cells
                .into_iter()
                .filter_map(|(at, mut mine)| {
                    if let Some(cell) = &mut mine {
                        for &(old, new) in &renames {
                            super::commands::rewrite_cell_sheet_rename(cell, old, new);
                        }
                        columns.iter().for_each(|(on, r)| r.cell(cell, *on == Some(sheet) && r.covers(at)));
                    }
                    let now = s.cell(at).cloned();
                    (now != mine).then_some((at, now, mine))
                })
                .collect();
            if !cells.is_empty() {
                out.push(CStep::Cells { sheet, cells });
            }
        }
        (!out.is_empty()).then_some(out)
    }

    pub fn recovery_start(&mut self) {
        if self.replica.is_some() || self.encoding_chosen {
            self.journal = None;
            return;
        }
        self.shared_styles = crate::excel(&self.doc).map_or(0, |x| x.styles.len());
        self.shared_dxfs = crate::excel(&self.doc).map_or(0, |x| x.styles.dxf_count());
        self.journal = Some(collab::Journal::new(&self.doc));
    }

    pub fn recovery_take(&mut self) -> collab::JournalTake {
        // Writing relates the workbook's parts anew, and leaves out those nothing needed: a change to those, or
        // that brings them back, doesn't fit a copy that was written.
        let anew = |s: &CStep| match s {
            CStep::Part { name, .. } => name.ends_with(".rels") || name.starts_with("xl/worksheets/"),
            CStep::InsertSheet { sheet, .. } => sheet.part.is_some(),
            // It says what the file has of its charts, which is otherwise in the copy.
            CStep::Charts { after, .. } => after.iter().any(|c| c.source.is_some()),
            CStep::Shapes { shapes, .. } => !shapes.iter().all(|c| c.fits_written(self.doc.package.as_ref())),
            _ => false,
        };
        if let Some(j) = self.journal.as_mut().filter(|j| self.written && j.steps().iter().any(anew)) {
            j.invalidate();
        }
        self.whole = self.written;
        let mut taken = collab::journal_take(self);
        if let (true, collab::JournalTake::Delta(op)) = (std::mem::take(&mut self.whole), &mut taken) {
            // And so does a whole sheet, unless it only moves.
            let sheet = |s: &Value| matches!(s["k"].as_str(), Some("sheet" | "book")) && !s["after"].is_null();
            if op["steps"].as_array().is_some_and(|steps| steps.iter().any(sheet)) {
                self.journal.iter_mut().for_each(collab::Journal::invalidate);
                return collab::JournalTake::Invalidated;
            }
            op["whole"] = json!(true);
        }
        taken
    }

    pub fn recovery_apply(&mut self, op: &Value) -> bool {
        self.rewritten = op["whole"] == true;
        let done = collab::journal_apply(self, op);
        self.rewritten = false;
        if !done {
            return false;
        }
        self.others_changed = true;
        self.pending_cut = None;
        self.calc = None;
        self.recalculate();
        self.changed(None);
        true
    }

    /// Whether what a step replaces is `now`'s, which `check` tells.
    fn is_as(&self, check: &str, now: impl FnOnce() -> String) -> bool {
        self.rewritten || now() == check
    }

    /// `new` for sending, in place of `old`.
    fn content<O: Serialize + ?Sized, N: Serialize + ?Sized>(&self, old: &O, new: &N) -> Value {
        use office_core::model::wire;
        let (_, origins) = wire::collect(|| if self.whole { Ok(()) } else { serde_json::to_writer(std::io::sink(), old) });
        wire::encode(&origins, || serde_json::to_value(new).unwrap_or(Value::Null))
    }

    /// Notes steps made here for sending, when shared, and for local crash recovery.
    pub(crate) fn shared_made(&mut self, steps: &[CStep]) {
        if let Some(r) = &mut self.replica {
            r.made(steps.iter().cloned());
        }
        collab::made_alone(self, steps);
        if let Some(j) = &mut self.journal {
            j.made(steps.iter().cloned());
        }
    }

    pub(crate) fn journal_made(&mut self, steps: impl IntoIterator<Item = CStep>) {
        if let Some(j) = &mut self.journal {
            j.made(steps);
        }
    }

    /// An entry stayed as it was: what's left to undo was made without the rows and columns it moved,
    /// which are still there, and what's left to redo with them, which aren't.
    pub(super) fn history_without(&mut self, steps: &[CStep], undo: bool) {
        let mut moved: Vec<Moved> = steps.iter().flat_map(Moved::of).filter(|by| !matches!(by, Moved::Cells(s, _) if s.n == 0)).collect();
        if !undo {
            moved = moved.iter().rev().map(Moved::back).collect();
        }
        for by in moved {
            self.history.left_past(undo, by, |steps, by, done| by.past_entry(steps, done));
        }
    }

    /// Undoes or redoes an entry's steps where the workbook is now, and returns them as applied:
    /// none when nothing of the entry is left to take back. `made` is the entry as it was made.
    /// What stays because someone else changed it since is noted (`undo_stays`).
    pub(crate) fn shared_replay(&mut self, mut steps: Vec<CStep>, made: &[CStep], whole: bool, mixed: bool) -> Vec<CStep> {
        // It holds the sheets as they were, and nothing it did is left to take back.
        steps.retain(|s| !moves_none(s) && !matches!(s, CStep::Follow { names, rules, .. } if names.is_empty() && rules.is_empty()));
        Self::without_following(&mut steps);
        main_first(&mut steps);
        self.shrink_anew(&mut steps);
        let (mut done, mut stays) = (Vec::new(), true);
        if self.keeps_row(&steps) {
            // It stays, as rows that were put in do.
        } else if !mixed || self.refit(&mut steps, made, whole) {
            collab::Replayed { done, stays } = collab::replay(self, &steps, whole);
            count_with(&mut done, &steps);
        } else if let Some(replayed) = self.replay_in_turn(steps, made, whole) {
            collab::Replayed { done, stays } = replayed;
        }
        // Reject undoing or redoing a sheet rename if another peer introduced a reference to the
        // sheet's old name that this history entry did not rewrite.
        if done.iter().flat_map(step_renames).any(|(old, _)| super::commands::workbook_references_sheet(&self.doc, old)) {
            done.iter().rev().for_each(|s| self.revert_step(s));
            done.clear();
            stays = true;
        }
        // What says a column's name follows it, whoever wrote that since.
        let renames: Vec<(String, Renamed)> = done.iter().filter_map(Renamed::in_part).collect();
        for (part, renamed) in renames {
            let on = self.table_sheet(&part);
            done.extend(self.follow_columns(on, &part, &renamed));
        }
        // Nor does a slicer come back with what its column was called.
        let slicer = |s: &CStep| matches!(s, CStep::Part { name, after, .. } if name.starts_with(headers::SLICERS) && !after.is_empty());
        if done.iter().any(slicer) {
            let pkg = self.doc.package.as_ref();
            let tables = pkg.into_iter().flat_map(|pkg| self.sheets().iter().flat_map(|s| crate::tables::parts(pkg, s)));
            for (_, part) in tables.collect::<Vec<_>>() {
                done.extend(self.name_slicers(&part));
            }
        }
        // A table that has columns back finds their headers as others left them, and one that keeps its columns those that
        // were typed before.
        let wider = done.iter().filter_map(|s| match s {
            CStep::Grow(growth) if !growth.undone && !growth.cols.is_empty() => Some((growth.part.clone(), growth.cols.len() as u32)),
            _ => None,
        });
        for (part, n) in wider.collect::<Vec<_>>() {
            if let Some(sheet) = self.table_sheet(&part) {
                let mut cells = Vec::new();
                self.say_names(sheet, &part, n, &mut cells);
                done.extend((!cells.is_empty()).then_some(CStep::Cells { sheet, cells }));
            }
        }
        self.name_columns(&mut done);
        // Nothing but what it was for.
        if done.iter().all(|s| matches!(s, CStep::Grow(_))) {
            done.clear();
        }
        if stays {
            self.undo_stays = self.undo_stays.max(if done.is_empty() { Stays::All } else { Stays::Some });
        }
        self.shared_made(&done);
        done
    }

    /// Undoes or redoes an entry that did more than insert or delete rows or columns, such as fill those it
    /// put in: what comes before that goes first, and then it's made anew from what's left. `None`, with
    /// nothing done, when that can't be.
    fn replay_in_turn(&mut self, mut steps: Vec<CStep>, made: &[CStep], whole: bool) -> Option<collab::Replayed<CStep>> {
        let is = |s: &CStep| matches!(s, CStep::Sheet { .. } | CStep::Book { .. });
        if !steps.iter().position(is).is_some_and(|at| at > 0) {
            return None;
        }
        let (mut done, mut stays) = (Vec::new(), false);
        while !steps.is_empty() {
            let mut rest = steps.split_off(steps.iter().position(is).unwrap_or(steps.len()));
            let before = collab::replay(self, &steps, whole);
            done.extend(before.done);
            stays |= before.stays;
            if rest.is_empty() {
                break;
            }
            let after = rest.split_off((1 + goes_with(&rest[0])).min(rest.len()));
            let fits = self.refit(&mut rest, made, whole);
            let mut moved = if fits { collab::replay(self, &rest, whole) } else { collab::Replayed { done: Vec::new(), stays: true } };
            count_with(&mut moved.done, &rest);
            done.extend(moved.done);
            if moved.stays {
                done.iter().rev().for_each(|s| self.revert_step(s));
                return None;
            }
            steps = after;
        }
        Some(collab::Replayed { done, stays })
    }

    /// Inserting or deleting rows or columns holds the whole sheet, or all of them, as it was. When
    /// others have changed the sheet since, this makes the step anew from the sheet as it is now. `false` when
    /// undoing it would take something of theirs along or leave it pointing at the wrong place.
    fn refit(&mut self, steps: &mut [CStep], made: &[CStep], whole: bool) -> bool {
        let Some(at) = steps.iter().position(|s| matches!(s, CStep::Sheet { .. } | CStep::Book { .. })) else { return true };
        let CStep::Sheet { sheet, shift, .. } = &steps[at] else { return self.refit_book(at, steps, whole) };
        let (sheet, live) = (*sheet, self.sheets().get(*sheet).cloned());
        let deleted = made.iter().find_map(|s| match s {
            CStep::Sheet { shift: Some(s), .. } if s.n < 0 => Some(Shift { n: -s.n, ..*s }),
            _ => None,
        });
        let shift = shift.or(deleted).map(|s| Shift { sheet, ..s });
        // Tables and the like made with a step that holds the sheet move nothing.
        let moves_nothing = made.iter().any(|s| matches!(s, CStep::Sheet { moved: Some(lines), .. } if lines.is_empty())) && !whole;
        if !moves_nothing && self.left_behind(shift, sheet, steps) {
            return false;
        }
        // An agent's rows on other sheets, taken back with the same steps.
        let others: Vec<usize> = steps[at + 1..]
            .iter()
            .filter_map(|s| match s {
                CStep::Sheet { sheet, moved, .. } if moved.as_ref().is_none_or(|l| !l.is_empty()) => Some(*sheet),
                _ => None,
            })
            .collect();
        if others.into_iter().any(|sheet| self.left_behind(None, sheet, steps)) {
            return false;
        }
        let CStep::Sheet { before, after, shift: own, .. } = &steps[at] else { return true };
        let Some(live) = live else { return false };
        let whole_sheet =
            |s: &Shift| goes_whole(std::slice::from_ref(&live), std::slice::from_ref(&**after), Shift { sheet: 0, ..*s }, false);
        if super::agents::same_sheet(&live, before) && own.as_ref().is_none_or(whole_sheet) {
            // Cells left empty differ in what's checked when it's applied.
            if let CStep::Sheet { before, .. } = &mut steps[at] {
                **before = live;
            }
            return true;
        }
        let anew = match (own, shift) {
            _ if whole => None,
            (Some(_), Some(s)) => self.shifted(&[s], false).and_then(|mut sheets| sheets.pop()),
            // Deleted rows go back in with what was in them, and what someone changed since stays.
            (None, Some(s)) => super::agents::put_rows_back((sheet, &live.name), before, &live, after, &[s]),
            _ => None,
        };
        let own = *own;
        let Some(anew) = anew else { return false };
        steps[at] = CStep::Sheet { sheet, before: Box::new(live), after: Box::new(anew), shift: own, moved: shift.map(|s| vec![s]) };
        true
    }

    /// [`Self::refit`] for a step that holds every sheet, since what's on the others is about the rows
    /// or columns it inserts or deletes: that goes with them.
    fn refit_book(&mut self, at: usize, steps: &mut [CStep], whole: bool) -> bool {
        let CStep::Book { before, after, shift, moved, stale } = &steps[at] else { return true };
        // What any of them moves, the first on the sheet moves too.
        let Some(first) = moved.iter().flatten().min_by_key(|s| s.at).copied() else { return false };
        if self.left_behind(Some(first), first.sheet, steps) {
            return false;
        }
        if before.len() == self.sheets().len()
            && before.iter().zip(self.sheets()).all(|(a, b)| super::agents::same_sheet(a, b))
            && shift.as_ref().is_none_or(|s| goes_whole(before, after, *s, true))
        {
            // As in `refit`.
            let live = self.sheets().to_vec();
            if let CStep::Book { before, .. } = &mut steps[at] {
                *before = live;
            }
            return true;
        }
        let anew = match shift {
            _ if whole || *stale => None,
            Some(s) => self.shifted(&[*s], true),
            None if moved.iter().flatten().all(|s| s.n < 0) => self.shifted(&moved.clone().unwrap_or_default(), true),
            None => self.deleted_back(before, after, moved.as_deref().unwrap_or_default()),
        };
        let Some(after) = anew else { return false };
        steps[at] = CStep::Book { before: self.sheets().to_vec(), after, shift: *shift, moved: moved.clone(), stale: false };
        true
    }

    /// The workbook with the rows or columns whose deletion left `base` of `to` back in it.
    fn deleted_back(&self, base: &[Sheet], to: &[Sheet], lines: &[Shift]) -> Option<Vec<Sheet>> {
        let now = self.sheets();
        let name = &now.get(lines.first()?.sheet)?.name;
        if lines.iter().any(|s| s.n < 0) || base.len() != now.len() || to.len() != now.len() {
            return None;
        }
        let each = base.iter().zip(now).zip(to).enumerate();
        each.map(|(i, ((base, now), to))| super::agents::put_rows_back((i, name), base, now, to, lines)).collect()
    }

    /// Whether something outside the sheet refers to what a row or column change moves, and `steps`,
    /// which make it, don't move that: someone wrote it since. When it isn't known what moves
    /// (`None`), anything that refers to `sheet`.
    fn left_behind(&mut self, shift: Option<Shift>, sheet: usize, steps: &[CStep]) -> bool {
        let Some(s) = shift else {
            let Some(name) = self.sheets().get(sheet).map(|s| s.name.clone()) else { return true };
            let elsewhere = |(i, s): (usize, &Sheet)| {
                i != sheet
                    && (super::commands::charts_reference_sheet(&s.charts, &name)
                        || super::commands::sheet_origin_references_sheet(&s.origin, &name)
                        || s.rows.iter().any(|r| r.cells.iter().any(|c| super::commands::cell_references_sheet(c, &name))))
            };
            return self.sheets().iter().enumerate().any(elsewhere)
                || crate::names(&self.doc).iter().any(|n| super::commands::formula_references_sheet(&n.formula, &name))
                || self
                    .doc
                    .package
                    .as_ref()
                    .zip(self.sheets().get(sheet))
                    .is_some_and(|(pkg, s)| !crate::tables::placed(pkg, s).is_empty());
        };
        let outside = self.moved_outside(s);
        // Only one that still says what the change made it say goes back with it.
        let covered = |i: usize, at: CellRef| {
            let live = self.sheets().get(i).and_then(|s| s.cell(at));
            let made = |c: &CellChange| c.0 == at && super::agents::same_content(c.1.as_ref(), live);
            steps.iter().any(|s| matches!(s, CStep::Cells { sheet, cells } if *sheet == i && cells.iter().any(made)))
        };
        let part = |name: &str| steps.iter().any(|s| matches!(s, CStep::Part { name: n, .. } if n == name));
        let book = steps.iter().any(|s| matches!(s, CStep::Book { .. }));
        let names = steps.iter().any(|s| matches!(s, CStep::Names { .. }));
        !names && outside.names
            || outside.parts.iter().any(|p| !part(p))
            || !book && (outside.rules || outside.cells.iter().any(|&(i, at)| !covered(i, at)))
    }

    /// A sheet, or the whole `book`, as it would be with rows or columns of it inserted or deleted now, one
    /// after another: `None` when that would lose something in them, or anything that refers to them.
    fn shifted(&mut self, lines: &[Shift], book: bool) -> Option<Vec<Sheet>> {
        let on = lines.first()?.sheet;
        let before = self.sheets().get(on)?;
        // Nor is anything pushed off the end.
        let content = |c: &SheetCell| crate::cell_has_formula(c) || !c.value.is_empty();
        let over = |c: CellRef| cell_past(lines, on, c).is_some_and(|c| c.row >= crate::MAX_ROWS || c.col >= crate::MAX_COLS);
        if before.rows.iter().any(|r| r.cells.iter().any(|c| content(c) && over(CellRef::new(r.index, c.col)))) {
            return None;
        }
        if lines.iter().any(|s| s.n == 0 || s.sheet != on || pushes_off(before, *s)) {
            return None;
        }
        let all = if book { 0..self.sheets().len() } else { on..on + 1 };
        let before = self.sheets()[all.clone()].to_vec();
        let mut twice = |a: &[Shift], b: &[Shift]| {
            self.fold_arrays(on);
            let mut once = |lines: &[Shift]| {
                for s in lines {
                    self.shift_cells(on, s.rows, s.at, s.n);
                    if book {
                        self.shift_other_sheets(*s);
                    }
                }
                self.sheets()[all.clone()].to_vec()
            };
            let made = (once(a), once(b));
            self.sheets_mut()[all.clone()].clone_from_slice(&before);
            made
        };
        let back = lines_back(lines);
        let (anew, again) = twice(lines, &back);
        if lines.iter().any(|s| s.n < 0) {
            // Put back in, they'd be empty: all the sheet has now has to be there again. Moving cells
            // changes how some are kept, so it's told against the sheet after moving them too.
            let (_, same) = twice(&back, lines);
            if !again.iter().zip(&same).all(|(a, b)| super::agents::same_sheet(a, b)) {
                return None;
            }
        }
        Some(anew)
    }

    /// What style index `index` says here.
    fn cell_format(&self, index: u32) -> CellFormat {
        crate::excel(&self.doc).map(|x| x.styles.format(index)).unwrap_or_default()
    }

    fn sent_cell(&self, c: &SheetCell) -> SentCell {
        let c = &*crate::spill::blanked(c);
        SentCell {
            col: c.col,
            value: c.value.clone(),
            formula: c.formula.as_deref().cloned(),
            style: c.style.map(|i| {
                if (i as usize) < self.shared_styles {
                    SentStyle::Index(i)
                } else {
                    SentStyle::Format(Box::new(self.cell_format(i)))
                }
            }),
            origin: {
                let mut origin = c.origin.clone();
                crate::spill::hold(&mut origin, None);
                origin
            },
            inline_str: Some(c.inline_str.0),
            held: crate::spill::held_text(c),
        }
    }

    /// A cell as checked against a step's fingerprint: a formula's result is left out, since
    /// it's worked out again after every change and a copy taking back its own pending change
    /// doesn't work it out again before checking.
    fn checked(&self, c: Option<&SheetCell>) -> Option<SentCell> {
        c.filter(|c| !crate::spill::is_ghost(c)).map(|c| self.checked_cell(c))
    }

    fn checked_cell(&self, c: &SheetCell) -> SentCell {
        let mut sent = self.sent_cell(c);
        // Keep `inline_str` out of conflict fingerprints so older peers still match cells.
        sent.inline_str = None;
        sent.held = None;
        if c.formula.is_some() || c.origin.get().is_some_and(|o| o.elements().any(|e| e.local == "f")) {
            sent.value = office_core::model::Value::Empty;
        }
        sent
    }

    fn checked_sheet_struct(&self, s: &Sheet) -> SentSheet {
        SentSheet {
            name: s.name.clone(),
            rows: crate::spill::own_rows(s)
                .map(|(r, cells)| SentRow {
                    index: r.index,
                    cells: cells.into_iter().map(|c| self.checked_cell(c)).collect(),
                    origin: self.sent_row(&r.origin),
                })
                .collect(),
            merges: s.merges.clone(),
            hidden: s.hidden,
            charts: s.charts.clone(),
            pictures: s.pictures.clone(),
            size: s.size,
            part: s.part.clone(),
            origin: self.sent_origin(&s.origin),
        }
    }

    /// Without what saving decides, which a crash log's sheet doesn't say until it's read from the saved file.
    fn sheet_meta_fingerprint(&self, origin: &Origin, size: Option<(u32, u32)>) -> String {
        let sent = self.sent_origin(origin);
        let xml = sent.get().map(|e| {
            let mut e = e.clone();
            e.children.retain(|n| !matches!(n, Node::Element(c) if by_saving(c)));
            // What Writan keeps there comes in the order it was made, or read.
            let own = |n: &Node| matches!(n, Node::Element(c) if [comments::LIST, header_pictures::LIST, frames::LIST].contains(&c.local.as_str()));
            let (mut lists, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut e.children).into_iter().partition(own);
            lists.sort_by_key(|n| match n {
                Node::Element(c) if c.local == *header_pictures::LIST => 1,
                Node::Element(c) if c.local == *frames::LIST => 2,
                _ => 0,
            });
            e.children = rest.into_iter().chain(lists).collect();
            e.to_xml_string()
        });
        fingerprint(&(size, xml))
    }

    /// [`Self::sheet_meta_fingerprint`] with all of it, as crash logs up to Writan 1.1 have it.
    fn old_sheet_meta_fingerprint(&self, origin: &Origin, size: Option<(u32, u32)>) -> String {
        fingerprint(&(size, self.sent_origin(origin).get().map(|e| e.to_xml_string())))
    }

    fn row_origin_fingerprint(&self, origin: Option<&Origin>) -> String {
        let xml = origin.and_then(|o| self.sent_row(o).get().map(|e| e.to_xml_string()));
        fingerprint(&xml)
    }

    fn checked_sheet(&self, s: &Sheet) -> Value {
        let mut sent = serde_json::to_value(self.sent_sheet(s)).unwrap_or(Value::Null);
        let cells = crate::spill::own_rows(s).flat_map(|r| r.1);
        let sent_cells = sent["rows"].as_array_mut().into_iter().flatten().flat_map(|r| r["cells"].as_array_mut().into_iter().flatten());
        for (sent, c) in sent_cells.zip(cells) {
            *sent = serde_json::to_value(self.checked_cell(c)).unwrap_or(Value::Null);
        }
        sent
    }

    fn checked_sheets(&self, sheets: &[Sheet]) -> Vec<Value> {
        sheets.iter().map(|s| self.checked_sheet(s)).collect()
    }

    /// A sent cell back in this copy's terms: a newer format finds or takes a local index.
    fn real_cell(&mut self, c: SentCell) -> SheetCell {
        let style = c.style.and_then(|s| match s {
            SentStyle::Index(i) => Some(i),
            SentStyle::Format(f) => {
                let i = crate::excel_mut(&mut self.doc).styles.add(&f);
                (i != 0).then_some(i)
            }
        });
        let mut origin = c.origin;
        if c.held.is_some() {
            crate::spill::hold(&mut origin, c.held);
        }
        SheetCell {
            col: c.col,
            value: c.value,
            formula: c.formula.map(Box::new),
            style,
            origin,
            inline_str: office_core::model::InlineFlag(c.inline_str.unwrap_or(false)),
            spilled: Default::default(),
        }
    }

    fn sent_sheet(&self, s: &Sheet) -> SentSheet {
        SentSheet {
            name: s.name.clone(),
            rows: crate::spill::own_rows(s)
                .map(|(r, cells)| SentRow {
                    index: r.index,
                    cells: cells.into_iter().map(|c| self.sent_cell(c)).collect(),
                    origin: self.sent_row(&r.origin),
                })
                .collect(),
            merges: s.merges.clone(),
            hidden: s.hidden,
            charts: s.charts.clone(),
            pictures: s.pictures.clone(),
            size: s.size,
            part: s.part.clone(),
            origin: self.sent_origin(&s.origin),
        }
    }

    /// A newer style index in an attribute as the format it names, which every copy reads alike.
    fn sent_style(&self, el: &mut Element, attr: &str) {
        if let Some(i) = el.attr(attr).and_then(|v| v.parse::<u32>().ok()).filter(|&i| i as usize >= self.shared_styles) {
            if let Ok(format) = serde_json::to_string(&self.cell_format(i)) {
                el.set_attr("", attr, format!("#{format}"));
            }
        }
    }

    /// [`Self::sent_style`] back in this copy's terms.
    fn real_style(&mut self, el: &mut Element, attr: &str) {
        let Some(format) = el.attr(attr).and_then(|v| v.strip_prefix('#')).map(serde_json::from_str::<CellFormat>) else { return };
        let i = format.map(|f| crate::excel_mut(&mut self.doc).styles.add(&f)).unwrap_or(0);
        el.set_attr("", attr, i.to_string());
    }

    /// A row's markup without where it is, which can be out of date and isn't something anyone changed.
    fn sent_row(&self, origin: &Origin) -> Origin {
        let newer = |v: &str| v.parse::<usize>().is_ok_and(|i| i >= self.shared_styles);
        let sent = |e: &&Element| e.attr("r").is_none() && e.attr("spans").is_none() && !e.attr("s").is_some_and(newer);
        let Some(row) = origin.get() else { return origin.clone() };
        if Some(row).filter(sent).is_some() {
            return origin.clone();
        }
        let mut row = row.clone();
        row.remove_attr("", "r");
        row.remove_attr("", "spans");
        self.sent_style(&mut row, "s");
        if super::hide::says_nothing(&row) {
            return Origin::default();
        }
        Origin::new(row)
    }

    fn real_row(&mut self, origin: Origin) -> Origin {
        match origin.get().filter(|e| e.attr("s").is_some_and(|v| v.starts_with('#'))) {
            Some(row) => {
                let mut row = row.clone();
                self.real_style(&mut row, "s");
                Origin::new(row)
            }
            None => origin,
        }
    }

    /// A sheet's markup with each newer style in its columns as the format it names.
    fn sent_columns(&self, origin: &Origin) -> Origin {
        let newer = |v: &str| v.parse::<usize>().is_ok_and(|i| i >= self.shared_styles);
        let cols = origin.get().and_then(|r| r.child(ns::X, "cols"));
        if !cols.is_some_and(|c| c.elements().any(|c| c.attr("style").is_some_and(newer))) {
            return origin.clone();
        }
        let mut root = origin.get().unwrap().clone();
        for col in root.child_mut(ns::X, "cols").unwrap().elements_mut() {
            self.sent_style(col, "style");
        }
        Origin::new(root)
    }

    fn real_columns(&mut self, origin: Origin) -> Origin {
        let cols = origin.get().and_then(|r| r.child(ns::X, "cols"));
        if !cols.is_some_and(|c| c.elements().any(|c| c.attr("style").is_some_and(|v| v.starts_with('#')))) {
            return origin;
        }
        let mut root = origin.get().unwrap().clone();
        for col in root.child_mut(ns::X, "cols").unwrap().elements_mut() {
            self.real_style(col, "style");
        }
        Origin::new(root)
    }

    /// A sheet's markup with each newer `dxfId` as the format it names, which every copy reads alike.
    fn sent_origin(&self, origin: &Origin) -> Origin {
        let origin = &self.sent_columns(origin);
        // A crash log goes on from the saved file.
        let origin = &origin.get().and_then(comments::as_saved).map_or_else(|| origin.clone(), Origin::new);
        let Some(root) = origin.get() else { return origin.clone() };
        let newer = |e: &Element| e.attr("dxfId").and_then(|v| v.parse::<usize>().ok()).filter(|&i| i >= self.shared_dxfs);
        let rules = || root.children_named(ns::X, "conditionalFormatting").flat_map(|cf| cf.children_named(ns::X, "cfRule"));
        if !rules().any(|r| newer(r).is_some()) {
            return origin.clone();
        }
        let styles = crate::excel(&self.doc).map(|x| &x.styles);
        let mut root = root.clone();
        for cf in root.elements_mut().filter(|e| e.is(ns::X, "conditionalFormatting")) {
            for rule in cf.elements_mut().filter(|e| e.is(ns::X, "cfRule")) {
                if let Some(d) = newer(rule).and_then(|i| styles?.dxf_markup(i)) {
                    rule.set_attr("", "dxfId", format!("#{}", d.to_xml_string()));
                }
            }
        }
        Origin::new(root)
    }

    /// A sent sheet's markup in this copy's terms: each format sent whole finds or takes an index.
    pub(super) fn real_origin(&mut self, origin: Origin) -> Origin {
        let origin = self.real_columns(origin);
        let Some(root) = origin.get() else { return origin };
        let sent = |e: &Element| e.attr("dxfId").is_some_and(|v| v.starts_with('#'));
        if !root.children_named(ns::X, "conditionalFormatting").flat_map(|cf| cf.children_named(ns::X, "cfRule")).any(sent) {
            return origin;
        }
        let mut root = root.clone();
        for cf in root.elements_mut().filter(|e| e.is(ns::X, "conditionalFormatting")) {
            for rule in cf.elements_mut().filter(|e| e.is(ns::X, "cfRule")) {
                let Some(xml) = rule.attr("dxfId").and_then(|v| v.strip_prefix('#')).map(str::to_string) else { continue };
                match office_core::xml::parse_element(&xml) {
                    Ok(el) => {
                        let i = crate::excel_mut(&mut self.doc).styles.add_dxf_markup(&el);
                        rule.set_attr("", "dxfId", i.to_string());
                    }
                    Err(_) => {
                        rule.remove_attr("", "dxfId");
                    }
                }
            }
        }
        Origin::new(root)
    }

    fn sent_sheets(&self, sheets: &[Sheet]) -> Vec<SentSheet> {
        sheets.iter().map(|s| self.sent_sheet(s)).collect()
    }

    fn real_sheet(&mut self, s: SentSheet) -> Sheet {
        let mut sheet = Sheet {
            name: s.name,
            merges: s.merges,
            hidden: s.hidden,
            charts: s.charts,
            pictures: s.pictures,
            size: s.size,
            part: s.part,
            origin: self.real_origin(s.origin),
            ..Default::default()
        };
        for r in s.rows {
            let cells = r.cells.into_iter().map(|c| self.real_cell(c)).collect();
            let origin = self.real_row(r.origin);
            sheet.rows.push(SheetRow { index: r.index, cells, origin });
        }
        sheet
    }

    /// Where `index` points now, past the book changes in `since` (sheets other copies added,
    /// removed or moved that the sender hadn't seen). `None` when its sheet is gone.
    fn map_sheet(&self, index: usize, since: &[&CStep]) -> Option<usize> {
        let mut i = index;
        for s in since {
            match s {
                CStep::Book { before, after, .. } => {
                    let Some(sheet) = before.get(i) else { continue };
                    i = after.iter().position(|s| same_sheet(s, sheet))?;
                }
                CStep::InsertSheet { index: at, .. } => {
                    if i >= *at {
                        i += 1;
                    }
                }
                CStep::RemoveSheet { index: at, .. } => {
                    if i == *at {
                        return None;
                    }
                    if i > *at {
                        i -= 1;
                    }
                }
                CStep::MoveSheet { from, to } => {
                    i = crate::calc::remap_moved_sheet(i, *from, *to);
                }
                _ => {}
            }
        }
        Some(i)
    }

    /// What others' changes in `since` (as [`Shared::take_step`] has it) moved, in order.
    fn moves(&self, since: &[(bool, &CStep)]) -> Vec<Moved> {
        let mut own = own_moving(since);
        let others = since.iter().filter(|(own, _)| !own).flat_map(|(_, s)| Moved::of(s));
        // The step was made after this copy's own earlier ones: past those first.
        others.filter_map(|by| past_own(by, &mut own)).collect()
    }

    /// Notes what the change being taken does itself, with the next `left` steps going with it. `None`
    /// when it can't be told how what others moved is after that.
    fn note_made(&mut self, own: CStep, left: usize, since: &[(bool, &CStep)]) -> Option<()> {
        let unclear = |moves: &[Moved]| moves.iter().filter(|by| matches!(by, Moved::Unclear(_))).count();
        let mut made = std::mem::take(&mut self.made.own);
        made.push(own);
        let mine: Vec<(bool, &CStep)> = made.iter().map(|s| (true, s)).collect();
        let moves = self.moves(&[since, &mine].concat());
        let clear = unclear(&moves) <= unclear(&self.moves(since));
        self.made = Made { own: made, left, moves: Arc::new(moves), ..Default::default() };
        clear.then_some(())
    }

    /// What others' changes in `since` did in the sheet at `index`, last first, as they'd have done it after
    /// this copy's own earlier steps, which `live` has too. `None` when that can't be told, or when those
    /// took out some of it: putting back what they took out would lose that.
    fn theirs_on(&self, index: usize, since: &[(bool, &CStep)]) -> Option<Vec<CStep>> {
        let mut own = own_moving(since);
        let mut out: Vec<(usize, Option<CStep>)> = Vec::new();
        for (_, step) in since.iter().filter(|(own, _)| !own) {
            if matches!(step, CStep::Book { .. }) {
                return None;
            }
            if let CStep::Follow { rules, .. } = step {
                // Nothing here tells how a sheet's rules were before those changed.
                let past: Vec<Moved> = own.iter().flat_map(Moved::of).collect();
                for mut on in rules.iter().map(|r| r.sheet) {
                    with_place(&past, &mut on);
                    out.push((on, None));
                }
            }
            if let Some(mut on) = step_sheet(step) {
                let past: Vec<Moved> = own.iter().flat_map(Moved::of).collect();
                let lines = with_place(&past, &mut on);
                let moves = lines || matches!(step, CStep::Cells { .. }) && !past.is_empty();
                out.push((on, if moves { taken_past(&past, step) } else { Some((*step).clone()) }));
            }
            for by in Moved::of(step) {
                if let Some(by) = past_own(by, &mut own) {
                    out.iter_mut().for_each(|(on, _)| *on = by.sheet(*on));
                }
            }
        }
        out.into_iter().rev().filter(|(on, _)| *on == index).map(|(_, s)| s).collect()
    }

    /// Where cells are now, past `since`, with what each holds. `None` when one is gone.
    fn cells_now(&self, sheet: usize, cells: Vec<CellChange>, since: &[(bool, &CStep)]) -> Option<(usize, Vec<CellChange>)> {
        let n = cells.len();
        let CStep::Cells { sheet, cells } = past_all(&self.moves(since), CStep::Cells { sheet, cells }) else { return None };
        (sheet < self.sheets().len() && cells.len() == n).then_some((sheet, cells))
    }

    /// What was where `made`, a step from before `moves`, says: what `is` finds right. It's in what's
    /// there now, as it is or as it was before `moves`, or in what others' changes replaced.
    fn was(&self, made: &CStep, moves: &[Moved], since: &[(bool, &CStep)], is: impl Fn(&CStep) -> bool) -> Option<CStep> {
        let now = past_all(moves, made.clone());
        let live = match step_sheet(&now) {
            Some(i) => seen(&now, self.sheets().get(i)?),
            None => self.names_step(),
        };
        let mut before = live.clone();
        for by in moves.iter().rev() {
            by.back().past(&mut before, true);
        }
        let place = |found: CStep| with_values(made, &found);
        if let Some(found) = [place(live), place(before)].into_iter().find(&is) {
            return Some(found);
        }
        let mut sheet = step_sheet(made);
        for (_, s) in since.iter().filter(|(own, _)| !own) {
            let found = match (s, sheet) {
                (CStep::Sheet { sheet, before, .. }, Some(i)) if *sheet == i => Some(seen(made, before)),
                (CStep::Book { before, .. }, Some(i)) => before.get(i).map(|s| seen(made, s)),
                _ => same_place(s, made).then(|| with_values(made, s)),
            };
            if let Some(found) = found.filter(&is) {
                return Some(found);
            }
            // From here on it's somewhere else.
            if Moved::of(s).iter().any(|by| by.lines_on(sheet)) {
                break;
            }
            sheet = match sheet {
                Some(i) => Some(self.map_sheet(i, &[s])?),
                None => None,
            };
        }
        None
    }

    fn names_step(&self) -> CStep {
        let names = (crate::names(&self.doc).to_vec(), self.doc.origin.clone());
        CStep::Names { before: Box::new(names.clone()), after: Box::new(names) }
    }

    /// Makes `made`, a change to a sheet's markup or the names from before `since`, where it is now:
    /// `is` tells what it replaced, and `to` what it makes of that. `None` when someone else changed
    /// the same. `after` is [`Self::moves_after`], for a step that goes with rows or columns put back.
    fn take_markup(
        &mut self,
        made: CStep,
        since: &[(bool, &CStep)],
        after: Option<&[Moved]>,
        is: impl Fn(&SheetsView, &CStep) -> bool,
        to: impl FnOnce(&mut SheetsView, CStep) -> Option<CStep>,
    ) -> Option<CStep> {
        let moves = self.moves(since);
        let was = self.was(&made, &moves, since, |s| is(self, s))?;
        let made = to(self, was)?;
        let mut step = past_each(&moves, after, made.clone());
        let live = match step_sheet(&step) {
            Some(i) => with_values(&step, &seen(&step, self.sheets().get(i)?)),
            None => self.names_step(),
        };
        if !same_before(&step, &live) {
            step = match markup_beside(&step, &live) {
                Some(step) => step,
                None => with_returned(&made, step, &live, &moves)?,
            };
        }
        // It has to be all that's changed here, and leave something of the change.
        let still = same_before(&step, &live) && (moves.is_empty() || !same_before(&step, &step.inverse()));
        still.then(|| {
            self.apply(&step, false);
            step
        })
    }

    /// The columns others call something else since, each with the sheet its table is on.
    fn renames(&self, since: &[(bool, &CStep)]) -> Vec<(Option<usize>, Renamed)> {
        let theirs = since.iter().filter(|(own, _)| !own).filter_map(|(_, s)| Renamed::in_part(s));
        // Where the table is now: others can have moved it since.
        let range = |part: &str| crate::tables::range(&self.doc.package.as_ref()?.xml_shared(part).ok()?.root);
        let now = |(part, r): (String, Renamed)| {
            let range = range(&part);
            (self.table_sheet(&part), if let Some(range) = range { r.at(range) } else { r })
        };
        theirs.map(now).collect()
    }

    fn take_cells(&mut self, step: &Value, since: &[(bool, &CStep)], after: Option<&[Moved]>) -> Option<CStep> {
        let mut sent: Vec<&Value> = step["cells"].as_array()?.iter().collect();
        let from = step["sheet"].as_u64()? as usize;
        let mut made: Vec<CellRef> = sent.iter().map(|e| serde_json::from_value(e[0].clone()).ok()).collect::<Option<_>>()?;
        // (Rules and names that follow cells move none.)
        let mut moves = self.moves(since);
        moves.retain(|by| !matches!(by, Moved::Followed(_)));
        let places = |cells: &[CellRef]| CStep::Cells { sheet: from, cells: cells.iter().map(|c| (*c, None, None)).collect() };
        let CStep::Cells { sheet, cells: now } = past_all(&moves, places(&made)) else { return None };
        if now.len() != made.len() {
            // Someone deleted some of them, which does as well where it only emptied them.
            let gone = |at: &CellRef| matches!(past_all(&moves, places(&[*at])), CStep::Cells { cells, .. } if cells.is_empty());
            let (lost, kept): (Vec<_>, Vec<_>) = sent.into_iter().zip(made).partition(|(_, at)| gone(at));
            let place = places(&lost.iter().map(|l| l.1).collect::<Vec<_>>());
            let right = |s: &CStep| {
                let CStep::Cells { cells, .. } = s else { return false };
                cells.iter().zip(&lost).all(|(c, (e, _))| e[1] == fingerprint(&self.checked(c.1.as_ref())))
            };
            let CStep::Cells { cells, .. } = self.was(&place, &moves, since, right)? else { return None };
            for ((at, was, _), (e, _)) in cells.into_iter().zip(&lost) {
                let new: Option<SentCell> = take_content(&was.as_ref().map(|c| self.sent_cell(c)), &e[2])?;
                let new = new.map(|c| self.real_cell(c));
                if !emptied(&(at, was, new)) {
                    return None;
                }
            }
            (sent, made) = kept.into_iter().unzip();
        }
        // Every cell must still be what the step replaced before any of them changes.
        let checks: Vec<&str> = sent.iter().map(|e| e[1].as_str()).collect::<Option<_>>()?;
        let is = |i: usize, c: Option<&SheetCell>| self.is_as(checks[i], || fingerprint(&self.checked(c)));
        let live = self.sheets().get(sheet)?;
        // What others call a table's columns since: a formula from before that says the old names.
        let renames = self.renames(since);
        let called = |cell: &mut Option<SheetCell>, at: CellRef, back: bool| {
            let Some(cell) = cell.as_mut().filter(|c| c.formula.is_some()) else { return };
            let inside = |(on, r): &(Option<usize>, Renamed)| *on == Some(sheet) && r.covers(at);
            if back {
                renames.iter().rev().for_each(|r| r.1.clone().back().cell(cell, inside(r)));
            } else {
                renames.iter().for_each(|r| r.1.cell(cell, inside(r)));
            }
        };
        let from_live = |(i, c): (usize, &CellChange)| {
            let own = Some(live.cell(c.0)).filter(|l| is(i, *l)).map(crate::spill::own);
            own.or_else(|| {
                let mut cell = live.cell(c.0).filter(|_| !renames.is_empty()).cloned();
                called(&mut cell, c.0, true);
                (cell.is_some() && is(i, cell.as_ref())).then_some(cell)
            })
        };
        let mut was: Vec<Option<Option<SheetCell>>> = now.iter().enumerate().map(from_live).collect();
        // One that someone else changed meanwhile may still take this as well: if only one of the two is more than its format,
        // or theirs is a formula that came with a table's new row or column.
        // And what's typed in a row that a protected table just lost stays in a cell that can be changed, as it was there.
        let mut beside: HashMap<CellRef, (bool, bool)> = HashMap::new();
        for (i, was) in was.iter_mut().enumerate().filter(|(_, was)| was.is_none() && moves.is_empty()) {
            let at = now[i].0;
            let theirs = since.iter().enumerate().filter(|(_, (own, _))| !own).filter_map(|(k, (_, s))| match s {
                CStep::Cells { sheet: on, cells } if *on == sheet => cells.iter().find(|c| c.0 == at).map(|c| (k, c)),
                _ => None,
            });
            let Some((k, (_, old, put))) = theirs.into_iter().find(|(_, c)| is(i, c.1.as_ref())) else { continue };
            let filled = put.as_ref().is_some_and(crate::cell_has_formula)
                && super::agents::same_content(put.as_ref(), live.cell(at))
                && came_with_table(since, k);
            *was = Some(old.clone());
            beside.insert(at, (filled, went_with_row(since, k)));
        }
        let missing: Vec<usize> = (0..was.len()).filter(|&i| was[i].is_none()).collect();
        if !missing.is_empty() {
            if moves.is_empty() {
                return None;
            }
            // Moved, or a formula whose references did.
            let place = places(&missing.iter().map(|&i| made[i]).collect::<Vec<_>>());
            let right = |s: &CStep| {
                let CStep::Cells { cells, .. } = s else { return false };
                cells.len() == missing.len() && cells.iter().zip(&missing).all(|(c, &i)| c.0 == made[i] && is(i, c.1.as_ref()))
            };
            let CStep::Cells { cells, .. } = self.was(&place, &moves, since, right)? else { return None };
            for (i, c) in missing.into_iter().zip(cells) {
                was[i] = Some(c.1);
            }
        }
        let mut cells: Vec<CellChange> = Vec::with_capacity(sent.len());
        for (((e, at), mut was), now) in sent.iter().zip(&made).zip(was.into_iter().flatten()).zip(&now) {
            let old = was.as_ref().map(|c| self.sent_cell(c));
            let new: Option<SentCell> = take_content(&old, &e[2])?;
            let mut after = new.map(|mut c| {
                // If an older peer omitted `inline_str` while leaving the text unchanged, keep the
                // local inline-string flag instead of downgrading the cell to a shared string.
                if c.inline_str.is_none() && c.formula.is_none() {
                    c.inline_str = was.as_ref().filter(|w| w.inline_str.0 && w.value == c.value).map(|_| true);
                }
                c.col = at.col;
                self.real_cell(c)
            });
            called(&mut was, now.0, false);
            called(&mut after, now.0, false);
            cells.push((*at, was, after));
        }
        let mine = if moves.is_empty() { Vec::new() } else { cells.clone() };
        let CStep::Cells { mut cells, .. } = past_each(&moves, after, CStep::Cells { sheet: from, cells }) else { return None };
        // Someone deleted what a formula it wrote refers to.
        if breaks(&mine, &cells) {
            return None;
        }
        for (k, (at, old, new)) in cells.iter_mut().enumerate() {
            let live = crate::spill::own(self.sheets()[sheet].cell(*at));
            if let Some((filled, row)) = beside.get(at) {
                let typed = new.as_ref().filter(|_| *row).and_then(|c| c.style);
                *new = super::agents::cell_beside(old.as_ref(), live.as_ref(), new.as_ref(), *filled)?;
                if let (Some(style), Some(cell)) = (typed, new.as_mut()) {
                    cell.style = Some(style);
                }
            }
            if let Some((from, _, made)) = mine.get(k) {
                if !super::agents::same_cell(old.as_ref(), live.as_ref()) {
                    return None;
                }
                let follows = |c: &Option<SheetCell>| c.as_ref().is_some_and(|c| c.formula.is_none() && crate::cell_has_formula(c));
                // One of a group of formulas saved together has no text to move.
                if follows(new) && !(follows(&live) && from == at) {
                    return None;
                }
                // What moves is written anew.
                let text = |c: &Option<SheetCell>| c.as_ref().and_then(|c| c.formula.clone());
                if from != at || text(made) != text(new) {
                    if let Some(c) = new {
                        c.origin = crate::spill::moved(c, *at);
                    }
                }
            }
            *old = live;
        }
        let step = CStep::Cells { sheet, cells };
        self.apply(&step, false);
        Some(step)
    }

    /// Has the formulas of a table's columns say what the change being taken, whose next step changed `cells`, calls those:
    /// where the table grew or was filled, there can be more of them than its author's copy had.
    fn rename_filled(&mut self, sheet: usize, cells: &mut Vec<CellChange>) {
        let Some((part, renamed)) = self.renaming.take().filter(|(part, _)| self.table_sheet(part) == Some(sheet)) else { return };
        let Some(xml) = self.doc.package.as_ref().and_then(|pkg| pkg.xml_shared(&part).ok()) else { return };
        let Some(range) = crate::tables::range(&xml.root) else { return };
        let filled = headers::columns(&xml.root).map(|c| c.child(ns::X, "calculatedColumnFormula").is_some());
        let filled: Vec<u32> = (range.start.col..).zip(filled).filter(|(_, filled)| *filled).map(|(col, _)| col).collect();
        if filled.is_empty() {
            return;
        }
        let known: std::collections::HashSet<CellRef> = cells.iter().map(|c| c.0).collect();
        for row in self.sheets_mut()[sheet].rows.iter_mut().filter(|r| (range.start.row..=range.end.row).contains(&r.index)) {
            for cell in row.cells.iter_mut().filter(|c| filled.contains(&c.col)) {
                let at = CellRef::new(row.index, cell.col);
                if !known.contains(&at) && cell.formula.as_deref().is_some_and(|f| renamed.misses(f, true)) {
                    let was = cell.clone();
                    renamed.cell(cell, true);
                    cells.push((at, Some(was), Some(cell.clone())));
                }
            }
        }
        cells.sort_unstable_by_key(|c| c.0);
    }

    fn take_sheet_meta(&mut self, step: &Value, since: &[(bool, &CStep)], after: Option<&[Moved]>) -> Option<CStep> {
        let made = CStep::SheetMeta {
            sheet: step["sheet"].as_u64()? as usize,
            before_origin: Default::default(),
            after_origin: Default::default(),
            before_size: None,
            after_size: None,
        };
        let check = step["before"].as_str()?;
        let is = |v: &SheetsView, s: &CStep| matches!(s, CStep::SheetMeta { before_origin, before_size, .. } if v.is_as(check, || v.sheet_meta_fingerprint(before_origin, *before_size)) || v.old_sheet_meta_fingerprint(before_origin, *before_size) == check);
        self.take_markup(made, since, after, is, |v, mut was| {
            let CStep::SheetMeta { before_origin, after_origin, before_size, after_size, .. } = &mut was else { return None };
            let old = SentSheetMeta { size: *before_size, origin: v.sent_origin(before_origin) };
            let sent: SentSheetMeta = take_content(&old, &step["after"])?;
            *after_origin = keep_saved(before_origin, v.real_origin(sent.origin));
            *after_size = sent.size;
            Some(was)
        })
    }

    /// Undoes or redoes a change to rows' markup, beside what others changed in them since.
    fn rows_back(&mut self, sheet: usize, rows: &[super::RowChange]) -> Back<CStep> {
        let Some(live) = self.sheets().get(sheet) else { return Back::Stays };
        let (mut out, mut stays) = (Vec::new(), false);
        for (row, was, is) in rows {
            let now = row_markup(live, *row);
            match row_beside(was, &now, is) {
                Some(to) => out.push((*row, now, to)),
                None => stays = true,
            }
        }
        if out.is_empty() {
            return if stays { Back::Stays } else { Back::Gone };
        }
        let done = CStep::Rows { sheet, rows: out };
        self.apply(&done, false);
        self.changed(None);
        if stays {
            Back::Part(done)
        } else {
            Back::Done(done)
        }
    }

    /// A change to a sheet's markup or a table, around what others changed in it since: other columns, or another part.
    fn around_others(&self, step: &CStep) -> CStep {
        if let CStep::Part { name, before, after } = step {
            let live = self.doc.package.as_ref().filter(|pkg| pkg.has(name)).and_then(|pkg| pkg.part(name).ok());
            let beside =
                live.filter(|live| live != before).and_then(|live| Some((live.to_vec(), headers::beside(before, live, after, false)?)));
            return beside.map_or_else(|| step.clone(), |(before, after)| CStep::Part { name: name.clone(), before, after });
        }
        let live = step_sheet(step).filter(|_| matches!(step, CStep::SheetMeta { .. })).and_then(|i| self.sheets().get(i));
        live.and_then(|s| markup_beside(step, &seen(step, s))).unwrap_or_else(|| step.clone())
    }

    /// What a sent change to a row's markup makes of it, where it was `was`. The outer `None` when it can't be.
    fn real_row_after(&mut self, was: &Option<Origin>, sent: &Value) -> Option<Option<Origin>> {
        let old = was.as_ref().map(|o| SentRowOrigin { origin: self.sent_row(o) });
        let sent: Option<SentRowOrigin> = take_content(&old, sent)?;
        Some(sent.map(|r| self.real_row(r.origin)))
    }

    /// One row's markup, as Writan 1.1 kept it for recovering after a crash: with where the row is.
    fn take_old_row(&mut self, step: &Value) -> Option<CStep> {
        let (sheet, row) = (step["sheet"].as_u64()? as usize, u32::try_from(step["row"].as_u64()?).ok()?);
        let live = row_markup(self.sheets().get(sheet)?, row);
        let old = live.as_ref().map(|o| {
            let mut el = o.get().cloned();
            el.iter_mut().for_each(|el| self.sent_style(el, "s"));
            SentRowOrigin { origin: el.map_or_else(Origin::default, Origin::new) }
        });
        if fingerprint(&old.as_ref().and_then(|o| o.origin.get()).map(Element::to_xml_string)) != step["before"].as_str()? {
            return None;
        }
        let sent: Option<SentRowOrigin> = take_content(&old, &step["after"])?;
        let rows = vec![(row, live, sent.map(|r| self.real_row(r.origin)))];
        super::commands::put_rows(self.sheets_mut().get_mut(sheet)?, &rows, false);
        Some(CStep::Rows { sheet, rows })
    }

    /// Changes to rows' markup, each where its row is now and beside what someone else changed in it. A row
    /// someone deleted needs none any more.
    fn take_rows(&mut self, sheet: usize, runs: &[Value], since: &[(bool, &CStep)]) -> Option<CStep> {
        let moves = self.moves(since);
        let to = moves.iter().fold(sheet, |i, by| by.sheet(i));
        self.sheets().get(to)?;
        let mut rows: Vec<super::RowChange> = Vec::new();
        for run in runs {
            let (first, n) = (run[0].as_u64()?, run[1].as_u64()?);
            let end = u32::try_from(first.checked_add(n)?).ok().filter(|&end| end <= crate::MAX_ROWS)?;
            let check = run[2].as_str()?;
            // Rows one after another mostly share their markup.
            let mut last: Option<(Option<usize>, Option<Option<Origin>>)> = None;
            for made in first as u32..end {
                let Some(row) = row_now(&moves, sheet, made)? else { continue };
                let live = row_markup(&self.sheets()[to], row);
                let id = live.as_ref().map(Origin::id);
                if last.as_ref().is_none_or(|l| l.0 != id) {
                    let fits = self.is_as(check, || self.row_origin_fingerprint(live.as_ref()));
                    last = Some((id, if fits { Some(self.real_row_after(&live, &run[3])?) } else { None }));
                }
                let after = match last.as_ref().and_then(|l| l.1.clone()) {
                    Some(after) => after,
                    None => {
                        let made = CStep::Rows { sheet, rows: vec![(made, None, None)] };
                        let one = |s: CStep| if let CStep::Rows { rows, .. } = s { rows.into_iter().next() } else { None };
                        let is = |s: &CStep| matches!(s, CStep::Rows { rows, .. } if matches!(rows.as_slice(), [r] if self.row_origin_fingerprint(r.1.as_ref()) == check));
                        let was = one(self.was(&made, &moves, since, is)?)?.1;
                        let after = self.real_row_after(&was, &run[3])?;
                        row_beside(&was, &live, &after)?
                    }
                };
                rows.push((row, live, after));
            }
        }
        super::commands::put_rows(self.sheets_mut().get_mut(to)?, &rows, false);
        Some(CStep::Rows { sheet: to, rows })
    }

    fn take_merges(&mut self, step: &Value, since: &[(bool, &CStep)]) -> Option<CStep> {
        self.take_same_merges(step, since).or_else(|| self.take_more_merges(step, since))
    }

    /// Cells merged or taken apart beside the ones someone else has changed since.
    /// Whether a table or PivotTable that a part just put on a sheet is on no other table, which can have grown there. It's
    /// taken back if it is.
    fn apart_on_sheet(&mut self, done: &CStep) -> bool {
        let list = |s: &Sheet| s.origin.get().and_then(|o| o.child(ns::X, "tableParts")).map(Element::to_xml_string);
        let sheet = match done {
            CStep::Part { name, .. } => {
                let of = |s: &Sheet| s.part.as_deref().is_some_and(|p| office_core::opc::names::rels_part(p) == *name);
                self.sheets().iter().position(of)
            }
            // Its list of tables comes with the sheet.
            CStep::Sheet { sheet, before, after, .. } if list(before) != list(after) => Some(*sheet),
            _ => None,
        };
        let Some(sheet) = sheet else { return true };
        let tables: Vec<Range> = self.tables(sheet).iter().filter_map(|t| Range::parse(&t.range)).collect();
        let pivots = crate::pivots::on_sheet(&self.doc, sheet).concat();
        let on = |a: &Range, b: &Range| super::commands::overlaps(a, b);
        let clear = tables.iter().enumerate().all(|(i, t)| !tables[..i].iter().chain(&pivots).any(|other| on(t, other)));
        if !clear {
            self.apply(done, true);
        }
        clear
    }

    /// Whether merged cells just put in are on no table, which can have grown there. They're taken back if they are.
    fn off_tables(&mut self, done: &CStep) -> bool {
        let CStep::Merges { sheet, before, after } = done else { return true };
        let new: Vec<Range> = after.iter().filter(|m| !before.contains(m)).copied().collect();
        let off = self.can_merge(*sheet, new.clone()).len() == new.len();
        if !off {
            self.apply(done, true);
        }
        off
    }

    fn take_more_merges(&mut self, step: &Value, since: &[(bool, &CStep)]) -> Option<CStep> {
        let made = CStep::Merges { sheet: step["sheet"].as_u64()? as usize, before: Vec::new(), after: Vec::new() };
        let check = step["before"].as_str()?;
        let moves = self.moves(since);
        let CStep::Merges { sheet, before, .. } =
            self.was(&made, &moves, since, |s| matches!(s, CStep::Merges { before, .. } if fingerprint(before) == check))?
        else {
            return None;
        };
        let after: Vec<Range> = serde_json::from_value(step["after"].clone()).ok()?;
        let new = |was: &[Range], now: &[Range]| now.iter().filter(|m| !was.contains(m)).count();
        let made = new(&before, &after);
        let CStep::Merges { sheet, before: was, after: now } = past_all(&moves, CStep::Merges { sheet, before, after }) else {
            return None;
        };
        let live = self.sheets().get(sheet)?.merges.clone();
        // Someone can have deleted all but one of its cells.
        let after = merges_beside(&was, &now, &live).filter(|_| new(&was, &now) == made)?;
        let step = CStep::Merges { sheet, before: live, after };
        self.apply(&step, false);
        Some(step)
    }

    fn take_same_merges(&mut self, step: &Value, since: &[(bool, &CStep)]) -> Option<CStep> {
        let made = CStep::Merges { sheet: step["sheet"].as_u64()? as usize, before: Vec::new(), after: Vec::new() };
        let check = step["before"].as_str()?;
        let is = |_: &SheetsView, s: &CStep| matches!(s, CStep::Merges { before, .. } if fingerprint(before) == check);
        self.take_markup(made, since, None, is, |_, mut was| {
            let CStep::Merges { after, .. } = &mut was else { return None };
            *after = serde_json::from_value(step["after"].clone()).ok()?;
            Some(was)
        })
    }

    fn take_insert_sheet(&mut self, step: &Value, since: &[(bool, &CStep)]) -> Option<CStep> {
        let index = step["index"].as_u64()? as usize;
        if index > self.sheets().len() {
            return None;
        }
        let sent: SentSheet = take_content(&(), &step["sheet"])?;
        if self.sheets().iter().any(|s| s.name.eq_ignore_ascii_case(&sent.name)) {
            return None;
        }
        let mut sheet = self.real_sheet(sent);
        for by in self.moves(since) {
            match by {
                Moved::Cells(s, name) => sheet = moved_sheet(sheet, s, &name, false),
                Moved::Unclear(i)
                    if i.and_then(|i| self.sheets().get(i)).is_none_or(|s| super::commands::sheet_references_sheet(&sheet, &s.name)) =>
                {
                    return None;
                }
                _ => {}
            }
        }
        // Undoing its deletion, which others' changes to its settings (its widths, filter and rules) came
        // before: they stay.
        let same = |s: &&Arc<Sheet>| {
            same_sheet(s, &sheet) && fingerprint(&self.checked_sheet_struct(s)) == fingerprint(&self.checked_sheet_struct(&sheet))
        };
        let sheet = self.removed.iter().rfind(same).cloned().unwrap_or_else(|| Arc::new(sheet.clone()));
        self.sheets_mut().insert(index, (*sheet).clone());
        self.names_follow(&Moved::Inserted(index));
        Some(CStep::InsertSheet { index, sheet })
    }

    fn take_remove_sheet(&mut self, step: &Value, since: &[&CStep]) -> Option<CStep> {
        let index = self.map_sheet(step["index"].as_u64()? as usize, since)?;
        if !self.another_shows(index) {
            return None;
        }
        let current = self.sheets().get(index)?;
        if !self.is_as(step["before"].as_str()?, || fingerprint(&self.checked_sheet_struct(current))) {
            return None;
        }
        let removed = self.sheets_mut().remove(index);
        self.names_follow(&Moved::Removed(index));
        Some(CStep::RemoveSheet { index, sheet: Arc::new(removed) })
    }

    fn take_move_sheet(&mut self, step: &Value, since: &[&CStep]) -> Option<CStep> {
        let from = self.map_sheet(step["from"].as_u64()? as usize, since)?;
        let to = step["to"].as_u64()? as usize;
        let n = self.sheets().len();
        if from >= n || to >= n || from == to {
            return None;
        }
        let s = self.sheets_mut().remove(from);
        self.sheets_mut().insert(to, s);
        self.names_follow(&Moved::Sheet(from, to));
        Some(CStep::MoveSheet { from, to })
    }

    fn take_hide_sheet(&mut self, step: &Value, since: &[&CStep]) -> Option<CStep> {
        let index = self.map_sheet(step["sheet"].as_u64()? as usize, since)?;
        let after = step["hidden"].as_bool()?;
        // Two copies hiding the last two sheets that show would leave none.
        if self.sheets().get(index)?.hidden == after || after && !self.another_shows(index) {
            return None;
        }
        self.sheets_mut()[index].hidden = after;
        Some(CStep::HideSheet { sheet: index, before: !after, after })
    }

    fn take_rename_sheet(&mut self, step: &Value, all: &[(bool, &CStep)], since: &[&CStep]) -> Option<CStep> {
        let from = step["sheet"].as_u64()? as usize;
        let index = self.map_sheet(from, since)?;
        let before = step["before"].as_str()?.to_string();
        let after = step["after"].as_str()?.to_string();
        if self.sheets().get(index)?.name != before {
            return None;
        }
        // Reject a concurrent rename if another peer introduced references to `before` that
        // this rename's companion rewrite steps could not know about.
        let follows = |s: &CStep| match s {
            CStep::ChartRefs { moves, .. } => moves.iter().any(|m| super::commands::formula_references_sheet(&m.to, &before)),
            CStep::Follow { names, rules, .. } => {
                // What was about it already goes with the rename, to where it is now.
                let new = |from: &str, to: &str| {
                    super::commands::formula_references_sheet(to, &before) && !super::commands::formula_references_sheet(from, &before)
                };
                names.iter().any(|n| new(&n.from, &n.to)) || rules.iter().any(|r| r.refers(&before) && !r.inverse().refers(&before))
            }
            _ => false,
        };
        if since.iter().any(|s| step_references_sheet(s, &before) || follows(s)) {
            return None;
        }
        let lower = after.to_lowercase();
        if self.sheets().iter().enumerate().any(|(i, s)| i != index && s.name.to_lowercase() == lower) {
            return None;
        }
        self.sheets_mut()[index].name = after.clone();
        let with = step["with"].as_i64().and_then(|n| i32::try_from(n).ok()).unwrap_or(0);
        if !since.is_empty() {
            // What goes with it says the new name.
            let own = CStep::RenameSheet { sheet: from, before: before.clone(), after: after.clone(), with };
            self.note_made(own, usize::try_from(with).unwrap_or(0), all);
        }
        Some(CStep::RenameSheet { sheet: index, before, after, with })
    }

    /// The sheet at `index` as it was before others' changes in `since`. `None` when one held the whole
    /// workbook, or it can't be told.
    fn before_others(&self, since: &[(bool, &CStep)], index: usize) -> Option<Sheet> {
        let live = self.sheets().get(index)?;
        let mut out = live.clone();
        for step in self.theirs_on(index, since)? {
            match step {
                CStep::Cells { cells, .. } => super::commands::put_cells_batch(&mut out, &cells, true),
                CStep::Merges { before, .. } => out.merges = before,
                CStep::Charts { before, .. } => out.charts = before,
                CStep::Shapes { shapes, .. } => {
                    let back: Vec<_> = shapes.iter().map(ShapeChange::inverse).collect();
                    super::shape_steps::put(self.doc.package.as_ref(), &mut out.pictures, &back, With::Later);
                }
                CStep::ChartRefs { moves, .. } => {
                    for m in &moves {
                        m.apply(&mut out.charts, true);
                    }
                }
                CStep::Rows { rows, .. } => super::commands::put_rows(&mut out, &rows, true),
                CStep::SheetMeta { before_origin, before_size, .. } => (out.origin, out.size) = (before_origin, before_size),
                CStep::Sheet { before, .. } => out = *before,
                _ => {}
            }
        }
        Some(Sheet { name: live.name.clone(), hidden: live.hidden, ..out })
    }

    fn take_sheet(&mut self, step: &Value, since: &[(bool, &CStep)]) -> Option<CStep> {
        let others: Vec<&CStep> = since.iter().filter(|(own, _)| !own).map(|(_, s)| *s).collect();
        let from = step["sheet"].as_u64()? as usize;
        if let Some(shift) = sent_shift(step) {
            if !others.is_empty() || step["after"].is_null() && self.checks(self.sheets().get(from..=from)?, step) {
                return self.take_shift(vec![shift], step, false, since);
            }
        }
        let index = self.map_sheet(from, &others)?;
        let before = self.sheets().get(index)?.clone();
        let lines = sent_lines(step, Some(from), 0);
        let mut moved = lines.clone().map(|lines| lines.into_iter().map(|s| Shift { sheet: index, ..s }).collect::<Vec<_>>());
        // What someone wrote elsewhere about rows or columns this moves wouldn't move with them.
        let about = |s: &&CStep| step_refers_from_elsewhere(s, index, &before.name) || followed_to(s, index, &before.name);
        if moved.as_ref().is_none_or(|lines| !lines.is_empty()) && others.iter().any(about) {
            return None;
        }
        // It holds the whole sheet, as it was before others changed it.
        let was = self.before_others(since, index)?;
        if !self.is_as(step["before"].as_str()?, || fingerprint(&self.checked_sheet(&was))) {
            return None;
        }
        let sent: SentSheet = take_content(&self.sent_sheet(&was), &step["after"])?;
        let mut after = self.real_sheet(sent);
        let moves = self.moves(since);
        if !super::agents::same_sheet(&was, &before) {
            // Deleted rows go back in among cells someone has changed, and nothing else does.
            let Some([back]) = moved.as_deref().filter(|_| !moves.iter().any(|by| by.lines_on(Some(index)))) else { return None };
            after = super::agents::put_rows_back((index, &before.name), &was, &before, &after, &[*back]).filter(|_| back.n > 0)?;
        }
        // Nor does what it says about rows or columns others moved.
        let elsewhere = |by: &Moved| match by {
            Moved::Cells(_, name) => super::commands::sheet_references_sheet(&after, name),
            Moved::Unclear(_) => true,
            _ => false,
        };
        if moves.iter().filter(|by| !by.lines_on(Some(index))).any(elsewhere) {
            return None;
        }
        let with = lines.as_deref().and_then(|lines| usize::try_from(with_all(lines)).ok()).unwrap_or(0);
        if let Some(lines) = lines.filter(|_| with > 0 && !others.is_empty()) {
            // Others' rows and columns had nothing to move here, but may move what this puts back, as they
            // do what goes with it.
            let own = CStep::Sheet { sheet: from, before: Box::default(), after: Box::default(), shift: None, moved: Some(lines.clone()) };
            self.note_made(own, with, since)?;
            for (by, on) in with_sheets(&self.made.moves, index) {
                let Moved::Cells(s, _) = by else { continue };
                if s.sheet != on {
                    continue;
                }
                if pushes_off(&after, *s) || self.moves_table_back(&before, &after, *s) {
                    return None;
                }
                after = moved_sheet(after, *s, &before.name, true);
            }
            moved = Some(self.shifts_now(lines, since)?);
        }
        self.sheets_mut()[index] = after.clone();
        let shift = sent_shift(step).map(|s| Shift { sheet: index, ..s });
        Some(CStep::Sheet { sheet: index, before: Box::new(before), after: Box::new(after), shift, moved })
    }

    /// Undoes or redoes with a step that holds the sheet, or all of them, just as it has them. `None` when
    /// they aren't as it left them.
    fn sheets_back(&mut self, mut step: CStep) -> Option<CStep> {
        let check = |sheets: &[Sheet]| self.sheets_fingerprint(sheets);
        match &mut step {
            CStep::Sheet { sheet, before, .. } => {
                let live = self.sheets().get(*sheet)?;
                (check(std::slice::from_ref(live)) == check(std::slice::from_ref(before))).then(|| **before = live.clone())?;
            }
            CStep::Book { before, stale, .. } => {
                let live = self.sheets();
                (check(live) == check(before)).then(|| *before = live.to_vec())?;
                *stale = false;
            }
            _ => return None,
        }
        (self.companions, self.made) = (None, Made::default());
        self.apply(&step, false);
        self.note_step_formulas(&step);
        self.changed(None);
        Some(step)
    }

    /// Of what's checked of them before a change to them is made (see [`Self::checked_cell`]).
    fn sheets_fingerprint(&self, sheets: &[Sheet]) -> String {
        fingerprint(&sheets.iter().map(|s| self.checked_sheet_struct(s)).collect::<Vec<_>>())
    }

    /// Whether `live` is what a step sent without its content was made on, when it says.
    fn checks(&self, live: &[Sheet], step: &Value) -> bool {
        step["check"].as_str().is_none_or(|c| self.is_as(c, || self.sheets_fingerprint(live)))
    }

    /// Whether `s` moves a table that's on the sheet `after` a step but not `before` it. Deleting all of a table
    /// leaves its file part as it was, with no step for it, so where that says the table is can't follow.
    fn moves_table_back(&self, before: &Sheet, after: &Sheet, s: Shift) -> bool {
        let Some(pkg) = &self.doc.package else { return false };
        let there = crate::tables::parts(pkg, before);
        crate::tables::parts(pkg, after).iter().filter(|part| !there.contains(part)).any(|(_, name)| {
            let Ok(mut xml) = pkg.xml(name) else { return false };
            let was = xml.to_bytes();
            super::commands::move_table(&mut xml.root, s, &before.name, true).is_none() || xml.to_bytes() != was
        })
    }

    /// Where rows or columns a step inserts or deletes are now, past `since`: `None` when others
    /// inserted or deleted some of the same.
    fn shifts_now(&self, mut shifts: Vec<Shift>, since: &[(bool, &CStep)]) -> Option<Vec<Shift>> {
        for by in self.moves(since) {
            match &by {
                Moved::Cells(s, _) => _ = lines_past(*s, &mut shifts, false)?,
                _ => shifts.iter_mut().for_each(|s| s.sheet = by.sheet(s.sheet)),
            }
        }
        shifts.iter().all(|s| s.sheet < self.sheets().len()).then_some(shifts)
    }

    /// Inserts or deletes rows or columns others changed something around: anew, with all that
    /// refers to them, as it is now. The steps for what isn't in the sheets come after it, and take
    /// theirs from there ([`Self::take_companion`]). `None` when it would take something others did
    /// along. `sent` is one after another on one sheet: all of them deleted, or all put in.
    fn take_shift(&mut self, sent: Vec<Shift>, step: &Value, book: bool, since: &[(bool, &CStep)]) -> Option<CStep> {
        if !book && step["sheet"].as_u64()? != sent.first()?.sheet as u64 {
            return None;
        }
        let shifts = self.shifts_now(sent, since)?;
        let first = *shifts.first()?;
        // How many steps after it are its own. Before it, they've been applied already.
        let with = usize::try_from(with_all(&shifts)).ok()?;
        let content = |c: &SheetCell| crate::cell_has_formula(c) || !c.value.is_empty();
        if shifts.iter().any(|s| (s.n > 0) != (first.n > 0)) {
            return None;
        }
        let over = |c: CellRef| cell_past(&shifts, first.sheet, c).is_some_and(|c| c.row >= crate::MAX_ROWS || c.col >= crate::MAX_COLS);
        let sheet = self.sheets().get(first.sheet)?;
        if first.n > 0
            && (sheet.rows.iter().any(|r| r.cells.iter().any(|c| content(c) && over(CellRef::new(r.index, c.col))))
                || sheet.merges.iter().any(|m| over(m.end)))
        {
            return None;
        }
        let theirs = if first.n < 0 { self.theirs_in(&shifts, since)? } else { Vec::new() };
        let broken = theirs.iter().map(|s| self.broken(s, &[])).collect::<Vec<_>>();
        let before = self.sheets().to_vec();
        let mut anew = None;
        // As a change to the whole workbook when someone has written a formula about the sheet in
        // another that the steps sent have none for.
        for book in [false, true].into_iter().skip(usize::from(book)) {
            let (main, mut companions) = self.shift_now_steps(&shifts, book)?;
            let more = theirs.iter().zip(&broken).any(|(s, was)| self.broken(s, &shifts) > *was);
            for s in companions.iter().rev() {
                self.apply(s, true);
            }
            self.sheets_mut().clone_from(&before);
            if more {
                return None;
            }
            // Crash logs up to Writan 1.1 have none for new columns' header cells, and no one else's changes.
            if companions.len() == with + 1 && since.iter().all(|(own, _)| *own) {
                companions.pop_if(|s| matches!(s, CStep::Cells { sheet, .. } if *sheet == first.sheet));
            }
            if companions.len() <= with {
                anew = Some((main, companions));
                break;
            }
        }
        let (main, companions) = anew?;
        self.apply(&main, false);
        self.companions = (with > 0).then_some((with, companions));
        Some(main)
    }

    /// What others wrote since that deleting rows or columns could break, as places now. `None` when
    /// it's in the rows or columns themselves. Cells they merged there don't stand in its way: they
    /// hear of those (`taken_along`).
    fn theirs_in(&self, shifts: &[Shift], since: &[(bool, &CStep)]) -> Option<Vec<CStep>> {
        let mut own = own_moving(since);
        let mut all: Vec<CStep> = Vec::new();
        // How many steps still to come go with rows or columns, and those that were put back.
        let (mut with, mut back) = (0, Vec::new());
        for (_, step) in since.iter().filter(|(own, _)| !own) {
            let goes = with > 0;
            with = (with - 1).max(0);
            let mut wrote = (*step).clone();
            match step {
                CStep::Sheet { shift: Some(s), .. } | CStep::Book { shift: Some(s), .. } => (with, back) = (i64::from(s.with), Vec::new()),
                CStep::Sheet { moved: Some(lines), .. } | CStep::Book { moved: Some(lines), .. } if !lines.is_empty() => {
                    if !goes {
                        back.clear();
                    }
                    // Unlike rows deleted through a filter, those put back or taken out again, as by undoing an
                    // agent's changes, may go with something that brings a reference back.
                    if matches!(step, CStep::Sheet { .. }) || lines.iter().any(|s| s.n > 0) {
                        back.extend(Moved::of(step));
                    }
                    with = with_all(lines);
                }
                // Nobody wrote what only moves with them.
                _ if goes && back.is_empty() => continue,
                _ if goes => brought(&mut wrote, &back),
                CStep::Names { .. } => brought(&mut wrote, &[]),
                _ => {}
            }
            // Where it is once this copy's own earlier steps and others' later ones are made.
            let past: Vec<Moved> = own.iter().flat_map(Moved::of).collect();
            for by in Moved::of(step).into_iter().filter_map(|by| past_own(by, &mut own)) {
                all.iter_mut().for_each(|s| drop(by.clone().past(s, true)));
            }
            all.push(past_all(&past, wrote));
        }
        let mut out = Vec::new();
        for now in all {
            let here = step_sheet(&now);
            let gone = |c: CellRef| here.is_some_and(|i| cell_past(shifts, i, c).is_none());
            let lost = match &now {
                CStep::Cells { cells, .. } => cells.iter().any(|c| c.2.is_some() && !emptied(c) && gone(c.0)),
                CStep::Rows { rows, .. } => {
                    let wrote = |(row, was, is): &super::RowChange| is.is_some() && !only_folds(was, is) && gone(CellRef::new(*row, 0));
                    shifts.iter().all(|s| s.rows) && rows.iter().any(wrote)
                }
                _ => false,
            };
            if lost {
                return None;
            }
            if matches!(now, CStep::Cells { .. } | CStep::SheetMeta { .. } | CStep::Charts { .. } | CStep::Names { .. }) {
                out.push(now);
            }
        }
        Some(out)
    }

    /// How many references are broken where `step` wrote something, after `shifts`, those made since.
    fn broken(&self, step: &CStep, shifts: &[Shift]) -> usize {
        let sheet = step_sheet(step).and_then(|i| self.sheets().get(i));
        match (step, sheet) {
            (CStep::Cells { sheet: i, cells }, Some(s)) => {
                cells.iter().filter_map(|c| s.cell(cell_past(shifts, *i, c.0)?)?.formula.as_deref()).map(|f| broken_in(f)).sum()
            }
            (CStep::SheetMeta { .. }, Some(s)) => s.origin.get().map_or(0, |o| broken_in(&o.to_xml_string())),
            (CStep::Charts { .. }, Some(s)) => broken_in(&serde_json::to_string(&s.charts).unwrap_or_default()),
            (CStep::Names { after, .. }, _) => {
                let theirs: std::collections::HashSet<&str> = after.0.iter().map(|n| n.name.as_str()).collect();
                crate::names(&self.doc).iter().filter(|n| theirs.contains(n.name.as_str())).map(|n| broken_in(&n.formula)).sum()
            }
            _ => 0,
        }
    }

    /// Takes one of the steps that go with rows or columns that were inserted or deleted anew, as it
    /// came out of that. When there's more than was sent, the change doesn't fit.
    fn take_companion(&mut self, step: &Value, (left, mut steps): (usize, Vec<CStep>)) -> Option<CStep> {
        let is = |s: &CStep| match (step["k"].as_str(), s) {
            (Some("cells"), CStep::Cells { .. }) | (Some("names"), CStep::Names { .. }) => true,
            (Some("part"), CStep::Part { name, .. }) => step["name"] == **name,
            _ => false,
        };
        let step = match steps.iter().position(is) {
            Some(i) => steps.remove(i),
            None => CStep::Cells { sheet: 0, cells: Vec::new() },
        };
        if left > 1 {
            self.companions = Some((left - 1, steps));
        } else if !steps.is_empty() {
            return None;
        }
        self.apply(&step, false);
        Some(step)
    }

    fn take_book(&mut self, step: &Value, since: &[(bool, &CStep)]) -> Option<CStep> {
        if since.iter().any(|(own, _)| !own) {
            // It holds every sheet, so nobody may have changed one.
            return self.take_shift(sent_shifts(step)?, step, true, since);
        }
        if step["after"].is_null() {
            return self.checks(self.sheets(), step).then(|| self.take_shift(sent_shifts(step)?, step, true, since))?;
        }
        let before = self.sheets().to_vec();
        if !self.is_as(step["before"].as_str()?, || fingerprint(&self.checked_sheets(&before))) {
            return None;
        }
        let sent: Vec<SentSheet> = take_content(&self.sent_sheets(&before), &step["after"])?;
        let mut after = Vec::with_capacity(sent.len());
        for s in sent {
            after.push(self.real_sheet(s));
        }
        *self.sheets_mut() = after.clone();
        let shift = sent_shift(step).filter(|s| s.sheet < before.len());
        let moved = sent_lines(step, None, before.len());
        Some(CStep::Book { before, after, shift, moved, stale: false })
    }

    fn take_charts(&mut self, step: &Value, since: &[(bool, &CStep)], after: Option<&[Moved]>) -> Option<CStep> {
        let made = CStep::Charts { sheet: step["sheet"].as_u64()? as usize, before: Vec::new(), after: Vec::new() };
        let check = step["before"].as_str()?;
        let is = |v: &SheetsView, s: &CStep| matches!(s, CStep::Charts { before, .. } if v.is_as(check, || fingerprint(before)));
        self.take_markup(made, since, after, is, |_, mut was| {
            let CStep::Charts { before, after, .. } = &mut was else { return None };
            *after = take_content(before, &step["after"])?;
            Some(was)
        })
    }

    /// Each shape that's still there changes as it was meant to, beside what others did to it. One someone
    /// deleted stays that.
    fn take_shapes(&mut self, step: &Value, since: &[(bool, &CStep)], alone: bool) -> Option<CStep> {
        let shapes = office_core::model::wire::decode(Vec::new(), || Vec::<ShapeChange>::deserialize(&step["shapes"])).ok()?;
        let made = CStep::Shapes { sheet: step["sheet"].as_u64()? as usize, shapes };
        let CStep::Shapes { sheet, shapes } = past_all(&self.moves(since), made) else { return None };
        self.sheets().get(sheet)?;
        let with = match alone {
            _ if self.rewritten => With::Written,
            true => With::Later,
            false => With::Others,
        };
        // One that can only be made whole is lost, and its author told.
        let whole = ShapeChange::regroups(&shapes);
        let shapes = self.put_shapes(sheet, &shapes, with);
        (with != With::Later && !whole || !shapes.is_empty()).then_some(CStep::Shapes { sheet, shapes })
    }

    /// The references still there follow the cells. The others don't stop what was pasted.
    fn take_chart_refs(&mut self, step: &Value, since: &[(bool, &CStep)]) -> Option<CStep> {
        let made = CStep::ChartRefs { sheet: step["sheet"].as_u64()? as usize, moves: serde_json::from_value(step["moves"].clone()).ok()? };
        let CStep::ChartRefs { sheet, mut moves } = past_all(&self.moves(since), made) else { return None };
        let charts = self.sheets_mut().get_mut(sheet).map(|s| &mut s.charts);
        match charts {
            Some(charts) => moves.retain(|m| m.apply(charts, false)),
            None => moves.clear(),
        }
        Some(CStep::ChartRefs { sheet, moves })
    }

    /// Those that still say what they did follow the cells. The others don't stop what was pasted.
    /// `back` for one taken back here, or made again.
    fn take_follow(&mut self, step: &Value, since: &[(bool, &CStep)], back: bool) -> Option<CStep> {
        let names: Vec<NameMove> = serde_json::from_value(step["names"].clone()).ok()?;
        let mut rules = Vec::new();
        for r in Vec::<SentRules>::deserialize(&step["rules"]).ok()? {
            let mut these = |xml: Option<String>| -> Option<Vec<Element>> {
                let root = office_core::xml::parse_element(&xml?).ok()?;
                let root = self.real_origin(Origin::new(root));
                Some(r.place.all(root.get()?).into_iter().cloned().collect())
            };
            rules.push(RuleMove { sheet: r.sheet, place: r.place, at: r.at, from: these(r.from)?, to: these(r.to)?, set: r.set });
        }
        // On its own, a change to a comment or link that's gone, or whose cell is, is lost. Its author is told.
        let change = names.is_empty() && matches!(rules.as_slice(), [one] if one.set || one.is_comment_change());
        let unlinks = change && rules[0].to.is_empty();
        let CStep::Follow { names, rules, .. } = past_all(&self.moves(since), following(names, rules)) else { return None };
        let done = self.followed_as(&names, &rules, back);
        let nothing = matches!(&done, CStep::Follow { rules, .. } if rules.is_empty());
        // (One that never had any goes along with a table that grew.)
        if back && nothing && names.is_empty() && !rules.is_empty() && rules.iter().all(|r| r.place == Place::Spark) {
            return None;
        }
        // Unless someone did the same.
        let as_meant = || rules.first().map_or(unlinks, |r| if r.set { self.links_say(r) } else { self.comment_says(r) });
        (!(change && nothing) || as_meant()).then_some(done)
    }

    fn take_names(&mut self, step: &Value, since: &[(bool, &CStep)], after: Option<&[Moved]>) -> Option<CStep> {
        let check = step["before"].as_str()?;
        let is =
            |v: &SheetsView, s: &CStep| matches!(s, CStep::Names { before, .. } if v.is_as(check, || fingerprint(&sent_names(before))));
        self.take_markup(self.names_step(), since, after, is, |_, mut was| {
            let CStep::Names { before, after } = &mut was else { return None };
            let sent: SentNames = take_content(&sent_names(before), &step["after"])?;
            **after = (sent.names.into_iter().map(real_name).collect(), sent.origin);
            Some(was)
        })
    }

    /// The parts of the tables on the sheet where something moved.
    fn tables_on(&self, by: &Moved) -> Vec<String> {
        let Some(pkg) = &self.doc.package else { return Vec::new() };
        let on = self.sheets().iter().enumerate().filter(|(i, _)| by.lines_on(Some(*i)));
        on.flat_map(|(_, s)| crate::tables::placed(pkg, s)).collect()
    }

    fn take_part(&mut self, step: &Value, since: &[(bool, &CStep)], then: Option<&[Moved]>) -> Option<CStep> {
        let name = step["name"].as_str().filter(|n| !n.is_empty())?.to_string();
        // A part the step adds isn't there yet, and one it removes ends up empty.
        let pkg = self.doc.package.as_ref()?;
        let before = if pkg.has(&name) { pkg.part(&name).ok()?.to_vec() } else { Vec::new() };
        let check = step["before"].as_str()?;
        let rewritten = self.rewritten;
        let is = |part: &[u8]| rewritten || fingerprint(&collab::base64(part)) == check;
        let mut after = collab::unbase64(step["after"].as_str()?)?;
        if name.starts_with(comments::NOTE_PICTURES) && (after.is_empty() || before == after) {
            // Named by what's in it, so someone else's note brought the same one.
            return Some(CStep::Part { name, before: before.clone(), after: before });
        }
        let moves = self.moves(since);
        if before.is_empty() || after.is_empty() || moves.is_empty() && is(&before) || !is_table(&before) {
            let then = then.unwrap_or_default();
            if !is(&before) || moves.iter().chain(then).any(|by| self.tables_on(by).contains(&name) || by.refers(&after)) {
                return None;
            }
        } else {
            after = self.table_now(&name, &before, &after, (&moves, then.unwrap_or(&moves)), since, is)?;
        }
        let theirs: Vec<&CStep> = since.iter().filter(|(own, _)| !own).map(|(_, s)| *s).collect();
        if returns_filtered(&theirs, &name, &before, &after) {
            return None;
        }
        // Someone wrote a formula with what this calls something else, which it doesn't know of.
        let on = self.table_sheet(&name);
        if let Some(renamed) = Renamed::of(&before, &after) {
            // What came with a table's new rows says it as the cells over it do, and follows with those (`rename_filled`).
            let (grown, typed): (Vec<_>, Vec<_>) = since.iter().copied().enumerate().partition(|(k, _)| came_with_table(since, *k));
            let typed: Vec<_> = typed.into_iter().map(|(_, s)| s).collect();
            let known = |s: &CStep| {
                let CStep::Cells { cells, .. } = s else { return true };
                on.is_some_and(|on| self.says_elsewhere(on, &renamed, cells))
            };
            let lost = grown.iter().any(|(_, (_, s))| renamed.missed_by(s, on) && !known(s));
            if lost || written_now(&typed).iter().any(|s| renamed.missed_by(s, on)) {
                return None;
            }
        }
        super::rules::put_part(self.doc.package.as_mut()?, &name, &after);
        if name.starts_with(headers::SLICERS) && !after.is_empty() {
            // One made of a column someone has renamed.
            let renamed: Vec<String> = theirs.iter().filter_map(|s| Some(Renamed::in_part(s)?.0)).collect();
            renamed.iter().for_each(|table| _ = self.name_slicers(table));
            after = self.doc.package.as_ref()?.part(&name).ok()?.to_vec();
        }
        for (id, code) in Vec::<(u32, String)>::deserialize(&step["formats"]).unwrap_or_default() {
            crate::excel_mut(&mut self.doc).styles.know_number_format(id, &code);
        }
        Some(CStep::Part { name, before, after })
    }

    /// Whether the sheet of the table in the part `name` lets people put in rows, as it has to for Tab to add one again.
    fn takes_rows(&self, name: &str) -> bool {
        let protection = self.table_sheet(name).map(|sheet| self.protection(sheet));
        protection.is_some_and(|p| p.is_none_or(|p| p.allows.contains(&"insertRows")))
    }

    /// The last row of the table in the part `name`.
    fn table_end(&self, name: &str) -> Option<u32> {
        let xml = self.doc.package.as_ref()?.xml_shared(name).ok()?;
        Some(crate::tables::range(&xml.root)?.end.row)
    }

    /// Whether a table can still have the rows and columns that redoing gives it back: with `empty`, only if nothing is in them.
    fn still_grows(&self, step: &Value, empty: bool) -> bool {
        let range = |part: &[u8]| crate::tables::range(&office_core::xml::parse(part).ok()?.root);
        let name = step["name"].as_str().unwrap_or_default();
        let live = self.doc.package.as_ref().and_then(|pkg| Some(pkg.part(name).ok()?.to_vec()));
        let Some((xml, sheet)) = live.and_then(|l| office_core::xml::parse(&l).ok()).zip(self.table_sheet(name)) else { return false };
        let Some(to) = step["after"].as_str().and_then(collab::unbase64).and_then(|after| range(&after)) else { return false };
        let from = crate::tables::range(&xml.root);
        let free = |r| if empty { self.room(sheet, r, &Default::default()) } else { self.free_of_others(sheet, r) };
        from.is_some_and(|from| super::grow::strips(from, to).all(free))
    }

    /// Whether a formula in the table that isn't among `cells` says what `renamed` calls something else.
    fn says_elsewhere(&self, sheet: usize, renamed: &Renamed, cells: &[CellChange]) -> bool {
        let but: std::collections::HashSet<CellRef> = cells.iter().map(|c| c.0).collect();
        let mut rows = self.sheets()[sheet].rows.iter().flat_map(|r| r.cells.iter().map(|c| (CellRef::new(r.index, c.col), c)));
        rows.any(|(at, c)| renamed.covers(at) && !but.contains(&at) && c.formula.as_deref().is_some_and(|f| renamed.misses(f, true)))
    }

    /// Whether the row that `steps`, past [`Self::shrink_anew`], would take out of a protected sheet's table has to stay: someone
    /// has filled it in, or it isn't the last one now.
    fn keeps_row(&self, steps: &[CStep]) -> bool {
        let growth = steps.iter().find_map(|s| match s {
            CStep::Grow(growth) if growth.undone && !growth.locks.is_empty() => Some(growth),
            _ => None,
        });
        let Some(growth) = growth else { return false };
        let live = self.doc.package.as_ref().and_then(|pkg| pkg.part(&growth.part).ok());
        let takes = steps.iter().find_map(|s| match s {
            CStep::Part { name, before, after } if *name == growth.part && Some(before.as_slice()) == live => rows_less(before, after),
            _ => None,
        });
        takes.is_none_or(|rows| self.rows_in_use(&growth.part, rows, steps))
    }

    /// Makes undoing a growth in `steps` go by the table as it is now, as others can have had it grow too. What they typed over
    /// in the cells it filled stays.
    fn shrink_anew(&self, steps: &mut [CStep]) {
        let Some(at) = steps.iter().position(|s| matches!(s, CStep::Grow(growth) if growth.undone)) else { return };
        let CStep::Grow(growth) = steps[at].clone() else { return };
        let mut less = None;
        let Some(live) = self.doc.package.as_ref().and_then(|pkg| Some(pkg.part(&growth.part).ok()?.to_vec())) else { return };
        for step in &mut steps[..at] {
            match step {
                CStep::Part { name, before, after } => {
                    // As it was, to the byte, if nobody has changed it.
                    let shrunk = if *before == live { Some(after.clone()) } else { super::grow::without(&live, before, after) };
                    if let Some(shrunk) = shrunk {
                        (*name, *before, *after) = (growth.part.clone(), live.clone(), shrunk);
                        less = rows_less(before, after);
                    }
                }
                CStep::Cells { sheet, cells } => {
                    let Some(s) = self.sheets().get(*sheet) else { continue };
                    cells.retain(|(at, was, to)| super::agents::cell_back(was.as_ref(), s.cell(*at), to.as_ref()).is_some());
                }
                _ => {}
            }
        }
        // Where others' undo had taken out the rows over it, it brought those back too.
        if let (CStep::Grow(growth), Some(rows)) = (&mut steps[at], less) {
            if !growth.locks.is_empty() {
                growth.rows = rows.end() + 1 - rows.start();
            }
        }
    }

    /// Makes a change to a table that has it grow anew from what's here now: as far as that still goes, which can be not at
    /// all. The part comes first, and the steps after it go by what this leaves in `growing`.
    fn take_growth(&mut self, step: &Value, growth: Growth, since: &[(bool, &CStep)]) -> Option<CStep> {
        let name = growth.part.clone();
        let live = self.doc.package.as_ref().and_then(|pkg| Some(pkg.part(&name).ok()?.to_vec())).unwrap_or_default();
        let planned = || {
            let moves = self.moves(since);
            let made = collab::unbase64(step["after"].as_str()?)?;
            let made = table_past(&made, &with_sheets(&moves, self.placed_on(&name)?))?.root;
            let xml = office_core::xml::parse(&live).ok()?;
            let (from, sent) = (crate::tables::range(&xml.root)?, crate::tables::range(&made)?);
            let mut end = from.end;
            if growth.rows > 0 {
                end.row = end.row.max(sent.end.row);
            }
            let new = |c: &Element| growth.cols.iter().find(|new| c.attr("id") == Some(&new.0)).map(|new| new.1.clone());
            let names = (sent.start.col..).zip(headers::columns(&made)).filter_map(|(col, c)| Some((col, new(c)?)));
            let names: std::collections::BTreeMap<u32, Option<super::grow::HeaderFormula>> = names.collect();
            // Unless someone took out those before them.
            let mut past = names.keys().copied().filter(|col| *col > from.end.col);
            if past.clone().next() == Some(from.end.col + 1) {
                end.col = past.next_back().unwrap_or(end.col);
            }
            let filled = |c: &Element| growth.fills.iter().any(|id| c.attr("id") == Some(id));
            let columns = (sent.start.col..=end.col).zip(headers::columns(&made));
            let fills = columns.filter(|(_, c)| filled(c)).map(|(col, _)| col).collect();
            let to = Range { start: sent.start, end };
            let rows = super::grow::new_rows(&xml, to);
            // (Whether a protected sheet lets it was up to its author's, as with what's typed.)
            let sheet = self.table_sheet(&name).filter(|sheet| !growth.locks.is_empty() || self.protection(*sheet).is_none())?;
            let (xml, mut put) = self.planned(sheet, xml, Wanted { to, fills, names: Some(names) })?;
            let lock = |c: &Element| growth.locks.iter().find(|l| c.attr("id") == Some(&l.0)).map(|l| l.1);
            put.locks = (to.start.col..).zip(headers::columns(&xml.root)).filter_map(|(col, c)| Some((col, lock(c)?))).collect();
            Some((xml.to_bytes(), put, rows))
        };
        let (after, put, rows) = planned().map_or((live, None, None), |(after, put, rows)| (after, Some(put), rows));
        let done = self.put_table(&name, &after);
        self.growing = Some(Growing::Cells(name, put, rows));
        Some(done)
    }

    /// Takes a step of a change that has a table grow.
    fn take_grown(&mut self, growing: Growing, step: &Value, since: &[(bool, &CStep)]) -> Option<CStep> {
        match growing {
            Growing::Part(growth) => self.take_growth(step, growth, since),
            Growing::Cells(part, put, rows) => {
                let others: Vec<&CStep> = since.iter().filter(|(own, _)| !own).map(|(_, s)| *s).collect();
                let sheet = self.table_sheet(&part).or_else(|| self.map_sheet(step["sheet"].as_u64()? as usize, &others))?;
                let done = put.map(|put| self.put_cells(sheet, put));
                // (Hidden ones it made are sent.)
                self.hidden_rows.clear();
                self.growing = Some(Growing::Rules(part, rows));
                Some(done.unwrap_or(CStep::Cells { sheet, cells: Vec::new() }))
            }
            Growing::Rules(part, rows) => {
                let done = self.table_sheet(&part).zip(rows).map(|(sheet, rows)| self.lengthen_rules(sheet, rows));
                Some(done.unwrap_or_else(|| following(Vec::new(), Vec::new())))
            }
        }
    }

    /// The workbook's own number formats that a pivot table's part names, with their numbers.
    fn formats_in(&self, name: &str, part: &[u8]) -> Vec<(u32, &str)> {
        let styles = crate::excel(&self.doc).map(|x| &x.styles).filter(|_| name.starts_with("xl/pivot") && !name.contains("Records"));
        let text = std::str::from_utf8(part).unwrap_or_default();
        let ids = text.split("numFmtId=\"").skip(1).filter_map(|t| t.split('"').next()?.parse::<u32>().ok());
        let ids: std::collections::BTreeSet<u32> = ids.filter(|id| *id >= 164).collect();
        ids.into_iter().filter_map(|id| Some((id, styles?.number_format(id)))).collect()
    }

    /// The sheet that has the table or PivotTable in the part `name`.
    fn placed_on(&self, name: &str) -> Option<usize> {
        let pkg = self.doc.package.as_ref()?;
        self.sheets().iter().position(|s| crate::tables::placed(pkg, s).iter().any(|part| part == name))
    }

    /// `made`, what a change from before `moves` made of the table in the part `name`, as it is after
    /// them: past `then`, which are the same once the change's own rows or columns are back. `is` tells
    /// the table it was made from. `None` when someone else changed more of the table (now `live`) than
    /// where it is and what other columns are called, or it's gone.
    fn table_now(
        &self,
        name: &str,
        live: &[u8],
        made: &[u8],
        (moves, then): (&[Moved], &[Moved]),
        since: &[(bool, &CStep)],
        is: impl Fn(&[u8]) -> bool,
    ) -> Option<Vec<u8>> {
        let table = |part: &[u8]| office_core::xml::parse(part).ok();
        // The sheet it's on, as each of `moves` has it.
        let last = self.placed_on(name)?;
        let now = |part: &[u8]| table_past(part, &with_sheets(moves, last));
        // What it was made from is what's there now, or what one of the changes since replaced or, for
        // the same copy's own, made. Otherwise it's from the same change, and is here only moved.
        let seen = since.iter().filter_map(|(own, s)| match s {
            CStep::Part { name: n, before, after } if n == name => Some(if *own { after } else { before }),
            _ => None,
        });
        let (base, was) = match std::iter::once(live).chain(seen.map(Vec::as_slice)).find(|part| is(part)) {
            Some(part) => (part.to_vec(), now(part)?),
            None => {
                let back = with_sheets(moves, last).iter().rev().try_fold(table(live)?, |xml, (by, on)| table_moved(xml, &by.back(), *on));
                let back = back?.to_bytes();
                let was = now(&back).filter(|_| is(&back))?;
                (back, was)
            }
        };
        let (live, after) = (table(live)?.to_bytes(), table_past(made, &with_sheets(then, last))?);
        // Without a column it's filtered by, or the header row, the rows that hides aren't the right ones.
        let filtered = |xml: &XmlDoc| {
            let filter = xml.root.child(ns::X, "autoFilter").filter(|_| xml.root.attr("headerRowCount") != Some("0"));
            filter.map_or(0, |f| f.children_named(ns::X, "filterColumn").count())
        };
        let fits = filtered(&after) == filtered(&table(made)?);
        let (was, after) = (was.to_bytes(), after.to_bytes());
        // Others' new columns get names there that depend on the ones it gives. It's lost rather than rename those too.
        let renames = |a: &[u8], b: &[u8]| Renamed::of(a, b).map(|r| r.columns);
        if renames(&base, made).is_some_and(|made| Some(made) != renames(&was, &after)) {
            return None;
        }
        let after = if was == live { after } else { headers::beside(&was, &live, &after, false)? };
        Some(after).filter(|after| fits && *after != live)
    }
}

/// A table's part once `by` moved rows or columns, where it's on the sheet at `on`.
fn table_moved(mut xml: XmlDoc, by: &Moved, on: usize) -> Option<XmlDoc> {
    match by {
        Moved::Cells(s, sheet) => super::commands::move_table(&mut xml.root, *s, sheet, s.sheet == on)?,
        Moved::Unclear(_) if by.lines_on(Some(on)) => return None,
        _ => {}
    }
    Some(xml)
}

fn table_past(part: &[u8], moves: &[(&Moved, usize)]) -> Option<XmlDoc> {
    moves.iter().try_fold(office_core::xml::parse(part).ok()?, |xml, (by, on)| table_moved(xml, by, *on))
}

fn is_table(part: &[u8]) -> bool {
    office_core::xml::parse(part).is_ok_and(|xml| xml.root.is(ns::X, "table") || crate::pivots::is_pivot(&xml.root))
}

/// Whether making the table in the part `name` what it is in `after` brings back a column that `live`
/// doesn't have, filtered as it was before one of `theirs` filtered it otherwise. Without the column,
/// the table looks the same whichever filter it had.
fn returns_filtered(theirs: &[&CStep], name: &str, live: &[u8], after: &[u8]) -> bool {
    /// Each column's filter, by the column's id and name: a new column can get the id of one that's gone.
    fn columns(part: &[u8]) -> HashMap<(String, String), Option<Element>> {
        let Ok(xml) = office_core::xml::parse(part) else { return HashMap::new() };
        let filters = xml.root.child(ns::X, "autoFilter").into_iter().flat_map(|f| f.children_named(ns::X, "filterColumn"));
        // Which column it's on changes as others go.
        let mut filters: HashMap<usize, Element> =
            filters.filter_map(|f| Some((f.attr("colId")?.parse().ok()?, f.clone().with_attr("", "colId", "")))).collect();
        let list = xml.root.child(ns::X, "tableColumns").into_iter().flat_map(|c| c.children_named(ns::X, "tableColumn"));
        list.enumerate().filter_map(|(i, c)| Some(((c.attr("id")?.to_string(), c.attr("name")?.to_string()), filters.remove(&i)))).collect()
    }
    let changes = theirs.iter().filter_map(|s| match s {
        CStep::Part { name: n, before, after } if n == name => Some((columns(before), columns(after))),
        _ => None,
    });
    let changes: Vec<_> = changes.collect();
    if changes.is_empty() {
        return false;
    }
    let live = columns(live);
    columns(after).keys().filter(|id| !live.contains_key(*id)).any(|id| changes.iter().any(|(was, is)| was.get(id) != is.get(id)))
}

/// Whether inserting rows or columns pushes something off the end of a sheet.
pub(super) fn pushes_off(sheet: &Sheet, s: Shift) -> bool {
    let max = i64::from(if s.rows { crate::MAX_ROWS } else { crate::MAX_COLS });
    let off = |i: u32| s.n > 0 && i >= s.at && i64::from(i) + s.n >= max;
    let used = |c: &SheetCell| crate::cell_has_formula(c) || !c.value.is_empty() || c.style.is_some();
    sheet.rows.iter().any(|r| match s.rows {
        true => off(r.index) && (r.origin.get().is_some() || r.cells.iter().any(used)),
        false => r.cells.iter().any(|c| off(c.col) && used(c)),
    }) || sheet.merges.iter().any(|m| off(if s.rows { m.end.row } else { m.end.col }))
}

/// Where a cell is once something moved, if it's still there.
fn place_past((sheet, at): (usize, Option<CellRef>), by: &Moved) -> (usize, Option<CellRef>) {
    let mut step = CStep::Cells { sheet, cells: at.map(|at| (at, None, None)).into_iter().collect() };
    by.clone().past(&mut step, true);
    let CStep::Cells { sheet, cells } = step else { return (sheet, at) };
    (sheet, cells.first().map(|c| c.0).filter(|_| sheet != usize::MAX))
}

impl SheetsView {
    /// Moves the selection, and the cells being typed in or commented on, past someone else's rows and columns.
    fn move_places(&mut self, by: &Moved) {
        if let Moved::Cells(s, name) = by {
            if self.sheets().get(self.sel.sheet).is_some_and(|sheet| sheet.name == *name) {
                // A cell that's gone leaves it on the row or column now there.
                let to = |(row, col): (u32, u32)| match s.cell_after(CellRef::new(row, col)) {
                    Some(c) => (c.row, c.col),
                    None if s.rows => (s.at, col),
                    None => (row, s.at),
                };
                (self.sel.anchor, self.sel.focus) = (to(self.sel.anchor), to(self.sel.focus));
            }
        }
        self.comment_at = self.comment_at.map(|at| place_past(at, by));
        let Some(e) = &mut self.typing else { return };
        if let Moved::Cells(s, name) = by {
            e.moves.push((*s, name.clone(), s.sheet == e.sheet));
        }
        (e.sheet, e.at) = place_past((e.sheet, e.at), by);
        e.moved = true;
    }

    /// Moves the cell a comment is being written for past this copy's own changes.
    pub(super) fn draft_past(&mut self, steps: &[CStep]) {
        if let Some(mut at) = self.comment_at {
            for by in steps.iter().flat_map(Moved::of) {
                at = place_past(at, &by);
            }
            self.comment_at = Some(at);
        }
    }

    /// The person started typing in a cell. Until [`Self::typing_ended`], it's followed past others'
    /// rows, columns and sheets.
    pub fn typing_started(&mut self, sheet: usize, at: CellRef) {
        self.typing = Some(super::Typing { sheet, at: Some(at), moves: Vec::new(), moved: false });
    }

    pub fn typing_ended(&mut self) {
        self.typing = None;
    }

    /// When the cell being typed in, or what a formula typed in it refers to, has moved since this
    /// was last asked: where it is now (`None` when it was deleted), and `texts` (what's typed, and what
    /// the cell said before) with their references moved.
    pub fn typing_moved<const N: usize>(&mut self, texts: [&str; N]) -> Option<(Option<SheetCellRef>, [String; N])> {
        let e = self.typing.as_mut().filter(|e| e.moved)?;
        e.moved = false;
        let moves = std::mem::take(&mut e.moves);
        let texts = texts.map(|text| match text.strip_prefix('=') {
            Some(f) => {
                let moved =
                    moves.iter().fold(f.to_string(), |f, (s, name, local)| adjust_formula_on(&f, name, *local, s.axis(), s.at, s.n));
                format!("={moved}")
            }
            None => text.to_string(),
        });
        Some((e.at.map(|at| (e.sheet, at)), texts))
    }
}

/// What someone else's change moved, for moving where this copy's history says its steps are.
#[derive(Clone)]
pub(crate) enum Moved {
    /// Rows or columns, on the sheet with this name.
    Cells(Shift, String),
    Inserted(usize),
    Removed(usize),
    Sheet(usize, usize),
    Renamed(String, String),
    /// Something, it isn't known what, on this sheet or on any.
    Unclear(Option<usize>),
    /// Names, rules and links, with cells cut and pasted ([`CStep::Follow`]).
    Followed(Arc<(Vec<NameMove>, Vec<RuleMove>)>),
    /// What a table's columns are called, with the sheet it's on. Only for this copy's history.
    Columns(Option<usize>, Arc<Renamed>),
}

pub(super) fn following(names: Vec<NameMove>, rules: Vec<RuleMove>) -> CStep {
    CStep::Follow { names, rules, whole: Default::default() }
}

/// A sheet's markup or the names, with what `f` changes in them done.
fn followed_in<T>(doc: Document, f: &(Vec<NameMove>, Vec<RuleMove>), out: impl FnOnce(&mut SheetsView) -> T) -> T {
    let mut v = SheetsView::scratch(doc, office_core::model::Kind::Sheets);
    v.follow(&f.0, &f.1, false);
    out(&mut v)
}

/// Each of `moves` with where a sheet is right after it, that's the one at `on` after them all.
fn with_sheets(moves: &[Moved], mut on: usize) -> Vec<(&Moved, usize)> {
    let mut out = Vec::with_capacity(moves.len());
    for by in moves.iter().rev() {
        out.push((by, on));
        on = by.back().sheet(on);
    }
    out.reverse();
    out
}

/// Has what a step in the history writes say what a table's columns are called now, and gives where the table is on the
/// step's other side, as [`Moved::past`] does.
fn columns_past(on: Option<usize>, renamed: &Renamed, step: &mut CStep, done: bool) -> Moved {
    let mut by = Moved::of(step);
    if done {
        by = by.iter().rev().map(Moved::back).collect();
    }
    let range = renamed.range();
    let place = |at: CellRef| by.iter().fold((on.unwrap_or(usize::MAX), Some(at)), place_past);
    let ((sheet, start), (_, end)) = (place(range.start), place(range.end));
    let moved = start.zip(end).map_or(range, |(start, end)| Range { start, end });
    let structural = matches!(step, CStep::Sheet { .. } | CStep::Book { .. });
    let range = renamed.far.filter(|_| structural).unwrap_or(moved);
    let far_on = Some(sheet).filter(|i| *i != usize::MAX);
    // What the entry says is for the step that moves things.
    let far = renamed.clone().at(range).left(structural);
    let follow = |i: usize, near: &mut Sheet, back: &mut Sheet| {
        renamed.follow(i, on, near);
        far.follow(i, far_on, back);
    };
    match step {
        CStep::Cells { sheet, cells } => {
            for (at, old, new) in cells {
                let inside = on == Some(*sheet) && renamed.covers(*at);
                old.iter_mut().chain(new).for_each(|c| renamed.cell(c, inside));
            }
        }
        CStep::Names { before, after } => [before, after].into_iter().for_each(|names| **names = renamed.names(names)),
        // What was in rows it deleted comes back with it.
        CStep::Sheet { sheet, before, after, .. } => {
            let (near, back) = if done { (after, before) } else { (before, after) };
            follow(*sheet, near, back);
        }
        CStep::Book { before, after, .. } => {
            let (near, back) = if done { (after, before) } else { (before, after) };
            near.iter_mut().zip(back).enumerate().for_each(|(i, (near, back))| follow(i, near, back));
        }
        // A table on it can't have changed.
        CStep::InsertSheet { sheet, .. } | CStep::RemoveSheet { sheet, .. } => _ = renamed.follow(usize::MAX, None, Arc::make_mut(sheet)),
        _ => {}
    }
    Moved::Columns(far_on, Arc::new(far))
}

/// What the change being taken has done itself, where others moved something the sender hadn't seen.
#[derive(Default)]
pub(crate) struct Made {
    /// The rows and columns it has put back, and the sheets it has renamed.
    own: Vec<CStep>,
    /// How many of the steps to come go with those. Each says how things were before it, and how they
    /// are after.
    left: usize,
    /// What others moved, as it is after `own`.
    moves: Arc<Vec<Moved>>,
    /// The steps before this one that may have moved something, where they were sent for: this one was made
    /// after them. The last still has some to come that go with it.
    change: Vec<CStep>,
    last: Option<CStep>,
}

/// A step that may have moved rows, columns or sheets, as it was sent and without what was in the sheets.
/// `done` is what came of it.
fn sent_moving(step: &Value, done: &CStep) -> Option<CStep> {
    let mut own = own_moving(&[(true, done)]).pop()?;
    let place = |k: &str| step[k].as_u64().map(|i| i as usize);
    match &mut own {
        CStep::Sheet { sheet, shift, moved, .. } => {
            *sheet = place("sheet")?;
            (*shift, *moved) = (sent_shift(step), sent_lines(step, Some(*sheet), 0));
        }
        CStep::Book { shift, moved, .. } => (*shift, *moved) = (sent_shift(step), sent_lines(step, None, usize::MAX)),
        CStep::InsertSheet { index, .. } | CStep::RemoveSheet { index, .. } => *index = place("index")?,
        CStep::MoveSheet { from, to } => (*from, *to) = (place("from")?, place("to")?),
        CStep::RenameSheet { sheet, .. } => *sheet = place("sheet")?,
        _ => {}
    }
    Some(own)
}

/// The sender's own steps in `since` that what others moved has to go past, without what was in the sheets.
fn own_moving(since: &[(bool, &CStep)]) -> Vec<CStep> {
    let named = |s: &Sheet| Sheet { name: s.name.clone(), ..Default::default() };
    let own = since.iter().filter(|(own, s)| *own && (moves_places(s) || matches!(s, CStep::RenameSheet { .. })));
    own.map(|(_, s)| match s {
        CStep::Sheet { sheet, before, shift, moved, .. } => {
            CStep::Sheet { sheet: *sheet, before: Box::new(named(before)), after: Box::default(), shift: *shift, moved: moved.clone() }
        }
        CStep::Book { before, shift, moved, stale, .. } => {
            let before = before.iter().map(named).collect();
            CStep::Book { before, after: Vec::new(), shift: *shift, moved: moved.clone(), stale: *stale }
        }
        s => (*s).clone(),
    })
    .collect()
}

/// The rows a table has in `before`, its part, and not in `after`. `None` when that doesn't have it end higher.
fn rows_less(before: &[u8], after: &[u8]) -> Option<std::ops::RangeInclusive<u32>> {
    let end = |part: &[u8]| Some(crate::tables::range(&office_core::xml::parse(part).ok()?.root)?.end.row);
    let (from, to) = (end(after)? + 1, end(before)?);
    (from <= to).then_some(from..=to)
}

/// `steps` without those that undo a table's growing.
fn without_shrinking<'a>(steps: &[&'a CStep]) -> Vec<&'a CStep> {
    let mut goes = vec![false; steps.len()];
    for at in (0..steps.len()).filter(|at| matches!(steps[*at], CStep::Grow(growth) if growth.undone)) {
        // As [`growth_steps`], the other way around.
        let mut i = at;
        goes[at] = true;
        let mut with = |is: fn(&CStep) -> bool| {
            if i > 0 && is(steps[i - 1]) {
                i -= 1;
                goes[i] = true;
            }
        };
        with(|s| matches!(s, CStep::Part { .. }));
        with(|s| matches!(s, CStep::Rows { .. }));
        with(|s| matches!(s, CStep::Cells { .. }));
        with(|s| matches!(s, CStep::Follow { .. }));
    }
    steps.iter().zip(goes).filter(|(_, goes)| !goes).map(|(s, _)| *s).collect()
}

/// Whether the `k`th step of `since` is the cells that came as someone else had a table grow.
fn came_with_table(since: &[(bool, &CStep)], k: usize) -> bool {
    let (own, CStep::Cells { .. }) = since[k] else { return false };
    let before = since[..k].iter().rev().find(|(_, s)| !matches!(s, CStep::Part { .. } | CStep::Rows { .. }));
    !own && before.is_some_and(|(own, s)| !own && matches!(s, CStep::Grow(growth) if !growth.undone))
}

/// Whether the `k`th step of `since` is the cells that went as someone undid adding a row to a protected sheet's table.
fn went_with_row(since: &[(bool, &CStep)], k: usize) -> bool {
    let next = since[k + 1..].iter().find(|(_, s)| !matches!(s, CStep::Part { .. } | CStep::Rows { .. }));
    matches!(next, Some((_, CStep::Grow(growth))) if growth.undone && !growth.locks.is_empty())
}

/// How many steps of `steps` from `at` have a table grow: none when that isn't what's there.
fn growth_steps(steps: &[CStep], at: usize) -> usize {
    let Some(CStep::Grow(growth)) = steps.get(at).filter(|s| !matches!(s, CStep::Grow(growth) if growth.undone)) else { return 0 };
    // (Redone, it's without those that did nothing.)
    let mut n = 1;
    let mut with = |is: fn(&CStep) -> bool| n += usize::from(steps.get(at + n).is_some_and(is));
    with(|s| matches!(s, CStep::Part { .. }));
    with(|s| matches!(s, CStep::Rows { .. }));
    with(|s| matches!(s, CStep::Cells { .. }));
    if growth.rows > 0 {
        with(|s| matches!(s, CStep::Follow { .. }));
    }
    n
}

/// What others in `since` wrote in cells, names and parts, where it is now: past what they moved after it, and what the
/// sender had moved without knowing of it.
fn written_now(since: &[(bool, &CStep)]) -> Vec<CStep> {
    let mut own = own_moving(since);
    let mut out: Vec<CStep> = Vec::new();
    for (_, step) in since.iter().filter(|(own, _)| !own) {
        let past: Vec<Moved> = own.iter().flat_map(Moved::of).collect();
        for by in Moved::of(step).into_iter().filter_map(|by| past_own(by, &mut own)) {
            out.iter_mut().for_each(|s| drop(by.clone().past(s, true)));
        }
        if matches!(step, CStep::Cells { .. } | CStep::Names { .. } | CStep::Part { .. }) {
            out.push(past_all(&past, (*step).clone()));
        }
    }
    out
}

/// What others moved, as it is after `own`, steps made without it, which go past it in turn.
fn past_own(by: Moved, own: &mut [CStep]) -> Option<Moved> {
    own.iter_mut().try_fold(by, |by, own| by.past(own, false))
}

/// Moves `on`, where a sheet is, past each of `moves`. Whether any put rows or columns in it or took some out.
fn with_place(moves: &[Moved], on: &mut usize) -> bool {
    let mut lines = false;
    for by in moves {
        lines |= by.lines_on(Some(*on));
        *on = by.sheet(*on);
    }
    lines
}

/// A step for something in a sheet, past `moves`. `None` when they took out some of what it's about.
fn taken_past(moves: &[Moved], step: &CStep) -> Option<CStep> {
    let now = past_all(moves, step.clone());
    let back: Vec<Moved> = moves.iter().rev().map(Moved::back).collect();
    let same = match (past_all(&back, now.clone()), step) {
        (CStep::Cells { cells: a, .. }, CStep::Cells { cells: b, .. }) => {
            let same = |a: &CellChange, b: &CellChange| {
                a.0 == b.0 && super::agents::same_cell(a.1.as_ref(), b.1.as_ref()) && super::agents::same_cell(a.2.as_ref(), b.2.as_ref())
            };
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
        }
        // What its markup says about where it is doesn't come back.
        (CStep::Rows { rows: a, .. }, CStep::Rows { rows: b, .. }) => a.len() == b.len(),
        // It holds the sheet as it was.
        (CStep::Sheet { .. }, _) => false,
        (a, b) => same_before(&a, b) && same_before(&a.inverse(), &b.inverse()),
    };
    same.then_some(now)
}

/// Takes a step past each of `moves`, to where it is after them.
fn past_all(moves: &[Moved], mut step: CStep) -> CStep {
    for by in moves {
        by.clone().past(&mut step, true);
    }
    step
}

/// [`past_all`], for a step that may go with rows or columns its change puts back (`Made`): what it was
/// is from before that and goes past `moves`, and what it became goes past them as they are `after` it.
/// The same goes for a sheet's new name.
fn past_each(moves: &[Moved], after: Option<&[Moved]>, step: CStep) -> CStep {
    match after {
        Some(after) => from_to(past_all(moves, step.clone()), past_all(after, step)),
        None => past_all(moves, step),
    }
}

/// Whether saving decides what an element of a sheet says: the cells it has, the parts with its drawings, and
/// the usual margins when it had none.
fn by_saving(e: &Element) -> bool {
    match e.local.as_str() {
        "dimension" | "drawing" | "legacyDrawing" => true,
        "pageMargins" => super::page_setup::usual_margins(e),
        _ => false,
    }
}

/// A sheet's new markup with what its last save decided, which is in `live`.
fn keep_saved(live: &Origin, new: Origin) -> Origin {
    let Some(old) = live.get().filter(|old| old.elements().any(by_saving)) else { return new };
    let mut out = new.get().cloned().unwrap_or_else(super::rules::new_worksheet);
    let root = out.clone();
    for e in old.elements().filter(|e| by_saving(e)) {
        let there = root.elements().find(|c| c.local == e.local);
        if there.is_none_or(by_saving) {
            out.place(e.clone(), crate::rules::WORKSHEET);
        }
    }
    Origin::new(out)
}

/// A change to a sheet's markup made to `live`, where others have changed other columns, or another part of it.
/// `None` when it's something else, or they changed the same.
fn markup_beside(step: &CStep, live: &CStep) -> Option<CStep> {
    let CStep::SheetMeta { sheet, before_origin, after_origin, before_size, after_size } = step else { return None };
    let CStep::SheetMeta { before_origin: now, before_size: size, .. } = live else { return None };
    let mut kept = 0;
    let merged = super::agents::merge_markup(before_origin, now, after_origin, &mut kept);
    (kept == 0 && size == before_size).then(|| CStep::SheetMeta {
        sheet: *sheet,
        before_origin: now.clone(),
        after_origin: merged,
        before_size: *before_size,
        after_size: *after_size,
    })
}

/// `step`, which is `made` past `moves`, where deleted rows or columns brought back more than it knew of,
/// such as merged cells of their own: that stays. `None` when something else differs in `live`.
fn with_returned(made: &CStep, mut step: CStep, live: &CStep, moves: &[Moved]) -> Option<CStep> {
    let before = |mut step: CStep| {
        moves.iter().rev().for_each(|by| drop(by.back().past(&mut step, true)));
        step
    };
    if !same_before(&before(live.clone()), made) || same_before(&step, &step.inverse()) {
        return None;
    }
    match (&mut step, made, live) {
        (
            CStep::Merges { sheet, before: was, after },
            CStep::Merges { sheet: from, before: base, after: now },
            CStep::Merges { before: live, .. },
        ) => {
            let one = |sheet: usize, m: Range| CStep::Merges { sheet, before: Vec::new(), after: vec![m] };
            let range = |step: CStep| if let CStep::Merges { after, .. } = step { after.first().copied() } else { None };
            let left = |m: Range| range(before(one(*sheet, m)));
            *after = super::agents::merges_back(base, now, live, left, |m| range(past_all(moves, one(*from, m))))?;
            was.clone_from(live);
        }
        (
            CStep::SheetMeta { before_origin, after_origin, before_size, .. },
            _,
            CStep::SheetMeta { before_origin: live, before_size: size, .. },
        ) if before_size == size => {
            let mut kept = 0;
            *after_origin = super::agents::merge_markup(before_origin, live, after_origin, &mut kept);
            if kept > 0 {
                return None;
            }
            before_origin.clone_from(live);
        }
        _ => return None,
    }
    Some(step)
}

/// The merged cells of a sheet that has `live` ones, once `was` are made `now` where nobody has changed those.
fn merges_beside(was: &[Range], now: &[Range], live: &[Range]) -> Option<Vec<Range>> {
    super::agents::merges_back(was, now, live, Some, Some).filter(|_| now.iter().all(|m| m.start != m.end))
}

/// Leaves of `step` what says something else than it did before, moved past `back`, rows or columns put back
/// just before it: a name or formula that refers to one of those again.
fn brought(step: &mut CStep, back: &[Moved]) {
    let was = past_all(back, step.clone());
    match (step, was) {
        (CStep::Names { after, .. }, CStep::Names { before, .. }) => after.0.retain(|n| !before.0.contains(n)),
        (CStep::Cells { cells, .. }, CStep::Cells { cells: was, .. }) if cells.len() == was.len() => {
            let mut was = was.iter();
            cells.retain(|(_, _, new)| {
                let old = was.next().and_then(|c| c.1.as_ref());
                // One of a group of formulas saved together has no text of its own to compare.
                let group = |c: &SheetCell| c.formula.is_none() && crate::cell_has_formula(c);
                let whole = old.is_some_and(|c| c.formula.as_deref().is_none_or(|f| broken_in(f) == 0));
                !(super::agents::same_cell(old, new.as_ref()) || whole && old.into_iter().chain(new.as_ref()).any(group))
            });
        }
        _ => {}
    }
}

fn broken_in(text: &str) -> usize {
    text.matches("#REF!").count()
}

/// Whether a formula that a change to cells wrote loses something it refers to, between the change
/// as it was `made` and the same cells where they are `now`.
fn breaks(made: &[CellChange], now: &[CellChange]) -> bool {
    fn formula(c: &Option<SheetCell>) -> Option<&str> {
        c.as_ref()?.formula.as_deref().map(|f| f.as_str())
    }
    let broken = |c: &CellChange| formula(&c.2).map_or(0, broken_in);
    made.iter().zip(now).any(|(made, now)| formula(&made.1) != formula(&made.2) && broken(now) > broken(made))
}

/// Whether a change to a cell only took out what was in it.
fn emptied((_, old, new): &CellChange) -> bool {
    let content = |c: &SheetCell| crate::cell_has_formula(c) || !c.value.is_empty();
    let style = |c: &Option<SheetCell>| c.as_ref().and_then(|c| c.style);
    old.as_ref().is_some_and(content) && !new.as_ref().is_some_and(content) && (new.is_none() || style(old) == style(new))
}

/// Takes `lines`, a step's own, and someone else's past each other: theirs as it is on the step's
/// other side, if there's anything left of it there. `None` when it can't be told.
fn lines_past(mut by: Shift, lines: &mut [Shift], done: bool) -> Option<Shift> {
    let mut order: Vec<&mut Shift> = lines.iter_mut().filter(|s| s.sheet == by.sheet).collect();
    if done {
        order.reverse();
    }
    for own in order {
        let with = own.with;
        (by, *own) = if done { own.past(by)? } else { own.over(by)? };
        own.with = with;
        if by.n == 0 {
            break;
        }
    }
    Some(by)
}

/// A sheet, as it is once rows or columns are inserted in or deleted from the one called `name`:
/// itself (`local`) or another.
pub(super) fn moved_sheet(sheet: Sheet, s: Shift, name: &str, local: bool) -> Sheet {
    let own = Sheet { name: name.to_string(), ..Default::default() };
    let kept = sheet.name.clone();
    // Its name only has to tell it from the other.
    let sheets = if local { vec![Sheet { name: name.to_string(), ..sheet }] } else { vec![own, sheet] };
    Sheet { name: kept, ..moved_sheets(sheets, Shift { sheet: 0, ..s }, !local).pop().unwrap_or_default() }
}

/// A workbook's sheets, likewise: the one it's in alone, or all of them (`book`).
fn moved_sheets(sheets: Vec<Sheet>, s: Shift, book: bool) -> Vec<Sheet> {
    let mut doc = Document::new(office_core::model::Kind::Sheets);
    doc.body = office_core::model::Body::Workbook { sheets };
    let mut v = SheetsView::scratch(doc, office_core::model::Kind::Sheets);
    v.fold_arrays(s.sheet);
    v.shift_cells(s.sheet, s.rows, s.at, s.n);
    if book {
        v.shift_other_sheets(s);
    }
    std::mem::take(v.sheets_mut())
}

/// Whether a sheet that's just as a step in the history left it can go back whole to `to`. Not when someone
/// put in as many rows as they deleted of those the step takes out, which looks the same.
fn goes_whole(live: &[Sheet], to: &[Sheet], s: Shift, book: bool) -> bool {
    if s.n > 0 {
        return true;
    }
    // There and back changes what goes on to a sheet's last row, so `to` goes there too.
    let there = moved_sheets(moved_sheets(to.to_vec(), Shift { n: -s.n, ..s }, book), s, book);
    moved_sheets(live.to_vec(), s, book).iter().zip(&there).all(|(a, b)| super::agents::same_sheet(a, b))
}

/// Whether inserting or deleting those rows or columns is all it takes to make `after` of `before`. The
/// steps that go with it come after it, or else they've been made and it can't be made anew.
fn only_moves(before: &[Sheet], after: &[Sheet], s: Shift, book: bool) -> bool {
    s.with >= 0 && before.len() == after.len() && same_all(&moved_sheets(before.to_vec(), s, book), after)
}

/// [`only_moves`] for several rows or columns of one sheet, one after another.
pub(super) fn only_moves_all(before: &[Sheet], after: &[Sheet], lines: &[Shift]) -> bool {
    if lines.is_empty() {
        return false;
    }
    let one = |s: &Shift| s.with >= 0 && s.n != 0 && (s.sheet, s.rows) == (lines[0].sheet, lines[0].rows);
    before.len() == after.len()
        && lines.iter().all(one)
        && same_all(&lines.iter().fold(before.to_vec(), |sheets, s| moved_sheets(sheets, *s, true)), after)
}

/// Whether sheets hold the same in the same cells, empty ones too.
fn same_all(a: &[Sheet], b: &[Sheet]) -> bool {
    a.iter().zip(b).all(|(a, b)| {
        // Empty rows and cells too, as they're in what's checked before the next change.
        let places =
            |s: &Sheet| s.rows.iter().map(|r| (r.index, r.cells.iter().map(|c| c.col).collect())).collect::<Vec<(u32, Vec<u32>)>>();
        super::agents::same_sheet(a, b) && places(a) == places(b)
    })
}

/// Someone's rows or columns that moved nothing in the sheet called `name` as a step in the history has
/// it, `near`, can still move what the step would put back in it, `far`: that goes along, as the names about
/// it do. `here` is them on the step's near side, and `there` on its far side. Whether it did. When anything
/// was moved, the step's sheet isn't what's there any more, and that's seen then.
fn returning_past(near: &mut Sheet, far: &mut Sheet, here: Shift, there: Shift, name: &str) -> bool {
    let at = |r: &SheetRow, c: &SheetCell| if here.rows { r.index } else { c.col };
    // From the last, where they'd be.
    if near.rows.iter().rev().any(|r| r.cells.iter().any(|c| at(r, c) >= here.at)) {
        return false;
    }
    let tables = |s: &Sheet| s.origin.get().and_then(|o| o.child(ns::X, "tableParts")).map(Element::to_xml_string);
    if pushes_off(far, there) || tables(far).is_some_and(|t| tables(near) != Some(t)) {
        // It can't go back: no sheet is without a name.
        near.name.clear();
        return false;
    }
    *far = moved_sheet(std::mem::take(far), there, name, true);
    true
}

type Names = (Vec<crate::DefinedName>, Origin);

/// The names, likewise.
fn moved_names((names, origin): Names, s: Shift, name: &str) -> Names {
    let mut doc = Document::new(office_core::model::Kind::Sheets);
    doc.origin = origin;
    crate::excel_mut(&mut doc).names = names;
    let mut v = SheetsView::scratch(doc, office_core::model::Kind::Sheets);
    v.shift_names(name, s.axis(), s.at, s.n);
    (crate::names(&v.doc).to_vec(), v.doc.origin.clone())
}

fn sent_names(n: &Names) -> SentNames {
    SentNames { names: n.0.iter().map(sent_name).collect(), origin: n.1.clone() }
}

/// What's in `sheet` where `place` says, as a step of that kind that changes nothing.
fn seen(place: &CStep, sheet: &Sheet) -> CStep {
    let mut out = place.clone();
    match &mut out {
        CStep::Cells { cells, .. } => {
            for (at, before, after) in cells {
                *before = sheet.cell(*at).cloned();
                after.clone_from(before);
            }
        }
        CStep::SheetMeta { before_origin, after_origin, before_size, after_size, .. } => {
            (*before_origin, *after_origin) = (sheet.origin.clone(), sheet.origin.clone());
            (*before_size, *after_size) = (sheet.size, sheet.size);
        }
        CStep::Rows { rows, .. } => {
            for (row, before, after) in rows {
                *before = row_markup(sheet, *row);
                after.clone_from(before);
            }
        }
        CStep::Merges { before, after, .. } => (*before, *after) = (sheet.merges.clone(), sheet.merges.clone()),
        CStep::Charts { before, after, .. } => (*before, *after) = (sheet.charts.clone(), sheet.charts.clone()),
        _ => {}
    }
    out
}

/// A step where `place` is, that changes nothing of what was there before `from`.
fn with_values(place: &CStep, from: &CStep) -> CStep {
    let mut out = place.clone();
    match (&mut out, from) {
        (CStep::Cells { cells, .. }, CStep::Cells { cells: from, .. }) => {
            for (at, before, after) in cells {
                *before = from.iter().find(|c| c.0 == *at).and_then(|c| c.1.clone());
                after.clone_from(before);
            }
        }
        (
            CStep::SheetMeta { before_origin, after_origin, before_size, after_size, .. },
            CStep::SheetMeta { before_origin: origin, before_size: size, .. },
        ) => {
            (*before_origin, *after_origin) = (origin.clone(), origin.clone());
            (*before_size, *after_size) = (*size, *size);
        }
        (CStep::Rows { rows, .. }, CStep::Rows { rows: from, .. }) => {
            for (row, before, after) in rows {
                *before = from.binary_search_by_key(row, |r| r.0).ok().and_then(|i| from[i].1.clone());
                after.clone_from(before);
            }
        }
        (CStep::Merges { before, after, .. }, CStep::Merges { before: from, .. }) => (*before, *after) = (from.clone(), from.clone()),
        (CStep::Charts { before, after, .. }, CStep::Charts { before: from, .. }) => (*before, *after) = (from.clone(), from.clone()),
        (CStep::Names { before, after }, CStep::Names { before: from, .. }) => (*before, *after) = (from.clone(), from.clone()),
        _ => {}
    }
    out
}

/// A step from what one was before to what another is after.
fn from_to(mut was: CStep, is: CStep) -> CStep {
    match (&mut was, is) {
        (CStep::Cells { cells, .. }, CStep::Cells { cells: is, .. }) if cells.len() == is.len() => {
            cells.iter_mut().zip(is).for_each(|(c, is)| c.2 = is.2);
        }
        (CStep::Rows { rows, .. }, CStep::Rows { rows: is, .. }) if rows.len() == is.len() => {
            rows.iter_mut().zip(is).for_each(|(r, is)| r.2 = is.2);
        }
        (CStep::Names { after, .. }, CStep::Names { after: is, .. }) => *after = is,
        (CStep::Charts { after, .. }, CStep::Charts { after: is, .. }) => *after = is,
        (CStep::SheetMeta { after_origin, after_size, .. }, CStep::SheetMeta { after_origin: is, after_size: size, .. }) => {
            (*after_origin, *after_size) = (is, size);
        }
        (_, is) => return is,
    }
    was
}

/// Where a deletion of this copy's is in its undo history.
#[derive(Clone, Copy)]
enum Deletion {
    /// Which entry, where in it, and how many steps go with it, it included.
    In { entry: usize, at: usize, n: usize },
    /// It was undone, or it's what undid one.
    Undone,
    /// It isn't there, or it isn't one.
    No,
}

/// Whether `back` puts back just what `step` deleted.
fn puts_back(back: &CStep, step: &CStep) -> bool {
    let lines = |l: &[Shift], m: &[Shift]| {
        l.len() == m.len() && l.iter().zip(m.iter().rev()).all(|(a, b)| (a.sheet, a.rows, a.at, a.n) == (b.sheet, b.rows, b.at, -b.n))
    };
    match (back, step) {
        (CStep::InsertSheet { index: a, sheet: s }, CStep::RemoveSheet { index: b, sheet: t }) => a == b && same_sheet(s, t),
        (
            CStep::Sheet { moved: Some(l), .. } | CStep::Book { moved: Some(l), .. },
            CStep::Sheet { moved: Some(m), .. } | CStep::Book { moved: Some(m), .. },
        ) => lines(l, m),
        _ => false,
    }
}

/// [`Moved::past_entry`], where a table isn't followed: undoing what was done to one of `tables` would put it
/// back where it was. Without a name it stays.
fn past_tables(steps: &mut [CStep], by: Moved, done: bool, tables: &[String]) -> Option<Moved> {
    for step in steps.iter_mut() {
        if let CStep::Part { name, before, after } = step {
            if tables.contains(name) || by.refers(before) || by.refers(after) {
                name.clear();
            }
        }
    }
    by.past_entry(steps, done)
}

/// Whether a step may move rows, columns or sheets.
fn moves_places(step: &CStep) -> bool {
    use CStep::{Book, InsertSheet, MoveSheet, RemoveSheet, Sheet};
    matches!(step, Sheet { .. } | Book { .. } | InsertSheet { .. } | RemoveSheet { .. } | MoveSheet { .. })
}

/// Whether none of the rows or columns a step in the history put in are left: the change was lost, or
/// others deleted them.
fn moves_none(step: &CStep) -> bool {
    let (CStep::Sheet { moved: Some(lines), .. } | CStep::Book { moved: Some(lines), .. }) = step else { return false };
    !lines.is_empty() && lines.iter().all(|s| s.n == 0)
}

/// Whether a step changes what `made` does.
fn same_place(step: &CStep, made: &CStep) -> bool {
    let rows = |a: &[super::RowChange], b: &[super::RowChange]| b.iter().all(|b| a.binary_search_by_key(&b.0, |a| a.0).is_ok());
    std::mem::discriminant(step) == std::mem::discriminant(made)
        && step_sheet(step) == step_sheet(made)
        && !matches!((step, made), (CStep::Rows { rows: a, .. }, CStep::Rows { rows: b, .. }) if !rows(a, b))
}

/// A row's markup. `None`: no row.
fn row_markup(s: &Sheet, row: u32) -> Option<Origin> {
    s.rows.binary_search_by_key(&row, |r| r.index).ok().map(|i| s.rows[i].origin.clone())
}

/// Where a row of `sheet` is past `moves`: `Some(None)` when it's gone. `None` when that can't be told, as
/// rows that go in after it went may be it, back.
fn row_now(moves: &[Moved], mut sheet: usize, row: u32) -> Option<Option<u32>> {
    let mut now = Some(row);
    for by in moves {
        if let Moved::Cells(s, _) = by {
            if s.rows && s.sheet == sheet {
                match now {
                    Some(row) => now = s.cell_after(CellRef::new(row, 0)).map(|c| c.row),
                    None if s.n > 0 => return None,
                    None => {}
                }
            }
        }
        sheet = by.sheet(sheet);
    }
    Some(now)
}

/// Whether a change to a row's markup only hides or shows it, or changes its groups.
fn only_folds(was: &Option<Origin>, is: &Option<Origin>) -> bool {
    let own = ["hidden", "outlineLevel", "collapsed", "r", "spans"];
    let rest = |o: &Option<Origin>| {
        let el = o.as_ref().and_then(Origin::get);
        let attrs = el.into_iter().flat_map(|e| &e.attrs).filter(|a| !own.contains(&&*a.local) && !a.is_ns_decl());
        let attrs: Vec<_> = attrs.map(|a| (a.local.clone(), a.value.clone())).collect();
        (attrs, el.map_or(0, |e| e.children.len()))
    };
    rest(was) == rest(is)
}

/// The change from `was` to `is` in a row's markup, made to `live`: what someone else changed beside it stays.
/// The outer `None` when they changed the same.
fn row_beside(was: &Option<Origin>, live: &Option<Origin>, is: &Option<Origin>) -> Option<Option<Origin>> {
    let el = |o: &Option<Origin>| o.as_ref().and_then(Origin::get).cloned().unwrap_or_else(|| Element::new(ns::X, "row"));
    if was.as_ref().map(Origin::id) == live.as_ref().map(Origin::id) {
        return Some(is.clone());
    }
    let (was, mut out, is) = (el(was), el(live), el(is));
    let same = |a: &office_core::xml::Attr, b: &office_core::xml::Attr| a.local == b.local && a.ns == b.ns;
    let value = |e: &Element, a: &office_core::xml::Attr| e.attrs.iter().find(|b| same(a, b)).map(|b| b.value.clone());
    for a in was.attrs.iter().chain(is.attrs.iter().filter(|a| value(&was, a).is_none())) {
        // Where it is isn't something anyone changed.
        let place = a.is_ns_decl() || a.ns.is_none() && matches!(&*a.local, "r" | "spans");
        let (old, new, now) = (value(&was, a), value(&is, a), value(&out, a));
        if place || old == new || now == new {
            continue;
        }
        if now != old {
            return None;
        }
        match (new, out.attrs.iter().position(|b| same(a, b))) {
            (Some(new), Some(i)) => out.attrs[i].value = new,
            (Some(new), None) => out.attrs.push(office_core::xml::Attr { value: new, ..a.clone() }),
            (None, Some(i)) => _ = out.attrs.remove(i),
            (None, None) => {}
        }
    }
    if was.children != is.children && out.children != is.children {
        if out.children != was.children {
            return None;
        }
        out.children = is.children;
    }
    Some((!super::hide::says_nothing(&out)).then(|| Origin::new(out)))
}

/// Whether two steps of one kind start from the same.
fn same_before(a: &CStep, b: &CStep) -> bool {
    use super::agents::{same_charts, same_origin};
    match (a, b) {
        (CStep::SheetMeta { before_origin: a, before_size: i, .. }, CStep::SheetMeta { before_origin: b, before_size: k, .. }) => {
            i == k && same_origin(a, b)
        }
        (CStep::Rows { rows: a, .. }, CStep::Rows { rows: b, .. }) => {
            let none = Origin::default();
            let same =
                |a: &Option<Origin>, b: &Option<Origin>| super::agents::same_row(a.as_ref().unwrap_or(&none), b.as_ref().unwrap_or(&none));
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.0 == b.0 && same(&a.1, &b.1))
        }
        (CStep::Merges { before: a, .. }, CStep::Merges { before: b, .. }) => a == b,
        (CStep::Charts { before: a, .. }, CStep::Charts { before: b, .. }) => same_charts(a, b),
        (CStep::Shapes { shapes: a, .. }, CStep::Shapes { shapes: b, .. }) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.starts_as(b))
        }
        (CStep::Names { before: a, .. }, CStep::Names { before: b, .. }) => a.0 == b.0 && same_origin(&a.1, &b.1),
        _ => false,
    }
}

impl Moved {
    fn of(step: &CStep) -> Vec<Moved> {
        match step {
            CStep::Sheet { sheet, before, moved, .. } => match moved {
                Some(lines) => lines.iter().map(|s| Moved::Cells(*s, before.name.clone())).collect(),
                None => vec![Moved::Unclear(Some(*sheet))],
            },
            CStep::Book { before, moved, .. } => match moved {
                Some(lines) => lines.iter().filter_map(|s| Some(Moved::Cells(*s, before.get(s.sheet)?.name.clone()))).collect(),
                None => vec![Moved::Unclear(None)],
            },
            CStep::InsertSheet { index, .. } => vec![Moved::Inserted(*index)],
            CStep::RemoveSheet { index, .. } => vec![Moved::Removed(*index)],
            CStep::MoveSheet { from, to } => vec![Moved::Sheet(*from, *to)],
            CStep::RenameSheet { before, after, .. } => vec![Moved::Renamed(before.clone(), after.clone())],
            CStep::Follow { names, rules, .. } => vec![Moved::Followed(Arc::new((names.clone(), rules.clone())))],
            _ => Vec::new(),
        }
    }

    /// A sheet put in at `i`, or taken out.
    pub(super) fn sheet_put(i: usize, there: bool) -> Moved {
        if there {
            Moved::Inserted(i)
        } else {
            Moved::Removed(i)
        }
    }

    /// Where the sheet at `i` is after it; past every sheet when it's gone.
    pub(super) fn sheet(&self, i: usize) -> usize {
        match *self {
            Moved::Inserted(at) if i >= at => i.saturating_add(1),
            Moved::Removed(at) if i == at => usize::MAX,
            Moved::Removed(at) if i > at && i != usize::MAX => i - 1,
            Moved::Sheet(from, to) if i != usize::MAX => crate::calc::remap_moved_sheet(i, from, to),
            Moved::Unclear(at) if at.is_none_or(|at| i == at) => usize::MAX,
            _ => i,
        }
    }

    /// What takes it back.
    fn back(&self) -> Moved {
        match self.clone() {
            Moved::Cells(s, name) => Moved::Cells(Shift { n: -s.n, ..s }, name),
            Moved::Inserted(i) => Moved::Removed(i),
            Moved::Removed(i) => Moved::Inserted(i),
            Moved::Sheet(from, to) => Moved::Sheet(to, from),
            Moved::Renamed(from, to) => Moved::Renamed(to, from),
            Moved::Unclear(i) => Moved::Unclear(i),
            Moved::Columns(on, r) => Moved::Columns(on, Arc::new((*r).clone().back())),
            Moved::Followed(f) => {
                let CStep::Follow { names, rules, .. } = following(f.0.clone(), f.1.clone()).inverse() else {
                    return Moved::Followed(f);
                };
                Moved::Followed(Arc::new((names, rules)))
            }
        }
    }

    /// Whether a part refers to what it moves.
    fn refers(&self, part: &[u8]) -> bool {
        matches!(self, Moved::Cells(_, name) if super::commands::part_bytes_reference_sheet(part, name))
    }

    /// Whether it moves something on that sheet.
    fn lines_on(&self, sheet: Option<usize>) -> bool {
        match (self, sheet) {
            (Moved::Cells(s, _), Some(i)) => s.sheet == i,
            (Moved::Unclear(at), Some(i)) => at.is_none_or(|at| at == i),
            _ => false,
        }
    }

    /// [`Self::past`] for an entry's steps, one after another. What goes with rows or columns that one of
    /// them inserted or deleted says where things are before that and after it, so what it was and what
    /// it became are each moved as it is there.
    fn past_entry(self, steps: &mut [CStep], done: bool) -> Option<Moved> {
        let mains: Vec<(usize, Option<i64>)> = steps
            .iter()
            .enumerate()
            .filter_map(|(i, s)| match s {
                CStep::Sheet { shift, moved, .. } | CStep::Book { shift, moved, .. } if moved.as_ref().is_none_or(|l| !l.is_empty()) => {
                    // Deleted rows put back don't say what goes with them: all the entry's others.
                    Some((i, shift.map(|s| i64::from(s.with))))
                }
                CStep::RenameSheet { with, .. } => Some((i, Some(i64::from(*with)))),
                _ => None,
            })
            .collect();
        let goes = |k: usize| {
            let with = |&(i, with): &(usize, Option<i64>)| match with {
                Some(with) => (k as i64 - i as i64).signum() == with.signum() && k.abs_diff(i) as u64 <= with.unsigned_abs(),
                None => !matches!(steps[k], CStep::Part { .. }),
            };
            // New columns' header cells are there only after those.
            let heads = |i: usize| match (&steps[i], &steps[k]) {
                (CStep::Sheet { moved: Some(lines), .. } | CStep::Book { moved: Some(lines), .. }, CStep::Cells { sheet, .. }) => {
                    k > i && lines.iter().all(|s| !s.rows && s.n > 0 && s.sheet == *sheet)
                }
                _ => false,
            };
            mains.iter().all(|(i, _)| *i != k) && mains.iter().any(|main| with(main) && !heads(main.0))
        };
        let goes: Vec<bool> = (0..steps.len()).map(goes).collect();
        let order: Vec<usize> = if done { (0..steps.len()).rev().collect() } else { (0..steps.len()).collect() };
        // It, on the side of the entry that it came from, and on the other.
        let (here, mut by) = (self.clone(), Some(self));
        for &k in order.iter().filter(|k| !goes[**k]) {
            by = by.and_then(|by| by.past(&mut steps[k], done));
        }
        for k in order.into_iter().filter(|k| goes[*k]) {
            let (was, is) = if done { (by.as_ref(), Some(&here)) } else { (Some(&here), by.as_ref()) };
            let side = |by: Option<&Moved>, step: &CStep| {
                let mut step = step.clone();
                if let Some(by) = by {
                    by.clone().past(&mut step, done);
                }
                step
            };
            steps[k] = from_to(side(was, &steps[k]), side(is, &steps[k]));
        }
        by
    }

    /// Moves a step in the history past it, and gives it as it is on the step's other side: before
    /// one that's `done`, after one that isn't. `None` when there's nothing of it there.
    fn past(mut self, step: &mut CStep, done: bool) -> Option<Moved> {
        if let Moved::Followed(f) = &self {
            return Some(Moved::Followed(f.clone().followed_past(step, done)));
        }
        if let Moved::Columns(on, r) = &self {
            return Some(columns_past(*on, r, step, done));
        }
        match step {
            CStep::Cells { sheet, cells } => {
                if let Moved::Cells(s, name) = &self {
                    let local = *sheet == s.sheet;
                    let move_formula = |c: &mut Option<SheetCell>| {
                        if let Some(f) = c.as_mut().and_then(|c| c.formula.as_mut()) {
                            **f = adjust_formula_on(f, name, local, s.axis(), s.at, s.n);
                        }
                    };
                    cells.retain_mut(|(at, old, new)| {
                        move_formula(old);
                        move_formula(new);
                        let to = if local { s.cell_after(*at) } else { Some(*at) };
                        if let Some(to) = to {
                            // An array's markup has its text, and the cells it fills.
                            for c in old.iter_mut().chain(new.iter_mut()).filter(|c| crate::spill::is_array(c)) {
                                c.origin = crate::spill::moved(c, to);
                            }
                            *at = to;
                            old.iter_mut().chain(new).for_each(|c| c.col = to.col);
                        }
                        to.is_some()
                    });
                }
                if let Moved::Renamed(from, to) = &self {
                    for c in cells.iter_mut().flat_map(|(_, old, new)| old.iter_mut().chain(new)) {
                        super::commands::rewrite_cell_sheet_rename(c, from, to);
                    }
                }
                *sheet = self.sheet(*sheet);
            }
            CStep::Rows { sheet, rows } => {
                if let Moved::Cells(s, _) = &self {
                    if s.sheet == *sheet {
                        rows.retain_mut(|(row, before, after)| {
                            let to = if s.rows { s.cell_after(CellRef::new(*row, 0)).map(|c| c.row) } else { Some(*row) };
                            // What its markup says about where it is goes, as it does in the sheet.
                            let own = if s.rows { "r" } else { "spans" };
                            if !s.rows || to != Some(*row) {
                                before.iter_mut().chain(after).for_each(|o| *o = super::commands::clear_attr(o, own));
                            }
                            *row = to.unwrap_or(*row);
                            to.is_some()
                        });
                    }
                }
                *sheet = self.sheet(*sheet);
            }
            CStep::Sheet { sheet, before, after, shift, moved } => {
                match (&self, &mut *moved) {
                    (Moved::Cells(s, _), None) if s.sheet == *sheet => {
                        *shift = None;
                        return Some(Moved::Unclear(Some(*sheet)));
                    }
                    (Moved::Cells(s, name), Some(lines)) if s.sheet == *sheet => {
                        let by = lines_past(*s, lines, done);
                        // Deleted rows only go back where the sheet has just what was left of it.
                        *shift = shift.and(lines.first().copied()).filter(|own| by.is_some() && own.n > 0);
                        if by.is_none() {
                            *moved = None;
                            return Some(Moved::Unclear(Some(*sheet)));
                        }
                        let by = by.filter(|s| s.n != 0)?;
                        let (near, far) = if done { (after, before) } else { (before, after) };
                        returning_past(near, far, *s, by, name);
                        return Some(Moved::Cells(by, name.clone()));
                    }
                    _ => {}
                }
                let to = self.sheet(*sheet);
                *sheet = to;
                shift.iter_mut().chain(moved.iter_mut().flatten()).for_each(|s| s.sheet = to);
            }
            // Never where it was any more, since it holds every sheet: only what's before it matters.
            CStep::Book { before, after, shift, moved, stale } => match (&self, &mut *moved) {
                (Moved::Cells(..), None) => return Some(Moved::Unclear(None)),
                (Moved::Cells(s, name), Some(lines)) => {
                    let Some(by) = lines_past(*s, lines, done) else {
                        (*shift, *moved) = (None, None);
                        return Some(Moved::Unclear(Some(s.sheet)));
                    };
                    // Only new rows can be taken out where they are now: any others go in or out of the
                    // workbook as it was.
                    *shift = shift.and(lines.first().copied());
                    *stale |= shift.map_or(lines.iter().any(|s| s.n < 0), |own| own.n < 0);
                    if by.n == 0 {
                        return None;
                    }
                    let (near, far) = if done { (after, before) } else { (before, after) };
                    if let (Some(near), Some(sheet)) = (near.get_mut(by.sheet), far.get_mut(by.sheet)) {
                        if returning_past(near, sheet, *s, by, name) {
                            for (i, other) in far.iter_mut().enumerate() {
                                if i != by.sheet && super::commands::sheet_references_sheet(other, name) {
                                    *other = moved_sheet(std::mem::take(other), by, name, false);
                                }
                            }
                        }
                    }
                    return Some(Moved::Cells(by, name.clone()));
                }
                (_, moved) => shift.iter_mut().chain(moved.iter_mut().flatten()).for_each(|s| s.sheet = self.sheet(s.sheet)),
            },
            CStep::SheetMeta { sheet, before_origin, after_origin, before_size, after_size } => {
                if let Moved::Cells(s, name) = &self {
                    for (origin, size) in [(before_origin, before_size), (after_origin, after_size)] {
                        let was = Sheet { origin: origin.clone(), size: *size, ..Default::default() };
                        let now = moved_sheet(was, *s, name, s.sheet == *sheet);
                        (*origin, *size) = (now.origin, now.size);
                    }
                }
                *sheet = self.sheet(*sheet);
            }
            CStep::Merges { sheet, before, after } => {
                if let Moved::Cells(s, name) = &self {
                    if s.sheet == *sheet {
                        for merges in [before, after] {
                            let was = Sheet { merges: std::mem::take(merges), ..Default::default() };
                            *merges = moved_sheet(was, *s, name, true).merges;
                        }
                    }
                }
                *sheet = self.sheet(*sheet);
            }
            CStep::Charts { sheet, before, after } => {
                if let Moved::Cells(s, name) = &self {
                    for charts in [before, after] {
                        let was = Sheet { charts: std::mem::take(charts), ..Default::default() };
                        *charts = moved_sheet(was, *s, name, s.sheet == *sheet).charts;
                    }
                }
                *sheet = self.sheet(*sheet);
            }
            CStep::Shapes { sheet, shapes } => {
                if let Moved::Cells(s, _) = &self {
                    if s.sheet == *sheet {
                        shapes.iter_mut().for_each(|c| c.past(s));
                    }
                }
                *sheet = self.sheet(*sheet);
            }
            CStep::ChartRefs { sheet, moves } => {
                for f in moves.iter_mut().flat_map(|m| [&mut m.from, &mut m.to]) {
                    match &self {
                        Moved::Cells(s, name) => *f = adjust_formula_on(f, name, false, s.axis(), s.at, s.n),
                        Moved::Renamed(from, to) => *f = SheetRename::new(from, to).formula(f).unwrap_or_else(|| std::mem::take(f)),
                        _ => {}
                    }
                }
                *sheet = self.sheet(*sheet);
            }
            CStep::Follow { names, rules, whole } => {
                *whole = Default::default();
                match &self {
                    Moved::Cells(s, name) => {
                        let said = names.iter_mut().flat_map(|n| [&mut n.from, &mut n.to]);
                        said.for_each(|f| *f = adjust_formula_on(f, name, false, s.axis(), s.at, s.n));
                        follow::through(rules, |i, sheet| moved_sheet(sheet, *s, name, s.sheet == i));
                    }
                    Moved::Renamed(from, to) => {
                        let rename = SheetRename::new(from, to);
                        let said = names.iter_mut().flat_map(|n| [&mut n.from, &mut n.to]);
                        said.for_each(|f| *f = rename.formula(f).unwrap_or_else(|| std::mem::take(f)));
                        follow::through(rules, |_, mut sheet| {
                            super::commands::rename_sheet_references(0, &mut sheet, &rename);
                            sheet
                        });
                    }
                    _ => {}
                }
                rules.iter_mut().for_each(|r| r.sheet = self.sheet(r.sheet));
            }
            CStep::Names { before, after } => {
                if let Moved::Cells(s, name) = &self {
                    for names in [&mut *before, &mut *after] {
                        **names = moved_names(std::mem::take(&mut **names), *s, name);
                    }
                }
                super::names::follow(&mut before.0, &self);
                super::names::follow(&mut after.0, &self);
            }
            CStep::HideSheet { sheet, .. } => *sheet = self.sheet(*sheet),
            CStep::RenameSheet { sheet, before, after, .. } => {
                *sheet = self.sheet(*sheet);
                let (here, there) = if done { (after, before) } else { (before, after) };
                if let Moved::Cells(_, name) = &mut self {
                    if name == here {
                        name.clone_from(there);
                    }
                }
            }
            // A sheet of this copy's own: it's there on one side of the step only.
            CStep::InsertSheet { index, sheet } if done => return self.without(index, sheet),
            CStep::RemoveSheet { index, sheet } if !done => return self.without(index, sheet),
            CStep::InsertSheet { index, .. } | CStep::RemoveSheet { index, .. } => {
                let at = *index;
                *index = match self {
                    Moved::Inserted(i) if i <= at => at.saturating_add(1),
                    Moved::Removed(i) if i < at && at != usize::MAX => at - 1,
                    _ => at,
                };
                self.each_sheet(|i| if i >= at { i + 1 } else { i });
            }
            CStep::MoveSheet { from, to } => {
                let (was, now) = if done { (*to, *from) } else { (*from, *to) };
                let (f, t) = (self.sheet(*from), self.sheet(*to));
                self.each_sheet(|i| crate::calc::remap_moved_sheet(i, was, now));
                (*from, *to) = (f, t);
            }
            CStep::Results(results) => results.retain_mut(|((sheet, row, col), ..)| {
                if let Moved::Cells(s, _) = &self {
                    if s.sheet == *sheet {
                        let Some(to) = s.cell_after(CellRef::new(*row, *col)) else { return false };
                        (*row, *col) = (to.row, to.col);
                    }
                }
                *sheet = self.sheet(*sheet);
                *sheet != usize::MAX
            }),
            CStep::Part { .. } | CStep::Grow(_) => {}
        }
        Some(self)
    }

    /// Past the sheet at `index`, which isn't there on the other side.
    fn without(mut self, index: &mut usize, sheet: &mut Arc<Sheet>) -> Option<Moved> {
        let own = *index;
        *index = self.sheet(own);
        if matches!(self, Moved::Removed(i) if i == own) || matches!(&self, Moved::Cells(s, _) if s.sheet == own) {
            return None;
        }
        if let Moved::Cells(s, name) = &self {
            // What it says about the other sheet moves.
            if super::commands::sheet_references_sheet(sheet, name) {
                *sheet = Arc::new(moved_sheet((**sheet).clone(), *s, name, false));
            }
        }
        self.each_sheet(|i| if i > own { i - 1 } else { i });
        Some(self)
    }

    /// Changes the sheets it names.
    fn each_sheet(&mut self, f: impl Fn(usize) -> usize) {
        // One that's gone stays gone.
        let f = |i: usize| if i == usize::MAX { i } else { f(i) };
        match self {
            Moved::Cells(s, _) => s.sheet = f(s.sheet),
            Moved::Inserted(i) | Moved::Removed(i) => *i = f(*i),
            Moved::Sheet(from, to) => (*from, *to) = (f(*from), f(*to)),
            Moved::Unclear(Some(i)) => *i = f(*i),
            Moved::Columns(on, _) => *on = on.map(f),
            Moved::Renamed(..) | Moved::Unclear(None) | Moved::Followed(_) => {}
        }
    }
}

trait Followed {
    fn followed_past(self, step: &mut CStep, done: bool) -> Self;
}

impl Followed for Arc<(Vec<NameMove>, Vec<RuleMove>)> {
    /// [`Moved::past`] for what followed cells: a step for the same markup or names has it on both sides, and
    /// one that moves something moves it.
    fn followed_past(self, step: &mut CStep, done: bool) -> Self {
        match step {
            CStep::SheetMeta { sheet, before_origin, after_origin, .. } => {
                let here: Vec<RuleMove> = self.1.iter().filter(|r| r.sheet == *sheet).map(|r| RuleMove { sheet: 0, ..r.clone() }).collect();
                if !here.is_empty() {
                    for origin in [before_origin, after_origin] {
                        let mut doc = Document::new(office_core::model::Kind::Sheets);
                        doc.body =
                            office_core::model::Body::Workbook { sheets: vec![Sheet { origin: origin.clone(), ..Default::default() }] };
                        *origin = followed_in(doc, &(Vec::new(), here.clone()), |v| std::mem::take(&mut v.sheets_mut()[0].origin));
                    }
                }
                self
            }
            CStep::Names { before, after } if !self.0.is_empty() => {
                for names in [before, after] {
                    let mut doc = Document::new(office_core::model::Kind::Sheets);
                    doc.origin = names.1.clone();
                    crate::excel_mut(&mut doc).names = names.0.clone();
                    **names = followed_in(doc, &(self.0.clone(), Vec::new()), |v| (crate::names(&v.doc).to_vec(), v.doc.origin.clone()));
                }
                self
            }
            CStep::Follow { rules, .. } => {
                follow::to_their_sheets(rules, &self.1);
                self
            }
            _ => {
                let mut by = Moved::of(step);
                by.retain(|by| !matches!(by, Moved::Followed(_)));
                if by.is_empty() {
                    return self;
                }
                if done {
                    by = by.iter().rev().map(Moved::back).collect();
                }
                let CStep::Follow { names, rules, .. } = past_all(&by, following(self.0.clone(), self.1.clone())) else {
                    return self;
                };
                Arc::new((names, rules))
            }
        }
    }
}

/// Rows or columns moved on the sheet with that name, and whether it's the sheet in question.
pub(super) type Move = (Shift, String, bool);

/// A cell, and the sheet it's on.
type SheetCellRef = (usize, CellRef);

/// Cells and what each holds, in a lost change.
type CellValues = Vec<(CellRef, Option<SheetCell>)>;

impl Shared for SheetsView {
    type Step = CStep;
    type Mark = SheetSel;

    fn replica(&mut self) -> &mut Option<Replica<CStep>> {
        &mut self.replica
    }

    fn journal(&mut self) -> &mut Option<collab::Journal<CStep>> {
        &mut self.journal
    }

    fn trail(&mut self) -> &mut Option<Trail<CStep>> {
        &mut self.trail
    }

    fn doc(&mut self) -> &mut Document {
        self.doc_mut()
    }

    fn undermines(&self, steps: &[CStep], others: &[&CStep]) -> bool {
        steps.iter().any(|s| match s {
            CStep::RemoveSheet { sheet, .. } => others.iter().any(|o| step_references_sheet(o, &sheet.name)),
            // Its rows or columns moved, so what others wrote about it since points elsewhere.
            CStep::Sheet { after, .. } => others.iter().any(|o| step_references_sheet(o, &after.name)),
            CStep::Book { .. } => !others.is_empty(),
            _ => false,
        })
    }

    /// Merged cells of which it leaves one or none.
    fn taken_along(&self, arrived: &[&CStep], made: &[CStep], since: &[&CStep]) -> Vec<CStep> {
        let mut merged: Vec<CStep> = made.iter().filter(|s| matches!(s, CStep::Merges { .. })).cloned().collect();
        if merged.is_empty() || !arrived.iter().any(|s| self.shifts(s)) {
            return Vec::new();
        }
        let since: Vec<(bool, &CStep)> = since.iter().map(|s| (false, *s)).collect();
        let moves = self.moves(&since);
        merged.retain(|step| {
            let CStep::Merges { sheet, before, after } = past_all(&moves, step.clone()) else { return false };
            arrived.iter().any(|by| {
                let was = match by {
                    CStep::Sheet { sheet: i, before, .. } if *i == sheet => Some(&**before),
                    CStep::Book { before, .. } => before.get(sheet),
                    _ => None,
                };
                // Unless they were taken apart since.
                let still = |m: &&Range| !before.contains(m) && was.is_some_and(|s| s.merges.contains(m));
                after.iter().filter(still).any(|m| {
                    let one = CStep::Merges { sheet, before: Vec::new(), after: vec![*m] };
                    matches!(past_all(&Moved::of(by), one), CStep::Merges { after, .. } if after.is_empty())
                })
            })
        });
        merged
    }

    fn send_step(&self, step: &CStep) -> Value {
        match step {
            CStep::Cells { sheet, cells } => json!({
                "k": "cells",
                "sheet": sheet,
                "cells": cells.iter().map(|(at, old, new)| {
                    let check = fingerprint(&self.checked(old.as_ref()));
                    let old = old.as_ref().map(|c| self.sent_cell(c));
                    json!([at, check, self.content(&old, &new.as_ref().map(|c| self.sent_cell(c)))])
                }).collect::<Vec<_>>(),
            }),
            CStep::SheetMeta { sheet, before_origin, after_origin, before_size, after_size } => {
                let old_origin = self.sent_origin(before_origin);
                let new_origin = if before_origin.id() == after_origin.id() { old_origin.clone() } else { self.sent_origin(after_origin) };
                let old = SentSheetMeta { size: *before_size, origin: old_origin };
                let new = SentSheetMeta { size: *after_size, origin: new_origin };
                json!({
                    "k": "sheetMeta",
                    "sheet": sheet,
                    "before": self.sheet_meta_fingerprint(before_origin, *before_size),
                    "after": self.content(&old, &new),
                })
            }
            CStep::Rows { sheet, rows } => {
                // Rows one after another that change alike go as one: the first, how many, and the change.
                let mut runs: Vec<(u32, u32, String, Value)> = Vec::new();
                let mut last = None;
                for (row, before, after) in rows {
                    let ids = (before.as_ref().map(Origin::id), after.as_ref().map(Origin::id));
                    let change = match runs.last().filter(|_| last == Some(ids)) {
                        Some((.., before, after)) => (before.clone(), after.clone()),
                        None => {
                            let old = before.as_ref().map(|o| SentRowOrigin { origin: self.sent_row(o) });
                            let new = after.as_ref().map(|o| SentRowOrigin { origin: self.sent_row(o) });
                            (self.row_origin_fingerprint(before.as_ref()), self.content(&old, &new))
                        }
                    };
                    last = Some(ids);
                    match runs.last_mut() {
                        Some(run) if run.0 + run.1 == *row && run.2 == change.0 && run.3 == change.1 => run.1 += 1,
                        _ => runs.push((*row, 1, change.0, change.1)),
                    }
                }
                json!({ "k": "rows", "sheet": sheet, "rows": runs })
            }
            CStep::Merges { sheet, before, after } => json!({
                "k": "merges",
                "sheet": sheet,
                "before": fingerprint(before),
                "after": after,
            }),
            CStep::InsertSheet { index, sheet } => json!({
                "k": "insertSheet",
                "index": index,
                "sheet": send_content(&(), &self.sent_sheet(sheet)),
            }),
            CStep::RemoveSheet { index, sheet } => json!({
                "k": "removeSheet",
                "index": index,
                "before": fingerprint(&self.checked_sheet_struct(sheet)),
            }),
            CStep::MoveSheet { from, to } => json!({
                "k": "moveSheet",
                "from": from,
                "to": to,
            }),
            CStep::HideSheet { sheet, after, .. } => json!({ "k": "hideSheet", "sheet": sheet, "hidden": after }),
            CStep::RenameSheet { sheet, before, after, with } => json!({
                "k": "renameSheet",
                "sheet": sheet,
                "with": with,
                "before": before,
                "after": after,
            }),
            CStep::Sheet { before, after, shift: Some(s), .. }
                if only_moves(std::slice::from_ref(before), std::slice::from_ref(after), Shift { sheet: 0, ..*s }, false) =>
            {
                json!({ "k": "sheet", "shift": s, "sheet": s.sheet, "check": self.sheets_fingerprint(std::slice::from_ref(before)) })
            }
            CStep::Book { before, after, shift: Some(s), .. } if only_moves(before, after, *s, true) => {
                json!({ "k": "book", "shift": s, "check": self.sheets_fingerprint(before) })
            }
            CStep::Book { before, after, shift: None, moved: Some(lines), .. }
                if lines.len() > 1 && only_moves_all(before, after, lines) =>
            {
                json!({ "k": "book", "moved": lines, "check": self.sheets_fingerprint(before) })
            }
            CStep::Sheet { sheet, before, after, shift, moved } => json!({
                "k": "sheet",
                "shift": shift,
                "moved": moved.as_ref().filter(|_| shift.is_none()),
                "sheet": sheet,
                "before": fingerprint(&self.checked_sheet(before)),
                "after": self.content(&self.sent_sheet(before), &self.sent_sheet(after)),
            }),
            CStep::Book { before, after, shift, moved, .. } => json!({
                "k": "book",
                "shift": shift,
                "moved": moved.as_ref().filter(|_| shift.is_none()),
                "before": fingerprint(&self.checked_sheets(before)),
                "after": self.content(&self.sent_sheets(before), &self.sent_sheets(after)),
            }),
            CStep::Charts { sheet, before, after } => json!({
                "k": "charts",
                "sheet": sheet,
                "before": fingerprint(before),
                "after": self.content(before, after),
            }),
            CStep::Shapes { sheet, shapes } => {
                let shapes: Vec<ShapeChange> = shapes.iter().map(ShapeChange::to_send).collect();
                let sent = office_core::model::wire::encode(&[], || serde_json::to_value(shapes));
                json!({ "k": "shapes", "sheet": sheet, "shapes": sent.unwrap_or(Value::Null) })
            }
            CStep::ChartRefs { sheet, moves } => json!({ "k": "chartRefs", "sheet": sheet, "moves": moves }),
            CStep::Follow { names, rules, .. } => {
                let text = |r: &RuleMove, these: &[Element]| self.sent_origin(&r.place.alone(these)).get().map(Element::to_xml_string);
                let rules = rules.iter().map(|r| SentRules {
                    sheet: r.sheet,
                    place: r.place,
                    at: r.at,
                    from: text(r, &r.from),
                    to: text(r, &r.to),
                    set: r.set,
                });
                json!({ "k": "follow", "names": names, "rules": rules.collect::<Vec<_>>() })
            }
            CStep::Names { before, after } => json!({
                "k": "names",
                "before": fingerprint(&SentNames { names: before.0.iter().map(sent_name).collect(), origin: before.1.clone() }),
                "after": self.content(
                    &SentNames { names: before.0.iter().map(sent_name).collect(), origin: before.1.clone() },
                    &SentNames { names: after.0.iter().map(sent_name).collect(), origin: after.1.clone() },
                ),
            }),
            CStep::Part { name, before, after } => {
                let mut sent = json!({
                    "k": "part",
                    "name": name,
                    "before": fingerprint(&collab::base64(before)),
                    "after": collab::base64(after),
                });
                // A pivot table names number formats as this copy's style sheet does.
                let formats = self.formats_in(name, after);
                if !formats.is_empty() {
                    sent["formats"] = json!(formats);
                }
                sent
            }
            CStep::Grow(growth) => json!({ "k": "grow", "growth": growth }),
            // Never sent: see its description.
            CStep::Results(_) => Value::Null,
        }
    }

    fn again(&self, step: &CStep) -> Value {
        // Others' changes have it made anew from this anyway (`take_shift`), and it was made on what's here.
        match step {
            CStep::Sheet { shift: Some(s), .. } => json!({ "k": "sheet", "shift": s, "sheet": s.sheet }),
            CStep::Book { shift: Some(s), .. } => json!({ "k": "book", "shift": s }),
            _ => self.send_step(step),
        }
    }

    /// A change starts: nothing is left over from one that said more would come with it than did.
    fn take_extra(&mut self, _extra: &Value) {
        (self.companions, self.made, self.growing, self.renaming) = (None, Made::default(), None, None);
    }

    fn take_step(&mut self, step: &Value, since: Option<&[(bool, &CStep)]>) -> Option<CStep> {
        // Sheets moved by other copies; the sender's own moves are already where it made this.
        let (all, alone) = (since.unwrap_or(&[]), since.is_none());
        let since: Vec<&CStep> = all.iter().filter(|(own, _)| !own).map(|(_, s)| *s).collect();
        let since = since.as_slice();
        let companions = self.companions.take();
        if alone {
            self.made = Made::default();
        }
        // One that goes with rows or columns, or a sheet's name.
        let goes = self.made.left > 0;
        let (mut change, mut last) = (std::mem::take(&mut self.made.change), self.made.last.take());
        if !goes && companions.is_none() {
            change.extend(last.take());
            self.made.own.clear();
        }
        let all: Vec<(bool, &CStep)> = all.iter().copied().chain(change.iter().map(|s| (true, s))).collect();
        let all = all.as_slice();
        self.made.left = self.made.left.saturating_sub(1);
        let then = Arc::clone(&self.made.moves);
        let after = goes.then_some(then.as_slice());
        // Has a table grow. That's made anew from what's here, which says what everything is called now.
        let mut growing = self.growing.take();
        if step["k"] == "rows" {
            // One that was hidden comes before its cells.
            self.growing = growing.take();
        }
        let growing = growing.filter(|g| step["k"] == g.next());
        let grows = growing.is_some();
        let renames = if matches!(step["k"].as_str(), Some("cells" | "names")) { self.renames(all) } else { Vec::new() };
        let s = match step["k"].as_str()? {
            _ if companions.is_some() => companions.and_then(|c| self.take_companion(step, c)),
            "part" if grows && alone => {
                let adds = matches!(&growing, Some(Growing::Part(growth)) if !growth.locks.is_empty());
                let takes = self.still_grows(step, adds) && (!adds || self.takes_rows(step["name"].as_str()?));
                takes.then(|| self.take_part(step, all, after)).flatten()
            }
            _ if grows && !alone => growing.and_then(|g| self.take_grown(g, step, all)),
            "grow" => {
                let growth = Growth::deserialize(&step["growth"]).ok()?;
                // Its other steps are done by now, so whatever is under the table is someone's.
                if !alone && growth.undone && !growth.locks.is_empty() {
                    let end = self.table_end(&growth.part)?;
                    if self.rows_in_use(&growth.part, end + 1..=end + growth.rows, &[]) {
                        return None;
                    }
                }
                self.growing = (!growth.undone).then(|| Growing::Part(growth.clone()));
                Some(CStep::Grow(growth))
            }
            "cells" => {
                let mut done = self.take_cells(step, all, after);
                if let Some(CStep::Cells { sheet, cells }) = &mut done {
                    self.rename_filled(*sheet, cells);
                }
                done
            }
            "sheetMeta" => self.take_sheet_meta(step, all, after),
            "rows" => self.take_rows(step["sheet"].as_u64()? as usize, step["rows"].as_array()?, all),
            "rowOrigin" => self.take_old_row(step),
            "merges" => self.take_merges(step, all).filter(|done| self.off_tables(done)),
            "insertSheet" => self.take_insert_sheet(step, all),
            "removeSheet" => self.take_remove_sheet(step, since),
            "moveSheet" => self.take_move_sheet(step, since),
            "hideSheet" => self.take_hide_sheet(step, since),
            "renameSheet" => self.take_rename_sheet(step, all, since),
            "sheet" => self.take_sheet(step, all).filter(|done| self.apart_on_sheet(done)),
            "book" => self.take_book(step, all),
            "charts" => self.take_charts(step, all, after),
            "shapes" => self.take_shapes(step, all, alone),
            "chartRefs" => self.take_chart_refs(step, all),
            "follow" => self.take_follow(step, all, alone && !self.rewritten),
            "names" => self.take_names(step, all, after),
            "part" => {
                let done = self.take_part(step, all, after);
                self.renaming = done.as_ref().and_then(Renamed::in_part);
                done.filter(|done| self.apart_on_sheet(done))
            }
            _ => None,
        };
        if let Some(done) = &s {
            last = last.or_else(|| sent_moving(step, done));
            (self.made.change, self.made.last) = (change, last);
            let step = done;
            // Reject a concurrent edit whose formulas/charts/names/rules reference a sheet name
            // that another peer already renamed since this edit's base.
            // Or what a table's column was called.
            if !grows
                && (since.iter().flat_map(|s| step_renames(s)).any(|(old, _)| step_references_sheet(step, old))
                    || renames.iter().any(|(on, renamed)| renamed.missed_by(step, *on)))
            {
                self.apply(step, true);
                return None;
            }
            if let (CStep::RemoveSheet { sheet, .. }, false) = (step, alone) {
                self.removed.push(Arc::clone(sheet));
            }
            self.note_step_formulas(step);
            self.changed(None);
        } else {
            self.made = Made::default();
        }
        s
    }

    fn inverse(&self, step: &CStep) -> CStep {
        step.inverse()
    }

    fn take_back(&mut self, step: &CStep, whole: bool) -> Back<CStep> {
        if let (CStep::Rows { sheet, rows }, false) = (step, whole) {
            return self.rows_back(*sheet, rows);
        }
        if let (CStep::Merges { sheet, before, after }, false) = (step, whole) {
            let Some(live) = self.sheets().get(*sheet).map(|s| s.merges.clone()) else { return Back::Stays };
            let Some(after) = merges_beside(before, after, &live) else { return Back::Stays };
            if after == live {
                return Back::Gone;
            }
            let done = CStep::Merges { sheet: *sheet, before: live, after };
            self.apply(&done, false);
            self.changed(Some(*sheet));
            return Back::Done(done);
        }
        if matches!(step, CStep::Sheet { .. } | CStep::Book { .. }) {
            return self.sheets_back(step.clone()).map_or(Back::Stays, Back::Done);
        }
        let (CStep::Cells { sheet, cells }, false) = (step, whole) else {
            let step = self.send_step(&self.around_others(step));
            return self.take_step(&step, None).map_or(Back::Stays, Back::Done);
        };
        let Some(live) = self.sheets().get(*sheet) else { return Back::Stays };
        let (mut out, mut stays) = (Vec::new(), false);
        // What was typed in a cell that could be changed doesn't go in one that's locked now, as where a table lost its row:
        // nobody could take it out again.
        let locks = self.protection(*sheet).is_some().then(|| self.locks(*sheet));
        let styles = crate::excel(&self.doc).map(|x| &x.styles);
        let shut = |at: CellRef, now: Option<&SheetCell>, to: Option<&SheetCell>| {
            let blank = |c: Option<&SheetCell>| super::agents::same_content(c, None);
            let open = || styles.is_some_and(|x| to.is_some_and(|c| !x.locks(c.style.unwrap_or(0))));
            locks.as_ref().is_some_and(|locked| blank(now) && !blank(to) && open() && locked(at))
        };
        for (at, was, to) in cells {
            let now = live.cell(*at);
            if shut(*at, now, to.as_ref()) {
                stays = true;
                continue;
            }
            match super::agents::cell_back(was.as_ref(), now, to.as_ref()) {
                Some(cell) if super::agents::same_cell(cell.as_ref(), now) => {}
                Some(cell) => out.push((*at, now.cloned(), cell)),
                None => stays = true,
            }
        }
        if out.is_empty() {
            return if stays { Back::Stays } else { Back::Gone };
        }
        drop(locks);
        let done = CStep::Cells { sheet: *sheet, cells: out };
        self.apply(&done, false);
        self.changed(None);
        if stays {
            Back::Part(done)
        } else {
            Back::Done(done)
        }
    }

    fn apart(&self, a: &CStep, b: &CStep) -> bool {
        let (CStep::Cells { sheet: i, cells: a }, CStep::Cells { sheet: k, cells: b }) = (a, b) else { return false };
        i != k || {
            let a: std::collections::HashSet<CellRef> = a.iter().map(|c| c.0).collect();
            !b.iter().any(|c| a.contains(&c.0))
        }
    }

    fn history_past(&mut self, others: &[CStep], own: &[CStep], was: &[CStep]) {
        self.history.others_changed();
        let again = if own.len() == was.len() { self.deletions(was) } else { Vec::new() };
        // Tables that grew, which are made anew past what others did: undo takes back what that came to.
        let mut grown = Vec::new();
        for i in 0..if own.len() == was.len() { was.len() } else { 0 } {
            let n = growth_steps(was, i);
            let part = |s: Option<&CStep>| matches!((s, was.get(i + 1)), (Some(CStep::Part { after: a, .. }), Some(CStep::Part { after: b, .. })) if a == b);
            if n > 0 && growth_steps(own, i) == n {
                let entries = self.history.to_undo().enumerate();
                let mut found = entries.filter_map(|(entry, steps)| {
                    let at = (0..steps.len()).find(|at| growth_steps(steps, *at) == n && part(steps.get(at + 1)))?;
                    (at + n <= steps.len()).then_some((entry, at))
                });
                grown.extend(found.next_back().map(|(entry, at)| (entry, at, i, n)));
            }
        }
        let since: Vec<(bool, &CStep)> = others.iter().map(|s| (false, s)).chain(was.iter().map(|s| (true, s))).collect();
        for by in self.moves(&since) {
            self.move_places(&by);
            let tables = self.tables_on(&by);
            self.history.entries_past(by, |steps, by, done| past_tables(steps, by, done, &tables));
        }
        for (on, renamed) in self.renames(&since) {
            self.history.entries_past(Moved::Columns(on, Arc::new(renamed)), |steps, by, done| match by {
                Moved::Columns(on, r) => Moved::Columns(on, Arc::new((*r).clone().past(steps, done))).past_entry(steps, done),
                by => by.past_entry(steps, done),
            });
        }
        for (entry, at, i, n) in grown {
            if let Some(steps) = self.history.to_undo().nth(entry) {
                steps[at..at + n].clone_from_slice(&own[i..i + n]);
            }
        }
        // Undoing one of those deletions brings back what's in it now, which others may have changed.
        for (i, deletion) in again.into_iter().enumerate() {
            let Deletion::In { entry, at, n } = deletion else { continue };
            if let Some(steps) = self.history.to_undo().nth(entry) {
                steps[at..at + n].clone_from_slice(&own[i..i + n]);
            }
        }
    }

    fn history_lost(&mut self, lost: &[CStep]) {
        self.history.others_changed();
        let found = self.deletions(lost);
        for (step, deletion) in lost.iter().zip(&found).rev() {
            for by in Moved::of(&step.inverse()) {
                self.move_places(&by);
                let tables = self.tables_on(&by);
                self.history.left_past(false, by.clone(), |steps, by, done| past_tables(steps, by, done, &tables));
                // What was made before a deletion never saw it.
                let undo = self.history.to_undo();
                let after = match deletion {
                    Deletion::In { entry, .. } => undo.len() - entry - 1,
                    Deletion::Undone => 0,
                    Deletion::No => undo.len(),
                };
                undo.rev().take(after).try_fold(by, |by, steps| past_tables(steps, by, true, &tables));
            }
            // Nothing of it is left to undo.
            if let Deletion::In { entry, at, n } = *deletion {
                if let Some(steps) = self.history.to_undo().nth(entry) {
                    // Rows on another sheet that went with the same steps have taken those already.
                    steps.drain(at..(at + n).min(steps.len()));
                }
            }
        }
    }

    fn shifts(&self, step: &CStep) -> bool {
        moves_places(step)
    }

    fn revert_step(&mut self, step: &CStep) {
        self.made = Made::default();
        self.apply(step, true);
        self.calc = None;
        self.changed(None);
    }

    fn mark(&self) -> SheetSel {
        self.sel
    }

    /// Puts the selection back: the sheet it was on, moved past book changes just applied,
    /// or the last sheet if it's gone.
    fn restore(&mut self, mark: SheetSel, through: &[CStep]) {
        let through: Vec<&CStep> = through.iter().collect();
        let sheet = self.map_sheet(mark.sheet, &through).unwrap_or(usize::MAX);
        self.sel = SheetSel { sheet: sheet.min(self.sheets().len().saturating_sub(1)), ..mark };
    }
}

#[cfg(test)]
mod tests {
    use office_engine::testing::each_case;
    use std::collections::HashMap;

    use office_core::model::{quote_sheet, Value};
    use office_core::opc::Package;

    use super::*;
    use crate::view::FormatPatch;

    /// A small workbook's bytes: two cells on Sheet1.
    fn book() -> Vec<u8> {
        let mut v = SheetsView::blank(office_core::model::Kind::Sheets);
        v.sheets_mut()[0].set(CellRef::new(0, 0), Value::Number(2.0));
        v.sheets_mut()[0].set(CellRef::new(0, 1), Value::Text("a".into()));
        v.save().unwrap()
    }

    impl collab::TestPeer for SheetsView {
        fn collab_start(&mut self, client: &str) {
            SheetsView::collab_start(self, client);
        }
        fn collab_take(&mut self) -> Option<serde_json::Value> {
            SheetsView::collab_take(self)
        }
        fn collab_receive(&mut self, op: &serde_json::Value) -> bool {
            SheetsView::collab_receive(self, op)
        }
        fn collab_receive_all(&mut self, ops: &[serde_json::Value]) -> bool {
            SheetsView::collab_receive_all(self, ops)
        }
        fn collab_unsent(&mut self) -> serde_json::Value {
            SheetsView::collab_unsent(self)
        }
        fn collab_put_back(&mut self, changes: &serde_json::Value, count: u64) -> usize {
            SheetsView::collab_put_back(self, changes, count)
        }
        fn collab_adopt(&mut self, ops: &[serde_json::Value], unsent: &serde_json::Value, count: u64) -> usize {
            SheetsView::collab_adopt(self, ops, unsent, count)
        }
    }

    /// Copies of one workbook, and a relay that orders what they send.
    struct Room(collab::TestRoom<SheetsView>);

    impl std::ops::Deref for Room {
        type Target = collab::TestRoom<SheetsView>;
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
        fn new(bytes: &[u8], n: usize) -> Room {
            Room(collab::TestRoom::from_views((0..n).map(|_| SheetsView::open(bytes, "Book.xlsx").unwrap()).collect()))
        }

        /// Every sheet as sent on the wire, so copies agree even where their style sheets'
        /// indexes don't.
        fn agree(&self) -> serde_json::Value {
            let first = self.normalized(0);
            for i in 1..self.views.len() {
                assert_eq!(self.normalized(i), first, "copy {i} differs");
            }
            first
        }

        fn normalized(&self, i: usize) -> serde_json::Value {
            serde_json::to_value((self.views[i].sent_sheets(self.views[i].sheets()), self.filled(i))).unwrap()
        }

        /// What arrays fill cells with, which isn't sent: each copy works it out.
        fn filled(&self, i: usize) -> Vec<(usize, String, String)> {
            let sheets = self.views[i].sheets().iter().enumerate();
            let cells = sheets.flat_map(|(s, sheet)| sheet.rows.iter().flat_map(move |r| r.cells.iter().map(move |c| (s, r.index, c))));
            let filled = cells.filter(|(.., c)| c.spilled.yes());
            filled.map(|(s, row, c)| (s, CellRef::new(row, c.col).to_string(), c.value.display().to_string())).collect()
        }
    }

    fn part(bytes: &[u8], name: &str) -> Vec<u8> {
        Package::read(bytes).unwrap().part(name).unwrap().to_vec()
    }

    #[test]
    fn typing_reaches_every_copy() {
        let mut room = Room::new(&book(), 2);
        room.views[0].set_input(0, CellRef::new(1, 0), "7");
        room.sync();
        assert_eq!(room.views[1].sheets()[0].value(CellRef::new(1, 0)), &Value::Number(7.0));
        room.agree();
        // Origins come along, so the copies save the same file.
        let a = room.views[0].save().unwrap();
        let b = room.views[1].save().unwrap();
        assert_eq!(part(&a, "xl/worksheets/sheet1.xml"), part(&b, "xl/worksheets/sheet1.xml"));
    }

    /// What a sheet prints follows rows someone inserts as it's set, and one undo takes it all back.
    #[test]
    fn page_setup_reaches_every_copy_past_new_rows() {
        let mut room = Room::new(&book(), 2);
        let patch = r#"{"landscape":true,"area":"A2:B3","titleRows":"1:1","rowBreaks":[[2,true]],"texts":{"oddHeader":"&CHi"}}"#;
        let before = room.views[1].page_setup(0);
        room.views[0].shift_rows(0, 1, 2);
        room.views[1].set_page_setup(0, &serde_json::from_str(patch).unwrap()).unwrap();
        room.sync();
        room.agree();
        let setup = room.views[1].page_setup(0);
        assert_eq!(room.views[0].page_setup(0), setup);
        assert_eq!((setup.area.as_str(), setup.title_rows, &setup.row_breaks[..]), ("A4:B5", Some([0, 1]), &[4][..]));
        assert_eq!((setup.landscape, setup.texts.usual[0].as_str()), (true, "&CHi"));
        assert!(room.views[1].undo());
        room.sync();
        room.agree();
        assert_eq!([room.views[0].page_setup(0), room.views[1].page_setup(0)], [before.clone(), before]);
    }

    /// What a dynamic array fills isn't sent: each copy works it out, and typing in one of those
    /// cells replaces an empty one whatever the copies have there.
    #[test]
    fn dynamic_arrays_fill_their_cells_on_every_copy() {
        let mut room = Room::new(&book(), 2);
        let shown = |room: &Room, i: usize| {
            let s = &room.views[i].sheets()[0];
            ["D1", "D2", "D3", "D4"].map(|c| s.value(at(c)).display()).join(",")
        };
        room.views[0].set_input(0, at("F1"), "3");
        set(&mut room, 0, "D1", "=SEQUENCE(F1)");
        assert_eq!([shown(&room, 0), shown(&room, 1)], ["1,2,3,", "1,2,3,"]);
        // Longer on one copy as the other types where it'll reach.
        room.views[0].set_input(0, at("F1"), "4");
        room.views[1].set_input(0, at("D4"), "x");
        room.sync();
        assert_eq!([shown(&room, 0), shown(&room, 1)], ["#SPILL!,,,x", "#SPILL!,,,x"]);
        set(&mut room, 0, "D4", "");
        // Over a cell it fills, there and back, and formatting one.
        set(&mut room, 1, "D2", "y");
        assert_eq!([shown(&room, 0), shown(&room, 1)], ["#SPILL!,y,,", "#SPILL!,y,,"]);
        assert!(room.views[1].undo());
        room.sync();
        let bold = super::super::FormatPatch { bold: Some(true), ..Default::default() };
        room.views[0].format(0, Range::parse("D2:D3").unwrap(), &bold);
        room.sync();
        assert_eq!([shown(&room, 0), shown(&room, 1)], ["1,2,3,4", "1,2,3,4"]);
        room.views[1].shift_rows(0, 0, 1);
        room.sync();
        assert_eq!([shown(&room, 0), shown(&room, 1)], [",1,2,3", ",1,2,3"]);
        room.agree();
    }

    /// The last formula of a workbook, deleted or typed over on another copy, takes what it filled
    /// with it.
    #[test]
    fn the_last_array_goes_from_every_copy() {
        for typed in ["", "7"] {
            let mut doc = SheetsView::blank(office_core::model::Kind::Sheets);
            doc.set_input(0, at("A1"), "=SEQUENCE(3)");
            let mut room = Room::new(&doc.save().unwrap(), 2);
            set(&mut room, 0, "A1", typed);
            for v in &room.views {
                let s = &v.sheets()[0];
                assert_eq!(["A1", "A2", "A3"].map(|c| s.value(at(c)).display()).join(","), format!("{typed},,"));
            }
            room.agree();
        }
    }

    /// Arrays that depend on how far the sheet or another array goes come out alike.
    #[test]
    fn arrays_that_read_others_agree_on_every_copy() {
        let mut room = Room::new(&book(), 2);
        for (cell, text) in [("J1", "1"), ("K1", "=SEQUENCE(J1)"), ("L1", "=INDIRECT(\"K1:K3\")"), ("N1", "=L2")] {
            set(&mut room, 0, cell, text);
        }
        for (cell, text) in [("P2", "=VLOOKUP(A:A,A:C,2,FALSE)"), ("Q1", "=A:A"), ("R2", "=UNIQUE(A:A)"), ("S2", "=FILTER(B:B,B:B<>\"\")")]
        {
            set(&mut room, 0, cell, text);
        }
        for (i, text) in ["3", "2", "4", "1", "3"].into_iter().enumerate() {
            set(&mut room, i % 2, "J1", text);
            set(&mut room, (i + 1) % 2, "A3", text);
            let shown = |v: &SheetsView| -> Vec<String> {
                let s = &v.sheets()[0];
                (0..12).flat_map(|r| (9..20).map(move |c| s.value(CellRef::new(r, c)).display())).collect()
            };
            assert_eq!(shown(&room.views[0]), shown(&room.views[1]), "after {text}");
            room.agree();
        }
        assert_eq!(room.views[0].sheets()[0].value(at("N1")).display(), "2");
    }

    /// An array typed while someone's deletion was there is still one once that's undone, in the file
    /// too, and what reads one that was in someone's way is right on every copy.
    #[test]
    fn arrays_survive_what_others_undo() {
        for (rows, cell, formula, back) in [(true, "C1", "=A1:A7*2", "=A1:A8*2"), (false, "A12", "=A1:B1*2", "=A1:C1*2")] {
            let mut room = Room::new(&book(), 2);
            for text in ["A1", "A2", "A8", "B1", "C1"] {
                set(&mut room, 0, text, "3");
            }
            if rows {
                set(&mut room, 0, "C1", "");
                room.views[1].shift_rows(0, 5, -1);
            } else {
                room.views[1].shift_cols(0, 1, -1);
            }
            room.sync();
            set(&mut room, 0, cell, formula);
            assert!(room.views[1].undo());
            room.sync();
            room.agree();
            for v in &mut room.views {
                assert_eq!(v.cell_info(0, at(cell)).input, back);
                let saved = SheetsView::open(&v.save().unwrap(), "x.xlsx").unwrap();
                assert_eq!(saved.cell_info(0, at(cell)).input, back, "saved");
            }
        }
        let mut room = Room::new(&book(), 2);
        set(&mut room, 1, "L4", "=SEQUENCE(4)");
        set(&mut room, 1, "K2", "=SUM(L5:L7)");
        set(&mut room, 0, "L6", "x");
        assert!(room.views[0].undo());
        room.sync();
        room.agree();
        assert_eq!([0, 1].map(|i| room.views[i].sheets()[0].value(at("K2")).display().to_string()), ["9", "9"]);
    }

    /// The cells an array entered with Ctrl+Shift+Enter says it fills go where someone's undo puts it.
    #[test]
    fn an_undo_moves_the_cells_an_array_says_it_fills() {
        let mut doc = SheetsView::blank(office_core::model::Kind::Sheets);
        for row in 1..=9 {
            doc.set_input(0, at(&format!("A{row}")), &row.to_string());
            doc.set_input(0, at(&format!("B{row}")), "2");
        }
        doc.add_sheet();
        let first = doc.sheets()[0].name.clone();
        doc.set_input(1, at("C4"), &format!("=SUM({first}!A1:A9)"));
        let bytes = doc.save().unwrap();
        let mut pkg = office_core::opc::Package::read(&bytes).unwrap();
        let sheet = String::from_utf8(part(&bytes, "xl/worksheets/sheet2.xml")).unwrap();
        let array = format!("<f t=\"array\" ref=\"C4\">SUM({first}!A1:A9*{first}!B1:B9)</f>");
        let sheet = sheet.replace(&format!("<f>SUM({first}!A1:A9)</f>"), &array);
        assert!(sheet.contains(&array));
        pkg.replace("xl/worksheets/sheet2.xml", sheet.into_bytes()).unwrap();
        let mut room = Room::new(&pkg.to_bytes().unwrap(), 2);
        room.views[0].shift_rows(1, 1, -1);
        room.sync();
        room.views[1].shift_rows(0, 8, -1);
        room.sync();
        assert!(room.views[0].undo());
        room.sync();
        room.agree();
        for v in &mut room.views {
            v.set_input(0, at("A1"), "100");
            v.collab_take();
            let sheet = String::from_utf8(part(&v.save().unwrap(), "xl/worksheets/sheet2.xml")).unwrap();
            let array = format!("t=\"array\" ref=\"C4\">SUM({first}!A1:A8*{first}!B1:B8)<");
            assert!(sheet.contains(&array), "{sheet}");
            assert_eq!(v.cell_info(1, at("C4")).display, "270");
        }
    }

    /// One entered with Ctrl+Shift+Enter. Its range has moved already in what history has of its cell.
    #[test]
    fn an_array_stays_one_when_its_cell_changes_as_a_row_above_goes() {
        let mut doc = SheetsView::blank(office_core::model::Kind::Sheets);
        for row in 1..=9 {
            doc.set_input(0, at(&format!("A{row}")), &row.to_string());
            doc.set_input(0, at(&format!("B{row}")), "2");
        }
        doc.set_input(0, at("G15"), "=SUM(A1:A9)");
        let bytes = doc.save().unwrap();
        let mut pkg = office_core::opc::Package::read(&bytes).unwrap();
        let sheet = String::from_utf8(part(&bytes, "xl/worksheets/sheet1.xml")).unwrap();
        let array = |cell: &str| format!("<f t=\"array\" ref=\"{cell}\">SUM(A1:A9*B1:B9)</f>");
        assert!(sheet.contains("<f>SUM(A1:A9)</f>"));
        pkg.replace("xl/worksheets/sheet1.xml", sheet.replace("<f>SUM(A1:A9)</f>", &array("G15")).into_bytes()).unwrap();
        let bytes = pkg.to_bytes().unwrap();
        for order in [[0, 1], [1, 0]] {
            let mut room = Room::new(&bytes, 2);
            let g15 = Range { start: at("G15"), end: at("G15") };
            room.views[1].format(0, g15, &FormatPatch { bold: Some(true), ..Default::default() });
            room.views[0].shift_rows(0, 11, -1);
            order.into_iter().for_each(|i| room.send(i));
            room.sync();
            room.agree();
            for v in &mut room.views {
                assert_eq!(v.cell_info(0, at("G14")).display, "90", "{order:?}");
                let sheet = String::from_utf8(part(&v.save().unwrap(), "xl/worksheets/sheet1.xml")).unwrap();
                assert!(sheet.contains(&array("G14")), "{order:?}: {sheet}");
            }
        }
    }

    /// Values pasted over the array that showed them are everyone's.
    #[test]
    fn values_pasted_over_an_array_are_on_every_copy() {
        let mut room = Room::new(&book(), 2);
        set(&mut room, 0, "J1", "=SEQUENCE(3)");
        set(&mut room, 0, "K1", "=SUM(J1:J3)");
        let shown = |room: &Room| {
            room.agree();
            [0, 1].map(|i| ["J1", "J2", "J3", "K1"].map(|c| room.views[i].sheets()[0].value(at(c)).display()).join(","))
        };
        let range = Range::parse("J1:J3").unwrap();
        for text in [true, false] {
            let (copied, held) = room.views[0].copy(0, range, None);
            let held = held.filter(|_| !text);
            room.views[0].paste_as(0, range, &copied, held, super::super::PasteKind::Values);
            room.sync();
            assert_eq!(shown(&room), ["1,2,3,6"; 2]);
            assert_eq!(room.views[1].cell_info(0, at("J1")).input, "1");
            assert!(room.views[0].undo());
            room.sync();
            assert_eq!(shown(&room), ["1,2,3,6"; 2]);
            assert_eq!(room.views[1].cell_info(0, at("J1")).input, "=SEQUENCE(3)");
        }
    }

    /// What only Excel can work out is on every copy again once it's put back on one.
    #[test]
    fn an_array_only_excel_works_out_comes_back_on_every_copy() {
        let mut doc = SheetsView::blank(office_core::model::Kind::Sheets);
        doc.set_input(0, at("A1"), "=SEQUENCE(3)");
        let bytes = doc.save().unwrap();
        let mut pkg = office_core::opc::Package::read(&bytes).unwrap();
        let sheet = String::from_utf8(part(&bytes, "xl/worksheets/sheet1.xml")).unwrap();
        let sheet = sheet.replace("_xlfn.SEQUENCE(3)", "_xlfn.STOCKHISTORY(1,2)");
        pkg.replace("xl/worksheets/sheet1.xml", sheet.into_bytes()).unwrap();
        let mut room = Room::new(&pkg.to_bytes().unwrap(), 2);
        let shown = |room: &Room| {
            room.agree();
            [0, 1].map(|i| ["A1", "A2", "A3", "A4"].map(|c| room.views[i].sheets()[0].value(at(c)).display()).join(","))
        };
        set(&mut room, 0, "A1", "7");
        assert_eq!(shown(&room), ["7,,,"; 2]);
        assert!(room.views[0].undo());
        room.sync();
        assert_eq!(shown(&room), ["1,2,3,"; 2]);
        // Something in its way on both, and gone again, by undoing or not.
        for undone in [true, false] {
            set(&mut room, 0, "A2", "7");
            assert_eq!(shown(&room), ["#SPILL!,7,,"; 2]);
            if undone {
                assert!(room.views[0].undo());
            } else {
                room.views[0].set_input(0, at("A2"), "");
            }
            room.sync();
            assert_eq!(shown(&room), ["1,2,3,"; 2]);
        }
        room.views[1].shift_rows(0, 0, 1);
        room.sync();
        assert_eq!(shown(&room), [",1,2,3"; 2]);
        for v in &mut room.views {
            let sheet = String::from_utf8(part(&v.save().unwrap(), "xl/worksheets/sheet1.xml")).unwrap();
            assert!(!sheet.contains("held"), "{sheet}");
        }
    }

    #[test]
    fn the_second_of_two_edits_to_one_cell_is_dropped_and_its_copy_told() {
        let mut room = Room::new(&book(), 2);
        room.views[0].set_input(0, CellRef::new(1, 0), "first");
        room.views[1].set_input(0, CellRef::new(1, 0), "second");
        room.sync();
        assert_eq!(room.views[0].sheets()[0].value(CellRef::new(1, 0)), &Value::Text("first".into()));
        assert_eq!(room.views[1].sheets()[0].value(CellRef::new(1, 0)), &Value::Text("first".into()));
        assert!(!room.views[1].collab_pending());
        room.agree();
        assert_eq!(room.views[0].collab_lost(), json!([]));
        assert_eq!(
            room.views[1].collab_lost(),
            json!([{ "id": 1, "what": "cells", "sheet": "Sheet1", "at": "A2", "cells": 1, "restore": true }])
        );
        // Putting it back is a change of its own, which reaches the others and undo takes back.
        assert!(room.views[1].collab_restore(1));
        assert_eq!(room.views[1].collab_lost(), json!([]));
        room.sync();
        room.agree();
        assert_eq!(room.views[0].sheets()[0].value(CellRef::new(1, 0)), &Value::Text("second".into()));
        assert!(room.views[1].undo());
        room.sync();
        room.agree();
        assert_eq!(room.views[0].sheets()[0].value(CellRef::new(1, 0)), &Value::Text("first".into()));
    }

    #[test]
    fn new_formats_go_by_content_not_index() {
        let mut room = Room::new(&book(), 2);
        // Both copies add a format at the same time, giving it the same local index.
        let a1 = Range { start: CellRef::new(0, 0), end: CellRef::new(0, 0) };
        let b1 = Range { start: CellRef::new(0, 1), end: CellRef::new(0, 1) };
        room.views[0].format(0, a1, &FormatPatch { bold: Some(true), ..Default::default() });
        room.views[1].format(0, b1, &FormatPatch { italic: Some(true), ..Default::default() });
        assert_eq!(
            room.views[0].sheets()[0].cell(CellRef::new(0, 0)).unwrap().style,
            room.views[1].sheets()[0].cell(CellRef::new(0, 1)).unwrap().style,
            "same index, different format"
        );
        room.sync();
        for (i, v) in room.views.iter_mut().enumerate() {
            assert!(crate::format_of(&v.doc, 0, CellRef::new(0, 0)).font.bold, "copy {i}: A1 bold");
            assert!(!crate::format_of(&v.doc, 0, CellRef::new(0, 0)).font.italic, "copy {i}: A1 not italic");
            assert!(crate::format_of(&v.doc, 0, CellRef::new(0, 1)).font.italic, "copy {i}: B1 italic");
            assert!(!crate::format_of(&v.doc, 0, CellRef::new(0, 1)).font.bold, "copy {i}: B1 not bold");
        }
        room.agree();
    }

    #[test]
    fn a_table_made_on_one_copy_reaches_the_other() {
        let mut room = Room::new(&book(), 2);
        room.views[0].set_input(0, CellRef::new(1, 0), "3");
        room.views[0].create_table(0, Range { start: CellRef::new(0, 0), end: CellRef::new(1, 1) }).unwrap();
        room.views[0].set_input(0, CellRef::new(4, 0), "=SUM(Table1[2])");
        room.sync();
        assert_eq!(room.views[1].cell_info(0, CellRef::new(0, 0)).table.map(|t| t.name).as_deref(), Some("Table1"));
        assert_eq!(room.views[1].cell_info(0, CellRef::new(4, 0)).display, "3");
        room.views[1].rename_table("Table1", "Sales").unwrap();
        room.sync();
        assert_eq!(room.views[0].cell_info(0, CellRef::new(4, 0)).input, "=SUM(Sales[2])");
        assert_eq!(room.views[0].cell_info(0, CellRef::new(4, 0)).display, "3");
        room.agree();
        let a = room.views[0].save().unwrap();
        let b = room.views[1].save().unwrap();
        assert_eq!(part(&a, "xl/tables/table1.xml"), part(&b, "xl/tables/table1.xml"));
    }

    #[test]
    fn undo_after_another_copys_change() {
        let mut room = Room::new(&book(), 2);
        room.views[0].set_input(0, CellRef::new(1, 0), "mine");
        room.sync();
        room.views[1].set_input(0, CellRef::new(1, 1), "theirs");
        room.sync();
        assert!(room.views[0].undo());
        room.sync();
        assert_eq!(room.views[0].sheets()[0].value(CellRef::new(1, 0)), &Value::Empty);
        assert_eq!(room.views[1].sheets()[0].value(CellRef::new(1, 0)), &Value::Empty);
        assert_eq!(room.views[1].sheets()[0].value(CellRef::new(1, 1)), &Value::Text("theirs".into()));
        room.agree();
    }

    #[test]
    fn a_formulas_result_doesnt_decide_a_conflict() {
        let mut room = Room::new(&book(), 2);
        room.views[0].set_input(0, CellRef::new(0, 2), "=A1*2");
        room.sync();
        // Copy 0 changes what the formula reads while copy 1 replaces the formula; copy 0's
        // result was worked out from its own pending change when copy 1's arrives.
        room.views[0].set_input(0, CellRef::new(0, 0), "5");
        room.views[1].set_input(0, CellRef::new(0, 2), "7");
        room.send(1);
        room.send(0);
        room.deliver();
        room.agree();
        assert_eq!(room.views[0].sheets()[0].value(CellRef::new(0, 2)), &Value::Number(7.0));
        assert_eq!(room.views[0].sheets()[0].value(CellRef::new(0, 0)), &Value::Number(5.0));
    }

    #[test]
    fn collaborative_formatting_preserves_inline_string_flag() {
        let blank = SheetsView::blank(office_core::Kind::Sheets).save().unwrap();
        let mut pkg = office_core::opc::Package::read(&blank).unwrap();
        let sheet_xml = String::from_utf8(pkg.part("xl/worksheets/sheet1.xml").unwrap().to_vec()).unwrap();
        let row = r#"<sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>hello</t></is></c></row></sheetData>"#;
        let patched = sheet_xml.replace("<sheetData/>", row).replace("<sheetData></sheetData>", row);
        assert_ne!(patched, sheet_xml);
        pkg.replace("xl/worksheets/sheet1.xml", patched.into_bytes()).unwrap();
        let bytes = pkg.to_bytes().unwrap();

        let mut room = Room::new(&bytes, 2);
        let a1 = Range { start: CellRef::new(0, 0), end: CellRef::new(0, 0) };
        room.views[0].format(0, a1, &FormatPatch { bold: Some(true), ..Default::default() });
        room.sync();
        room.agree();
        for (i, v) in room.views.iter_mut().enumerate() {
            assert!(v.sheets()[0].cell(CellRef::new(0, 0)).unwrap().inline_str.0, "copy {i} lost inline_str");
            let saved = v.save().unwrap();
            let xml =
                String::from_utf8(office_core::opc::Package::read(&saved).unwrap().part("xl/worksheets/sheet1.xml").unwrap().to_vec())
                    .unwrap();
            assert!(xml.contains(r#"t="inlineStr""#), "copy {i} saved non-inline XML: {xml}");
        }
    }

    #[test]
    fn lightweight_presentation_and_sheet_steps_sync_and_undo_across_peers() {
        use crate::rules::ValidationSpec;
        let mut room = Room::new(&book(), 2);

        // Column width, row height (existing and empty rows), sheet size, validation, merge (empty and clearing).
        room.views[0].set_column_width(0, 0, Some(160.0));
        room.views[0].set_row_height(0, 0, Some(34.0));
        room.views[0].set_row_height(0, 10, Some(28.0));
        room.views[0].set_sheet_size(0, 120, 15);
        room.views[0]
            .set_validation(
                0,
                Range::parse("C1:C3").unwrap(),
                &ValidationSpec { kind: "list".into(), value1: "A, B".into(), ..Default::default() },
            )
            .unwrap();
        room.views[0].toggle_merge(0, Range::parse("A1:B1").unwrap());
        room.sync();
        room.agree();
        assert!((room.views[1].grid(0).width(0) - 160.0).abs() <= 1.0);
        assert!((room.views[1].grid(0).height(0) - 34.0).abs() <= 1.0);
        assert!((room.views[1].grid(0).height(10) - 28.0).abs() <= 1.0);
        assert_eq!(room.views[1].sheets()[0].size, Some((120, 15)));
        assert!(room.views[1].validation_spec(0, CellRef::parse("C2").unwrap()).is_some());
        assert_eq!(room.views[1].sheets()[0].merges, vec![Range::parse("A1:B1").unwrap()]);
        assert_eq!(room.views[1].sheets()[0].value(CellRef::parse("B1").unwrap()), &Value::Empty);

        // Concurrent column resize and cell edit on the same sheet both survive without conflict.
        room.views[0].set_column_width(0, 2, Some(130.0));
        room.views[1].set_input(0, CellRef::parse("A3").unwrap(), "concurrent");
        room.sync();
        room.agree();
        assert!((room.views[1].grid(0).width(2) - 130.0).abs() <= 1.0);
        assert_eq!(room.views[0].sheets()[0].value(CellRef::parse("A3").unwrap()), &Value::Text("concurrent".into()));

        // Concurrent row resize on an absent row and cell input in that row both survive.
        room.views[0].set_row_height(0, 20, Some(42.0));
        room.views[1].set_input(0, CellRef::new(20, 0), "in-row-20");
        room.sync();
        room.agree();
        assert!((room.views[1].grid(0).height(20) - 42.0).abs() <= 1.0);
        assert_eq!(room.views[0].sheets()[0].value(CellRef::new(20, 0)), &Value::Text("in-row-20".into()));

        // Sheet add, move, rename, delete, and undo sync cleanly across peers.
        room.views[0].add_sheet();
        room.views[0].set_input(1, CellRef::new(0, 0), "tab2");
        room.views[0].move_sheet(1, 0);
        room.views[0].rename_sheet(0, "First");
        room.sync();
        room.agree();
        assert_eq!(room.views[1].sheets()[0].name, "First");
        assert_eq!(room.views[1].sheets()[0].value(CellRef::new(0, 0)), &Value::Text("tab2".into()));

        room.views[0].delete_sheet(0);
        room.sync();
        room.agree();
        assert_eq!(room.views[1].sheets().len(), 1);
        assert!(room.views[0].undo());
        room.sync();
        room.agree();
        assert_eq!(room.views[1].sheets().len(), 2);
        assert_eq!(room.views[1].sheets()[0].name, "First");
        assert_eq!(room.views[1].sheets()[0].value(CellRef::new(0, 0)), &Value::Text("tab2".into()));
    }

    #[test]
    fn concurrent_sheet_rename_and_formula_reference_never_produce_silent_ref_error() {
        let two_sheet_book = || {
            let mut v = SheetsView::blank(office_core::model::Kind::Sheets);
            v.sheets_mut()[0].set(CellRef::new(0, 0), Value::Number(10.0));
            v.add_sheet();
            v.save().unwrap()
        };
        let bytes = two_sheet_book();

        // Order 1: Peer A's `=Sheet1!A1` on Sheet2 arrives first, Peer B's rename `Sheet1 -> New` second.
        let mut room = Room::new(&bytes, 2);
        room.views[0].set_input(1, CellRef::new(0, 0), "=Sheet1!A1");
        room.views[1].rename_sheet(0, "New");
        room.send(0);
        room.send(1);
        room.sync();
        room.agree();
        assert_eq!(room.views[0].sheets()[0].name, "Sheet1");
        assert_eq!(room.views[0].sheets()[1].value(CellRef::new(0, 0)), &Value::Number(10.0));
        assert_eq!(room.views[1].sheets()[1].value(CellRef::new(0, 0)), &Value::Number(10.0));
        assert_eq!(room.views[0].collab_lost(), json!([]));
        let lost_b = room.views[1].collab_lost();
        assert_eq!(lost_b.as_array().unwrap().len(), 1);
        assert_eq!(lost_b[0]["what"], "sheet");
        assert_eq!(lost_b[0]["sheet"], "Sheet1");
        // Peer A can still undo cleanly.
        assert!(room.views[0].undo());
        room.sync();
        room.agree();
        assert_eq!(room.views[1].sheets()[1].cell(CellRef::new(0, 0)), None);

        // Order 2: Peer B's rename `Sheet1 -> New` arrives first, Peer A's `=Sheet1!A1` second.
        let mut room = Room::new(&bytes, 2);
        room.views[0].set_input(1, CellRef::new(0, 0), "=Sheet1!A1");
        room.views[1].rename_sheet(0, "New");
        room.send(1);
        room.send(0);
        room.sync();
        room.agree();
        assert_eq!(room.views[0].sheets()[0].name, "New");
        // The formula goes by the new name.
        assert_eq!(crate::formula(&room.views[1].doc, 1, CellRef::new(0, 0)).as_deref(), Some("New!A1"));
        assert_eq!(room.views[0].sheets()[1].value(CellRef::new(0, 0)), &Value::Number(10.0));
        assert_eq!(room.views[1].sheets()[1].value(CellRef::new(0, 0)), &Value::Number(10.0));
        assert_eq!((room.views[0].collab_lost(), room.views[1].collab_lost()), (json!([]), json!([])));

        // Unrelated concurrent edits on Sheet2 still merge with a rename of Sheet1 in both orders.
        for rename_first in [false, true] {
            let mut room = Room::new(&bytes, 2);
            room.views[0].set_input(1, CellRef::new(0, 0), "plain note");
            room.views[1].rename_sheet(0, "New");
            if rename_first {
                room.send(1);
                room.send(0);
            } else {
                room.send(0);
                room.send(1);
            }
            room.sync();
            room.agree();
            assert_eq!(room.views[0].sheets()[0].name, "New");
            assert_eq!(room.views[0].sheets()[1].value(CellRef::new(0, 0)), &Value::Text("plain note".into()));
            assert_eq!(room.views[0].collab_lost(), json!([]));
            assert_eq!(room.views[1].collab_lost(), json!([]));
        }
    }

    #[test]
    fn shared_rename_undo_redo_and_recovery_preserve_formula_references() {
        use office_engine::collab::JournalTake;
        let mut init = SheetsView::blank(office_core::model::Kind::Sheets);
        init.sheets_mut()[0].set(CellRef::new(0, 0), Value::Number(10.0));
        init.add_sheet();
        let bytes = init.save().unwrap();

        // Undo of a rename is rejected if another peer added a reference to the new sheet name.
        let mut room = Room::new(&bytes, 2);
        room.views[1].rename_sheet(0, "New");
        room.sync();
        room.views[0].set_input(1, CellRef::new(0, 0), "=New!A1");
        room.sync();
        assert!(!room.views[1].undo());
        room.sync();
        room.agree();
        assert_eq!(room.views[0].sheets()[0].name, "New");
        assert_eq!(room.views[0].sheets()[1].value(CellRef::new(0, 0)), &Value::Number(10.0));
        assert_eq!(room.views[1].sheets()[1].value(CellRef::new(0, 0)), &Value::Number(10.0));

        // Redo of an undone rename is rejected if another peer added a reference to the old name.
        let mut room = Room::new(&bytes, 2);
        room.views[1].rename_sheet(0, "New");
        room.sync();
        assert!(room.views[1].undo());
        room.sync();
        room.agree();
        assert_eq!(room.views[0].sheets()[0].name, "Sheet1");
        room.views[0].set_input(1, CellRef::new(0, 0), "=Sheet1!A1");
        room.sync();
        assert!(!room.views[1].redo());
        room.sync();
        room.agree();
        assert_eq!(room.views[0].sheets()[0].name, "Sheet1");
        assert_eq!(room.views[0].sheets()[1].value(CellRef::new(0, 0)), &Value::Number(10.0));

        // Crash recovery replays formula entry, rename, and undo consistently without #REF!.
        let mut live = SheetsView::open(&bytes, "Book.xlsx").unwrap();
        let mut recovered = SheetsView::open(&bytes, "Book.xlsx").unwrap();
        live.recovery_start();
        live.set_input(1, CellRef::new(0, 0), "=Sheet1!A1");
        live.rename_sheet(0, "New");
        match live.recovery_take() {
            JournalTake::Delta(op) => assert!(recovered.recovery_apply(&op)),
            _ => panic!("expected WAL delta"),
        }
        assert_eq!(recovered.sheets()[0].name, "New");
        assert_eq!(recovered.cell_info(1, CellRef::new(0, 0)).input, "=New!A1");
        assert_eq!(recovered.sheets()[1].value(CellRef::new(0, 0)), &Value::Number(10.0));

        assert!(live.undo());
        match live.recovery_take() {
            JournalTake::Delta(op) => assert!(recovered.recovery_apply(&op)),
            _ => panic!("expected WAL delta on undo"),
        }
        assert_eq!(recovered.sheets()[0].name, "Sheet1");
        assert_eq!(recovered.cell_info(1, CellRef::new(0, 0)).input, "=Sheet1!A1");
        assert_eq!(recovered.sheets()[1].value(CellRef::new(0, 0)), &Value::Number(10.0));
    }

    /// Copy 0 is a person's and copy 1 an agent's, in a workbook of these rows.
    fn with_agent(rows: &[&[&str]]) -> Room {
        let mut v = SheetsView::blank(office_core::model::Kind::Sheets);
        for (r, row) in rows.iter().enumerate() {
            for (c, text) in row.iter().enumerate() {
                v.set_input(0, CellRef::new(r as u32, c as u32), text);
            }
        }
        let mut room = Room::new(&v.save().unwrap(), 2);
        room.views[0].collab_watch("c1");
        room
    }

    fn undo_agent(room: &mut Room) -> (bool, u64) {
        let r = room.views[0].collab_undo("c1", 0, false);
        room.sync();
        room.agree();
        (r.changed > 0, r.kept as u64)
    }

    /// What's typed in each cell of a sheet, like `A1=2 B1=A1*2`.
    fn inputs(v: &SheetsView, sheet: usize) -> String {
        let s = &v.sheets()[sheet];
        let cells = s.rows.iter().flat_map(|r| r.cells.iter().map(move |c| (CellRef::new(r.index, c.col), c)));
        cells
            .filter_map(|(at, c)| match (crate::formula(&v.doc, sheet, at), &c.value) {
                (Some(f), _) => Some(format!("{at}=={f}")),
                (None, Value::Empty) => None,
                (None, Value::Number(n)) => Some(format!("{at}={n}")),
                (None, Value::Text(t)) => Some(format!("{at}={t}")),
                (None, other) => Some(format!("{at}={other:?}")),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn at(s: &str) -> CellRef {
        Range::parse(s).unwrap().start
    }

    fn set(room: &mut Room, i: usize, cell: &str, text: &str) {
        room.views[i].set_input(0, at(cell), text);
        room.sync();
    }

    #[test]
    fn undoing_an_agents_cells_keeps_the_persons() {
        let mut room = with_agent(&[&["2", "a"]]);
        set(&mut room, 1, "A1", "3");
        set(&mut room, 1, "B1", "agent");
        set(&mut room, 1, "C1", "=A1*2");
        // Over the agent's, and bold on another cell of the agent's.
        set(&mut room, 0, "B1", "mine");
        room.views[0].format(0, Range::parse("C1").unwrap(), &FormatPatch { bold: Some(true), ..Default::default() });
        set(&mut room, 0, "D1", "=A1+1");
        assert_eq!(undo_agent(&mut room), (true, 0));
        assert_eq!(inputs(&room.views[0], 0), "A1=2 B1=mine D1==A1+1");
        assert!(crate::format_of(&room.views[0].doc, 0, at("C1")).font.bold);
        assert_eq!(room.views[0].cell_info(0, at("D1")).display, "3", "formulas are worked out again");
        assert_eq!(undo_agent(&mut room), (false, 0));
        assert!(room.views[0].undo());
        room.sync();
        room.agree();
        assert_eq!(inputs(&room.views[0], 0), "A1=3 B1=mine C1==A1*2 D1==A1+1");
        assert_eq!(undo_agent(&mut room), (true, 0));
        assert_eq!(inputs(&room.views[0], 0), "A1=2 B1=mine D1==A1+1");
    }

    #[test]
    fn a_sheet_an_agent_renamed_or_deleted_is_back() {
        let mut room = with_agent(&[&["1"]]);
        room.views[0].add_sheet();
        room.sync();
        room.views[0].set_input(1, at("A1"), "=Sheet1!A1");
        room.sync();
        room.views[1].rename_sheet(0, "Budget");
        room.sync();
        room.views[0].set_input(1, at("A2"), "=Budget!A1*2");
        room.sync();
        assert_eq!(undo_agent(&mut room), (true, 0));
        assert_eq!(inputs(&room.views[0], 1), "A1==Sheet1!A1 A2==Sheet1!A1*2");
        room.views[1].delete_sheet(1);
        room.sync();
        set(&mut room, 0, "B1", "mine");
        assert_eq!(undo_agent(&mut room), (true, 0));
        assert_eq!(inputs(&room.views[0], 0), "A1=1 B1=mine");
        assert_eq!(inputs(&room.views[0], 1), "A1==Sheet1!A1 A2==Sheet1!A1*2");
    }

    /// How many random rounds to go through: more with `ROUNDS`, to look for rare cases.
    fn rounds() -> u32 {
        std::env::var("ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(400)
    }

    /// The same with sheets: added, renamed, moved and deleted by both, and formulas of the
    /// person's that read them, which have to come to what they did.
    #[test]
    fn random_sheet_changes_keep_the_persons_formulas() {
        each_case(0..rounds(), |round| {
            let mut seed = (round + 1).wrapping_mul(0x9e37_79b9);
            let mut random = |n: u32| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                (seed >> 16) % n
            };
            let mut room = with_agent(&[&["1"], &["2"]]);
            room.views[0].add_sheet();
            room.sync();
            room.views[0].set_input(1, at("A1"), "20");
            room.sync();
            for step in 0..12 {
                let who = random(2) as usize;
                let v = &mut room.views[who];
                let n = v.sheets().len() as u32;
                let sheet = random(n) as usize;
                match random(8) {
                    0 if n < 6 => v.add_sheet(),
                    1 => v.rename_sheet(sheet, ["Budget", "Sheet1", "Sheet2", "Costs"][random(4) as usize]),
                    2 => v.move_sheet(sheet, random(n) as usize),
                    3 if n > 1 && who == 1 => v.delete_sheet(sheet),
                    4 if who == 1 => v.shift_rows(sheet, random(3), 1),
                    5 | 6 if who == 0 => {
                        let from = quote_sheet(&v.sheets()[random(n) as usize].name.clone());
                        let row = random(3) + 1;
                        v.set_input(sheet, CellRef::new(5 + step, 3), &format!("={from}!A{row}*100+{step}"));
                    }
                    7 if step % 2 == 0 => v.hide_sheet(sheet, random(2) == 0),
                    _ => v.set_input(sheet, CellRef::new(random(3), 0), &format!("{}", 100 * who as u32 + step)),
                }
                room.sync();
            }
            // Each formula by the step it was written in, and whether it reads what it says.
            let formulas = |v: &SheetsView| -> HashMap<u32, bool> {
                let cells = v.sheets().iter().flat_map(|s| s.rows.iter().flat_map(|r| r.cells.iter()));
                cells
                    .filter_map(|c| {
                        let f = c.formula.as_deref()?;
                        let works = !f.contains("#REF!") && !matches!(c.value, Value::Error(_));
                        Some((f.rsplit_once("*100+")?.1.parse().ok()?, works))
                    })
                    .collect()
            };
            let before = formulas(&room.views[0]);
            let whole = room.normalized(0);
            let (changed, _) = undo_agent(&mut room);
            let after = formulas(&room.views[0]);
            for (step, works) in before {
                assert!(after.get(&step).is_some_and(|w| *w || !works), "round {round}: the formula of step {step} is gone or broken");
            }
            if changed {
                // Refused when a sheet's name coming back would leave a formula reading nothing.
                let undone = room.agree();
                let back = room.views[0].undo();
                let stays = room.views[0].undo_stays();
                room.sync();
                match (back, stays) {
                    (true, Stays::Nothing) => assert_eq!(room.agree(), whole, "round {round}"),
                    // It goes on to the person's own change before it.
                    (true, _) => _ = room.agree(),
                    (false, _) => assert_eq!(room.agree(), undone, "round {round}"),
                }
            }
        });
    }

    /// Five items down column A, on two copies.
    fn items() -> Room {
        let mut v = SheetsView::blank(office_core::model::Kind::Sheets);
        for r in 0..5 {
            v.set_input(0, CellRef::new(r, 0), &format!("item{}", r + 1));
        }
        Room::new(&v.save().unwrap(), 2)
    }

    /// What a cell of the first sheet says, a formula as its text.
    fn says(v: &SheetsView, cell: &str) -> String {
        match (crate::formula(&v.doc, 0, at(cell)), v.sheets()[0].value(at(cell))) {
            (Some(f), _) => format!("={f}"),
            (None, Value::Text(t)) => t.to_string(),
            (None, Value::Empty) => String::new(),
            (None, other) => format!("{other:?}"),
        }
    }

    /// Deleted rows (or columns, with everything the other way around) come back around heights, widths and
    /// merges someone changed since: whichever the relay puts first, it's as if they never went.
    #[test]
    fn deleted_rows_come_back_around_what_someone_changed() {
        type Edit = fn(&mut SheetsView, bool);
        fn merge(v: &mut SheetsView, rows: bool, range: &str) {
            v.toggle_merge(0, turned(rows, range));
        }
        fn deleted(rows: bool, edit: impl FnOnce(&mut SheetsView)) -> Room {
            let mut v = SheetsView::blank(office_core::model::Kind::Sheets);
            for n in 1..6 {
                v.set_input(0, turned(rows, &format!("A{n}")).start, &format!("item{n}"));
            }
            for range in ["E1:E4", "F3:F4"] {
                merge(&mut v, rows, range);
            }
            v.set_row_height(0, 1, Some(40.0));
            v.set_row_height(0, 4, Some(30.0));
            v.set_column_width(0, 1, Some(150.0));
            // It goes and comes back with the rows.
            let rule = crate::rules::RuleSpec {
                range: turned(rows, "A2:A3").to_string(),
                kind: "expression".into(),
                value1: "1=1".into(),
                fill: Some("FF0000".into()),
                ..Default::default()
            };
            v.set_conditional(0, None, &rule).unwrap();
            edit(&mut v);
            Room::new(&v.save().unwrap(), 2)
        }
        let look = |v: &SheetsView| {
            let s = &v.sheets()[0];
            let cells: Vec<_> = s.rows.iter().flat_map(|r| r.cells.iter().map(|c| (r.index, c.col, c.value.clone()))).collect();
            let heights: Vec<_> = (0..12).map(|r| crate::row_height(&v.doc, 0, r)).collect();
            let hides = |e: &Element| e.attr("hidden") == Some("1");
            let n = |c: &Element, k: &str| c.attr(k).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
            let cols: Vec<&Element> = s.origin.get().and_then(|o| o.child(ns::X, "cols")).into_iter().flat_map(Element::elements).collect();
            let hidden = |c: u32| cols.iter().any(|e| hides(e) && (n(e, "min")..=n(e, "max")).contains(&(c + 1)));
            let widths: Vec<_> = (0..12).map(|c| (crate::column_width(&v.doc, 0, c), hidden(c))).collect();
            let mut merges: Vec<_> = s.merges.iter().map(Range::to_string).collect();
            merges.sort();
            let rules = s.origin.get().into_iter().flat_map(|o| o.elements()).filter(|e| e.local == "conditionalFormatting");
            let rules: Vec<_> = rules.map(|e| e.attr("sqref").map(str::to_string)).collect();
            (cells.into_iter().filter(|c| c.2 != Value::Empty).collect::<Vec<_>>(), heights, widths, merges, rules)
        };
        // Items 2 and 3 are gone. What someone does then, and the same where nothing went.
        let kept: [(&str, Edit, Edit); 9] = [
            (
                "a height below",
                |v, _| v.set_row_height(0, 2, Some(60.0)),
                |v, rows| v.set_row_height(0, if rows { 4 } else { 2 }, Some(60.0)),
            ),
            ("a height above", |v, _| v.set_row_height(0, 0, Some(60.0)), |v, _| v.set_row_height(0, 0, Some(60.0))),
            (
                "an empty row's",
                |v, _| v.set_row_height(0, 7, Some(60.0)),
                |v, rows| v.set_row_height(0, if rows { 9 } else { 7 }, Some(60.0)),
            ),
            (
                "a width",
                |v, _| v.set_column_width(0, 2, Some(200.0)),
                |v, rows| v.set_column_width(0, if rows { 2 } else { 4 }, Some(200.0)),
            ),
            (
                "columns hidden on both sides",
                |v, _| v.hide_lines(0, false, 0..=1, true).unwrap(),
                |v, rows| {
                    v.hide_lines(0, false, 0..=0, true).unwrap();
                    v.hide_lines(0, false, if rows { 1..=1 } else { 3..=3 }, true).unwrap();
                },
            ),
            ("a merge below", |v, rows| merge(v, rows, "A3:B3"), |v, rows| merge(v, rows, "A5:B5")),
            ("a merge across", |v, rows| merge(v, rows, "D1:D2"), |v, rows| merge(v, rows, "D1:D4")),
            ("a merge apart", |v, rows| merge(v, rows, "E1"), |v, rows| merge(v, rows, "E1")),
            (
                "all of it",
                |v, rows| {
                    v.set_row_height(0, 0, Some(60.0));
                    v.set_column_width(0, 0, Some(200.0));
                    merge(v, rows, "A3:B3");
                    v.set_input(0, turned(rows, "C2").start, "x");
                },
                |v, rows| {
                    v.set_row_height(0, 0, Some(60.0));
                    v.set_column_width(0, 0, Some(200.0));
                    merge(v, rows, "A5:B5");
                    v.set_input(0, turned(rows, "C4").start, "x");
                },
            ),
        ];
        let delete = |v: &mut SheetsView, rows: bool| if rows { v.shift_rows(0, 1, -2) } else { v.shift_cols(0, 1, -2) };
        for rows in [true, false] {
            for (what, edit, whole) in kept {
                let want = look(&deleted(rows, |v| whole(v, rows)).views[0]);
                for order in ["seen", "theirs first", "undo first"] {
                    let what = format!("{what}, {order}, rows {rows}");
                    let mut room = deleted(rows, |_| {});
                    delete(&mut room.views[1], rows);
                    room.sync();
                    edit(&mut room.views[0], rows);
                    if order == "seen" {
                        room.sync();
                    }
                    let before = look(&room.views[1]);
                    assert!(room.views[1].undo(), "{what}");
                    assert_eq!(room.views[1].undo_stays(), Stays::Nothing, "{what}");
                    room.send(usize::from(order == "undo first"));
                    room.sync();
                    room.agree();
                    for v in &room.views {
                        assert_eq!(v.collab_lost(), json!([]), "{what}");
                        assert_eq!(look(v), want, "{what}");
                    }
                    assert_eq!(look(&SheetsView::open(&room.views[0].save().unwrap(), "Book.xlsx").unwrap()), want, "{what}, saved");
                    if order == "seen" {
                        assert!(room.views[1].redo(), "{what}");
                        room.sync();
                        room.agree();
                        assert_eq!(look(&room.views[0]), before, "{what}, redone");
                    }
                }
            }
            // Under merged cells, something would be hidden.
            let refused: [(&str, Edit); 2] = [
                ("a merge over what comes back", |v, rows| merge(v, rows, "A1:A2")),
                ("a value under a merge that comes back", |v, rows| v.set_input(0, turned(rows, "F2").start, "x")),
            ];
            for (what, edit) in refused {
                for seen in [true, false] {
                    let what = format!("{what}, seen {seen}, rows {rows}");
                    let mut room = deleted(rows, |_| {});
                    delete(&mut room.views[1], rows);
                    room.sync();
                    edit(&mut room.views[0], rows);
                    let theirs = look(&room.views[0]);
                    if seen {
                        room.sync();
                    }
                    assert_eq!(room.views[1].undo(), !seen, "{what}");
                    assert_eq!(room.views[1].undo_stays(), if seen { Stays::All } else { Stays::Nothing }, "{what}");
                    room.send(0);
                    room.sync();
                    room.agree();
                    assert_eq!(look(&room.views[1]), theirs, "{what}");
                    assert_eq!(room.views[1].collab_lost().as_array().unwrap().len(), usize::from(!seen), "{what}");
                }
            }
        }
    }

    /// A range, or with columns the one that's to them what it is to rows.
    fn turned(rows: bool, range: &str) -> Range {
        let r = Range::parse(range).unwrap();
        let turn = |c: CellRef| if rows { c } else { CellRef::new(c.col, c.row) };
        Range { start: turn(r.start), end: turn(r.end) }
    }

    /// Items as [`items`] has them, eight of them, a second sheet, and a name for each item.
    fn named_items(copies: usize) -> Room {
        named_items_along(true, copies)
    }

    /// The same down a column, or along a row.
    fn named_items_along(rows: bool, copies: usize) -> Room {
        let mut v = SheetsView::blank(office_core::model::Kind::Sheets);
        let at = |n: u32| if rows { CellRef::new(n, 0) } else { CellRef::new(0, n) };
        let fixed = |c: CellRef| format!("${}${}", c.to_string().trim_end_matches(|d: char| d.is_ascii_digit()), c.row + 1);
        for n in 0..8 {
            v.set_input(0, at(n), &format!("item{}", n + 1));
        }
        v.add_sheet();
        let mut pkg = Package::read(&v.save().unwrap()).unwrap();
        let book = String::from_utf8(pkg.part("xl/workbook.xml").unwrap().to_vec()).unwrap();
        let names: String = (0..8)
            .map(|n| format!(r#"<definedName name="n_item{}">Sheet1!{}</definedName>"#, n + 1, fixed(at(n))))
            .collect::<Vec<_>>()
            .concat();
        assert!(!book.contains("<definedNames"));
        let book = book.replacen("</sheets>", &format!("</sheets><definedNames>{names}</definedNames>"), 1);
        pkg.replace("xl/workbook.xml", book.into_bytes()).unwrap();
        Room::new(&pkg.to_bytes().unwrap(), copies)
    }

    /// What someone can put on an item (the `n`th, in row `row`) that says which it's for.
    const KINDS: [&str; 10] = ["note", "formula", "far formula", "rule", "far rule", "list", "merge", "height", "chart", "far chart"];

    fn put_on_item(v: &mut SheetsView, kind: &str, row: u32, n: u32) {
        use crate::rules::{RuleSpec, ValidationSpec};
        use crate::view::charts::ChartPatch;
        let item = CellRef::new(row, 0);
        let one = |at: CellRef| Range { start: at, end: at };
        let rule = |value: String, range: &str| RuleSpec {
            range: range.into(),
            kind: "expression".into(),
            value1: value,
            fill: Some("FF0000".into()),
            ..Default::default()
        };
        match kind {
            "note" => v.set_input(0, CellRef::new(row, 8), &format!("by item{n}")),
            "formula" => v.set_input(0, CellRef::new(20 + n, 9), &format!("={item}&\"|item{n}\"")),
            "far formula" => v.set_input(1, CellRef::new(20 + n, 9), &format!("=Sheet1!{item}&\"|item{n}\"")),
            "rule" => v.set_conditional(0, None, &rule(format!("=${item}=\"item{n}\""), &item.to_string())).unwrap(),
            "far rule" => v.set_conditional(1, None, &rule(format!("=Sheet1!$A${}=\"item{n}\"", row + 1), "B2:B9")).unwrap(),
            "list" => {
                let list = ValidationSpec { kind: "custom".into(), value1: format!("={item}=\"item{n}\""), ..Default::default() };
                v.set_validation(0, one(item), &list).unwrap();
            }
            "merge" => v.toggle_merge(0, Range { start: CellRef::new(row, 20), end: CellRef::new(row, 20 + n) }),
            "height" => v.set_row_height(0, row, Some(f64::from(100 + 4 * n))),
            "chart" | "far chart" => {
                let sheet = usize::from(kind == "far chart");
                let chart = v.add_chart(sheet, one(CellRef::new(30, 30)), office_core::model::ChartKind::Column);
                let range = format!("Sheet1!A{0}:A{0}", row + 1);
                if let Some(chart) = chart {
                    v.set_chart(sheet, chart, &ChartPatch { range: Some(range), title: Some(format!("item{n}")), ..Default::default() });
                }
            }
            _ => unreachable!("{kind}"),
        }
    }

    /// The row and number of each item down column A. Not a formula that shows one: that shows
    /// something else once what it reads changes, or it's undone.
    fn items_in(v: &SheetsView) -> Vec<(u32, u32)> {
        let item = |c: &SheetCell| match &c.value {
            Value::Text(t) if c.col == 0 && c.formula.is_none() && !c.spilled.yes() => t.strip_prefix("item")?.parse().ok(),
            _ => None,
        };
        v.sheets()[0].rows.iter().filter_map(|r| Some((r.index, item(r.cells.first()?)?))).collect()
    }

    /// Each thing [`put_on_item`] put somewhere: what it's on and the item it's for. A reference to
    /// something deleted is on `#REF!`.
    fn on_items(v: &SheetsView) -> Vec<(String, Option<String>, String)> {
        let row_says = |row: u32| {
            let says = |c: &SheetCell| if let Value::Text(t) = &c.value { Some(t.to_string()) } else { None };
            v.sheets()[0].rows.iter().find(|r| r.index == row)?.cells.iter().filter_map(says).find(|t| t.starts_with("item"))
        };
        let row_of = |f: &str| {
            if f.contains("#REF!") {
                return Some(u32::MAX);
            }
            let f = f.rsplit('!').next()?.replace('$', "");
            let digits: String = f.trim_start_matches(|c: char| c.is_ascii_alphabetic()).chars().take_while(char::is_ascii_digit).collect();
            digits.parse::<u32>().ok().map(|r| r - 1)
        };
        let quoted = |f: &str| f.split('"').nth(1).unwrap_or("").to_string();
        let mut out = Vec::new();
        let mut put = |kind: &str, row: Option<u32>, item: String| {
            let on = if row == Some(u32::MAX) { Some("#REF!".to_string()) } else { row.and_then(row_says) };
            out.push((kind.to_string(), on, item));
        };
        for (i, s) in v.sheets().iter().enumerate() {
            for r in &s.rows {
                for c in &r.cells {
                    if let (0, Value::Text(t)) = (i, &c.value) {
                        if let Some(item) = t.strip_prefix("by ") {
                            put("note", Some(r.index), item.to_string());
                        }
                    }
                    if let Some(f) = c.formula.as_deref().filter(|f| f.contains("|item")) {
                        put("formula", row_of(f), quoted(f).replace('|', ""));
                    }
                }
                if let Some(ht) = r.origin.get().and_then(|o| o.attr("ht")).and_then(|h| h.parse::<f64>().ok()) {
                    put("height", Some(r.index), format!("item{}", ((ht * 96.0 / 72.0 - 100.0) / 4.0).round()));
                }
            }
            for m in &s.merges {
                put("merge", Some(m.start.row), format!("item{}", m.end.col - m.start.col));
            }
            for c in &s.charts {
                let title = c.title.clone().unwrap_or_default();
                for ser in &c.series {
                    put("chart", row_of(&ser.values), title.clone());
                }
            }
            for e in s.origin.get().into_iter().flat_map(|o| o.elements()) {
                let rules: Vec<(&Element, &Element)> = match e.local.as_str() {
                    "conditionalFormatting" => e.elements().map(|r| (e, r)).collect(),
                    "dataValidations" => e.elements().map(|r| (r, r)).collect(),
                    _ => Vec::new(),
                };
                for (on, rule) in rules {
                    let Some(f) = rule.elements().find(|f| f.local.starts_with("formula")).map(Element::text) else { continue };
                    put("rule", row_of(&f), quoted(&f));
                    if i == 0 {
                        put("rule's cells", on.attr("sqref").and_then(|r| row_of(r.split(':').next()?)), quoted(&f));
                    }
                }
            }
        }
        for n in crate::names(&v.doc) {
            if let Some(item) = n.name.strip_prefix("n_") {
                put("name", row_of(&n.formula), item.to_string());
            }
        }
        out
    }

    /// What's on another item than the one it's for, while that's still there. What was put on a row as
    /// someone deleted it refers to nothing, also when the row comes back: that shows. A name was there
    /// all along, and goes and comes back with the row.
    fn misplaced(v: &SheetsView) -> Vec<String> {
        // Where the items themselves are, down column A or along the first row, rather than a copy of a
        // name or a formula that shows it.
        let cells = || {
            let all = v.sheets()[0].rows.iter().flat_map(|r| r.cells.iter().map(move |c| (r.index, c)));
            all.filter(|(_, c)| c.formula.is_none() && !c.spilled.yes())
        };
        let item = |c: &SheetCell| matches!(&c.value, Value::Text(t) if t.starts_with("item"));
        let down = cells().any(|(row, c)| c.col == 0 && row > 0 && item(c));
        let there = |item: &str| {
            let placed = |row: u32, c: &SheetCell| if down { c.col == 0 } else { row == 0 };
            cells().any(|(row, c)| placed(row, c) && matches!(&c.value, Value::Text(t) if **t == *item))
        };
        let wrong = on_items(v)
            .into_iter()
            .filter(|(kind, on, item)| on.as_ref() != Some(item) && there(item) && (kind == "name" || on.as_deref() != Some("#REF!")));
        wrong.map(|(kind, on, item)| format!("the {kind} for {item} is on {on:?}")).collect()
    }

    /// Deleted rows come back between the ones they were between, whatever rows someone else puts in or
    /// deletes, also among those put in since, and what follows in one change goes where it was made.
    #[test]
    fn random_undo_of_deleted_rows_keeps_their_order() {
        each_case(0..rounds() * 2, |round| {
            let mut seed = (u64::from(round) + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut next = |n: u32| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed % u64::from(n)) as u32
            };
            let rows = next(2) == 0;
            let mut room = named_items_along(rows, 2);
            let place = |n: u32| if rows { CellRef::new(n, 0) } else { CellRef::new(0, n) };
            let shift = |v: &mut SheetsView, at, n| if rows { v.shift_rows(0, at, n) } else { v.shift_cols(0, at, n) };
            let mut said = format!("rows {rows}: ");
            for who in [1, 1, 1, 0, 0, 0] {
                let (at, n) = (next(9), 1 + i64::from(next(3)));
                match next(4) {
                    0 => {
                        said += &format!("{who} adds {n} at {at}; ");
                        shift(&mut room.views[who], at, n);
                    }
                    1 if who == 1 => {
                        said += &format!("1 types at {at}; ");
                        let on = says(&room.views[1], &place(at).to_string());
                        let beside = if rows { CellRef::new(at, 3) } else { CellRef::new(3, at) };
                        room.views[1].set_input(0, beside, &format!("by {on}"));
                    }
                    _ => {
                        said += &format!("{who} deletes {at}; ");
                        shift(&mut room.views[who], at, -1);
                    }
                }
                match next(3) {
                    0 => room.sync(),
                    1 => room.send(who),
                    _ => {}
                }
            }
            room.sync();
            let order = |v: &SheetsView| -> Vec<String> {
                (0..60).map(|n| says(v, &place(n).to_string())).filter(|t| t.starts_with("item")).collect()
            };
            let beside = |v: &SheetsView| -> Vec<String> {
                let at = |n: u32| if rows { CellRef::new(n, 3) } else { CellRef::new(3, n) };
                let notes = (0..60).map(|n| (says(v, &at(n).to_string()), says(v, &place(n).to_string())));
                notes
                    .filter(|(by, on)| by.starts_with("by item") && !on.is_empty() && by[3..] != **on)
                    .map(|(by, on)| format!("{by} on {on}"))
                    .collect()
            };
            assert_eq!(beside(&room.views[0]), Vec::<String>::new(), "round {round}: {said}");
            while room.views[1].undo() {}
            room.sync();
            room.agree();
            let after = order(&room.views[0]);
            assert!(after.is_sorted(), "round {round}: {said}{after:?}");
            if rows {
                assert_eq!(misplaced(&room.views[0]), Vec::<String>::new(), "round {round}: {said}");
            }
        });
    }

    /// A name made for one sheet stays that sheet's while someone else moves it, and goes when they delete it.
    #[test]
    fn a_sheets_own_name_follows_it() {
        let own = |sheet| crate::view::names::Name { name: "Own".into(), sheet: Some(sheet), refers: "7".into() };
        for delete in [false, true] {
            let mut room = Room::new(&book(), 2);
            room.views[0].add_sheet();
            room.sync();
            let last = room.views[0].sheets().len() - 1;
            room.views[0].set_name(None, Some(own(last)), last).unwrap();
            if delete {
                room.views[1].delete_sheet(last);
            } else {
                room.views[1].move_sheet(last, 0);
            }
            room.sync();
            let shown = |v: &SheetsView| v.names_shown().into_iter().filter(|n| n.name == "Own").collect::<Vec<_>>();
            for v in &room.views {
                assert_eq!(shown(v), if delete { vec![] } else { vec![own(0)] });
            }
            room.views[1].undo();
            room.sync();
            assert_eq!(shown(&room.views[0]), shown(&room.views[1]));
            if !delete {
                assert_eq!(shown(&room.views[0]), [own(last)]);
            }
        }
    }

    /// A crash log follows rows and columns past an undo, with empty rows in the file, and when some of what
    /// went with them is gone.
    #[test]
    fn a_crash_log_follows_rows_put_in_again() {
        let mut pkg = Package::read(&book()).unwrap();
        let sheet = String::from_utf8(pkg.part("xl/worksheets/sheet1.xml").unwrap().to_vec()).unwrap();
        let sheet = sheet.replacen("</sheetData>", r#"<row r="30"/><row r="31"><c r="C31"/></row></sheetData>"#, 1);
        pkg.replace("xl/worksheets/sheet1.xml", sheet.into_bytes()).unwrap();
        let bytes = pkg.to_bytes().unwrap();
        let (mut v, mut crashed) = (SheetsView::open(&bytes, "x").unwrap(), SheetsView::open(&bytes, "x").unwrap());
        let mut log = |v: &mut SheetsView| {
            let collab::JournalTake::Delta(log) = v.recovery_take() else { panic!("a log") };
            assert!(crashed.recovery_apply(&log));
            assert_eq!(json!(crashed.sent_sheets(crashed.sheets())), json!(v.sent_sheets(v.sheets())));
        };
        v.recovery_start();
        v.shift_cols(0, 0, 1);
        log(&mut v);
        assert!(v.undo());
        log(&mut v);
        v.shift_cols(0, 0, 1);
        log(&mut v);

        let mut room = named_items(2);
        room.views[0].rewrite_names(|_, _| "1".into());
        let mut room = Room::new(&room.views[0].save().unwrap(), 2);
        set_on(&mut room, 0, 1, "A3", "=Sheet1!A5");
        room.sync();
        room.views[0].shift_rows(0, 1, 1);
        room.sync();
        room.views[1].shift_rows(1, 2, -1);
        room.sync();
        let v = &mut room.views[0];
        v.collab_stop();
        let mut crashed = SheetsView::open(&v.save().unwrap(), "x").unwrap();
        v.recovery_start();
        assert!(v.undo());
        v.set_input(1, at("B1"), "typed");
        v.set_input(1, at("B2"), "more");
        let collab::JournalTake::Delta(log) = v.recovery_take() else { panic!("a log") };
        assert!(crashed.recovery_apply(&log));
        assert_eq!(crashed.cell_info(1, at("B1")).input, "typed");
        assert_eq!(crashed.cell_info(1, at("B2")).input, "more");
    }

    /// Undoing the deletion of all a sheet had, or all that someone's rows or columns since would have
    /// moved, brings it back where those put it, with what says where it is.
    #[test]
    fn what_was_deleted_comes_back_where_its_names_say() {
        // What each name refers to, when it's not the item it's for.
        let wrong = |v: &SheetsView| -> Vec<String> {
            let on = |n: &crate::DefinedName| match n.formula.rsplit_once('!') {
                Some((_, cell)) if !n.formula.contains('#') => says(v, &cell.replace('$', "")),
                _ => "#REF!".into(),
            };
            let names = crate::names(&v.doc).iter().filter_map(|n| Some((n.name.strip_prefix("n_")?.to_string(), on(n))));
            names.filter(|(item, on)| item != on).map(|(item, on)| format!("{item} on {on}")).collect()
        };
        for (rows, at, n) in [true, false].into_iter().flat_map(|r| [0, 1, 4, 7, 8].into_iter().flat_map(move |a| [(r, a, 2), (r, a, -1)]))
        {
            // One leaves something above, and the others have the change hold the whole workbook.
            for with in ["nothing", "above", "far rule", "far formula", "far chart"] {
                for sent in [false, true] {
                    let mut room = named_items_along(rows, 2);
                    let shift = |v: &mut SheetsView, rows, at, n| if rows { v.shift_rows(0, at, n) } else { v.shift_cols(0, at, n) };
                    match with {
                        "nothing" => {}
                        "above" => set(&mut room, 0, if rows { "B1" } else { "A2" }, "more"),
                        far => put_on_item(&mut room.views[0], far, if rows { 4 } else { 0 }, 5),
                    }
                    room.sync();
                    shift(&mut room.views[1], !rows, 0, -1);
                    if sent {
                        room.sync();
                    }
                    shift(&mut room.views[0], rows, at, n);
                    room.sync();
                    let undone = room.views[1].undo();
                    room.sync();
                    room.agree();
                    let what = format!("rows {rows}, {n} at {at}, {with}, sent {sent}");
                    let v = &room.views[1];
                    if with == "nothing" {
                        assert!(undone, "{what}");
                    }
                    if undone {
                        // All but the one someone deleted since.
                        let gone = if n < 0 && at < 8 { vec![format!("item{} on #REF!", at + 1)] } else { Vec::new() };
                        assert_eq!(wrong(v), gone, "{what}");
                        if rows {
                            assert_eq!(misplaced(v), Vec::<String>::new(), "{what}");
                        }
                    } else {
                        assert_eq!(v.undo_stays(), Stays::All, "{what}");
                    }
                }
            }
        }
    }

    /// Someone's rows past the last one used change nothing on the sheet, so rows that were deleted, or put in
    /// and taken out, come back beside them. Names, formulas on another sheet and a table are then as if the
    /// rows had never gone, whichever comes first.
    #[test]
    fn what_goes_with_rows_put_back_is_on_them_past_someone_elses() {
        fn shift(v: &mut SheetsView, rows: bool, at: u32, n: i64) {
            if rows {
                v.shift_rows(0, at, n);
            } else {
                v.shift_cols(0, at, n);
            }
        }
        fn about(v: &SheetsView) -> (Vec<crate::DefinedName>, Vec<String>, Vec<Vec<u8>>) {
            let far = v.sheets()[1].rows.iter().flat_map(|r| &r.cells);
            (crate::names(&v.doc).to_vec(), far.filter_map(|c| c.formula.as_deref().cloned()).collect(), tables(v))
        }
        let open = |rows: bool| {
            let mut room = named_items_along(rows, 2);
            for n in 0..8 {
                let item = if rows { CellRef::new(n, 0) } else { CellRef::new(0, n) };
                room.views[0].set_input(1, CellRef::new(n, 3), &format!("=Sheet1!{item}"));
            }
            room.views[0].create_table(0, Range::parse(if rows { "A1:A8" } else { "A1:H2" }).unwrap()).unwrap();
            room.sync();
            room
        };
        for (rows, redo) in [(true, false), (true, true), (false, false), (false, true)] {
            // What's there without the four rows ends at row 4, or at 8 when they were new.
            let end = if redo { 8 } else { 4 };
            for (past, n) in [(0, 1), (1, 2), (3, 1), (0, -1), (1, -2)] {
                for first in [0, 1] {
                    let what = format!("rows {rows}, redo {redo}, {n} at {past} past the end, copy {first} first");
                    let mut room = open(rows);
                    let mut want = open(rows);
                    shift(&mut room.views[0], rows, 1, if redo { 4 } else { -4 });
                    if redo {
                        shift(&mut want.views[0], rows, 1, 4);
                        assert!(room.views[0].undo(), "{what}");
                    }
                    room.sync();
                    shift(&mut want.views[0], rows, end + 4 + past, n);
                    shift(&mut room.views[1], rows, end + past, n);
                    assert!(if redo { room.views[0].redo() } else { room.views[0].undo() }, "{what}");
                    room.send(first);
                    room.send(1 - first);
                    room.sync();
                    room.agree();
                    for v in &room.views {
                        assert_eq!(v.collab_lost(), json!([]), "{what}");
                        assert_eq!(about(v), about(&want.views[0]), "{what}");
                    }
                }
            }
        }
    }

    /// Undoing an agent's rows or columns takes names, formulas on another sheet and a table back with them,
    /// also when someone else's rows past the last one used reach the relay just before.
    #[test]
    fn undoing_an_agents_rows_takes_what_refers_to_them_back() {
        fn shift(v: &mut SheetsView, rows: bool, at: u32, n: i64) {
            if rows {
                v.shift_rows(0, at, n);
            } else {
                v.shift_cols(0, at, n);
            }
        }
        fn about(v: &SheetsView) -> (Vec<crate::DefinedName>, String, Vec<Vec<u8>>) {
            (crate::names(&v.doc).to_vec(), inputs(v, 1), tables(v))
        }
        let open = |rows: bool| {
            let mut room = named_items_along(rows, 3);
            for n in 0..8 {
                let item = if rows { CellRef::new(n, 0) } else { CellRef::new(0, n) };
                room.views[0].set_input(1, CellRef::new(n, 3), &format!("=Sheet1!{item}"));
            }
            room.views[0].create_table(0, Range::parse(if rows { "A1:A8" } else { "A1:H2" }).unwrap()).unwrap();
            room.sync();
            room.views[1].collab_watch("c0");
            room
        };
        for rows in [true, false] {
            for (at, n) in [(1, -4), (1, 4), (4, -4)] {
                // Nobody else, or someone whose rows go in or out this far past the last one used.
                for theirs in [None, Some((1, 2)), Some((3, 1)), Some((1, -2))] {
                    let what = format!("rows {rows}, {n} at {at}, theirs {theirs:?}");
                    let (mut room, mut want) = (open(rows), open(rows));
                    shift(&mut room.views[0], rows, at, n);
                    room.sync();
                    assert_ne!(about(&room.views[0]), about(&want.views[0]), "{what}");
                    if let Some((past, by)) = theirs {
                        let end = (8 + n) as u32 + past;
                        shift(&mut room.views[2], rows, end, by);
                        shift(&mut want.views[2], rows, 8 + past, by);
                        want.sync();
                    }
                    assert_eq!(room.views[1].collab_undo("c0", 0, false).kept, 0, "{what}");
                    room.send(2);
                    room.sync();
                    room.agree();
                    for v in &room.views {
                        assert_eq!(v.collab_lost(), json!([]), "{what}");
                        assert_eq!(about(v), about(&want.views[0]), "{what}");
                    }
                    if theirs.is_some() {
                        continue;
                    }
                    // Taking that back leaves them as the agent did, and again as they were.
                    assert!(room.views[1].undo(), "{what}");
                    room.sync();
                    assert_ne!(about(&room.views[0]), about(&want.views[0]), "{what}");
                    assert!(room.views[1].redo(), "{what}");
                    room.sync();
                    room.agree();
                    assert!(room.views.iter().all(|v| about(v) == about(&want.views[0])), "{what}");
                }
            }
        }
    }

    /// An undo that puts back what a formula reads, or a sheet as it was before the formula was worked out,
    /// works it out again. So does a redo.
    #[test]
    fn undoing_works_the_formulas_out_again() {
        let mut bad = Vec::new();
        type Edit = fn(&mut SheetsView);
        let changes: [(&str, &str, Edit); 4] = [
            ("a column nothing refers to", "=LEN(A1)", |v| v.shift_cols(0, 5, -1)),
            ("a row nothing refers to", "=LEN(A1)", |v| v.shift_rows(0, 30, -1)),
            ("hidden rows", "=SUBTOTAL(103,A1:A5)", |v| {
                v.toggle_filter(0, Range::parse("A1:A5").unwrap()).unwrap();
                v.set_filter(0, at("A1"), &["item2".to_string()], None).unwrap();
            }),
            ("merged cells", "=SEQUENCE(3)", |v| v.toggle_merge(0, Range::parse("C2:D2").unwrap())),
        ];
        for (what, formula, change) in changes {
            for meanwhile in [false, true] {
                let mut room = items();
                room.views[1].set_input(0, at("C1"), formula);
                change(&mut room.views[1]);
                if meanwhile {
                    room.views[0].set_input(0, at("B5"), "theirs");
                    room.send(0);
                }
                room.sync();
                let mut same = |room: &mut Room, done: &str| {
                    let mut again = room.views[1].doc.clone();
                    crate::calc::CalcEngine::build(&again).0.evaluate_all(&mut again, None, &[], None);
                    let (now, want) = (says(&room.views[1], "C1"), again);
                    let want = crate::conditional::sheets(&want)[0].cell(at("C1")).map(|c| c.value.clone());
                    let got = room.views[1].sheets()[0].cell(at("C1")).map(|c| c.value.clone());
                    if got != want || now.is_empty() {
                        bad.push(format!("{what}, meanwhile {meanwhile}, {done}: {got:?} and not {want:?}"));
                    }
                };
                same(&mut room, "made");
                assert!(room.views[1].undo());
                same(&mut room, "undone");
                assert!(room.views[1].redo());
                same(&mut room, "redone");
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }

    /// What's lost to one of very many changes that come at once can be put back like any other.
    #[test]
    fn what_a_long_time_offline_costs_can_be_put_back() {
        let mut room = items();
        let mut ops = Vec::new();
        for n in 0..=600 {
            let (cell, text) = if n == 600 { ("B5".into(), "theirs".into()) } else { (format!("D{}", n + 1), format!("{n}")) };
            room.views[0].set_input(0, at(&cell), &text);
            let op = room.views[0].collab_take().unwrap();
            let op = json!({ "seq": n + 1, "client": "c0", "id": op["id"], "base": op["base"], "steps": op["steps"] });
            room.views[0].collab_receive(&op);
            ops.push(op);
        }
        for work in [0, usize::MAX] {
            let mut v = items().0.views.remove(1);
            v.set_input(0, at("B5"), "mine");
            v.collab_stage();
            v.replica.as_mut().unwrap().set_work(work);
            v.collab_receive_all(&ops);
            assert_eq!(says(&v, "B5"), "theirs");
            // It's told when its turn to go comes.
            assert!(v.collab_take().is_none());
            let lost = v.collab_lost();
            assert_eq!((&lost[0]["restore"], &lost[0]["at"]), (&json!(true), &json!("B5")), "{lost}");
            assert!(v.collab_restore(lost[0]["id"].as_u64().unwrap()));
            assert_eq!(says(&v, "B5"), "mine");
        }
    }

    /// When rows one put in can't be undone, or redone, the same press goes on to the change before them,
    /// which is where they are.
    #[test]
    fn undo_goes_on_past_rows_that_stay() {
        let mut room = named_items(2);
        put_on_item(&mut room.views[1], "note", 4, 5);
        put_on_item(&mut room.views[1], "far rule", 4, 5);
        room.views[1].shift_rows(0, 1, 2);
        room.views[1].set_input(0, at("C9"), "after");
        room.sync();
        // Someone writes in a new row, and beside where the note was.
        room.views[0].set_input(0, at("D2"), "theirs");
        room.views[0].set_input(0, at("I5"), "by item3");
        room.sync();
        let v = &mut room.views[1];
        assert!(v.undo());
        assert_eq!((says(v, "C9"), v.undo_stays()), (String::new(), Stays::Nothing));
        // The rows stay, and the rule goes, and then the note.
        assert!(v.undo());
        assert_eq!(v.undo_stays(), Stays::All);
        assert_eq!(on_items(v).iter().filter(|o| o.0 == "rule").count(), 0);
        assert!(v.undo());
        assert_eq!((says(v, "I7"), says(v, "I5"), says(v, "A7")), (String::new(), "by item3".into(), "item5".into()));
        assert!(!v.undo());
        // Those two come back where the item is.
        assert!(v.redo() && v.redo());
        assert_eq!((says(v, "I7"), misplaced(v)), ("by item5".into(), Vec::new()));
        room.sync();
        room.agree();

        // The other way: rows that can't go in again.
        let mut room = named_items(2);
        room.views[1].shift_rows(0, 1, 2);
        put_on_item(&mut room.views[1], "note", 6, 5);
        put_on_item(&mut room.views[1], "far rule", 6, 5);
        for _ in 0..3 {
            assert!(room.views[1].undo());
        }
        room.sync();
        room.views[0].set_input(0, at("D2"), "theirs");
        room.sync();
        let v = &mut room.views[1];
        assert!(v.redo());
        assert_eq!((v.undo_stays(), says(v, "A5"), says(v, "I5")), (Stays::All, "item5".into(), "by item5".into()));
        assert!(v.redo());
        assert_eq!((misplaced(v), on_items(v).iter().filter(|o| o.0 == "rule").count()), (Vec::new(), 1));
        room.sync();
        room.agree();
    }

    /// What formulas came to that Writan can't work out isn't sent, and stays with the change that
    /// replaced it: undoing that alone, after sharing, puts it back where the formula is now.
    #[test]
    fn results_writan_cant_work_out_come_back_after_sharing() {
        // Each reads the other, so it's the file's result that counts.
        let rows = r#"<row r="1"><c r="A1"><f>A2+1</f><v>10</v></c></row><row r="2"><c r="A2"><f>A1*0.9</f><v>9</v></c></row>"#;
        let bytes = crate::view::tests::iterating(&[rows]);
        let number = |v: &SheetsView, cell: &str| v.sheets()[0].value(at(cell)).clone();
        let results = |v: &SheetsView, a: &str, b: &str| (number(v, a), number(v, b));
        let file = (Value::Number(10.0), Value::Number(9.0));
        for (above, theirs) in [(0, false), (2, false), (0, true), (2, true)] {
            let mut room = Room::new(&bytes, 2);
            room.views[1].set_input(0, at("A1"), "100");
            assert_eq!(number(&room.views[1], "A2"), Value::Number(90.0));
            room.sync();
            // Undone and redone while shared, once with rows above it.
            assert!(room.views[1].undo());
            room.sync();
            if above > 0 {
                room.views[0].shift_rows(0, 0, above);
                room.sync();
            }
            assert!(room.views[1].redo());
            room.sync();
            room.agree();
            let (a, b) = if above > 0 { ("A3", "A4") } else { ("A1", "A2") };
            assert_eq!(results(&room.views[1], a, b), (Value::Number(100.0), Value::Number(90.0)));
            if theirs {
                // It stays, and so does what came of it.
                room.views[0].set_input(0, at(a), "7");
                room.sync();
            }
            let v = &mut room.views[1];
            v.collab_stop();
            let before = results(v, a, b);
            assert_eq!(v.undo(), !theirs);
            assert_eq!(results(v, a, b), if theirs { before } else { file.clone() }, "{above} rows, theirs {theirs}");
            if !theirs {
                assert!(v.redo());
                assert_eq!(results(v, a, b), (Value::Number(100.0), Value::Number(90.0)));
                assert!(v.undo());
                assert_eq!(results(v, a, b), file);
            }
        }
    }

    /// Cells cut and pasted take their chart along, wherever someone put it or whatever they called it
    /// meanwhile, and go back with it.
    #[test]
    fn a_paste_takes_its_chart_along_whatever_someone_does_to_it() {
        let mut v = SheetsView::blank(office_core::model::Kind::Sheets);
        for r in 0..4 {
            v.set_input(0, CellRef::new(r, 0), &format!("{}", r + 1));
        }
        v.add_chart(0, Range::parse("A1:A4").unwrap(), office_core::model::ChartKind::Column).unwrap();
        let bytes = v.save().unwrap();
        type Theirs = fn(&mut SheetsView);
        let theirs: [(Theirs, &str); 3] = [
            (|v| v.move_chart(0, 0, 300.0, 200.0, 400.0, 250.0), "$F$1:$F$4"),
            (|v| v.shift_rows(0, 0, 1), "$F$2:$F$5"),
            (|v| v.rename_sheet(0, "Data"), "$F$1:$F$4"),
        ];
        for (theirs, plots) in theirs {
            for first in [0, 1] {
                let mut room = Room::new(&bytes, 2);
                let source = Range::parse("A1:A4").unwrap();
                let (text, clipboard) = room.views[0].copy(0, source, Some("cut"));
                room.views[0].cut(0, source, "cut".into());
                room.views[0].paste(0, Range::parse("F1").unwrap(), &text, clipboard);
                theirs(&mut room.views[1]);
                room.send(first);
                room.send(1 - first);
                room.sync();
                room.agree();
                let said = |v: &SheetsView| {
                    v.sheets()[0]
                        .charts
                        .first()
                        .map_or(String::new(), |c| c.series[0].values.split('!').next_back().unwrap_or("").to_string())
                };
                let sum = |v: &SheetsView, col: u32| {
                    (0..5).filter(|r| v.sheets()[0].value(CellRef::new(*r, col)) != &crate::Value::Empty).count()
                };
                for v in &room.views {
                    assert_eq!((said(v).as_str(), sum(v, 0), sum(v, 5)), (plots, 0, 4), "{first} first: {}", v.collab_lost());
                }
                // Changed again since, it all still goes back.
                room.views[1].move_chart(0, 0, 500.0, 200.0, 400.0, 250.0);
                room.sync();
                assert!(room.views[0].undo() && room.views[0].undo());
                room.sync();
                room.agree();
                for v in &room.views {
                    assert_eq!((said(v), sum(v, 0), sum(v, 5)), (plots.replace('F', "A"), 4, 0), "{first} first");
                }
            }
        }
    }

    /// A combination chart with a trendline and error bars from cells is the same for everyone, and undone alike.
    #[test]
    fn a_combination_chart_is_the_same_for_everyone() {
        use crate::view::{ChartPatch, SeriesPatch};
        use office_core::model::{ChartKind, ErrorAmount, ErrorBars, Trendline};
        let mut v = SheetsView::blank(office_core::model::Kind::Sheets);
        for r in 0..4 {
            for c in 0..3 {
                v.set_input(0, CellRef::new(r, c), &format!("{}", (r + 2) * (c + 1)));
            }
        }
        v.add_chart(0, Range::parse("A1:C4").unwrap(), ChartKind::Column).unwrap();
        let mut room = Room::new(&v.save().unwrap(), 2);
        let errors = vec![ErrorBars { amount: ErrorAmount::Custom, plus: Some("C1:C4".into()), ..Default::default() }];
        let series = SeriesPatch {
            index: 2,
            kind: Some(ChartKind::Line),
            second: Some(true),
            trends: Some(vec![Trendline::default()]),
            errors: Some(errors),
            ..Default::default()
        };
        assert!(room.views[0].set_chart(0, 0, &ChartPatch { series: Some(series), ..Default::default() }));
        // While someone else puts a row in above what it plots.
        room.views[1].shift_rows(0, 0, 1);
        room.send(0);
        room.send(1);
        room.sync();
        room.agree();
        for v in &room.views {
            let s = &v.sheets()[0].charts[0].series[2];
            assert!(s.plot.is_some_and(|p| p.kind == ChartKind::Line && p.second) && s.trends.len() == 1);
            assert_eq!(s.errors[0].plus.as_deref(), Some("Sheet1!$C$2:$C$5"));
        }
        assert!(room.views[0].undo());
        room.sync();
        room.agree();
        assert!(room.views.iter().all(|v| !v.sheets()[0].charts[0].combined()));
    }

    /// Cuts cells of the first sheet and pastes them.
    fn cut_paste(v: &mut SheetsView, source: &str, sheet: usize, to: &str) {
        let source = Range::parse(source).unwrap();
        let (text, clipboard) = v.copy(0, source, Some("cut"));
        v.cut(0, source, "cut".into());
        v.paste(sheet, Range::parse(to).unwrap(), &text, clipboard);
    }

    /// What names, rules and links say, each sheet's.
    fn about(v: &SheetsView) -> (Vec<String>, Vec<Vec<String>>) {
        let names = crate::names(&v.doc).iter().map(|n| format!("{} {}", n.name, n.formula)).collect();
        let said = |s: &Sheet| -> Vec<String> {
            let root = s.origin.get().unwrap();
            let all = [Place::Format, Place::Validation, Place::Link, Place::ExtFormat, Place::ExtValidation];
            all.into_iter()
                .flat_map(|p| p.all(root))
                .map(|e| {
                    let on = ["sqref", "ref"].iter().find_map(|a| e.attr(a).map(str::to_string));
                    fn text(e: &Element, out: &mut Vec<String>) {
                        if e.elements().next().is_none() && !e.text().is_empty() {
                            out.push(e.text());
                        }
                        e.elements().for_each(|e| text(e, out));
                    }
                    let mut out: Vec<String> = on.into_iter().collect();
                    text(e, &mut out);
                    out.join(" ")
                })
                .collect()
        };
        (names, v.sheets().iter().map(said).collect())
    }

    /// Two sheets with names, rules, validation and links on `A1:A4` and about them.
    fn with_rules_and_links() -> Vec<u8> {
        let mut v = SheetsView::blank(office_core::model::Kind::Sheets);
        for r in 0..4 {
            v.set_input(0, CellRef::new(r, 0), &format!("{}", r + 1));
        }
        v.add_sheet();
        let mut pkg = Package::read(&v.save().unwrap()).unwrap();
        let mut put = |part: &str, before: &str, xml: &str| {
            let text = String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap();
            assert!(text.contains(before), "{text}");
            pkg.replace(part, text.replacen(before, &format!("{xml}{before}"), 1).into_bytes()).unwrap();
        };
        let name = |n: &str, f: &str| format!(r#"<definedName name="{n}">{f}</definedName>"#);
        let names =
            [("All", "Sheet1!$A$1:$A$4"), ("Most", "Sheet1!$A$1:$A$9"), ("Other", "Sheet1!$C$1"), ("Two", "SUM(Sheet1!$A$2,Sheet1!$C$1)")];
        let names: String = names.iter().map(|(n, f)| name(n, f)).collect();
        put("xl/workbook.xml", "</workbook>", &format!("<definedNames>{names}</definedNames>"));
        let rule = |on: &str, f: &str| {
            format!(
                r#"<conditionalFormatting sqref="{on}"><cfRule type="expression" priority="1"><formula>{f}</formula></cfRule></conditionalFormatting>"#
            )
        };
        let list = |on: &str, f: &str| format!(r#"<dataValidation type="custom" sqref="{on}"><formula1>{f}</formula1></dataValidation>"#);
        let here = [
            rule("A1:A4", "A1&gt;2"),
            rule("A1:A6", "$C1=A1"),
            rule("D1:D4", "A1=1"),
            rule("E1:E9", "A1=1"),
            format!(
                r#"<dataValidations count="3">{}{}{}</dataValidations>"#,
                list("A2:A3", "A2&lt;9"),
                list("D1", "$A$1:$A$4"),
                list("F1:F9", "F1&lt;5")
            ),
            r#"<hyperlinks><hyperlink ref="A2" location="Sheet2!A1"/><hyperlink ref="C1" location="Sheet1!A1"/></hyperlinks>"#.to_string(),
        ];
        put("xl/worksheets/sheet1.xml", "</worksheet>", &here.concat());
        let x14 = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";
        let xm = "http://schemas.microsoft.com/office/excel/2006/main";
        let far = format!(
            r#"{}<extLst><ext uri="{{CCE6A557-97BC-4b89-ADB6-D9C93CAAB3DF}}" xmlns:x14="{x14}"><x14:dataValidations count="1" xmlns:xm="{xm}"><x14:dataValidation type="list"><x14:formula1><xm:f>Sheet1!$A$1:$A$4</xm:f></x14:formula1><xm:sqref>B1</xm:sqref></x14:dataValidation></x14:dataValidations></ext></extLst>"#,
            rule("B2", "Sheet1!$A$3=1")
        );
        put("xl/worksheets/sheet2.xml", "</worksheet>", &far);
        pkg.to_bytes().unwrap()
    }

    #[test]
    fn names_rules_and_links_follow_cut_cells() {
        let bytes = with_rules_and_links();
        let owned = |all: &[&str]| all.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        for (sheet, to, names, rules) in [
            (
                0,
                "F1",
                ["All Sheet1!$F$1:$F$4", "Two SUM(Sheet1!$F$2,Sheet1!$C$1)"],
                [
                    owned(&[
                        "F1:F4 F1>2",
                        "A5:A6 $C5=A5",
                        "F1:F4 $C1=F1",
                        "D1:D4 F1=1",
                        "E1:E9 A1=1",
                        "F2:F3 F2<9",
                        "D1 $F$1:$F$4",
                        "F1 F4:F9 F1<5",
                        "F2",
                        "C1",
                    ]),
                    owned(&["B2 Sheet1!$F$3=1", "Sheet1!$F$1:$F$4 B1"]),
                ],
            ),
            (
                1,
                "F1",
                ["All Sheet2!$F$1:$F$4", "Two SUM(Sheet2!$F$2,Sheet1!$C$1)"],
                [
                    owned(&["A5:A6 $C5=A5", "D1:D4 Sheet2!F1=1", "E1:E9 A1=1", "D1 Sheet2!$F$1:$F$4", "F1:F9 F1<5", "C1"]),
                    owned(&["B2 Sheet2!$F$3=1", "F1:F4 F1>2", "F1:F4 Sheet1!$C1=F1", "F2:F3 F2<9", "F2", "Sheet2!$F$1:$F$4 B1"]),
                ],
            ),
        ] {
            let mut v = SheetsView::open(&bytes, "x").unwrap();
            let before = about(&v);
            cut_paste(&mut v, "A1:A4", sheet, to);
            let after = about(&v);
            assert_eq!(after.1, rules, "to {sheet}");
            let all = owned(&[names[0], "Most Sheet1!$A$1:$A$9", "Other Sheet1!$C$1", names[1]]);
            assert_eq!(after.0, all, "to {sheet}");
            // As a file has it, too.
            let saved = SheetsView::open(&v.save().unwrap(), "x").unwrap();
            assert_eq!(about(&saved), after, "to {sheet}");
            assert!(v.undo());
            assert_eq!(about(&v), before, "to {sheet}");
            assert!(v.redo());
            assert_eq!(about(&v), after, "to {sheet}");
        }
    }

    /// Whatever someone does meanwhile to what follows cut cells, the cells arrive, and what nobody changed goes along.
    #[test]
    fn names_and_rules_someone_changed_dont_stop_a_paste() {
        let bytes = with_rules_and_links();
        type Theirs = fn(&mut SheetsView);
        fn name(v: &mut SheetsView, name: &str, to: &str) {
            let step = v.rewrite_names(|n, f| if n.name == name { to.to_string() } else { f.to_string() }).unwrap();
            let sel = v.sel;
            v.record(vec![step], sel);
        }
        let theirs: [(&str, Theirs, [&str; 2], &str); 7] = [
            ("nothing", |_| {}, ["All Sheet1!$F$1:$F$4", "Other Sheet1!$C$1"], "F1:F4 F1>2"),
            ("another name", |v| name(v, "Other", "Sheet1!$C$2"), ["All Sheet1!$F$1:$F$4", "Other Sheet1!$C$2"], "F1:F4 F1>2"),
            ("the name", |v| name(v, "All", "Sheet1!$C$3"), ["All Sheet1!$C$3", "Other Sheet1!$C$1"], "F1:F4 F1>2"),
            ("a width", |v| v.set_column_width(0, 1, Some(200.0)), ["All Sheet1!$F$1:$F$4", "Other Sheet1!$C$1"], "F1:F4 F1>2"),
            ("the rules", |v| v.delete_conditional(0, "m0").unwrap(), ["All Sheet1!$F$1:$F$4", "Other Sheet1!$C$1"], "A5:A6 $C5=A5"),
            ("a row", |v| v.shift_rows(0, 0, 1), ["All Sheet1!$F$2:$F$5", "Other Sheet1!$C$2"], "F2:F5 F2>2"),
            ("the sheet's name", |v| v.rename_sheet(0, "Data"), ["All Data!$F$1:$F$4", "Other Data!$C$1"], "F1:F4 F1>2"),
        ];
        for (how, theirs, names, rule) in theirs {
            for first in [0, 1] {
                let mut room = Room::new(&bytes, 2);
                cut_paste(&mut room.views[0], "A1:A4", 0, "F1");
                theirs(&mut room.views[1]);
                room.send(first);
                room.send(1 - first);
                room.sync();
                room.agree();
                let what = format!("{how}, {first} first");
                assert_eq!(about(&room.views[0]), about(&room.views[1]), "{what}");
                let count = |v: &SheetsView, col| (0..6).filter(|r| v.sheets()[0].value(CellRef::new(*r, col)) != &Value::Empty).count();
                assert_eq!((count(&room.views[1], 0), count(&room.views[1], 5)), (0, 4), "{what}");
                let said = about(&room.views[1]);
                let is = |n: &str| said.0.iter().any(|s| s == n);
                assert!(is(names[0]) && is(names[1]) && said.1[0][0] == rule, "{what}: {said:?}");
                assert_eq!((room.views[0].collab_lost(), room.views[1].collab_lost()), (json!([]), json!([])), "{what}");
                // It all goes back, also after a change to the sheet's markup.
                room.views[1].set_column_width(0, 2, Some(150.0));
                room.sync();
                assert!(room.views[0].undo() && room.views[0].undo(), "{what}");
                room.sync();
                room.agree();
                assert_eq!((count(&room.views[1], 0), count(&room.views[1], 5)), (4, 0), "{what}");
                assert_eq!(about(&room.views[0]), about(&room.views[1]), "{what}");
                let back = |s: &str| s.replace("$F$", "$A$");
                assert!(about(&room.views[1]).0.contains(&back(names[0])), "{what}: {:?}", about(&room.views[1]));
            }
        }
    }

    /// Undoing an agent's changes leaves what followed a person's cut cells, and takes back what followed its own.
    /// A crash log has it too.
    #[test]
    fn what_follows_cut_cells_is_undone_with_an_agent_and_logged() {
        let bytes = with_rules_and_links();
        for who in [0, 1] {
            let mut room = Room::new(&bytes, 2);
            room.views[0].collab_watch("c1");
            let before = about(&room.views[0]);
            room.views[1].set_input(0, at("H1"), "agent");
            room.sync();
            cut_paste(&mut room.views[who], "A1:A4", 0, "F1");
            room.sync();
            let after = about(&room.views[0]);
            assert_ne!(before, after);
            assert_eq!(undo_agent(&mut room), (true, 0), "{who}");
            assert_eq!(about(&room.views[0]), if who == 0 { after } else { before }, "{who}");
            assert_eq!(says(&room.views[1], "F1"), if who == 0 { "Number(1.0)" } else { "" });
            assert_eq!(says(&room.views[1], "H1"), "");
        }
        let (mut v, mut crashed) = (SheetsView::open(&bytes, "x").unwrap(), SheetsView::open(&bytes, "x").unwrap());
        v.recovery_start();
        let changes: [&dyn Fn(&mut SheetsView); 3] = [&|v| cut_paste(v, "A1:A4", 1, "F1"), &|v| assert!(v.undo()), &|v| assert!(v.redo())];
        for change in changes {
            change(&mut v);
            let collab::JournalTake::Delta(log) = v.recovery_take() else { panic!("a log") };
            assert!(crashed.recovery_apply(&log));
            assert_eq!(about(&crashed), about(&v));
        }
    }

    /// Whatever two people do to cut cells and what's about them, the copies agree, the cells are all there, and
    /// so they are when it's undone.
    #[test]
    fn random_cuts_and_changes_agree() {
        let bytes = with_rules_and_links();
        each_case(0..rounds(), |round| {
            let mut seed = (u64::from(round) + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut next = |n: u32| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed % u64::from(n)) as u32
            };
            let mut room = Room::new(&bytes, 2);
            let mut said = String::new();
            for step in 0..6 {
                let who = step % 2;
                let v = &mut room.views[who];
                let (a, b, c) = (next(6), next(6), next(6));
                said += &format!("{who}: ");
                match next(if who == 0 { 3 } else { 6 }) {
                    0 | 1 if who == 0 => {
                        let (from, to) = (Range { start: CellRef::new(a, 0), end: CellRef::new(a + b, 0) }, CellRef::new(c, 5 + next(2)));
                        let sheet = next(2) as usize;
                        said += &format!("cuts {from} to {sheet} {to}; ");
                        let name = v.sheets()[0].name.clone();
                        cut_paste(v, &from.to_string(), sheet, &to.to_string());
                        assert_eq!(name, v.sheets()[0].name);
                    }
                    0 => {
                        said += &format!("rows at {a}; ");
                        v.shift_rows(next(2) as usize, a, 1 + i64::from(next(2)));
                    }
                    1 => {
                        said += "renames; ";
                        v.rename_sheet(next(2) as usize, &format!("S{step}"));
                    }
                    2 => {
                        said += &format!("width {a}; ");
                        v.set_column_width(next(2) as usize, a, Some(100.0 + f64::from(b)));
                    }
                    3 => {
                        said += "deletes a rule; ";
                        _ = v.delete_conditional(0, "m1");
                    }
                    4 => {
                        said += &format!("clears validation {b}; ");
                        let on = Range { start: CellRef::new(b, 0), end: CellRef::new(b + 1, 5) };
                        _ = v.clear_validation(0, on);
                    }
                    _ => {
                        said += "types; ";
                        v.set_input(0, CellRef::new(a, 9), "typed");
                    }
                }
                match next(3) {
                    0 => room.sync(),
                    1 => room.send(who),
                    _ => {}
                }
            }
            room.sync();
            let numbers = |v: &SheetsView| {
                let cells = v.sheets().iter().flat_map(|s| s.rows.iter().flat_map(|r| &r.cells));
                cells.filter(|c| matches!(c.value, Value::Number(_))).count()
            };
            let check = |room: &Room, when: &str| {
                room.agree();
                assert_eq!(about(&room.views[0]), about(&room.views[1]), "round {round}, {when}: {said}");
                numbers(&room.views[0])
            };
            check(&room, "made");
            while room.views[0].undo() {}
            while room.views[1].undo() {}
            room.sync();
            assert_eq!(check(&room, "undone"), 4, "round {round}: {said}");
        });
    }

    /// What follows cut cells is the same on every copy as alone, rules cut in two and links on several cells too.
    #[test]
    fn what_follows_a_part_of_a_rule_is_the_same_when_shared() {
        let bytes = with_rules_and_links();
        for (source, sheet) in [("A1:A4", 0), ("A1:A2", 0), ("A1:A2", 1), ("A3", 0), ("A3", 1)] {
            let mut alone = SheetsView::open(&bytes, "x").unwrap();
            // The only rule on the sheet, and a link on more than what's cut.
            for _ in 0..3 {
                alone.delete_conditional(0, "m1").unwrap();
            }
            let mut root = alone.sheets()[0].origin.get().unwrap().clone();
            root.child_mut(ns::X, "hyperlinks").unwrap().elements_mut().next().unwrap().set_attr("", "ref", "A1:A5");
            alone.sheets_mut()[0].origin = Origin::new(root);
            let bytes = alone.save().unwrap();
            let mut room = Room::new(&bytes, 2);
            cut_paste(&mut alone, source, sheet, "F1");
            cut_paste(&mut room.views[0], source, sheet, "F1");
            room.sync();
            for v in &room.views {
                assert_eq!(about(v), about(&alone), "{source} to {sheet}");
            }
            let links = |s: &Sheet| Place::Link.all(s.origin.get().unwrap()).iter().all(|e| !e.attr("ref").unwrap().contains(' '));
            assert!(alone.sheets().iter().all(links), "{source} to {sheet}");
        }
    }

    /// Links stay on their cells as rows and columns go in and out.
    #[test]
    fn links_follow_rows_and_columns() {
        let mut v = SheetsView::open(&with_rules_and_links(), "x").unwrap();
        let links = |v: &SheetsView| {
            Place::Link.all(v.sheets()[0].origin.get().unwrap()).iter().map(|e| e.attr("ref").unwrap().to_string()).collect::<Vec<_>>()
        };
        v.shift_rows(0, 1, 2);
        assert_eq!(links(&v), ["A4", "C1"]);
        v.shift_cols(0, 0, 1);
        assert_eq!(links(&v), ["B4", "D1"]);
        v.shift_rows(0, 3, -1);
        assert_eq!(links(&v), ["D1"]);
        assert!(v.undo());
        assert_eq!(links(&v), ["B4", "D1"]);
    }

    /// Rows that say the same, or nothing, don't show which of them came back: the step does.
    #[test]
    fn a_change_moves_past_rows_that_look_like_their_neighbours() {
        for says in ["same", ""] {
            for (from, to, back) in [(1, -1, true), (1, -2, true), (2, 1, false), (0, 2, true)] {
                let mut v = SheetsView::blank(office_core::model::Kind::Sheets);
                for r in 0..6 {
                    v.set_input(0, CellRef::new(r, 0), says);
                }
                v.set_input(0, at("F9"), "end");
                let mut room = Room::new(&v.save().unwrap(), 2);
                room.views[0].shift_rows(0, from, to);
                room.sync();
                // Beside the fourth row as it is now, which then moves.
                room.views[1].set_input(0, at("C4"), "note");
                let moves = if back {
                    assert!(room.views[0].undo());
                    -to
                } else {
                    room.views[0].shift_rows(0, from, to);
                    to
                };
                room.send(0);
                room.send(1);
                room.sync();
                room.agree();
                let cell = CellRef::new((3 + moves) as u32, 2);
                assert_eq!(room.views[1].sheets()[0].value(cell), &Value::Text("note".into()), "{says:?} {from} {to} {back}");
                assert_eq!(room.views[1].collab_lost(), json!([]));
            }
        }
    }

    /// A row on one sheet says nothing about a cell on another, whatever was in it.
    #[test]
    fn a_row_on_one_sheet_doesnt_drop_an_edit_on_another() {
        let bold = |v: &mut SheetsView| {
            v.format(1, Range { start: at("B2"), end: at("B2") }, &FormatPatch { bold: Some(true), ..Default::default() })
        };
        type Edit<'a> = &'a dyn Fn(&mut SheetsView);
        let edits: [(Edit, &str); 5] = [
            (&|v| v.set_input(1, at("B2"), "new"), "new"),
            (&|v| v.set_input(1, at("B2"), ""), ""),
            (&|v| v.set_input(1, at("B2"), "=A9*2"), "=A9*2"),
            (&|v| v.set_input(1, at("B2"), "=Sheet1!A5"), "=Sheet1!A6"),
            (&bold, "=Sheet1!A6&\"!\""),
        ];
        for (i, (edit, says)) in edits.into_iter().enumerate() {
            for old in ["", "old", "=A1+1", "=Sheet1!A5&\"!\""] {
                // One only formats what's there, and one takes it out.
                if i == 4 && !old.contains("Sheet1") || i == 1 && old.is_empty() {
                    continue;
                }
                let mut room = items();
                room.views[0].add_sheet();
                room.views[0].set_input(1, at("B2"), old);
                room.sync();
                room.views[0].shift_rows(0, 1, 1);
                edit(&mut room.views[1]);
                room.send(0);
                room.send(1);
                room.sync();
                room.agree();
                let now = room.views[0].cell_info(1, at("B2")).input;
                assert_eq!(now, says, "edit {i} over {old:?}");
                assert_eq!(room.views[1].collab_lost(), json!([]), "edit {i} over {old:?}");
                // It undoes to what was there, moved.
                assert!(room.views[1].undo());
                room.sync();
                room.agree();
                assert_eq!(room.views[0].cell_info(1, at("B2")).input, old.replace("A5", "A6"), "edit {i} over {old:?}");
            }
        }
    }

    /// What's merged, what's written there first, the rows deleted, and what's left merged.
    type MergeCase = (&'static str, &'static [&'static str], (u32, i64), Option<&'static str>);

    /// Merged cells someone deletes a row or column of stay merged while more than one is left.
    /// Otherwise whoever merged them hears that it's lost, whichever the relay put first.
    #[test]
    fn merging_cells_someone_deletes_some_of_is_kept_or_told() {
        // From the second row on, so that turned to columns they're clear of the items in the first.
        let cases: [MergeCase; 9] = [
            ("D2:D3", &[], (1, -1), None),
            ("D2:D3", &[], (2, -1), None),
            ("D2:D3", &[], (1, -2), None),
            ("D2:E2", &[], (1, -1), None),
            ("D2:D4", &[], (1, -1), Some("D2:D3")),
            ("D2:D4", &[], (2, -1), Some("D2:D3")),
            ("D2:D4", &[], (2, -2), None),
            ("D2:E3", &[], (2, -1), Some("D2:E2")),
            // Merging empties all but the first.
            ("D2:D4", &["D2", "D3"], (2, -1), Some("D2:D3")),
        ];
        let turned = |r: &str, rows: bool| {
            let r = Range::parse(r).unwrap();
            let turn = |c: CellRef| if rows { c } else { CellRef::new(c.col, c.row) };
            Range { start: turn(r.start), end: turn(r.end) }
        };
        for (merged, written, (from, n), left) in cases {
            // The deletion goes first, second, or after the merge came while it waited.
            for (rows, order) in [true, false].into_iter().flat_map(|rows| ["first", "second", "waited"].map(|o| (rows, o))) {
                let case = format!("{merged} {written:?} without {} from {from}, rows {rows}, deletion {order}", -n);
                let mut room = items();
                room.views[1].set_input(0, at("H8"), "end");
                for cell in written {
                    room.views[1].set_input(0, turned(&format!("{cell}:{cell}"), rows).start, cell);
                }
                room.sync();
                room.views[1].toggle_merge(0, turned(merged, rows));
                match rows {
                    true => room.views[0].shift_rows(0, from, n),
                    false => room.views[0].shift_cols(0, from, n),
                }
                if order != "first" {
                    room.send(1);
                }
                if order == "waited" {
                    room.deliver();
                }
                room.send(0);
                room.sync();
                room.agree();
                let left: Vec<Range> = left.map(|r| turned(r, rows)).into_iter().collect();
                assert_eq!(room.views[0].sheets()[0].merges, left, "{case}");
                // The deletion went through.
                let end = if rows { CellRef::new((7 + n) as u32, 7) } else { CellRef::new(7, (7 + n) as u32) };
                assert_eq!(room.views[0].sheets()[0].value(end), &Value::Text("end".into()), "{case}");
                assert_eq!(room.views[0].collab_lost(), json!([]), "{case}");
                let lost = room.views[1].collab_lost();
                let told = lost.as_array().unwrap().iter().map(|l| (&l["what"], &l["sheet"], &l["restore"])).collect::<Vec<_>>();
                let note = (&json!("sheet"), &json!("Sheet1"), &json!(false));
                assert_eq!(told, if left.is_empty() { vec![note] } else { vec![] }, "{case}");
            }
        }
    }

    /// A step that puts rows back and doesn't say which, or says what can't be: nothing is guessed. What
    /// someone changed there meanwhile is dropped, and they hear of it.
    #[test]
    fn a_step_that_doesnt_say_what_moved_is_unclear() {
        let line = |sheet: usize, at: i64, n: i64| json!([{ "sheet": sheet, "rows": true, "at": at, "n": n }]);
        let bad = [
            None,
            Some(json!(null)),
            Some(json!("yes")),
            Some(json!([{ "rows": true }])),
            Some(line(0, 1, 0)),
            Some(line(1, 1, 1)),
            Some(line(0, -1, 1)),
            Some(line(0, 1, i64::MIN)),
            Some(line(0, i64::from(crate::MAX_ROWS), -1)),
        ];
        for moved in bad.into_iter().chain([Some(line(0, 1, 1))]) {
            let mut room = items();
            room.views[0].add_sheet();
            room.views[0].shift_rows(0, 1, -1);
            room.sync();
            assert!(room.views[0].undo());
            let edits = |v: &mut SheetsView| {
                v.set_input(0, at("B3"), "note4");
                collab::stage(v);
                v.toggle_merge(0, Range::parse("D3:E3").unwrap());
                collab::stage(v);
                // Another sheet has nothing to do with it, unless it refers to it.
                v.set_input(1, at("B3"), "=Sheet1!A3");
                collab::stage(v);
                v.set_input(1, at("C3"), "far");
            };
            edits(&mut room.views[1]);
            room.send(0);
            let step = room.queue[0]["steps"]["steps"].as_array_mut().unwrap().iter_mut().find(|s| s["k"] == "sheet").unwrap();
            assert_eq!(
                step["moved"],
                line(0, 1, 1).as_array().map(|l| json!([{ "with": 0, "sheet": l[0]["sheet"], "rows": true, "at": 1, "n": 1 }])).unwrap()
            );
            let known = moved == Some(line(0, 1, 1));
            match &moved {
                Some(m) => step["moved"] = m.clone(),
                None => _ = step.as_object_mut().unwrap().remove("moved"),
            }
            room.sync();
            room.agree();
            let v = &room.views[1];
            assert_eq!((says(v, "A2"), says(v, "A4")), ("item2".into(), "item4".into()), "{moved:?}");
            let far = v.cell_info(1, at("B3")).input;
            let (merges, lost) = (v.sheets()[0].merges.clone(), v.collab_lost().as_array().unwrap().len());
            if known {
                assert_eq!((says(v, "B4"), far.as_str(), lost), ("note4".into(), "=Sheet1!A4", 0));
                assert_eq!(merges, [Range::parse("D4:E4").unwrap()]);
            } else {
                assert_eq!((says(v, "B3"), says(v, "B4"), far.as_str()), (String::new(), String::new(), ""), "{moved:?}");
                assert!(merges.is_empty() && lost > 0, "{moved:?}");
            }
        }
    }

    /// The crash log may hold steps from before they said what moved: replayed one after another, they
    /// don't need it.
    #[test]
    fn a_crash_log_from_before_steps_said_what_moved_still_replays() {
        use office_engine::collab::JournalTake;
        let mut start = items().views.remove(0);
        start.collab_stop();
        let bytes = start.save().unwrap();
        for old in [false, true] {
            let mut live = SheetsView::open(&bytes, "Book.xlsx").unwrap();
            let mut recovered = SheetsView::open(&bytes, "Book.xlsx").unwrap();
            live.recovery_start();
            live.shift_rows(0, 1, -2);
            assert!(live.undo());
            live.set_input(0, at("B3"), "note");
            hide_every_other(&mut live);
            live.delete_visible_rows(0, 0..=3);
            live.create_table(0, Range::parse("D2:E4").unwrap()).unwrap();
            let JournalTake::Delta(mut op) = live.recovery_take() else { panic!("a log") };
            let mut said = 0;
            for step in op["steps"].as_array_mut().unwrap().iter_mut().filter(|s| s["k"] == "sheet" || s["k"] == "book") {
                said += usize::from(step["moved"].is_array());
                // Those had what came of it.
                if old && !step["after"].is_null() {
                    step.as_object_mut().unwrap().remove("moved");
                }
            }
            assert!(said >= 3, "{said}");
            assert!(recovered.recovery_apply(&op));
            let all = |v: &SheetsView| serde_json::to_value(v.sent_sheets(v.sheets())).unwrap();
            assert_eq!(all(&recovered), all(&live));
            // One that doesn't fit says so.
            assert!(!SheetsView::blank(office_core::model::Kind::Sheets).recovery_apply(&op));
        }
    }

    /// Filters items 2, 4 and the like out, leaving two runs in the first four.
    fn hide_every_other(v: &mut SheetsView) {
        v.set_input(0, at("B1"), "keep");
        for r in 1..8 {
            v.set_input(0, CellRef::new(r, 1), if r == 2 { "no" } else { "yes" });
        }
        v.toggle_filter(0, Range::parse("A1:B8").unwrap()).unwrap();
        v.set_filter(0, at("B1"), &["no".to_string()], None).unwrap();
    }

    /// Undoing rows (or columns) copy 1 put in, after `since` by copy 0: whether they went.
    fn undo_lines(rows: bool, since: &dyn Fn(&mut SheetsView)) -> (Room, bool) {
        let mut room = items();
        room.views[0].add_sheet();
        room.sync();
        if rows {
            room.views[1].shift_rows(0, 1, 2);
        } else {
            room.views[1].shift_cols(0, 1, 2);
        }
        room.sync();
        since(&mut room.views[0]);
        room.sync();
        let before = room.agree();
        let undone = room.views[1].undo();
        assert_eq!(room.views[1].undo_stays(), if undone { Stays::Nothing } else { Stays::All });
        room.sync();
        assert!(undone || room.agree() == before);
        (room, undone)
    }

    #[test]
    fn undoing_rows_keeps_anything_someone_did_to_them() {
        use crate::rules::{RuleSpec, ValidationSpec};
        let r = |s: &str| Range::parse(s).unwrap();
        let bold = || FormatPatch { bold: Some(true), ..Default::default() };
        let rule = |range: &str| RuleSpec {
            range: range.into(),
            kind: "cellIs".into(),
            operator: "greaterThan".into(),
            value1: "0".into(),
            fill: Some("FF0000".into()),
            ..Default::default()
        };
        let list = ValidationSpec { kind: "list".into(), value1: "Yes, No".into(), ..Default::default() };
        // Rows 2 and 3, and columns B and C, are the new ones.
        type Edit<'a> = (&'a str, bool, &'a dyn Fn(&mut SheetsView));
        let theirs: [Edit; 10] = [
            ("a value", true, &|v| v.set_input(0, at("C3"), "x")),
            ("a fill", true, &|v| v.format(0, r("C3"), &FormatPatch { fill: Some("FFFF00".into()), ..Default::default() })),
            ("a height", true, &|v| v.set_row_height(0, 2, Some(60.0))),
            ("a merge", true, &|v| v.toggle_merge(0, r("B2:C3"))),
            ("a rule", true, &|v| v.set_conditional(0, None, &rule("B2:B3")).unwrap()),
            ("a list", true, &|v| v.set_validation(0, r("B3"), &list).unwrap()),
            ("a sum of them", true, &|v| v.set_input(0, at("E9"), "=SUM(B2:B3)")),
            ("a reference from Sheet2", true, &|v| v.set_input(1, at("A1"), "=Sheet1!B3")),
            ("a format", false, &|v| v.format(0, r("B9"), &bold())),
            ("a rule on a column", false, &|v| v.set_conditional(0, None, &rule("C1:C9")).unwrap()),
        ];
        for (what, rows, edit) in theirs {
            assert!(!undo_lines(rows, edit).1, "{what} went with them");
        }
        // What's around them doesn't keep them.
        let around: [Edit; 7] = [
            ("a value taken out again", true, &|v| {
                v.set_input(0, at("C5"), "x");
                v.set_input(0, at("C5"), "");
            }),
            ("a value", true, &|v| v.set_input(0, at("C5"), "x")),
            ("a height", true, &|v| v.set_row_height(0, 5, Some(60.0))),
            ("a merge across them", true, &|v| v.toggle_merge(0, r("F1:F6"))),
            ("a rule across them", true, &|v| v.set_conditional(0, None, &rule("B1:B9")).unwrap()),
            ("a sum across them", true, &|v| v.set_input(0, at("E9"), "=SUM(A1:A5)")),
            ("a width", false, &|v| v.set_column_width(0, 5, Some(200.0))),
        ];
        for (what, rows, edit) in around {
            assert!(undo_lines(rows, edit).1, "{what} kept them");
        }
        let (room, _) = undo_lines(true, &|v| v.set_input(0, at("E9"), "=SUM(A1:A5)"));
        assert_eq!(says(&room.views[0], "E7"), "=SUM(A1:A3)");
    }

    /// Its formula is one the change moved, and someone has pointed it elsewhere since.
    #[test]
    fn undoing_rows_stops_at_a_reference_someone_changed() {
        for theirs in ["=Sheet1!A5", "=Sheet1!A7", "=Sheet1!A6"] {
            let mut room = items();
            room.views[0].add_sheet();
            room.views[0].set_input(0, at("A7"), "item7");
            room.views[0].set_input(1, at("A1"), "=Sheet1!A5");
            room.sync();
            room.views[1].shift_rows(0, 4, 1);
            room.sync();
            let far = |v: &SheetsView| crate::formula(&v.doc, 1, at("A1")).unwrap();
            assert_eq!(far(&room.views[0]), "Sheet1!A6");
            room.views[0].set_input(1, at("A1"), theirs);
            room.sync();
            let before = room.agree();
            let undone = room.views[1].undo();
            room.sync();
            // Just as it was: it goes back with the rows.
            assert_eq!(undone, theirs == "=Sheet1!A6", "{theirs}");
            if undone {
                assert_eq!(far(&room.views[0]), "Sheet1!A5");
            } else {
                assert_eq!((room.agree(), room.views[1].undo_stays()), (before, Stays::All), "{theirs}");
            }
        }
    }

    #[test]
    fn redoing_or_undoing_never_pushes_anything_off_the_sheet() {
        type Edit<'a> = &'a dyn Fn(&mut SheetsView, CellRef);
        let edits: [(&str, Edit); 3] = [
            ("a value", &|v, at| v.set_input(0, at, "theirs")),
            ("a look", &|v, at| v.format(0, Range { start: at, end: at }, &FormatPatch { bold: Some(true), ..Default::default() })),
            ("a merge", &|v, at| {
                let start = CellRef::new(at.row.min(crate::MAX_ROWS - 2), at.col.min(crate::MAX_COLS - 2));
                v.toggle_merge(0, Range { start, end: CellRef::new(start.row + 1, start.col + 1) });
            }),
        ];
        for (what, edit) in edits {
            for rows in [false, true] {
                for deleted in [false, true] {
                    let mut room = items();
                    let v = &mut room.views[1];
                    let n = if deleted { -1 } else { 1 };
                    if rows {
                        v.shift_rows(0, 1, n);
                    } else {
                        v.shift_cols(0, 0, n);
                    }
                    if !deleted {
                        assert!(v.undo());
                    }
                    room.sync();
                    let last = if rows { CellRef::new(crate::MAX_ROWS - 1, 1) } else { CellRef::new(1, crate::MAX_COLS - 1) };
                    edit(&mut room.views[0], last);
                    room.sync();
                    let before = room.agree();
                    let v = &mut room.views[1];
                    let done = if deleted { v.undo() } else { v.redo() };
                    let stays = v.undo_stays();
                    room.sync();
                    assert_eq!((done, stays), (false, Stays::All), "{what}, rows {rows}, deleted {deleted}");
                    assert_eq!(room.agree(), before, "{what}, rows {rows}, deleted {deleted}");
                }
            }
        }
    }

    /// A row put in with a change that was dropped, as someone typed in another row it deleted: undoing it
    /// put the sheets back as they were before, over what they have now.
    #[test]
    fn undoing_a_row_that_was_lost_changes_nothing() {
        for far in [false, true] {
            let mut room = items();
            if far {
                // Then the step holds the whole workbook.
                room.views[0].add_sheet();
                put_on_item(&mut room.views[0], "far rule", 4, 5);
                room.sync();
            }
            room.views[1].shift_rows(0, 1, 1);
            room.views[1].shift_rows(0, 7, -1);
            room.views[0].set_input(0, at("F7"), "theirs");
            room.send(0);
            room.send(1);
            room.sync();
            assert_eq!(room.views[1].collab_lost().as_array().unwrap().len(), 1, "far {far}");
            room.views[0].shift_rows(0, 0, 1);
            room.sync();
            let before = room.agree();
            assert_eq!(says(&room.views[1], "A3"), "item2");
            assert!(!room.views[1].undo(), "far {far}");
            assert_eq!(room.views[1].undo_stays(), Stays::Nothing, "far {far}");
            assert!(!room.views[1].redo(), "far {far}");
            room.sync();
            assert_eq!(room.agree(), before, "far {far}");
        }
    }

    /// Two people type words and formulas, and insert and delete rows, columns and sheets: undoing
    /// all that one did leaves what the other typed in their own cells, each beside its own item, and
    /// every copy the same.
    #[test]
    fn random_undo_leaves_what_others_typed() {
        let first = std::env::var("FIRST").ok().and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
        each_case(first..first + u64::from(rounds()), |round| {
            let mut seed = (round + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut next = |n: u32| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed % u64::from(n)) as u32
            };
            let mut room = items();
            // Every other time something on another sheet is about the first, so rows and columns that go in
            // or out hold the whole workbook.
            if round % 2 == 1 {
                room.views[0].add_sheet();
                put_on_item(&mut room.views[0], "far rule", 4, 5);
                put_on_item(&mut room.views[0], "far chart", 4, 5);
                room.sync();
            }
            let mut edit = |v: &mut SheetsView, who: usize, step: usize| {
                let word = format!("w{who}-{step}.");
                let sheet = next(v.sheets().len() as u32) as usize;
                // Each types in columns of their own, but now and then anywhere.
                let col = if next(6) == 0 { next(6) } else { 1 + 2 * who as u32 + next(2) };
                let cell = CellRef::new(next(7), col);
                match next(15) {
                    // Person 0's own look, and a reference that says which item it's to.
                    12 if who == 0 => {
                        let italic = FormatPatch { italic: Some(true), ..Default::default() };
                        v.format(sheet, Range { start: cell, end: cell }, &italic);
                    }
                    13 if who == 0 => v.set_row_height(sheet, next(9), Some(77.0)),
                    14 if who == 0 && v.sheets().len() > 1 => {
                        let of = items_in(v);
                        if let Some((row, n)) = of.get(next(of.len().max(1) as u32) as usize) {
                            // Often over one that's there, which the other's rows have moved.
                            let row_to = 20 + next(3);
                            v.set_input(1, CellRef::new(row_to, 7), &format!("=Sheet1!A{}", row + 1));
                            v.set_input(1, CellRef::new(row_to, 8), &format!("is item{n}"));
                        }
                    }
                    0 => v.shift_rows(sheet, next(6), 1 + i64::from(next(2))),
                    1 if who == 1 => v.shift_rows(sheet, 5 + next(4), -1),
                    2 if who == 1 && next(3) == 0 => v.shift_cols(sheet, next(6), 1),
                    3 if next(3) == 0 && v.sheets().len() < 3 => v.add_sheet(),
                    4 => v.set_input(sheet, cell, &format!("=A{}", 1 + next(6))),
                    5 => v.format(sheet, Range { start: cell, end: cell }, &FormatPatch { bold: Some(true), ..Default::default() }),
                    6 => v.set_input(sheet, cell, ""),
                    _ => v.set_input(sheet, cell, &word),
                }
                next(3)
            };
            for step in 0..10 {
                let who = step % 2;
                match edit(&mut room.views[who], who, step) {
                    0 => {}
                    1 => room.send(who),
                    _ => room.sync(),
                }
            }
            room.sync();
            room.agree();
            let words = |v: &SheetsView, who: &str| -> Vec<String> {
                let cells = v.sheets().iter().flat_map(|s| s.rows.iter().flat_map(|r| r.cells.iter()));
                cells.filter_map(|c| if let Value::Text(t) = &c.value { t.starts_with(who).then(|| t.to_string()) } else { None }).collect()
            };
            // How much of person 0's look there is, and which references say something else.
            let look = |v: &SheetsView| {
                let italic = |c: &SheetCell| c.style.is_some_and(|s| crate::excel(&v.doc).unwrap().styles.format(s).font.italic);
                let cells = v.sheets().iter().flat_map(|s| s.rows.iter().flat_map(|r| r.cells.iter())).filter(|c| italic(c)).count();
                let tall = v
                    .sheets()
                    .iter()
                    .flat_map(|s| s.rows.iter())
                    .filter(|r| r.origin.get().is_some_and(|o| o.attr("ht").is_some()))
                    .count();
                (cells, tall)
            };
            let wrong = |v: &SheetsView| -> usize {
                let Some(s) = v.sheets().get(1) else { return 0 };
                let mut wrong = 0;
                for r in &s.rows {
                    // The reference is beside what it's to, wherever columns moved them.
                    let says = |col: u32| r.cells.iter().find(|c| c.col == col).map(|c| c.value.display().to_string());
                    let label = |c: &SheetCell| c.value.display().strip_prefix("is ").map(str::to_string);
                    let of = r.cells.iter().find_map(|c| Some((says(c.col.checked_sub(1)?).unwrap_or_default(), label(c)?)));
                    wrong += usize::from(of.is_some_and(|(says, item)| says != item));
                }
                wrong
            };
            let (looked, pointed) = (look(&room.views[0]), wrong(&room.views[0]));
            let before = words(&room.views[0], "w0-");
            while room.views[1].undo() {
                if next_bool(&mut room, round) {
                    room.sync();
                }
            }
            room.sync();
            room.agree();
            let after = words(&room.views[0], "w0-");
            for w in &before {
                assert!(after.contains(w), "round {round}: {w} {before:?} {after:?}");
            }
            let now = look(&room.views[0]);
            assert!(now.0 >= looked.0 && now.1 >= looked.1, "round {round}: {looked:?} {now:?}");
            assert!(wrong(&room.views[0]) <= pointed, "round {round}: a reference was left behind");
            assert_eq!(misplaced(&room.views[0]), Vec::<String>::new(), "round {round}");
            while room.views[1].redo() {}
            room.sync();
            room.agree();
            let after = words(&room.views[0], "w0-");
            for w in &before {
                assert!(after.contains(w), "round {round}, redone: {w} {before:?} {after:?}");
            }
        });
    }

    /// Whether to sync now: often, but not each time, and the same each run.
    fn next_bool(room: &mut Room, round: u64) -> bool {
        !(room.seq + round).is_multiple_of(3)
    }

    fn tables(v: &SheetsView) -> Vec<Vec<u8>> {
        let pkg = v.doc.package.as_ref().unwrap();
        crate::tables::parts(pkg, &v.sheets()[0]).iter().map(|(_, part)| pkg.part(part).unwrap().to_vec()).collect()
    }

    /// Deletes items 1, 2 and 4 through a filter that leaves item 3 out, after copy 0 did `first`.
    fn delete_through_a_filter(first: &dyn Fn(&mut SheetsView)) -> Room {
        let mut room = items();
        room.views[0].add_sheet();
        (5..8).for_each(|r| room.views[0].set_input(0, CellRef::new(r, 0), &format!("item{}", r + 1)));
        hide_every_other(&mut room.views[0]);
        room.views[0].create_table(0, Range::parse("D6:E8").unwrap()).unwrap();
        room.views[0].set_input(1, at("A1"), "=Sheet1!A5");
        room.sync();
        first(&mut room.views[0]);
        room.views[1].delete_visible_rows(0, 0..=3);
        room.send(0);
        room.send(1);
        room.sync();
        room.agree();
        for v in &room.views[1..] {
            assert_eq!(crate::names(&v.doc), crate::names(&room.views[0].doc));
            assert_eq!(tables(v), tables(&room.views[0]));
        }
        room
    }

    fn column_a(v: &SheetsView) -> String {
        (1..9).map(|r| says(v, &format!("A{r}"))).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("|")
    }

    #[test]
    fn hidden_rows_show_though_someone_deleted_one() {
        let mut v = SheetsView::blank(office_core::model::Kind::Sheets);
        (0..5).for_each(|r| v.set_input(0, CellRef::new(r, 0), &format!("item{}", r + 1)));
        v.hide_lines(0, true, 1..=3, true).unwrap();
        let mut room = Room::new(&v.save().unwrap(), 2);
        room.views[0].shift_rows(0, 2, -1);
        room.views[1].hide_lines(0, true, 0..=4, false).unwrap();
        room.send(0);
        room.send(1);
        room.sync();
        room.agree();
        for v in &room.views {
            assert!(!v.sheets()[0].rows.iter().any(crate::view::filter::is_hidden));
            assert_eq!(v.collab_lost(), json!([]));
        }
    }

    #[test]
    fn rows_group_and_fold_though_someone_deleted_one() {
        type Edit = fn(&mut SheetsView);
        type Groups = &'static [(u8, u32, u32, bool)];
        let cases: [(&str, Edit, Groups); 5] = [
            ("a width", |v| v.set_column_width(0, 3, Some(200.0)), &[(1, 1, 3, false)]),
            ("grouped", |v| v.group_lines(0, true, 2..=3, true).unwrap(), &[(1, 1, 3, false), (2, 2, 2, false)]),
            ("folded", |v| v.fold_group(0, true, 1, 1, true).unwrap(), &[(1, 1, 3, true)]),
            (
                "grouped, then folded",
                |v| {
                    v.group_lines(0, true, 2..=3, true).unwrap();
                    v.fold_group(0, true, 2, 2, true).unwrap();
                },
                &[(1, 1, 3, false), (2, 2, 2, true)],
            ),
            (
                "folded, opened and made taller",
                |v| {
                    v.fold_group(0, true, 1, 1, true).unwrap();
                    v.fold_group(0, true, 1, 1, false).unwrap();
                    v.set_row_height(0, 3, Some(50.0));
                },
                &[(1, 1, 3, false)],
            ),
        ];
        for (what, edit, want) in cases {
            for deletion_first in [true, false] {
                let mut v = SheetsView::blank(office_core::model::Kind::Sheets);
                (0..6).for_each(|r| v.set_input(0, CellRef::new(r, 0), &format!("item{}", r + 1)));
                v.group_lines(0, true, 1..=4, true).unwrap();
                let mut room = Room::new(&v.save().unwrap(), 2);
                room.views[0].shift_rows(0, 2, -1);
                edit(&mut room.views[1]);
                room.send(usize::from(!deletion_first));
                room.send(usize::from(deletion_first));
                room.sync();
                room.agree();
                for v in &mut room.views {
                    let groups: Vec<_> = v.grid(0).row_groups.iter().map(|g| (g.level, g.start, g.end, g.folded)).collect();
                    assert_eq!((groups.as_slice(), v.collab_lost()), (want, json!([])), "{what}, deletion first {deletion_first}");
                }
            }
        }
    }

    /// Two people who change a sheet's page setup at once each keep what they changed, in the file's order.
    #[test]
    fn page_setup_options_changed_at_once_all_stay() {
        use crate::view::page_setup::{ErrorsAs, HeaderPicture, PagePatch};
        let patch = |json: &str| serde_json::from_str::<PagePatch>(json).unwrap();
        for first in [0, 1] {
            let mut room = items();
            let media = room.views[0].add_header_picture("image/png", b"a picture");
            let picture = |place: &str, on: bool| {
                let new = on.then(|| HeaderPicture { media: media.clone(), width: 72.0, height: 36.0 });
                [(place.to_string(), new)].into()
            };
            room.views[0].set_page_setup(0, &PagePatch { pictures: picture("LH", true), ..Default::default() }).unwrap();
            room.sync();
            let mut now = [
                patch(r#"{"draft":true,"margins":{"left":1},"texts":{"oddFooter":"&CFoot"},"rowBreaks":[[2,true]]}"#),
                patch(r#"{"blackAndWhite":true,"margins":{"top":2},"texts":{"oddHeader":"&CHead"},"showBreaks":false,"gridlines":true}"#),
            ];
            now[0].pictures = picture("LH", false);
            now[1].pictures = picture("RF", true);
            for i in [first, 1 - first] {
                room.views[i].set_page_setup(0, &now[i]).unwrap();
                room.send(i);
            }
            room.sync();
            room.agree();
            for v in &mut room.views {
                assert_eq!(v.collab_lost(), json!([]));
                let root = v.sheets()[0].origin.get().unwrap();
                assert!(root.children_in_order(crate::rules::WORKSHEET), "{}", root.to_xml_string());
                let texts = root.child(ns::X, "headerFooter").unwrap().elements().map(|e| e.local.to_string()).collect::<Vec<_>>();
                assert_eq!(texts, ["oddHeader", "oddFooter"]);
                let again = SheetsView::open(&v.save().unwrap(), "b.xlsx").unwrap();
                for v in [&*v, &again] {
                    let p = v.page_setup(0);
                    assert!(p.draft && p.black_and_white && p.gridlines && !p.show_breaks && p.row_breaks == [2], "{p:?}");
                    assert_eq!((p.margins[0], p.margins[2]), (72.0, 144.0));
                    assert_eq!(p.texts.usual, ["&CHead", "&CFoot"]);
                    assert_eq!(p.texts.pictures.keys().collect::<Vec<_>>(), ["RF"]);
                }
            }
            // The same option can only be one of them.
            room.views[0].set_page_setup(0, &patch(r#"{"errors":"blank"}"#)).unwrap();
            room.views[1].set_page_setup(0, &patch(r#"{"errors":"dashes","draft":false}"#)).unwrap();
            room.sync();
            room.agree();
            assert_ne!(room.views[0].page_setup(0).errors, ErrorsAs::Shown);
        }
    }

    #[test]
    fn a_picture_in_a_header_reaches_every_copy() {
        use crate::view::page_setup::{HeaderPicture, PagePatch};
        let mut room = items();
        let media = room.views[0].add_header_picture("image/png", b"a picture");
        let picture = HeaderPicture { media: media.clone(), width: 72.0, height: 36.0 };
        let patch = PagePatch {
            texts: [("oddHeader".to_string(), "&C&G".to_string())].into(),
            pictures: [("CH".to_string(), Some(picture.clone()))].into(),
            ..Default::default()
        };
        room.views[0].set_page_setup(0, &patch).unwrap();
        room.views[1].set_column_width(0, 2, Some(150.0));
        room.sync();
        room.agree();
        for v in &mut room.views {
            assert_eq!(v.collab_lost(), json!([]));
            assert_eq!(v.page_setup(0).texts.pictures.get("CH"), Some(&picture));
            assert_eq!(&*v.media(&media).unwrap().0, b"a picture");
            let again = SheetsView::open(&v.save().unwrap(), "b.xlsx").unwrap();
            assert_eq!(again.page_setup(0).texts.pictures.get("CH"), Some(&picture));
        }
    }

    #[test]
    fn writing_in_a_hidden_row_meets_someone_showing_them() {
        for first in [0, 1] {
            let mut v = SheetsView::blank(office_core::model::Kind::Sheets);
            (0..5).for_each(|r| v.set_input(0, CellRef::new(r, 0), "x"));
            let end = v.grid(0).rows - 1;
            v.hide_lines(0, true, 10..=end, true).unwrap();
            let mut room = Room::new(&v.save().unwrap(), 2);
            room.views[0].set_input(0, at("A31"), "mine");
            room.views[1].hide_lines(0, true, 0..=end, false).unwrap();
            room.send(first);
            room.send(1 - first);
            room.sync();
            room.agree();
            let heights = |v: &mut SheetsView| (0..40).map(|r| v.grid(0).height(r)).collect::<Vec<_>>();
            assert_eq!(heights(&mut room.views[0]), heights(&mut room.views[1]), "{first} first");
            assert!(room.views[0].undo());
            room.sync();
            room.agree();
            assert!(heights(&mut room.views[1]).iter().all(|h| *h > 0.0), "{first} first");
        }
        // One someone else wrote in too stays hidden once it's undone.
        let mut v = SheetsView::blank(office_core::model::Kind::Sheets);
        v.set_input(0, at("A1"), "x");
        let end = v.grid(0).rows - 1;
        v.hide_lines(0, true, 10..=end, true).unwrap();
        let mut room = Room::new(&v.save().unwrap(), 2);
        room.views[0].set_input(0, at("A31"), "mine");
        room.sync();
        room.views[1].set_input(0, at("B31"), "theirs");
        room.sync();
        assert!(room.views[0].undo());
        room.sync();
        room.agree();
        for v in &mut room.views {
            assert_eq!((says(v, "A31"), says(v, "B31"), v.grid(0).height(30)), (String::new(), "theirs".into(), 0.0));
        }
    }

    #[test]
    fn changes_to_the_same_rows_go_beside_each_other() {
        let mut v = SheetsView::blank(office_core::model::Kind::Sheets);
        (0..6).for_each(|r| v.set_input(0, CellRef::new(r, 0), &format!("item{}", r + 1)));
        let mut room = Room::new(&v.save().unwrap(), 2);
        let look = |v: &SheetsView| (0..6).map(|r| crate::row_height(&v.doc, 0, r)).collect::<Vec<_>>();
        room.views[0].hide_lines(0, true, 1..=3, true).unwrap();
        room.views[1].set_row_height(0, 2, Some(80.0));
        room.views[1].hide_lines(0, true, 3..=4, true).unwrap();
        room.send(0);
        room.send(1);
        room.sync();
        room.agree();
        let hidden = |v: &mut SheetsView| v.grid(0).heights.iter().filter(|h| h.1 == 0.0).map(|h| h.0).collect::<Vec<_>>();
        assert_eq!(hidden(&mut room.views[0]), [1, 2, 3, 4]);
        assert_eq!(look(&room.views[0])[2], Some(60.0));
        // Undoing shows the rows it hid, and leaves the height.
        assert!(room.views[0].undo());
        room.sync();
        room.agree();
        assert_eq!((hidden(&mut room.views[1]), look(&room.views[1])[2]), (vec![4], Some(60.0)));
    }

    #[test]
    fn changed_columns_undo_past_what_someone_did_to_others() {
        type Edit = fn(&mut SheetsView);
        let cases: [Edit; 3] = [
            |v| v.set_column_width(0, 1, Some(200.0)),
            |v| v.hide_lines(0, false, 1..=2, true).unwrap(),
            |v| v.group_lines(0, false, 1..=2, true).unwrap(),
        ];
        for (n, edit) in cases.into_iter().enumerate() {
            let mut v = SheetsView::blank(office_core::model::Kind::Sheets);
            v.set_input(0, at("A1"), "item1");
            let mut room = Room::new(&v.save().unwrap(), 2);
            let look = |v: &mut SheetsView| (v.grid(0).width(1), v.grid(0).width(2), v.grid(0).col_groups.len());
            let before = look(&mut room.views[0]);
            edit(&mut room.views[0]);
            let after = look(&mut room.views[0]);
            room.send(0);
            room.sync();
            room.views[1].set_column_width(0, 4, Some(150.0));
            room.send(1);
            room.sync();
            for (undo, want) in [(true, before), (false, after)] {
                assert!(if undo { room.views[0].undo() } else { room.views[0].redo() }, "{n} {undo}");
                room.send(0);
                room.sync();
                room.agree();
                for v in &mut room.views {
                    assert_eq!((look(v), v.grid(0).width(4)), (want, 150.0), "{n}");
                }
            }
            // What someone changed since in the same column stays.
            room.views[1].set_column_width(0, 1, Some(90.0));
            let theirs = look(&mut room.views[1]);
            room.send(1);
            room.sync();
            room.views[0].undo();
            room.send(0);
            room.sync();
            room.agree();
            assert_eq!(look(&mut room.views[0]), theirs, "{n}");
        }
    }

    #[test]
    fn rows_deleted_through_a_filter_go_around_what_someone_did_first() {
        type First = fn(&mut SheetsView);
        // What they did, and where it is after.
        let kept: [(&str, First, &str, &str); 5] = [
            ("typed below", |v| v.set_input(0, at("C5"), "theirs"), "C2", "theirs"),
            ("typed in the row left out", |v| v.set_input(0, at("C3"), "theirs"), "C1", "theirs"),
            ("wrote a formula", |v| v.set_input(0, at("C5"), "=A3&A6"), "C2", "=A1&A3"),
            ("put a row in between", |v| v.shift_rows(0, 2, 1), "A1", ""),
            ("deleted the row left out", |v| v.shift_rows(0, 2, -1), "A1", "item5"),
        ];
        for (what, first, cell, said) in kept {
            let room = delete_through_a_filter(&first);
            let want = if what.starts_with("deleted") { "item5|item6|item7|item8" } else { "item3|item5|item6|item7|item8" };
            for v in &room.views {
                assert_eq!((column_a(v).as_str(), says(v, cell).as_str()), (want, said), "{what}");
                assert_eq!((v.collab_lost(), misplaced(v)), (json!([]), Vec::new()), "{what}");
                let far = crate::formula(&v.doc, 1, at("A1")).unwrap();
                assert_eq!(says(v, far.strip_prefix("Sheet1!").unwrap()), "item5", "{what}");
            }
        }
        // Done again after undoing it, it's the same change.
        let mut room = delete_through_a_filter(&|_| {});
        assert!(room.views[1].undo());
        room.sync();
        assert!(column_a(&room.views[0]).starts_with("item1|item2|item3|"));
        room.views[0].set_input(0, at("C5"), "theirs");
        assert!(room.views[1].redo());
        room.send(0);
        room.send(1);
        room.sync();
        room.agree();
        let v = &room.views[1];
        assert_eq!((column_a(v).as_str(), says(v, "C2"), v.collab_lost()), ("item3|item5|item6|item7|item8", "theirs".into(), json!([])));
        let stopped: [(&str, First); 5] = [
            ("typed in the first run", |v| v.set_input(0, at("C2"), "theirs")),
            ("typed in the second", |v| v.set_input(0, at("C4"), "theirs")),
            ("referred to the first run", |v| v.set_input(0, at("C6"), "=A1")),
            ("referred to the second from another sheet", |v| v.set_input(1, at("C6"), "=Sheet1!A4")),
            ("deleted one of them", |v| v.shift_rows(0, 3, -1)),
        ];
        for (what, first) in stopped {
            let room = delete_through_a_filter(&first);
            assert!(column_a(&room.views[0]).starts_with("item1|item2|item3|"), "{what}");
            assert_eq!(room.views[1].collab_lost().as_array().unwrap().len(), 1, "{what}");
            assert_eq!(room.views[0].collab_lost(), json!([]), "{what}");
        }
    }

    #[test]
    fn a_reference_from_another_sheet_isnt_left_behind_by_a_row() {
        let mut room = items();
        room.views[0].add_sheet();
        room.sync();
        // Sheet2 starts to refer to Sheet1 while a row goes in there, which moves that too.
        room.views[0].set_input(1, at("A1"), "=Sheet1!A5");
        room.views[1].shift_rows(0, 1, 1);
        room.send(0);
        room.send(1);
        room.sync();
        room.agree();
        let far = crate::formula(&room.views[0].doc, 1, at("A1")).unwrap();
        assert_eq!((far.as_str(), says(&room.views[0], "A6")), ("Sheet1!A6", "item5".into()));
        assert_eq!(room.views[1].collab_lost(), json!([]));
    }

    #[test]
    fn typing_in_a_deleted_row_is_kept_to_copy() {
        let mut room = items();
        room.views[0].shift_rows(0, 3, -1);
        room.views[1].set_input(0, at("B4"), "County rate");
        room.send(0);
        room.send(1);
        room.sync();
        room.agree();
        let lost = room.views[1].collab_lost();
        assert_eq!(
            (&lost[0]["gone"], &lost[0]["text"], &lost[0]["restore"]),
            (&json!(true), &json!("County rate"), &json!(false)),
            "{lost}"
        );
        assert_eq!(says(&room.views[1], "B4"), "");
    }

    /// The workbook with formulas for the eight items on its second sheet, shared as Excel saves them when
    /// they're filled.
    fn with_far_group(bytes: &[u8], rows: bool) -> Vec<u8> {
        let first = format!(r#"<f t="shared" si="0" ref="A1:{}">Sheet1!A1</f>"#, if rows { "A8" } else { "H1" });
        let cell = |n: u32| {
            let at = if rows { CellRef::new(n, 0) } else { CellRef::new(0, n) };
            format!(r#"<c r="{at}">{}</c>"#, if n == 0 { &first } else { r#"<f t="shared" si="0"/>"# })
        };
        let cells = match rows {
            true => (0..8).map(|n| format!(r#"<row r="{}">{}</row>"#, n + 1, cell(n))).collect::<String>(),
            false => format!(r#"<row r="1">{}</row>"#, (0..8).map(cell).collect::<String>()),
        };
        let mut pkg = Package::read(bytes).unwrap();
        let sheet = String::from_utf8(pkg.part("xl/worksheets/sheet2.xml").unwrap().to_vec()).unwrap();
        assert!(sheet.contains("<sheetData></sheetData>"), "{sheet}");
        let sheet = sheet.replacen("<sheetData></sheetData>", &format!("<sheetData>{cells}</sheetData>"), 1);
        pkg.replace("xl/worksheets/sheet2.xml", sheet.into_bytes()).unwrap();
        pkg.to_bytes().unwrap()
    }

    /// Rows or columns someone else puts in or takes out rewrite every name and far formula about what's
    /// past them, which doesn't make those theirs.
    #[test]
    fn a_row_a_name_refers_to_is_deleted_past_rows_someone_moved_first() {
        type First = fn(&mut SheetsView, bool);
        fn shift(v: &mut SheetsView, rows: bool, at: u32, n: i64) {
            match rows {
                true => v.shift_rows(0, at, n),
                false => v.shift_cols(0, at, n),
            }
        }
        fn name(v: &mut SheetsView, item: &str, cell: &str) {
            let step = v.rewrite_names(|n, f| if n.name == item { format!("Sheet1!{cell}") } else { f.to_string() });
            let sel = v.sel;
            v.record(vec![step.unwrap()], sel);
        }
        let firsts: [(&str, First, bool); 12] = [
            ("in above", |v, rows| shift(v, rows, 1, 1), true),
            ("in below", |v, rows| shift(v, rows, 6, 2), true),
            ("out above", |v, rows| shift(v, rows, 1, -2), true),
            ("out below", |v, rows| shift(v, rows, 6, -1), true),
            ("in twice", |v, rows| (0..2).for_each(|_| shift(v, rows, 1, 1)), true),
            ("out above and back", |v, rows| (shift(v, rows, 1, -2), assert!(v.undo())).0, true),
            ("out below and back", |v, rows| (shift(v, rows, 6, -1), assert!(v.undo())).0, true),
            ("in above, out and in again", |v, rows| (shift(v, rows, 1, 1), assert!(v.undo() && v.redo())).0, true),
            (
                // Which breaks the name, and undoing it makes that whole.
                "out and back with a name for it too",
                |v, rows| {
                    name(v, "n_item1", if rows { "$A$2+Sheet1!$A$5" } else { "$B$1+Sheet1!$E$1" });
                    v.collab_stage();
                    shift(v, rows, 1, -1);
                    v.collab_stage();
                    assert!(v.undo());
                },
                false,
            ),
            ("another name", |v, rows| name(v, "n_item1", if rows { "$A$2" } else { "$B$1" }), true),
            ("a name for it", |v, rows| name(v, "n_item1", if rows { "$A$5" } else { "$E$1" }), false),
            (
                "a name for it, then in above",
                |v, rows| {
                    name(v, "n_item1", if rows { "$A$5" } else { "$E$1" });
                    shift(v, rows, 1, 1);
                },
                false,
            ),
        ];
        for rows in [true, false] {
            for far in [false, true] {
                for (what, first, goes) in &firsts {
                    let mut room = named_items_along(rows, 2);
                    if far {
                        room = Room::new(&with_far_group(&room.views[0].save().unwrap(), rows), 2);
                    }
                    first(&mut room.views[0], rows);
                    shift(&mut room.views[1], rows, 4, -1);
                    room.send(0);
                    room.send(1);
                    room.sync();
                    room.agree();
                    let what = format!("{what}, rows {rows}, far formulas {far}");
                    assert_eq!(room.views[1].collab_lost().as_array().unwrap().len(), usize::from(!goes), "{what}");
                    for v in &room.views {
                        let cells = v.sheets()[0].rows.iter().flat_map(|r| &r.cells);
                        let there = cells.filter(|c| matches!(&c.value, Value::Text(t) if **t == *"item5")).count();
                        assert_eq!(there, usize::from(!goes), "{what}");
                        let name = crate::names(&v.doc).iter().find(|n| n.name == "n_item5").unwrap();
                        assert_eq!(broken_in(&name.formula), usize::from(*goes), "{what}");
                    }
                    assert_eq!(crate::names(&room.views[0].doc), crate::names(&room.views[1].doc), "{what}");
                }
            }
        }
    }

    /// A table in C3:E8 whose column D says "yes" and "no" in turn, and a second sheet.
    fn with_table(copies: usize) -> Room {
        let mut v = SheetsView::blank(office_core::model::Kind::Sheets);
        for r in 0..6 {
            for c in 0..3 {
                let text = match (r, c) {
                    (0, _) => format!("head{c}"),
                    (_, 1) => if r % 2 == 1 { "yes" } else { "no" }.to_string(),
                    _ => format!("v{r}{c}"),
                };
                v.set_input(0, CellRef::new(2 + r, 2 + c), &text);
            }
        }
        v.add_sheet();
        v.create_table(0, Range::parse("C3:E8").unwrap()).unwrap();
        Room::new(&v.save().unwrap(), copies)
    }

    /// Where the table is, by its file part and as it's saved, and the rows that are hidden.
    fn table_and_hidden(v: &mut SheetsView) -> (String, Vec<u32>) {
        let saved = part(&v.save().unwrap(), "xl/tables/table1.xml");
        assert_eq!(saved, v.doc.package.as_ref().unwrap().part("xl/tables/table1.xml").unwrap());
        let range = office_core::xml::parse(&saved).unwrap().root.attr("ref").unwrap().to_string();
        let hidden = v.sheets()[0].rows.iter().filter(|r| crate::view::filter::is_hidden(r)).map(|r| r.index + 1).collect();
        (range, hidden)
    }

    #[test]
    fn a_change_to_a_table_goes_through_past_rows_and_columns_someone_moved_first() {
        type Edit = fn(&mut SheetsView);
        let filter: Edit = |v| v.set_filter(0, at("D3"), &["no".to_string()], None).unwrap();
        let sort: Edit = |v| v.sort(0, Range::parse("C4:E8").unwrap(), &[crate::view::SortKey { col: 2, desc: true }], None).unwrap();
        let moves: [(&str, Edit, &str, &[u32]); 11] = [
            ("rows in above", |v| v.shift_rows(0, 0, 2), "C5:E10", &[7, 9]),
            ("a row in inside", |v| v.shift_rows(0, 5, 1), "C3:E9", &[5, 8]),
            ("a row in below", |v| v.shift_rows(0, 10, 1), "C3:E8", &[5, 7]),
            ("a row out above", |v| v.shift_rows(0, 0, -1), "C2:E7", &[4, 6]),
            ("a shown row out", |v| v.shift_rows(0, 5, -1), "C3:E7", &[5, 6]),
            ("a hidden row out", |v| v.shift_rows(0, 4, -1), "C3:E7", &[6]),
            ("two hidden rows out", |v| (v.shift_rows(0, 4, -1), v.shift_rows(0, 5, -1)).0, "C3:E6", &[]),
            ("a column in before", |v| v.shift_cols(0, 0, 1), "D3:F8", &[5, 7]),
            ("a column in inside", |v| v.shift_cols(0, 3, 1), "C3:F8", &[5, 7]),
            ("a column out inside", |v| v.shift_cols(0, 4, -1), "C3:D8", &[5, 7]),
            ("in and out", |v| (v.shift_rows(0, 5, 1), assert!(v.undo())).0, "C3:E8", &[5, 7]),
        ];
        for (how, change, range, rows) in moves {
            for (what, edit) in [("filter", filter), ("sort", sort)] {
                // A sorted cell that's gone can't be put anywhere.
                if what == "sort" && ["a shown row out", "a hidden row out", "two hidden rows out", "a column out inside"].contains(&how) {
                    continue;
                }
                let mut room = with_table(3);
                change(&mut room.views[0]);
                edit(&mut room.views[1]);
                room.send(0);
                room.send(1);
                room.sync();
                room.agree();
                let rows = if what == "filter" { rows } else { &[] };
                for v in &mut room.views {
                    assert_eq!(table_and_hidden(v), (range.to_string(), rows.to_vec()), "{what}, {how}");
                    assert_eq!(v.collab_lost(), json!([]), "{what}, {how}");
                }
                // The same as when it's made first.
                let mut alone = with_table(1);
                edit(&mut alone.views[0]);
                change(&mut alone.views[0]);
                assert_eq!(room.normalized(2), alone.normalized(0), "{what}, {how}");
                let table = |v: &mut SheetsView| String::from_utf8(part(&v.save().unwrap(), "xl/tables/table1.xml")).unwrap();
                assert_eq!(table(&mut room.views[2]), table(&mut alone.views[0]), "{what}, {how}");
            }
        }
    }

    /// A whole table that was deleted comes back where its file part says it is. When something elsewhere refers
    /// to it and someone's rows have moved that place, it stays deleted, with the note.
    #[test]
    fn a_deleted_table_comes_back_where_its_part_says() {
        for (at_row, n) in [(0, 1), (2, 1), (0, -1), (12, 1)] {
            for far in [false, true] {
                let what = format!("{n} at {at_row}, far {far}");
                let mut room = with_table(2);
                if far {
                    room.views[0].set_input(1, at("A1"), "=Sheet1!D4");
                }
                room.views[0].shift_rows(0, 2, -6);
                room.sync();
                let deleted = room.agree();
                room.views[1].shift_rows(0, at_row, n);
                assert!(room.views[0].undo(), "{what}");
                room.send(1);
                room.send(0);
                room.sync();
                let stays = far && at_row < 12;
                assert_eq!(room.agree() == deleted, stays, "{what}");
                assert_eq!(room.views[0].collab_lost().as_array().unwrap().len(), usize::from(stays), "{what}");
                if !stays {
                    assert_eq!(table_and_hidden(&mut room.views[1]).0, "C3:E8", "{what}");
                    assert_eq!(says(&room.views[1], "C4"), says(&with_table(1).views[0], "C4"), "{what}");
                }
            }
        }
    }

    /// Without the column, the table looks the same whichever filter was on it.
    #[test]
    fn a_filtered_column_doesnt_come_back_over_a_newer_filter() {
        type Edit = fn(&mut SheetsView);
        fn table(v: &SheetsView) -> String {
            String::from_utf8(v.doc.package.as_ref().unwrap().part("xl/tables/table1.xml").unwrap().to_vec()).unwrap()
        }
        let filter: Edit = |v| v.set_filter(0, at("D3"), &["yes".to_string()], None).unwrap();
        let newer: [(&str, bool, Edit); 4] = [
            ("another filter", true, filter),
            ("no filter", true, |v| v.clear_filter(0, at("D3")).unwrap()),
            ("the first filter", false, filter),
            ("nothing about it", true, |v| v.set_input(0, at("A1"), "typed")),
        ];
        for (what, filtered, change) in newer {
            for (when, sent, arrives_first) in
                [("undone at once", false, false), ("undone while it's sent", true, false), ("undone after the filter came", true, true)]
            {
                let how = format!("{what}, {when}");
                let mut room = with_table(2);
                if filtered {
                    room.views[0].set_filter(0, at("D3"), &["no".to_string()], None).unwrap();
                    room.sync();
                }
                room.views[1].shift_cols(0, 3, -1);
                let gone = (table(&room.views[1]), table_and_hidden(&mut room.views[1]).1);
                if sent {
                    room.views[1].collab_stage();
                }
                if !arrives_first {
                    assert!(room.views[1].undo(), "{how}");
                }
                change(&mut room.views[0]);
                let theirs = (table(&room.views[0]), table_and_hidden(&mut room.views[0]).1);
                room.send(0);
                if arrives_first {
                    room.deliver();
                    room.views[1].undo();
                }
                room.sync();
                room.agree();
                // An undo made before theirs came goes with the deletion, or leaves the column deleted. One made
                // after brings it back as they left it.
                let kept = what == "nothing about it" || arrives_first;
                let want = if kept || !sent { theirs } else { gone };
                for v in &mut room.views {
                    assert_eq!((table(v), table_and_hidden(v).1), want, "{how}");
                }
                let v = &room.views[1];
                let told = v.collab_lost() != json!([]) || v.undo_stays == Stays::All;
                assert_eq!(told, !kept, "{how}");
            }
        }
    }

    /// What a crash finds on the disk can be from before the last changes went out.
    #[test]
    fn an_older_value_doesnt_come_back_over_a_newer_one() {
        let b = book();
        let mut room = Room::new(&b, 2);
        let mut net = collab::TestNet::new(&[0.0, 10.0]);
        let v = &mut room.views[1];
        for (cell, text) in [("B9", "on its way"), ("A9", "1")] {
            v.set_input(0, at(cell), text);
        }
        net.flush(&mut room, 1);
        room.views[1].set_input(0, at("A9"), "2");
        let noted = net.note(&mut room, 1);
        net.settle(&mut room);
        room.views[1].set_input(0, at("A9"), "3");
        net.settle(&mut room);
        net.crash(&mut room, 1, SheetsView::open(&b, "Book.xlsx").unwrap(), &noted);
        assert!(!room.views[1].collab_pending());
        net.back(&mut room, 1);
        net.settle(&mut room);
        for v in &room.views {
            assert_eq!(v.cell_info(0, at("A9")).display, "3");
            assert_eq!(v.cell_info(0, at("B9")).display, "on its way");
        }
    }

    /// Anything people do in a workbook, `text` too.
    fn random_edit(v: &mut SheetsView, next: collab::TestDice, text: &str) {
        let sheet = next(v.sheets().len() as u32) as usize;
        let cell = CellRef::new(next(8), 1 + next(4));
        match next(26) {
            22 => v.set_input(sheet, cell, &format!("=SEQUENCE({},{})", 1 + next(3), 1 + next(2))),
            23 => v.set_input(sheet, cell, &format!("=A{0}:B{0}", 1 + next(8))),
            24 => {
                let formulas = ["=SORT(B1:B4)", "=INDIRECT(\"B1:B3\")", "=UNIQUE(A:A)", "=FILTER(A:A,A:A<>\"\")", "=B2#", "=A:A"];
                v.set_input(sheet, CellRef::new(cell.row, 6 + cell.col), formulas[next(6) as usize]);
            }
            25 => {
                let range = Range { start: cell, end: CellRef::new(cell.row + next(3), cell.col + next(2)) };
                let (copied, held) = v.copy(sheet, range, None);
                v.paste_as(sheet, range, &copied, held, super::super::PasteKind::Values);
            }
            20 if v.grid(0).filters.is_empty() => hide_every_other(v),
            20 | 21 => {
                let from = next(4);
                v.delete_visible_rows(0, from..=from + 3);
            }
            0 | 1 => v.shift_rows(sheet, next(7), 1 + i64::from(next(2))),
            2 => v.shift_rows(sheet, next(8), -1),
            3 => v.shift_cols(sheet, 1 + next(4), if next(2) == 0 { 1 } else { -1 }),
            4 if v.sheets().len() < 3 => v.add_sheet(),
            5 | 6 => v.set_input(sheet, cell, &format!("=A{}+B{}", 1 + next(8), 1 + next(8))),
            7 => v.set_input(sheet, cell, &format!("=Sheet1!B{}", 1 + next(8))),
            8 => v.format(sheet, Range { start: cell, end: cell }, &FormatPatch { bold: Some(true), ..Default::default() }),
            9 => _ = v.undo(),
            10 => _ = v.redo(),
            11 => v.paste(sheet, Range { start: cell, end: cell }, "p\tq\nr\ts", None),
            // What's on an item says which.
            12..=17 => {
                let items = items_in(v);
                if let Some((row, n)) = items.get(next(items.len().max(1) as u32) as usize) {
                    let kind = KINDS[next(KINDS.len() as u32) as usize];
                    // Each on its own sheet still.
                    if !kind.starts_with("far") || v.sheets().len() > 1 {
                        put_on_item(v, kind, *row, *n);
                    }
                }
            }
            _ => v.set_input(sheet, cell, text),
        }
    }

    /// Copies split, both sides go on, and then come together (`collab::adopt`): they all end up the same.
    #[test]
    fn random_histories_that_split_come_together() {
        each_case(collab::TestNet::rounds(60), |round| {
            let mut next = {
                let mut seed = (u64::from(round) + 7).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
                move |n: u32| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    (seed % u64::from(n)) as u32
                }
            };
            let mut step = 0;
            let edit = |v: &mut SheetsView, i: usize, next: collab::TestDice| {
                step += 1;
                random_edit(v, next, &format!("w{i}-{step}"));
            };
            let split = collab::TestSplit::story(&mut next, || named_items(1).0.views.remove(0), edit, |_, _| {});
            assert!(split.views.iter().all(|v| !v.collab_pending()), "round {round}");
            let room = Room(collab::TestRoom { views: split.views, seq: 0, queue: Vec::new(), had: Vec::new() });
            for i in 1..room.views.len() {
                assert_eq!(room.normalized(i), room.normalized(0), "round {round}: copy {i}");
            }
        });
    }

    /// Three copies, each getting the changes in its own time, type values and formulas, format,
    /// insert and delete rows, columns and sheets, undo and redo: they always end up the same.
    /// Each item keeps what was typed beside it.
    #[test]
    fn random_edits_on_slow_connections_converge() {
        let first = std::env::var("FIRST").ok().and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
        each_case(first..first + u64::from(rounds()), |round| {
            let mut seed = (round + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut next = |n: u32| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed % u64::from(n)) as u32
            };
            let mut room = named_items(3);
            // What the relay has ordered, and how much of it each copy has.
            let mut log: Vec<serde_json::Value> = Vec::new();
            let mut got = [0usize; 3];
            let (mut noted, mut run) = ((0, json!([])), 0);
            for step in 0..50 {
                let i = next(3) as usize;
                // In some, one crashes, with what it had unsent a while before. It then hears all there is.
                if round % 4 == 0 && next(6) == 0 {
                    if next(2) == 0 {
                        run += 1;
                        let fresh = named_items(1).0.views.remove(0);
                        room.views[1] = collab::after_crash(fresh, 1, &log[..got[1]], &noted, run);
                        room.views[1].collab_receive_all(&log[got[1]..]);
                        got[1] = log.len();
                    }
                    noted = (got[1], room.views[1].collab_unsent());
                }
                // Every other round, copies quit in the middle of it all and go on where they were.
                if round % 2 == 1 && next(8) == 0 {
                    let was = room.normalized(i);
                    let fresh = named_items(1).0.views.remove(0);
                    collab::go_on(&mut room.views[i], i, fresh, &log[..got[i]], log.len() as u64);
                    assert_eq!(room.normalized(i), was, "round {round}, step {step}");
                }
                if next(2) == 0 {
                    if got[i] < log.len() {
                        // Often several at once, as after a while without a connection.
                        let to = if next(3) == 0 { log.len() } else { got[i] + 1 };
                        // Every other time all at once, as after a very long while.
                        let work = if to.is_multiple_of(2) { 0 } else { usize::MAX };
                        room.views[i].replica.as_mut().unwrap().set_work(work);
                        room.views[i].collab_receive_all(&log[got[i]..to]);
                        got[i] = to;
                    }
                } else {
                    let v = &mut room.views[i];
                    random_edit(v, &mut next, &format!("w{i}-{step}"));
                }
                if let Some(op) = room.views[i].collab_take() {
                    log.push(json!({ "seq": log.len() + 1, "client": format!("c{i}"), "id": op["id"], "base": op["base"], "steps": op["steps"] }));
                }
            }
            loop {
                for (v, got) in room.views.iter_mut().zip(&mut got) {
                    for op in &log[*got..] {
                        v.collab_receive(op);
                    }
                    *got = log.len();
                }
                let before = log.len();
                for (i, v) in room.views.iter_mut().enumerate() {
                    if let Some(op) = v.collab_take() {
                        log.push(json!({ "seq": log.len() + 1, "client": format!("c{i}"), "id": op["id"], "base": op["base"], "steps": op["steps"] }));
                    }
                }
                if log.len() == before {
                    break;
                }
            }
            for i in 1..3 {
                assert_eq!(room.normalized(i), room.normalized(0), "round {round}: copy {i}");
            }
            // An array says it fills the cells from its own on.
            for (row, c) in
                room.views[0].sheets().iter().flat_map(|s| s.rows.iter().flat_map(|r| r.cells.iter().map(move |c| (r.index, c))))
            {
                let range = c.origin.get().and_then(|o| o.child(ns::X, "f")).and_then(|f| Range::parse(f.attr("ref")?));
                assert!(range.is_none_or(|r| r.start == CellRef::new(row, c.col)), "round {round}: {row} {c:?}");
            }
            // The file is what's on screen, arrays and all.
            let shown = |v: &SheetsView| -> Vec<String> {
                let sheets = (0..v.sheets().len()).flat_map(|s| (0..24).flat_map(move |r| (0..16).map(move |c| (s, CellRef::new(r, c)))));
                let cells = sheets.map(|(s, at)| (s, at, v.cell_info(s, at))).filter(|(.., info)| !info.input.is_empty());
                // An error with no name in files, as a value, is another one there.
                let input = |text: String| if matches!(&*text, "#SPILL!" | "#CALC!") { "#VALUE!".to_string() } else { text };
                cells.map(|(s, at, info)| format!("{s} {at} {}", input(info.input))).collect()
            };
            let now = shown(&room.views[0]);
            let saved = SheetsView::open(&room.views[0].save().unwrap(), "Book.xlsx").unwrap();
            assert_eq!(shown(&saved), now, "round {round}: the file");
            for v in &room.views {
                assert_eq!(misplaced(v), Vec::<String>::new(), "round {round}");
                assert_eq!(crate::names(&v.doc), crate::names(&room.views[0].doc), "round {round}");
            }
        });
    }

    #[test]
    fn what_was_typed_while_a_change_was_out_of_place_moves_past_it() {
        let mut room = items();
        room.views[0].shift_rows(0, 1, -1);
        room.sync();
        // Copy 0 puts the row back. Copy 1's size for the sheet comes first, so that can't go in, and then
        // copy 1 undoes the size, so it can.
        assert!(room.views[0].undo());
        room.views[1].set_sheet_size(0, 40, 12);
        room.send(1);
        room.send(0);
        let undo_row = room.queue.pop().unwrap();
        room.deliver();
        assert_eq!(says(&room.views[0], "A4"), "item5");
        room.views[0].set_input(0, at("B4"), "note5");
        assert!(room.views[1].undo());
        room.send(1);
        room.queue.push(undo_row);
        let first = room.seq + 1 - room.queue.len() as u64;
        for (n, op) in room.queue.iter_mut().enumerate() {
            op["seq"] = json!(first + n as u64);
        }
        room.sync();
        room.agree();
        assert_eq!((says(&room.views[0], "A5"), says(&room.views[0], "B5")), ("item5".into(), "note5".into()));
    }

    #[test]
    fn redo_the_selection_and_typing_follow_a_lost_row_of_ones_own() {
        let mut room = items();
        // The last item, so that nothing says where it was but the history.
        room.views[1].shift_rows(0, 0, 2);
        room.views[1].set_input(0, at("B6"), "note4");
        assert!(room.views[1].undo());
        room.views[1].select(0, (5, 1), (5, 1));
        room.views[1].typing_started(0, at("B6"));
        // Someone writes in the sheet's last row, so these can't go in.
        room.views[0].set_input(0, CellRef::new(crate::MAX_ROWS - 1, 5), "last");
        room.send(0);
        room.sync();
        room.agree();
        assert_eq!(says(&room.views[1], "A4"), "item4");
        assert_eq!(room.views[1].sel.focus, (3, 1));
        assert_eq!(room.views[1].typing_moved(["x"]), Some((Some((0, at("B4"))), ["x".into()])));
        assert!(room.views[1].redo());
        room.sync();
        room.agree();
        assert_eq!(says(&room.views[0], "B4"), "note4");
    }

    #[test]
    fn typing_after_undoing_a_deletion_goes_past_rows_someone_put_in_below() {
        let mut room = items();
        // Copy 1 deletes the first row and puts it back, then types beside the last item. Someone
        // put rows in below that, without having seen any of it.
        room.views[1].shift_rows(0, 0, -1);
        room.send(1);
        assert!(room.views[1].undo());
        // As the page does after each edit.
        room.send(1);
        room.views[1].set_input(0, at("B5"), "note5");
        room.views[0].shift_rows(0, 5, 2);
        room.send(0);
        room.sync();
        room.agree();
        assert_eq!((says(&room.views[0], "A5"), says(&room.views[0], "B5")), ("item5".into(), "note5".into()));
    }

    /// Undoing the deletion of what's filtered, or has widths and rules, brings it back as someone left it who
    /// changed that before the deletion reached them, not as it was.
    #[test]
    fn what_was_deleted_comes_back_as_someone_left_it_before_that() {
        type Edit = fn(&mut SheetsView);
        fn markup(v: &SheetsView) -> (String, Vec<String>, Vec<Vec<u8>>) {
            let s = &v.sheets()[0];
            let rows = s.rows.iter().filter_map(|r| Some(format!("{} {}", r.index, r.origin.get()?.attr("hidden")?)));
            // The order of widths, rules and the filter in the file is the same whoever wrote them.
            (s.origin.get().map(Element::to_xml_string).unwrap_or_default(), rows.collect(), tables(v))
        }
        let open = |table: bool| {
            let mut room = with_table(2);
            if !table {
                let v = &mut room.views[0];
                let cells: Vec<(CellRef, String)> = every(&v.sheets()[0]).into_iter().map(|at| (at, says(v, &at.to_string()))).collect();
                let mut v = SheetsView::blank(office_core::model::Kind::Sheets);
                cells.iter().for_each(|(at, text)| v.set_input(0, *at, text));
                v.add_sheet();
                v.toggle_filter(0, Range::parse("C3:E8").unwrap()).unwrap();
                room = Room::new(&v.save().unwrap(), 2);
            }
            room.views[0].set_filter(0, at("D3"), &["no".to_string()], None).unwrap();
            room.sync();
            room
        };
        let deletions: [(&str, Edit); 4] = [
            ("the column", |v| v.shift_cols(0, 3, -1)),
            ("all columns", |v| v.shift_cols(0, 2, -3)),
            ("the header row", |v| v.shift_rows(0, 2, -1)),
            ("the sheet", |v| v.delete_sheet(0)),
        ];
        let changes: [(&str, Edit); 3] = [
            ("filter", |v| v.set_filter(0, at("D3"), &["yes".to_string()], None).unwrap()),
            ("width", |v| v.set_column_width(0, 3, Some(200.0))),
            ("rule", |v| {
                let rule = crate::rules::RuleSpec {
                    range: "D3:D3".into(),
                    kind: "expression".into(),
                    value1: "=D3=1".into(),
                    fill: Some("FF0000".into()),
                    ..Default::default()
                };
                v.set_conditional(0, None, &rule).unwrap();
            }),
        ];
        for table in [true, false] {
            for (gone, delete) in deletions {
                for (what, change) in changes {
                    // The undo made before theirs came, or after.
                    for after in [false, true] {
                        let how = format!("{what} on {gone}, table {table}, undone after it came {after}");
                        let mut room = open(table);
                        delete(&mut room.views[1]);
                        room.views[1].collab_stage();
                        change(&mut room.views[0]);
                        let want = markup(&room.views[0]);
                        room.send(0);
                        if after {
                            room.deliver();
                        }
                        assert!(room.views[1].undo(), "{how}");
                        room.sync();
                        room.agree();
                        let told = room.views[1].collab_lost() != json!([]);
                        assert!(!told || !after, "{how}");
                        for v in &room.views {
                            assert!(told || markup(v) == want, "{how}: {:?} {want:?}", markup(v));
                        }
                    }
                }
            }
        }
    }

    fn every(s: &Sheet) -> Vec<CellRef> {
        s.rows.iter().flat_map(|r| r.cells.iter().map(|c| CellRef::new(r.index, c.col))).collect()
    }

    /// An agent's rows on two sheets go back with what refers to them on a third, names and a table, also
    /// when someone else's rows past the last one used reach the relay just before.
    #[test]
    fn undoing_an_agents_rows_on_two_sheets_takes_what_refers_to_them_back() {
        let about = |v: &SheetsView| (crate::names(&v.doc).to_vec(), inputs(v, 1), inputs(v, 2), tables(v));
        let open = || {
            let mut room = named_items(3);
            room.views[0].add_sheet();
            for n in 0..8 {
                room.views[0].set_input(1, CellRef::new(n, 0), &format!("other{n}"));
                room.views[0].set_input(2, CellRef::new(n, 3), &format!("=Sheet1!A{0}&Sheet2!A{0}", n + 1));
            }
            room.views[0].create_table(0, Range::parse("A1:A8").unwrap()).unwrap();
            room.sync();
            room.views[1].collab_watch("c0");
            room
        };
        for (one, two) in [(-4, 1), (4, -3), (-4, -3), (4, 2)] {
            for theirs in [None, Some((0, 2)), Some((1, 2))] {
                let what = format!("{one} and {two}, theirs {theirs:?}");
                let (mut room, mut want) = (open(), open());
                room.views[0].shift_rows(0, 1, one);
                room.sync();
                room.views[0].shift_rows(1, 2, two);
                room.sync();
                if let Some((sheet, n)) = theirs {
                    let end = 8 + if sheet == 0 { one } else { two };
                    room.views[2].shift_rows(sheet, end as u32 + 1, n);
                    want.views[2].shift_rows(sheet, 9, n);
                    want.sync();
                }
                assert_eq!(room.views[1].collab_undo("c0", 0, false).kept, 0, "{what}");
                room.send(2);
                room.sync();
                room.agree();
                for v in &room.views {
                    assert_eq!(v.collab_lost(), json!([]), "{what}");
                    assert_eq!(about(v), about(&want.views[0]), "{what}");
                }
                if theirs.is_none() {
                    assert!(room.views[1].undo() && room.views[1].redo(), "{what}");
                    room.sync();
                    room.agree();
                    assert_eq!(about(&room.views[0]), about(&want.views[0]), "{what}");
                }
            }
        }
    }

    fn set_on(room: &mut Room, i: usize, sheet: usize, cell: &str, text: &str) {
        room.views[i].set_input(sheet, at(cell), text);
        room.sync();
    }

    /// What the table's part in each copy calls its columns, once that's checked to be what the header cells say.
    fn headers(room: &Room) -> Vec<String> {
        let one = |v: &SheetsView| {
            let xml = office_core::xml::parse(v.doc.package.as_ref().unwrap().part("xl/tables/table1.xml").unwrap()).unwrap().root;
            let range = crate::tables::range(&xml).unwrap();
            let on = v.table_sheet("xl/tables/table1.xml").unwrap();
            let columns = xml.child(ns::X, "tableColumns").unwrap().children_named(ns::X, "tableColumn");
            let names: Vec<String> = columns.map(|c| c.attr("name").unwrap().to_string()).collect();
            // One without a header row says them only there.
            let shown = if xml.attr("headerRowCount") == Some("0") { &[] } else { names.as_slice() };
            for (col, name) in (range.start.col..).zip(shown) {
                let said = v.sheets()[on].value(CellRef::new(range.start.row, col)).display();
                assert!(said == *name, "{said:?} is called {name:?}");
            }
            names
        };
        let all: Vec<_> = room.views.iter().map(one).collect();
        assert!(all.iter().all(|names| *names == all[0]), "{all:?}");
        all[0].clone()
    }

    #[test]
    fn headers_two_people_type_over_at_once_rename_both_columns() {
        let mut room = with_table(2);
        room.views[0].set_input(1, at("A1"), "=COUNTA(Table1[head0])");
        room.views[0].set_input(1, at("A2"), "=COUNTA(Table1[head2])");
        // One that says both.
        room.views[0].set_input(0, at("G4"), "=Table1[[#This Row],[head0]]&Table1[[#This Row],[head2]]");
        room.sync();
        room.views[0].set_input(0, at("C3"), "mine");
        room.views[1].set_input(0, at("E3"), "theirs");
        room.sync();
        room.agree();
        assert_eq!(headers(&room), ["mine", "head1", "theirs"]);
        assert_eq!(room.views[1].cell_info(0, at("G4")).input, "=Table1[@mine]&Table1[@theirs]");
        assert_eq!(inputs(&room.views[0], 1), "A1==COUNTA(Table1[mine]) A2==COUNTA(Table1[theirs])");
        // Each takes back their own.
        assert!(room.views[0].undo());
        room.sync();
        room.agree();
        assert_eq!(headers(&room), ["head0", "head1", "theirs"]);
        assert_eq!(inputs(&room.views[1], 1), "A1==COUNTA(Table1[head0]) A2==COUNTA(Table1[theirs])");
        assert!(room.views[0].redo());
        room.views[1].shift_cols(0, 0, 1);
        room.sync();
        room.agree();
        assert_eq!(headers(&room), ["mine", "head1", "theirs"]);
        // The same one: the first counts, and the other can be put back.
        room.views[0].set_input(0, at("D3"), "first");
        room.views[1].set_input(0, at("D3"), "second");
        room.send(0);
        room.sync();
        room.agree();
        assert_eq!(headers(&room), ["first", "head1", "theirs"]);
        // A formula changed since stays as it is.
        room.views[0].set_input(1, at("A1"), "=ROWS(Table1[first])");
        room.sync();
        let lost = room.views[1].collab_lost();
        assert_eq!((lost[0]["at"].as_str(), lost[0]["restore"].as_bool()), (Some("D3"), Some(true)), "{lost}");
        assert!(room.views[1].collab_restore(lost[0]["id"].as_u64().unwrap()));
        room.sync();
        room.agree();
        assert_eq!(headers(&room), ["second", "head1", "theirs"]);
        assert_eq!(inputs(&room.views[0], 1), "A1==ROWS(Table1[second]) A2==COUNTA(Table1[theirs])");
        // Two that come to the same name can't both have it.
        room.views[0].set_input(0, at("D3"), "same");
        room.views[1].set_input(0, at("E3"), "Same");
        room.send(0);
        room.sync();
        room.agree();
        assert_eq!(headers(&room), ["same", "head1", "theirs"]);
    }

    #[test]
    fn an_inserted_columns_header_says_its_name_in_every_copy() {
        let mut room = with_table(2);
        room.views[0].shift_cols(0, 3, 1);
        room.sync();
        room.agree();
        assert_eq!(headers(&room), ["head0", "Column1", "head1", "head2"]);
        // Undone and redone, twice.
        for step in 0..4 {
            assert!(if step % 2 == 0 { room.views[0].undo() } else { room.views[0].redo() });
            room.sync();
            room.agree();
            let names: &[&str] = if step % 2 == 0 { &["head0", "head1", "head2"] } else { &["head0", "Column1", "head1", "head2"] };
            assert_eq!(headers(&room), names);
            assert_eq!(room.views[1].collab_lost(), json!([]));
        }
        // Undone after someone else changed the sheet.
        let mut room = with_table(2);
        room.views[0].shift_cols(0, 3, 1);
        room.sync();
        set(&mut room, 1, "A1", "theirs");
        assert!(room.views[0].undo());
        room.sync();
        room.agree();
        assert_eq!(headers(&room), ["head0", "head1", "head2"]);
        // It stays once someone has typed over it.
        let mut room = with_table(2);
        room.views[0].shift_cols(0, 3, 1);
        room.sync();
        set(&mut room, 1, "D3", "Price");
        room.views[0].undo();
        room.sync();
        room.agree();
        assert_eq!(headers(&room), ["head0", "Price", "head1", "head2"]);

        // Two people's at once: the second gets the next name, in its cell as well.
        for first in [0, 1] {
            let mut room = with_table(2);
            room.views[0].shift_cols(0, 3, 1);
            room.views[1].shift_cols(0, 4, 2);
            room.send(first);
            room.sync();
            room.agree();
            let mut names = headers(&room);
            assert_eq!(names.len(), 6);
            names.sort();
            assert_eq!(names[..3], ["Column1", "Column2", "Column3"]);
        }
        // Someone's formula elsewhere about what moves goes along as well.
        for first in [0, 1] {
            let mut room = with_table(2);
            room.views[0].shift_cols(0, 3, 1);
            room.views[1].set_input(1, at("A1"), "=Sheet1!D4");
            room.send(first);
            room.sync();
            room.agree();
            assert_eq!(headers(&room), ["head0", "Column1", "head1", "head2"]);
            assert_eq!(inputs(&room.views[0], 1), "A1==Sheet1!E4");
        }
    }

    #[test]
    fn a_crash_log_without_new_columns_headers_is_still_read() {
        let mut v = with_table(1).views.remove(0);
        v.collab_stop();
        let bytes = v.save().unwrap();
        v.recovery_start();
        v.shift_cols(0, 3, 1);
        let collab::JournalTake::Delta(op) = v.recovery_take() else { panic!() };
        let recovered = |op: &serde_json::Value| {
            let mut v = SheetsView::open(&bytes, "Book.xlsx").unwrap();
            v.recovery_start();
            assert!(v.recovery_apply(op), "{op}");
            v.sheets()[0].value(at("D3")).display().to_string()
        };
        assert_eq!(recovered(&op), "Column1");
        // As Writan 1.1 wrote it.
        let mut old = op.clone();
        old["steps"].as_array_mut().unwrap().pop();
        old["steps"][0]["shift"]["with"] = json!(1);
        assert_eq!(recovered(&old), "");
    }

    #[test]
    fn a_formula_never_says_what_a_column_was_called() {
        for first in [0, 1] {
            let mut room = with_table(2);
            room.views[0].set_input(0, at("C3"), "new");
            room.views[1].set_input(1, at("A1"), "=COUNTA(Table1[head0])");
            room.send(first);
            room.sync();
            room.agree();
            // One that comes second says the new name. A new name that does is lost, and its author hears of it.
            assert_eq!(room.views[0].collab_lost().as_array().unwrap().len(), first, "{first}");
            let (name, said) = if first == 0 { ("new", "A1==COUNTA(Table1[new])") } else { ("head0", "A1==COUNTA(Table1[head0])") };
            assert_eq!((headers(&room)[0].as_str(), inputs(&room.views[0], 1).as_str()), (name, said), "{first}");
        }
        // Nor does one written since, once the new name is undone.
        let mut room = with_table(2);
        room.views[0].set_input(0, at("C3"), "new");
        room.sync();
        set_on(&mut room, 1, 1, "A1", "=COUNTA(Table1[new])");
        for (undo, name) in [(true, "head0"), (false, "new")] {
            assert!(if undo { room.views[0].undo() } else { room.views[0].redo() });
            room.sync();
            room.agree();
            assert_eq!((headers(&room)[0].as_str(), inputs(&room.views[1], 1)), (name, format!("A1==COUNTA(Table1[{name}])")));
        }
    }

    #[test]
    fn undoing_an_agents_header_keeps_the_persons() {
        let agent = |room: &mut Room| {
            let name = crate::view::names::Name { name: "Before".into(), sheet: None, refers: "Table1[head0]".into() };
            room.views[0].set_name(None, Some(name), 0).unwrap();
            room.sync();
            room.views[0].collab_watch("c1");
            set_on(room, 1, 1, "A1", "=COUNTA(Table1[head0])");
            set_on(room, 1, 0, "C3", "agent");
        };
        let mut room = with_table(2);
        agent(&mut room);
        set_on(&mut room, 0, 0, "D3", "mine");
        set_on(&mut room, 0, 1, "B1", "=COUNTA(Table1[agent])+COUNTA(Table1[mine])");
        set_on(&mut room, 0, 0, "E4", "=[@agent]");
        let name = crate::view::names::Name { name: "All".into(), sheet: None, refers: "Table1[agent]".into() };
        room.views[0].set_name(None, Some(name), 0).unwrap();
        room.sync();
        assert_eq!(undo_agent(&mut room), (true, 0));
        assert_eq!(
            (room.views[1].cell_info(0, at("E4")).input, room.views[1].names_shown().remove(0).refers),
            ("=[@head0]".into(), "Table1[head0]".into())
        );
        assert_eq!(headers(&room), ["head0", "mine", "head2"]);
        assert_eq!(inputs(&room.views[1], 1), "B1==COUNTA(Table1[head0])+COUNTA(Table1[mine])");
        // One the person typed over is theirs.
        let mut room = with_table(2);
        agent(&mut room);
        set_on(&mut room, 0, 0, "C3", "mine");
        assert!(undo_agent(&mut room).0);
        assert_eq!(headers(&room), ["mine", "head1", "head2"]);
    }

    #[test]
    fn what_comes_beside_a_columns_new_name_says_it() {
        // Two names in one formula, which need brackets of their own.
        let mut room = with_table(2);
        set(&mut room, 0, "D4", "=[@head0]&[@head2]");
        room.views[0].set_input(0, at("C3"), "my one");
        room.views[1].set_input(0, at("E3"), "their one");
        room.sync();
        room.agree();
        assert_eq!(headers(&room), ["my one", "head1", "their one"]);
        assert_eq!(room.views[0].cell_info(0, at("D4")).input, "=[@[my one]]&[@[their one]]");

        // A formula in the last row, which goes down a row as the table does.
        let mut room = with_table(2);
        room.views[0].set_input(0, at("C3"), "new");
        room.views[0].shift_rows(0, 0, 1);
        room.views[1].set_input(0, at("D8"), "=[@head0]");
        room.send(0);
        room.send(0);
        room.sync();
        room.agree();
        assert_eq!((headers(&room)[0].as_str(), room.views[0].cell_info(0, at("D9")).input), ("new", "=[@new]".into()));

        // One written as the table moves, by either of them, before the new name arrives is still in it.
        let moves: [fn(&mut SheetsView); 2] = [|v| v.move_sheet(0, 1), |v| v.shift_rows(0, 0, 1)];
        for (who, moved) in [(0, moves[0]), (0, moves[1]), (1, moves[0]), (1, moves[1])] {
            let mut room = with_table(2);
            room.views[1].set_input(0, at("D8"), "=[@head0]");
            moved(&mut room.views[who]);
            let on = room.views[0].table_sheet("xl/tables/table1.xml").unwrap();
            let row = Range::parse(&room.views[0].tables(on)[0].range).unwrap().start.row;
            room.views[0].set_input(on, CellRef::new(row, 2), "new");
            room.send(1);
            room.send(1);
            room.sync();
            room.agree();
            assert_eq!(headers(&room)[0], "head0", "{who}");
            assert_eq!(room.views[0].collab_lost().as_array().unwrap().len(), 1, "{who}");
            let v = &room.views[1];
            let formulas =
                v.sheets().iter().flat_map(|s| s.rows.iter().flat_map(|r| r.cells.iter().filter_map(|c| c.formula.as_deref().cloned())));
            assert_eq!(formulas.collect::<Vec<_>>(), ["[@head0]"], "{who}");
        }

        // A formula pasted with a header that lost, put back.
        let mut room = with_table(2);
        room.views[0].set_input(0, at("D3"), "first");
        room.views[1].paste(0, Range::parse("D3").unwrap(), "second\n=ROWS(Table1[head1])", None);
        room.send(0);
        room.sync();
        let lost = room.views[1].collab_lost()[0]["id"].as_u64().unwrap();
        assert!(room.views[1].collab_restore(lost));
        room.sync();
        room.agree();
        assert_eq!((headers(&room)[1].as_str(), room.views[0].cell_info(0, at("D4")).input), ("second", "=ROWS(Table1[second])".into()));
    }

    #[test]
    fn what_undo_brings_back_says_what_columns_are_called_now() {
        let mut room = with_table(2);
        set_on(&mut room, 1, 1, "A1", "=ROWS(Table1[head0])");
        set_on(&mut room, 1, 0, "D4", "=[@head0]");
        set_on(&mut room, 1, 1, "A1", "");
        set_on(&mut room, 1, 0, "D4", "");
        room.views[0].shift_rows(0, 0, 1);
        room.views[0].set_input(0, at("C4"), "new");
        room.sync();
        assert!(room.views[1].undo() && room.views[1].undo());
        room.sync();
        room.agree();
        let said = [(1, "A1"), (0, "D5")].map(|(sheet, cell)| room.views[0].cell_info(sheet, at(cell)).input);
        assert_eq!(said, ["=ROWS(Table1[new])", "=[@new]"]);
        // So does a row of the table that comes back.
        room.views[1].shift_rows(0, 4, -1);
        room.sync();
        set(&mut room, 0, "C4", "newer");
        assert!(room.views[1].undo());
        room.sync();
        room.agree();
        assert_eq!(room.views[0].cell_info(0, at("D5")).input, "=[@newer]");
        // Its last one, too, which the table is shorter without.
        set(&mut room, 1, "D9", "=[@newer]");
        room.views[1].shift_rows(0, 8, -1);
        room.sync();
        set(&mut room, 0, "C4", "newest");
        assert!(room.views[1].undo());
        room.sync();
        room.agree();
        assert_eq!(room.views[0].cell_info(0, at("D9")).input, "=[@newest]");
    }

    #[test]
    fn a_slicer_made_as_its_column_is_renamed_says_the_same() {
        let slicer = |v: &mut SheetsView, field: &str| {
            let ask = json!({ "slicer": "add", "sheet": 0, "of": { "table": "Table1" }, "fields": [field] });
            let mut host = office_engine::measure::FixedMeasurer::default();
            crate::view::slicers::answer(v, &mut host, crate::view::pivot::ask::read_tagged(ask, "slicer").unwrap()).unwrap();
        };
        let said = |v: &SheetsView| -> Vec<String> {
            let pkg = v.doc.package.as_ref().unwrap();
            let caches = pkg.part_names().filter(|n| n.starts_with(headers::SLICERS) && !pkg.part(n).unwrap_or_default().is_empty());
            caches.map(|n| pkg.xml_shared(n).unwrap().root.attr("sourceName").unwrap().to_string()).collect()
        };
        for first in [0, 1] {
            let mut room = with_table(2);
            room.views[0].set_input(0, at("C3"), "new");
            slicer(&mut room.views[1], "head0");
            room.send(first);
            room.sync();
            room.agree();
            let name = ["new", "head0"][first];
            assert_eq!(
                (headers(&room)[0].as_str(), said(&room.views[0]), said(&room.views[1])),
                (name, vec![name.into()], vec![name.into()]),
                "{first}"
            );
        }
        // One that's put back once its column has another name.
        let mut room = with_table(2);
        slicer(&mut room.views[0], "head0");
        room.sync();
        assert!(room.views[0].undo());
        room.sync();
        set(&mut room, 1, "C3", "new");
        assert!(room.views[0].redo());
        room.sync();
        assert_eq!([said(&room.views[0]), said(&room.views[1])], [["new"], ["new"]]);
        let mut room = with_table(2);
        room.views[0].collab_watch("c1");
        set(&mut room, 1, "C3", "agent");
        slicer(&mut room.views[0], "agent");
        room.sync();
        assert!(undo_agent(&mut room).0);
        assert_eq!((headers(&room)[0].as_str(), said(&room.views[1])), ("head0", vec!["head0".to_string()]));
        // One that was there, which the person has changed since.
        let mut room = with_table(2);
        slicer(&mut room.views[0], "head0");
        room.sync();
        room.views[0].collab_watch("c1");
        set(&mut room, 1, "C3", "agent");
        let sort = json!({ "slicer": "change", "sheet": 0, "name": "head0", "op": { "do": "set", "patch": { "descending": true } } });
        let mut host = office_engine::measure::FixedMeasurer::default();
        crate::view::slicers::answer(&mut room.views[0], &mut host, crate::view::pivot::ask::read_tagged(sort, "slicer").unwrap()).unwrap();
        room.sync();
        assert!(undo_agent(&mut room).0);
        assert_eq!((headers(&room)[0].as_str(), said(&room.views[1])), ("head0", vec!["head0".to_string()]));
    }

    /// [`with_table`], with a column of formulas and one of amounts under a gray header, which its new rows get too.
    fn growing(copies: usize) -> Room {
        let mut room = with_table(copies);
        room.views[0].clear(0, Range::parse("E4:E8").unwrap());
        room.views[0].set_input(0, at("E4"), "=ROWS(Table1[head0])&[@head1]");
        let rule = crate::rules::RuleSpec { range: "D4:D8".into(), kind: "duplicateValues".into(), bold: true, ..Default::default() };
        room.views[0].set_conditional(0, None, &rule).unwrap();
        room.views[0].format(
            0,
            Range::parse("D4:D8").unwrap(),
            &FormatPatch { number_format: Some("0.00".into()), fill: Some("DDDDDD".into()), ..Default::default() },
        );
        room.sync();
        room
    }

    fn shows(v: &SheetsView, cell: &str) -> String {
        v.sheets()[0].value(at(cell)).display()
    }

    fn range_of(room: &Room) -> String {
        room.agree();
        let part = |v: &SheetsView| String::from_utf8(v.doc.package.as_ref().unwrap().part("xl/tables/table1.xml").unwrap().to_vec());
        assert!(room.views.iter().all(|v| part(v) == part(&room.views[0])));
        let range = |v: &SheetsView| v.tables(0)[0].range.clone();
        assert!(room.views.iter().all(|v| range(v) == range(&room.views[0])));
        range(&room.views[0])
    }

    #[test]
    fn a_table_grows_once_when_two_people_type_in_its_next_row() {
        for first in [0, 1] {
            let mut room = growing(2);
            room.views[0].set_input(0, at("C9"), "Ann");
            room.views[1].set_input(0, at("D9"), "3/4/2026");
            room.send(first);
            room.sync();
            assert_eq!(range_of(&room), "C3:E9");
            for v in &room.views {
                assert_eq!((shows(v, "C9").as_str(), shows(v, "E9").as_str()), ("Ann", "646085"), "{first}");
                assert_eq!(v.collab_lost(), json!([]));
            }
            assert_eq!(room.views[0].sheets()[0].value(at("D9")), &Value::Number(46085.0));
        }
    }

    #[test]
    fn what_someone_types_counts_for_more_than_a_formula_that_came_with_the_row() {
        for first in [0, 1] {
            let mut room = growing(2);
            room.views[0].set_input(0, at("C9"), "Ann");
            room.views[1].set_input(0, at("E9"), "mine");
            room.views[1].collab_stage();
            room.views[1].set_input(0, at("G1"), "next");
            room.send(first);
            room.sync();
            assert_eq!(range_of(&room), "C3:E9");
            assert_eq!(["C9", "E9", "G1"].map(|c| shows(&room.views[0], c)), ["Ann", "mine", "next"], "{first}");
            assert!(room.views.iter().all(|v| v.collab_lost() == json!([])));
        }
    }

    #[test]
    fn a_table_grows_as_far_as_the_longer_of_two_pastes() {
        for (first, longer) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            let mut room = growing(2);
            room.views[longer].paste(0, Range::parse("C9").unwrap(), "a\nb\nc", None);
            room.views[1 - longer].set_input(0, at("D9"), "1");
            room.send(first);
            room.sync();
            assert_eq!(range_of(&room), "C3:E11", "{first} {longer}");
            assert_eq!((shows(&room.views[0], "C11").as_str(), shows(&room.views[0], "E11").as_str()), ("c", "8"));
            assert!(room.views.iter().all(|v| v.collab_lost() == json!([])));
        }
    }

    #[test]
    fn a_table_grows_where_it_is_after_what_others_did() {
        for first in [0, 1] {
            // Rows inside it, and a column that's called something else.
            let mut room = growing(2);
            room.views[0].shift_rows(0, 4, 2);
            room.views[0].collab_stage();
            room.views[0].set_input(0, at("D3"), "new");
            room.views[1].set_input(0, at("E9"), "=[@head1]&1");
            room.send(first);
            room.sync();
            assert_eq!(range_of(&room), "C3:E11", "{first}");
            assert_eq!(room.views[0].cell_info(0, at("E11")).input, format!("=[@{}]&1", ["new", "head1"][first]));
        }
        // What someone typed in the new row stays when it's undone.
        let mut room = growing(2);
        set(&mut room, 0, "C9", "Ann");
        set(&mut room, 1, "D9", "1");
        assert!(room.views[0].undo());
        room.sync();
        assert_eq!(
            (range_of(&room).as_str(), shows(&room.views[1], "C9").as_str(), shows(&room.views[1], "D9").as_str()),
            ("C3:E8", "Ann", "1")
        );
    }

    /// What's in the table's part: its range, and each column's name and formula.
    fn in_part(room: &Room) -> (String, Vec<(String, Option<String>)>) {
        let range = range_of(room);
        let xml = office_core::xml::parse(room.views[0].doc.package.as_ref().unwrap().part("xl/tables/table1.xml").unwrap()).unwrap();
        let formula = |c: &Element| c.child(ns::X, "calculatedColumnFormula").map(Element::text);
        (range, headers::columns(&xml.root).map(|c| (headers::named(c), formula(c))).collect())
    }

    /// Two people do something at once, whichever the relay puts first, after which nobody has lost anything.
    fn at_once(a: impl Fn(&mut SheetsView), b: impl Fn(&mut SheetsView), then: impl Fn(&Room)) {
        for first in [0, 1] {
            let mut room = growing(2);
            for (who, f) in [(0, &a as &dyn Fn(&mut SheetsView)), (1, &b)] {
                f(&mut room.views[who]);
                room.views[who].collab_stage();
                room.views[who].set_input(1, CellRef::new(5 + who as u32, 0), "after");
            }
            room.send(first);
            room.sync();
            range_of(&room);
            headers(&room);
            assert!(
                room.views.iter().all(|v| v.collab_lost() == json!([])),
                "{first}: {:?}",
                room.views.iter().map(|v| v.collab_lost()).collect::<Vec<_>>()
            );
            assert!((5..7).all(|row| room.views[0].sheets()[1].value(CellRef::new(row, 0)).display() == "after"), "{first}");
            then(&room);
        }
    }

    #[test]
    fn a_table_grows_as_a_sheet_or_column_it_reads_is_renamed() {
        let bytes = {
            let mut v = SheetsView::open(&growing(1).views[0].save().unwrap(), "Book.xlsx").unwrap();
            v.clear(0, Range::parse("E4:E8").unwrap());
            for row in 4..9 {
                v.set_input(0, at(&format!("E{row}")), "=Sheet2!$B$1&[@head1]");
            }
            v.save().unwrap()
        };
        for first in [0, 1] {
            let mut room = Room::new(&bytes, 2);
            room.views[0].set_input(0, at("C9"), "Ann");
            room.views[0].collab_stage();
            room.views[0].set_input(1, at("A5"), "after");
            room.views[1].rename_sheet(1, "Costs");
            room.send(first);
            room.sync();
            // A new name for what someone wrote a formula about first is lost, as ever.
            let (range, columns) = in_part(&room);
            let called = ["Sheet2", "Costs"][first];
            assert_eq!((range, columns[2].1.clone()), ("C3:E9".into(), Some(format!("{called}!$B$1&Table1[[#This Row],[head1]]"))));
            assert_eq!(room.views[1].cell_info(0, at("E9")).input, format!("={called}!$B$1&[@head1]"));
            assert_eq!(room.views[1].sheets()[1].value(at("A5")).display(), "after");
        }
        // One that fills a column as what it reads gets another name.
        for first in [0, 1] {
            let mut room = growing(2);
            room.views[0].set_input(0, at("F4"), "=[@head1]&1");
            room.views[0].collab_stage();
            room.views[0].set_input(1, at("A5"), "after");
            room.views[1].set_input(0, at("D3"), "new");
            room.send(first);
            room.sync();
            let columns = in_part(&room).1;
            let called = ["head1", "new"][first];
            assert_eq!((columns[1].0.as_str(), columns[3].1.clone()), (called, Some(format!("Table1[[#This Row],[{called}]]&1"))));
            assert!((4..9).all(|row| room.views[0].cell_info(0, at(&format!("F{row}"))).input == format!("=[@{called}]&1")));
            assert_eq!(room.views[1].sheets()[1].value(at("A5")).display(), "after");
        }
    }

    #[test]
    fn a_new_column_is_called_the_same_on_every_copy() {
        let mut room = growing(2);
        room.views[0].now = Some(46000.0);
        room.views[1].now = Some(46001.5);
        room.views[0].set_input(0, at("F3"), "=NOW()");
        room.sync();
        range_of(&room);
        assert_eq!(headers(&room)[3], shows(&room.views[1], "F3"));
        // Someone else's header for it counts if it's first. If not, it's as when two people type in one cell.
        for typed in ["Tax", "=40+2"] {
            let says = if typed == "Tax" { "Tax" } else { "42" };
            for first in [0, 1] {
                let mut room = growing(2);
                room.views[0].set_input(0, at("F5"), "x");
                room.views[1].set_input(0, at("F3"), typed);
                room.send(first);
                room.sync();
                range_of(&room);
                assert_eq!((headers(&room)[3].as_str(), shows(&room.views[0], "F5").as_str()), (["Column1", says][first], "x"));
                let lost = room.views[1].collab_lost();
                assert_eq!(lost.as_array().map(Vec::len), Some(1 - first), "{lost}");
                if first == 0 {
                    assert_eq!((&lost[0]["at"], &lost[0]["restore"]), (&json!("F3"), &json!(true)));
                    assert!(room.views[1].collab_restore(lost[0]["id"].as_u64().unwrap()));
                    room.sync();
                    range_of(&room);
                    assert_eq!(headers(&room)[3], says);
                }
            }
        }
    }

    #[test]
    fn a_table_doesnt_grow_over_what_someone_else_just_put_there() {
        // Another table, merged cells and a filter that hides rows, whichever came first.
        let apart = |room: &Room| {
            let v = &room.views[0];
            let tables: Vec<Range> = v.tables(0).iter().map(|t| Range::parse(&t.range).unwrap()).collect();
            let overlap = |a: &Range, b: &Range| crate::view::commands::overlaps(a, b);
            assert!(tables.iter().enumerate().all(|(i, a)| tables[..i].iter().all(|b| !overlap(a, b))), "{tables:?}");
            assert!(v.sheets()[0].merges.iter().all(|m| tables.iter().all(|t| !overlap(m, t))), "{tables:?}");
        };
        for other in 0..3 {
            let mut room = growing(2);
            match other {
                0 => _ = room.views[1].create_table(0, Range::parse("D9:F10").unwrap()).unwrap(),
                1 => room.views[1].toggle_merge(0, Range::parse("D9:E9").unwrap()),
                _ => room.views[1].set_filter(0, at("D3"), &["yes".into()], None).unwrap(),
            }
            room.views[0].set_input(0, at("C9"), "Ann");
            room.views[0].collab_stage();
            room.views[0].set_input(1, at("A5"), "after");
            room.send(1);
            room.sync();
            assert_eq!(range_of(&room), "C3:E8", "{other}");
            assert_eq!(shows(&room.views[1], "C9"), "Ann");
            assert_eq!(room.views[1].cell_info(0, at("E9")).input, if other == 0 { "Column2" } else { "" });
            assert_eq!(room.views[1].sheets()[1].value(at("A5")).display(), "after");
            apart(&room);
        }
        // One made where it grew in between is refused.
        let mut room = with_table(2);
        room.views[0].set_input(0, at("C9"), "Ann");
        room.views[0].collab_stage();
        let typed = room.views[0].collab_take().unwrap();
        room.seq += 1;
        let op = json!({ "seq": room.seq, "client": "c0", "id": typed["id"], "base": typed["base"], "steps": typed["steps"] });
        room.views.iter_mut().for_each(|v| _ = v.collab_receive(&op));
        room.views[1].create_table(0, Range::parse("E9:F10").unwrap()).unwrap();
        room.send(0);
        room.sync();
        range_of(&room);
        apart(&room);
        // A PivotTable made there as it grew is refused.
        let mut room = growing(2);
        let mut host = office_engine::measure::FixedMeasurer::default();
        room.views[1].set_input(1, at("A1"), "Who");
        room.views[1].set_input(1, at("A2"), "Bo");
        room.sync();
        let made = room.views[1].pivot(&mut host, r#"{"ask":"create","sheet":0,"source":"Sheet2!A1:A2","to":[0,8,3]}"#);
        assert!(made.contains("name"), "{made}");
        room.views[0].set_input(0, at("C9"), "Ann");
        room.send(0);
        room.sync();
        assert_eq!(range_of(&room), "C3:E9");
        assert!(room.views.iter().all(|v| crate::pivots::on_sheet(&v.doc, 0).is_empty()));
        // Beside it, no header is left over either.
        let mut room = growing(2);
        room.views[1].toggle_merge(0, Range::parse("F6:G6").unwrap());
        room.views[0].set_input(0, at("F5"), "x");
        room.send(1);
        room.sync();
        assert_eq!(
            (range_of(&room).as_str(), shows(&room.views[1], "F5").as_str(), shows(&room.views[1], "F3").as_str()),
            ("C3:E8", "x", "")
        );
    }

    #[test]
    fn a_column_renamed_as_a_row_brings_its_formula_is_renamed_there_too() {
        at_once(
            |v| v.set_input(0, at("C9"), "Ann"),
            |v| v.set_input(0, at("D3"), "new"),
            |room| {
                assert_eq!(room.views[0].cell_info(0, at("E9")).input, "=ROWS(Table1[head0])&[@new]");
                assert_eq!(in_part(room).1[2].1.as_deref(), Some("ROWS(Table1[head0])&Table1[[#This Row],[new]]"));
            },
        );
    }

    #[test]
    fn a_rule_put_on_as_the_table_grows_is_on_the_new_row() {
        let list: crate::rules::ValidationSpec = serde_json::from_str(r#"{ "kind": "list", "value1": "1,2" }"#).unwrap();
        for first in [0, 1] {
            let mut room = growing(2);
            room.views[0].set_input(0, at("C9"), "Ann");
            room.views[1].set_validation(0, Range::parse("C8").unwrap(), &list).unwrap();
            room.send(first);
            room.sync();
            range_of(&room);
            let on = |cell: &str| crate::validation::at(&room.views[1].doc, 0, at(cell)).is_some();
            assert!(on("C8") && (first == 0 || on("C9")), "{first}");
        }
    }

    #[test]
    fn undo_takes_a_column_back_after_someone_else_adds_a_row() {
        // While it's on its way, and once it's there.
        for (first, settled) in [(0, false), (1, false), (0, true)] {
            let mut room = growing(2);
            room.views[0].set_input(0, at("F4"), "=[@head1]&1");
            if settled {
                room.sync();
            }
            room.views[1].set_input(0, at("C9"), "Ann");
            room.send(first);
            room.sync();
            assert_eq!(range_of(&room), "C3:F9");
            assert!(room.views[0].undo());
            room.sync();
            assert_eq!(range_of(&room), "C3:E9", "{first} {settled}");
            headers(&room);
            assert_eq!(room.views[1].cell_info(0, at("F4")).input, "=Table1[@head1]&1");
            assert_eq!([shows(&room.views[1], "C9"), shows(&room.views[1], "F5"), shows(&room.views[1], "F3")], ["Ann", "", ""]);
        }
        // A row of a table with nothing to give it, too.
        for sent in [false, true] {
            let mut room = with_table(2);
            room.views[1].set_input(0, at("C3"), "typed over");
            room.views[1].set_input(0, at("C9"), "under");
            if sent {
                room.sync();
            }
            assert!(room.views[1].undo());
            room.sync();
            assert_eq!((range_of(&room).as_str(), shows(&room.views[0], "C9").as_str()), ("C3:E8", "under"), "{sent}");
        }
        // Someone else had it grow by one of the two rows first.
        let mut room = with_table(2);
        room.views[0].paste(0, Range::parse("C9").unwrap(), "a\nb", None);
        room.views[1].set_input(0, at("D9"), "Ann");
        room.send(1);
        room.sync();
        assert_eq!(range_of(&room), "C3:E10");
        assert!(room.views[0].undo());
        room.sync();
        assert_eq!((range_of(&room).as_str(), shows(&room.views[1], "D9").as_str()), ("C3:E9", "Ann"));
        // What someone typed over a filled cell stays.
        let mut room = growing(2);
        room.views[0].set_input(0, at("F4"), "=[@head1]&1");
        room.sync();
        set(&mut room, 1, "F6", "mine");
        assert!(room.views[0].undo());
        room.sync();
        assert_eq!(
            (range_of(&room).as_str(), shows(&room.views[1], "F6").as_str(), shows(&room.views[1], "F5").as_str()),
            ("C3:E8", "mine", "")
        );
    }

    #[test]
    fn a_new_rows_cell_in_a_new_column_gets_its_formula() {
        at_once(
            |v| v.set_input(0, at("F4"), "=[@head1]&1"),
            |v| v.set_input(0, at("C9"), "Ann"),
            |room| {
                assert_eq!(in_part(room).0, "C3:F9");
                assert_eq!(room.views[0].cell_info(0, at("F9")).input, "=[@head1]&1");
            },
        );
        // But not over what's typed there.
        at_once(
            |v| v.set_input(0, at("F4"), "=[@head1]&1"),
            |v| v.set_input(0, at("F7"), "mine"),
            |room| {
                assert_eq!(
                    [4, 5, 7, 8].map(|row| room.views[0].cell_info(0, at(&format!("F{row}"))).input),
                    ["=[@head1]&1", "=[@head1]&1", "mine", "=[@head1]&1"]
                );
            },
        );
    }

    #[test]
    fn an_agents_rows_go_with_the_growing_they_brought() {
        let mut room = growing(2);
        room.views[0].collab_watch("c1");
        set(&mut room, 1, "C9", "agent");
        assert_eq!(range_of(&room), "C3:E9");
        assert!(undo_agent(&mut room).0);
        assert_eq!((range_of(&room).as_str(), shows(&room.views[0], "C9").as_str()), ("C3:E8", ""));
    }

    /// Three people type under and beside a table and put rows in: what each typed is there, or they're told it isn't, and
    /// the table's part agrees with its cells.
    #[test]
    fn random_growing_tables_agree() {
        each_case(0..u64::from(rounds()), |round| {
            let mut seed = (round + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut next = |n: u32| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed % u64::from(n)) as u32
            };
            let mut room = growing(3);
            let undoes = round % 2 == 1;
            let mut typed = Vec::new();
            for step in 0..20 {
                let who = next(3) as usize;
                let v = &mut room.views[who];
                let range = Range::parse(&v.tables(0)[0].range).unwrap();
                let (end, at) = (range.end, next(range.cols() + 1));
                let mut put = |v: &mut SheetsView, at: CellRef, text: String| {
                    if v.sheets()[0].value(at).is_empty() {
                        v.set_input(0, at, &text);
                        typed.push((who, text, at));
                    }
                };
                match next(8) {
                    0..3 => put(v, CellRef::new(end.row + 1, range.start.col + at), format!("t{step}")),
                    3 => put(v, CellRef::new(end.row, range.start.col + at), format!("t{step}")),
                    4 if end.col < 9 => put(v, CellRef::new(range.start.row + next(4), end.col + 1), format!("t{step}")),
                    5 => {
                        let at = CellRef::new(end.row + 1, range.start.col);
                        if v.sheets()[0].value(at).is_empty() && v.sheets()[0].value(CellRef::new(at.row + 1, at.col)).is_empty() {
                            v.paste(0, Range { start: at, end: at }, &format!("p{step}\nq{step}"), None);
                            typed.extend([(who, format!("p{step}"), at), (who, format!("q{step}"), CellRef::new(at.row + 1, at.col))]);
                        }
                    }
                    6 if undoes => _ = if next(3) == 0 { v.redo() } else { v.undo() },
                    6 if round % 4 == 0 => match next(5) {
                        0 => {
                            let on = Range { start: CellRef::new(end.row + 1, end.col), end: CellRef::new(end.row + 2, end.col + 2) };
                            _ = v.create_table(0, on);
                        }
                        1 => {
                            let on = Range { start: CellRef::new(end.row + 1, 2), end: CellRef::new(end.row + 1, 3) };
                            // It keeps only what the first says.
                            typed.retain(|t| t.1 != v.sheets()[0].value(on.end).display());
                            v.toggle_merge(0, on);
                        }
                        2 => {
                            let name = v.sheets()[0].value(CellRef::new(range.start.row, range.start.col + 1)).display();
                            let at = CellRef::new(range.start.row + 1 + next(3), end.col + 1);
                            put(v, at, format!("=[@{name}]&{step}"));
                            typed.pop();
                        }
                        _ => v.shift_rows(0, range.start.row + next(4), 1),
                    },
                    _ => {
                        let header = CellRef::new(range.start.row, range.start.col + at % range.cols());
                        let was = v.sheets()[0].value(header).display();
                        typed.retain(|t| t.1 != was);
                        v.set_input(0, header, &format!("h{step}"));
                    }
                }
                // As the page does after each edit.
                room.views[who].collab_stage();
                match next(4) {
                    0 | 1 => {}
                    2 => room.send(who),
                    _ => room.sync(),
                }
            }
            room.sync();
            room.agree();
            let names = headers(&room);
            assert_eq!(names.len(), Range::parse(&range_of(&room)).unwrap().cols() as usize, "round {round}");
            let (v, table) = (&room.views[0], Range::parse(&range_of(&room)).unwrap());
            let others = v.tables(0).into_iter().skip(1).map(|t| Range::parse(&t.range).unwrap()).chain(v.sheets()[0].merges.clone());
            for other in others {
                assert!(!crate::view::commands::overlaps(&other, &table), "round {round}: {other} is on {table}");
            }
            if undoes {
                return;
            }
            let all: Vec<String> = room.views[0].sheets()[0].rows.iter().flat_map(|r| &r.cells).map(|c| c.value.display()).collect();
            // The author of what's gone is told. That's for something else in the first of its cells, and what they typed
            // after that goes too.
            let lost: Vec<Vec<&Lost<CStep>>> = room.views.iter().map(|v| v.replica.as_ref().unwrap().lost().collect()).collect();
            for (who, text, at) in typed.iter().filter(|(_, text, _)| !all.contains(text)) {
                let has = |s: &CStep| {
                    let CStep::Cells { cells, .. } = s else { return false };
                    cells.iter().any(|c| c.2.as_ref().is_some_and(|c| c.value.display() == *text))
                };
                let told = lost[*who].iter().any(|l| l.steps.iter().any(has));
                assert!(told, "round {round}: {text} is gone from {at}");
            }
            for l in lost.iter().flatten().filter(|_| round % 4 != 0) {
                let CStep::Cells { cells, .. } = &l.steps[0] else { panic!("round {round}: {:?} was lost", l.steps[0]) };
                assert!(cells.iter().any(|c| !room.views[0].sheets()[0].value(c.0).is_empty()), "round {round}: {cells:?} was lost");
            }
        });
    }

    #[test]
    fn a_table_that_grows_again_goes_past_what_others_did_meanwhile() {
        // It has a formula and no rules to go on to its new row.
        let mut room = with_table(2);
        room.views[0].clear(0, Range::parse("E4:E8").unwrap());
        room.views[0].set_input(0, at("E4"), "=[@head1]&1");
        room.sync();
        room.views[0].set_input(0, at("C9"), "Ann");
        room.sync();
        room.views[0].undo();
        room.sync();
        room.views[0].redo();
        set(&mut room, 1, "G1", "x");
        assert_eq!((range_of(&room).as_str(), shows(&room.views[1], "E9").as_str()), ("C3:E9", "1"));
    }

    /// Copies of a protected sheet with a table of bags and prices to type in B2:D4 and a locked total of both.
    fn protected(copies: usize) -> Room {
        let allows = ["selectLockedCells", "selectUnlockedCells", "insertRows", "deleteRows"];
        Room::new(&super::super::grow::tests::form(&allows).save().unwrap(), copies)
    }

    fn open_cells(v: &SheetsView, cells: &str) -> Vec<bool> {
        cells.split(' ').map(|c| !v.locked_in(0, Range::parse(c).unwrap())).collect()
    }

    /// Whether the table is on no other table and no merged cells.
    fn table_is_apart(room: &Room) {
        let v = &room.views[0];
        let tables: Vec<Range> = v.tables(0).iter().map(|t| Range::parse(&t.range).unwrap()).collect();
        let on = |a: &Range, b: &Range| crate::view::commands::overlaps(a, b);
        assert!(tables.iter().enumerate().all(|(i, a)| tables[..i].iter().all(|b| !on(a, b))), "{tables:?}");
        assert!(v.sheets()[0].merges.iter().all(|m| tables.iter().all(|t| !on(m, t))), "{tables:?}");
    }

    #[test]
    fn a_protected_tables_row_reaches_everyone_and_undo_takes_it_back() {
        let mut room = protected(3);
        assert!(room.views[1].add_table_row(0, at("D4")));
        room.sync();
        set(&mut room, 0, "B5", "6");
        set(&mut room, 2, "C5", "7");
        assert_eq!(range_of(&room), "B2:D5");
        for v in &room.views {
            assert_eq!((shows(v, "D5").as_str(), open_cells(v, "B5 C5 D5")), ("42", vec![true, true, false]));
        }
        // It stays while others have something in it, which would be locked under the table.
        assert!(!room.views[1].undo());
        room.sync();
        assert_eq!((range_of(&room).as_str(), room.views[1].undo_stays()), ("B2:D5", Stays::All));
        assert_eq!(["B5", "C5", "D5"].map(|c| shows(&room.views[0], c)), ["6", "7", "42"]);
        // One that's empty goes, and comes back.
        assert!(room.views[1].add_table_row(0, at("D5")));
        room.sync();
        assert!(room.views[1].undo());
        room.sync();
        assert_eq!((range_of(&room).as_str(), open_cells(&room.views[0], "B6 C6 D6")), ("B2:D5", vec![false; 3]));
        assert!(room.views[1].redo());
        room.sync();
        assert_eq!((range_of(&room).as_str(), open_cells(&room.views[0], "B6 C6 D6")), ("B2:D6", vec![true, true, false]));
    }

    #[test]
    fn what_someone_types_as_a_protected_tables_row_is_undone_is_kept() {
        for first in [0, 1] {
            let mut room = protected(2);
            assert!(room.views[0].add_table_row(0, at("D4")));
            room.sync();
            room.views[1].set_input(0, at("B5"), "6");
            room.views[1].collab_stage();
            assert!(room.views[0].undo());
            room.send(first);
            room.sync();
            // Whoever's typing came first has the row stay.
            let (range, told) = [("B2:D4", false), ("B2:D5", true)][first];
            assert_eq!((range_of(&room).as_str(), shows(&room.views[0], "B5").as_str()), (range, "6"), "{first}");
            assert_eq!((room.views[0].collab_lost() != json!([]), room.views[1].collab_lost()), (told, json!([])), "{first}");
            // Whoever typed it can take it out again, and then there's room for another row.
            assert_eq!(open_cells(&room.views[1], "B5 D5"), [true, false], "{first}");
            set(&mut room, 1, "B5", "");
            let last = Range::parse(&range_of(&room)).unwrap().end;
            assert!(room.views[1].add_table_row(0, last), "{first}");
        }
    }

    #[test]
    fn two_people_who_add_a_row_to_a_protected_table_at_once_get_one() {
        for first in [0, 1] {
            let mut room = protected(2);
            for (who, cell) in [(0, "B5"), (1, "C5")] {
                assert!(room.views[who].add_table_row(0, at("D4")));
                room.views[who].set_input(0, at(cell), "6");
                room.views[who].collab_stage();
            }
            room.send(first);
            room.sync();
            assert_eq!(range_of(&room), "B2:D5");
            for v in &room.views {
                assert_eq!(["B5", "C5", "D5"].map(|c| shows(v, c)), ["6", "6", "36"], "{first}");
                assert_eq!((open_cells(v, "B5 C5 D5"), v.collab_lost()), (vec![true, true, false], json!([])));
            }
        }
    }

    /// The range of the table and what shows under it after one person adds a row, or redoes that, as another does
    /// something else there, whichever comes first.
    fn beside_a_row(other: fn(&mut SheetsView)) -> Vec<(String, [String; 3])> {
        let mut out = Vec::new();
        for (first, redone) in [(0, false), (1, false), (0, true), (1, true)] {
            let mut room = protected(2);
            if redone {
                assert!(room.views[0].add_table_row(0, at("D4")));
                room.views[0].undo();
                room.sync();
            }
            other(&mut room.views[1]);
            room.views[1].collab_stage();
            if redone {
                room.views[0].redo();
            } else {
                assert!(room.views[0].add_table_row(0, at("D4")));
            }
            room.send(first);
            room.sync();
            table_is_apart(&room);
            out.push((range_of(&room), ["B5", "C5", "D5"].map(|c| shows(&room.views[0], c))));
        }
        out
    }

    #[test]
    fn a_protected_table_gets_no_row_over_what_someone_else_just_put_there() {
        let says = |range: &str, cells: [&str; 3]| (range.to_string(), cells.map(String::from));
        // First or second, and the same when it's redone.
        let twice = |first: (String, [String; 3]), second: (String, [String; 3])| vec![first.clone(), second.clone(), first, second];
        let row = says("B2:D5", ["", "", "0"]);
        let out = beside_a_row(|v| _ = v.create_table(0, Range::parse("D5:E6").unwrap()).unwrap());
        assert_eq!(out, twice(row.clone(), says("B2:D4", ["", "", "Column1"])));
        let out = beside_a_row(|v| v.toggle_merge(0, Range::parse("C5:D5").unwrap()));
        assert_eq!(out, twice(row, says("B2:D4", ["", "", ""])));
        let typed = says("B2:D5", ["", "", "theirs"]);
        assert_eq!(beside_a_row(|v| v.set_input(0, at("D5"), "theirs")), twice(typed.clone(), typed));
        let lower = says("B2:D6", ["4", "5", "20"]);
        assert_eq!(beside_a_row(|v| v.shift_rows(0, 3, 1)), twice(lower.clone(), lower));
    }

    #[test]
    fn a_crash_loses_nothing_typed_after_a_table_grew() {
        // Neither table has rules that go on to its new row.
        let protected = super::super::grow::tests::form(&["selectLockedCells", "selectUnlockedCells", "insertRows"]).save().unwrap();
        let mut open = SheetsView::open(&protected, "Book.xlsx").unwrap();
        open.protect(0, &Default::default()).unwrap();
        type Grow = fn(&mut SheetsView);
        let cases: [(Vec<u8>, Grow); 2] =
            [(protected, |v| assert!(v.add_table_row(0, at("D4")))), (open.save().unwrap(), |v| v.set_input(0, at("B5"), "1"))];
        for (bytes, grow) in cases {
            let (mut v, mut crashed) = (SheetsView::open(&bytes, "Book.xlsx").unwrap(), SheetsView::open(&bytes, "Book.xlsx").unwrap());
            // As the page does for both.
            v.recovery_start();
            crashed.recovery_start();
            let mut again = |v: &mut SheetsView, what: &str| {
                let collab::JournalTake::Delta(log) = v.recovery_take() else { panic!("a log") };
                assert!(crashed.recovery_apply(&log), "{what}");
                let says = |v: &SheetsView| (v.tables(0)[0].range.clone(), ["B5", "C5", "D5"].map(|c| (shows(v, c), open_cells(v, c))));
                assert_eq!(says(&crashed), says(v), "{what}");
            };
            grow(&mut v);
            again(&mut v, "grown");
            v.undo();
            again(&mut v, "undone");
            v.redo();
            again(&mut v, "redone");
            v.set_input(0, at("C5"), "7");
            again(&mut v, "typed");
        }
    }

    #[test]
    fn a_protected_table_gets_its_row_again_only_while_the_sheet_allows_rows() {
        for allowed in [false, true] {
            let mut room = protected(2);
            assert!(room.views[0].add_table_row(0, at("D4")));
            room.views[0].undo();
            room.sync();
            let allows: &[&str] = if allowed { &["selectUnlockedCells", "insertRows"] } else { &["selectUnlockedCells"] };
            super::super::grow::tests::protect(&mut room.views[1], allows);
            room.sync();
            assert_eq!(room.views[0].redo(), allowed);
            room.sync();
            assert_eq!(range_of(&room), if allowed { "B2:D5" } else { "B2:D4" });
            assert_eq!(open_cells(&room.views[1], "B5 C5 D5"), [allowed, allowed, false]);
        }
    }

    #[test]
    fn what_someone_put_under_a_protected_table_stays_locked() {
        for first in [0, 1] {
            let mut room = protected(2);
            room.views[1].set_input(0, at("B5"), "theirs");
            room.views[1].collab_stage();
            assert!(room.views[0].add_table_row(0, at("D4")));
            room.send(first);
            room.sync();
            assert_eq!((range_of(&room).as_str(), shows(&room.views[0], "B5").as_str()), ("B2:D5", "theirs"));
            // It was there first, or came when its cell was one to fill in.
            assert_eq!(open_cells(&room.views[0], "B5 C5 D5"), [first == 0, true, false]);
        }
    }

    #[test]
    fn a_formula_someone_types_in_a_protected_tables_row_keeps_it() {
        for at_once in [None, Some(0), Some(1)] {
            let mut room = protected(2);
            set(&mut room, 0, "C4", "=2+3");
            assert!(room.views[0].add_table_row(0, at("D4")));
            room.sync();
            room.views[1].set_input(0, at("C5"), "=3+4");
            room.views[1].collab_stage();
            if let Some(first) = at_once {
                assert!(room.views[0].undo());
                room.send(first);
            } else {
                room.sync();
                room.views[0].undo();
            }
            room.sync();
            if at_once == Some(0) {
                // As with anything else typed there just after it was undone.
                assert_eq!((range_of(&room).as_str(), open_cells(&room.views[1], "B5 C5")), ("B2:D4", vec![false, true]));
                continue;
            }
            assert_eq!((range_of(&room).as_str(), shows(&room.views[0], "C5").as_str()), ("B2:D5", "7"), "{at_once:?}");
            assert_eq!(open_cells(&room.views[1], "B5 C5 D5"), [true, true, false]);
        }
    }

    #[test]
    fn what_someone_typed_in_a_row_that_comes_back_can_still_be_changed() {
        let mut room = protected(2);
        assert!(room.views[0].add_table_row(0, at("D4")));
        room.sync();
        assert!(room.views[0].undo());
        let v = &mut room.views[1];
        v.set_input(0, at("B5"), "6");
        v.set_input(0, at("C5"), "7");
        assert!(v.add_table_row(0, at("D5")));
        v.set_input(0, at("B6"), "8");
        v.collab_stage();
        room.send(0);
        room.sync();
        assert_eq!(range_of(&room), "B2:D6");
        for v in &room.views {
            assert_eq!(["B5", "C5", "D5", "B6"].map(|c| shows(v, c)), ["6", "7", "42", "8"]);
            assert_eq!(open_cells(v, "B5 C5 D5 B6 C6 D6"), [true, true, false, true, true, false]);
        }
        // Undoing it takes none of that out.
        room.views[1].clear(0, Range::parse("B6").unwrap());
        room.sync();
        while room.views[1].undo() {
            room.sync();
            let end = Range::parse(&range_of(&room)).unwrap().end.row;
            let under = (1..4).map(|col| CellRef::new(end + 1, col));
            assert!(under.into_iter().all(|at| room.views[0].sheets()[0].value(at).is_empty()));
        }
    }

    #[test]
    fn a_protected_tables_row_isnt_redone_over_what_is_there_now() {
        for sharing in [true, false] {
            let mut room = protected(2);
            assert!(room.views[0].add_table_row(0, at("D4")));
            room.views[0].undo();
            room.sync();
            set(&mut room, 1, "B5", "Ann");
            assert!(!room.views[0].add_table_row(0, at("D4")));
            if !sharing {
                room.views[0].collab_stop();
            }
            assert!(!room.views[0].redo());
            assert_eq!((room.views[0].tables(0)[0].range.as_str(), open_cells(&room.views[0], "B5")), ("B2:D4", vec![false]));
        }
    }

    #[test]
    fn typing_isnt_redone_in_a_row_a_protected_table_lost() {
        let mut room = protected(2);
        assert!(room.views[0].add_table_row(0, at("D4")));
        room.sync();
        for gone in [false, true] {
            set(&mut room, 1, "B5", "6");
            assert!(room.views[1].undo());
            room.sync();
            if gone {
                assert!(room.views[0].undo());
                room.sync();
            }
            assert_eq!(room.views[1].redo(), !gone);
            room.sync();
            let says = if gone { ("B2:D4", "", false) } else { ("B2:D5", "6", true) };
            assert_eq!((range_of(&room).as_str(), shows(&room.views[0], "B5").as_str(), open_cells(&room.views[0], "B5")[0]), says);
            assert!(gone || room.views[1].undo());
            room.sync();
        }
    }

    #[test]
    fn what_is_typed_after_an_undo_that_is_refused_can_be_put_back() {
        let mut room = protected(2);
        assert!(room.views[0].add_table_row(0, at("D4")));
        room.sync();
        room.views[1].set_input(0, at("B5"), "6");
        room.views[1].collab_stage();
        assert!(room.views[0].undo());
        room.views[0].set_input(0, at("C4"), "99");
        room.views[0].collab_stage();
        room.send(1);
        room.sync();
        assert_eq!(range_of(&room), "B2:D5");
        let lost = room.views[0].collab_lost();
        let typed = lost.as_array().unwrap().iter().find(|l| l["at"] == "C4").unwrap_or_else(|| panic!("{lost}"));
        assert_eq!((&typed["cells"], &typed["restore"]), (&json!(1), &json!(true)), "{lost}");
        let id = typed["id"].as_u64().unwrap();
        assert!(room.views[0].collab_restore(id));
        room.sync();
        assert_eq!((range_of(&room).as_str(), shows(&room.views[1], "C4").as_str()), ("B2:D5", "99"));
    }

    #[test]
    fn a_protected_table_has_the_row_others_still_use_after_an_undo() {
        for text in ["1", ""] {
            let mut room = protected(2);
            assert!(room.views[0].add_table_row(0, at("D4")));
            room.sync();
            assert!(room.views[1].add_table_row(0, at("D5")));
            set(&mut room, 1, "B6", text);
            assert!(!room.views[0].undo());
            room.sync();
            assert_eq!(range_of(&room), "B2:D6");
            assert_eq!(["D5", "D6"].map(|c| room.views[0].cell_info(0, at(c)).display), ["0.00", "0.00"]);
            assert_eq!(open_cells(&room.views[0], "B5 C5 D5 B6 C6 D6"), [true, true, false, true, true, false]);
        }
    }

    /// Three people add rows to a protected table, fill them in, put rows in and take their changes back.
    #[test]
    fn random_rows_of_a_protected_table_agree() {
        each_case(0..u64::from(rounds()), |round| {
            let mut seed = (round + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut next = |n: u32| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed % u64::from(n)) as u32
            };
            let mut room = protected(3);
            for step in 0..20 {
                let who = next(3) as usize;
                let v = &mut room.views[who];
                let range = Range::parse(&v.tables(0)[0].range).unwrap();
                match next(8) {
                    0..3 => _ = v.add_table_row(0, range.end),
                    3 | 4 => {
                        let cell = CellRef::new(range.end.row - next(2), 1 + next(2));
                        if !v.locked_in(0, Range { start: cell, end: cell }) {
                            let text = if next(4) == 0 { format!("=1+{step}") } else { step.to_string() };
                            v.set_input(0, cell, &text);
                        }
                    }
                    5 if round % 3 == 0 => v.shift_rows(0, next(range.end.row + 2), 1),
                    5 if round % 3 == 1 => {
                        v.toggle_merge(0, Range { start: CellRef::new(range.end.row + 1, 2), end: CellRef::new(range.end.row + 1, 3) })
                    }
                    5 | 6 => _ = v.undo(),
                    _ => _ = v.redo(),
                }
                room.views[who].collab_stage();
                match next(4) {
                    0 | 1 => {}
                    2 => room.send(who),
                    _ => room.sync(),
                }
            }
            room.sync();
            range_of(&room);
            table_is_apart(&room);
            // No formula someone could write over.
            let rows = room.views[0].sheets()[0].rows.iter().flat_map(|r| r.cells.iter().map(|c| (CellRef::new(r.index, c.col), c)));
            for (at, _) in rows.filter(|(at, c)| at.row > 1 && at.col == 3 && c.formula.is_some()) {
                assert!(room.views.iter().all(|v| v.locked_in(0, Range { start: at, end: at })), "round {round}: {at}");
            }
            // Nor anything to fill in that can't be, or that someone typed under the table. (Rows put in over the first have
            // the headers' format, and merged cells, which the page allows only once it's unprotected, take a row's place.)
            let (v, table) = (&room.views[0], Range::parse(&range_of(&room)).unwrap());
            let typed = (2..30).flat_map(|row| [1, 2].map(|col| CellRef::new(row, col)));
            for at in typed.filter(|at| round % 3 == 2 && (table.contains(*at) || !v.sheets()[0].value(*at).is_empty())) {
                assert!(!v.locked_in(0, Range { start: at, end: at }), "round {round}: {at} in {table}");
            }
        });
    }

    /// Three people type over headers, write formulas about them, move rows and columns, undo and redo: the table's
    /// columns are always called what their cells say, and no formula is left with a name that's gone.
    #[test]
    fn random_headers_and_columns_agree() {
        each_case(0..u64::from(rounds()), |round| {
            let mut seed = (round + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut next = |n: u32| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed % u64::from(n)) as u32
            };
            let mut room = with_table(3);
            for _ in 0..25 {
                let who = next(3) as usize;
                let v = &mut room.views[who];
                let t = v.tables(0).pop();
                let (Some(t), columns) = (t, next(3)) else { break };
                let range = Range::parse(&t.range).unwrap();
                let header = CellRef::new(range.start.row, range.start.col + columns);
                match next(10) {
                    0..3 => v.set_input(0, header, ["One", "Two", "three", "one", "", "=1+1"][next(6) as usize]),
                    3 | 4 => {
                        let name = v.sheets()[0].value(header).display();
                        // One about a column that was put in is left with #REF! when that's undone, as in Excel.
                        let xml = office_core::xml::parse(v.doc.package.as_ref().unwrap().part("xl/tables/table1.xml").unwrap()).unwrap();
                        let list = xml.root.child(ns::X, "tableColumns").unwrap();
                        let first = |c: &Element| c.attr("name") == Some(&*name) && ["1", "2", "3"].map(Some).contains(&c.attr("id"));
                        if t.header && list.elements().any(first) {
                            // On another sheet, or in the table itself, in another column.
                            let (sheet, cell, f) = match next(2) {
                                0 => (1, CellRef::new(next(6), next(2)), format!("=ROWS(Table1[{name}])")),
                                _ => {
                                    (0, CellRef::new(header.row + 1 + next(4), range.start.col + (columns + 1) % 3), format!("=[@{name}]"))
                                }
                            };
                            v.set_input(sheet, cell, &f);
                        }
                    }
                    5 if next(2) == 0 => v.shift_rows(0, next(5), 1),
                    5 => v.shift_rows(0, next(8), -1),
                    6 => v.shift_cols(0, next(5), 1),
                    7 | 8 => _ = v.undo(),
                    _ => _ = v.redo(),
                }
                match next(4) {
                    0 | 1 => {}
                    2 => room.send(who),
                    _ => room.sync(),
                }
            }
            room.sync();
            room.agree();
            headers(&room);
            for r in room.views[0].sheets().iter().flat_map(|s| &s.rows) {
                for c in &r.cells {
                    assert!(c.value.display() != "#REF!", "round {round}: {:?} is left", c.formula);
                }
            }
        });
    }
}
