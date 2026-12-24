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

use office_core::model::{CellRef, Chart, Document, Origin, Range, Sheet, SheetCell, SheetPicture, SheetRow};
use office_core::xml::{ns, Element, XmlDoc};
use office_engine::collab::Lost;
use office_engine::collab::{self, fingerprint, send_content, take_content, Back, Replica, Shared, Stays};
use office_engine::trail::Trail;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::charts::RefMove;
use super::commands::{adjust_formula_on, put_cell, CellChange, SheetRename};
use super::follow::{self, NameMove, Place, RuleMove};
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
            CStep::RowOrigin { sheet, row, before, after } => {
                CStep::RowOrigin { sheet: *sheet, row: *row, before: after.clone(), after: before.clone() }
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
        CStep::RowOrigin { .. }
        | CStep::Merges { .. }
        | CStep::ChartRefs { .. }
        | CStep::Follow { .. }
        | CStep::RemoveSheet { .. }
        | CStep::MoveSheet { .. }
        | CStep::HideSheet { .. }
        | CStep::Results(_)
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
        | CStep::RowOrigin { sheet, .. }
        | CStep::Merges { sheet, .. }
        | CStep::Charts { sheet, .. }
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
/// one, or deletions of several rows on one sheet.
fn sent_shifts(step: &Value) -> Option<Vec<Shift>> {
    if let Some(s) = sent_shift(step) {
        return Some(vec![s]);
    }
    let lines = sent_lines(step, None, usize::MAX)?;
    let first = *lines.first()?;
    lines.iter().all(|s| s.n < 0 && s.sheet == first.sheet && s.rows == first.rows).then_some(lines)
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
/// move the rest past it (`Made`).
fn main_first(steps: &mut [CStep]) {
    let at = |s: &CStep| match s {
        CStep::Sheet { shift: Some(s), .. } | CStep::Book { shift: Some(s), .. } => usize::try_from(-i64::from(s.with)).ok(),
        CStep::Sheet { moved: Some(lines), .. } => usize::try_from(-with_all(lines)).ok(),
        CStep::RenameSheet { with, .. } => usize::try_from(-i64::from(*with)).ok(),
        _ => None,
    };
    // An agent's rows on several sheets go back with the same steps.
    while let Some((i, with)) = steps.iter().enumerate().find_map(|(i, s)| Some((i, at(s).filter(|w| *w > 0 && *w <= i)?))) {
        match &mut steps[i] {
            CStep::Sheet { shift, moved, .. } | CStep::Book { shift, moved, .. } => {
                shift.iter_mut().chain(moved.iter_mut().flatten()).for_each(|s| s.with = -s.with);
            }
            CStep::RenameSheet { with, .. } => *with = -*with,
            _ => {}
        }
        steps[i - with..=i].rotate_right(1);
    }
}

/// Some of the steps that go with rows or columns in `steps` may have had nothing left to do, and aren't
/// `done`: those don't count any more, or the ones after would be taken for them.
fn count_with(done: &mut [CStep], steps: &[CStep]) {
    let with = |s: &CStep| match s {
        CStep::Sheet { shift: Some(s), .. } | CStep::Book { shift: Some(s), .. } => usize::try_from(s.with).unwrap_or(0),
        _ => 0,
    };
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
        }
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

    /// Applies a change the relay ordered, then works the formulas out again, as a local
    /// change does.
    pub fn collab_receive(&mut self, op: &Value) -> bool {
        let changed = collab::receive(self, op);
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
            match l.steps.as_slice() {
                [CStep::Cells { sheet: i, cells }, ..] => {
                    let count: usize = l.steps.iter().map(|s| if let CStep::Cells { cells, .. } = s { cells.len() } else { 0 }).sum();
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
                | CStep::RowOrigin { sheet: i, .. }
                | CStep::Merges { sheet: i, .. }
                | CStep::RenameSheet { sheet: i, .. }
                | CStep::HideSheet { sheet: i, .. }
                | CStep::Charts { sheet: i, .. }, ..] => {
                    json!({ "id": l.id, "what": "sheet", "sheet": sheet(*i), "restore": false })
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
        self.record(steps, before);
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
        for step in lost.steps.iter().filter(|s| !matches!(s, CStep::ChartRefs { .. } | CStep::Follow { .. })) {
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
            for (cell, _, value) in cells {
                let (cell, _, value) = self.cells_now(written, vec![(*cell, None, value.clone())], &others)?.1.remove(0);
                let list = &mut mine[at].1;
                list.retain(|(c, _)| *c != cell);
                list.push((cell, value));
            }
        }
        let renames: Vec<(&str, &str)> = since.iter().flat_map(|s| step_renames(s)).collect();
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
        collab::journal_take(self)
    }

    pub fn recovery_apply(&mut self, op: &Value) -> bool {
        if !collab::journal_apply(self, op) {
            return false;
        }
        self.others_changed = true;
        self.pending_cut = None;
        self.calc = None;
        self.recalculate();
        self.changed(None);
        true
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
        main_first(&mut steps);
        let (mut done, mut stays) = (Vec::new(), true);
        if !mixed || self.refit(&mut steps, made, whole) {
            collab::Replayed { done, stays } = collab::replay(self, &steps, whole);
            count_with(&mut done, &steps);
        }
        // Reject undoing or redoing a sheet rename if another peer introduced a reference to the
        // sheet's old name that this history entry did not rewrite.
        if done.iter().flat_map(step_renames).any(|(old, _)| super::commands::workbook_references_sheet(&self.doc, old)) {
            done.iter().rev().for_each(|s| self.revert_step(s));
            done.clear();
            stays = true;
        }
        if stays {
            self.undo_stays = self.undo_stays.max(if done.is_empty() { Stays::All } else { Stays::Some });
        }
        self.shared_made(&done);
        done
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
            (Some(_), Some(s)) => self.shifted(s, false).and_then(|mut sheets| sheets.pop()),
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
            Some(s) => self.shifted(*s, true),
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
                    .is_some_and(|(pkg, s)| !crate::tables::parts(pkg, s).is_empty());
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

    /// A sheet, or the whole `book`, as it would be with rows or columns inserted or deleted now:
    /// `None` when that would lose something in them, or anything that refers to them.
    fn shifted(&mut self, s: Shift, book: bool) -> Option<Vec<Sheet>> {
        let before = self.sheets().get(s.sheet)?;
        // Nor is anything pushed off the end.
        let content = |c: &SheetCell| crate::cell_has_formula(c) || !c.value.is_empty();
        let over = |c: CellRef| s.cell_after(c).is_some_and(|c| c.row >= crate::MAX_ROWS || c.col >= crate::MAX_COLS);
        if before.rows.iter().any(|r| r.cells.iter().any(|c| content(c) && over(CellRef::new(r.index, c.col)))) {
            return None;
        }
        if s.n == 0 || pushes_off(before, s) {
            return None;
        }
        let all = if book { 0..self.sheets().len() } else { s.sheet..s.sheet + 1 };
        let before = self.sheets()[all.clone()].to_vec();
        let mut twice = |a: i64, b: i64| {
            let mut once = |n: i64| {
                self.shift_cells(s.sheet, s.rows, s.at, n);
                if book {
                    self.shift_other_sheets(Shift { n, ..s });
                }
                self.sheets()[all.clone()].to_vec()
            };
            let made = (once(a), once(b));
            self.sheets_mut()[all.clone()].clone_from_slice(&before);
            made
        };
        let (anew, back) = twice(s.n, -s.n);
        if s.n < 0 {
            // Put back in, they'd be empty: all the sheet has now has to be there again. Moving cells
            // changes how some are kept, so it's told against the sheet after moving them too.
            let (_, same) = twice(-s.n, s.n);
            if !back.iter().zip(&same).all(|(a, b)| super::agents::same_sheet(a, b)) {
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
            origin: c.origin.clone(),
            inline_str: Some(c.inline_str.0),
        }
    }

    /// A cell as checked against a step's fingerprint: a formula's result is left out, since
    /// it's worked out again after every change and a copy taking back its own pending change
    /// doesn't work it out again before checking.
    fn checked_cell(&self, c: &SheetCell) -> SentCell {
        let mut sent = self.sent_cell(c);
        // Keep `inline_str` out of conflict fingerprints so older peers still match cells.
        sent.inline_str = None;
        if c.formula.is_some() || c.origin.get().is_some_and(|o| o.elements().any(|e| e.local == "f")) {
            sent.value = office_core::model::Value::Empty;
        }
        sent
    }

    fn checked_sheet_struct(&self, s: &Sheet) -> SentSheet {
        SentSheet {
            name: s.name.clone(),
            rows: s
                .rows
                .iter()
                .map(|r| SentRow {
                    index: r.index,
                    cells: r.cells.iter().map(|c| self.checked_cell(c)).collect(),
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

    fn sheet_meta_fingerprint(&self, origin: &Origin, size: Option<(u32, u32)>) -> String {
        let sent = self.sent_origin(origin);
        let xml = sent.get().map(|e| e.to_xml_string());
        fingerprint(&(size, xml))
    }

    fn row_origin_fingerprint(&self, origin: Option<&Origin>) -> String {
        let xml = origin.and_then(|o| self.sent_row(o).get().map(|e| e.to_xml_string()));
        fingerprint(&xml)
    }

    fn checked_sheet(&self, s: &Sheet) -> Value {
        let mut sent = serde_json::to_value(self.sent_sheet(s)).unwrap_or(Value::Null);
        let cells = s.rows.iter().flat_map(|r| r.cells.iter());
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
        SheetCell {
            col: c.col,
            value: c.value,
            formula: c.formula.map(Box::new),
            style,
            origin: c.origin,
            inline_str: office_core::model::InlineFlag(c.inline_str.unwrap_or(false)),
        }
    }

    fn sent_sheet(&self, s: &Sheet) -> SentSheet {
        SentSheet {
            name: s.name.clone(),
            rows: s
                .rows
                .iter()
                .map(|r| SentRow {
                    index: r.index,
                    cells: r.cells.iter().map(|c| self.sent_cell(c)).collect(),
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

    fn sent_row(&self, origin: &Origin) -> Origin {
        let newer = |v: &str| v.parse::<usize>().is_ok_and(|i| i >= self.shared_styles);
        match origin.get().filter(|e| e.attr("s").is_some_and(newer)) {
            Some(row) => {
                let mut row = row.clone();
                self.sent_style(&mut row, "s");
                Origin::new(row)
            }
            None => origin.clone(),
        }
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
                if let Some(d) = newer(rule).and_then(|i| styles?.dxf(i)) {
                    rule.set_attr("", "dxfId", format!("#{}", crate::styles::write_dxf(d).to_xml_string()));
                }
            }
        }
        Origin::new(root)
    }

    /// A sent sheet's markup in this copy's terms: each format sent whole finds or takes an index.
    fn real_origin(&mut self, origin: Origin) -> Origin {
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
                        let i = crate::excel_mut(&mut self.doc).styles.add_dxf(&crate::styles::read_dxf(&el));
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
            step = with_returned(&made, step, &live, &moves)?;
        }
        // It has to be all that's changed here, and leave something of the change.
        let still = same_before(&step, &live) && (moves.is_empty() || !same_before(&step, &step.inverse()));
        still.then(|| {
            self.apply(&step, false);
            step
        })
    }

    fn take_cells(&mut self, step: &Value, since: &[(bool, &CStep)], after: Option<&[Moved]>) -> Option<CStep> {
        let mut sent: Vec<&Value> = step["cells"].as_array()?.iter().collect();
        let from = step["sheet"].as_u64()? as usize;
        let mut made: Vec<CellRef> = sent.iter().map(|e| serde_json::from_value(e[0].clone()).ok()).collect::<Option<_>>()?;
        let moves = self.moves(since);
        let places = |cells: &[CellRef]| CStep::Cells { sheet: from, cells: cells.iter().map(|c| (*c, None, None)).collect() };
        let CStep::Cells { sheet, cells: now } = past_all(&moves, places(&made)) else { return None };
        if now.len() != made.len() {
            // Someone deleted some of them, which does as well where it only emptied them.
            let gone = |at: &CellRef| matches!(past_all(&moves, places(&[*at])), CStep::Cells { cells, .. } if cells.is_empty());
            let (lost, kept): (Vec<_>, Vec<_>) = sent.into_iter().zip(made).partition(|(_, at)| gone(at));
            let place = places(&lost.iter().map(|l| l.1).collect::<Vec<_>>());
            let right = |s: &CStep| {
                let CStep::Cells { cells, .. } = s else { return false };
                cells.iter().zip(&lost).all(|(c, (e, _))| e[1] == fingerprint(&c.1.as_ref().map(|c| self.checked_cell(c))))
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
        let is = |i: usize, c: Option<&SheetCell>| fingerprint(&c.map(|c| self.checked_cell(c))) == checks[i];
        let live = self.sheets().get(sheet)?;
        let mut was: Vec<Option<Option<SheetCell>>> =
            now.iter().enumerate().map(|(i, c)| Some(live.cell(c.0)).filter(|l| is(i, *l)).map(|l| l.cloned())).collect();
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
        for ((e, at), was) in sent.iter().zip(&made).zip(was.into_iter().flatten()) {
            let old = was.as_ref().map(|c| self.sent_cell(c));
            let new: Option<SentCell> = take_content(&old, &e[2])?;
            let after = new.map(|mut c| {
                // If an older peer omitted `inline_str` while leaving the text unchanged, keep the
                // local inline-string flag instead of downgrading the cell to a shared string.
                if c.inline_str.is_none() && c.formula.is_none() {
                    c.inline_str = was.as_ref().filter(|w| w.inline_str.0 && w.value == c.value).map(|_| true);
                }
                c.col = at.col;
                self.real_cell(c)
            });
            cells.push((*at, was, after));
        }
        let mine = if moves.is_empty() { Vec::new() } else { cells.clone() };
        let CStep::Cells { mut cells, .. } = past_each(&moves, after, CStep::Cells { sheet: from, cells }) else { return None };
        // Someone deleted what a formula it wrote refers to.
        if breaks(&mine, &cells) {
            return None;
        }
        for (k, (at, old, new)) in cells.iter_mut().enumerate() {
            let live = self.sheets()[sheet].cell(*at).cloned();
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
                        c.origin = Default::default();
                    }
                }
            }
            *old = live;
        }
        let step = CStep::Cells { sheet, cells };
        self.apply(&step, false);
        Some(step)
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
        let is = |v: &SheetsView, s: &CStep| matches!(s, CStep::SheetMeta { before_origin, before_size, .. } if v.sheet_meta_fingerprint(before_origin, *before_size) == check);
        self.take_markup(made, since, after, is, |v, mut was| {
            let CStep::SheetMeta { before_origin, after_origin, before_size, after_size, .. } = &mut was else { return None };
            let old = SentSheetMeta { size: *before_size, origin: v.sent_origin(before_origin) };
            let sent: SentSheetMeta = take_content(&old, &step["after"])?;
            *after_origin = v.real_origin(sent.origin);
            *after_size = sent.size;
            Some(was)
        })
    }

    fn take_row_origin(&mut self, step: &Value, since: &[(bool, &CStep)]) -> Option<CStep> {
        let row = u32::try_from(step["row"].as_u64()?).ok()?;
        let made = CStep::RowOrigin { sheet: step["sheet"].as_u64()? as usize, row, before: None, after: None };
        let check = step["before"].as_str()?;
        let is =
            |v: &SheetsView, s: &CStep| matches!(s, CStep::RowOrigin { before, .. } if v.row_origin_fingerprint(before.as_ref()) == check);
        let to = |v: &mut SheetsView, mut was: CStep| {
            let CStep::RowOrigin { before, after, .. } = &mut was else { return None };
            let old = before.as_ref().map(|o| SentRowOrigin { origin: v.sent_row(o) });
            let sent: Option<SentRowOrigin> = take_content(&old, &step["after"])?;
            *after = sent.map(|r| v.real_row(r.origin));
            Some(was)
        };
        let moves = self.moves(since);
        let gone = |s: &CStep| matches!(s, CStep::RowOrigin { row: u32::MAX, .. });
        let mut now = made.clone();
        for by in &moves {
            // Rows that go in after it went may be it, back.
            let back = matches!(by, Moved::Cells(s, _) if s.rows && s.n > 0) || matches!(by, Moved::Unclear(_));
            if gone(&now) && back && by.lines_on(step_sheet(&now)) {
                return None;
            }
            by.clone().past(&mut now, true);
        }
        if gone(&now) {
            // Someone deleted it, which does as well where it's only hidden or shown, as a filter does.
            let was = self.was(&made, &moves, since, |s| is(self, s))?;
            let CStep::RowOrigin { before, after, .. } = to(self, was)? else { return None };
            let row = |o: &Option<Origin>| o.as_ref().and_then(Origin::get).cloned().unwrap_or_else(|| Element::new(ns::X, "row"));
            let (before, after) = (row(&before), row(&after));
            let rest = |e: &Element| {
                let kept = e.attrs.iter().filter(|a| a.local != "hidden" && !a.is_ns_decl());
                kept.map(|a| (a.local.clone(), a.value.clone())).collect::<Vec<_>>()
            };
            let same = before.children == after.children && rest(&before) == rest(&after);
            return same.then(|| CStep::Cells { sheet: 0, cells: Vec::new() });
        }
        self.take_markup(made, since, None, is, to)
    }

    fn take_merges(&mut self, step: &Value, since: &[(bool, &CStep)]) -> Option<CStep> {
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
        Some(CStep::InsertSheet { index, sheet })
    }

    fn take_remove_sheet(&mut self, step: &Value, since: &[&CStep]) -> Option<CStep> {
        let index = self.map_sheet(step["index"].as_u64()? as usize, since)?;
        if !self.another_shows(index) {
            return None;
        }
        let current = self.sheets().get(index)?;
        if fingerprint(&self.checked_sheet_struct(current)) != step["before"].as_str()? {
            return None;
        }
        let removed = self.sheets_mut().remove(index);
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
                CStep::ChartRefs { moves, .. } => {
                    for m in &moves {
                        m.apply(&mut out.charts, true);
                    }
                }
                CStep::RowOrigin { row, before, .. } => super::commands::apply_row_origin(&mut out, row, before.as_ref()),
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
        if fingerprint(&self.checked_sheet(&was)) != step["before"].as_str()? {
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
        step["check"].as_str().is_none_or(|c| c == self.sheets_fingerprint(live))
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
    /// along. `sent` is one after another on one sheet, several only to delete.
    fn take_shift(&mut self, sent: Vec<Shift>, step: &Value, book: bool, since: &[(bool, &CStep)]) -> Option<CStep> {
        if !book && step["sheet"].as_u64()? != sent.first()?.sheet as u64 {
            return None;
        }
        let shifts = self.shifts_now(sent, since)?;
        let first = *shifts.first()?;
        // How many steps after it are its own. Before it, they've been applied already.
        let with = usize::try_from(with_all(&shifts)).ok()?;
        let content = |c: &SheetCell| crate::cell_has_formula(c) || !c.value.is_empty();
        let over = |c: CellRef| first.cell_after(c).is_some_and(|c| c.row >= crate::MAX_ROWS || c.col >= crate::MAX_COLS);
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
            let (main, companions) = self.shift_now_steps(&shifts, book)?;
            let more = theirs.iter().zip(&broken).any(|(s, was)| self.broken(s, &shifts) > *was);
            for s in companions.iter().rev() {
                self.apply(s, true);
            }
            self.sheets_mut().clone_from(&before);
            if more {
                return None;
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
                CStep::RowOrigin { row, after, .. } => {
                    shifts.iter().all(|s| s.rows) && after.is_some() && *row != u32::MAX && gone(CellRef::new(*row, 0))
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
            return self.checks(self.sheets(), step).then(|| self.take_shift(vec![sent_shift(step)?], step, true, since))?;
        }
        let before = self.sheets().to_vec();
        if fingerprint(&self.checked_sheets(&before)) != step["before"].as_str()? {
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
        let is = |_: &SheetsView, s: &CStep| matches!(s, CStep::Charts { before, .. } if fingerprint(before) == check);
        self.take_markup(made, since, after, is, |_, mut was| {
            let CStep::Charts { before, after, .. } = &mut was else { return None };
            *after = take_content(before, &step["after"])?;
            Some(was)
        })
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
    fn take_follow(&mut self, step: &Value, since: &[(bool, &CStep)]) -> Option<CStep> {
        let names: Vec<NameMove> = serde_json::from_value(step["names"].clone()).ok()?;
        let mut rules = Vec::new();
        for r in Vec::<SentRules>::deserialize(&step["rules"]).ok()? {
            let mut these = |xml: Option<String>| -> Option<Vec<Element>> {
                let root = office_core::xml::parse_element(&xml?).ok()?;
                let root = self.real_origin(Origin::new(root));
                Some(r.place.all(root.get()?).into_iter().cloned().collect())
            };
            rules.push(RuleMove { sheet: r.sheet, place: r.place, at: r.at, from: these(r.from)?, to: these(r.to)? });
        }
        let CStep::Follow { names, rules, .. } = past_all(&self.moves(since), following(names, rules)) else { return None };
        Some(self.followed(&names, &rules))
    }

    fn take_names(&mut self, step: &Value, since: &[(bool, &CStep)], after: Option<&[Moved]>) -> Option<CStep> {
        let check = step["before"].as_str()?;
        let is = |_: &SheetsView, s: &CStep| matches!(s, CStep::Names { before, .. } if fingerprint(&sent_names(before)) == check);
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
        on.flat_map(|(_, s)| crate::tables::parts(pkg, s)).map(|(_, part)| part).collect()
    }

    fn take_part(&mut self, step: &Value, since: &[(bool, &CStep)], then: Option<&[Moved]>) -> Option<CStep> {
        let name = step["name"].as_str().filter(|n| !n.is_empty())?.to_string();
        // A part the step adds isn't there yet, and one it removes ends up empty.
        let pkg = self.doc.package.as_ref()?;
        let before = if pkg.has(&name) { pkg.part(&name).ok()?.to_vec() } else { Vec::new() };
        let check = step["before"].as_str()?;
        let is = |part: &[u8]| fingerprint(&collab::base64(part)) == check;
        let mut after = collab::unbase64(step["after"].as_str()?)?;
        let moves = self.moves(since);
        if moves.is_empty() || before.is_empty() || after.is_empty() || !is_table(&before) {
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
        super::rules::put_part(self.doc.package.as_mut()?, &name, &after);
        Some(CStep::Part { name, before, after })
    }

    /// `made`, what a change from before `moves` made of the table in the part `name`, as it is after
    /// them: past `then`, which are the same once the change's own rows or columns are back. `is` tells
    /// the table it was made from. `None` when someone else changed more of the table (now `live`) than
    /// where it is, or it's gone.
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
        let pkg = self.doc.package.as_ref()?;
        // The sheet it's on, as each of `moves` has it.
        let last = self.sheets().iter().position(|s| crate::tables::parts(pkg, s).iter().any(|(_, part)| part == name))?;
        let (moves, then) = (with_sheets(moves, last), with_sheets(then, last));
        let moved = |mut xml: XmlDoc, by: &Moved, on: usize| {
            match by {
                Moved::Cells(s, sheet) => super::commands::move_table(&mut xml.root, *s, sheet, s.sheet == on)?,
                Moved::Unclear(_) if by.lines_on(Some(on)) => return None,
                _ => {}
            }
            Some(xml)
        };
        let past = |part: &[u8], moves: &[(&Moved, usize)]| moves.iter().try_fold(table(part)?, |xml, (by, on)| moved(xml, by, *on));
        let now = |part: &[u8]| past(part, &moves);
        // What it was made from is what's there now, or what one of the changes since replaced or, for
        // the same copy's own, made. Otherwise it's from the same change, and is here only moved.
        let seen = since.iter().filter_map(|(own, s)| match s {
            CStep::Part { name: n, before, after } if n == name => Some(if *own { after } else { before }),
            _ => None,
        });
        let was = match std::iter::once(live).chain(seen.map(Vec::as_slice)).find(|part| is(part)) {
            Some(part) => now(part)?,
            None => {
                let back = moves.iter().rev().try_fold(table(live)?, |xml, (by, on)| moved(xml, &by.back(), *on))?.to_bytes();
                now(&back).filter(|_| is(&back))?
            }
        };
        let (live, after) = (table(live)?.to_bytes(), past(made, &then)?);
        // Without a column it's filtered by, or the header row, the rows that hides aren't the right ones.
        let filtered = |xml: &XmlDoc| {
            let filter = xml.root.child(ns::X, "autoFilter").filter(|_| xml.root.attr("headerRowCount") != Some("0"));
            filter.map_or(0, |f| f.children_named(ns::X, "filterColumn").count())
        };
        let fits = was.to_bytes() == live && filtered(&after) == filtered(&table(made)?);
        Some(after.to_bytes()).filter(|after| fits && *after != live)
    }
}

fn is_table(part: &[u8]) -> bool {
    office_core::xml::parse(part).is_ok_and(|xml| xml.root.is(ns::X, "table"))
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

impl SheetsView {
    /// Moves the selection, and the cell being typed in, past someone else's rows and columns.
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
        let Some(e) = &mut self.typing else { return };
        let mut at = CStep::Cells { sheet: e.sheet, cells: e.at.map(|at| (at, None, None)).into_iter().collect() };
        if let Moved::Cells(s, name) = by {
            e.moves.push((*s, name.clone(), s.sheet == e.sheet));
        }
        by.clone().past(&mut at, true);
        if let CStep::Cells { sheet, cells } = at {
            e.sheet = sheet;
            e.at = cells.first().map(|c| c.0).filter(|_| sheet != usize::MAX);
        }
        e.moved = true;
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
}

fn following(names: Vec<NameMove>, rules: Vec<RuleMove>) -> CStep {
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
        (CStep::RowOrigin { row, .. }, _) => row != u32::MAX,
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
        // Its markup says where it is again.
        (CStep::RowOrigin { before, .. }, _, CStep::RowOrigin { before: live, .. }) => before.clone_from(live),
        _ => return None,
    }
    Some(step)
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
fn moved_sheet(sheet: Sheet, s: Shift, name: &str, local: bool) -> Sheet {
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
    s.with >= 0
        && before.len() == after.len()
        && moved_sheets(before.to_vec(), s, book).iter().zip(after).all(|(a, b)| {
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
        CStep::RowOrigin { row, before, after, .. } => {
            *before = sheet.rows.binary_search_by_key(row, |r| r.index).ok().map(|i| sheet.rows[i].origin.clone());
            after.clone_from(before);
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
        (CStep::RowOrigin { before, after, .. }, CStep::RowOrigin { before: from, .. }) => {
            (*before, *after) = (from.clone(), from.clone());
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

/// Whether two steps change the same thing.
fn same_place(a: &CStep, b: &CStep) -> bool {
    std::mem::discriminant(a) == std::mem::discriminant(b)
        && step_sheet(a) == step_sheet(b)
        && !matches!((a, b), (CStep::RowOrigin { row: a, .. }, CStep::RowOrigin { row: b, .. }) if a != b)
}

/// Whether two steps of one kind start from the same.
fn same_before(a: &CStep, b: &CStep) -> bool {
    use super::agents::{same_charts, same_origin};
    match (a, b) {
        (CStep::SheetMeta { before_origin: a, before_size: i, .. }, CStep::SheetMeta { before_origin: b, before_size: k, .. }) => {
            i == k && same_origin(a, b)
        }
        (CStep::RowOrigin { before: a, .. }, CStep::RowOrigin { before: b, .. }) => match (a, b) {
            (Some(a), Some(b)) => same_origin(a, b),
            (a, b) => a.is_none() && b.is_none(),
        },
        (CStep::Merges { before: a, .. }, CStep::Merges { before: b, .. }) => a == b,
        (CStep::Charts { before: a, .. }, CStep::Charts { before: b, .. }) => same_charts(a, b),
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

    /// Where the sheet at `i` is after it; past every sheet when it's gone.
    fn sheet(&self, i: usize) -> usize {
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
            mains.iter().all(|(i, _)| *i != k) && mains.iter().any(with)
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
            CStep::RowOrigin { sheet, row, before, after } => {
                if let Moved::Cells(s, _) = &self {
                    // One that's gone stays gone.
                    if s.sheet == *sheet && *row != u32::MAX {
                        let to = if s.rows { s.cell_after(CellRef::new(*row, 0)).map_or(u32::MAX, |c| c.row) } else { *row };
                        // What its markup says about where it is goes, as it does in the sheet.
                        let own = if s.rows { "r" } else { "spans" };
                        if !s.rows || to != *row {
                            before.iter_mut().chain(after).for_each(|o| *o = super::commands::clear_attr(o, own));
                        }
                        *row = to;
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
                    *stale |= shift.is_none_or(|own| own.n < 0);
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
                    for names in [before, after] {
                        **names = moved_names(std::mem::take(&mut **names), *s, name);
                    }
                }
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
            CStep::Part { .. } => {}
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
                    let check = fingerprint(&old.as_ref().map(|c| self.checked_cell(c)));
                    let old = old.as_ref().map(|c| self.sent_cell(c));
                    json!([at, check, send_content(&old, &new.as_ref().map(|c| self.sent_cell(c)))])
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
                    "after": send_content(&old, &new),
                })
            }
            CStep::RowOrigin { sheet, row, before, after } => {
                let old = before.as_ref().map(|o| SentRowOrigin { origin: self.sent_row(o) });
                let new = after.as_ref().map(|o| SentRowOrigin { origin: self.sent_row(o) });
                json!({
                    "k": "rowOrigin",
                    "sheet": sheet,
                    "row": row,
                    "before": self.row_origin_fingerprint(before.as_ref()),
                    "after": send_content(&old, &new),
                })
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
            CStep::Sheet { sheet, before, after, shift, moved } => json!({
                "k": "sheet",
                "shift": shift,
                "moved": moved.as_ref().filter(|_| shift.is_none()),
                "sheet": sheet,
                "before": fingerprint(&self.checked_sheet(before)),
                "after": send_content(&self.sent_sheet(before), &self.sent_sheet(after)),
            }),
            CStep::Book { before, after, shift, moved, .. } => json!({
                "k": "book",
                "shift": shift,
                "moved": moved.as_ref().filter(|_| shift.is_none()),
                "before": fingerprint(&self.checked_sheets(before)),
                "after": send_content(&self.sent_sheets(before), &self.sent_sheets(after)),
            }),
            CStep::Charts { sheet, before, after } => json!({
                "k": "charts",
                "sheet": sheet,
                "before": fingerprint(before),
                "after": send_content(before, after),
            }),
            CStep::ChartRefs { sheet, moves } => json!({ "k": "chartRefs", "sheet": sheet, "moves": moves }),
            CStep::Follow { names, rules, .. } => {
                let text = |r: &RuleMove, these: &[Element]| self.sent_origin(&r.place.alone(these)).get().map(Element::to_xml_string);
                let rules = rules.iter().map(|r| SentRules {
                    sheet: r.sheet,
                    place: r.place,
                    at: r.at,
                    from: text(r, &r.from),
                    to: text(r, &r.to),
                });
                json!({ "k": "follow", "names": names, "rules": rules.collect::<Vec<_>>() })
            }
            CStep::Names { before, after } => json!({
                "k": "names",
                "before": fingerprint(&SentNames { names: before.0.iter().map(sent_name).collect(), origin: before.1.clone() }),
                "after": send_content(
                    &SentNames { names: before.0.iter().map(sent_name).collect(), origin: before.1.clone() },
                    &SentNames { names: after.0.iter().map(sent_name).collect(), origin: after.1.clone() },
                ),
            }),
            CStep::Part { name, before, after } => json!({
                "k": "part",
                "name": name,
                "before": fingerprint(&collab::base64(before)),
                "after": collab::base64(after),
            }),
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
        (self.companions, self.made) = (None, Made::default());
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
        let s = match step["k"].as_str()? {
            _ if companions.is_some() => companions.and_then(|c| self.take_companion(step, c)),
            "cells" => self.take_cells(step, all, after),
            "sheetMeta" => self.take_sheet_meta(step, all, after),
            "rowOrigin" => self.take_row_origin(step, all),
            "merges" => self.take_merges(step, all),
            "insertSheet" => self.take_insert_sheet(step, all),
            "removeSheet" => self.take_remove_sheet(step, since),
            "moveSheet" => self.take_move_sheet(step, since),
            "hideSheet" => self.take_hide_sheet(step, since),
            "renameSheet" => self.take_rename_sheet(step, all, since),
            "sheet" => self.take_sheet(step, all),
            "book" => self.take_book(step, all),
            "charts" => self.take_charts(step, all, after),
            "chartRefs" => self.take_chart_refs(step, all),
            "follow" => self.take_follow(step, all),
            "names" => self.take_names(step, all, after),
            "part" => self.take_part(step, all, after),
            _ => None,
        };
        if let Some(done) = &s {
            last = last.or_else(|| sent_moving(step, done));
            (self.made.change, self.made.last) = (change, last);
            let step = done;
            // Reject a concurrent edit whose formulas/charts/names/rules reference a sheet name
            // that another peer already renamed since this edit's base.
            if since.iter().flat_map(|s| step_renames(s)).any(|(old, _)| step_references_sheet(step, old)) {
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
        if matches!(step, CStep::Sheet { .. } | CStep::Book { .. }) {
            return self.sheets_back(step.clone()).map_or(Back::Stays, Back::Done);
        }
        let (CStep::Cells { sheet, cells }, false) = (step, whole) else {
            let step = self.send_step(step);
            return self.take_step(&step, None).map_or(Back::Stays, Back::Done);
        };
        let Some(live) = self.sheets().get(*sheet) else { return Back::Stays };
        let (mut out, mut stays) = (Vec::new(), false);
        for (at, was, to) in cells {
            let now = live.cell(*at);
            match super::agents::cell_back(was.as_ref(), now, to.as_ref()) {
                Some(cell) if super::agents::same_cell(cell.as_ref(), now) => {}
                Some(cell) => out.push((*at, now.cloned(), cell)),
                None => stays = true,
            }
        }
        if out.is_empty() {
            return if stays { Back::Stays } else { Back::Gone };
        }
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
        let since: Vec<(bool, &CStep)> = others.iter().map(|s| (false, s)).chain(was.iter().map(|s| (true, s))).collect();
        for by in self.moves(&since) {
            self.move_places(&by);
            let tables = self.tables_on(&by);
            self.history.entries_past(by, |steps, by, done| past_tables(steps, by, done, &tables));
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
            serde_json::to_value(self.views[i].sent_sheets(self.views[i].sheets())).unwrap()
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

    #[test]
    fn a_formulas_result_updates_on_both() {
        let mut room = Room::new(&book(), 2);
        room.views[0].set_input(0, CellRef::new(1, 0), "=A1*10");
        room.sync();
        assert_eq!(room.views[0].cell_info(0, CellRef::new(1, 0)).display, "20");
        assert_eq!(room.views[1].cell_info(0, CellRef::new(1, 0)).display, "20");
        room.agree();
    }

    #[test]
    fn edits_to_different_cells_both_survive() {
        let mut room = Room::new(&book(), 2);
        room.views[0].set_input(0, CellRef::new(1, 0), "one");
        room.views[1].set_input(0, CellRef::new(1, 1), "two");
        room.sync();
        for v in &room.views {
            assert_eq!(v.sheets()[0].value(CellRef::new(1, 0)), &Value::Text("one".into()));
            assert_eq!(v.sheets()[0].value(CellRef::new(1, 1)), &Value::Text("two".into()));
        }
        room.agree();
    }

    #[test]
    fn staged_offline_edits_are_lost_one_at_a_time() {
        let mut room = Room::new(&book(), 2);
        room.views[1].set_input(0, CellRef::new(1, 1), "unrelated");
        room.views[1].collab_stage();
        room.views[1].set_input(0, CellRef::new(1, 0), "offline");
        room.views[1].collab_stage();
        room.views[0].set_input(0, CellRef::new(1, 0), "host");
        room.send(0);
        room.deliver();
        room.send(1);
        room.sync();
        for v in &room.views {
            assert_eq!(v.sheets()[0].value(CellRef::new(1, 1)), &Value::Text("unrelated".into()));
            assert_eq!(v.sheets()[0].value(CellRef::new(1, 0)), &Value::Text("host".into()));
        }
        room.agree();
        // Only the conflicting edit is lost, and the copy that made it knows.
        assert_eq!(room.views[1].collab_lost()[0]["at"], "A2");
        assert_eq!(room.views[1].collab_lost().as_array().unwrap().len(), 1);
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
    fn putting_cells_back_finds_their_sheet_after_sheets_move() {
        let mut room = Room::new(&book(), 2);
        room.views[0].add_sheet();
        room.sync();
        room.views[0].set_input(0, CellRef::new(0, 0), "first");
        room.views[1].set_input(0, CellRef::new(0, 0), "second");
        room.sync();
        // Sheet1 moves after the new sheet before the lost value is put back.
        room.views[0].move_sheet(0, 1);
        room.sync();
        let names: Vec<String> = room.views[1].sheets().iter().map(|s| s.name.clone()).collect();
        assert_eq!(room.views[1].collab_lost()[0]["sheet"], names[1].as_str());
        let revision = room.views[1].revision();
        assert!(room.views[1].collab_restore(1));
        assert!(room.views[1].revision() > revision, "the grid draws again at once");
        room.sync();
        room.agree();
        assert_eq!(room.views[0].sheets()[1].value(CellRef::new(0, 0)), &Value::Text("second".into()));
        assert_eq!(room.views[0].sheets()[0].cell(CellRef::new(0, 0)), None);
    }

    #[test]
    fn cells_arent_put_back_once_the_moves_since_are_forgotten() {
        let mut room = Room::new(&book(), 2);
        room.views[0].add_sheet();
        room.sync();
        room.views[0].set_input(0, CellRef::new(0, 0), "first");
        room.views[1].set_input(0, CellRef::new(0, 0), "second");
        room.sync();
        room.views[0].move_sheet(0, 1);
        room.sync();
        for i in 0..520 {
            room.views[0].set_input(0, CellRef::new(5, 0), &i.to_string());
            room.sync();
        }
        assert_eq!(room.views[1].collab_lost()[0]["restore"], false);
        assert!(!room.views[1].collab_restore(1));
    }

    #[test]
    fn a_dismissed_loss_is_forgotten() {
        let mut room = Room::new(&book(), 2);
        room.views[0].set_input(0, CellRef::new(0, 0), "1");
        room.views[1].set_input(0, CellRef::new(0, 0), "3");
        room.sync();
        assert_eq!(room.views[1].collab_lost().as_array().unwrap().len(), 1);
        room.views[1].collab_dismiss(1);
        assert_eq!(room.views[1].collab_lost(), json!([]));
        assert!(!room.views[1].collab_restore(1));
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
    fn conditional_formats_go_by_content_not_index() {
        use crate::rules::RuleSpec;
        let mut room = Room::new(&book(), 2);
        // Both copies add a rule with a new format at once, which gets the same local index.
        let rule = |range: &str, fill: &str| RuleSpec {
            range: range.into(),
            kind: "cellIs".into(),
            operator: "greaterThan".into(),
            value1: "0".into(),
            fill: Some(fill.into()),
            ..Default::default()
        };
        room.views[0].set_conditional(0, None, &rule("A1", "FF0000")).unwrap();
        room.views[1].set_conditional(0, None, &rule("B1", "00FF00")).unwrap();
        room.sync();
        // One sheet step wins; its rule keeps its own color on both copies.
        let fill = |range: &str| if range == "A1" { "FF0000" } else { "00FF00" };
        let kept = room.views[0].conditional_rules(0);
        assert_eq!(kept.len(), 1);
        for (i, v) in room.views.iter().enumerate() {
            let rules = v.conditional_rules(0);
            assert_eq!(rules, kept, "copy {i}");
            assert_eq!(rules[0].spec.fill.as_deref(), Some(fill(&rules[0].spec.range)), "copy {i}");
        }
        let (loser, range) = if kept[0].spec.range == "A1" { (1, "B1") } else { (0, "A1") };
        room.views[loser].set_conditional(0, None, &rule(range, fill(range))).unwrap();
        room.sync();
        for (i, v) in room.views.iter().enumerate() {
            let rules = v.conditional_rules(0);
            assert_eq!(rules.len(), 2, "copy {i}");
            for r in rules {
                assert_eq!(r.spec.fill.as_deref(), Some(fill(&r.spec.range)), "copy {i}");
            }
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
    fn a_sheet_added_reaches_every_copy() {
        let mut room = Room::new(&book(), 2);
        room.views[0].add_sheet();
        room.views[0].rename_sheet(1, "Data");
        room.views[0].set_input(1, CellRef::new(0, 0), "42");
        room.sync();
        assert_eq!(room.views[1].sheets().len(), 2);
        assert_eq!(room.views[1].sheets()[1].name, "Data");
        assert_eq!(room.views[1].sheets()[1].value(CellRef::new(0, 0)), &Value::Number(42.0));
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
    fn taking_back_a_cell_in_a_new_row_leaves_no_row() {
        let mut room = Room::new(&book(), 2);
        room.views[0].set_input(0, CellRef::new(5, 0), "new row");
        room.views[1].rename_sheet(0, "Renamed");
        room.send(1);
        room.send(0);
        room.deliver();
        room.agree();
        assert_eq!(room.views[0].sheets()[0].name, "Renamed");
        assert_eq!(room.views[0].sheets()[0].value(CellRef::new(5, 0)), &Value::Text("new row".into()));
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
    fn an_agents_rows_go_and_the_persons_cells_move_back() {
        let mut room = with_agent(&[&["1"], &["2"], &["3"]]);
        room.views[1].shift_rows(0, 1, 2);
        room.sync();
        set(&mut room, 1, "A2", "agent");
        assert_eq!(inputs(&room.views[0], 0), "A1=1 A2=agent A4=2 A5=3");
        set(&mut room, 0, "B5", "=A5+A4");
        set(&mut room, 0, "C1", "=SUM(A4:A5)");
        assert_eq!(undo_agent(&mut room), (true, 0));
        assert_eq!(inputs(&room.views[0], 0), "A1=1 C1==SUM(A2:A3) A2=2 A3=3 B3==A3+A2");
    }

    #[test]
    fn a_persons_rows_stay_where_they_put_them() {
        let mut room = with_agent(&[&["1"], &["2"], &["3"]]);
        set(&mut room, 1, "A3", "agent");
        set(&mut room, 1, "B1", "=A2");
        room.views[1].shift_rows(0, 2, 1);
        room.sync();
        // Above and below the agent's row, and one inserted by mistake.
        room.views[0].shift_rows(0, 0, 1);
        room.sync();
        room.views[0].shift_rows(0, 5, 1);
        room.sync();
        assert!(room.views[0].undo());
        room.sync();
        set(&mut room, 0, "A1", "Heading");
        set(&mut room, 0, "A6", "last");
        assert_eq!(inputs(&room.views[0], 0), "A1=Heading A2=1 B2==A3 A3=2 A5=agent A6=last");
        assert_eq!(undo_agent(&mut room), (true, 0));
        assert_eq!(inputs(&room.views[0], 0), "A1=Heading A2=1 A3=2 A4=3 A5=last");
    }

    #[test]
    fn a_sheet_whose_new_rows_a_person_filled_stays() {
        let mut room = with_agent(&[&["1"], &["2"]]);
        room.views[1].add_sheet();
        room.sync();
        room.views[1].set_input(1, at("A1"), "agent");
        room.sync();
        room.views[1].shift_rows(0, 1, 1);
        room.sync();
        set(&mut room, 0, "A2", "mine");
        assert_eq!(undo_agent(&mut room), (true, 1));
        assert_eq!(room.views[0].sheets().len(), 1, "the agent's own sheet goes");
        assert_eq!(inputs(&room.views[0], 0), "A1=1 A2=mine A3=2");
    }

    #[test]
    fn an_agents_sheet_the_person_used_stays() {
        let mut room = with_agent(&[&["1"]]);
        for text in ["5", "6"] {
            room.views[1].add_sheet();
            room.sync();
            let last = room.views[1].sheets().len() - 1;
            room.views[1].set_input(last, at("A1"), text);
            room.sync();
        }
        set(&mut room, 0, "B1", "=Sheet3!A1");
        assert_eq!(undo_agent(&mut room), (true, 1));
        let names: Vec<&str> = room.views[0].sheets().iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Sheet1", "Sheet3"]);
        assert_eq!(room.views[0].cell_info(0, at("B1")).display, "6");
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

    #[test]
    fn an_agents_charts_widths_and_merges_go() {
        let mut room = with_agent(&[&["a", "1"], &["b", "2"]]);
        let kind = office_core::model::ChartKind::Column;
        let range = Range::parse("A1:B2").unwrap();
        room.views[0].add_chart(0, range, kind);
        room.sync();
        let before = room.agree();
        room.views[1].add_chart(0, range, kind);
        room.sync();
        room.views[1].move_chart(0, 0, 500.0, 500.0, 200.0, 200.0);
        room.sync();
        room.views[1].set_column_width(0, 1, Some(200.0));
        room.sync();
        room.views[1].set_row_height(0, 1, Some(60.0));
        room.sync();
        room.views[1].toggle_merge(0, Range::parse("D1:E2").unwrap());
        room.sync();
        assert_eq!(undo_agent(&mut room), (true, 0));
        let charts = |v: &serde_json::Value| (v[0]["charts"].clone(), v[0]["merges"].clone());
        assert_eq!(charts(&room.agree()), charts(&before));
        assert_eq!(room.views[0].grid(0).width(1), room.views[0].grid(0).width(5));
        assert_eq!(room.views[0].grid(0).height(1), room.views[0].grid(0).height(5));
        // A chart of the agent's that the person moved stays.
        room.views[1].add_chart(0, range, kind);
        room.sync();
        room.views[0].move_chart(0, 1, 300.0, 300.0, 200.0, 200.0);
        room.sync();
        assert_eq!(undo_agent(&mut room), (false, 1));
        assert_eq!(room.views[0].sheets()[0].charts.len(), 2);
    }

    #[test]
    fn an_agents_changes_can_be_undone_after_it_left() {
        let mut room = with_agent(&[&["1"], &["2"]]);
        set(&mut room, 1, "A2", "agent");
        let v = &mut room.views[0];
        v.collab_stop();
        v.shift_rows(0, 0, 1);
        v.set_input(0, at("B1"), "mine");
        assert!(v.undo());
        assert!(v.redo());
        let agent = "c1";
        assert_eq!(v.collab_undo(agent, 0, false), office_engine::trail::Undone { changed: 1, kept: 0 });
        assert_eq!(inputs(v, 0), "B1=mine A2=1 A3=2");
        assert!(v.undo());
        assert_eq!(inputs(v, 0), "B1=mine A2=1 A3=agent");
    }

    #[test]
    fn undoing_a_sort_loses_nothing_a_person_typed_over() {
        let mut room = with_agent(&[&["3"], &["1"], &["2"]]);
        let keys = [crate::view::SortKey { col: 0, desc: false }];
        room.views[1].sort(0, Range::parse("A1:A3").unwrap(), &keys, Some(false)).unwrap();
        room.sync();
        assert_eq!(inputs(&room.views[0], 0), "A1=1 A2=2 A3=3");
        set(&mut room, 0, "B1", "mine");
        assert_eq!(undo_agent(&mut room), (true, 0));
        assert_eq!(inputs(&room.views[0], 0), "A1=3 B1=mine A2=1 A3=2");
        room.views[1].sort(0, Range::parse("A1:A3").unwrap(), &keys, Some(false)).unwrap();
        room.sync();
        // Over the cell the 2 would go back to.
        set(&mut room, 0, "A3", "typed");
        assert_eq!(undo_agent(&mut room), (false, 1));
        assert_eq!(inputs(&room.views[0], 0), "A1=1 A2=2 A3=typed B3=mine");
    }

    /// Undoes everything agent `c1` did, and says what each formula on the first sheet comes to.
    fn undo_and_show(room: &mut Room, cells: &[&str]) -> Vec<String> {
        undo_agent(room);
        cells.iter().map(|c| room.views[0].cell_info(0, at(c)).display).collect()
    }

    #[test]
    fn a_formula_on_the_way_when_an_agents_sheet_is_undone_keeps_it() {
        let mut room = Room::new(&with_agent(&[&["1"]]).views[0].save().unwrap(), 3);
        room.views[0].collab_watch("c1");
        room.views[1].add_sheet();
        room.sync();
        room.views[1].set_input(1, at("A1"), "10");
        room.sync();
        room.views[2].set_input(0, at("B1"), "=Sheet2!A1");
        room.send(2);
        assert_eq!(undo_and_show(&mut room, &["B1"]), ["10"]);
        assert_eq!(undo_and_show(&mut room, &["B1"]), ["10"], "knowing of the formula, the sheet stays");
    }

    #[test]
    fn a_formula_follows_an_agents_sheet_through_its_new_name() {
        let mut room = with_agent(&[&["1"]]);
        room.views[1].add_sheet();
        room.sync();
        room.views[1].set_input(1, at("A1"), "10");
        room.sync();
        set(&mut room, 0, "B1", "=Sheet2!A1");
        room.views[1].rename_sheet(1, "Budget");
        room.sync();
        assert_eq!(undo_and_show(&mut room, &["B1"]), ["10"]);
        assert_eq!(inputs(&room.views[0], 0), "A1=1 B1==Budget!A1");
    }

    #[test]
    fn sheets_an_agent_swapped_the_names_of_arent_mixed_up() {
        let mut room = with_agent(&[&["1"]]);
        room.views[0].add_sheet();
        room.sync();
        room.views[0].set_input(1, at("A1"), "10");
        room.sync();
        for (sheet, name) in [(0, "Between"), (1, "Sheet1"), (0, "Sheet2")] {
            room.views[1].rename_sheet(sheet, name);
            room.sync();
        }
        set(&mut room, 0, "B1", "=Sheet2!A1-Sheet1!A1");
        assert_eq!(room.views[0].cell_info(0, at("B1")).display, "-9");
        assert_eq!(undo_and_show(&mut room, &["B1"]), ["-9"]);
        assert_eq!(inputs(&room.views[0], 0), "A1=1 B1==Sheet1!A1-Sheet2!A1");
    }

    #[test]
    fn a_persons_chart_follows_its_sheet_back_to_its_name() {
        let mut room = with_agent(&[&["a", "1"], &["b", "2"]]);
        room.views[1].rename_sheet(0, "Budget");
        room.sync();
        room.views[0].add_chart(0, Range::parse("A1:B2").unwrap(), office_core::model::ChartKind::Column);
        room.sync();
        assert_eq!(undo_agent(&mut room), (true, 0));
        let s = &room.views[0].sheets()[0];
        assert_eq!(s.name, "Sheet1");
        assert!(s.charts[0].series[0].values.starts_with("Sheet1!"), "{:?}", s.charts[0].series[0]);
    }

    #[test]
    fn a_formula_made_before_seeing_an_agents_sheet_undone_brings_it_back() {
        let mut room = Room::new(&with_agent(&[&["1"]]).views[0].save().unwrap(), 3);
        room.views[0].collab_watch("c1");
        room.views[1].add_sheet();
        room.sync();
        room.views[1].set_input(1, at("A1"), "10");
        room.sync();
        room.views[0].collab_undo("c1", 0, false);
        room.send(0);
        room.views[2].set_input(0, at("B1"), "=Sheet2!A1");
        room.sync();
        room.agree();
        assert_eq!(room.views[1].cell_info(0, at("B1")).display, "10");
        assert_eq!(undo_and_show(&mut room, &["B1"]), ["10"]);
    }

    #[test]
    fn what_was_typed_after_an_undo_that_is_dropped_stays() {
        let mut room = Room::new(&with_agent(&[&["1"]]).views[0].save().unwrap(), 3);
        room.views[0].collab_watch("c1");
        room.views[1].set_input(0, at("A2"), "agent");
        room.sync();
        room.views[1].add_sheet();
        room.sync();
        room.views[2].set_input(0, at("B1"), "=Sheet2!A1");
        room.send(2);
        room.views[0].collab_undo("c1", 0, false);
        room.views[0].set_input(0, at("C1"), "typed");
        room.sync();
        room.agree();
        let there = inputs(&room.views[1], 0);
        let lost = room.views[0].collab_lost().to_string();
        assert!(there.contains("C1=typed") || lost.contains(r#""at":"C1""#) && lost.contains(r#""restore":true"#), "{there} {lost}");
        assert!(there.contains("B1==Sheet2!A1") && room.views[1].sheets().len() == 2);
    }

    #[test]
    fn what_was_typed_over_a_dropped_undo_goes_back_in_its_row() {
        let mut room = Room::new(&with_agent(&[&["First"], &["Second"]]).views[0].save().unwrap(), 3);
        room.views[0].collab_watch("c1");
        room.views[1].shift_rows(0, 0, 1);
        room.sync();
        room.views[1].add_sheet();
        room.sync();
        room.views[2].set_input(0, at("B1"), "=Sheet2!A1");
        room.send(2);
        assert!(room.views[0].collab_undo("c1", 0, false).changed > 0);
        assert_eq!(inputs(&room.views[0], 0), "A1=First A2=Second");
        room.send(0);
        room.views[0].set_input(0, at("A2"), "my second row");
        room.views[0].set_input(0, at("C2"), "blank before");
        room.sync();
        room.agree();
        assert_eq!(inputs(&room.views[0], 0), "B1==Sheet2!A1 A2=First A3=Second");
        // Rows put in since move it too: someone else's, and one of this copy's not sent yet.
        room.views[2].shift_rows(0, 1, 1);
        room.sync();
        room.views[0].shift_rows(0, 0, 1);
        let lost = room.views[0].collab_lost();
        let entry = lost.as_array().unwrap().iter().find(|l| l["restore"] == true).unwrap();
        assert!(room.views[0].collab_restore(entry["id"].as_u64().unwrap()));
        room.sync();
        room.agree();
        assert_eq!(inputs(&room.views[0], 0), "B2==Sheet2!A1 A4=First A5=my second row C5=blank before");
    }

    #[test]
    fn a_formula_stays_on_its_sheet_past_an_undo_and_a_move() {
        let mut start = with_agent(&[&["1"]]);
        start.views[0].add_sheet();
        start.sync();
        let mut room = Room::new(&start.views[0].save().unwrap(), 3);
        room.views[0].collab_watch("c1");
        room.views[1].add_sheet();
        room.sync();
        room.views[1].set_input(2, at("A1"), "10");
        room.sync();
        room.views[1].move_sheet(2, 1);
        room.sync();
        assert_eq!(room.views[2].sheets()[2].name, "Sheet2");
        room.views[2].set_input(2, at("B1"), "=Sheet3!A1");
        room.send(2);
        let mut delayed = room.queue.pop().unwrap();
        room.seq -= 1;
        assert!(room.views[0].collab_undo("c1", 0, false).changed > 0);
        room.send(0);
        room.deliver();
        room.views[0].move_sheet(1, 0);
        room.send(0);
        room.seq += 1;
        delayed["seq"] = json!(room.seq);
        room.queue.push(delayed);
        room.deliver();
        room.sync();
        room.agree();
        let v = &room.views[0];
        let sheet2 = v.sheets().iter().position(|s| s.name == "Sheet2").unwrap();
        assert_eq!(
            v.cell_info(sheet2, at("B1")).input,
            "=Sheet3!A1",
            "{:?}",
            v.sheets().iter().enumerate().map(|(i, s)| (&s.name, v.cell_info(i, at("B1")).input)).collect::<Vec<_>>()
        );
    }

    /// An agent hides the only sheet that was there, behind one of its own.
    #[test]
    fn undoing_shows_the_sheet_an_agent_hid() {
        let mut room = with_agent(&[&["1"]]);
        room.views[1].add_sheet();
        room.sync();
        room.views[1].hide_sheet(0, true);
        room.sync();
        assert!(room.views[0].sheets()[0].hidden);
        assert_eq!(undo_agent(&mut room), (true, 0));
        room.agree();
        for v in &room.views {
            assert_eq!(v.sheets().iter().map(|s| (s.name.as_str(), s.hidden)).collect::<Vec<_>>(), [("Sheet1", false)]);
        }
        // One the person hid stays hidden, so the agent's has to stay.
        let mut room = with_agent(&[&["1"]]);
        room.views[1].add_sheet();
        room.sync();
        room.views[0].hide_sheet(0, true);
        room.sync();
        assert_eq!(undo_agent(&mut room), (false, 1));
        assert!(room.views[1].sheets()[0].hidden && room.views[1].sheets().len() == 2);
    }

    /// How many random rounds to go through: more with `ROUNDS`, to look for rare cases.
    fn rounds() -> u32 {
        std::env::var("ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(400)
    }

    /// Whatever people and an agent do, undoing the agent's changes leaves what people typed
    /// where nobody else changed it, and undoing that brings everything back.
    #[test]
    fn random_changes_keep_the_persons() {
        let mut seed = 7u32;
        let mut random = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) % n
        };
        for round in 0..rounds() {
            let mut room = with_agent(&[&["1", "2", "3"], &["4", "5", "6"], &["7", "8", "9"]]);
            let mut typed = Vec::new();
            for step in 0..12 {
                let who = random(2) as usize;
                let (r, c) = (random(5), random(4));
                match random(7) {
                    6 => {
                        let keys = [crate::view::SortKey { col: c, desc: random(2) == 0 }];
                        let _ = room.views[1].sort(0, Range::parse("A1:D5").unwrap(), &keys, Some(false));
                    }
                    0 => room.views[who].shift_rows(0, r, if random(3) == 0 { -1 } else { 1 }),
                    1 => room.views[who].shift_cols(0, c, 1),
                    2 => room.views[who].format(
                        0,
                        // Some cells, or the whole column.
                        Range { start: CellRef::new(r, c), end: CellRef::new(if r == 0 { crate::MAX_ROWS - 1 } else { r + 1 }, c) },
                        &FormatPatch { bold: Some(true), ..Default::default() },
                    ),
                    _ => {
                        let text = format!("w{who}-{step}");
                        room.views[who].set_input(0, CellRef::new(r, c), &text);
                        if who == 0 {
                            typed.push(text);
                        }
                    }
                }
                room.sync();
            }
            let before = inputs(&room.views[0], 0);
            let there: Vec<&String> = typed.iter().filter(|t| before.split(' ').any(|c| c.ends_with(&format!("={t}")))).collect();
            let (changed, kept) = undo_agent(&mut room);
            let after = inputs(&room.views[0], 0);
            for t in there {
                assert!(after.split(' ').any(|c| c.ends_with(&format!("={t}"))), "round {round}: {t} is gone\n{before}\n{after}");
            }
            if kept == 0 {
                assert!(!after.contains("w1-"), "round {round}: something of the agent's stayed\n{before}\n{after}");
            }
            if changed {
                assert!(room.views[0].undo(), "round {round}");
                room.sync();
                room.agree();
                assert_eq!(inputs(&room.views[0], 0), before, "round {round}");
            }
        }
    }

    /// The same with sheets: added, renamed, moved and deleted by both, and formulas of the
    /// person's that read them, which have to come to what they did.
    #[test]
    fn random_sheet_changes_keep_the_persons_formulas() {
        let mut seed = 3u32;
        let mut random = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) % n
        };
        for round in 0..rounds() {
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
        }
    }

    /// People fill in cells and read the agent's sheets while undos of its changes are on their
    /// way: what they typed stays, their formulas keep working, and every copy agrees.
    #[test]
    fn random_cells_across_an_undo_stay() {
        let mut seed = 17u32;
        let mut random = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) % n
        };
        let bytes = with_agent(&[&["1"]]).views[0].save().unwrap();
        for round in 0..rounds() {
            let mut room = Room::new(&bytes, 3);
            room.views[0].collab_watch("c1");
            let mut typed = Vec::new();
            // A new sheet with a name one coming back has keeps that one out, so none is added then.
            let mut undone = false;
            for step in 0..14 {
                let who = random(3);
                let v = &mut room.views[who as usize];
                match (who, random(4)) {
                    (0, 0) => undone |= v.collab_undo("c1", 0, false).changed > 0,
                    (1, 0) if v.sheets().len() < 4 && !undone => v.add_sheet(),
                    (1, _) => v.set_input(random(v.sheets().len() as u32) as usize, CellRef::new(random(3), 0), &format!("{step}")),
                    (_, what) => {
                        let to = CellRef::new(step, 2 + who);
                        let from = quote_sheet(&v.sheets().last().unwrap().name.clone());
                        let text = if what == 1 { format!("={from}!A1+{step}") } else { format!("w{who}-{step}") };
                        v.set_input(0, to, &text);
                        typed.push((who as usize, to, text));
                    }
                }
                match random(4) {
                    0 => room.sync(),
                    1 => room.send(random(3) as usize),
                    2 => room.deliver(),
                    _ => {}
                }
            }
            room.sync();
            room.agree();
            for (who, to, text) in typed {
                let cell = room.views[0].sheets()[0].cell(to).cloned();
                let there = cell.as_ref().is_some_and(|c| match &c.formula {
                    Some(f) => format!("={f}") == text && !matches!(c.value, Value::Error(_)),
                    None => c.value == Value::Text(text.as_str().into()),
                });
                let lost = room.views[who].collab_lost();
                let put_back = lost.as_array().unwrap().iter().any(|l| l["what"] == "cells" && l["restore"] == true);
                assert!(there || put_back, "round {round}: {text} in {to} is {cell:?}\n{lost}");
            }
        }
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

    #[test]
    fn undo_follows_a_cell_past_others_rows_and_sheets() {
        for back in [false, true] {
            let mut room = items();
            room.views[1].set_input(0, at("B4"), "mine");
            room.views[1].set_input(0, at("C4"), "=A4");
            if back {
                room.sync();
            }
            room.views[0].shift_rows(0, 1, 2);
            room.views[0].shift_cols(0, 0, 1);
            room.sync();
            assert_eq!((says(&room.views[1], "C6"), says(&room.views[1], "D6")), ("mine".into(), "=B6".into()));
            assert!(room.views[1].undo());
            assert!(room.views[1].undo());
            assert_eq!(room.views[1].undo_stays(), Stays::Nothing);
            room.sync();
            assert_eq!(
                (says(&room.views[0], "B6"), says(&room.views[0], "C6"), says(&room.views[0], "D6")),
                ("item4".into(), "".into(), "".into())
            );
            room.views[0].shift_rows(0, 0, 1);
            room.sync();
            assert!(room.views[1].redo() && room.views[1].redo());
            assert_eq!(room.views[1].sel.focus, (6, 3));
            room.sync();
            room.agree();
            assert_eq!((says(&room.views[0], "C7"), says(&room.views[0], "D7")), ("mine".into(), "=B7".into()));
        }
    }

    #[test]
    fn undo_takes_back_the_cells_nobody_changed_since() {
        let mut room = items();
        room.views[1].set_input(0, at("B1"), "older");
        room.views[1].paste(0, Range::parse("C1").unwrap(), "a\tb\nc\td", None);
        room.sync();
        room.views[0].set_input(0, at("D1"), "theirs");
        room.sync();
        assert!(room.views[1].undo());
        assert_eq!(room.views[1].undo_stays(), Stays::Some);
        room.sync();
        room.agree();
        let all = |v: &SheetsView| ["C1", "D1", "C2", "D2"].map(|c| says(v, c)).join("|");
        assert_eq!(all(&room.views[0]), "|theirs||");
        assert!(room.views[1].redo());
        room.sync();
        assert_eq!(all(&room.views[0]), "a|theirs|c|d");
        // One that's all theirs now is let go for the one before it.
        assert!(room.views[1].undo());
        room.views[1].set_input(0, at("E1"), "mine");
        room.sync();
        room.views[0].set_input(0, at("E1"), "theirs");
        room.sync();
        assert!(room.views[1].undo());
        assert_eq!(room.views[1].undo_stays(), Stays::All);
        room.sync();
        room.agree();
        assert_eq!((says(&room.views[0], "B1"), says(&room.views[0], "E1")), ("".into(), "theirs".into()));
    }

    #[test]
    fn undoing_a_value_keeps_the_format_someone_gave_it() {
        let mut room = items();
        room.views[1].set_input(0, at("A1"), "mine");
        room.sync();
        room.views[0].format(0, Range::parse("A1").unwrap(), &FormatPatch { bold: Some(true), ..Default::default() });
        room.sync();
        assert!(room.views[1].undo());
        assert_eq!(room.views[1].undo_stays(), Stays::Nothing);
        room.sync();
        room.agree();
        assert_eq!(says(&room.views[0], "A1"), "item1");
        let bold = |v: &SheetsView| {
            v.sheets()[0]
                .cell(at("A1"))
                .and_then(|c| c.style)
                .is_some_and(|s| serde_json::to_value(v.cell_format(s)).unwrap().to_string().contains("\"bold\":true"))
        };
        assert!(bold(&room.views[0]) && bold(&room.views[1]));
    }

    #[test]
    fn undoing_rows_leaves_what_others_wrote_around_them() {
        for deleted in [false, true] {
            let mut room = items();
            room.views[0].set_input(0, at("B5"), "=A5");
            room.sync();
            room.views[1].shift_rows(0, 1, if deleted { -1 } else { 1 });
            room.sync();
            let (row, seen) = if deleted { ("B3", "=A4") } else { ("B5", "=A6") };
            room.views[0].set_input(0, at(row), "theirs");
            room.sync();
            assert_eq!(says(&room.views[1], if deleted { "B4" } else { "B6" }), seen);
            assert!(room.views[1].undo(), "deleted {deleted}");
            assert_eq!(room.views[1].undo_stays(), Stays::Nothing);
            room.sync();
            room.agree();
            let v = &room.views[0];
            assert_eq!(
                ["A1", "A2", "A3", "A4", "A5", "B4", "B5"].map(|c| says(v, c)).join("|"),
                "item1|item2|item3|item4|item5|theirs|=A5"
            );
        }
        // What someone wrote in a new row stays, and so does the row.
        let mut room = items();
        room.views[1].shift_rows(0, 1, 1);
        room.sync();
        room.views[0].set_input(0, at("A2"), "theirs");
        room.sync();
        assert!(!room.views[1].undo());
        assert_eq!(room.views[1].undo_stays(), Stays::All);
        room.sync();
        room.agree();
        assert_eq!(says(&room.views[0], "A2"), "theirs");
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
            let widths: Vec<_> = (0..12).map(|c| crate::column_width(&v.doc, 0, c)).collect();
            let mut merges: Vec<_> = s.merges.iter().map(Range::to_string).collect();
            merges.sort();
            let rules = s.origin.get().into_iter().flat_map(|o| o.elements()).filter(|e| e.local == "conditionalFormatting");
            let rules: Vec<_> = rules.map(|e| e.attr("sqref").map(str::to_string)).collect();
            (cells.into_iter().filter(|c| c.2 != Value::Empty).collect::<Vec<_>>(), heights, widths, merges, rules)
        };
        // Items 2 and 3 are gone. What someone does then, and the same where nothing went.
        let kept: [(&str, Edit, Edit); 8] = [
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
            // Widths stay on their letters when columns go in or out.
            ("a width", |v, _| v.set_column_width(0, 2, Some(200.0)), |v, _| v.set_column_width(0, 2, Some(200.0))),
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

    /// Eight items down column A of Sheet1 (or along row 1), and a second sheet with formulas, a chart, a
    /// rule and a list about them, so what goes in or out on the first holds both. `edit` is made to it.
    fn items_with_far_things(rows: bool, edit: &dyn Fn(&mut SheetsView)) -> Room {
        use crate::rules::{RuleSpec, ValidationSpec};
        let r = |s: &str| turned(rows, s).to_string();
        let far = |s: &str| format!("Sheet1!{}", r(s));
        let mut v = SheetsView::blank(office_core::model::Kind::Sheets);
        (1..9).for_each(|n| v.set_input(0, turned(rows, &format!("A{n}")).start, &format!("item{n}")));
        v.add_sheet();
        for (cell, of) in [("A1", "A5"), ("A2", "A3"), ("A3", "A1:A8")] {
            v.set_input(1, at(cell), &format!("=COUNTA({})", far(of)));
        }
        let rule = RuleSpec {
            range: "B2:B9".into(),
            kind: "expression".into(),
            value1: format!("={}=\"item5\"", far("A5")),
            fill: Some("FF0000".into()),
            ..Default::default()
        };
        v.set_conditional(1, None, &rule).unwrap();
        let list = ValidationSpec { kind: "list".into(), value1: format!("={}", far("A4:A6")), ..Default::default() };
        v.set_validation(1, Range::parse("C1").unwrap(), &list).unwrap();
        let chart = v.add_chart(1, Range::parse("H1:H2").unwrap(), office_core::model::ChartKind::Column).unwrap();
        v.set_chart(1, chart, &crate::view::charts::ChartPatch { range: Some(far("A1:A6")), ..Default::default() });
        edit(&mut v);
        Room::new(&v.save().unwrap(), 2)
    }

    /// A range, or with columns the one that's to them what it is to rows.
    fn turned(rows: bool, range: &str) -> Range {
        let r = Range::parse(range).unwrap();
        let turn = |c: CellRef| if rows { c } else { CellRef::new(c.col, c.row) };
        Range { start: turn(r.start), end: turn(r.end) }
    }

    /// All that's on every sheet: what's in the cells and which are bold, charts, merges and markup.
    fn all_there(v: &SheetsView) -> Vec<String> {
        let mut out = Vec::new();
        for (i, s) in v.sheets().iter().enumerate() {
            for (r, c) in s.rows.iter().flat_map(|r| r.cells.iter().map(move |c| (r.index, c))) {
                let bold = crate::format_of(&v.doc, i, CellRef::new(r, c.col)).font.bold;
                let says = crate::formula(&v.doc, i, CellRef::new(r, c.col)).unwrap_or_default();
                if bold || !c.value.is_empty() {
                    out.push(format!("{i} {r},{} {says} {:?} {bold}", c.col, c.value));
                }
            }
            out.extend(s.charts.iter().flat_map(|c| &c.series).map(|s| format!("{i} chart {:?} {}", s.categories, s.values)));
            out.push(format!("{i} {:?}", s.merges.iter().map(Range::to_string).collect::<Vec<_>>()));
            let rules = s.origin.get().into_iter().flat_map(Element::elements);
            let rules = rules.filter(|e| matches!(&*e.local, "conditionalFormatting" | "dataValidations"));
            out.extend(rules.map(|e| format!("{i} {}", e.to_xml_string())));
        }
        out
    }

    /// With charts and rules on another sheet, what goes in or out holds the whole workbook. Undone once
    /// someone has typed on any sheet, it's as if it never did, and what they typed is there.
    #[test]
    fn undoing_rows_other_sheets_are_about_keeps_what_someone_typed() {
        // Given where item 5 is.
        type Edit = fn(&mut SheetsView, bool, u32);
        let edits: [(&str, Edit); 7] = [
            ("nothing in the end", |v, _, _| {
                v.set_input(1, at("E9"), "theirs");
                v.set_input(1, at("E9"), "");
            }),
            ("a value beside an item", |v, rows, n| v.set_input(0, turned(rows, &format!("C{n}")).start, "theirs")),
            ("a formula beside an item", |v, rows, n| {
                v.set_input(0, turned(rows, &format!("C{n}")).start, &format!("={}", turned(rows, &format!("A{n}"))));
            }),
            ("a value on the other sheet", |v, _, _| v.set_input(1, at("E9"), "theirs")),
            ("a formula on the other sheet", |v, rows, n| {
                v.set_input(1, at("A1"), &format!("=Sheet1!{}", turned(rows, &format!("A{n}"))));
            }),
            // Item 3 is gone while the rows are out: the formula is broken then.
            ("the look of a formula", |v, _, _| {
                v.format(1, Range::parse("A2").unwrap(), &FormatPatch { bold: Some(true), ..Default::default() });
            }),
            ("a merge on the other sheet", |v, _, _| v.toggle_merge(1, Range::parse("E1:F2").unwrap())),
        ];
        // What it does, and where item 5 is then.
        type Change = fn(&mut SheetsView, bool);
        let changes: [(&str, Change, u32); 3] = [
            ("in", |v, rows| if rows { v.shift_rows(0, 1, 2) } else { v.shift_cols(0, 1, 2) }, 7),
            ("out", |v, rows| if rows { v.shift_rows(0, 1, -2) } else { v.shift_cols(0, 1, -2) }, 3),
            // Items 1, 2 and 4: a filter works on rows only.
            ("out through a filter", |v, _| v.delete_visible_rows(0, 0..=3), 2),
        ];
        for (how, change, five) in changes {
            for rows in [true, false].into_iter().filter(|rows| *rows || !how.contains("filter")) {
                let filter: &dyn Fn(&mut SheetsView) = if how.contains("filter") { &hide_every_other } else { &|_| {} };
                for (what, edit) in edits {
                    let what = format!("{what}, {how}, rows {rows}");
                    let mut want = items_with_far_things(rows, filter);
                    edit(&mut want.views[0], rows, 5);
                    let mut room = items_with_far_things(rows, filter);
                    change(&mut room.views[1], rows);
                    room.sync();
                    edit(&mut room.views[0], rows, five);
                    room.sync();
                    assert!(room.views[1].undo(), "{what}");
                    assert_eq!(room.views[1].undo_stays(), Stays::Nothing, "{what}");
                    room.sync();
                    room.agree();
                    for v in &room.views {
                        assert_eq!(all_there(v), all_there(&want.views[0]), "{what}");
                        assert_eq!(v.collab_lost(), json!([]), "{what}");
                    }
                }
            }
        }
    }

    /// Where the same would lose something of theirs, or leave it pointing at the wrong place, it stays.
    #[test]
    fn undoing_rows_other_sheets_are_about_stops_at_what_someone_did_to_them() {
        type Edit = fn(&mut SheetsView, bool);
        // Whether the rows were put in or deleted, and what someone did then.
        let edits: [(&str, bool, Edit); 6] = [
            ("a value in a new one", false, |v, rows| v.set_input(0, turned(rows, "C2").start, "theirs")),
            ("a formula about a new one", false, |v, rows| v.set_input(1, at("E9"), &format!("=Sheet1!{}", turned(rows, "A2")))),
            ("the chart", true, |v, _| {
                v.set_chart(1, 0, &crate::view::charts::ChartPatch { title: Some("Theirs".into()), ..Default::default() });
            }),
            ("a list", true, |v, _| {
                let list = crate::rules::ValidationSpec { kind: "list".into(), value1: "Yes, No".into(), ..Default::default() };
                v.set_validation(1, Range::parse("D1").unwrap(), &list).unwrap();
            }),
            ("rows of their own", true, |v, rows| if rows { v.shift_rows(0, 0, 1) } else { v.shift_cols(0, 0, 1) }),
            ("rows on the other sheet", true, |v, rows| if rows { v.shift_rows(1, 0, 1) } else { v.shift_cols(1, 0, 1) }),
        ];
        for (what, deleted, edit) in edits {
            for rows in [true, false] {
                let mut room = items_with_far_things(rows, &|_| {});
                let n = if deleted { -2 } else { 2 };
                if rows {
                    room.views[1].shift_rows(0, 1, n);
                } else {
                    room.views[1].shift_cols(0, 1, n);
                }
                room.sync();
                edit(&mut room.views[0], rows);
                room.sync();
                let before = room.agree();
                assert!(!room.views[1].undo(), "{what}, rows {rows}");
                assert_eq!(room.views[1].undo_stays(), Stays::All, "{what}, rows {rows}");
                room.sync();
                assert_eq!(room.agree(), before, "{what}, rows {rows}");
            }
        }
        // Rows of theirs around new ones move, and don't stand in the way.
        let mut room = items_with_far_things(true, &|_| {});
        room.views[1].shift_rows(0, 3, 2);
        room.sync();
        room.views[0].shift_rows(0, 1, 1);
        room.sync();
        assert!(room.views[1].undo());
        room.sync();
        room.agree();
        let mut want = items_with_far_things(true, &|_| {});
        want.views[0].shift_rows(0, 1, 1);
        assert_eq!(all_there(&room.views[0]), all_there(&want.views[0]));
        // Someone deletes a new row with one of their own, and undoes that: it can't be told any more where the
        // new ones are.
        let mut room = items_with_far_things(true, &|_| {});
        room.views[1].shift_rows(0, 2, 2);
        room.sync();
        room.views[0].shift_rows(0, 1, -2);
        room.sync();
        assert!(room.views[0].undo());
        room.sync();
        let before = room.agree();
        assert!(!room.views[1].undo());
        assert_eq!(room.agree(), before);
        // Nor do they go in again beside rows of theirs.
        let mut room = items_with_far_things(true, &|_| {});
        room.views[1].shift_rows(0, 4, 1);
        room.sync();
        assert!(room.views[1].undo());
        room.sync();
        room.views[0].shift_rows(0, 1, 1);
        room.sync();
        let before = room.agree();
        assert!(!room.views[1].redo());
        assert_eq!(room.agree(), before);
    }

    #[test]
    fn undo_after_sharing_stops_finds_its_cell() {
        let mut room = items();
        room.views[1].set_input(0, at("B4"), "mine");
        room.sync();
        room.views[0].shift_rows(0, 1, 1);
        room.sync();
        let v = &mut room.views[1];
        v.collab_stop();
        assert!(v.undo());
        assert_eq!((says(v, "B4"), says(v, "B5"), says(v, "A5")), ("".into(), "".into(), "item4".into()));
        assert!(v.redo());
        assert_eq!(says(v, "B5"), "mine");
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
        let there = |item: &str| {
            let cells = v.sheets()[0].rows.iter().flat_map(|r| &r.cells);
            cells.filter(|c| matches!(&c.value, Value::Text(t) if **t == *item)).count() > 0
        };
        let wrong = on_items(v)
            .into_iter()
            .filter(|(kind, on, item)| on.as_ref() != Some(item) && there(item) && (kind == "name" || on.as_deref() != Some("#REF!")));
        wrong.map(|(kind, on, item)| format!("the {kind} for {item} is on {on:?}")).collect()
    }

    /// Everything that can be about a row, put there while someone else's rows go in or out, or come
    /// back: whichever the relay puts first, it's on its item, and nothing is lost.
    #[test]
    fn what_someone_puts_on_a_row_stays_on_it_as_rows_move() {
        type Rows = fn(&mut SheetsView);
        let rows: [(&str, Rows, Rows); 7] = [
            ("in above", |_| {}, |v| v.shift_rows(0, 1, 2)),
            ("in right above", |_| {}, |v| v.shift_rows(0, 4, 1)),
            ("in below", |_| {}, |v| v.shift_rows(0, 5, 1)),
            ("out above", |_| {}, |v| v.shift_rows(0, 1, -2)),
            ("back in", |v| v.shift_rows(0, 1, -2), |v| assert!(v.undo())),
            ("back out", |v| v.shift_rows(0, 1, 2), |v| assert!(v.undo())),
            ("a filter's out", |v| hide_every_other(v), |v| v.delete_visible_rows(0, 0..=3)),
        ];
        for kind in KINDS {
            for (how, before, change) in rows {
                for first in [0, 1] {
                    let mut room = named_items(2);
                    before(&mut room.views[0]);
                    room.sync();
                    let row = (0..12).find(|r| says(&room.views[1], &format!("A{}", r + 1)) == "item5").unwrap();
                    change(&mut room.views[0]);
                    put_on_item(&mut room.views[1], kind, row, 5);
                    let count = on_items(&room.views[1]).len();
                    room.send(first);
                    room.send(1 - first);
                    room.sync();
                    room.agree();
                    let what = format!("{kind}, {how}, copy {first} first");
                    for v in &room.views {
                        assert_eq!(misplaced(v), Vec::<String>::new(), "{what}");
                        assert_eq!(on_items(v).len(), count, "{what}");
                    }
                    // Some hold the whole sheet, or all of them. Rows only go back in around cells,
                    // heights and merges that changed, with nothing elsewhere that refers to them.
                    // The person whose rows they are hears of it.
                    let stays = how == "back in" && !["note", "formula", "merge", "height"].contains(&kind);
                    if first == 1 && stays {
                        assert_eq!(room.views[0].collab_lost().as_array().unwrap().len(), 1, "{what}");
                    } else {
                        assert_eq!((room.views[0].collab_lost(), room.views[1].collab_lost()), (json!([]), json!([])), "{what}");
                    }
                    let names = |v: &SheetsView| crate::names(&v.doc).to_vec();
                    assert_eq!(names(&room.views[0]), names(&room.views[1]), "{what}");
                }
            }
        }
    }

    /// Inserting or deleting rows or columns goes as just that, and the other copies and a crash log make
    /// of it what it was where it was made, with everything that refers to them.
    #[test]
    fn rows_and_columns_go_without_the_sheet_they_are_on() {
        let says = |v: &SheetsView| {
            let names: Vec<String> = crate::names(&v.doc).iter().map(|n| format!("{} {}", n.name, n.formula)).collect();
            let sheets: Vec<SentSheet> = v.sheets().iter().map(|s| v.checked_sheet_struct(s)).collect();
            (json!(sheets), names)
        };
        for kind in KINDS {
            for (rows, at, n) in [(true, 2, 2), (true, 4, 1), (true, 1, -2), (true, 4, -1), (false, 0, 1), (false, 0, -1), (false, 9, 1)] {
                let mut room = named_items(2);
                put_on_item(&mut room.views[0], kind, 4, 5);
                room.sync();
                let mut alone = SheetsView::open(&room.views[0].save().unwrap(), "x").unwrap();
                let mut crashed = SheetsView::open(&alone.save().unwrap(), "x").unwrap();
                alone.recovery_start();
                let shift = |v: &mut SheetsView| if rows { v.shift_rows(0, at, n) } else { v.shift_cols(0, at, n) };
                type Change<'a> = (&'a str, &'a dyn Fn(&mut SheetsView));
                let changes: [Change; 3] = [("made", &shift), ("undone", &|v| assert!(v.undo())), ("redone", &|v| assert!(v.redo()))];
                for (how, change) in changes {
                    let what = format!("{kind}, rows {rows}, {n} at {at}, {how}");
                    change(&mut room.views[0]);
                    let made = says(&room.views[0]);
                    room.send(0);
                    if how == "made" {
                        assert!(room.queue[0]["steps"]["steps"][0]["after"].is_null(), "{what}");
                    }
                    room.sync();
                    for v in &room.views {
                        assert_eq!(says(v), made, "{what}");
                    }
                    change(&mut alone);
                    let collab::JournalTake::Delta(log) = alone.recovery_take() else { panic!("{what}") };
                    assert!(crashed.recovery_apply(&log), "{what}");
                    assert_eq!(says(&crashed), says(&alone), "{what}");
                }
            }
        }
    }

    /// Rows go in on their sheet when someone deletes one before it at the same time.
    #[test]
    fn rows_go_in_as_someone_deletes_a_sheet_before() {
        let mut room = Room::new(&book(), 2);
        room.views[0].add_sheet();
        set_on(&mut room, 0, 1, "A1", "first");
        room.sync();
        room.views[1].delete_sheet(0);
        room.views[0].shift_rows(1, 0, 1);
        room.send(1);
        room.send(0);
        room.sync();
        room.agree();
        assert_eq!((says(&room.views[1], "A1"), says(&room.views[1], "A2")), ("".into(), "first".into()));
        assert_eq!(room.views[0].collab_lost(), json!([]));
    }

    /// A deletion that waits behind an undo of an agent's, which is dropped, takes nothing of someone else's.
    #[test]
    fn a_deletion_after_a_dropped_undo_leaves_what_someone_typed() {
        let mut room = Room::new(&book(), 3);
        room.views[0].collab_watch("c1");
        set(&mut room, 1, "A1", "agent");
        room.sync();
        room.views[0].collab_undo("c1", 0, false);
        room.views[0].shift_rows(0, 4, -1);
        room.views[2].set_input(0, at("A1"), "theirs");
        room.views[2].set_input(0, at("A5"), "theirs too");
        room.send(2);
        room.sync();
        room.agree();
        assert_eq!((says(&room.views[1], "A1"), says(&room.views[1], "A5")), ("theirs".into(), "theirs too".into()));
        assert!(room.views[0].collab_lost().as_array().unwrap().iter().any(|l| l["what"] == "sheet"));
    }

    /// Deleted rows come back between the ones they were between, whatever rows someone else puts in or
    /// deletes, also among those put in since, and what follows in one change goes where it was made.
    #[test]
    fn random_undo_of_deleted_rows_keeps_their_order() {
        for round in 0..rounds() * 2 {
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
        }
    }

    /// Rows put in are undone after someone's change to another sheet, with a rule to the end of the sheet, which
    /// they pushed off it.
    #[test]
    fn undoing_rows_keeps_a_rule_to_the_last_row() {
        use crate::rules::ValidationSpec;
        let mut room = named_items(2);
        let list = ValidationSpec { kind: "custom".into(), value1: "=A2>0".into(), ..Default::default() };
        room.views[0].set_validation(0, Range::parse("A2:A1048576").unwrap(), &list).unwrap();
        room.sync();
        let was = room.agree();
        room.views[1].shift_rows(0, 1, 1);
        room.sync();
        set_on(&mut room, 0, 1, "A1", "elsewhere");
        assert!(room.views[1].undo());
        assert_eq!(room.views[1].undo_stays(), Stays::Nothing);
        room.sync();
        assert_eq!(room.agree()[0], was[0]);
    }

    /// An undo that waits for this copy's own change to come back stays just as it is.
    #[test]
    fn what_follows_an_undo_that_waits_stays() {
        // Heights as a file has them, whose markup says which row it is.
        let mut v = SheetsView::open(&book(), "x").unwrap();
        v.set_input(0, at("A6"), "sixth");
        v.set_row_height(0, 5, Some(40.0));
        let mut room = Room::new(&v.save().unwrap(), 2);
        room.views[0].shift_rows(0, 1, 2);
        room.views[0].set_input(0, at("C1"), "typed");
        room.sync();
        assert!(room.views[0].undo());
        room.send(0);
        assert!(room.views[0].undo());
        room.views[0].collab_stage();
        room.views[0].set_row_height(0, 5, Some(60.0));
        let made = room.normalized(0);
        room.sync();
        assert_eq!(room.agree(), made);
        assert_eq!(room.views[0].collab_lost(), json!([]));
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

    /// A name, and formulas on another sheet, say where things were before one's own rows went in and
    /// after: someone else's rows since move each as it was then.
    #[test]
    fn undoing_rows_takes_what_refers_to_them_back_past_someone_elses() {
        for at_row in 0..9 {
            for n in [1, 2, -1] {
                let mut room = named_items(2);
                for item in 1..9 {
                    put_on_item(&mut room.views[0], "far formula", item - 1, item);
                }
                room.sync();
                room.views[1].shift_rows(0, 3, 2);
                room.sync();
                room.views[0].shift_rows(0, at_row, n);
                room.sync();
                let gone = on_items(&room.views[0]).iter().filter(|o| o.1.as_deref() == Some("#REF!")).count();
                let undone = room.views[1].undo();
                room.sync();
                room.agree();
                for v in &room.views {
                    assert_eq!(misplaced(v), Vec::<String>::new(), "{n} at {at_row}");
                    let now = on_items(v).iter().filter(|o| o.1.as_deref() == Some("#REF!")).count();
                    assert_eq!(now, gone, "{n} at {at_row}, undone {undone}");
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

    /// The same with a sheet the agent renamed, also when someone's row goes in where its rows were just before.
    #[test]
    fn undoing_an_agents_sheet_name_takes_what_refers_to_it_back() {
        for raced in [false, true] {
            let mut room = named_items(3);
            (5..9).for_each(|item| put_on_item(&mut room.views[0], "far formula", item - 1, item));
            room.sync();
            room.views[1].collab_watch("c0");
            room.views[0].rename_sheet(0, "Budget");
            room.views[0].shift_rows(0, 4, -4);
            room.sync();
            if raced {
                room.views[2].shift_rows(0, 4, 1);
            }
            assert_eq!(room.views[1].collab_undo("c0", 0, false).kept, 0);
            room.send(2);
            room.sync();
            room.agree();
            for v in &room.views {
                assert_eq!((v.sheets()[0].name.as_str(), v.collab_lost()), ("Sheet1", json!([])));
                assert!(crate::names(&v.doc).iter().all(|n| n.formula.starts_with("Sheet1!")), "raced {raced}");
                // The eight names and four formulas.
                let on = on_items(v);
                assert_eq!(on.iter().filter(|(_, on, item)| on.as_ref() == Some(item)).count(), 12, "raced {raced}: {on:?}");
            }
        }
    }

    /// The same when the last rows were deleted, and someone's go in or out first, right there or in the empty
    /// ones above: the rows come back where what goes with them says.
    #[test]
    fn the_last_rows_come_back_with_what_goes_with_them_after_someone_elses() {
        for (at_row, n) in [(4, 1), (4, 2), (3, 1), (2, 2), (2, -1), (3, -1)] {
            let what = format!("{n} at {at_row}");
            let mut room = named_items(2);
            (5..9).for_each(|item| put_on_item(&mut room.views[0], "far formula", item - 1, item));
            // Rows 3 and 4 are new ones, with nothing in them.
            room.views[0].shift_rows(0, 2, -2);
            room.views[0].shift_rows(0, 2, 2);
            room.views[0].shift_rows(0, 4, -4);
            room.sync();
            room.views[1].shift_rows(0, at_row, n);
            assert!(room.views[0].undo(), "{what}");
            room.send(1);
            room.send(0);
            room.sync();
            room.agree();
            for v in &room.views {
                assert_eq!(v.collab_lost(), json!([]), "{what}");
                assert_eq!(misplaced(v), Vec::<String>::new(), "{what}");
                // The names of items 1, 2 and 5 to 8, and the formulas.
                assert_eq!(on_items(v).iter().filter(|(_, on, item)| on.as_ref() == Some(item)).count(), 10, "{what}");
            }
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

    /// A chart as the file has it knows its references by more than the model does: they all move.
    #[test]
    fn a_files_own_chart_stays_as_it_was_read_past_someones_rows() {
        let mut v = SheetsView::blank(office_core::model::Kind::Sheets);
        for r in 0..6 {
            v.set_input(0, CellRef::new(r, 0), &format!("{}", r + 1));
        }
        v.add_chart(0, Range::parse("A2:A5").unwrap(), office_core::model::ChartKind::Column).unwrap();
        let bytes = v.save().unwrap();
        for first in [0, 1] {
            let mut room = Room::new(&bytes, 2);
            assert!(room.views[0].sheets()[0].charts[0].look().is_some());
            room.views[0].shift_rows(0, 0, 1);
            room.views[1].move_chart(0, 0, 300.0, 200.0, 400.0, 250.0);
            room.send(first);
            room.send(1 - first);
            room.sync();
            room.agree();
            for v in &room.views {
                let chart = &v.sheets()[0].charts[0];
                assert!(chart.series[0].values.contains("$A$3:$A$6"), "{:?}", chart.series[0].values);
                assert!(chart.look().is_some() && v.collab_lost() == json!([]), "copy {first} first");
            }
            assert!(room.views[1].undo());
            room.sync();
            room.agree();
            assert!(room.views.iter().all(|v| v.sheets()[0].charts[0].look().is_some()));
        }
    }

    /// So does what's saved of it when an agent's rows go away again under a chart someone changed.
    #[test]
    fn a_files_own_chart_is_saved_where_undoing_an_agent_leaves_its_cells() {
        let mut v = SheetsView::blank(office_core::model::Kind::Sheets);
        for r in 0..4 {
            v.set_input(0, CellRef::new(r, 0), &format!("{}", r + 1));
        }
        v.add_sheet();
        v.set_input(1, at("A1"), "1");
        let chart = v.add_chart(1, Range::parse("A1:A1").unwrap(), office_core::model::ChartKind::Column).unwrap();
        let far = crate::view::charts::ChartPatch { range: Some("Sheet1!A1:A4".into()), ..Default::default() };
        v.set_chart(1, chart, &far);
        let bytes = v.save().unwrap();
        let mut room = Room::new(&bytes, 2);
        room.views[1].collab_watch("c0");
        room.views[0].shift_rows(0, 0, 2);
        room.sync();
        room.views[1].set_chart(1, chart, &crate::view::charts::ChartPatch { title: Some("Mine".into()), ..Default::default() });
        room.sync();
        room.views[1].collab_undo("c0", 0, false);
        room.sync();
        for v in &mut room.views {
            let saved = SheetsView::open(&v.save().unwrap(), "b.xlsx").unwrap();
            let chart = &saved.sheets()[1].charts[chart];
            assert_eq!((chart.title.as_deref(), chart.series[0].values.as_str()), (Some("Mine"), "Sheet1!$A$1:$A$4"));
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
            let step = v.rewrite_names(|n, f| if n == name { to.to_string() } else { f.to_string() }).unwrap();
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
        for round in 0..rounds() {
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
        }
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

    /// What someone does to the sheet cells go to, or another, as they're cut: nothing is left about a sheet
    /// that isn't there, or lost for a rule elsewhere, and a paste that's lost can be put back.
    #[test]
    fn cuts_with_rules_and_changes_to_other_sheets() {
        let bytes = with_rules_and_links();
        // The sheet they go to gets another name.
        for first in [0, 1] {
            let mut room = Room::new(&bytes, 2);
            cut_paste(&mut room.views[0], "A1:A4", 1, "F1");
            room.views[1].rename_sheet(1, "Data");
            room.send(first);
            room.send(1 - first);
            room.sync();
            room.agree();
            let (v, said) = (&room.views[0], about(&room.views[0]));
            let name = &v.sheets()[1].name;
            assert!(said.0.contains(&format!("All {name}!$F$1:$F$4")), "{first} first: {name} {said:?}");
            assert_eq!(name == "Data", room.views[1].collab_lost() == json!([]), "{first} first");
        }
        // Someone brings back a row of the other sheet. With rules about, that's a change to the whole workbook.
        let mut v = SheetsView::open(&bytes, "x").unwrap();
        for sheet in v.sheets_mut() {
            let mut root = sheet.origin.get().unwrap().clone();
            ["conditionalFormatting", "dataValidations", "extLst"].iter().for_each(|k| _ = root.remove_children(ns::X, k));
            sheet.origin = Origin::new(root);
        }
        let mut room = Room::new(&v.save().unwrap(), 2);
        set_on(&mut room, 1, 1, "C5", "kept");
        room.views[1].shift_rows(1, 4, -1);
        room.sync();
        cut_paste(&mut room.views[0], "C1:C2", 0, "H1");
        room.send(0);
        assert!(room.views[1].undo());
        room.sync();
        room.agree();
        assert_eq!((room.views[0].cell_info(1, at("C5")).input, room.views[1].collab_lost()), ("kept".into(), json!([])));
        assert_eq!(about(&room.views[1]).1[0], ["A2", "H1"]);
        // Someone brings back a row where they go: what follows is on the cells, or they hear of it.
        for with_chart in [false, true] {
            for first in [0, 1] {
                let mut v = SheetsView::open(&named_items(1).views[0].save().unwrap(), "x").unwrap();
                for r in 0..6 {
                    v.set_input(1, CellRef::new(r, 2), &format!("{r}"));
                }
                if with_chart {
                    v.add_chart(0, Range::parse("A1:A4").unwrap(), office_core::model::ChartKind::Column);
                }
                let mut room = Room::new(&v.save().unwrap(), 2);
                room.views[1].shift_rows(1, 1, -1);
                room.sync();
                cut_paste(&mut room.views[0], "A1:A4", 1, "F5");
                assert!(room.views[1].undo());
                room.send(first);
                room.send(1 - first);
                room.sync();
                room.agree();
                let v = &room.views[0];
                let on = about(v).0[0].rsplit_once('$').unwrap().1.parse::<u32>().unwrap();
                let what = format!("chart {with_chart}, {first} first: {:?}", about(v).0);
                assert_eq!(v.cell_info(1, CellRef::new(on - 1, 5)).input, "item1", "{what}");
                let back = v.cell_info(1, at("C2")).input == "1";
                assert_eq!(back, room.views[1].collab_lost() == json!([]), "{what}");
            }
        }
        // Someone types where they go first.
        let mut room = Room::new(&bytes, 2);
        cut_paste(&mut room.views[0], "A1:A4", 0, "F1");
        room.views[1].set_input(0, at("F1"), "theirs");
        room.send(1);
        room.sync();
        assert_eq!(room.views[0].collab_lost()[0]["restore"], json!(true));
        // Excel's own names for a sheet stay on it.
        let mut v = SheetsView::open(&bytes, "x").unwrap();
        crate::excel_mut(&mut v.doc).names[0].name = "_xlnm.Print_Area".into();
        cut_paste(&mut v, "A1:A4", 1, "F1");
        assert_eq!(about(&v).0[0], "_xlnm.Print_Area Sheet1!$A$1:$A$4");
    }

    /// Undoing an agent's changes to the sheet a person pasted cells in leaves names and rules on them.
    #[test]
    fn what_follows_to_a_sheet_an_agent_changed_stays_on_the_cells() {
        type Change = (&'static str, fn(&mut SheetsView));
        let changes: [Change; 2] = [("name", |v| v.rename_sheet(1, "Data")), ("row", |v| v.shift_rows(1, 0, 1))];
        let mut named = named_items(1);
        for (how, change) in changes {
            // With rules on them too, and with only names.
            for bytes in [with_rules_and_links(), named.views[0].save().unwrap()] {
                let mut room = Room::new(&bytes, 2);
                room.views[0].collab_watch("c1");
                change(&mut room.views[1]);
                room.sync();
                let first = room.views[0].cell_info(0, at("A1")).input;
                cut_paste(&mut room.views[0], "A1:A4", 1, "F4");
                room.sync();
                undo_agent(&mut room);
                let (v, said) = (&room.views[0], about(&room.views[0]));
                let (_, on) = said.0[0].split_once(' ').unwrap();
                let (sheet, cells) = on.split_once('!').unwrap();
                assert_eq!(sheet, v.sheets()[1].name, "{how}: {said:?}");
                let cell = at(&cells.split(':').next().unwrap().replace('$', ""));
                assert_eq!(v.cell_info(1, cell).input, first, "{how}: {said:?}");
                let rule = |s: &String| s.ends_with(&format!(" {sheet}!$F${}=1", cell.row + 3));
                assert!(said.1[1].is_empty() || said.1[1].iter().any(rule), "{how}: {said:?}");
            }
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

    #[test]
    fn a_paste_takes_its_chart_along_past_a_deleted_chart_and_to_a_renamed_sheet() {
        let mut v = SheetsView::blank(office_core::model::Kind::Sheets);
        for (r, c) in (0..4).flat_map(|r| [(r, 0), (r, 1)]) {
            v.set_input(0, CellRef::new(r, c), &format!("{}", r + 1));
        }
        for data in ["A1:A4", "B1:B4"] {
            v.add_chart(0, Range::parse(data).unwrap(), office_core::model::ChartKind::Column).unwrap();
        }
        v.add_sheet();
        let bytes = v.save().unwrap();
        let paste = |v: &mut SheetsView, sheet: usize| {
            let source = Range::parse("B1:B4").unwrap();
            let (text, clipboard) = v.copy(0, source, Some("cut"));
            v.cut(0, source, "cut".into());
            v.paste(sheet, Range::parse("F1").unwrap(), &text, clipboard);
        };
        let plots = |v: &SheetsView| v.sheets()[0].charts.last().unwrap().series[0].values.clone();

        // The first chart goes before the paste arrives, or before it's undone.
        for before in [true, false] {
            let mut room = Room::new(&bytes, 2);
            paste(&mut room.views[0], 0);
            if !before {
                room.sync();
            }
            room.views[1].delete_chart(0, 0);
            room.send(1);
            room.sync();
            room.agree();
            assert!(room.views.iter().all(|v| plots(v) == "Sheet1!$F$1:$F$4"), "{before}");
            assert!(room.views[0].undo() && room.views[0].undo());
            room.sync();
            room.agree();
            assert!(room.views.iter().all(|v| plots(v) == "Sheet1!$B$1:$B$4"), "{before}");
        }

        // The chart names the sheet as it's called in the end.
        for first in [0, 1] {
            let mut room = Room::new(&bytes, 2);
            paste(&mut room.views[0], 1);
            room.views[1].rename_sheet(1, "Data");
            room.send(first);
            room.send(1 - first);
            room.sync();
            room.agree();
            for v in &room.views {
                assert_eq!(plots(v), format!("{}!$F$1:$F$4", v.sheets()[1].name), "{first} first");
            }
        }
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

    /// Two empty cells merge in the row they were in, though no merged cells and no content show it
    /// moved.
    #[test]
    fn empty_cells_merge_on_the_row_they_were_on() {
        for (rows, first) in [(true, 0), (true, 1), (false, 0), (false, 1)] {
            let mut room = items();
            if rows {
                room.views[0].shift_rows(0, 2, 1);
            } else {
                room.views[0].shift_cols(0, 2, 1);
            }
            room.views[1].toggle_merge(0, Range::parse("D4:E4").unwrap());
            room.send(first);
            room.send(1 - first);
            room.sync();
            room.agree();
            let to = Range::parse(if rows { "D5:E5" } else { "E4:F4" }).unwrap();
            assert_eq!(room.views[0].sheets()[0].merges, [to]);
            assert_eq!(room.views[1].collab_lost(), json!([]));
            assert!(room.views[1].undo());
            room.sync();
            room.agree();
            assert!(room.views[0].sheets()[0].merges.is_empty());
            // Doing it again after more rows went in puts it there too.
            room.views[0].shift_rows(0, 0, 1);
            room.sync();
            assert!(room.views[1].redo());
            room.sync();
            room.agree();
            assert_eq!(room.views[0].sheets()[0].merges, [Range::parse(if rows { "D6:E6" } else { "E5:F5" }).unwrap()]);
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

    /// A change that says more steps go with its rows than come leaves nothing behind for the next.
    #[test]
    fn steps_that_never_come_dont_reach_the_next_change() {
        let mut room = named_items(3);
        room.views[0].shift_rows(0, 1, 1);
        room.views[1].set_input(0, at("B5"), "note5");
        room.views[2].set_input(0, at("B7"), "note7");
        room.send(1);
        room.send(0);
        room.send(2);
        let steps = room.queue[1]["steps"]["steps"].as_array_mut().unwrap();
        assert_eq!((steps.len(), &steps[0]["shift"]["with"]), (2, &json!(1)));
        steps.truncate(1);
        room.sync();
        let v = &room.views[0];
        assert_eq!((says(v, "B6"), says(v, "B8")), ("note5".into(), "note7".into()));
        assert_eq!(room.normalized(1), room.normalized(0));
        assert_eq!(room.normalized(2), room.normalized(0));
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
                if old {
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

    #[test]
    fn undoing_rows_never_leaves_a_reference_elsewhere_behind() {
        let far = |room: &Room| crate::formula(&room.views[0].doc, 1, at("A1")).unwrap();
        // Alice puts a row in above A5, Bob refers to what's A6 now, and Alice undoes it: Sheet1 itself
        // is just as she left it.
        for deleted in [false, true] {
            let mut room = items();
            room.views[0].add_sheet();
            room.sync();
            room.views[1].shift_rows(0, 1, if deleted { -1 } else { 1 });
            room.sync();
            room.views[0].set_input(1, at("A1"), if deleted { "=Sheet1!A4" } else { "=Sheet1!A6" });
            room.sync();
            let undone = room.views[1].undo();
            room.sync();
            room.agree();
            assert_eq!(says(&room.views[0], far(&room).strip_prefix("Sheet1!").unwrap()), "item5", "deleted {deleted}");
            assert!(!undone && room.views[1].undo_stays() == Stays::All);
            // One to a row above them doesn't move, so it's not in the way.
            let mut room = items();
            room.views[0].add_sheet();
            room.sync();
            room.views[1].shift_rows(0, 1, if deleted { -1 } else { 1 });
            room.sync();
            room.views[0].set_input(1, at("A1"), "=Sheet1!A1");
            room.sync();
            assert!(room.views[1].undo());
            room.sync();
            room.agree();
            assert_eq!((says(&room.views[0], "A5"), far(&room)), ("item5".into(), "Sheet1!A1".into()));
        }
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

    #[test]
    fn undoing_rows_never_leaves_a_table_or_chart_behind() {
        let r = |s: &str| Range::parse(s).unwrap();
        let mut room = items();
        room.views[0].add_sheet();
        room.sync();
        for step in 0..2 {
            room.views[1].shift_rows(0, 1, 1);
            room.sync();
            if step == 0 {
                room.views[0].create_table(0, r("D4:E7")).unwrap();
            } else {
                room.views[0].add_chart(0, r("A4:A6"), office_core::model::ChartKind::Column).unwrap();
            }
            room.sync();
            let table = |v: &SheetsView| v.table_at(0, at("D5")).map(|t| serde_json::to_value(t).unwrap());
            let (before, was) = (room.agree(), table(&room.views[0]));
            let undone = room.views[1].undo();
            room.sync();
            room.agree();
            if step == 0 {
                assert!(!undone && room.agree() == before && table(&room.views[0]) == was, "the table didn't move");
            }
        }
    }

    #[test]
    fn redoing_rows_never_leaves_a_reference_elsewhere_behind() {
        let mut room = items();
        room.views[0].add_sheet();
        room.sync();
        room.views[1].shift_rows(0, 1, 1);
        assert!(room.views[1].undo());
        room.sync();
        room.views[0].set_input(1, at("A1"), "=Sheet1!A5");
        room.sync();
        room.views[1].redo();
        room.sync();
        room.agree();
        let far = crate::formula(&room.views[0].doc, 1, at("A1")).unwrap();
        assert_eq!(says(&room.views[0], far.strip_prefix("Sheet1!").unwrap()), "item5");
    }

    /// Two people type words and formulas, and insert and delete rows, columns and sheets: undoing
    /// all that one did leaves what the other typed in their own cells, each beside its own item, and
    /// every copy the same.
    #[test]
    fn random_undo_leaves_what_others_typed() {
        let first = std::env::var("FIRST").ok().and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
        for round in first..first + u64::from(rounds()) {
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
                        let of: Vec<(u32, String)> = v.sheets()[0]
                            .rows
                            .iter()
                            .filter_map(|r| match r.cells.first().map(|c| (c.col, &c.value)) {
                                Some((0, Value::Text(t))) if t.starts_with("item") => Some((r.index, t.to_string())),
                                _ => None,
                            })
                            .collect();
                        if let Some((row, item)) = of.get(next(of.len().max(1) as u32) as usize) {
                            // Often over one that's there, which the other's rows have moved.
                            let row_to = 20 + next(3);
                            v.set_input(1, CellRef::new(row_to, 7), &format!("=Sheet1!A{}", row + 1));
                            v.set_input(1, CellRef::new(row_to, 8), &format!("is {item}"));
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
        }
    }

    /// Whether to sync now: often, but not each time, and the same each run.
    fn next_bool(room: &mut Room, round: u64) -> bool {
        !(room.seq + round).is_multiple_of(3)
    }

    #[test]
    fn a_cell_on_its_way_lands_on_its_row_whichever_goes_first() {
        for host_first in [true, false] {
            let mut room = items();
            room.views[1].set_input(0, at("B4"), "note");
            room.views[1].set_input(0, at("A5"), "renamed");
            room.views[1].set_input(0, at("C4"), "=A4&B4");
            room.views[0].shift_rows(0, 1, 1);
            room.views[0].shift_cols(0, 1, 1);
            let order = if host_first { [0, 1] } else { [1, 0] };
            order.into_iter().for_each(|i| room.send(i));
            room.sync();
            room.agree();
            let v = &room.views[0];
            assert_eq!(["A5", "C5", "A6", "D5"].map(|c| says(v, c)).join("|"), "item4|note|renamed|=A5&C5", "host first {host_first}");
            assert!(room.views.iter().all(|v| v.collab_lost() == json!([])));
            // Values were worked out from where they are.
            assert_eq!(room.views[1].sheets()[0].value(at("D5")), &Value::Text("item4note".into()));
        }
    }

    #[test]
    fn rows_and_columns_go_in_and_out_around_what_someone_typed_first() {
        for (n, want) in [(1, "item1||item2|item3|theirs"), (-1, "item1|item3|theirs|item5|")] {
            let mut room = items();
            room.views[0].add_sheet();
            room.views[0].set_input(1, at("A1"), "=Sheet1!A5");
            room.sync();
            room.views[0].set_input(0, at("B4"), "=A5");
            room.views[0].set_input(0, at("A4"), "theirs");
            room.views[1].shift_rows(0, 1, n);
            room.views[1].shift_rows(0, 7, 1);
            room.send(0);
            room.send(1);
            room.sync();
            room.agree();
            let v = &room.views[0];
            assert_eq!(["A1", "A2", "A3", "A4", "A5"].map(|c| says(v, c)).join("|"), want, "{n}");
            let (cell, seen, far) = if n > 0 { ("B5", "=A6", "Sheet1!A6") } else { ("B3", "=A4", "Sheet1!A4") };
            assert_eq!(says(v, cell), seen);
            assert_eq!(crate::formula(&v.doc, 1, at("A1")).as_deref(), Some(far));
            assert!(room.views.iter().all(|v| v.collab_lost() == json!([])), "{n}");
        }
    }

    #[test]
    fn deleting_a_row_someone_just_typed_in_leaves_it() {
        let mut room = items();
        room.views[0].set_input(0, at("B2"), "theirs");
        room.views[1].shift_rows(0, 1, -1);
        room.send(0);
        room.send(1);
        room.sync();
        room.agree();
        assert_eq!((says(&room.views[0], "A2"), says(&room.views[0], "B2")), ("item2".into(), "theirs".into()));
        assert_eq!(room.views[1].collab_lost()[0]["what"], json!("sheet"));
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

    #[test]
    fn a_formula_isnt_left_without_what_someone_deleted() {
        for (rows, deletion_first) in [(true, true), (true, false), (false, true), (false, false)] {
            let mut room = items();
            room.views[0].set_input(0, at("E1"), "keep");
            room.sync();
            let (typed, stays) = if rows { ("=A3&A5", "A3") } else { ("=B1&E1", "B1") };
            room.views[0].set_input(0, at(stays), "stays");
            room.sync();
            room.views[1].set_input(0, at("C2"), typed);
            match rows {
                true => room.views[0].shift_rows(0, 4, -1),
                false => room.views[0].shift_cols(0, 4, -1),
            }
            let order = if deletion_first { [0, 1] } else { [1, 0] };
            order.into_iter().for_each(|i| room.send(i));
            room.sync();
            room.agree();
            let case = format!("rows {rows}, deletion first {deletion_first}");
            assert_eq!(says(&room.views[0], "C2"), if deletion_first { "" } else { typed }, "{case}");
            if !deletion_first {
                assert_eq!(
                    (room.views[0].collab_lost()[0]["what"].clone(), room.views[1].collab_lost()),
                    (json!("sheet"), json!([])),
                    "{case}"
                );
                continue;
            }
            // Its author gets the text, also once what was deleted is back: putting it back would break it.
            let lost = json!([{ "id": 1, "what": "cells", "sheet": "Sheet1", "at": "C2", "cells": 1, "restore": false, "text": typed }]);
            assert_eq!((room.views[0].collab_lost(), room.views[1].collab_lost()), (json!([]), lost.clone()), "{case}");
            assert!(room.views[0].undo());
            room.sync();
            room.agree();
            assert_eq!(room.views[1].collab_lost(), lost, "{case}");
            assert!(!room.views[1].collab_restore(1));
        }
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
            let step = v.rewrite_names(|n, f| if n == item { format!("Sheet1!{cell}") } else { f.to_string() });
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

    #[test]
    fn a_formula_broken_before_or_by_the_deletion_alone_takes_a_change() {
        let mut room = items();
        room.views[0].set_input(0, at("C1"), "=A5");
        room.sync();
        room.views[1].set_input(0, at("C2"), "=#REF!+A4");
        let cell = Range { start: at("C1"), end: at("C1") };
        room.views[1].format(0, cell, &FormatPatch { bold: Some(true), ..Default::default() });
        room.views[0].shift_rows(0, 4, -1);
        room.send(0);
        room.sync();
        room.agree();
        let v = &room.views[0];
        assert_eq!((says(v, "C1"), says(v, "C2")), ("=#REF!".into(), "=#REF!+A4".into()));
        assert!(v.sheets()[0].cell(at("C1")).is_some_and(|c| c.style.is_some()));
        assert_eq!(room.views[1].collab_lost(), json!([]));
    }

    #[test]
    fn a_lost_formula_isnt_put_back_without_what_it_refers_to() {
        let mut room = items();
        room.views[0].set_input(0, at("C2"), "theirs");
        room.views[1].set_input(0, at("C2"), "=A5");
        room.send(0);
        room.send(1);
        room.sync();
        assert_eq!(room.views[1].collab_lost()[0]["restore"], json!(true));
        room.views[0].shift_rows(0, 4, -1);
        room.sync();
        let lost = room.views[1].collab_lost();
        assert_eq!((&lost[0]["restore"], &lost[0]["text"]), (&json!(false), &json!("=A5")));
        assert!(!room.views[1].collab_restore(1));

        // One that was typed over before it came back doesn't count.
        let mut room = items();
        room.views[1].set_input(0, at("C2"), "=A5");
        room.send(1);
        room.views[1].set_input(0, at("C2"), "=A3");
        room.views[0].shift_rows(0, 4, -1);
        room.send(0);
        room.reorder();
        room.sync();
        let lost = room.views[1].collab_lost();
        assert_eq!((&lost[0]["restore"], &lost[0]["text"]), (&json!(true), &json!(null)), "{lost}");
        assert!(room.views[1].collab_restore(1));
        room.sync();
        room.agree();
        assert_eq!(says(&room.views[0], "C2"), "=A3");
    }

    #[test]
    fn a_lost_value_goes_back_on_its_row_after_that_moved() {
        let mut room = items();
        room.views[1].set_input(0, at("B4"), "=A4");
        room.views[0].set_input(0, at("B4"), "theirs");
        room.send(0);
        room.send(1);
        room.sync();
        room.views[0].shift_rows(0, 0, 2);
        room.sync();
        let lost = room.views[1].collab_lost();
        assert_eq!((&lost[0]["at"], &lost[0]["restore"]), (&json!("B6"), &json!(true)));
        assert!(room.views[1].collab_restore(lost[0]["id"].as_u64().unwrap()));
        room.sync();
        room.agree();
        assert_eq!((says(&room.views[0], "B4"), says(&room.views[0], "B6")), ("".into(), "=A6".into()));
    }

    #[test]
    fn the_cell_being_typed_in_and_the_selection_follow_others_rows() {
        let mut room = items();
        let v = &mut room.views[1];
        v.select(0, (3, 1), (3, 1));
        v.typing_started(0, at("B4"));
        assert_eq!(v.typing_moved(["=A4"]), None);
        room.views[0].shift_rows(0, 1, 1);
        room.views[0].shift_cols(0, 0, 1);
        room.sync();
        let v = &mut room.views[1];
        assert_eq!(v.sel.focus, (4, 2));
        assert_eq!(v.typing_moved(["=A4"]), Some((Some((0, at("C5"))), ["=B5".into()])));
        assert_eq!(v.typing_moved(["=B5"]), None);
        // A change that moves nothing asks for nothing.
        room.views[0].set_input(0, at("A1"), "x");
        room.sync();
        assert_eq!(room.views[1].typing_moved(["=B5"]), None);
        // Past this copy's own rows that are still on their way.
        room.views[1].shift_rows(0, 9, 1);
        room.views[0].shift_rows(0, 0, 1);
        room.send(0);
        room.sync();
        assert_eq!(room.views[1].typing_moved(["typed"]), Some((Some((0, at("C6"))), ["typed".into()])));
        room.views[0].shift_rows(0, 5, -1);
        room.sync();
        assert_eq!(room.views[1].typing_moved(["typed"]), Some((None, ["typed".into()])));
        room.views[1].typing_ended();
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

    #[test]
    fn a_change_to_a_table_is_dropped_when_it_or_its_column_is_gone_or_someone_changed_it() {
        type Edit = fn(&mut SheetsView);
        let first: [(&str, Edit); 5] = [
            ("the table is gone", |v| v.shift_rows(0, 2, -6)),
            ("the column is gone", |v| v.shift_cols(0, 3, -1)),
            ("the header is gone", |v| v.shift_rows(0, 2, -1)),
            ("a row it hides went and came back", |v| {
                v.shift_rows(0, 4, -1);
                assert!(v.undo());
            }),
            ("filtered too", |v| {
                v.shift_rows(0, 0, 1);
                v.set_filter(0, at("C4"), &["v10".to_string()], None).unwrap();
            }),
        ];
        for (how, change) in first {
            let mut room = with_table(2);
            change(&mut room.views[0]);
            room.views[1].set_filter(0, at("D3"), &["no".to_string()], None).unwrap();
            let theirs = room.normalized(0);
            room.send(0);
            room.sync();
            assert_eq!(room.agree(), theirs, "{how}");
            assert_eq!(room.views[1].collab_lost().as_array().unwrap().len(), 1, "{how}");
            let table = |v: &SheetsView| v.doc.package.as_ref().unwrap().part("xl/tables/table1.xml").unwrap().to_vec();
            assert_eq!(table(&room.views[0]), table(&room.views[1]), "{how}");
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

    /// Three copies, each getting the changes in its own time, type values and formulas, format,
    /// insert and delete rows, columns and sheets, undo and redo: they always end up the same.
    /// Each item keeps what was typed beside it.
    #[test]
    fn random_edits_on_slow_connections_converge() {
        let first = std::env::var("FIRST").ok().and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
        for round in first..first + u64::from(rounds()) {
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
            for step in 0..50 {
                let i = next(3) as usize;
                if next(2) == 0 {
                    if got[i] < log.len() {
                        room.views[i].collab_receive(&log[got[i]]);
                        got[i] += 1;
                    }
                } else {
                    let v = &mut room.views[i];
                    let sheet = next(v.sheets().len() as u32) as usize;
                    let cell = CellRef::new(next(8), 1 + next(4));
                    match next(22) {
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
                            let s = &v.sheets()[0];
                            let rows = s.rows.iter().filter_map(|r| match r.cells.first().map(|c| (c.col, &c.value)) {
                                Some((0, Value::Text(t))) => Some((r.index, t.strip_prefix("item")?.parse().ok()?)),
                                _ => None,
                            });
                            let items: Vec<(u32, u32)> = rows.collect();
                            if let Some((row, n)) = items.get(next(items.len().max(1) as u32) as usize) {
                                let kind = KINDS[next(KINDS.len() as u32) as usize];
                                // Each on its own sheet still.
                                if !kind.starts_with("far") || v.sheets().len() > 1 {
                                    put_on_item(v, kind, *row, *n);
                                }
                            }
                        }
                        _ => v.set_input(sheet, cell, &format!("w{i}-{step}")),
                    }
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
            for v in &room.views {
                assert_eq!(misplaced(v), Vec::<String>::new(), "round {round}");
                assert_eq!(crate::names(&v.doc), crate::names(&room.views[0].doc), "round {round}");
            }
        }
    }

    #[test]
    fn a_row_a_column_left_empty_is_gone_on_every_copy() {
        let mut room = items();
        room.views[0].set_input(0, at("C9"), "only");
        room.sync();
        // Copy 1 has a value on its way to that row when the column goes, and then loses it.
        room.views[1].set_input(0, at("D9"), "mine");
        room.views[0].shift_cols(0, 2, -1);
        room.send(0);
        room.deliver();
        assert!(room.views[1].undo());
        room.sync();
        room.agree();
        assert!(room.views[0].sheets()[0].rows.iter().all(|r| !r.cells.is_empty()));
    }

    #[test]
    fn a_deleted_row_coming_back_moves_what_someone_typed_below_it() {
        let mut room = items();
        room.views[0].shift_rows(0, 1, -1);
        room.sync();
        room.views[1].set_input(0, at("B3"), "note4");
        assert!(room.views[0].undo());
        room.send(0);
        room.send(1);
        room.sync();
        room.agree();
        assert_eq!((says(&room.views[0], "A4"), says(&room.views[0], "B4")), ("item4".into(), "note4".into()));
        // And undoes there.
        assert!(room.views[1].undo());
        room.sync();
        room.agree();
        assert_eq!(says(&room.views[0], "B4"), "");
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

    /// Someone types past a row or column that's deleted and put back, before either reached them.
    #[test]
    fn what_someone_typed_past_deleted_rows_doesnt_keep_them_deleted() {
        for rows in [true, false] {
            for sent in [false, true] {
                for typed in ["A1", "B4", "H1", "A9"] {
                    // In the row itself it can't go.
                    if rows && typed == "B4" {
                        continue;
                    }
                    let what = format!("{typed}, rows {rows}, sent {sent}");
                    let mut room = items();
                    let v = &mut room.views[1];
                    if rows {
                        v.shift_rows(0, 3, -1);
                    } else {
                        v.shift_cols(0, 3, -1);
                    }
                    v.collab_stage();
                    if sent {
                        room.send(1);
                    }
                    assert!(room.views[1].undo());
                    room.views[0].set_input(0, at(typed), "typed");
                    room.send(0);
                    if sent {
                        room.reorder();
                    }
                    room.sync();
                    room.agree();
                    assert_eq!(room.views[1].collab_lost(), json!([]), "{what}");
                    for v in &room.views {
                        assert_eq!((says(v, typed), says(v, "A4")), ("typed".into(), "item4".into()), "{what}");
                    }
                }
            }
        }
    }

    /// What someone typed goes past one's own deletion before the next one is checked against it.
    #[test]
    fn a_second_deletion_doesnt_take_what_someone_typed_along() {
        let mut room = items();
        room.views[1].shift_cols(0, 3, -1);
        room.views[1].collab_stage();
        // Column H, now G.
        room.views[1].shift_cols(0, 6, -1);
        room.views[0].set_input(0, at("H1"), "typed");
        room.send(0);
        room.sync();
        room.agree();
        assert_eq!(says(&room.views[0], "G1"), "typed");
        assert_eq!(room.views[1].collab_lost().as_array().unwrap().len(), 1);
    }

    /// Someone's change that moves rows twice moves what's undone meanwhile once for each, in their order.
    #[test]
    fn what_was_undone_goes_past_two_moves_in_one_change() {
        for moves in [[(7, 1), (4, 2)], [(4, 2), (7, 1)], [(3, -1), (3, -1)], [(6, -1), (1, 3)]] {
            for first in [0, 1] {
                let mut room = named_items(2);
                put_on_item(&mut room.views[0], "far formula", 7, 8);
                room.sync();
                moves.iter().for_each(|(at, n)| room.views[1].shift_rows(0, *at, *n));
                assert!(room.views[0].undo());
                room.send(first);
                room.send(1 - first);
                room.sync();
                assert!(room.views[0].redo());
                room.sync();
                room.agree();
                assert_eq!(misplaced(&room.views[0]), Vec::<String>::new(), "{moves:?}, copy {first} first");
            }
        }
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

    /// Two agents' sheets and what a third says about the first, on three copies.
    fn three_sheets() -> Room {
        let mut v = SheetsView::blank(office_core::model::Kind::Sheets);
        v.add_sheet();
        v.add_sheet();
        for r in 0..5 {
            v.set_input(0, CellRef::new(r, 0), &format!("item{}", r + 1));
            v.set_input(2, CellRef::new(r, 0), &format!("other{}", r + 1));
        }
        v.set_input(1, at("A1"), "=Sheet1!A5");
        Room::new(&v.save().unwrap(), 3)
    }

    /// Undoing an agent's changes brings a formula back whose row someone deletes at that moment.
    #[test]
    fn a_formula_an_undo_brings_back_doesnt_lose_its_row_unseen() {
        let mut room = three_sheets();
        room.views[1].collab_watch("c0");
        room.views[0].shift_rows(2, 1, 2);
        room.sync();
        set_on(&mut room, 0, 1, "A1", "agent");
        assert_eq!(room.views[1].collab_undo("c0", 0, false).kept, 0);
        room.views[2].shift_rows(0, 4, -1);
        room.send(1);
        room.send(2);
        room.sync();
        room.agree();
        // The person's deletion counts for more than the undo.
        assert_eq!(inputs(&room.views[0], 1), "A1=agent");
        assert_eq!(room.views[1].collab_lost().as_array().unwrap().len(), 1);
    }

    fn set_on(room: &mut Room, i: usize, sheet: usize, cell: &str, text: &str) {
        room.views[i].set_input(sheet, at(cell), text);
        room.sync();
    }

    /// What a dropped change had done so far says nothing about the next one undone here.
    #[test]
    fn a_dropped_change_doesnt_move_whats_undone_next() {
        let mut room = three_sheets();
        room.views[0].set_input(1, at("A1"), "=Sheet1!A2");
        room.views[0].add_sheet();
        set_on(&mut room, 0, 3, "A1", "=Sheet1!A2");
        room.views[0].shift_rows(0, 1, -1);
        room.sync();
        assert!(room.views[0].undo());
        room.views[1].shift_rows(2, 1, 1);
        room.views[1].set_input(3, at("A1"), "typed");
        room.send(1);
        room.send(0);
        room.sync();
        room.agree();
        let v = &mut room.views[1];
        let rule = crate::rules::RuleSpec {
            range: "B2:B9".into(),
            kind: "expression".into(),
            value1: "=Sheet3!$A$5=1".into(),
            fill: Some("FF0000".into()),
            ..Default::default()
        };
        v.set_conditional(1, None, &rule).unwrap();
        let text = |v: &SheetsView| v.sheets()[1].origin.get().map(Element::to_xml_string).unwrap_or_default();
        let was = text(v);
        v.set_column_width(1, 3, Some(200.0));
        assert!(v.undo());
        assert_eq!(text(v), was);
    }

    /// Undoing the undo of an agent's rows on two sheets stays when someone wrote about the second since.
    #[test]
    fn an_agents_rows_dont_come_back_under_a_reference_on_either_sheet() {
        for about in ["=Sheet1!A4", "=Sheet3!A4"] {
            let mut room = three_sheets();
            set_on(&mut room, 0, 1, "A1", "");
            room.views[1].collab_watch("c0");
            for sheet in [0, 2] {
                room.views[0].shift_rows(sheet, 1, 2);
                room.sync();
            }
            assert_eq!(room.views[1].collab_undo("c0", 0, false).kept, 0);
            room.sync();
            set_on(&mut room, 2, 1, "C3", about);
            assert!(!room.views[1].undo(), "{about}");
            assert_eq!(room.views[1].undo_stays(), Stays::All, "{about}");
        }
    }

    /// Someone's filter takes one of two deletions on their way: undo goes on to the other, which never saw it.
    #[test]
    fn what_was_done_before_a_lost_deletion_is_undone_where_it_was() {
        for filtered in [false, true] {
            let mut room = named_items(2);
            hide_every_other(&mut room.views[0]);
            room.sync();
            let v = &mut room.views[1];
            v.shift_cols(0, 0, -1);
            v.collab_stage();
            if filtered {
                v.delete_visible_rows(0, 2..=5);
            } else {
                v.shift_rows(0, 3, -1);
            }
            v.collab_stage();
            room.views[0].set_filter(0, at("B1"), &["yes".to_string()], None).unwrap();
            room.send(0);
            room.deliver();
            assert!(room.views[1].undo());
            room.sync();
            room.agree();
            for v in &room.views {
                assert_eq!(misplaced(v), Vec::<String>::new(), "filtered {filtered}");
                assert_eq!(column_a(v), "item1|item2|item3|item4|item5|item6|item7|item8", "filtered {filtered}");
            }
        }
    }

    /// Someone types in one of an agent's rows on two sheets just before the undo of both reaches them.
    #[test]
    fn a_lost_undo_of_an_agents_rows_on_two_sheets_leaves_the_history() {
        for typed in [0, 2] {
            let mut room = three_sheets();
            room.views[1].collab_watch("c0");
            for sheet in [0, 2] {
                room.views[0].shift_rows(sheet, 1, 2);
                room.sync();
            }
            assert_eq!(room.views[1].collab_undo("c0", 0, false).kept, 0);
            room.views[2].set_input(typed, at("A2"), "typed");
            room.send(2);
            room.send(1);
            room.sync();
            room.agree();
            assert_eq!(room.views[1].collab_lost().as_array().unwrap().len(), 1);
        }
    }

    /// A sheet where an agent undid or redid its own rows stays as it is, and so do the names for them.
    #[test]
    fn names_stay_with_an_agents_rows_that_do() {
        for (n, redo, from) in [(-2, false, 0), (-2, false, 2), (2, true, 0), (2, true, 3)] {
            let mut room = named_items(2);
            room.views[1].collab_watch("c0");
            room.views[0].shift_rows(0, 1, n);
            room.sync();
            assert!(room.views[0].undo());
            room.sync();
            if redo {
                assert!(room.views[0].redo());
                room.sync();
            }
            set(&mut room, 1, "C2", "typed");
            room.views[1].collab_undo("c0", from, false);
            room.sync();
            room.agree();
            assert_eq!(misplaced(&room.views[0]), Vec::<String>::new(), "{n}, redone {redo}, from {from}");
            assert!(crate::names(&room.views[0].doc).iter().all(|n| broken_in(&n.formula) == 0), "{n}, redone {redo}, from {from}");
        }
        // Or deleted some through a filter.
        let mut room = named_items(2);
        hide_every_other(&mut room.views[0]);
        room.sync();
        let from = room.seq + 1;
        room.views[1].collab_watch("c0");
        room.views[0].delete_visible_rows(0, 0..=3);
        room.sync();
        set(&mut room, 1, "C2", "typed");
        assert_eq!(room.views[1].collab_undo("c0", from, false).kept, 1);
        room.sync();
        room.agree();
        assert_eq!(misplaced(&room.views[0]), Vec::<String>::new());
    }

    /// Someone's row goes in just before a sheet's new name, or its old one back, and what's written with it:
    /// that's on its rows, and so is what the history has.
    #[test]
    fn what_a_sheets_new_name_goes_with_moves_with_someones_rows() {
        let mut room = items();
        room.views[0].add_sheet();
        room.sync();
        let v = &mut room.views[0];
        v.rename_sheet(0, "Budget");
        v.collab_stage();
        v.set_input(1, at("A1"), "=Budget!A5");
        v.collab_stage();
        v.set_input(1, at("A2"), "=Budget!A4");
        v.collab_stage();
        assert!(v.undo());
        room.views[1].shift_rows(0, 2, 1);
        room.send(1);
        room.send(0);
        room.sync();
        room.agree();
        assert_eq!(room.views[0].collab_lost(), json!([]));
        assert_eq!((room.views[0].sheets()[0].name.as_str(), inputs(&room.views[0], 1)), ("Budget", "A1==Budget!A6".into()));
        assert!(room.views[0].redo());
        assert_eq!(inputs(&room.views[0], 1), "A1==Budget!A6 A2==Budget!A5");
        assert!(room.views[0].undo() && room.views[0].undo() && room.views[0].undo());
        room.sync();
        room.agree();
        assert_eq!((room.views[0].sheets()[0].name.as_str(), inputs(&room.views[0], 1)), ("Sheet1", String::new()));
        assert!(room.views[0].redo() && room.views[0].redo());
        assert_eq!(inputs(&room.views[0], 1), "A1==Budget!A6");
        // With rows that were deleted since.
        let mut room = named_items(2);
        (5..9).for_each(|item| put_on_item(&mut room.views[0], "far formula", item - 1, item));
        room.sync();
        room.views[0].rename_sheet(0, "Budget");
        room.views[0].shift_rows(0, 4, -4);
        room.sync();
        room.views[1].shift_rows(0, 4, 1);
        assert!(room.views[0].undo() && room.views[0].undo());
        room.send(1);
        room.send(0);
        room.sync();
        room.agree();
        for v in &room.views {
            assert_eq!((v.sheets()[0].name.as_str(), v.collab_lost()), ("Sheet1", json!([])));
            // The eight names and four formulas.
            assert_eq!(on_items(v).iter().filter(|(_, on, item)| on.as_ref() == Some(item)).count(), 12);
        }
    }
}
