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

use std::sync::Arc;

use office_core::model::{CellRef, Chart, Document, Origin, Range, Sheet, SheetCell, SheetPicture, SheetRow};
use office_core::xml::{ns, Element};
use office_engine::collab::Lost;
use office_engine::collab::{self, fingerprint, send_content, take_content, Back, Replica, Shared, Stays};
use office_engine::trail::Trail;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::commands::{adjust_formula_on, apply_row_origin, put_cell, CellChange};
use super::{CStep, SheetSel, SheetsView, Shift};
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
            CStep::Sheet { sheet, before, after, shift } => {
                CStep::Sheet { sheet: *sheet, before: after.clone(), after: before.clone(), shift: shift.and_then(Shift::inverse) }
            }
            CStep::Book { before, after, shift } => {
                CStep::Book { before: after.clone(), after: before.clone(), shift: shift.and_then(Shift::inverse) }
            }
            CStep::Charts { sheet, before, after } => CStep::Charts { sheet: *sheet, before: after.clone(), after: before.clone() },
            CStep::Names { before, after } => CStep::Names { before: after.clone(), after: before.clone() },
            CStep::Part { name, before, after } => CStep::Part { name: name.clone(), before: after.clone(), after: before.clone() },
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
        | CStep::RemoveSheet { .. }
        | CStep::MoveSheet { .. }
        | CStep::HideSheet { .. }
        | CStep::RenameSheet { .. } => false,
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

/// Which rows or columns a sent step inserted or deleted, if it says (Writan after 1.2 does).
fn sent_shift(step: &Value) -> Option<Shift> {
    Shift::deserialize(&step["shift"]).ok()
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
    /// `[{ id, what, sheet, at, cells, restore }]`. `what` is `cells` or `sheet` (anything
    /// bigger), `sheet` the sheet's name, `at` the first cell and `cells` how many, and `restore`
    /// whether [`SheetsView::collab_restore`] can put them back.
    pub fn collab_lost(&self) -> Value {
        let Some(r) = &self.replica else { return json!([]) };
        let item = |l: &Lost<CStep>| {
            let since = r.applied_since(l);
            let sheet =
                |i: usize| since.as_deref().and_then(|s| self.map_sheet(i, s)).and_then(|i| self.sheets().get(i)).map(|s| s.name.clone());
            match l.steps.as_slice() {
                [CStep::Cells { sheet: i, cells }, ..] => {
                    let count: usize = l.steps.iter().map(|s| if let CStep::Cells { cells, .. } = s { cells.len() } else { 0 }).sum();
                    json!({ "id": l.id, "what": "cells", "sheet": sheet(*i), "at": cells.first().map(|c| c.0.to_string()), "cells": count, "restore": self.put_back(l).is_some() })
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
        // What each cell had here last, by sheet: a later step on a cell is the later word.
        let mut mine: Vec<(usize, CellValues)> = Vec::new();
        for step in &lost.steps {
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
                let cell = if lost.under.is_empty() { *cell } else { self.moved_cell(written, *cell, &since, lost.under.len())? };
                let list = &mut mine[at].1;
                list.retain(|(c, _)| *c != cell);
                list.push((cell, value.clone()));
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

    /// Where a cell written on an undo that was dropped is now: past taking the undo back, the
    /// first `under` of `since`, and what was applied after. `None` when it's gone, or what moved
    /// it isn't known.
    fn moved_cell(&self, mut sheet: usize, mut at: CellRef, since: &[&CStep], under: usize) -> Option<CellRef> {
        for (k, step) in since.iter().enumerate() {
            let shifts = match step {
                CStep::Sheet { sheet: i, before, after, .. } if k < under && *i == sheet => {
                    let key = self.undone_key(before, after);
                    self.undone.iter().find(|(k, _)| *k == key)?.1.clone()
                }
                CStep::Sheet { sheet: i, shift, .. } if *i == sheet => vec![(*shift)?],
                CStep::Book { shift: Some(s), .. } if k >= under => Vec::from_iter((s.sheet == sheet).then_some(*s)),
                CStep::Book { .. } => return None,
                _ => Vec::new(),
            };
            at = shifts.iter().try_fold(at, |at, s| s.cell_after(at))?;
            sheet = self.map_sheet(sheet, &[step])?;
        }
        Some(at)
    }

    /// Names an undo's change to a sheet, by what the sheet is with it and without.
    pub(super) fn undone_key(&self, with: &Sheet, without: &Sheet) -> String {
        fingerprint(&[with, without].map(|s| self.checked_sheet(s)))
    }

    pub fn recovery_start(&mut self) {
        if self.replica.is_some() {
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

    /// Undoes or redoes an entry's steps where the workbook is now, and returns them as applied:
    /// none when nothing of the entry is left to take back. `made` is the entry as it was made.
    /// What stays because someone else changed it since is noted (`undo_stays`).
    pub(crate) fn shared_replay(&mut self, mut steps: Vec<CStep>, made: &[CStep], whole: bool, mixed: bool) -> Vec<CStep> {
        let (mut done, mut stays) = (Vec::new(), true);
        if !mixed || self.refit(&mut steps, made, whole) {
            collab::Replayed { done, stays } = collab::replay(self, &steps, whole);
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

    /// Inserting or deleting rows or columns holds the whole sheet as it was. When others have
    /// changed the sheet since, this makes the step anew from the sheet as it is now. `false` when
    /// undoing it would take something of theirs along or leave it pointing at the wrong place.
    fn refit(&mut self, steps: &mut [CStep], made: &[CStep], whole: bool) -> bool {
        let Some(at) = steps.iter().position(|s| matches!(s, CStep::Sheet { .. } | CStep::Book { .. })) else { return true };
        let deleted = made.iter().find_map(|s| match s {
            CStep::Sheet { shift: Some(s), .. } | CStep::Book { shift: Some(s), .. } if s.n < 0 => Some(Shift { n: -s.n, ..*s }),
            _ => None,
        });
        let (sheet, live) = match &steps[at] {
            CStep::Sheet { sheet, .. } => (*sheet, self.sheets().get(*sheet).cloned()),
            CStep::Book { before, .. } => {
                // It holds every sheet, so none may have changed.
                let same =
                    before.len() == self.sheets().len() && before.iter().zip(self.sheets()).all(|(a, b)| super::agents::same_sheet(a, b));
                if !same {
                    return false;
                }
                (usize::MAX, None)
            }
            _ => return true,
        };
        let (CStep::Sheet { shift, .. } | CStep::Book { shift, .. }) = &steps[at] else { return true };
        let shift = shift.or(deleted).map(|s| if sheet == usize::MAX { s } else { Shift { sheet, ..s } });
        // Tables and the like made with a step that holds the sheet move nothing.
        let moves_nothing = made.iter().any(|s| matches!(s, CStep::Sheet { shift: None, .. })) && !whole;
        if !moves_nothing && self.left_behind(shift, sheet, steps) {
            return false;
        }
        let CStep::Sheet { before, after, shift: own, .. } = &steps[at] else { return true };
        let Some(live) = live else { return false };
        if super::agents::same_sheet(&live, before) {
            return true;
        }
        let anew = match (own, shift) {
            _ if whole => None,
            (Some(_), Some(s)) => self.shifted(s),
            // Deleted rows go back in with what was in them, and what someone changed since stays.
            (None, Some(s)) => super::agents::put_rows_back(before, &live, after, s),
            _ => None,
        };
        let own = *own;
        let Some(anew) = anew else { return false };
        steps[at] = CStep::Sheet { sheet, before: Box::new(live), after: Box::new(anew), shift: own };
        true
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

    /// A sheet as it would be with rows or columns inserted or deleted now: `None` when that would
    /// lose something in them, or anything that refers to them.
    fn shifted(&mut self, s: Shift) -> Option<Sheet> {
        let before = self.sheets().get(s.sheet)?.clone();
        let mut twice = |a: i64, b: i64| {
            self.shift_cells(s.sheet, s.rows, s.at, a);
            let once = self.sheets()[s.sheet].clone();
            self.shift_cells(s.sheet, s.rows, s.at, b);
            (once, std::mem::replace(&mut self.sheets_mut()[s.sheet], before.clone()))
        };
        if s.n == 0 || pushes_off(&before, s) {
            return None;
        }
        let (anew, back) = twice(s.n, -s.n);
        if s.n < 0 {
            // Put back in, they'd be empty: all the sheet has now has to be there again. Moving cells
            // changes how some are kept, so it's told against the sheet after moving them too.
            let (_, same) = twice(-s.n, s.n);
            if !super::agents::same_sheet(&back, &same) {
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

    fn sent_names(&self) -> SentNames {
        SentNames { names: crate::names(&self.doc).iter().map(sent_name).collect(), origin: self.doc.origin.clone() }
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

    fn take_cells(&mut self, step: &Value, since: &[&CStep]) -> Option<CStep> {
        let sheet = self.map_sheet(step["sheet"].as_u64()? as usize, since)?;
        let sent = step["cells"].as_array()?;
        // Every cell must still be what the step replaced before any of them changes.
        let mut olds = Vec::with_capacity(sent.len());
        {
            let s = self.sheets().get(sheet)?;
            for e in sent {
                let at: CellRef = serde_json::from_value(e[0].clone()).ok()?;
                if fingerprint(&s.cell(at).map(|c| self.checked_cell(c))) != e[1].as_str()? {
                    return None;
                }
                olds.push((at, s.cell(at).map(|c| self.sent_cell(c))));
            }
        }
        let mut cells = Vec::with_capacity(sent.len());
        for ((at, old), e) in olds.iter().zip(sent) {
            let before = self.sheets()[sheet].cell(*at).cloned();
            let new: Option<SentCell> = take_content(old, &e[2])?;
            let after = new.map(|mut c| {
                // If an older peer omitted `inline_str` while leaving the text unchanged, keep the
                // local inline-string flag instead of downgrading the cell to a shared string.
                if c.inline_str.is_none() {
                    if let Some(prev) = &before {
                        if prev.inline_str.0 && prev.value == c.value && c.formula.is_none() {
                            c.inline_str = Some(true);
                        }
                    }
                }
                self.real_cell(c)
            });
            put_cell(&mut self.sheets_mut()[sheet], *at, after.clone());
            cells.push((*at, before, after));
        }
        Some(CStep::Cells { sheet, cells })
    }

    fn take_sheet_meta(&mut self, step: &Value, since: &[&CStep]) -> Option<CStep> {
        let index = self.map_sheet(step["sheet"].as_u64()? as usize, since)?;
        let s = self.sheets().get(index)?;
        if self.sheet_meta_fingerprint(&s.origin, s.size) != step["before"].as_str()? {
            return None;
        }
        let before_origin = s.origin.clone();
        let before_size = s.size;
        let old = SentSheetMeta { size: before_size, origin: self.sent_origin(&before_origin) };
        let sent: SentSheetMeta = take_content(&old, &step["after"])?;
        let after_origin = self.real_origin(sent.origin);
        let after_size = sent.size;
        let s = self.sheets_mut().get_mut(index)?;
        s.origin = after_origin.clone();
        s.size = after_size;
        Some(CStep::SheetMeta { sheet: index, before_origin, after_origin, before_size, after_size })
    }

    fn take_row_origin(&mut self, step: &Value, since: &[&CStep]) -> Option<CStep> {
        let index = self.map_sheet(step["sheet"].as_u64()? as usize, since)?;
        let row = step["row"].as_u64()? as u32;
        let s = self.sheets().get(index)?;
        let before = s.rows.binary_search_by_key(&row, |r| r.index).ok().map(|i| s.rows[i].origin.clone());
        if self.row_origin_fingerprint(before.as_ref()) != step["before"].as_str()? {
            return None;
        }
        let old = before.as_ref().map(|o| SentRowOrigin { origin: self.sent_row(o) });
        let sent: Option<SentRowOrigin> = take_content(&old, &step["after"])?;
        let after = sent.map(|r| self.real_row(r.origin));
        apply_row_origin(&mut self.sheets_mut()[index], row, after.as_ref());
        Some(CStep::RowOrigin { sheet: index, row, before, after })
    }

    fn take_merges(&mut self, step: &Value, since: &[&CStep]) -> Option<CStep> {
        let index = self.map_sheet(step["sheet"].as_u64()? as usize, since)?;
        let s = self.sheets().get(index)?;
        if fingerprint(&s.merges) != step["before"].as_str()? {
            return None;
        }
        let before = s.merges.clone();
        let after: Vec<Range> = serde_json::from_value(step["after"].clone()).ok()?;
        self.sheets_mut()[index].merges = after.clone();
        Some(CStep::Merges { sheet: index, before, after })
    }

    fn take_insert_sheet(&mut self, step: &Value) -> Option<CStep> {
        let index = step["index"].as_u64()? as usize;
        if index > self.sheets().len() {
            return None;
        }
        let sent: SentSheet = take_content(&(), &step["sheet"])?;
        if self.sheets().iter().any(|s| s.name.eq_ignore_ascii_case(&sent.name)) {
            return None;
        }
        let sheet = self.real_sheet(sent);
        self.sheets_mut().insert(index, sheet.clone());
        Some(CStep::InsertSheet { index, sheet: Arc::new(sheet) })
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

    fn take_rename_sheet(&mut self, step: &Value, since: &[&CStep]) -> Option<CStep> {
        let index = self.map_sheet(step["sheet"].as_u64()? as usize, since)?;
        let before = step["before"].as_str()?.to_string();
        let after = step["after"].as_str()?.to_string();
        if self.sheets().get(index)?.name != before {
            return None;
        }
        // Reject a concurrent rename if another peer introduced references to `before` that
        // this rename's companion rewrite steps could not know about.
        if since.iter().any(|s| step_references_sheet(s, &before)) {
            return None;
        }
        let lower = after.to_lowercase();
        if self.sheets().iter().enumerate().any(|(i, s)| i != index && s.name.to_lowercase() == lower) {
            return None;
        }
        self.sheets_mut()[index].name = after.clone();
        let with = step["with"].as_i64().and_then(|n| i32::try_from(n).ok()).unwrap_or(0);
        Some(CStep::RenameSheet { sheet: index, before, after, with })
    }

    fn take_sheet(&mut self, step: &Value, since: &[&CStep]) -> Option<CStep> {
        let index = self.map_sheet(step["sheet"].as_u64()? as usize, since)?;
        let before = self.sheets().get(index)?.clone();
        if fingerprint(&self.checked_sheet(&before)) != step["before"].as_str()? {
            return None;
        }
        let sent: SentSheet = take_content(&self.sent_sheet(&before), &step["after"])?;
        let after = self.real_sheet(sent);
        self.sheets_mut()[index] = after.clone();
        let shift = sent_shift(step).map(|s| Shift { sheet: index, ..s });
        Some(CStep::Sheet { sheet: index, before: Box::new(before), after: Box::new(after), shift })
    }

    fn take_book(&mut self, step: &Value) -> Option<CStep> {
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
        Some(CStep::Book { before, after, shift })
    }

    fn take_charts(&mut self, step: &Value, since: &[&CStep]) -> Option<CStep> {
        let index = self.map_sheet(step["sheet"].as_u64()? as usize, since)?;
        let s = self.sheets().get(index)?;
        if fingerprint(&s.charts) != step["before"].as_str()? {
            return None;
        }
        let before = s.charts.clone();
        let after: Vec<Chart> = take_content(&before, &step["after"])?;
        self.sheets_mut()[index].charts = after.clone();
        Some(CStep::Charts { sheet: index, before, after })
    }

    fn take_names(&mut self, step: &Value) -> Option<CStep> {
        let before = self.sent_names();
        if fingerprint(&before) != step["before"].as_str()? {
            return None;
        }
        let sent: SentNames = take_content(&before, &step["after"])?;
        let old = (crate::names(&self.doc).to_vec(), self.doc.origin.clone());
        self.doc.origin = sent.origin;
        crate::excel_mut(&mut self.doc).names = sent.names.into_iter().map(real_name).collect();
        Some(CStep::Names { before: Box::new(old), after: Box::new((crate::names(&self.doc).to_vec(), self.doc.origin.clone())) })
    }

    fn take_part(&mut self, step: &Value) -> Option<CStep> {
        let name = step["name"].as_str()?.to_string();
        // A part the step adds isn't there yet, and one it removes ends up empty.
        let pkg = self.doc.package.as_ref()?;
        let before = if pkg.has(&name) { pkg.part(&name).ok()?.to_vec() } else { Vec::new() };
        if fingerprint(&collab::base64(&before)) != step["before"].as_str()? {
            return None;
        }
        let after = collab::unbase64(step["after"].as_str()?)?;
        super::rules::put_part(self.doc.package.as_mut()?, &name, &after);
        Some(CStep::Part { name, before, after })
    }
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

/// What someone else's change moved, for moving where this copy's history says its steps are.
#[derive(Clone)]
enum Moved {
    /// Rows or columns, on the sheet with this name.
    Cells(Shift, String),
    Inserted(usize),
    Removed(usize),
    Sheet(usize, usize),
    Renamed(String, String),
}

impl Moved {
    fn of(step: &CStep, names: &[String]) -> Vec<Moved> {
        match step {
            CStep::Sheet { shift: Some(s), before, .. } => vec![Moved::Cells(*s, before.name.clone())],
            CStep::Book { shift: Some(s), .. } => names.get(s.sheet).map(|n| Moved::Cells(*s, n.clone())).into_iter().collect(),
            CStep::InsertSheet { index, .. } => vec![Moved::Inserted(*index)],
            CStep::RemoveSheet { index, .. } => vec![Moved::Removed(*index)],
            CStep::MoveSheet { from, to } => vec![Moved::Sheet(*from, *to)],
            CStep::RenameSheet { before, after, .. } => vec![Moved::Renamed(before.clone(), after.clone())],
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
            _ => i,
        }
    }

    /// Moves a step in the history past it, and gives it as it is on the step's other side: before
    /// one that's `done`, after one that isn't. `None` when there's nothing of it there.
    fn past(mut self, step: &mut CStep, done: bool) -> Option<Moved> {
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
            CStep::RowOrigin { sheet, row, .. } => {
                if let Moved::Cells(s, _) = &self {
                    if s.rows && s.sheet == *sheet {
                        *row = s.cell_after(CellRef::new(*row, 0)).map_or(u32::MAX, |c| c.row);
                    }
                }
                *sheet = self.sheet(*sheet);
            }
            CStep::Sheet { sheet, shift, .. } => {
                if let (Moved::Cells(s, name), Some(own)) = (&self, *shift) {
                    if s.sheet == *sheet {
                        let both = if done { own.past(*s) } else { own.over(*s) };
                        // Deleted rows only go back where the sheet has just what was left of it.
                        *shift = both.map(|b| b.1).filter(|own| own.n > 0);
                        return both.map(|b| Moved::Cells(b.0, name.clone())).filter(|m| !matches!(m, Moved::Cells(s, _) if s.n == 0));
                    }
                }
                let to = self.sheet(*sheet);
                *sheet = to;
                if let Some(s) = shift {
                    s.sheet = to;
                }
            }
            CStep::SheetMeta { sheet, .. }
            | CStep::Merges { sheet, .. }
            | CStep::HideSheet { sheet, .. }
            | CStep::RenameSheet { sheet, .. }
            | CStep::Charts { sheet, .. } => *sheet = self.sheet(*sheet),
            // A sheet of this copy's own: it's there on one side of the step only.
            CStep::InsertSheet { index, .. } if done => return self.without(index),
            CStep::RemoveSheet { index, .. } if !done => return self.without(index),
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
            CStep::Book { .. } | CStep::Names { .. } | CStep::Part { .. } => {}
        }
        Some(self)
    }

    /// Past the sheet at `index`, which isn't there on the other side.
    fn without(mut self, index: &mut usize) -> Option<Moved> {
        let own = *index;
        *index = self.sheet(own);
        if matches!(self, Moved::Removed(i) if i == own) || matches!(&self, Moved::Cells(s, _) if s.sheet == own) {
            return None;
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
            Moved::Renamed(..) => {}
        }
    }
}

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
            CStep::Sheet { sheet, before, after, shift } => json!({
                "k": "sheet",
                "shift": shift,
                "sheet": sheet,
                "before": fingerprint(&self.checked_sheet(before)),
                "after": send_content(&self.sent_sheet(before), &self.sent_sheet(after)),
            }),
            CStep::Book { before, after, shift } => json!({
                "k": "book",
                "shift": shift,
                "before": fingerprint(&self.checked_sheets(before)),
                "after": send_content(&self.sent_sheets(before), &self.sent_sheets(after)),
            }),
            CStep::Charts { sheet, before, after } => json!({
                "k": "charts",
                "sheet": sheet,
                "before": fingerprint(before),
                "after": send_content(before, after),
            }),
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
        }
    }

    fn take_step(&mut self, step: &Value, since: Option<&[(bool, &CStep)]>) -> Option<CStep> {
        // Sheets moved by other copies; the sender's own moves are already where it made this.
        let since: Vec<&CStep> = since.unwrap_or(&[]).iter().filter(|(own, _)| !own).map(|(_, s)| *s).collect();
        let since = since.as_slice();
        let s = match step["k"].as_str()? {
            "cells" => self.take_cells(step, since),
            "sheetMeta" => self.take_sheet_meta(step, since),
            "rowOrigin" => self.take_row_origin(step, since),
            "merges" => self.take_merges(step, since),
            "insertSheet" => self.take_insert_sheet(step),
            "removeSheet" => self.take_remove_sheet(step, since),
            "moveSheet" => self.take_move_sheet(step, since),
            "hideSheet" => self.take_hide_sheet(step, since),
            "renameSheet" => self.take_rename_sheet(step, since),
            "sheet" => self.take_sheet(step, since),
            "book" => self.take_book(step),
            "charts" => self.take_charts(step, since),
            "names" => self.take_names(step),
            "part" => self.take_part(step),
            _ => None,
        };
        if let Some(step) = &s {
            // Reject a concurrent edit whose formulas/charts/names/rules reference a sheet name
            // that another peer already renamed since this edit's base.
            if since.iter().flat_map(|s| step_renames(s)).any(|(old, _)| step_references_sheet(step, old)) {
                self.apply(step, true);
                return None;
            }
            self.note_step_formulas(step);
            self.changed(None);
        }
        s
    }

    fn inverse(&self, step: &CStep) -> CStep {
        step.inverse()
    }

    fn take_back(&mut self, step: &CStep, whole: bool) -> Back<CStep> {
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

    fn history_past(&mut self, others: &[CStep], own: &[CStep]) {
        self.history.others_changed();
        let names: Vec<String> = self.sheets().iter().map(|s| s.name.clone()).collect();
        for (i, step) in others.iter().enumerate() {
            for by in Moved::of(step, &names) {
                // Past the rest of the change, and what's made here after it.
                let top = others[i + 1..].iter().chain(own).try_fold(by, |by, later| by.past(&mut later.clone(), false));
                if let Some(by) = top {
                    self.history.past(by, |step, by, done| by.past(step, done));
                }
            }
        }
    }

    fn shifts(&self, step: &CStep) -> bool {
        use CStep::{Book, InsertSheet, MoveSheet, RemoveSheet, Sheet};
        matches!(step, Sheet { .. } | Book { .. } | InsertSheet { .. } | RemoveSheet { .. } | MoveSheet { .. })
    }

    fn revert_step(&mut self, step: &CStep) {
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
        assert_eq!(room.views[0].sheets()[1].cell(CellRef::new(0, 0)), None);
        assert_eq!(room.views[1].collab_lost(), json!([]));
        let lost_a = room.views[0].collab_lost();
        assert_eq!(lost_a.as_array().unwrap().len(), 1);
        assert_eq!(lost_a[0]["what"], "cells");
        assert_eq!(lost_a[0]["sheet"], "Sheet2");
        assert_eq!(lost_a[0]["restore"], true);
        // Restoring the lost formula rewrites `Sheet1!` to `New!` so it evaluates to 10, not #REF!.
        assert!(room.views[0].collab_restore(lost_a[0]["id"].as_u64().unwrap()));
        room.sync();
        room.agree();
        assert_eq!(room.views[0].sheets()[1].value(CellRef::new(0, 0)), &Value::Number(10.0));
        assert_eq!(room.views[1].sheets()[1].value(CellRef::new(0, 0)), &Value::Number(10.0));
        assert_eq!(room.views[1].cell_info(1, CellRef::new(0, 0)).input, "=New!A1");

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
            if !back {
                // Cells on their way land where they were made (see `take_cells`).
                continue;
            }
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
        let around: [Edit; 6] = [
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
}
