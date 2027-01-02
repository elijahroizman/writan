//! Editing workbooks: typing into cells, formatting them, columns and rows, merged cells,
//! sheets, the clipboard, find and replace, and undo. Formulas are worked out again after each
//! change.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use office_core::formats::xlsx::frames;
use office_core::model::{quote_sheet, AnchorPoint, Body, CellRef, Origin, Range, Sheet, SheetCell, SheetRow, Spilled, Value};
use office_core::xml::{ns, Element, Node};
use office_engine::collab::{self, Stays};
use serde::{Deserialize, Serialize};

use super::charts::RefMove;
use super::collab::Moved;
use super::fills::picked;
use super::follow::{within, Place, PLACES};
use super::grow::filled;
use super::landing::Landing;
use super::{CStep, SheetSel, SheetsView};
use crate::formula::{MovedRange, RefPart, Reference};
use crate::{format_of, set_format, DateSystem, DefinedName};

/// A change to cells' formatting, from the inspector.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormatPatch {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    pub font: Option<String>,
    /// Points.
    pub size: Option<f64>,
    /// `RRGGBB`, one of the theme's (`8FAADC@accent1+40`), or empty for automatic.
    pub color: Option<String>,
    /// The same, or empty for none.
    pub fill: Option<String>,
    /// One of Excel's patterns, and its colors in front and behind.
    pub pattern: Option<(String, String, String)>,
    pub gradient: Option<super::fills::CellGradient>,
    /// `left`, `center`, `right`, or empty for general.
    pub align: Option<String>,
    /// `top`, `center`, `bottom`.
    pub valign: Option<String>,
    pub wrap: Option<bool>,
    /// Smaller text where it would be wider than its cell. It and `wrap` turn each other off.
    pub shrink: Option<bool>,
    pub number_format: Option<String>,
    /// On a protected sheet, whether the cell can't be changed and its formula doesn't show.
    pub locked: Option<bool>,
    pub hidden: Option<bool>,
    /// `all`, `outside`, `bottom`, `none`.
    pub borders: Option<String>,
    /// From the bottom left to the top right.
    pub diagonal_up: Option<bool>,
    pub diagonal_down: Option<bool>,
    /// As `color`: for the lines `borders` and the diagonals add, or without them, those there are.
    pub border_color: Option<String>,
    /// The same for the lines' style: `thin`, `medium`, `thick`, `dashed`, `dotted`, `double`…
    pub border_style: Option<String>,
    /// All of a format, from the format painter.
    #[serde(skip)]
    pub whole: Option<Box<crate::CellFormat>>,
}

/// The spreadsheet-only clipboard format, alongside the plain-text values for other apps.
#[derive(Deserialize, Serialize)]
pub struct ClipboardRange {
    pub(super) source: Range,
    pub(super) cut: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) move_id: Option<String>,
    /// The rows a filter hid when they were cut, in order. Copied ones leave those out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) hidden: Vec<u32>,
    #[serde(default)]
    date_1904: bool,
    /// The cells that hold something or have a format, by row and then column. A big copy goes
    /// through the system's clipboard as JSON, so each one is as short as it can be.
    rows: Vec<(u32, Vec<ClipboardEntry>)>,
    formats: Vec<crate::CellFormat>,
    /// Whether the formats go with the cells. A CSV file's don't.
    styled: bool,
    /// Their links, comments and rules, as a sheet's markup with only those.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    carried: Vec<(Place, String)>,
    /// Those of notes among them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pictures: Vec<super::carried::Picture>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    merges: Vec<Range>,
    /// The folder of their workbook, when a link counts from there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folder: Option<String>,
}

/// A copied cell: its column, its format's place in the list, and what it holds.
#[derive(Deserialize, Serialize)]
struct ClipboardEntry(u32, usize, ClipboardCell);

/// What a paste puts in the cells.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PasteKind {
    #[default]
    All,
    /// What the cells show: formulas' results, in the formats the cells have already.
    Values,
}

pub(super) struct PendingCut {
    pub(super) id: String,
    pub(super) sheet: String,
    pub(super) source: Range,
}

/// What a copied cell holds. As JSON a number, text, TRUE, FALSE and a blank are themselves, a
/// formula is `[formula, result, row]`, and anything else is a tagged [`Value`].
enum ClipboardCell {
    Value(Value),
    Formula {
        /// Empty for a cell an array fills whose formula is copied too.
        formula: String,
        /// Its result, for pasting values.
        value: Value,
        /// The row it was in, when rows left out by a filter came between: its references count
        /// from there.
        row: Option<u32>,
    },
}

struct ShortValue<'a>(&'a Value);

impl Serialize for ShortValue<'_> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            Value::Empty => s.serialize_unit(),
            Value::Number(n) => s.serialize_f64(*n),
            Value::Text(t) => s.serialize_str(t),
            Value::Bool(b) => s.serialize_bool(*b),
            v => v.serialize(s),
        }
    }
}

impl Serialize for ClipboardCell {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            ClipboardCell::Value(v) => ShortValue(v).serialize(s),
            ClipboardCell::Formula { formula, value, row } => (formula, ShortValue(value), row).serialize(s),
        }
    }
}

impl<'de> Deserialize<'de> for ClipboardCell {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = ClipboardCell;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a copied cell")
            }
            fn visit_unit<E>(self) -> Result<ClipboardCell, E> {
                Ok(ClipboardCell::Value(Value::Empty))
            }
            fn visit_f64<E>(self, n: f64) -> Result<ClipboardCell, E> {
                Ok(ClipboardCell::Value(Value::Number(n)))
            }
            fn visit_i64<E: serde::de::Error>(self, n: i64) -> Result<ClipboardCell, E> {
                self.visit_f64(n as f64)
            }
            fn visit_u64<E: serde::de::Error>(self, n: u64) -> Result<ClipboardCell, E> {
                self.visit_f64(n as f64)
            }
            fn visit_bool<E>(self, b: bool) -> Result<ClipboardCell, E> {
                Ok(ClipboardCell::Value(Value::Bool(b)))
            }
            fn visit_str<E>(self, t: &str) -> Result<ClipboardCell, E> {
                Ok(ClipboardCell::Value(Value::Text(t.into())))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<ClipboardCell, A::Error> {
                let short = || serde::de::Error::custom("a formula without its result");
                let formula = seq.next_element()?.ok_or_else(short)?;
                let ClipboardCell::Value(value) = seq.next_element()?.ok_or_else(short)? else { return Err(short()) };
                Ok(ClipboardCell::Formula { formula, value, row: seq.next_element()?.flatten() })
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, map: A) -> Result<ClipboardCell, A::Error> {
                Value::deserialize(serde::de::value::MapAccessDeserializer::new(map)).map(ClipboardCell::Value)
            }
        }
        d.deserialize_any(Visitor)
    }
}

impl SheetsView {
    // ---- selection ----

    pub fn select(&mut self, sheet: usize, anchor: (u32, u32), focus: (u32, u32)) {
        if sheet != self.sel.sheet {
            self.history.seal();
        }
        self.sel = SheetSel { sheet: sheet.min(self.sheets().len().saturating_sub(1)), anchor, focus };
    }

    // ---- recording changes ----

    /// Makes the changes until [`SheetsView::end_group`] one step to undo.
    pub fn begin_group(&mut self) {
        self.history.begin_group(self.sel);
    }

    pub fn end_group(&mut self) {
        self.history.end_group();
    }

    pub(super) fn record_step(&mut self, step: CStep, before: SheetSel) {
        self.record(vec![step], before);
    }

    pub(super) fn record(&mut self, steps: Vec<CStep>, before: SheetSel) {
        self.record_as(steps, before, None);
    }

    /// [`Self::record`], for a change that joins the last one of its `kind`.
    pub(super) fn record_as(&mut self, mut steps: Vec<CStep>, before: SheetSel, kind: Option<&'static str>) {
        // A row made for a cell that has to say it's hidden does so before the cell goes in, and after it's out.
        for (sheet, row, hidden) in std::mem::take(&mut self.hidden_rows) {
            let has = |s: &CStep| matches!(s, CStep::Cells { sheet: on, cells } if *on == sheet && cells.iter().any(|c| c.0.row == row));
            let Some(at) = steps.iter().position(has) else { continue };
            match at.checked_sub(1).map(|i| &mut steps[i]) {
                Some(CStep::Rows { sheet: on, rows }) if *on == sheet && rows.last().is_some_and(|r| r.0 < row) => {
                    rows.push((row, None, Some(hidden)));
                }
                _ => steps.insert(at, CStep::Rows { sheet, rows: vec![(row, None, Some(hidden))] }),
            }
        }
        self.name_columns(&mut steps);
        let mut plan = CalcPlan::default();
        for s in &steps {
            self.update_calc_for_step(s, false, false, &mut plan);
        }
        let after = self.sel;
        self.shared_made(&steps);
        self.draft_past(&steps);
        // A workbook known to have results Writan can't work out keeps every one a change replaces.
        // For any other this is only in case, so not after a change to a great many.
        let known = crate::excel(&self.doc).is_some_and(|x| x.iterate || x.recalc_on_open);
        self.results = Some(crate::calc::Changes { most: if known { usize::MAX } else { 10_000 }, results: Vec::new() });
        self.finish_calc(plan);
        if let Some(changes) = self.results.take().filter(|c| !c.results.is_empty()) {
            steps.push(CStep::Results(changes.whole()));
        }
        self.history.record(steps, before, after, kind);
    }

    /// Moves the addresses of the circular formulas that show 0 with their cells.
    fn move_circular(&mut self, step: &CStep, undo: bool) {
        let circular = &mut self.circular;
        match step {
            CStep::InsertSheet { index, .. } | CStep::RemoveSheet { index, .. } => {
                if matches!(step, CStep::InsertSheet { .. }) != undo {
                    circular.iter_mut().filter(|(s, _)| s >= index).for_each(|(s, _)| *s += 1);
                } else {
                    circular.retain(|(s, _)| s != index);
                    circular.iter_mut().filter(|(s, _)| s > index).for_each(|(s, _)| *s -= 1);
                }
            }
            CStep::Sheet { shift: Some(shift), .. } | CStep::Book { shift: Some(shift), .. } => {
                let n = if undo { -shift.n } else { shift.n };
                circular.retain_mut(|(s, at)| {
                    let line = if shift.rows { &mut at.row } else { &mut at.col };
                    if *s != shift.sheet || *line < shift.at {
                        return true;
                    }
                    let moved = i64::from(*line) + n;
                    *line = u32::try_from(moved).unwrap_or(0);
                    moved >= i64::from(shift.at)
                });
            }
            _ => {}
        }
    }

    fn has_sheet_scoped_names(&self) -> bool {
        crate::names(&self.doc).iter().any(|n| n.sheet.is_some() && !n.name.eq_ignore_ascii_case(crate::SIZE_NAME))
    }

    fn update_calc_for_step(&mut self, step: &CStep, undo: bool, is_history_replay: bool, plan: &mut CalcPlan) {
        self.note_step_formulas(step);
        self.move_circular(step, undo);
        match step {
            CStep::Cells { sheet, cells } => {
                if let Some(calc) = &mut self.calc {
                    if !calc.patch_cells(*sheet, cells, undo) {
                        self.calc = None;
                        plan.full = true;
                    } else if calc.spills.pending() {
                        plan.incremental = true;
                    }
                }
                if is_history_replay || step_changes_values(step) {
                    plan.incremental = true;
                    for (at, _, _) in cells {
                        plan.changed_cells.push((*sheet, at.row, at.col));
                    }
                }
            }
            // A row hidden or shown changes what SUBTOTAL leaves out.
            CStep::Rows { rows, .. } => {
                let hidden = |o: &Option<Origin>| o.as_ref().and_then(Origin::get).and_then(|o| o.attr("hidden")).is_some_and(|h| h != "0");
                let changes = || rows.iter().any(|(_, was, is)| hidden(was) != hidden(is));
                if let Some(calc) = self.calc.as_ref().filter(|c| c.reads_hidden_rows() && changes()) {
                    plan.changed_cells.extend(calc.hidden_row_readers());
                    plan.incremental |= !plan.changed_cells.is_empty();
                }
            }
            // Merged cells are in an array's way.
            CStep::Merges { sheet, before, after } => match &mut self.calc {
                Some(calc) => {
                    calc.ranges_changed(*sheet, before.iter().chain(after));
                    plan.incremental |= calc.spills.pending();
                }
                None => plan.full |= self.has_formulas,
            },
            CStep::SheetMeta { .. }
            | CStep::HideSheet { .. }
            | CStep::Charts { .. }
            | CStep::Shapes { .. }
            | CStep::ChartRefs { .. }
            | CStep::Results(_)
            | CStep::Grow(_) => {}
            CStep::InsertSheet { index, sheet } if !undo => self.calc_after_insert_sheet(*index, sheet, plan),
            CStep::RemoveSheet { index, sheet } if undo => self.calc_after_insert_sheet(*index, sheet, plan),
            CStep::InsertSheet { index, sheet } => self.calc_after_remove_sheet(*index, sheet, plan),
            CStep::RemoveSheet { index, sheet } => self.calc_after_remove_sheet(*index, sheet, plan),
            CStep::MoveSheet { from, to } => {
                let (eff_from, eff_to) = if undo { (*to, *from) } else { (*from, *to) };
                for (s, _) in &mut self.circular {
                    *s = crate::calc::remap_moved_sheet(*s, eff_from, eff_to);
                }
                self.circular.sort_unstable();
                if self.has_sheet_scoped_names() {
                    self.calc = None;
                    if self.has_formulas {
                        plan.full = true;
                    }
                } else if let Some(calc) = &mut self.calc {
                    calc.move_sheet(eff_from, eff_to);
                    // SHEET says where a sheet is.
                    plan.incremental = true;
                }
            }
            CStep::RenameSheet { .. } => {
                self.calc = None;
                if self.has_formulas {
                    plan.full = true;
                }
            }
            // Rules and links change no result.
            CStep::Follow { names, .. } if names.is_empty() => {}
            CStep::Sheet { .. } | CStep::Book { .. } | CStep::Follow { .. } | CStep::Names { .. } | CStep::Part { .. } => {
                self.calc = None;
                if is_history_replay || step_changes_values(step) {
                    plan.full = true;
                }
            }
        }
    }

    fn calc_after_insert_sheet(&mut self, index: usize, sheet: &Sheet, plan: &mut CalcPlan) {
        let sheet_count = self.sheets().len();
        let is_appended_empty = index + 1 == sheet_count && sheet.rows.is_empty() && sheet.part.is_none() && sheet.origin.get().is_none();
        if is_appended_empty {
            if !self.has_formulas {
                return;
            }
            if let Some(calc) = &mut self.calc {
                if calc.sheet_count() + 1 == sheet_count {
                    let refreshed = calc.append_empty_sheet(&sheet.name);
                    if !refreshed.is_empty() {
                        plan.incremental = true;
                        plan.changed_cells.extend(refreshed);
                    } else if calc.has_dynamic_refs() {
                        plan.incremental = true;
                    }
                    return;
                }
            }
            self.calc = None;
            plan.full = true;
        } else {
            self.calc = None;
            if self.has_formulas {
                plan.full = true;
            }
        }
    }

    fn calc_after_remove_sheet(&mut self, index: usize, sheet: &Sheet, plan: &mut CalcPlan) {
        let is_popped_empty = index == self.sheets().len() && sheet.rows.is_empty() && sheet.part.is_none() && sheet.origin.get().is_none();
        if is_popped_empty {
            if !self.has_formulas {
                return;
            }
            if let Some(calc) = &mut self.calc {
                if calc.try_pop_unused_empty_sheet(index, &sheet.name) {
                    return;
                }
            }
            self.calc = None;
            plan.full = true;
        } else {
            self.calc = None;
            if self.has_formulas {
                plan.full = true;
            }
        }
    }

    fn finish_calc(&mut self, plan: CalcPlan) {
        if plan.full {
            self.calc = None;
            self.recalculate();
        } else if plan.incremental {
            self.recalculate_changed(&plan.changed_cells);
        }
    }

    /// Changes cells through `f`, recording each cell's before and after. Gives those that had nothing in them and do now,
    /// on a sheet with tables ([`Self::grow_tables`]).
    pub(super) fn change_cells(&mut self, sheet: usize, cells: &[CellRef], mut f: impl FnMut(&mut SheetsView, CellRef)) -> Vec<CellRef> {
        let before = self.sel;
        let Some(mut step) = self.cell_changes(sheet, cells, &mut f) else { return Vec::new() };
        let mut new = Vec::new();
        if table_parts(&self.sheets()[sheet]).is_some() {
            new = filled(&step, sheet);
            self.say_table(sheet, &new, &mut step);
        }
        self.cells_changed(sheet, cells);
        self.record(vec![step], before);
        new
    }

    pub(super) fn cell_changes(&mut self, sheet: usize, cells: &[CellRef], mut f: impl FnMut(&mut SheetsView, CellRef)) -> Option<CStep> {
        let mut steps = Vec::with_capacity(cells.len());
        let rest = self.sheets().get(sheet).is_some_and(super::hide::rest_hidden);
        for &at in cells {
            let old = self.sheets().get(sheet).and_then(|s| s.cell(at)).cloned();
            let there = |v: &SheetsView| v.sheets().get(sheet).is_some_and(|s| s.rows.binary_search_by_key(&at.row, |r| r.index).is_ok());
            let made = rest && !there(self);
            f(self, at);
            if made && there(self) {
                // It was hidden while the file didn't mention it, and still is.
                let hidden = Origin::new(Element::new(ns::X, "row").with_attr("", "hidden", "1"));
                apply_row_origin(&mut self.sheets_mut()[sheet], at.row, Some(&hidden));
                self.hidden_rows.push((sheet, at.row, hidden));
            }
            let mut new = self.sheets().get(sheet).and_then(|s| s.cell(at)).cloned();
            // What an array put in a cell is its own there, and a value anywhere else.
            let own = old.as_ref().is_some_and(|o| o.spilled.yes());
            if let Some(c) = new.as_mut().filter(|c| !own && c.spilled.yes()) {
                c.spilled = Spilled::No;
                self.sheets_mut()[sheet].cell_mut(at).spilled = Spilled::No;
            }
            if own {
                // Emptying a cell an array fills leaves it to the array.
                let bare = |c: &SheetCell| c.value.is_empty() && !crate::cell_has_formula(c);
                let emptied = new.as_ref().is_none_or(|n| bare(n) && old.as_ref().is_some_and(|o| o.style == n.style));
                if emptied && !old.as_ref().is_some_and(bare) {
                    put_cell(&mut self.sheets_mut()[sheet], at, old);
                    continue;
                }
            }
            // A value where an array's was is a change even if it's the same one.
            let taken = own && new.as_ref().is_some_and(|c| !c.spilled.yes());
            if taken || old != new || old.as_ref().map(|c| c.origin.id()) != new.as_ref().map(|c| c.origin.id()) {
                // Once it's formatted it's a cell of its own, whatever fills it.
                if let Some(c) = new.as_mut().filter(|c| c.spilled.yes()) {
                    c.spilled = Spilled::Over;
                    self.sheets_mut()[sheet].cell_mut(at).spilled = Spilled::Over;
                }
                if !old.as_ref().is_none_or(crate::spill::is_plain) || !new.as_ref().is_none_or(crate::spill::is_plain) {
                    steps.push((at, crate::spill::own(old.as_ref()), crate::spill::own(new.as_ref())));
                } else {
                    steps.push((at, old, new));
                }
            }
        }
        if self.cut_on_sheet(sheet).is_some_and(|cut| {
            steps
                .iter()
                .any(|(at, _, new)| cut.source.contains(*at) && new.as_ref().is_some_and(|c| c.formula.is_some() || !c.value.is_empty()))
        }) {
            self.pending_cut = None;
        }
        self.keep_followers(sheet, &mut steps);
        (!steps.is_empty()).then_some(CStep::Cells { sheet, cells: steps })
    }

    /// Excel saves a copied formula once, with the first of its cells. When `steps` changed that
    /// cell, the others each get the text it had, moved to where they are.
    fn keep_followers(&mut self, sheet: usize, steps: &mut Vec<CellChange>) {
        let leads =
            |c: &SheetCell| Some((crate::shared(&c.origin).filter(|(_, range)| range.is_some())?.0.to_string(), c.formula.clone()?));
        let lost: HashMap<String, (CellRef, Box<String>)> = steps
            .iter()
            .filter_map(|(at, old, new)| {
                let lead = leads(old.as_ref()?)?;
                (new.as_ref().and_then(leads).as_ref() != Some(&lead)).then_some((lead.0, (*at, lead.1)))
            })
            .collect();
        if lost.is_empty() {
            return;
        }
        let place: HashMap<CellRef, usize> = steps.iter().enumerate().map(|(i, s)| (s.0, i)).collect();
        for row in &mut self.sheets_mut()[sheet].rows {
            for cell in row.cells.iter_mut().filter(|c| c.formula.is_none()) {
                let Some((from, text)) = crate::shared(&cell.origin).and_then(|(group, _)| lost.get(group)) else { continue };
                let at = CellRef::new(row.index, cell.col);
                let (rows, cols) = (i64::from(at.row) - i64::from(from.row), i64::from(at.col) - i64::from(from.col));
                let Ok(own) = crate::formula::shift(text, rows, cols) else { continue };
                let before = cell.clone();
                cell.formula = Some(Box::new(own));
                drop_formula_markup(&mut cell.origin);
                match place.get(&at) {
                    Some(&i) => steps[i].2 = Some(cell.clone()),
                    None => steps.push((at, Some(before), Some(cell.clone()))),
                }
            }
        }
    }

    /// Inserts or deletes rows or columns through `f`, as one step, then moves the references
    /// to them in other sheets' formulas, rules and defined names. The step holds the whole book
    /// when another sheet has charts or rules whose references may move with it.
    fn change_for_shift(&mut self, sheet: usize, axis: Axis, at: u32, n: i64, f: impl FnOnce(&mut SheetsView)) {
        self.cancel_cut_on_sheet(sheet);
        let Some(name) = self.sheets().get(sheet).map(|s| s.name.clone()) else { return };
        let book = self.sheets().iter().enumerate().any(|(i, s)| i != sheet && (!s.charts.is_empty() || has_rules(s)));
        let sel = self.sel;
        let before = if book { self.sheets().to_vec() } else { vec![self.sheets()[sheet].clone()] };
        let mut steps = self.shift_all(sheet, &name, axis, at, n, !book, f);
        let after = if book { self.sheets().to_vec() } else { vec![self.sheets()[sheet].clone()] };
        if matches!(axis, Axis::Col) && n > 0 {
            self.head_columns(sheet, &mut steps);
        }
        let shift = Some(super::Shift { sheet, rows: matches!(axis, Axis::Row), at, n, with: steps.len() as i32 });
        let moved = shift.map(|s| vec![s]);
        let main = if book {
            CStep::Book { before, after, shift, moved, stale: false }
        } else {
            let [before, after] = [before, after].map(|sheets| Box::new(sheets.into_iter().next().unwrap()));
            CStep::Sheet { sheet, before, after, shift, moved }
        };
        steps.insert(0, main);
        self.changed(if book || steps.len() > 1 { None } else { Some(sheet) });
        self.record(steps, sel);
    }

    /// Does a shift through `f` and moves everything that follows it. Gives back the steps for what
    /// isn't in the sheets, and with `others` for the other sheets' cells.
    #[allow(clippy::too_many_arguments)]
    fn shift_all(
        &mut self,
        sheet: usize,
        name: &str,
        axis: Axis,
        at: u32,
        n: i64,
        others: bool,
        f: impl FnOnce(&mut SheetsView),
    ) -> Vec<CStep> {
        let filters = if n < 0 { self.active_filters(sheet) } else { Vec::new() };
        f(self);
        let mut steps = shift_tables(&mut self.doc, sheet, name, axis, at, n);
        self.release_rows(sheet, filters, matches!(axis, Axis::Row), at, n);
        for (i, s) in self.sheets_mut().iter_mut().enumerate() {
            if i == sheet {
                continue;
            }
            let old = prepare_shift(s, name, axis, at, n);
            shift_rules(s, name, false, axis, at, n);
            if others && !old.is_empty() {
                let cells = old.into_iter().map(|(at, before)| (at, Some(before), s.cell(at).cloned())).collect();
                steps.push(CStep::Cells { sheet: i, cells });
            }
        }
        steps.extend(self.shift_names(name, axis, at, n));
        steps
    }

    /// What isn't in a sheet's own cells and rules that would move with rows or columns inserted in or
    /// deleted from it now.
    pub(super) fn moved_outside(&mut self, s: super::Shift) -> Outside {
        let mut out = Outside::default();
        let Some(name) = self.sheets().get(s.sheet).map(|s| s.name.clone()) else { return out };
        let adjust = |f: &str| adjust_formula_on(f, &name, false, s.axis(), s.at, s.n);
        let mut sheets = self.sheets().to_vec();
        super::charts::shift_other_chart_refs(&mut sheets, s.sheet, adjust);
        for (i, sheet) in sheets.iter_mut().enumerate().filter(|(i, _)| *i != s.sheet) {
            let was = &self.sheets()[i];
            shift_rules(sheet, &name, false, s.axis(), s.at, s.n);
            let text = |o: &Origin| o.get().map(Element::to_xml_string);
            out.rules |= sheet.charts != was.charts || sheet.origin.id() != was.origin.id() && text(&sheet.origin) != text(&was.origin);
            out.cells.extend(prepare_shift(sheet, &name, s.axis(), s.at, s.n).into_iter().map(|(at, _)| (i, at)));
        }
        out.names =
            crate::names(&self.doc).iter().any(|n| !n.name.eq_ignore_ascii_case(crate::SIZE_NAME) && adjust(&n.formula) != n.formula);
        // Tables are in parts of their own, and only there does it show what happens to them.
        let origins: Vec<Origin> = self.sheets().iter().map(|s| s.origin.clone()).collect();
        let steps = shift_tables(&mut self.doc, s.sheet, &name, s.axis(), s.at, s.n);
        for step in steps.iter().rev() {
            self.apply(step, true);
        }
        for (sheet, origin) in self.sheets_mut().iter_mut().zip(origins) {
            out.rules |= sheet.origin.id() != origin.id();
            sheet.origin = origin;
        }
        out.parts = steps.into_iter().filter_map(|s| if let CStep::Part { name, .. } = s { Some(name) } else { None }).collect();
        out
    }

    /// Inserts or deletes rows or columns as [`Self::shift_rows`] does, one after another on one sheet,
    /// without noting it: the step for the sheet, or the whole workbook when other sheets' charts or
    /// rules move too, and those for what isn't in the sheets.
    pub(super) fn shift_now_steps(&mut self, shifts: &[super::Shift], book: bool) -> Option<(CStep, Vec<CStep>)> {
        let sheet = shifts.first()?.sheet;
        let name = self.sheets().get(sheet)?.name.clone();
        let book = book || self.sheets().iter().enumerate().any(|(i, o)| i != sheet && (!o.charts.is_empty() || has_rules(o)));
        // Kept once before and once after them all.
        let before = self.sheets().to_vec();
        let mut companions = Vec::new();
        self.fold_arrays(sheet);
        for s in shifts {
            companions.extend(self.shift_all(sheet, &name, s.axis(), s.at, s.n, !book, |v| v.shift_cells(sheet, s.rows, s.at, s.n)));
        }
        let (shift, moved) = (if let [s] = shifts { Some(*s) } else { None }, Some(shifts.to_vec()));
        let main = if book {
            CStep::Book { before, after: self.sheets().to_vec(), shift, moved, stale: false }
        } else {
            let (before, after) = (Box::new(before[sheet].clone()), Box::new(self.sheets()[sheet].clone()));
            CStep::Sheet { sheet, before, after, shift, moved }
        };
        if shifts.iter().any(|s| !s.rows && s.n > 0) {
            self.head_columns(sheet, &mut companions);
        }
        Some((main, companions))
    }

    /// Moves other sheets' formulas and rules for rows or columns inserted in or deleted from one.
    pub(super) fn shift_other_sheets(&mut self, s: super::Shift) {
        let Some(name) = self.sheets().get(s.sheet).map(|s| s.name.clone()) else { return };
        for (_, sheet) in self.sheets_mut().iter_mut().enumerate().filter(|(i, _)| *i != s.sheet) {
            prepare_shift(sheet, &name, s.axis(), s.at, s.n);
            shift_rules(sheet, &name, false, s.axis(), s.at, s.n);
        }
    }

    /// Moves defined names' references to `target` for a row or column insert or delete, in the
    /// names the formulas use and in the workbook XML they're saved in.
    pub(super) fn shift_names(&mut self, target: &str, axis: Axis, at: u32, n: i64) -> Option<CStep> {
        self.rewrite_names(|of, f| {
            if of.name.eq_ignore_ascii_case(crate::SIZE_NAME) {
                f.to_string()
            } else {
                adjust_formula_on(f, target, false, axis, at, n)
            }
        })
    }

    pub(super) fn rewrite_names(&mut self, adjust: impl Fn(&DefinedName, &str) -> String) -> Option<CStep> {
        let before = crate::names(&self.doc).to_vec();
        let after: Vec<DefinedName> = before.iter().map(|d| DefinedName { formula: adjust(d, &d.formula), ..d.clone() }).collect();
        if after == before {
            return None;
        }
        let old_origin = self.doc.origin.clone();
        if let Some(workbook) = self.doc.origin.get() {
            let mut workbook = workbook.clone();
            if let Some(list) = workbook.child_mut(ns::X, "definedNames") {
                for e in list.elements_mut().filter(|e| e.is(ns::X, "definedName")) {
                    let text = e.text();
                    let of = DefinedName {
                        name: e.attr("name").unwrap_or("").to_string(),
                        sheet: e.attr("localSheetId").and_then(|i| i.parse().ok()),
                        formula: String::new(),
                        hidden: false,
                    };
                    let next = adjust(&of, &text);
                    if next != text {
                        e.children = vec![Node::Text(next)];
                    }
                }
            }
            self.doc.origin = Origin::new(workbook);
        }
        crate::excel_mut(&mut self.doc).names = after.clone();
        Some(CStep::Names { before: Box::new((before, old_origin)), after: Box::new((after, self.doc.origin.clone())) })
    }

    /// Changes the whole workbook through `f`, which gives the steps for what isn't in the sheets.
    /// It inserts and deletes no rows or columns.
    pub(super) fn change_book_with_steps(&mut self, f: impl FnOnce(&mut SheetsView) -> Vec<CStep>) {
        let before = self.sheets().to_vec();
        let sel = self.sel;
        let mut steps = f(self);
        let after = self.sheets().to_vec();
        self.changed(None);
        self.sel.sheet = self.sel.sheet.min(after.len().saturating_sub(1));
        steps.insert(0, CStep::Book { before, after, shift: None, moved: Some(Vec::new()), stale: false });
        self.record(steps, sel);
    }

    /// Undoes the last change made here that can be. One that can't, since someone else changed
    /// the same thing after it, is let go for the one before it (see [`Self::undo_stays`]).
    pub fn undo(&mut self) -> bool {
        self.undo_stays = Stays::Nothing;
        loop {
            match self.step_back(true) {
                Some(false) => {}
                done => return done.is_some(),
            }
        }
    }

    /// Redoes the last change undone that can be, as [`Self::undo`] undoes.
    pub fn redo(&mut self) -> bool {
        self.undo_stays = Stays::Nothing;
        loop {
            match self.step_back(false) {
                Some(false) => {}
                done => return done.is_some(),
            }
        }
    }

    /// What the last undo or redo left as it is, since someone else changed it after.
    pub fn undo_stays(&self) -> Stays {
        self.undo_stays
    }

    /// Undoes (or redoes) the last entry: `None` when there's none, `Some(false)` when nothing of
    /// it could be.
    fn step_back(&mut self, undo: bool) -> Option<bool> {
        let e = if undo { self.history.undo() } else { self.history.redo() }?;
        self.pending_cut = None;
        let mut plan = CalcPlan::default();
        let mut sel = if undo { e.before } else { e.after };
        let mixed = self.history.is_mixed(&e);
        if self.replica.is_some() || mixed {
            let steps = if undo { shareable(&e.steps).rev().map(CStep::inverse).collect() } else { shareable(&e.steps).cloned().collect() };
            let whole = e.undoes.is_some();
            let stayed = std::mem::take(&mut self.undo_stays);
            let done = collab::undoing(self, e.undoes.clone(), |v| v.shared_replay(steps, if undo { &e.steps } else { &[] }, whole, mixed));
            let all = self.undo_stays == Stays::Nothing;
            self.undo_stays = self.undo_stays.max(stayed);
            self.calc = None;
            // Also for a step that changed no result when it was made. A sheet comes back with the results it had when
            // the step was made, or none, rows can be hidden from SUBTOTAL, and merged cells in an array's way.
            plan.full = e.steps.iter().any(|s| {
                matches!(s, CStep::Cells { .. } | CStep::Sheet { .. } | CStep::Rows { .. } | CStep::Merges { .. }) || step_changes_values(s)
            });
            // Others may have moved the cells since.
            if let (true, Some((sheet, at))) = (mixed, done.iter().find_map(first_cell)) {
                sel = SheetSel { sheet, anchor: at, focus: at };
            }
            self.draft_past(&done);
            let nothing = done.is_empty();
            // The results that came of it stay with what's kept of it, for when it's undone or redone
            // alone. While shared, each copy works out its own.
            let results: Vec<CStep> = e.steps.iter().filter(|s| !nothing && matches!(s, CStep::Results(_))).cloned().collect();
            if all && self.replica.is_none() {
                results.iter().for_each(|s| self.put_results(s, undo));
            }
            // What puts the workbook back as it is now.
            let mut kept: Vec<CStep> = if undo { done.iter().rev().map(CStep::inverse).collect() } else { done };
            kept.extend(results);
            if undo {
                self.history.undone(kept);
            } else {
                self.history.redone(kept);
            }
            if nothing {
                self.history_without(&e.steps, undo);
                self.finish_calc(plan);
                return Some(false);
            }
        } else {
            let mut steps: Vec<CStep> = Vec::with_capacity(e.steps.len());
            if undo {
                for s in e.steps.iter().rev() {
                    self.apply(s, true);
                    self.update_calc_for_step(s, true, true, &mut plan);
                }
                steps.extend(e.steps.iter().rev().map(CStep::inverse));
            } else {
                for s in &e.steps {
                    self.apply(s, false);
                    self.update_calc_for_step(s, false, true, &mut plan);
                }
                steps.extend(e.steps);
            }
            let shared: Vec<CStep> = shareable(&steps).cloned().collect();
            self.journal_made(shared.iter().cloned());
            self.draft_past(&shared);
            collab::undoing(self, e.undoes, |v| collab::made_alone(v, &shared));
        }
        sel.sheet = sel.sheet.min(self.sheets().len().saturating_sub(1));
        self.sel = sel;
        // Cell/structural steps always work formulas out again: history keeps cells with the
        // results they had then, which a volatile formula (RAND, NOW) may have since changed.
        // Presentation-only steps leave `self.calc` intact and skip recalculation.
        self.finish_calc(plan);
        self.changed(None);
        Some(true)
    }

    /// Puts formulas' results back where someone else has changed the workbook since: those that are
    /// still what the change made them.
    fn put_results(&mut self, step: &CStep, undo: bool) {
        let CStep::Results(results) = step else { return };
        for ((sheet, row, col), before, after) in results {
            let (was, to) = if undo { (after, before) } else { (before, after) };
            let at = CellRef::new(*row, *col);
            let formula = self.sheets().get(*sheet).and_then(|s| s.cell(at)).filter(|c| crate::cell_has_formula(c));
            if formula.is_some_and(|c| c.value == *was) {
                self.sheets_mut()[*sheet].cell_mut(at).value = to.clone();
            }
        }
    }

    pub(crate) fn apply(&mut self, step: &CStep, undo: bool) {
        self.note_step_formulas(step);
        match step {
            CStep::Cells { sheet, cells } => {
                if let Some(s) = self.sheets_mut().get_mut(*sheet) {
                    put_cells_batch(s, cells, undo);
                }
            }
            CStep::SheetMeta { sheet, before_origin, after_origin, before_size, after_size } => {
                if let Some(s) = self.sheets_mut().get_mut(*sheet) {
                    s.origin = if undo { before_origin.clone() } else { after_origin.clone() };
                    s.size = if undo { *before_size } else { *after_size };
                }
            }
            CStep::Rows { sheet, rows } => {
                if let Some(s) = self.sheets_mut().get_mut(*sheet) {
                    put_rows(s, rows, undo);
                }
            }
            CStep::Merges { sheet, before, after } => {
                if let Some(s) = self.sheets_mut().get_mut(*sheet) {
                    s.merges = if undo { before.clone() } else { after.clone() };
                }
            }
            CStep::InsertSheet { index, sheet } => {
                let sheets = self.sheets_mut();
                if undo {
                    if *index < sheets.len() {
                        sheets.remove(*index);
                    }
                } else {
                    sheets.insert((*index).min(sheets.len()), (**sheet).clone());
                }
                self.names_follow(&Moved::sheet_put(*index, !undo));
            }
            CStep::RemoveSheet { index, sheet } => {
                let sheets = self.sheets_mut();
                if undo {
                    sheets.insert((*index).min(sheets.len()), (**sheet).clone());
                } else if *index < sheets.len() {
                    sheets.remove(*index);
                }
                self.names_follow(&Moved::sheet_put(*index, undo));
            }
            CStep::MoveSheet { from, to } => {
                let (f, t) = if undo { (*to, *from) } else { (*from, *to) };
                let sheets = self.sheets_mut();
                if f < sheets.len() && t < sheets.len() && f != t {
                    let s = sheets.remove(f);
                    sheets.insert(t, s);
                    self.names_follow(&Moved::Sheet(f, t));
                }
            }
            CStep::HideSheet { sheet, before, after } => {
                if let Some(s) = self.sheets_mut().get_mut(*sheet) {
                    s.hidden = if undo { *before } else { *after };
                }
            }
            CStep::RenameSheet { sheet, before, after, .. } => {
                if let Some(s) = self.sheets_mut().get_mut(*sheet) {
                    s.name = if undo { before.clone() } else { after.clone() };
                }
            }
            CStep::Sheet { sheet, before, after, .. } => {
                self.calc = None;
                if let Some(s) = self.sheets_mut().get_mut(*sheet) {
                    *s = if undo { (**before).clone() } else { (**after).clone() };
                }
            }
            CStep::Book { before, after, .. } => {
                self.calc = None;
                *self.sheets_mut() = if undo { before.clone() } else { after.clone() };
            }
            CStep::Charts { sheet, before, after } => {
                if let Some(s) = self.sheets_mut().get_mut(*sheet) {
                    s.charts = if undo { before.clone() } else { after.clone() };
                }
            }
            CStep::Shapes { sheet, shapes } => {
                let back: Vec<_> = if undo { shapes.iter().map(super::shape_steps::ShapeChange::inverse).collect() } else { Vec::new() };
                self.put_shapes(
                    *sheet,
                    if undo { &back } else { shapes },
                    if undo { super::shape_steps::With::Later } else { super::shape_steps::With::Others },
                );
            }
            CStep::ChartRefs { sheet, moves } => {
                if let Some(s) = self.sheets_mut().get_mut(*sheet) {
                    for m in moves {
                        m.apply(&mut s.charts, undo);
                    }
                }
            }
            CStep::Follow { names, rules, whole } => self.follow_step(names, rules, whole, undo),
            CStep::Names { before, after } => {
                self.calc = None;
                let (names, origin) = if undo { &**before } else { &**after };
                self.doc.origin = origin.clone();
                crate::excel_mut(&mut self.doc).names = names.clone();
            }
            CStep::Results(results) => {
                for ((sheet, row, col), before, after) in results {
                    if let Some(s) = self.sheets_mut().get_mut(*sheet) {
                        s.cell_mut(CellRef::new(*row, *col)).value = if undo { before.clone() } else { after.clone() };
                    }
                }
            }
            CStep::Grow(_) => {}
            CStep::Part { name, before, after } => {
                self.calc = None;
                if let Some(pkg) = &mut self.doc.package {
                    super::rules::put_part(pkg, name, if undo { before } else { after });
                }
            }
        }
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    // ---- typing into cells ----

    /// Puts what was typed into a cell: a formula (`=…`), a number (with `%`, a currency sign,
    /// thousands separators), a date, TRUE or FALSE, or text. Empty clears the value.
    pub fn set_input(&mut self, sheet: usize, at: CellRef, input: &str) {
        let input = input.to_string();
        if self.fills(sheet, at, &input) {
            return;
        }
        let new = self.change_cells(sheet, &[at], |v, at| v.put_input(sheet, at, &input));
        self.grow_tables(sheet, &new, true);
    }

    /// Puts in what a cell's text was changed to in place, where a footnote's mark left in it stays one
    /// however much of the rest changed.
    pub fn edit_input(&mut self, sheet: usize, at: CellRef, input: &str) {
        let input = input.to_string();
        if self.fills(sheet, at, &input) {
            return;
        }
        let new = self.change_cells(sheet, &[at], |v, at| v.put_typed(sheet, at, &input, true));
        self.grow_tables(sheet, &new, true);
    }

    /// Puts in text whose parts can look different, which stays text even if it looks like a number.
    pub fn set_runs(&mut self, sheet: usize, at: CellRef, runs: &[super::rich::TextRun]) {
        let input: String = runs.iter().map(|r| r.text.as_str()).collect();
        let csv = self.kind == office_core::model::Kind::Csv;
        let value = super::rich::value(runs).filter(|_| !csv && !input.starts_with('=') && !input.trim().is_empty());
        let new = self.change_cells(sheet, &[at], |v, at| {
            let Some(s) = v.sheets_mut().get_mut(sheet) else { return };
            let cell = new_cell(s, at);
            match &value {
                Some(value) => {
                    cell.value = value.clone();
                    cell.formula = None;
                    cell.origin = Default::default();
                    cell.spilled = Default::default();
                }
                None => {
                    // The parts it had aren't to be found in the new text.
                    cell.value = Value::Empty;
                    v.put_input(sheet, at, &input);
                }
            }
        });
        self.grow_tables(sheet, &new, true);
    }

    /// How a cell's text looks, for changing it.
    pub fn cell_text(&self, sheet: usize, at: CellRef) -> super::rich::CellText {
        let cell = self.sheets().get(sheet).and_then(|s| s.cell(at)).filter(|c| !crate::cell_has_formula(c) && !c.spilled.yes());
        super::rich::read(&self.doc, &format_of(&self.doc, sheet, at).font, cell.map(|c| &c.value))
    }

    /// Whether the cell at `at` is covered by a data validation rule that shows an error.
    pub fn has_validation(&self, sheet: usize, at: CellRef) -> bool {
        let Some(s) = self.sheets().get(sheet) else { return false };
        let Some(origin) = s.origin.get() else { return false };
        if origin.child(ns::X, "dataValidations").is_none() && origin.child(ns::X, "extLst").is_none() {
            return false;
        }
        crate::validation::at(&self.doc, sheet, at).is_some_and(|v| v.show_error)
    }

    /// Why typing `input` into the cell at `at`, or changing its text to that `in_place`, would be
    /// refused by its data validation. Formulas aren't checked: their results are only known once
    /// they're in. `parts` says whether parts of it look different, which makes it text, when that's known.
    pub fn refusal(
        &self,
        sheet: usize,
        at: CellRef,
        input: &str,
        in_place: bool,
        parts: Option<bool>,
    ) -> Option<crate::validation::Refusal> {
        let s = self.sheets().get(sheet)?;
        let origin = s.origin.get()?;
        if origin.child(ns::X, "dataValidations").is_none() && origin.child(ns::X, "extLst").is_none() {
            return None;
        }
        self.refusal_inner(sheet, at, input, in_place, parts)
    }

    pub(super) fn refusal_inner(
        &self,
        sheet: usize,
        at: CellRef,
        input: &str,
        in_place: bool,
        parts: Option<bool>,
    ) -> Option<crate::validation::Refusal> {
        let trimmed = input.trim();
        let system = crate::excel(&self.doc).map(|x| x.date_system).unwrap_or_default();
        let text = self.takes_text(sheet, at);
        if trimmed.starts_with('=') && !text || trimmed.is_empty() {
            return None;
        }
        // A list's own choice is taken as written, before `001` could read as the number 1.
        let rule = crate::validation::at(&self.doc, sheet, at)?;
        if rule.kind == "list" && rule.items(&self.doc, sheet, at, self.now).iter().any(|i| i.to_lowercase() == trimmed.to_lowercase()) {
            return None;
        }
        let value = if text || parts.unwrap_or_else(|| self.edited_runs(sheet, at, input, in_place).is_some()) {
            Value::Text(input.into())
        } else if trimmed.eq_ignore_ascii_case("true") || trimmed.eq_ignore_ascii_case("false") {
            Value::Bool(trimmed.eq_ignore_ascii_case("true"))
        } else if let Some((n, _)) = office_core::formats::typed::parse(trimmed, system) {
            Value::Number(n)
        } else {
            Value::Text(input.into())
        };
        crate::validation::refusal(&self.doc, sheet, at, &value, self.now)
    }

    /// A cell's text with formatting inside it, edited to `input`: what didn't change keeps its
    /// formatting. It stays text even if it looks like a number, as a footnote's `12` does.
    fn edited_runs(&self, sheet: usize, at: CellRef, input: &str, in_place: bool) -> Option<std::sync::Arc<[office_core::model::Run]>> {
        let Value::Rich(runs) = self.sheets().get(sheet)?.value(at) else { return None };
        super::rich::with_text(runs, input, in_place)
    }

    /// Whether an array fills a cell with just what's typed: leaving it as it was isn't typing over it.
    fn fills(&self, sheet: usize, at: CellRef, input: &str) -> bool {
        let filled = self.sheets().get(sheet).and_then(|s| s.cell(at)).is_some_and(|c| c.spilled.yes());
        filled && input == self.cell_info(sheet, at).input
    }

    fn put_input(&mut self, sheet: usize, at: CellRef, input: &str) {
        self.put_typed(sheet, at, input, false);
    }

    fn put_typed(&mut self, sheet: usize, at: CellRef, input: &str, in_place: bool) {
        let trimmed = input.trim();
        let system = crate::excel(&self.doc).map(|x| x.date_system).unwrap_or_default();
        let mut format: Option<Cow<'static, str>> = None;
        let (value, formula) = if self.takes_text(sheet, at) && !trimmed.is_empty() {
            (self.edited_runs(sheet, at, input, in_place).map_or_else(|| Value::Text(input.into()), Value::Rich), None)
        } else if let Some(f) = trimmed.strip_prefix('=').filter(|f| !f.is_empty()) {
            let f = crate::formula::close_brackets(f);
            format = self.formula_date_format(sheet, &f);
            (Value::Empty, Some(f))
        } else if trimmed.is_empty() {
            (Value::Empty, None)
        } else if let Some(runs) = self.edited_runs(sheet, at, input, in_place) {
            let edited = Value::Rich(runs);
            if self.sheets()[sheet].value(at) == &edited {
                return;
            }
            (edited, None)
        } else if trimmed.eq_ignore_ascii_case("true") || trimmed.eq_ignore_ascii_case("false") {
            (Value::Bool(trimmed.eq_ignore_ascii_case("true")), None)
        } else if let Some((n, fmt)) = office_core::formats::typed::parse(trimmed, system) {
            format = fmt.map(Cow::Borrowed);
            (Value::Number(n), None)
        } else {
            (Value::Text(input.into()), None)
        };
        // The cell's markup said what its value was; that no longer holds. In a CSV file, a
        // number or date is saved the way it was typed (`4250.00`, `03/15/2026`).
        let origin = match (self.kind, &value, self.doc.extensions.get::<office_core::formats::csv::Dialect>()) {
            (office_core::model::Kind::Csv, Value::Number(_) | Value::Bool(_), Some(dialect)) if formula.is_none() => {
                office_core::formats::csv::typed_origin(trimmed, &value, dialect)
            }
            _ => Default::default(),
        };
        let Some(s) = self.sheets_mut().get_mut(sheet) else { return };
        let cell = new_cell(s, at);
        cell.value = value;
        cell.formula = None;
        cell.origin = origin;
        cell.spilled = Default::default();
        if let Some(formula) = formula {
            self.put_formula(sheet, at, &formula);
        }
        self.set_general_format(sheet, at, format.as_deref());
    }

    /// Whether a cell is formatted as Text, which keeps what's typed in it as it is: a number, a date and even a formula.
    fn takes_text(&self, sheet: usize, at: CellRef) -> bool {
        let style = self.sheets().get(sheet).map_or(0, |s| super::lines::style_at(s, at));
        self.kind != office_core::model::Kind::Csv && crate::excel(&self.doc).is_some_and(|x| x.styles.is_text(style))
    }

    /// The date format a formula's result shows in, as Excel gives one to a cell formatted
    /// General: a date function's (`=DATE(2026,3,15)`, `=TODAY()+7`), or, for adding to or
    /// taking from a cell (`=A2+1`), that cell's when it shows a date. A difference of two dates
    /// is a number of days, and other functions' results aren't dates.
    fn formula_date_format(&self, sheet: usize, formula: &str) -> Option<Cow<'static, str>> {
        use crate::formula::{Expr, Op};
        fn walk(v: &SheetsView, sheet: usize, e: &Expr) -> Option<Cow<'static, str>> {
            match e {
                Expr::Call(name, _) => match name.as_str() {
                    "DATE" | "DATEVALUE" | "TODAY" | "EDATE" | "EOMONTH" | "WORKDAY" | "WORKDAY.INTL" => Some(Cow::Borrowed("m/d/yyyy")),
                    "NOW" => Some(Cow::Borrowed("m/d/yyyy h:mm")),
                    _ => None,
                },
                Expr::Ref(r) if r.end.is_none() => {
                    let s = match &r.sheet {
                        Some(name) => v.sheets().iter().position(|s| s.name.eq_ignore_ascii_case(name))?,
                        None => sheet,
                    };
                    let at = CellRef::new(r.start.row?, r.start.col?);
                    let code = format_of(&v.doc, s, at).number_format;
                    crate::numfmt::is_date_format(&code).then_some(Cow::Owned(code))
                }
                Expr::Binary(Op::Add, a, b) => walk(v, sheet, a).or_else(|| walk(v, sheet, b)),
                Expr::Binary(Op::Sub, a, b) if walk(v, sheet, b).is_none() => walk(v, sheet, a),
                _ => None,
            }
        }
        walk(self, sheet, &crate::formula::parse(formula).ok()?)
    }

    fn set_general_format(&mut self, sheet: usize, at: CellRef, format: Option<&str>) {
        if let Some(code) = format {
            let mut f = format_of(&self.doc, sheet, at);
            if f.number_format == "General" {
                f.number_format = code.to_string();
                set_format(&mut self.doc, sheet, at, &f);
            }
        }
    }

    /// Clears the values (and formulas) in a range, keeping formatting.
    pub fn clear(&mut self, sheet: usize, range: Range) {
        let cells = existing_cells(self.sheets().get(sheet), range);
        self.clear_cells(sheet, &cells, &[range]);
    }

    /// Their links go too, as in Excel, and their comments stay.
    fn clear_cells(&mut self, sheet: usize, cells: &[CellRef], parts: &[Range]) {
        self.begin_group();
        self.change_cells(sheet, cells, |v, at| v.clear_cell(sheet, at));
        // A merged cell's link is on all of it.
        let merges = self.sheets().get(sheet).map_or(&[][..], |s| &s.merges);
        let merged = merges.iter().filter(|m| parts.iter().any(|p| p.contains(m.start))).copied();
        let parts: Vec<Range> = parts.iter().copied().chain(merged).collect();
        self.carry(sheet, &parts, &[Place::Link], &[]);
        self.end_group();
    }

    /// [`Self::clear`] for the selection: the rows a filter hides stay as they are.
    pub fn clear_visible(&mut self, sheet: usize, range: Range) {
        let cells = self.visible(sheet, range, existing_cells(self.sheets().get(sheet), range));
        self.clear_cells(sheet, &cells, &self.visible_parts(sheet, range));
    }

    fn clear_cell(&mut self, sheet: usize, at: CellRef) {
        if let Some(s) = self.sheets_mut().get_mut(sheet) {
            let c = s.cell_mut(at);
            c.value = Value::Empty;
            c.formula = None;
            c.origin = Default::default();
            c.spilled = Default::default();
        }
    }

    // ---- formatting ----

    /// Formats every cell in a range (empty ones too, as Excel does).
    pub fn format(&mut self, sheet: usize, range: Range, patch: &FormatPatch) {
        if self.format_lines(sheet, range, patch) {
            return;
        }
        let range = self.in_use(sheet, range);
        self.format_cells(sheet, range, all_cells(range, 20_000), patch);
    }

    /// [`Self::format`] for the selection: the rows a filter hides stay as they are.
    pub fn format_visible(&mut self, sheet: usize, range: Range, patch: &FormatPatch) {
        if self.filtered_out(sheet, range.start.row..=range.end.row).is_empty() {
            return self.format(sheet, range, patch);
        }
        let range = self.in_use(sheet, range);
        let cells = self.visible(sheet, range, all_cells(range, 20_000));
        self.format_cells(sheet, range, cells, patch);
    }

    pub(super) fn format_cells(&mut self, sheet: usize, range: Range, cells: Vec<CellRef>, patch: &FormatPatch) {
        let before = self.sel;
        if let Some(step) = self.format_steps(sheet, range, &cells, patch) {
            self.cells_changed(sheet, &cells);
            self.record(vec![step], before);
        }
    }

    /// Formats `cells` of `range` as a step already done.
    pub(super) fn format_steps(&mut self, sheet: usize, range: Range, cells: &[CellRef], p: &FormatPatch) -> Option<CStep> {
        let mut style_map: HashMap<u32, Option<u32>> = HashMap::new();
        let no_borders = p.borders.is_none();
        let font = p.whole.is_some()
            || p.font.is_some()
            || p.size.is_some()
            || p.color.is_some()
            || [p.bold, p.italic, p.underline, p.strike] != [None; 4];
        let guarded = p.whole.is_some() && self.protection(sheet).is_some();
        self.cell_changes(sheet, cells, |v, at| {
            // Formatting inside the cell would hide a change to the whole of it.
            if font {
                let cell = crate::sheet_mut(&mut v.doc, sheet)
                    .and_then(|s| s.rows.binary_search_by_key(&at.row, |r| r.index).ok().map(|i| &mut s.rows[i]));
                let cell = cell.and_then(|r| r.cells.binary_search_by_key(&at.col, |c| c.col).ok().map(|i| &mut r.cells[i]));
                if let Some(value @ Value::Rich(_)) = cell.map(|c| &mut c.value) {
                    let Value::Rich(runs) = &*value else { unreachable!() };
                    *value = Value::Rich(super::rich::format(runs, p));
                }
            }
            let old_style = crate::sheet(&v.doc, sheet).map_or(0, |s| super::lines::style_at(s, at));
            if no_borders {
                if let Some(&new_style) = style_map.get(&old_style) {
                    if let Some(s) = crate::sheet_mut(&mut v.doc, sheet) {
                        s.cell_mut(at).style = new_style;
                    }
                    return;
                }
            }
            let mut f = crate::excel(&v.doc).map(|x| x.styles.format(old_style)).unwrap_or_default();
            let (locked, hidden) = (f.locked, f.hidden);
            apply_patch(&mut f, p, at, range);
            if guarded {
                (f.locked, f.hidden) = (locked, hidden);
            }
            set_format(&mut v.doc, sheet, at, &f);
            if no_borders {
                let new_style = crate::sheet(&v.doc, sheet).and_then(|s| s.cell(at)).and_then(|c| c.style);
                style_map.insert(old_style, new_style);
            }
        })
    }

    // ---- columns and rows ----

    /// Sets a column's width in pixels (`None`: back to the default).
    pub fn set_column_width(&mut self, sheet: usize, col: u32, px: Option<f64>) {
        let Some(s) = self.sheets().get(sheet) else { return };
        let before_origin = s.origin.clone();
        let size = s.size;
        let before_sel = self.sel;
        let unit = crate::widths::CharWidth::of(&self.doc);
        crate::set_column_width(&mut self.doc, sheet, col, px.map(|p| unit.chars(p)));
        let Some(s) = self.sheets().get(sheet) else { return };
        let after_origin = s.origin.clone();
        if before_origin.id() == after_origin.id() || before_origin.get() == after_origin.get() {
            return;
        }
        self.changed(Some(sheet));
        self.record(vec![CStep::SheetMeta { sheet, before_origin, after_origin, before_size: size, after_size: size }], before_sel);
    }

    /// Sets a row's height in pixels (`None`: back to the default).
    pub fn set_row_height(&mut self, sheet: usize, row: u32, px: Option<f64>) {
        let Some(s) = self.sheets().get(sheet) else { return };
        let before = s.rows.binary_search_by_key(&row, |r| r.index).ok().map(|i| s.rows[i].origin.clone());
        let before_sel = self.sel;
        crate::set_row_height(&mut self.doc, sheet, row, px.map(|p| p * 72.0 / 96.0));
        let Some(s) = self.sheets().get(sheet) else { return };
        let after = s.rows.binary_search_by_key(&row, |r| r.index).ok().map(|i| s.rows[i].origin.clone());
        if before.is_some() == after.is_some() && before.as_ref().and_then(Origin::get) == after.as_ref().and_then(Origin::get) {
            return;
        }
        self.changed(Some(sheet));
        self.record(vec![CStep::Rows { sheet, rows: vec![(row, before, after)] }], before_sel);
    }

    /// Deletes the rows of `rows` a filter shows, as one change.
    pub fn delete_visible_rows(&mut self, sheet: usize, rows: std::ops::RangeInclusive<u32>) {
        let out = self.filtered_out(sheet, rows.clone());
        let range = Range { start: CellRef::new(*rows.start(), 0), end: CellRef::new(*rows.end(), 0) };
        let runs = super::filter::visible_runs(range, &out);
        if let [(a, b)] = runs[..] {
            return self.shift_rows(sheet, a, -(i64::from(b - a) + 1));
        }
        if runs.iter().any(|(a, b)| self.splits_pivot(sheet, true, *a, -(i64::from(b - a) + 1))) {
            return;
        }
        self.cancel_cut_on_sheet(sheet);
        // From the bottom, so that those above stay where they are.
        let runs = runs.into_iter().rev().map(|(a, b)| super::Shift { sheet, rows: true, at: a, n: -(i64::from(b - a) + 1), with: 0 });
        let sel = self.sel;
        let Some((mut main, companions)) = self.shift_now_steps(&runs.collect::<Vec<_>>(), true) else { return };
        goes_with(&mut main, companions.len());
        self.changed(None);
        self.record(std::iter::once(main).chain(companions).collect(), sel);
    }

    /// The cells of a range in rows a filter doesn't leave out.
    pub(super) fn visible(&self, sheet: usize, range: Range, mut cells: Vec<CellRef>) -> Vec<CellRef> {
        let out = self.filtered_out(sheet, range.start.row..=range.end.row);
        if !out.is_empty() {
            cells.retain(|c| !out.contains(&c.row));
        }
        cells
    }

    /// Inserts `n` rows above row `at` (or deletes `n` rows from it, for a negative `n`).
    pub fn shift_rows(&mut self, sheet: usize, at: u32, n: i64) {
        if self.splits_pivot(sheet, true, at, n) {
            return;
        }
        if n > 0 {
            let Some(s) = self.sheets().get(sheet) else { return };
            let overflows_row = |idx: u32| idx >= at && i64::from(idx).saturating_add(n) >= i64::from(crate::MAX_ROWS);
            let has_data_overflow = s
                .rows
                .iter()
                .any(|r| overflows_row(r.index) && r.cells.iter().any(|c| !matches!(c.value, Value::Empty) || c.formula.is_some()))
                || s.merges.iter().any(|m| overflows_row(m.end.row));
            if has_data_overflow {
                return;
            }
        }
        self.change_for_shift(sheet, Axis::Row, at, n, |v| {
            v.fold_arrays(sheet);
            v.shift_row_cells(sheet, at, n);
        });
    }

    /// Moves a sheet's own rows for [`Self::shift_rows`].
    fn shift_row_cells(&mut self, sheet: usize, at: u32, n: i64) {
        let Some(s) = self.sheets_mut().get_mut(sheet) else { return };
        // Shared followers keep their formula only on the group's origin. Copy every formula in a
        // group that this shift touches before those origins are cleared, and move references the
        // way inserting or deleting rows does.
        let name = s.name.clone();
        prepare_shift(s, &name, Axis::Row, at, n);
        super::charts::shift_charts(s, true, at, n, |f| adjust_formula(f, &name, Axis::Row, at, n));
        shift_rules(s, &name, true, Axis::Row, at, n);
        super::charts::shift_other_chart_refs(self.sheets_mut(), sheet, |f| adjust_formula(f, &name, Axis::Row, at, n));
        let Some(s) = self.sheets_mut().get_mut(sheet) else { return };
        if n < 0 {
            let end = i64::from(at).saturating_sub(n);
            s.rows.retain(|r| i64::from(r.index) < i64::from(at) || i64::from(r.index) >= end);
        } else if n > 0 {
            s.rows.retain(|r| r.index < at || i64::from(r.index).saturating_add(n) < i64::from(crate::MAX_ROWS));
        }
        for r in &mut s.rows {
            if r.index >= at && (n > 0 || i64::from(r.index) >= i64::from(at).saturating_sub(n)) {
                r.index = i64::from(r.index).saturating_add(n).clamp(0, i64::from(crate::MAX_ROWS - 1)) as u32;
                r.origin = clear_attr(&r.origin, "r");
                for c in &mut r.cells {
                    if c.origin.get().is_some() {
                        c.origin = crate::spill::moved(c, CellRef::new(r.index, c.col));
                    }
                }
            }
        }
        super::outline::fill(s, at, n);
        super::hide::show_new(s, at, n);
        s.merges.retain_mut(|m| {
            let Some((a, b)) = shift_span(m.start.row, m.end.row, at, n, crate::MAX_ROWS) else {
                return false;
            };
            m.start.row = a;
            m.end.row = b;
            m.start != m.end
        });
        // A size someone set grows and shrinks with the rows.
        if let Some((r, c)) = s.size {
            s.size = Some(((r as i64 + n).clamp(1, crate::MAX_ROWS as i64) as u32, c));
        }
        self.shift_filter(sheet, true, at, n);
    }

    /// Inserts `n` columns left of column `at` (or deletes `n` from it, for a negative `n`).
    pub fn shift_cols(&mut self, sheet: usize, at: u32, n: i64) {
        if self.splits_pivot(sheet, false, at, n) {
            return;
        }
        if n > 0 {
            let Some(s) = self.sheets().get(sheet) else { return };
            let overflows_col = |idx: u32| idx >= at && i64::from(idx).saturating_add(n) >= i64::from(crate::MAX_COLS);
            let has_data_overflow = s
                .rows
                .iter()
                .any(|r| r.cells.iter().any(|c| overflows_col(c.col) && (!matches!(c.value, Value::Empty) || c.formula.is_some())))
                || s.merges.iter().any(|m| overflows_col(m.end.col));
            if has_data_overflow {
                return;
            }
        }
        self.change_for_shift(sheet, Axis::Col, at, n, |v| {
            v.fold_arrays(sheet);
            v.shift_col_cells(sheet, at, n);
        });
    }

    /// Whether inserting rows or columns at `at`, or deleting them for less than 0, would change part of a
    /// pivot table, which only the table itself can.
    pub fn splits_pivot(&self, sheet: usize, rows: bool, at: u32, n: i64) -> bool {
        self.with_pivot_areas(sheet, |tables| {
            tables.iter().any(|areas| {
                let line = |c: CellRef| if rows { c.row } else { c.col };
                let first = areas.iter().map(|r| line(r.start)).min().unwrap_or(0);
                let last = areas.iter().map(|r| line(r.end)).max().unwrap_or(0);
                if n >= 0 {
                    return at > first && at <= last;
                }
                let end = i64::from(at) - n - 1;
                let (touches, all) = (at <= last && end >= i64::from(first), at <= first && end >= i64::from(last));
                touches && !all
            })
        })
    }

    /// Whether the workbook has slicers or timelines.
    pub fn has_slicers(&self) -> bool {
        let related = |kind: &str| {
            let pkg = self.doc.package.as_ref()?;
            Some(!pkg.related(&pkg.main_part().ok()?, kind).ok()?.is_empty())
        };
        ["slicerCache", "timelineCache"].into_iter().any(|kind| related(kind) == Some(true))
    }

    /// Whether `range` has some of a pivot table's cells (1) or all of one's and part of none (2), or none (0).
    pub fn pivot_in(&self, sheet: usize, range: Range) -> u8 {
        let all = |r: &Range| range.contains(r.start) && range.contains(r.end);
        self.with_pivot_areas(sheet, |tables| {
            let touched: Vec<&Vec<Range>> = tables.iter().filter(|areas| areas.iter().any(|r| overlaps(r, &range))).collect();
            match touched.as_slice() {
                [] => 0,
                touched if touched.iter().all(|areas| areas.iter().all(all)) => 2,
                _ => 1,
            }
        })
    }

    /// Empties what a sheet's dynamic arrays fill. It looks at every cell, so it's done once before
    /// any number of rows or columns move.
    pub(super) fn fold_arrays(&mut self, sheet: usize) {
        self.sheets_mut().get_mut(sheet).into_iter().for_each(crate::spill::fold);
    }

    /// Moves a sheet's own rows or columns, and nothing that refers to them from elsewhere. The
    /// sheet's arrays are folded before ([`Self::fold_arrays`]).
    pub(super) fn shift_cells(&mut self, sheet: usize, rows: bool, at: u32, n: i64) {
        if rows {
            self.shift_row_cells(sheet, at, n);
        } else {
            self.shift_col_cells(sheet, at, n);
        }
    }

    /// Moves a sheet's own columns for [`Self::shift_cols`].
    fn shift_col_cells(&mut self, sheet: usize, at: u32, n: i64) {
        let unit = crate::widths::CharWidth::of(&self.doc);
        let Some(s) = self.sheets_mut().get_mut(sheet) else { return };
        let name = s.name.clone();
        prepare_shift(s, &name, Axis::Col, at, n);
        super::charts::shift_charts(s, false, at, n, |f| adjust_formula(f, &name, Axis::Col, at, n));
        shift_rules(s, &name, true, Axis::Col, at, n);
        fill_columns(s, unit, at, n);
        super::charts::shift_other_chart_refs(self.sheets_mut(), sheet, |f| adjust_formula(f, &name, Axis::Col, at, n));
        let Some(s) = self.sheets_mut().get_mut(sheet) else { return };
        for r in &mut s.rows {
            if n < 0 {
                let end = i64::from(at).saturating_sub(n);
                r.cells.retain(|c| i64::from(c.col) < i64::from(at) || i64::from(c.col) >= end);
            } else if n > 0 {
                r.cells.retain(|c| c.col < at || i64::from(c.col).saturating_add(n) < i64::from(crate::MAX_COLS));
            }
            for c in &mut r.cells {
                if c.col >= at {
                    c.col = i64::from(c.col).saturating_add(n).clamp(0, i64::from(crate::MAX_COLS - 1)) as u32;
                    if c.origin.get().is_some() {
                        c.origin = crate::spill::moved(c, CellRef::new(r.index, c.col));
                    }
                }
            }
            r.origin = clear_attr(&r.origin, "spans");
        }
        // A row left with nothing goes, as it does when its last cell is taken out (`put_cell`).
        let keep = super::hide::rest_hidden(s);
        s.rows.retain(|r| keep || !r.cells.is_empty() || r.origin.get().is_some());
        s.merges.retain_mut(|m| {
            let Some((a, b)) = shift_span(m.start.col, m.end.col, at, n, crate::MAX_COLS) else {
                return false;
            };
            m.start.col = a;
            m.end.col = b;
            m.start != m.end
        });
        if let Some((r, c)) = s.size {
            s.size = Some((r, (c as i64 + n).clamp(1, crate::MAX_COLS as i64) as u32));
        }
        self.shift_filter(sheet, false, at, n);
    }

    /// Sets how many rows and columns a sheet shows. It never shows fewer than it has in use.
    pub fn set_sheet_size(&mut self, sheet: usize, rows: u32, cols: u32) {
        let size = (rows.clamp(1, crate::MAX_ROWS), cols.clamp(1, crate::MAX_COLS));
        let Some(s) = self.sheets().get(sheet) else { return };
        if s.size == Some(size) {
            return;
        }
        let before_size = s.size;
        let origin = s.origin.clone();
        let before_sel = self.sel;
        self.sheets_mut()[sheet].size = Some(size);
        self.changed(Some(sheet));
        self.record(
            vec![CStep::SheetMeta { sheet, before_origin: origin.clone(), after_origin: origin, before_size, after_size: Some(size) }],
            before_sel,
        );
    }

    /// The cells whose content merging `range` would drop: all with some but the top-left one. None when it
    /// touches merged cells, which [`SheetsView::toggle_merge`] unmerges instead.
    pub fn merge_drops(&self, sheet: usize, range: Range) -> Vec<CellRef> {
        let mut out = Vec::new();
        let Some(s) = self.sheets().get(sheet).filter(|s| !s.merges.iter().any(|m| overlaps(m, &range))) else { return out };
        let start_row = s.rows.partition_point(|r| r.index < range.start.row);
        for r in &s.rows[start_row..] {
            if r.index > range.end.row {
                break;
            }
            let start_col = r.cells.partition_point(|c| c.col < range.start.col);
            for c in &r.cells[start_col..] {
                if c.col > range.end.col {
                    break;
                }
                let at = CellRef::new(r.index, c.col);
                if at != range.start && (!c.value.is_empty() || crate::cell_has_formula(c)) {
                    out.push(at);
                }
            }
        }
        out
    }

    /// What cells hold, whatever their formats show of it: a formula, or the whole value.
    pub fn stored(&self, sheet: usize, cells: &[CellRef]) -> Vec<String> {
        let Some(s) = self.sheets().get(sheet) else { return Vec::new() };
        let mut formulas = crate::SheetFormulas::new(s);
        let mut held = |at: CellRef| {
            let Some(cell) = s.cell(at) else { return String::new() };
            formulas.read(at, cell).map_or_else(|| cell.value.display(), |f| format!("={f}"))
        };
        cells.iter().map(|&at| held(at)).collect()
    }

    /// Merges a range (keeping the top-left value), or unmerges any merge it touches.
    pub fn toggle_merge(&mut self, sheet: usize, range: Range) {
        let Some(s) = self.sheets().get(sheet) else { return };
        let touching: Vec<usize> = s.merges.iter().enumerate().filter(|(_, m)| overlaps(m, &range)).map(|(i, _)| i).collect();
        let before_sel = self.sel;
        if !touching.is_empty() {
            let before = s.merges.clone();
            let s_mut = &mut self.sheets_mut()[sheet];
            for i in touching.into_iter().rev() {
                s_mut.merges.remove(i);
            }
            let after = s_mut.merges.clone();
            self.changed(Some(sheet));
            self.record(vec![CStep::Merges { sheet, before, after }], before_sel);
            return;
        }
        if range.start == range.end {
            return;
        }
        let before = s.merges.clone();
        let to_clear = self.merge_drops(sheet, range);
        let mut steps = Vec::with_capacity(2);
        if !to_clear.is_empty() {
            if let Some(cell_step) = self.cell_changes(sheet, &to_clear, |v, at| {
                if let Some(s) = v.sheets_mut().get_mut(sheet) {
                    let c = s.cell_mut(at);
                    c.value = Value::Empty;
                    c.formula = None;
                    drop_formula_markup(&mut c.origin);
                }
            }) {
                steps.push(cell_step);
            }
        }
        let s_mut = &mut self.sheets_mut()[sheet];
        s_mut.merges.push(range);
        let after = s_mut.merges.clone();
        steps.insert(0, CStep::Merges { sheet, before, after });
        self.changed(Some(sheet));
        self.record(steps, before_sel);
    }

    // ---- sheets ----

    pub fn add_sheet(&mut self) {
        let n = self.sheets().len();
        // What a deleted sheet printed stays with its name, for undo.
        let left = |title: &str| crate::names(&self.doc).iter().any(|n| super::page_setup::is_left(&n.name, &n.formula, title));
        let name = (n + 1..)
            .map(|k| format!("Sheet{k}"))
            .find(|name| !self.sheets().iter().any(|s| s.name.eq_ignore_ascii_case(name)) && !left(name))
            .unwrap();
        let before = self.sel;
        let sheet = Sheet::new(name);
        self.sheets_mut().push(sheet.clone());
        self.sel = SheetSel { sheet: n, ..Default::default() };
        self.changed(None);
        self.record(vec![CStep::InsertSheet { index: n, sheet: Arc::new(sheet) }], before);
    }

    pub fn rename_sheet(&mut self, sheet: usize, name: &str) {
        let name: String = name.chars().filter(|c| !matches!(c, ':' | '\\' | '/' | '?' | '*' | '[' | ']')).take(31).collect();
        let name = name.trim().trim_matches('\'').to_string();
        let lower = name.to_lowercase();
        if name.is_empty()
            || name.eq_ignore_ascii_case("History")
            || self.sheets().iter().enumerate().any(|(i, s)| i != sheet && s.name.to_lowercase() == lower)
        {
            return;
        }
        let Some(old) = self.sheets().get(sheet).map(|s| s.name.clone()) else { return };
        if old == name {
            return;
        }
        self.cancel_cut_on_sheet(sheet);
        let before = self.sel;
        let mut steps = Vec::new();
        let rename = SheetRename { old: &old, new: &name, quoted: quote_sheet(&name) };
        for (i, s) in self.sheets_mut().iter_mut().enumerate() {
            steps.extend(rename_sheet_references(i, s, &rename));
        }
        steps.extend(rename_package_references(&mut self.doc, &rename));
        let same = old.to_lowercase() == lower;
        steps.extend(self.rewrite_names(|n, f| {
            // What a deleted sheet of that name printed isn't what this one does.
            if !same && super::page_setup::is_left(&n.name, f, &name) {
                return "#REF!".into();
            }
            rename.formula(f).unwrap_or_else(|| f.to_string())
        }));
        self.sheets_mut()[sheet].name = name.clone();
        let with = steps.len() as i32;
        steps.insert(0, CStep::RenameSheet { sheet, before: old, after: name, with });
        self.changed(None);
        self.record(steps, before);
    }

    /// Whether a sheet other than `sheet` shows.
    pub(super) fn another_shows(&self, sheet: usize) -> bool {
        self.sheets().iter().enumerate().any(|(i, s)| i != sheet && !s.hidden)
    }

    /// The sheet to open once `sheet` is gone or hidden: the next that shows, or the one before.
    fn next_shown(&self, sheet: usize) -> usize {
        let shows = |i: &usize| !self.sheets()[*i].hidden;
        (sheet..self.sheets().len()).find(shows).or_else(|| (0..sheet).rev().find(shows)).unwrap_or(0)
    }

    /// Deletes a sheet; a workbook keeps at least one that shows.
    pub fn delete_sheet(&mut self, sheet: usize) {
        if sheet >= self.sheets().len() || !self.another_shows(sheet) {
            return;
        }
        self.cancel_cut_on_sheet(sheet);
        let before = self.sel;
        let own = self.drop_names_of(sheet);
        let removed = self.sheets_mut().remove(sheet);
        self.names_follow(&Moved::Removed(sheet));
        let open = if sheet > 0 && !self.sheets()[sheet - 1].hidden { sheet - 1 } else { self.next_shown(sheet) };
        self.sel = SheetSel { sheet: open, ..Default::default() };
        self.changed(None);
        let gone = CStep::RemoveSheet { index: sheet, sheet: Arc::new(removed) };
        self.record(own.into_iter().chain([gone]).collect(), before);
    }

    /// Hides a sheet, or shows a hidden one and opens it. One sheet always shows.
    pub fn hide_sheet(&mut self, sheet: usize, hide: bool) {
        let last = !self.another_shows(sheet);
        let Some(s) = self.sheets_mut().get_mut(sheet) else { return };
        if s.hidden == hide || hide && last {
            return;
        }
        s.hidden = hide;
        let before = self.sel;
        if !hide {
            self.sel = SheetSel { sheet, ..Default::default() };
        } else if self.sel.sheet == sheet {
            let next = self.next_shown(sheet);
            self.sel = SheetSel { sheet: next, ..Default::default() };
        }
        self.changed(None);
        self.record(vec![CStep::HideSheet { sheet, before: !hide, after: hide }], before);
    }

    pub fn move_sheet(&mut self, from: usize, to: usize) {
        let n = self.sheets().len();
        if from >= n || to >= n || from == to {
            return;
        }
        let before = self.sel;
        let s = self.sheets_mut().remove(from);
        self.sheets_mut().insert(to, s);
        self.sel.sheet = to;
        self.changed(None);
        self.names_follow(&Moved::Sheet(from, to));
        self.record(vec![CStep::MoveSheet { from, to }], before);
    }

    // ---- clipboard ----

    fn cut_on_sheet(&self, sheet: usize) -> Option<&PendingCut> {
        self.pending_cut.as_ref().filter(|cut| self.sheets().get(sheet).is_some_and(|s| s.name == cut.sheet))
    }

    pub(super) fn cancel_cut_on_sheet(&mut self, sheet: usize) {
        if self.cut_on_sheet(sheet).is_some() {
            self.pending_cut = None;
        }
    }

    /// A range as displayed TSV, plus spreadsheet data for formulas and cuts. A copy leaves out
    /// the rows a filter hides, as in Excel. A cut takes every row, since it moves the range whole.
    pub fn copy(&self, sheet: usize, range: Range, move_id: Option<&str>) -> (String, Option<ClipboardRange>) {
        let range = clipboard_bounds(self.over_merged(sheet, range));
        let mut out = self.filtered_out(sheet, range.start.row..=range.end.row);
        let mut left_out: Vec<u32> = out.iter().copied().collect();
        left_out.sort_unstable();
        let mut hidden = Vec::new();
        if move_id.is_some() {
            out.clear();
            hidden = std::mem::take(&mut left_out);
        }
        // Where each row goes once the rows left out are closed up.
        let closed = |row: u32| row - left_out.partition_point(|&r| r < row) as u32;
        // A CSV file's fields go as they're written, so pasting one keeps `4,250.00`.
        let csv = self.kind == office_core::model::Kind::Csv;
        let excel = crate::excel(&self.doc);
        let date_system = excel.map(|x| x.date_system).unwrap_or_default();
        let mut has_formula = false;
        let mut formats: Vec<crate::CellFormat> = Vec::new();
        let mut known: HashMap<u32, usize> = HashMap::new();
        let mut format_index = |style: u32, formats: &mut Vec<crate::CellFormat>| {
            *known.entry(style).or_insert_with(|| {
                formats.push(excel.map(|x| x.styles.format(style)).unwrap_or_default());
                formats.len() - 1
            })
        };
        let shown = range.rows() - left_out.len() as u32;
        if shown == 0 {
            return (String::new(), None);
        }
        let mut copied: Vec<(u32, Vec<ClipboardEntry>)> = Vec::new();
        let mut text = String::new();
        let rows = self.sheets().get(sheet).map_or(&[][..], |s| &s.rows);
        let mut reader = self.sheets().get(sheet).map(crate::SheetFormulas::new);
        // Cells that aren't there still show their column's or row's format.
        let s = self.sheets().get(sheet);
        let small = u64::from(range.rows()) * u64::from(range.cols()) <= MAX_TILED;
        let columns: Vec<_> = s.filter(|_| small && !csv).into_iter().flat_map(super::lines::column_styles).collect();
        let mut next = rows[rows.partition_point(|r| r.index < range.start.row)..].iter().peekable();
        for r in range.start.row..=range.end.row {
            let row = next.next_if(|row| row.index == r);
            if out.contains(&r) {
                continue;
            }
            let mut entries = Vec::new();
            let mut col = range.start.col;
            let cells = row.map_or(&[][..], |row| &row.cells);
            for cell in cells[cells.partition_point(|c| c.col < col)..].iter().take_while(|c| c.col <= range.end.col) {
                // Copied with its formula, what an array fills is made again where that goes.
                let remade = cell.spilled.yes() && {
                    let anchor = self.calc.as_ref().and_then(|c| c.arrays.children.get(&(sheet, r, cell.col)));
                    anchor.is_some_and(|&(_, r, c)| range.contains(CellRef::new(r, c)) && !out.contains(&r))
                };
                let style = cell.style.unwrap_or(0);
                let format = format_index(style, &mut formats);
                if !cell.value.is_empty() {
                    text.extend(std::iter::repeat_n('\t', (cell.col - col) as usize));
                    col = cell.col;
                    text.push_str(&crate::numfmt::format(&cell.value, &formats[format].number_format, date_system).text);
                }
                let held = match reader.as_mut().and_then(|f| f.read(CellRef::new(r, cell.col), cell)) {
                    // For pasting values: with the formula, it makes this one again.
                    Some(_) if self.hides_formula(sheet, CellRef::new(r, cell.col)) => ClipboardCell::Value(cell.value.clone()),
                    None if remade => ClipboardCell::Formula { formula: String::new(), value: cell.value.clone(), row: None },
                    Some(formula) => {
                        has_formula = true;
                        let formula = self.typed_formula(sheet, CellRef::new(r, cell.col), formula);
                        ClipboardCell::Formula { formula, value: cell.value.clone(), row: (closed(r) != r).then_some(r) }
                    }
                    None if cell.value.is_empty() && style == 0 => continue,
                    None => ClipboardCell::Value(cell.value.clone()),
                };
                entries.push(ClipboardEntry(cell.col, format, held));
            }
            text.extend(std::iter::repeat_n('\t', (range.end.col - col) as usize));
            text.push('\n');
            let own = row.filter(|_| small && !csv).and_then(|row| super::lines::row_style(&row.origin));
            if own.is_some() || !columns.is_empty() {
                for c in range.start.col..=range.end.col {
                    let style = own.or_else(|| columns.iter().find(|s| (s.0..=s.1).contains(&c)).map(|s| s.2)).unwrap_or(0);
                    if style != 0 && cells.binary_search_by_key(&c, |cell| cell.col).is_err() {
                        entries.push(ClipboardEntry(c, format_index(style, &mut formats), ClipboardCell::Value(Value::Empty)));
                    }
                }
                entries.sort_unstable_by_key(|e| e.0);
            }
            if !entries.is_empty() {
                copied.push((closed(r), entries));
            }
        }
        let carried = if csv { Vec::new() } else { self.carried(sheet, range, &out, &closed) };
        let merges = self.sheets().get(sheet).map_or(&[][..], |s| &s.merges).iter().filter(|m| within(m, range) == Some(**m));
        let merges = merges.filter_map(|m| {
            let mut rows = (m.start.row..=m.end.row).filter(|r| !out.contains(r));
            let first = rows.next()?;
            let last = rows.next_back().unwrap_or(first);
            let m = Range { start: CellRef::new(closed(first), m.start.col), end: CellRef::new(closed(last), m.end.col) };
            (m.start != m.end).then_some(m)
        });
        let clipboard = (!csv || has_formula || move_id.is_some()).then(|| ClipboardRange {
            source: Range { end: CellRef::new(range.start.row + shown - 1, range.end.col), ..range },
            cut: move_id.is_some(),
            move_id: move_id.map(str::to_string),
            hidden,
            date_1904: date_system == DateSystem::From1904,
            rows: copied,
            formats,
            styled: !csv,
            pictures: self.carried_pictures(&carried),
            folder: self.folder.clone().filter(|_| super::links::any_beside(&carried)),
            merges: merges.collect(),
            carried,
        });
        (text, clipboard)
    }

    /// Clear the cut cells and remember which clipboard item can retarget this workbook.
    pub fn cut(&mut self, sheet: usize, range: Range, move_id: String) {
        let source = clipboard_bounds(self.over_merged(sheet, range));
        let Some(s) = self.sheets().get(sheet) else { return };
        let sheet_name = s.name.clone();
        let gapped = self.gapped(sheet, source, &move_id);
        let mut cells = existing_cells(Some(s), source);
        let formulas = move_formula_edits(s, Some(source), None);
        cells.extend(formulas.keys().copied());
        self.change_cells(sheet, &cells, |v, at| {
            if let Some(formula) = formulas.get(&at) {
                rewrite_formula(v.sheets_mut()[sheet].cell_mut(at), formula.clone());
            } else {
                v.clear_cell(sheet, at);
            }
        });
        self.pending_cut = Some(PendingCut { id: move_id, sheet: sheet_name, source });
        self.gapped_cut = gapped;
    }

    /// Pastes a range at `at`. A single cell fills the selection, and a block repeats over one
    /// that's a whole number of blocks.
    pub fn paste(&mut self, sheet: usize, at: Range, text: &str, clipboard: Option<ClipboardRange>) {
        self.paste_as(sheet, at, text, clipboard, PasteKind::All);
    }

    /// [`Self::paste`], of what `kind` says. Gives the id of a cut from another workbook whose links and comments
    /// are here now ([`Self::cut_went`]).
    pub fn paste_as(&mut self, sheet: usize, at: Range, text: &str, clipboard: Option<ClipboardRange>, kind: PasteKind) -> Option<String> {
        let at = self.in_use(sheet, at);
        if let Some(clipboard) = clipboard {
            return self.paste_clipboard(sheet, at, clipboard, kind);
        }
        let rows: Vec<Vec<&str>> =
            text.trim_end_matches(['\n', '\r']).split('\n').map(|l| l.trim_end_matches('\r').split('\t').collect()).collect();
        let single = rows.len() == 1 && rows[0].len() == 1;
        let landing = if single { Some(Landing::default()) } else { self.text_landing(sheet, at.start, text) }?;
        let cells = if single {
            self.visible(sheet, at, all_cells(at, 20_000))
        } else {
            rows.iter()
                .enumerate()
                .map(|(r, row)| (landing.row(at.start.row + r as u32), row))
                .flat_map(|(r, row)| (0..row.len()).map(move |c| CellRef::new(r, at.start.col + c as u32)))
                .collect()
        };
        let new = self.change_cells(sheet, &cells, |v, dest| {
            let (r, c) = if single { (0, 0) } else { (landing.counted(dest.row) - at.start.row, dest.col - at.start.col) };
            v.put_input(sheet, dest, rows[r as usize][c as usize]);
        });
        if kind == PasteKind::All && self.takes_links(sheet) {
            self.link_typed(sheet, &cells);
        }
        self.grow_tables(sheet, &new, false);
        None
    }

    /// The cut that a paste of its cells moves to where it goes.
    pub(super) fn moving(&self, clipboard: &ClipboardRange, kind: PasteKind) -> Option<&PendingCut> {
        let cut = self.pending_cut.as_ref().filter(|_| kind != PasteKind::Values && clipboard.cut)?;
        (clipboard.move_id.as_deref() == Some(cut.id.as_str()) && clipboard.source == cut.source).then_some(cut)
    }

    fn paste_clipboard(&mut self, sheet: usize, at: Range, mut clipboard: ClipboardRange, kind: PasteKind) -> Option<String> {
        let source = clipboard.source;
        // A protected sheet keeps its formats, and with them which cells are locked.
        let values = kind == PasteKind::Values;
        let plain = self.protection(sheet).is_some();
        let end = CellRef::new(
            at.start.row.saturating_add(source.end.row - source.start.row),
            at.start.col.saturating_add(source.end.col - source.start.col),
        );
        // The formats go too: every cell the block covers takes the copied one's, plain ones as well.
        let styled = clipboard.styled && !values && !plain && self.kind != office_core::model::Kind::Csv;
        let new_styles: Vec<u32> = if styled {
            let styles = &mut crate::excel_mut(&mut self.doc).styles;
            clipboard.formats.iter().map(|f| styles.add(f)).collect()
        } else {
            Vec::new()
        };
        // Merged cells are picked by their first, and are taken apart unless the copied ones are merged too.
        let at = if styled { self.over_merged(sheet, at) } else { at };
        let mut carried = if styled { super::carried::read(&clipboard.carried) } else { Vec::new() };
        if let Some(from) = clipboard.folder.as_deref() {
            super::links::bring_beside(&mut carried, from, self.folder.as_deref());
        }
        carried.retain(|(_, on, _)| on.iter().all(|r| within(r, source) == Some(*r)));
        let held = (clipboard.rows.iter().map(|r| r.1.len()).sum::<usize>() + carried.len()).max(1);
        let local_cut = self.moving(&clipboard, kind);
        if local_cut.is_some() && (end.row > 1_048_575 || end.col > 16_383 || sheet >= self.sheets().len()) {
            return None;
        }
        // From here to where the cells are, rows count as if a filter hid none.
        let landing = self.clipboard_landing(sheet, at.start, &clipboard, kind)?;
        let shown = (landing.counted(at.end.row + 1) - at.start.row).max(1);
        // How many times the block goes down and across: once, unless the selection is a whole
        // number of blocks.
        let times = |cells: u32, block: u32| if cells.is_multiple_of(block) { Some(cells / block) } else { (cells == 1).then_some(1) };
        let (down, across) = match (times(shown, source.rows()), times(at.cols(), source.cols())) {
            (Some(d), Some(a)) if !clipboard.cut && u64::from(d) * u64::from(a) * held as u64 <= MAX_TILED => (d, a),
            _ => (1, 1),
        };
        let tiled = Range {
            start: at.start,
            end: CellRef::new(
                end.row.saturating_add((down - 1).saturating_mul(source.rows())).min(landing.last()),
                end.col.saturating_add((across - 1).saturating_mul(source.cols())).min(crate::MAX_COLS - 1),
            ),
        };
        let destination = Range { start: at.start, end };
        let moved = local_cut
            .and_then(|cut| Some(MovedRange { source, from_sheet: &cut.sheet, to: at.start, to_sheet: &self.sheets().get(sheet)?.name }));
        let single = source.start == source.end && moved.is_none();
        clipboard.rows.retain(|(row, _)| (source.start.row..=source.end.row).contains(row));
        for (_, entries) in &mut clipboard.rows {
            entries.retain(|e| (source.start.col..=source.end.col).contains(&e.0));
            let Some(m) = &moved else { continue };
            for ClipboardEntry(_, _, cell) in entries {
                if let ClipboardCell::Formula { formula, .. } = cell {
                    if let Some(next) = m.rewrite(formula, m.from_sheet, m.to_sheet) {
                        *formula = next;
                    }
                }
            }
        }
        let clipboard = clipboard;
        // The copied cell that goes to `dest`, and where it was.
        let copied = |dest: CellRef| {
            let src = CellRef::new(
                source.start.row + (landing.counted(dest.row) - at.start.row) % source.rows(),
                source.start.col + (dest.col - at.start.col) % source.cols(),
            );
            let row = clipboard.rows.binary_search_by_key(&src.row, |r| r.0).ok()?;
            let entries = &clipboard.rows[row].1;
            let i = entries.binary_search_by_key(&src.col, |e| e.0).ok()?;
            Some((src, &entries[i]))
        };
        let cells = if single {
            self.visible(sheet, at, all_cells(at, 20_000))
        } else {
            let there = Range { end: CellRef::new(landing.row(tiled.end.row), tiled.end.col), ..tiled };
            let mut cells = existing_cells(self.sheets().get(sheet), there);
            cells.retain(|c| !landing.hides(c.row));
            for (r, c) in (0..down).flat_map(|r| (0..across).map(move |c| (r, c))) {
                let (row, col) = (at.start.row + r * source.rows(), at.start.col + c * source.cols());
                let copies = clipboard.rows.iter().flat_map(|(r, entries)| entries.iter().map(move |e| (*r, e.0)));
                let to = copies.map(|(r, c)| CellRef::new(row + (r - source.start.row), col + (c - source.start.col)));
                cells.extend(to.filter(|&c| tiled.contains(c)).map(|c| CellRef::new(landing.row(c.row), c.col)));
            }
            cells.sort_unstable();
            cells.dedup();
            cells
        };
        let dependents = moved.as_ref().map(|m| {
            self.sheets()
                .iter()
                .enumerate()
                .map(|(i, s)| move_formula_edits(s, (i == sheet).then_some(destination), Some(m)))
                .collect::<Vec<_>>()
        });
        // Charts go on plotting the cells that moved.
        let mut charts = Vec::new();
        for (i, s) in self.sheets().iter().enumerate() {
            let refs = s.charts.iter().enumerate().flat_map(|(chart, c)| c.refs().enumerate().map(move |(place, f)| (chart, place, f)));
            let to = |f: &str| moved.as_ref()?.rewrite(f, &s.name, &s.name);
            let moves: Vec<RefMove> =
                refs.filter_map(|(chart, place, f)| Some(RefMove { chart, place, from: f.to_string(), to: to(f)? })).collect();
            if !moves.is_empty() {
                charts.push(CStep::ChartRefs { sheet: i, moves });
            }
        }
        // So do names, rules and links.
        let from = moved.as_ref().and_then(|m| self.sheets().iter().position(|s| s.name == m.from_sheet));
        let (names, rules) = match (&moved, from) {
            (Some(m), Some(from)) => (self.names_following(m), self.rules_following(m, from, sheet)),
            _ => Default::default(),
        };
        let keep_cut_formula_text = moved.is_some() || (clipboard.cut && clipboard.move_id.is_none());
        let from_dates = if clipboard.date_1904 { DateSystem::From1904 } else { DateSystem::From1900 };
        let to_dates = crate::excel(&self.doc).map(|x| x.date_system).unwrap_or_default();
        let csv = self.kind == office_core::model::Kind::Csv;
        let paste = |v: &mut SheetsView, dest| {
            // What an array filled is made again by the array, so that's as if it was empty.
            let remade = |held: &ClipboardCell| matches!(held, ClipboardCell::Formula { formula, .. } if formula.is_empty()) && !values;
            let there = copied(dest);
            let gone = there.as_ref().is_some_and(|(_, ClipboardEntry(_, format, held))| {
                remade(held) && new_styles.get(*format).is_none_or(|&style| !styled || style == 0)
            });
            if gone && v.sheets().get(sheet).is_none_or(|s| s.cell(dest).is_none()) {
                return;
            }
            let Some((src, ClipboardEntry(_, format, held))) = there.filter(|_| !gone) else {
                v.put_input(sheet, dest, "");
                if styled {
                    v.sheets_mut()[sheet].cell_mut(dest).style = None;
                }
                return;
            };
            let code = clipboard.formats.get(*format).map_or("General", |f| f.number_format.as_str());
            let (value, formula) = match held {
                ClipboardCell::Formula { formula, .. } if !values && formula.is_empty() => (Value::Empty, None),
                ClipboardCell::Formula { formula, row, .. } if !values => {
                    let from = CellRef::new(row.unwrap_or(src.row), src.col);
                    let (rows, cols) = (i64::from(dest.row) - i64::from(from.row), i64::from(dest.col) - i64::from(from.col));
                    let text = if keep_cut_formula_text { None } else { crate::formula::shift(formula, rows, cols).ok() };
                    (Value::Empty, Some(text.unwrap_or_else(|| formula.clone())))
                }
                // A CSV file holds what the cell showed.
                ClipboardCell::Value(value) if csv && !clipboard.cut => {
                    return v.put_input(sheet, dest, &crate::numfmt::format(value, code, from_dates).text);
                }
                ClipboardCell::Formula { value, .. } | ClipboardCell::Value(value) => match value {
                    Value::Number(n) if from_dates != to_dates && crate::numfmt::has_calendar_date(code, *n) => {
                        let day = crate::dates::from_serial(n.trunc(), from_dates);
                        (Value::Number(day.map_or(*n, |day| crate::dates::to_serial(day, to_dates) + n.fract())), None)
                    }
                    _ => (value.clone(), None),
                },
            };
            let is_value = formula.is_none() && !values;
            let (formula, origin) =
                formula.map(|f| v.settled(sheet, dest, f)).map_or_else(Default::default, |(f, origin)| (Some(Box::new(f)), origin));
            let Some(s) = v.sheets_mut().get_mut(sheet) else { return };
            let cell = if styled { s.cell_mut(dest) } else { new_cell(s, dest) };
            cell.value = value;
            cell.formula = formula;
            cell.origin = origin;
            cell.spilled = Spilled::No;
            if styled {
                cell.style = new_styles.get(*format).copied().filter(|&style| style != 0);
            } else if is_value && code != "General" {
                // A date from a workbook shows as one in a CSV file's cell.
                v.set_general_format(sheet, dest, Some(code));
            }
        };
        let last = cells.last().map_or(at.start.row, |c| c.row);
        let parts =
            if single { self.visible_parts(sheet, Range { end: CellRef::new(last, at.end.col), ..at }) } else { landing.parts(tiled) };
        let tiles: Vec<(u32, u32)> = (0..down).flat_map(|r| (0..across).map(move |c| (r, c))).collect();
        let there = |on: &Range, &(r, c): &(u32, u32)| {
            let (row, col) = (at.start.row + r * source.rows(), at.start.col + c * source.cols());
            let to = |c: CellRef| CellRef::new(row + (c.row - source.start.row), col + (c.col - source.start.col));
            let there = Range { start: to(on.start), end: to(on.end) };
            within(&there, tiled).filter(|t| *t == there || !clipboard.merges.contains(on))
        };
        let merges = clipboard.merges.iter().filter(|m| within(m, source) == Some(**m));
        // One that hidden rows would split isn't made: it would take in their cells.
        let merges = merges.flat_map(|m| tiles.iter().filter_map(|tile| landing.whole(there(m, tile)?)));
        let merges = merges.take(MAX_TILED as usize).collect();
        let merges = if styled { self.can_merge(sheet, merges) } else { Vec::new() };
        let Some(dependents) = dependents else {
            self.begin_group();
            let before = self.sel;
            if let Some(step) = styled.then(|| self.merge_instead(sheet, &parts, merges)).flatten() {
                self.changed(Some(sheet));
                self.record_step(step, before);
            }
            let new = self.change_cells(sheet, &cells, paste);
            let mut came = false;
            if styled {
                self.take_pictures(&clipboard.pictures, &mut carried);
                let (sparks, carried): (Vec<_>, Vec<_>) = carried.iter().partition(|c| c.0 == Place::Spark);
                let mut put = Vec::new();
                for (place, on, e) in carried.iter().copied() {
                    let on: Vec<Range> = match place {
                        Place::Comment if single => cells.iter().map(|&c| Range { start: c, end: c }).collect(),
                        _ if single => parts.clone(),
                        _ => {
                            let on = tiles.iter().flat_map(|tile| on.iter().filter_map(move |on| there(on, tile)));
                            on.flat_map(|on| landing.parts(on)).collect()
                        }
                    };
                    match place {
                        // Each cell has its own, and a rule can be on many at once.
                        Place::Comment | Place::Link => put.extend(on.into_iter().map(|on| (*place, vec![on], e))),
                        _ if !on.is_empty() => put.push((*place, on, e)),
                        _ => {}
                    }
                }
                came = put.len() >= carried.len();
                came &= self.carry(sheet, &parts, &PLACES, &put);
                let sparks: Vec<&Element> = sparks.iter().map(|s| &s.2).collect();
                let to = |c: CellRef| -> Vec<CellRef> {
                    let on = Range { start: c, end: c };
                    if !source.contains(c) {
                        return Vec::new();
                    }
                    if single {
                        cells.clone()
                    } else {
                        let to = tiles.iter().filter_map(|tile| there(&on, tile));
                        to.map(|r| CellRef::new(landing.row(r.start.row), r.start.col)).collect()
                    }
                };
                let (rules, all) = self.sparks_instead(sheet, &parts, &sparks, &to);
                came &= all;
                if !rules.is_empty() {
                    let step = self.followed(&[], &rules);
                    self.changed(Some(sheet));
                    self.record_step(step, before);
                }
            }
            self.end_group();
            self.grow_tables(sheet, &new, false);
            return clipboard.move_id.filter(|_| came);
        };
        self.pending_cut = None;
        let before = self.sel;
        let source_sheet = from.unwrap_or(sheet);
        // Cut cells take their merging and formats with them.
        let mut steps = Vec::new();
        if styled {
            if source_sheet != sheet {
                steps.extend(self.merge_instead(source_sheet, &[source], Vec::new()));
                steps.extend(self.merge_instead(sheet, &[destination], merges));
            } else {
                steps.extend(self.merge_instead(sheet, &[source, destination], merges));
            }
        }
        steps.extend(self.cell_changes(sheet, &cells, paste));
        if styled {
            steps.extend(self.plain_cells(source_sheet, source, (source_sheet == sheet).then_some(destination)));
        }
        for (sheet, edits) in dependents.into_iter().enumerate() {
            let mut cells: Vec<_> = edits.keys().copied().collect();
            cells.sort_unstable();
            steps.extend(self.cell_changes(sheet, &cells, |v, at| {
                rewrite_formula(v.sheets_mut()[sheet].cell_mut(at), edits[&at].clone());
            }));
        }
        for step in charts {
            self.apply(&step, false);
            steps.push(step);
        }
        if !names.is_empty() || !rules.is_empty() {
            let step = self.followed(&names, &rules);
            steps.push(step);
        }
        if !steps.is_empty() {
            let new: Vec<CellRef> = steps.iter().flat_map(|step| filled(step, sheet)).collect();
            self.changed(None);
            self.record(steps, before);
            self.grow_tables(sheet, &new, false);
        }
        None
    }

    // ---- find and replace ----

    /// Replaces `query` (any case) with `by` in the given cells' values (not formulas).
    /// Returns how many cells were actually changed.
    pub fn replace(&mut self, matches: &[(usize, CellRef)], query: &str, by: &str) -> usize {
        let mut by_sheet: std::collections::BTreeMap<usize, Vec<CellRef>> = Default::default();
        for (s, c) in matches {
            by_sheet.entry(*s).or_default().push(*c);
        }
        let mut replaced = 0usize;
        self.history.begin_group(self.sel);
        for (sheet, mut cells) in by_sheet {
            let Some(s) = self.sheets().get(sheet) else { continue };
            // Resolve shared followers before borrowing the sheet for edits.
            let mut reader = crate::SheetFormulas::new(s);
            cells.retain(|&at| s.cell(at).and_then(|c| reader.read_cow(at, c)).is_none());
            // A pivot table's cells are only what it works out.
            self.with_pivot_areas(sheet, |pivots| {
                cells.retain(|&at| !pivots.iter().flatten().any(|r| r.contains(at)));
            });
            self.keep_open(sheet, &mut cells);
            self.change_cells(sheet, &cells, |v, at| {
                // An earlier match at this address may have written a formula.
                if v.sheets()[sheet].cell(at).is_some_and(|c| c.formula.is_some()) {
                    return;
                }
                let text = v.cell_info(sheet, at).input;
                let (next, any) = office_engine::text::replace_ci(&text, query, by);
                if any && next != text {
                    v.put_input(sheet, at, &next);
                    replaced += 1;
                }
            });
        }
        self.history.end_group();
        replaced
    }
}

#[derive(Default)]
struct CalcPlan {
    full: bool,
    incremental: bool,
    changed_cells: Vec<crate::CellKey>,
}

/// A change's steps without the results that came of it, which each copy works out for itself.
fn shareable(steps: &[CStep]) -> impl DoubleEndedIterator<Item = &CStep> {
    steps.iter().filter(|s| !matches!(s, CStep::Results(_)))
}

/// Whether a recorded step can change what a formula comes to: a cell's value or formula (a
/// cell's origin can carry the markup of a shared formula the `formula` field doesn't hold), a
/// sheet's name or tables, or the sheets, defined names and imported parts the formulas read.
/// Steps that only change presentation (styles, number formats, column widths, row heights, a
/// sheet's shown size, merges, charts, or tab order) leave every calculated value as it was, so
/// the workbook isn't worked out again.
/// See [`SheetsView::moved_outside`].
#[derive(Default)]
pub(super) struct Outside {
    /// Other sheets' cells, whose formulas refer to it.
    pub cells: Vec<(usize, CellRef)>,
    /// Other sheets' charts or rules do, or a table of its own would go.
    pub rules: bool,
    pub names: bool,
    /// Tables' parts.
    pub parts: Vec<String>,
}

/// The first cell a step changed, and its sheet.
fn first_cell(step: &CStep) -> Option<(usize, (u32, u32))> {
    match step {
        CStep::Cells { sheet, cells } => cells.first().map(|c| (*sheet, (c.0.row, c.0.col))),
        _ => None,
    }
}

fn step_changes_values(step: &CStep) -> bool {
    match step {
        CStep::Cells { cells, .. } => cells.iter().any(|(_, old, new)| cell_changes_values(old.as_ref(), new.as_ref())),
        CStep::Sheet { before, after, .. } => sheet_changes_values(before, after),
        CStep::InsertSheet { .. }
        | CStep::RemoveSheet { .. }
        | CStep::RenameSheet { .. }
        | CStep::Book { .. }
        | CStep::Names { .. }
        | CStep::Part { .. } => true,
        CStep::Follow { names, .. } => !names.is_empty(),
        CStep::SheetMeta { .. }
        | CStep::Rows { .. }
        | CStep::Merges { .. }
        | CStep::MoveSheet { .. }
        | CStep::HideSheet { .. }
        | CStep::Results(_)
        | CStep::Grow(_)
        | CStep::ChartRefs { .. }
        | CStep::Shapes { .. }
        | CStep::Charts { .. } => false,
    }
}

pub(super) fn cell_changes_values(old: Option<&SheetCell>, new: Option<&SheetCell>) -> bool {
    match (old, new) {
        (Some(a), Some(b)) => a.value != b.value || a.formula != b.formula || a.origin.id() != b.origin.id(),
        // A cell added or removed, even an empty one, can move the used range that whole-column
        // and whole-row references (A:A) read.
        (None, None) => false,
        _ => true,
    }
}

fn table_parts(s: &Sheet) -> Option<&Element> {
    s.origin.get()?.child(ns::X, "tableParts")
}

fn sheet_changes_values(before: &Sheet, after: &Sheet) -> bool {
    if before.name != after.name || before.part != after.part || before.merges != after.merges || table_parts(before) != table_parts(after)
    {
        return true;
    }
    // Rows and their cells are in (row, column) order on both sides. A cell only one side has
    // has to read as empty; one they share has to hold the same value, formula and origin.
    let mut a = before.rows.iter().flat_map(|r| r.cells.iter().map(move |c| (r.index, c))).peekable();
    let mut b = after.rows.iter().flat_map(|r| r.cells.iter().map(move |c| (r.index, c))).peekable();
    loop {
        let (old, new) = match (a.peek(), b.peek()) {
            (Some(&(ra, ca)), Some(&(rb, cb))) => match (ra, ca.col).cmp(&(rb, cb.col)) {
                std::cmp::Ordering::Equal => (a.next().map(|x| x.1), b.next().map(|x| x.1)),
                std::cmp::Ordering::Less => (a.next().map(|x| x.1), None),
                std::cmp::Ordering::Greater => (None, b.next().map(|x| x.1)),
            },
            (Some(_), None) => (a.next().map(|x| x.1), None),
            (None, Some(_)) => (None, b.next().map(|x| x.1)),
            (None, None) => return false,
        };
        if cell_changes_values(old, new) {
            return true;
        }
    }
}

pub(super) type CellChange = (CellRef, Option<SheetCell>, Option<SheetCell>);

/// Replay in row order. For repeated addresses the last target wins, as in sequential replay.
pub(super) fn put_cells_batch(s: &mut Sheet, cells: &[CellChange], undo: bool) {
    if let [(at, old, new)] = cells {
        return put_cell(s, *at, if undo { old } else { new }.clone());
    }
    let mut edits: Vec<_> = cells.iter().map(|(at, old, new)| (*at, if undo { old } else { new })).collect();
    if !edits.is_sorted_by_key(|e| e.0) {
        edits.sort_by_key(|e| e.0);
    }
    let rows = edits.chunk_by(|a, b| a.0.row == b.0.row).map(|row| (row[0].0.row, row));
    // An empty row is only there to show.
    let rest = super::hide::rest_hidden(s);
    patch_sorted(
        &mut s.rows,
        |row| row.index,
        rows,
        |index, changes, row| {
            let keep = rest && row.is_some();
            let mut row = row.unwrap_or_else(|| SheetRow { index, ..Default::default() });
            let columns = changes.chunk_by(|a, b| a.0.col == b.0.col).map(|col| (col[0].0.col, col.last().unwrap().1));
            patch_sorted(&mut row.cells, |c| c.col, columns, |_, target, _| target.clone());
            (keep || !row.cells.is_empty() || row.origin.get().is_some()).then_some(row)
        },
    );
}

/// Apply one change per key in increasing order. Compact deletions once, and append
/// new entries beyond the original slice so inserts never shift the remaining entries.
fn patch_sorted<T: Default, C>(
    items: &mut Vec<T>,
    key: impl Fn(&T) -> u32,
    changes: impl Iterator<Item = (u32, C)>,
    mut apply: impl FnMut(u32, C, Option<T>) -> Option<T>,
) {
    let end = items.len();
    let mut read = 0;
    let mut write = 0;
    let mut reorder = false;
    for (k, change) in changes {
        // Skip unchanged spans by binary search until a deletion leaves a gap.
        if read == write && read < end && key(&items[read]) < k {
            read += items[read..end].partition_point(|item| key(item) < k);
            write = read;
        }
        while read < end && key(&items[read]) < k {
            items.swap(read, write);
            read += 1;
            write += 1;
        }
        if read < end && key(&items[read]) == k {
            let old = std::mem::take(&mut items[read]);
            if let Some(new) = apply(k, change, Some(old)) {
                items[write] = new;
                write += 1;
            }
            read += 1;
        } else if let Some(new) = apply(k, change, None) {
            reorder |= read < end;
            items.push(new);
        }
    }
    items.drain(write..read);
    if reorder {
        items.sort_unstable_by_key(key);
    }
}

/// Says how many of the steps after one that inserts or deletes rows go with it.
pub(super) fn goes_with(main: &mut CStep, n: usize) {
    if let CStep::Book { shift, moved, .. } = main {
        let first = moved.iter_mut().flatten().next();
        shift.iter_mut().chain(first).for_each(|s| s.with = n as i32);
    }
}

/// Puts a cell back as it was (or removes it).
pub(crate) fn put_cell(s: &mut Sheet, at: CellRef, cell: Option<SheetCell>) {
    match cell {
        Some(c) => *s.cell_mut(at) = c,
        None => {
            if let Ok(i) = s.rows.binary_search_by_key(&at.row, |r| r.index) {
                s.rows[i].cells.retain(|c| c.col != at.col);
                // A row made for the cell goes with it, so taking a change back leaves the sheet
                // as it was. A row read from the file keeps its markup (its height).
                if s.rows[i].cells.is_empty() && s.rows[i].origin.get().is_none() && !super::hide::rest_hidden(s) {
                    s.rows.remove(i);
                }
            }
        }
    }
}

/// Restores one row's XML origin (creating the row if needed, or removing it when `target` is
/// `None` and the row holds no cells).
pub(crate) fn apply_row_origin(s: &mut Sheet, row: u32, target: Option<&Origin>) {
    match target {
        Some(origin) => {
            let i = match s.rows.binary_search_by_key(&row, |r| r.index) {
                Ok(i) => i,
                Err(i) => {
                    s.rows.insert(i, SheetRow { index: row, ..Default::default() });
                    i
                }
            };
            s.rows[i].origin = origin.clone();
        }
        None => {
            if let Ok(i) = s.rows.binary_search_by_key(&row, |r| r.index) {
                if s.rows[i].cells.is_empty() {
                    s.rows.remove(i);
                } else {
                    s.rows[i].origin = Origin::default();
                }
            }
        }
    }
}

/// [`apply_row_origin`] for many rows at once.
pub(super) fn put_rows(s: &mut Sheet, rows: &[super::RowChange], undo: bool) {
    let targets = rows.iter().map(|(row, was, is)| (*row, if undo { was } else { is }));
    // One that goes but has someone else's cells stays, as hidden as it was without being mentioned.
    let hidden = super::hide::rest_hidden(s).then(|| Origin::new(Element::new(ns::X, "row").with_attr("", "hidden", "1")));
    patch_sorted(
        &mut s.rows,
        |row| row.index,
        targets,
        |index, target, row| {
            let mut row = row.or_else(|| target.is_some().then(|| SheetRow { index, ..Default::default() }))?;
            row.origin = target.clone().or_else(|| hidden.clone()).unwrap_or_default();
            (target.is_some() || !row.cells.is_empty()).then_some(row)
        },
    );
}

/// The cell at `at`, made with its row's or column's format if it isn't there, as typing in
/// Excel makes it.
pub(crate) fn new_cell(s: &mut Sheet, at: CellRef) -> &mut SheetCell {
    let style = if s.cell(at).is_some() { None } else { Some(super::lines::style_at(s, at)).filter(|&i| i != 0) };
    let cell = s.cell_mut(at);
    cell.style = style.or(cell.style);
    cell
}

/// The most cells a repeated paste fills.
pub(super) const MAX_TILED: u64 = 200_000;

fn clipboard_bounds(mut range: Range) -> Range {
    range.end.row = range.end.row.min(range.start.row.saturating_add(100_000));
    range
}

/// Keep shared followers independent if their group is split or any member is rewritten.
pub(super) fn move_formula_edits(sheet: &Sheet, replaced: Option<Range>, moved: Option<&MovedRange>) -> HashMap<CellRef, String> {
    let mut group_edits = HashSet::new();
    let mut formulas = crate::SheetFormulas::new(sheet);
    let mut edits = HashMap::new();
    let cells = || sheet.rows.iter().flat_map(|r| r.cells.iter().map(|c| (CellRef::new(r.index, c.col), c)));
    for (at, cell) in cells() {
        if replaced.is_some_and(|r| r.contains(at)) {
            if let Some((group, _)) = crate::shared(&cell.origin) {
                group_edits.insert(group);
            }
        } else if let Some(m) = moved {
            if let Some(next) = formulas.read(at, cell).and_then(|f| m.rewrite(&f, &sheet.name, &sheet.name)) {
                edits.insert(at, next);
                if let Some((group, _)) = crate::shared(&cell.origin) {
                    group_edits.insert(group);
                }
            }
        }
    }
    if !group_edits.is_empty() {
        for (at, cell) in cells() {
            if !replaced.is_some_and(|r| r.contains(at)) && crate::shared(&cell.origin).is_some_and(|(g, _)| group_edits.contains(g)) {
                if let std::collections::hash_map::Entry::Vacant(e) = edits.entry(at) {
                    if let Some(f) = formulas.read(at, cell) {
                        e.insert(f);
                    }
                }
            }
        }
    }
    edits
}

pub(super) fn existing_cells(s: Option<&Sheet>, range: Range) -> Vec<CellRef> {
    let Some(s) = s else { return Vec::new() };
    s.rows
        .iter()
        .filter(|r| r.index >= range.start.row && r.index <= range.end.row)
        .flat_map(|r: &SheetRow| {
            r.cells.iter().filter(|c| c.col >= range.start.col && c.col <= range.end.col).map(move |c| CellRef::new(r.index, c.col))
        })
        .collect()
}

/// Every cell in a range, up to `max` of them.
pub(super) fn all_cells(range: Range, max: usize) -> Vec<CellRef> {
    let mut out = Vec::new();
    for r in range.start.row..=range.end.row {
        for c in range.start.col..=range.end.col {
            out.push(CellRef::new(r, c));
            if out.len() >= max {
                return out;
            }
        }
    }
    out
}

pub(crate) fn overlaps(a: &Range, b: &Range) -> bool {
    a.start.row <= b.end.row && b.start.row <= a.end.row && a.start.col <= b.end.col && b.start.col <= a.end.col
}

pub(super) fn clear_attr(o: &office_core::model::Origin, k: &str) -> office_core::model::Origin {
    match o.get() {
        Some(el) if el.attr(k).is_none() => o.clone(),
        Some(el) => {
            let mut el = el.clone();
            el.remove_attr("", k);
            office_core::model::Origin::new(el)
        }
        None => Default::default(),
    }
}

/// Whether a sheet's markup holds conditional formatting or data validation.
fn has_rules(s: &Sheet) -> bool {
    s.origin.get().is_some_and(|r| r.elements().any(|e| matches!(e.local.as_str(), "conditionalFormatting" | "dataValidations" | "extLst")))
}

pub(super) fn rename_sheet_references(sheet_index: usize, sheet: &mut Sheet, rename: &SheetRename<'_>) -> Vec<CStep> {
    rewrite_sheet_formulas(sheet_index, sheet, &|_, f| rename.formula(f), |e| {
        let mut changed = false;
        match e.local.as_str() {
            "dataConsolidate" => {
                if let Some(refs) = e.child_mut(ns::X, "dataRefs") {
                    for source in refs.elements_mut().filter(|node| node.is(ns::X, "dataRef")) {
                        changed |= rename_source_sheet(source, rename);
                    }
                }
            }
            "hyperlinks" => {
                for link in e.elements_mut().filter(|e| e.is(ns::X, "hyperlink") && super::links::in_workbook(e)) {
                    if let Some(next) = link.attr("location").and_then(|f| rename.formula(f)) {
                        link.set_attr("", "location", next);
                        changed = true;
                    }
                }
            }
            _ => {}
        }
        changed
    })
}

/// Changes a sheet's formulas, wherever it has one, to what `rewrite` makes of them, given the cell for one that's in a
/// cell. `other` does the rest of its markup, and says whether it changed any.
pub(super) fn rewrite_sheet_formulas(
    sheet_index: usize,
    sheet: &mut Sheet,
    rewrite: &impl Fn(Option<CellRef>, &str) -> Option<String>,
    mut other: impl FnMut(&mut Element) -> bool,
) -> Vec<CStep> {
    let formula = |f: &str| rewrite(None, f);
    let mut steps = Vec::new();
    let mut changed_cells = Vec::new();
    for row in &mut sheet.rows {
        for cell in &mut row.cells {
            if let Some(next) = cell.formula.as_deref().and_then(|f| rewrite(Some(CellRef::new(row.index, cell.col)), f)) {
                let before = cell.clone();
                // Shared followers still use their leader at the same offset.
                set_formula_markup(&mut cell.origin, &next);
                cell.formula = Some(Box::new(next));
                changed_cells.push((CellRef::new(row.index, cell.col), Some(before), Some(cell.clone())));
            }
        }
    }
    if !changed_cells.is_empty() {
        steps.push(CStep::Cells { sheet: sheet_index, cells: changed_cells });
    }
    let charts_change = sheet.charts.iter().any(|chart| chart.refs().any(|f| formula(f).is_some()));
    if charts_change {
        let before = sheet.charts.clone();
        for chart in &mut sheet.charts {
            for f in chart.refs_mut() {
                if let Some(next) = formula(f) {
                    *f = next;
                }
            }
        }
        steps.push(CStep::Charts { sheet: sheet_index, before, after: sheet.charts.clone() });
    }
    let Some(root) = sheet.origin.get() else { return steps };
    if !root
        .elements()
        .any(|e| matches!(e.local.as_str(), "conditionalFormatting" | "dataValidations" | "dataConsolidate" | "hyperlinks" | "extLst"))
    {
        return steps;
    }
    let mut root = root.clone();
    let mut changed = false;
    for e in root.elements_mut() {
        match e.local.as_str() {
            "conditionalFormatting" | "dataValidations" | "extLst" => {
                const XM: &str = "http://schemas.microsoft.com/office/excel/2006/main";
                changed |= rewrite_formula_nodes(e, &formula, |node| {
                    node.is(XM, "f") || ["formula", "formula1", "formula2"].iter().any(|name| node.is(ns::X, name))
                });
            }
            _ => changed |= other(e),
        }
    }
    if changed {
        let before_origin = sheet.origin.clone();
        let after_origin = Origin::new(root);
        sheet.origin = after_origin.clone();
        steps.push(CStep::SheetMeta { sheet: sheet_index, before_origin, after_origin, before_size: sheet.size, after_size: sheet.size });
    }
    steps
}

/// The formula from where a color, bar or icon of conditional formatting starts, which is an attribute.
fn threshold(el: &Element) -> Option<&str> {
    el.attr("val").filter(|v| el.is(ns::X, "cfvo") && v.parse::<f64>().is_err())
}

pub(super) fn rewrite_formula_nodes(
    el: &mut Element,
    rewrite: &impl Fn(&str) -> Option<String>,
    is_formula: impl Fn(&Element) -> bool + Copy,
) -> bool {
    if is_formula(el) && el.elements().next().is_none() {
        if let Some(next) = rewrite(&el.text()) {
            el.children = vec![Node::Text(next)];
            return true;
        }
        return false;
    }
    let mut changed = false;
    if let Some(next) = threshold(el).and_then(rewrite) {
        el.set_attr("", "val", next);
        changed = true;
    }
    for child in el.elements_mut() {
        changed |= rewrite_formula_nodes(child, rewrite, is_formula);
    }
    changed
}

pub(super) fn any_formula_node(el: &Element, check: &impl Fn(&str) -> bool, is_formula: impl Fn(&Element) -> bool + Copy) -> bool {
    if is_formula(el) && el.elements().next().is_none() {
        return check(&el.text());
    }
    threshold(el).is_some_and(check) || el.elements().any(|child| any_formula_node(child, check, is_formula))
}

fn source_references_sheet(source: &Element, sheet_name: &str) -> bool {
    source.attr_ns(ns::R, "id").is_none() && source.attr("sheet").is_some_and(|s| s.eq_ignore_ascii_case(sheet_name))
}

pub(super) fn formula_references_sheet(src: &str, sheet_name: &str) -> bool {
    SheetRename::new(sheet_name, "").formula(src).is_some()
}

pub(super) fn cell_references_sheet(cell: &SheetCell, sheet_name: &str) -> bool {
    cell.formula.as_deref().is_some_and(|f| formula_references_sheet(f, sheet_name))
        || cell.origin.get().and_then(|o| o.child(ns::X, "f")).is_some_and(|f| formula_references_sheet(&f.text(), sheet_name))
}

pub(super) fn charts_reference_sheet(charts: &[office_core::model::Chart], sheet_name: &str) -> bool {
    charts.iter().any(|chart| chart.refs().any(|f| formula_references_sheet(f, sheet_name)))
}

pub(super) fn sheet_origin_references_sheet(origin: &Origin, sheet_name: &str) -> bool {
    const XM: &str = "http://schemas.microsoft.com/office/excel/2006/main";
    let Some(root) = origin.get() else { return false };
    for e in root.elements() {
        match e.local.as_str() {
            "conditionalFormatting" | "dataValidations" | "extLst" => {
                if any_formula_node(e, &|f| formula_references_sheet(f, sheet_name), |node| {
                    node.is(XM, "f") || ["formula", "formula1", "formula2"].iter().any(|name| node.is(ns::X, name))
                }) {
                    return true;
                }
            }
            "dataConsolidate" => {
                if e.child(ns::X, "dataRefs").is_some_and(|refs| {
                    refs.elements().filter(|node| node.is(ns::X, "dataRef")).any(|s| source_references_sheet(s, sheet_name))
                }) {
                    return true;
                }
            }
            "hyperlinks"
                if e.elements()
                    .filter(|e| e.is(ns::X, "hyperlink") && super::links::in_workbook(e))
                    .any(|link| link.attr("location").is_some_and(|f| formula_references_sheet(f, sheet_name))) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

pub(super) fn sheet_references_sheet(sheet: &Sheet, sheet_name: &str) -> bool {
    sheet.rows.iter().flat_map(|r| r.cells.iter()).any(|c| cell_references_sheet(c, sheet_name))
        || charts_reference_sheet(&sheet.charts, sheet_name)
        || sheet_origin_references_sheet(&sheet.origin, sheet_name)
}

pub(super) fn part_bytes_reference_sheet(bytes: &[u8], sheet_name: &str) -> bool {
    let Ok(xml) = office_core::xml::parse(bytes) else { return false };
    if xml.root.is(ns::X, "table") {
        any_formula_node(&xml.root, &|f| formula_references_sheet(f, sheet_name), is_table_formula)
    } else if xml.root.is(ns::X, "pivotCacheDefinition") {
        let source = xml.root.child(ns::X, "cacheSource");
        let sets = source.and_then(|s| s.child(ns::X, "consolidation")).and_then(|c| c.child(ns::X, "rangeSets"));
        let all = source.and_then(|s| s.child(ns::X, "worksheetSource")).into_iter();
        all.chain(sets.into_iter().flat_map(Element::elements)).any(|s| source_references_sheet(s, sheet_name))
    } else {
        false
    }
}

pub(super) fn workbook_references_sheet(doc: &office_core::model::Document, sheet_name: &str) -> bool {
    const TABLE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.table+xml";
    const PIVOT: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.pivotCacheDefinition+xml";
    if let Body::Workbook { sheets } = &doc.body {
        if sheets.iter().any(|s| sheet_references_sheet(s, sheet_name)) {
            return true;
        }
    }
    if crate::names(doc).iter().any(|n| formula_references_sheet(&n.formula, sheet_name)) {
        return true;
    }
    if let Some(pkg) = &doc.package {
        for name in pkg.part_names() {
            if !matches!(pkg.content_type(name), Some(TABLE | PIVOT)) {
                continue;
            }
            if pkg.xml_bytes(name).is_ok_and(|bytes| part_bytes_reference_sheet(bytes, sheet_name)) {
                return true;
            }
        }
    }
    false
}

pub(super) fn rewrite_cell_sheet_rename(cell: &mut SheetCell, old: &str, new: &str) {
    let rename = SheetRename::new(old, new);
    if let Some(next) = cell.formula.as_deref().and_then(|f| rename.formula(f)) {
        set_formula_markup(&mut cell.origin, &next);
        cell.formula = Some(Box::new(next));
    } else if let Some(next) = cell.origin.get().and_then(|o| o.child(ns::X, "f")).and_then(|f| rename.formula(&f.text())) {
        set_formula_markup(&mut cell.origin, &next);
    }
}

pub(super) fn is_table_formula(el: &Element) -> bool {
    el.is(ns::X, "calculatedColumnFormula") || el.is(ns::X, "totalsRowFormula")
}

fn rename_source_sheet(source: &mut Element, rename: &SheetRename<'_>) -> bool {
    if source.attr_ns(ns::R, "id").is_none() && source.attr("sheet").is_some_and(|s| s.eq_ignore_ascii_case(rename.old)) {
        source.set_attr("", "sheet", rename.new);
        return true;
    }
    false
}

fn rename_package_references(doc: &mut office_core::model::Document, rename: &SheetRename<'_>) -> Vec<CStep> {
    const TABLE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.table+xml";
    let Some(pkg) = &mut doc.package else { return Vec::new() };
    let pivots = change_pivot_sources(pkg, |source| rename_source_sheet(source, rename));
    let changes: Vec<_> = pkg
        .part_names()
        .filter_map(|name| {
            let media_type = pkg.content_type(name)?;
            if media_type != TABLE {
                return None;
            }
            let mut xml = pkg.xml(name).ok()?;
            let changed = rewrite_formula_nodes(&mut xml.root, &|f| rename.formula(f), is_table_formula);
            changed.then(|| (name.to_string(), xml.to_bytes()))
        })
        .collect();
    changes
        .into_iter()
        .filter_map(|(name, after)| {
            let before = pkg.xml_bytes(&name).ok()?.to_vec();
            pkg.replace(&name, after.clone()).ok()?;
            Some(CStep::Part { name, before, after })
        })
        .chain(pivots)
        .collect()
}

fn shift_tables(doc: &mut office_core::model::Document, sheet: usize, target: &str, axis: Axis, at: u32, n: i64) -> Vec<CStep> {
    let Body::Workbook { sheets } = &mut doc.body else { return Vec::new() };
    let Some(pkg) = &mut doc.package else { return Vec::new() };
    let mut steps = Vec::new();
    for (i, s) in sheets.iter_mut().enumerate() {
        let shift = FormulaShift { sheet_name: target, local: i == sheet, axis, at, n };
        steps.extend(shift_sheet_tables(s, pkg, &shift));
        if i == sheet {
            steps.extend(shift_pivots(s, pkg, &shift));
        }
    }
    steps.extend(change_pivot_sources(pkg, |source| {
        if !source.attr("sheet").is_some_and(|s| s.to_lowercase() == target.to_lowercase()) {
            return false;
        }
        let Some(old) = crate::tables::range(source) else { return false };
        // One that's gone altogether keeps saying where it was, as in Excel.
        let new = shift_range(old, axis, at, n).filter(|new| *new != old);
        new.inspect(|new| source.set_attr("", "ref", new.to_string())).is_some()
    }));
    steps
}

fn shift_range(mut r: Range, axis: Axis, at: u32, n: i64) -> Option<Range> {
    match axis {
        Axis::Row => (r.start.row, r.end.row) = shift_span(r.start.row, r.end.row, at, n, crate::MAX_ROWS)?,
        Axis::Col => (r.start.col, r.end.col) = shift_span(r.start.col, r.end.col, at, n, crate::MAX_COLS)?,
    }
    Some(r)
}

/// Moves the pivot tables of the sheet the rows or columns are on. One that's all deleted goes.
fn shift_pivots(s: &Sheet, pkg: &mut office_core::opc::Package, shift: &FormulaShift<'_>) -> Vec<CStep> {
    let Some(sheet) = s.part.as_deref() else { return Vec::new() };
    let mut steps = Vec::new();
    for (rel, part) in pkg.related(sheet, "pivotTable").unwrap_or_default() {
        let Ok(mut xml) = pkg.xml(&part) else { continue };
        match shift_table(&mut xml.root, shift) {
            Some(false) => {}
            Some(true) => steps.extend(replace_part(pkg, part, xml.to_bytes())),
            None => {
                let name = office_core::opc::names::rels_part(sheet);
                let Ok(before) = pkg.part(&name).map(<[u8]>::to_vec) else { continue };
                let Ok(mut rels) = pkg.rels(sheet) else { continue };
                rels.remove(&rel.id);
                pkg.put_rels(sheet, &rels);
                let after = pkg.part(&name).map(<[u8]>::to_vec).unwrap_or_default();
                steps.push(CStep::Part { name, before, after });
            }
        }
    }
    steps
}

/// Changes where the workbook's pivot tables have their data from, for the ones `f` says it changed.
fn change_pivot_sources(pkg: &mut office_core::opc::Package, f: impl Fn(&mut Element) -> bool) -> Vec<CStep> {
    const PIVOT: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.pivotCacheDefinition+xml";
    let caches: Vec<String> = pkg.part_names().filter(|n| pkg.content_type(n) == Some(PIVOT)).map(str::to_string).collect();
    let mut steps = Vec::new();
    for name in caches {
        // Most caches are for other sheets, so look before copying one.
        let reads = |e: &Element| e.attr_ns(ns::R, "id").is_none();
        let Some(mut source) = pkg.xml_shared(&name).ok().and_then(|x| x.root.child(ns::X, "cacheSource").cloned()) else { continue };
        let mut changed = source.child_mut(ns::X, "worksheetSource").filter(|s| reads(s)).is_some_and(&f);
        let sets = source.child_mut(ns::X, "consolidation").and_then(|c| c.child_mut(ns::X, "rangeSets"));
        for set in sets.into_iter().flat_map(Element::elements_mut).filter(|s| reads(s)) {
            changed |= f(set);
        }
        if !changed {
            continue;
        }
        let Ok(mut xml) = pkg.xml(&name) else { continue };
        if let Some(own) = xml.root.child_mut(ns::X, "cacheSource") {
            *own = source;
        }
        steps.extend(replace_part(pkg, name, xml.to_bytes()));
    }
    steps
}

fn replace_part(pkg: &mut office_core::opc::Package, name: String, after: Vec<u8>) -> Option<CStep> {
    let before = pkg.xml_bytes(&name).ok()?.to_vec();
    pkg.replace(&name, after.clone()).ok()?;
    Some(CStep::Part { name, before, after })
}

fn shift_sheet_tables(s: &mut Sheet, pkg: &mut office_core::opc::Package, shift: &FormulaShift<'_>) -> Vec<CStep> {
    use office_core::formats::common::rel_attr;

    let mut steps = Vec::new();
    let mut removed = Vec::new();
    for (id, part) in crate::tables::parts(pkg, s) {
        let Ok(mut xml) = pkg.xml(&part) else { continue };
        if !xml.root.is(ns::X, "table") {
            continue;
        }
        match shift_table(&mut xml.root, shift) {
            Some(true) => {}
            Some(false) => continue,
            None => {
                removed.push(id);
                continue;
            }
        }
        let after = xml.to_bytes();
        if let Ok(before) = pkg.xml_bytes(&part).map(<[u8]>::to_vec) {
            if before != after && pkg.replace(&part, after.clone()).is_ok() {
                steps.push(CStep::Part { name: part, before, after });
            }
        }
    }
    if !removed.is_empty() {
        if let Some(mut root) = s.origin.get().cloned() {
            if let Some(list) = root.child_mut(ns::X, "tableParts") {
                list.children.retain(|n| {
                    !matches!(n, Node::Element(e) if e.is(ns::X, "tablePart") && rel_attr(e, "id").is_some_and(|id| removed.iter().any(|r| r == id)))
                });
                let count = list.children_named(ns::X, "tablePart").count();
                if count == 0 {
                    root.remove_children(ns::X, "tableParts");
                } else {
                    list.set_attr("", "count", count.to_string());
                }
            }
            s.origin = Origin::new(root);
        }
    }
    steps
}

/// Moves a table, and what its formulas refer to. Whether that changed it: `None` when all of it is gone.
fn shift_table(table: &mut Element, shift: &FormulaShift<'_>) -> Option<bool> {
    if crate::pivots::is_pivot(table) {
        let Some(location) = table.child_mut(ns::X, "location").filter(|_| shift.local) else { return Some(false) };
        let Some(old) = crate::tables::range(location) else { return Some(false) };
        let new = shift_range(old, shift.axis, shift.at, shift.n)?;
        location.set_attr("", "ref", new.to_string());
        return Some(new != old);
    }
    let resized = match (shift.local, shift.axis) {
        (false, _) => false,
        (true, Axis::Row) => shift_table_rows(table, shift.at, shift.n)?,
        (true, Axis::Col) => shift_table_cols(table, shift.at, shift.n)?,
    };
    let rewrite = |f: &str| {
        let next = adjust_formula_on(f, shift.sheet_name, shift.local, shift.axis, shift.at, shift.n);
        (next != f).then_some(next)
    };
    Some(rewrite_formula_nodes(table, &rewrite, is_table_formula) || resized)
}

/// [`shift_table`] for rows or columns on the sheet called `name`, which is the table's own when `local`.
pub(super) fn move_table(table: &mut Element, s: super::Shift, name: &str, local: bool) -> Option<()> {
    shift_table(table, &FormulaShift { sheet_name: name, local, axis: s.axis(), at: s.at, n: s.n }).map(drop)
}

fn shift_table_rows(table: &mut Element, at: u32, n: i64) -> Option<bool> {
    let Some(old) = crate::tables::range(table) else { return Some(false) };
    let shifted = |mut r: Range| {
        (r.start.row, r.end.row) = shift_span(r.start.row, r.end.row, at, n, crate::MAX_ROWS)?;
        Some(r)
    };
    let new = shifted(old)?;
    if old == new && (n >= 0 || at > old.end.row) {
        return Some(false);
    }
    if n < 0 {
        rebase_calculated_columns(table, old, at, i64::from(at) - n);
    }
    for (attr, start, default) in [("headerRowCount", true, 1), ("totalsRowCount", false, 0)] {
        let count = table.attr(attr).and_then(|v| v.parse::<u32>().ok()).unwrap_or(default).min(old.rows());
        if count == 0 || n >= 0 {
            continue;
        }
        let section = if start { old.start.row..old.start.row + count } else { old.end.row + 1 - count..old.end.row + 1 };
        let end = u32::try_from(i64::from(at) - n).unwrap_or(u32::MAX);
        let deleted = section.end.min(end).saturating_sub(section.start.max(at));
        if deleted != 0 {
            table.set_attr("", attr, (count - deleted).to_string());
        }
    }
    table.set_attr("", "ref", format!("{}:{}", new.start, new.end));
    shift_table_filters(table, &shifted, None);
    Some(true)
}

fn shift_table_cols(table: &mut Element, at: u32, n: i64) -> Option<bool> {
    let Some(old) = crate::tables::range(table) else { return Some(false) };
    let shifted = |mut r: Range| {
        (r.start.col, r.end.col) = shift_span(r.start.col, r.end.col, at, n, crate::MAX_COLS)?;
        Some(r)
    };
    let new = shifted(old)?;
    if old == new && (n >= 0 || at > old.end.col) {
        return Some(false);
    }
    if let Some(cols_el) = table.child_mut(ns::X, "tableColumns") {
        let mut cols: Vec<Element> = cols_el.children_named(ns::X, "tableColumn").cloned().collect();
        if n < 0 {
            let del_start = at;
            let del_end = u32::try_from(i64::from(at) - n).unwrap_or(u32::MAX);
            let mut idx = 0u32;
            cols.retain(|_| {
                let c = old.start.col + idx;
                idx += 1;
                !(c >= del_start && c < del_end)
            });
        } else if n > 0 && at > old.start.col && at <= old.end.col {
            let insert_at = ((at - old.start.col) as usize).min(cols.len());
            let mut next_id = cols.iter().filter_map(|c| c.attr("id")?.parse::<u32>().ok()).max().unwrap_or(0);
            let mut used_names: std::collections::HashSet<String> =
                cols.iter().filter_map(|c| c.attr("name").map(|s| s.to_lowercase())).collect();
            let added = (new.cols() as usize).saturating_sub(cols.len());
            let mut new_cols = Vec::with_capacity(added);
            let mut label_n = 1usize;
            for _ in 0..added {
                next_id = next_id.saturating_add(1);
                let name = loop {
                    let cand = format!("Column{label_n}");
                    label_n += 1;
                    if used_names.insert(cand.to_lowercase()) {
                        break cand;
                    }
                };
                new_cols.push(Element::new(ns::X, "tableColumn").with_attr("", "id", next_id.to_string()).with_attr("", "name", name));
            }
            cols.splice(insert_at..insert_at, new_cols);
        }
        cols.truncate(new.cols() as usize);
        cols_el.set_attr("", "count", cols.len().to_string());
        cols_el.children = cols.into_iter().map(Node::Element).collect();
    }
    table.set_attr("", "ref", format!("{}:{}", new.start, new.end));
    shift_table_filters(table, &shifted, Some((old, new, at, n)));
    Some(true)
}

fn rebase_calculated_columns(table: &mut Element, old: Range, at: u32, end: i64) {
    let headers = table.attr("headerRowCount").and_then(|v| v.parse::<u32>().ok()).unwrap_or(1).min(old.rows());
    let totals = table.attr("totalsRowCount").and_then(|v| v.parse::<u32>().ok()).unwrap_or(0).min(old.rows() - headers);
    let first = i64::from(old.start.row + headers);
    let data_end = i64::from(old.end.row + 1 - totals);
    if i64::from(at) <= first && first < end && end < data_end {
        // The first surviving data row was the template's copy before the worksheet references moved.
        let rebase = |f: &str| crate::formula::shift(f, end - first, 0).ok().filter(|next| next != f);
        rewrite_formula_nodes(table, &rebase, |e| e.is(ns::X, "calculatedColumnFormula"));
    }
}

pub(super) fn shift_table_filters(
    el: &mut Element,
    shifted: &impl Fn(Range) -> Option<Range>,
    col_shift: Option<(Range, Range, u32, i64)>,
) {
    el.children.retain_mut(|child| {
        let Node::Element(child) = child else { return true };
        if !child.in_ns(ns::X) || !matches!(child.local.as_str(), "autoFilter" | "sortState" | "sortCondition") {
            return true;
        }
        let old_range = crate::tables::range(child);
        let new_range = if let Some(r) = old_range {
            let Some(nr) = shifted(r) else { return false };
            child.set_attr("", "ref", format!("{}:{}", nr.start, nr.end));
            Some(nr)
        } else {
            None
        };
        if child.local == "autoFilter" {
            if let Some((table_old, table_new, at, n)) = col_shift {
                let af_old = old_range.unwrap_or(table_old);
                let af_new = new_range.unwrap_or(table_new);
                let del_end = if n < 0 { i64::from(at).saturating_sub(n) } else { 0 };
                child.children.retain_mut(|fc| {
                    let Node::Element(fc) = fc else { return true };
                    if !fc.is(ns::X, "filterColumn") {
                        return true;
                    }
                    let Some(col_id) = fc.attr("colId").and_then(|v| v.parse::<u32>().ok()) else {
                        return false;
                    };
                    let abs_col = af_old.start.col.saturating_add(col_id);
                    if n < 0 && i64::from(abs_col) >= i64::from(at) && i64::from(abs_col) < del_end {
                        return false;
                    }
                    let new_abs = if abs_col >= at {
                        let moved = i64::from(abs_col).saturating_add(n);
                        let Ok(u) = u32::try_from(moved) else { return false };
                        u
                    } else {
                        abs_col
                    };
                    if new_abs < af_new.start.col || new_abs > af_new.end.col {
                        return false;
                    }
                    fc.set_attr("", "colId", (new_abs - af_new.start.col).to_string());
                    true
                });
            }
        }
        shift_table_filters(child, shifted, col_shift);
        true
    });
}

/// One span of rows or columns, `start..=end`, after inserting (`n > 0`) or deleting (`n < 0`) at
/// `at`: it grows when the insert falls inside it, never runs past `max`, and shrinks when some
/// of it is deleted. None when all of it is.
pub(super) fn shift_span(start: u32, end: u32, at: u32, n: i64, max: u32) -> Option<(u32, u32)> {
    let (at, last) = (at as i64, max as i64 - 1);
    let moved = |i: u32| if (i as i64) < at { i as i64 } else { (i as i64).saturating_add(n) };
    if n >= 0 {
        // A span pushed wholly off the sheet goes, as in Excel.
        return (moved(start) <= last).then(|| (moved(start) as u32, moved(end).min(last) as u32));
    }
    let del_end = at.saturating_sub(n);
    let gone = |i: u32| (i as i64) >= at && (i as i64) < del_end;
    let a = if gone(start) { at } else { moved(start) };
    let b = if gone(end) { at - 1 } else { moved(end) };
    (a <= b).then_some((a as u32, b as u32))
}

/// Moves the references in a sheet's conditional formatting and data validation to `target`, for
/// rows or columns inserted there at `at` (`n > 0`) or deleted (`n < 0`), and, on `target` itself
/// (`local`), the ranges the rules cover and the cells links and comments are on. A rule whose ranges are all deleted goes with them.
fn shift_rules(s: &mut Sheet, target: &str, local: bool, axis: Axis, at: u32, n: i64) {
    use office_core::xml::{Element, Node};
    let Some(root) = s.origin.get() else { return };
    let mut root = root.clone();
    let rows = matches!(axis, Axis::Row);
    let max = if rows { crate::MAX_ROWS } else { crate::MAX_COLS };
    let pos = |r: &Range| if rows { r.start.row } else { r.start.col };
    let move_range = |mut r: Range| -> Option<Range> {
        if rows {
            (r.start.row, r.end.row) = shift_span(r.start.row, r.end.row, at, n, max)?;
        } else {
            (r.start.col, r.end.col) = shift_span(r.start.col, r.end.col, at, n, max)?;
        }
        Some(r)
    };
    let ranges = |v: &str| v.split_whitespace().filter_map(Range::parse).collect::<Vec<_>>();
    let sqref = |v: &str| -> String {
        if !local {
            return v.to_string();
        }
        ranges(v).into_iter().filter_map(move_range).map(|r| r.to_string()).collect::<Vec<_>>().join(" ")
    };
    // A rule's formulas are written for the first cell it covers. When that cell is deleted, the
    // first one left takes over, so the formulas are first rewritten for it.
    let rebase = |v: &str| -> (i64, i64) {
        let all = ranges(v);
        let (Some(first), Some(kept)) = (all.first(), all.iter().find(|r| local && move_range(**r).is_some())) else { return (0, 0) };
        let p = pos(kept) as i64;
        let from = if n < 0 && p >= at as i64 && p < at as i64 - n { at as i64 - n } else { p };
        // The first cell left is `kept.start`, with its edited coordinate as it was before the shift.
        let (row, col) = if rows { (from, kept.start.col as i64) } else { (kept.start.row as i64, from) };
        (row - first.start.row as i64, col - first.start.col as i64)
    };
    let formula = |f: &str, (dr, dc): (i64, i64)| -> String {
        let f = if (dr, dc) == (0, 0) { f.to_string() } else { crate::formula::shift(f, dr, dc).unwrap_or_else(|_| f.to_string()) };
        adjust_formula_on(&f, target, local, axis, at, n)
    };
    fn set_text(el: &mut Element, text: String) {
        el.children = vec![Node::Text(text)];
    }
    fn walk(
        el: &mut Element,
        sqref: &dyn Fn(&str) -> String,
        rebase: &dyn Fn(&str) -> (i64, i64),
        formula: &dyn Fn(&str, (i64, i64)) -> String,
        delta: (i64, i64),
    ) {
        let own = el.attr("sqref").map(str::to_string).or_else(|| el.elements().find(|c| c.local == "sqref").map(Element::text));
        let delta = own.as_deref().map_or(delta, rebase);
        if let Some(v) = el.attr("sqref").map(str::to_string) {
            el.set_attr("", "sqref", sqref(&v));
        }
        if let Some(f) = threshold(el).map(|f| formula(f, delta)) {
            el.set_attr("", "val", f);
        }
        // `<x14:formula1>` holds its formula in an `<xm:f>`; only a leaf holds text to move.
        let leaf = el.elements().next().is_none();
        match el.local.as_str() {
            "sqref" if leaf => set_text(el, sqref(&el.text())),
            "formula" | "formula1" | "formula2" | "f" if leaf => set_text(el, formula(&el.text(), delta)),
            _ => el.elements_mut().for_each(|c| walk(c, sqref, rebase, formula, delta)),
        }
        // A rule left with no cells is dropped.
        el.children.retain(|c| match c {
            Node::Element(e) => {
                let gone = |v: &str| v.trim().is_empty();
                !(e.attr("sqref").is_some_and(gone) || e.elements().any(|c| c.local == "sqref" && gone(&c.text())))
            }
            _ => true,
        });
    }
    let mut changed = false;
    for list in ["hyperlinks", office_core::formats::xlsx::comments::LIST] {
        let Some(links) = root.child_mut(ns::X, list).filter(|_| local) else { continue };
        links.children.retain_mut(|c| {
            let Node::Element(link) = c else { return true };
            let Some(on) = link.attr("ref").map(sqref) else { return true };
            link.set_attr("", "ref", on.clone());
            !on.is_empty()
        });
        if links.elements().next().is_none() {
            root.remove_children(ns::X, list);
        }
        changed = true;
    }
    if local && root.child(ns::X, frames::LIST).is_some() {
        shift_frames(&mut root, rows, at, n);
        changed = true;
    }
    changed |= local && !rows && shift_columns(&mut root, at, n);
    changed |= local && shift_breaks(&mut root, if rows { "rowBreaks" } else { "colBreaks" }, at, n, max);
    for el in root.elements_mut().filter(|e| matches!(e.local.as_str(), "conditionalFormatting" | "dataValidations" | "extLst")) {
        walk(el, &sqref, &rebase, &formula, (0, 0));
        changed = true;
    }
    root.children.retain(
        |c| !matches!(c, Node::Element(e) if e.local == "conditionalFormatting" && e.attr("sqref").is_some_and(|v| v.trim().is_empty())),
    );
    if changed {
        crate::rules::prune_ext(&mut root);
        s.origin = office_core::model::Origin::new(root);
    }
}

/// Moves the slicers and timelines that go with the cells under them.
fn shift_frames(root: &mut Element, rows: bool, at: u32, n: i64) {
    for f in frames::all(root).into_iter().filter(|f| f.moves != frames::Moves::Not) {
        let mut now = f.clone();
        let line = |p: &AnchorPoint| if rows { p.row } else { p.col };
        let shift = |i: u32| if i < at { i } else { (i64::from(i) + n).max(i64::from(at.min(i))) as u32 };
        let from = shift(line(&f.at.from));
        // One that keeps its size goes all the same way.
        let by = i64::from(from) - i64::from(line(&f.at.from));
        let set = |p: &mut AnchorPoint, to: u32| if rows { p.row = to } else { p.col = to };
        set(&mut now.at.from, from);
        if let Some(to) = &mut now.at.to {
            let end = if f.moves == frames::Moves::ButKeepsSize { (i64::from(line(to)) + by).max(0) as u32 } else { shift(line(to)) };
            set(to, end);
        }
        frames::set(root, &f.name, Some(&now));
    }
}

/// Moves the columns' widths, formats and the like with them. New ones say nothing of their own, however the
/// file bundles those around them.
pub(super) fn shift_columns(root: &mut office_core::xml::Element, at: u32, n: i64) -> bool {
    use office_core::xml::{Element, Node};
    let Some(cols) = root.child_mut(ns::X, "cols") else { return false };
    let span = |col: &Element, a: u32, b: u32| {
        let moved = shift_span(a, b, at, n, crate::MAX_COLS)?;
        Some(Node::Element(col.clone().with_attr("", "min", (moved.0 + 1).to_string()).with_attr("", "max", (moved.1 + 1).to_string())))
    };
    let mut out = Vec::new();
    for node in std::mem::take(&mut cols.children) {
        let Node::Element(col) = &node else { continue };
        let line = |k: &str| col.attr(k).and_then(|v| v.parse::<u32>().ok()).and_then(|v| v.checked_sub(1));
        let (Some(a), Some(b)) = (line("min"), line("max")) else { continue };
        if n > 0 && a < at && at <= b {
            out.extend([span(col, a, at - 1), span(col, at, b)].into_iter().flatten());
        } else {
            out.extend(span(col, a, b));
        }
    }
    cols.children = out;
    if cols.children.is_empty() {
        root.remove_children(ns::X, "cols");
    }
    true
}

/// Gives `n` columns just put in at `at` the width and format of those beside them, where they're the same on
/// both sides, and puts them in the groups both are in.
fn fill_columns(s: &mut Sheet, unit: crate::widths::CharWidth, at: u32, n: i64) {
    use office_core::xml::{Element, Node};
    if n <= 0 || at == 0 {
        return;
    }
    let Some(cols) = s.origin.get().and_then(|o| o.child(ns::X, "cols")) else { return };
    // As the file counts them, from 1.
    let (first, last) = (i64::from(at) + 1, i64::from(at) + n);
    let bound = |c: &Element, k: &str| c.attr(k).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
    let has = |c: &Element, i: i64| (bound(c, "min")..=bound(c, "max")).contains(&i);
    let Some(left) = cols.elements().find(|c| has(c, first - 1)) else { return };
    let Some((after, right)) = cols.elements().enumerate().find(|(_, c)| has(c, last + 1)) else { return };
    let mut new = Element::new(ns::X, "col").with_attr("", "min", first.to_string()).with_attr("", "max", last.to_string());
    let looks = ["width", "customWidth", "style"];
    // The usual width is written down for a hidden one, which is nothing to pass on, and nor is being dragged shut.
    let shut = left.attr("width").and_then(|w| w.parse::<f64>().ok()) == Some(0.0);
    let own = !shut && (left.attr("customWidth").is_some() || left.attr("style").is_some());
    if own && looks.iter().all(|k| left.attr(k) == right.attr(k)) {
        for name in looks {
            if let Some(v) = left.attr(name) {
                new.set_attr("", name, v);
            }
        }
    }
    let level = super::outline::level(left).min(super::outline::level(right));
    if level > 0 {
        new.set_attr("", "outlineLevel", level.to_string());
    }
    if new.attrs.len() == 2 {
        return;
    }
    // Excel asks for a width.
    if new.attr("width").is_none() {
        new.set_attr("", "width", office_core::model::format_number(super::lines::default_chars(s.origin.get(), unit)));
    }
    let Some(mut root) = s.origin.get().cloned() else { return };
    if let Some(cols) = root.child_mut(ns::X, "cols") {
        cols.children.insert(after, Node::Element(new));
    }
    s.origin = Origin::new(root);
}

/// Moves the page breaks in `list` with the rows or columns they come before. One before a deleted
/// row goes to the row that takes its place.
fn shift_breaks(root: &mut office_core::xml::Element, list: &str, at: u32, n: i64, max: u32) -> bool {
    use office_core::xml::Node;
    let Some(breaks) = root.child_mut(ns::X, list) else { return false };
    let mut seen = std::collections::HashSet::new();
    breaks.children.retain_mut(|node| {
        let Node::Element(brk) = node else { return true };
        let Some(id) = brk.attr("id").and_then(|v| v.parse::<u32>().ok()) else { return true };
        let to = if id < at { i64::from(id) } else { i64::from(id).saturating_add(n).max(i64::from(at)) };
        if to != i64::from(id) {
            brk.set_attr("", "id", to.to_string());
        }
        to > 0 && to < i64::from(max) && seen.insert(to)
    });
    let count = breaks.children_named(ns::X, "brk").count();
    if count == 0 {
        root.remove_children(ns::X, list);
        return true;
    }
    let manual =
        breaks.children_named(ns::X, "brk").filter(|b| b.attr("man").and_then(office_core::units::parse_bool) == Some(true)).count();
    breaks.set_attr("", "count", count.to_string());
    breaks.set_attr("", "manualBreakCount", manual.to_string());
    true
}

/// A date as typed into a cell (`2026-01-31`, `1/31/2026` or `31.01.2026`), and the format it was typed in.
pub(crate) fn parse_typed_date(s: &str) -> Option<(crate::DateTime, &'static str)> {
    office_core::formats::typed::parse_date(s)
}

#[derive(Clone, Copy)]
pub(super) enum Axis {
    Row,
    Col,
}

struct SharedBuild {
    master: Option<(u32, u32, String)>,
    members: Vec<(u32, u32)>,
}

/// The row or column this shift moves.
fn axis_index(axis: Axis, row: u32, col: u32) -> u32 {
    match axis {
        Axis::Row => row,
        Axis::Col => col,
    }
}

/// A shared formula's group id, and whether this cell is the one that carries the text (`ref`).
fn shared_mark(origin: &Origin) -> Option<(String, bool)> {
    let f = origin.get()?.child(ns::X, "f")?;
    if f.attr("t") != Some("shared") {
        return None;
    }
    Some((f.attr("si").unwrap_or("").to_string(), f.attr("ref").is_some()))
}

/// Puts `text` in the stored `<f>` of an array formula or a shared formula's leader, so the
/// writer keeps its markup.
pub(super) fn set_formula_markup(origin: &mut Origin, text: &str) {
    let Some(el) = origin.get() else { return };
    let Some(f) = el.child(ns::X, "f") else { return };
    if !matches!(f.attr("t"), Some("array" | "shared")) || f.text().is_empty() {
        return;
    }
    let mut el = el.clone();
    if let Some(f) = el.child_mut(ns::X, "f") {
        f.children = vec![Node::Text(text.to_string())];
    }
    *origin = Origin::new(el);
}

/// Gives a formula's cell its text after something it refers to moved. An array stays one, and
/// one of a group saved together has a text of its own from now on.
pub(super) fn rewrite_formula(cell: &mut SheetCell, text: String) {
    if crate::spill::is_array(cell) {
        set_formula_markup(&mut cell.origin, &text);
    } else {
        drop_formula_markup(&mut cell.origin);
    }
    cell.formula = Some(Box::new(text));
}

/// Drops the stored `<f>` so a materialized formula is written as an ordinary formula.
pub(super) fn drop_formula_markup(origin: &mut Origin) {
    let Some(el) = origin.get() else { return };
    if el.child(ns::X, "f").is_none() {
        return;
    }
    let mut el = el.clone();
    el.remove_children(ns::X, "f");
    *origin = Origin::new(el);
}

/// Copies shared formulas onto every cell of a group this shift will break, then moves every
/// formula's references to `target`, the sheet that rows or columns were inserted in or deleted
/// from. Followers whose leader is deleted keep the formula they had. Returns each cell changed,
/// as it was.
fn prepare_shift(sheet: &mut Sheet, target: &str, axis: Axis, at: u32, n: i64) -> Vec<(CellRef, SheetCell)> {
    let shift_at = at;
    let local = sheet.name.eq_ignore_ascii_case(target);
    let adjust = |f: &str| adjust_formula_on(f, target, local, axis, at, n);
    let mut old = Vec::new();
    let mut seen = HashSet::new();
    let mut order = Vec::new();
    let mut groups: HashMap<String, SharedBuild> = HashMap::new();
    for row in &sheet.rows {
        for c in &row.cells {
            let Some((si, is_master)) = shared_mark(&c.origin) else { continue };
            if !groups.contains_key(&si) {
                order.push(si.clone());
            }
            let g = groups.entry(si).or_insert_with(|| SharedBuild { master: None, members: Vec::new() });
            g.members.push((row.index, c.col));
            if is_master {
                if let Some(text) = &c.formula {
                    g.master = Some((row.index, c.col, (**text).clone()));
                }
            }
        }
    }
    let mut strip = Vec::new();
    for si in order {
        let Some(g) = groups.remove(&si) else { continue };
        let Some((mr, mc, text)) = g.master else { continue };
        // A group breaks when any cell moves or is deleted (its origin is about to go), or when
        // inserting rows inside a copied range would make one cell's formula no longer the
        // leader's formula shifted by the same offset.
        let structural = local && g.members.iter().any(|&(r, c)| axis_index(axis, r, c) >= at);
        if !structural {
            let leader = adjust(&text);
            let breaks = g.members.iter().any(|&(r, c)| {
                let shift = |f| crate::formula::shift(f, r as i64 - mr as i64, c as i64 - mc as i64);
                shift(&text).is_ok_and(|f| shift(&leader).is_ok_and(|shared| adjust(&f) != shared))
            });
            if !breaks {
                continue;
            }
        }
        for (r, c) in g.members {
            let at = CellRef::new(r, c);
            if let Some(cell) = sheet.cell(at).filter(|_| seen.insert(at)) {
                old.push((at, cell.clone()));
            }
            let base = crate::formula::shift(&text, r as i64 - mr as i64, c as i64 - mc as i64).unwrap_or_else(|_| text.clone());
            sheet.cell_mut(at).formula = Some(Box::new(base));
            strip.push(at);
        }
    }
    let stripped: HashSet<CellRef> = strip.iter().copied().collect();
    for row in &mut sheet.rows {
        for c in &mut row.cells {
            let Some(current) = c.formula.as_deref() else { continue };
            let next = adjust(current);
            if next != *current {
                let at = CellRef::new(row.index, c.col);
                if seen.insert(at) {
                    old.push((at, c.clone()));
                }
                // An array formula or a shared leader that stays put keeps its markup, with the new text.
                if !stripped.contains(&at) && (!local || axis_index(axis, at.row, at.col) < shift_at) {
                    set_formula_markup(&mut c.origin, &next);
                }
                c.formula = Some(Box::new(next));
            }
        }
    }
    for at in strip {
        drop_formula_markup(&mut sheet.cell_mut(at).origin);
    }
    old
}

const MAX_ROW: u32 = 1_048_575;
const MAX_COL: u32 = 16_383;

fn map_point(i: u32, at: u32, n: i64, max: u32) -> Option<u32> {
    let i = i as i64;
    let at = at as i64;
    let v = if n > 0 {
        if i >= at {
            i.checked_add(n)?
        } else {
            i
        }
    } else if n < 0 {
        let count = n.checked_neg()?;
        if i < at {
            i
        } else if i >= at.checked_add(count)? {
            i.checked_sub(count)?
        } else {
            return None;
        }
    } else {
        i
    };
    u32::try_from(v).ok().filter(|v| *v <= max)
}

/// How a range's ends move. An insertion inside the range expands it; a deletion that covers
/// only part of it shrinks it; a range that disappears entirely is `None`. As in Excel, an
/// insertion never pushes a range's end past the last row or column (`A2:A1048576` stays), and
/// a range pushed wholly off the sheet is `None`.
fn map_span(a: u32, b: u32, at: u32, n: i64, max: u32) -> Option<(u32, u32)> {
    let (lo, hi, flipped) = if a <= b { (a, b, false) } else { (b, a, true) };
    let (nlo, nhi) = if n > 0 {
        let add = u32::try_from(n).ok()?;
        let grow = |i: u32| i.saturating_add(add).min(max);
        if lo >= at {
            (lo.checked_add(add)?, grow(hi))
        } else if hi >= at {
            (lo, grow(hi))
        } else {
            (lo, hi)
        }
    } else if n < 0 {
        let count = n.checked_neg().and_then(|v| u32::try_from(v).ok())?;
        let end = at.checked_add(count)?;
        let nlo = if lo < at {
            lo
        } else if lo >= end {
            lo - count
        } else if end <= hi {
            at
        } else {
            return None;
        };
        let nhi = if hi < at {
            hi
        } else if hi >= end {
            hi - count
        } else if lo < at {
            at.checked_sub(1)?
        } else {
            return None;
        };
        if nlo > nhi {
            return None;
        }
        (nlo, nhi)
    } else {
        (lo, hi)
    };
    if nlo > max || nhi > max {
        return None;
    }
    if flipped {
        Some((nhi, nlo))
    } else {
        Some((nlo, nhi))
    }
}

fn shift_point(p: RefPart, axis: Axis, at: u32, n: i64) -> Option<RefPart> {
    let max = match axis {
        Axis::Row => MAX_ROW,
        Axis::Col => MAX_COL,
    };
    match axis {
        Axis::Row => {
            let row = match p.row {
                Some(r) => Some(map_point(r, at, n, max)?),
                None => None,
            };
            Some(RefPart { row, ..p })
        }
        Axis::Col => {
            let col = match p.col {
                Some(c) => Some(map_point(c, at, n, max)?),
                None => None,
            };
            Some(RefPart { col, ..p })
        }
    }
}

fn shift_ends(start: RefPart, end: Option<RefPart>, axis: Axis, at: u32, n: i64) -> Option<(RefPart, Option<RefPart>)> {
    let Some(end) = end else {
        return Some((shift_point(start, axis, at, n)?, None));
    };
    let max = match axis {
        Axis::Row => MAX_ROW,
        Axis::Col => MAX_COL,
    };
    let (start, end) = match axis {
        Axis::Row => match (start.row, end.row) {
            (Some(r1), Some(r2)) => {
                let (r1, r2) = map_span(r1, r2, at, n, max)?;
                (RefPart { row: Some(r1), ..start }, RefPart { row: Some(r2), ..end })
            }
            _ => (start, end),
        },
        Axis::Col => match (start.col, end.col) {
            (Some(c1), Some(c2)) => {
                let (c1, c2) = map_span(c1, c2, at, n, max)?;
                (RefPart { col: Some(c1), ..start }, RefPart { col: Some(c2), ..end })
            }
            _ => (start, end),
        },
    };
    Some((start, Some(end)))
}

fn write_coords(start: &RefPart, end: Option<&RefPart>) -> String {
    match end {
        None => crate::formula::write_part(start),
        Some(end) => format!("{}:{}", crate::formula::write_part(start), crate::formula::write_part(end)),
    }
}

/// The sheet being shifted, and where rows or columns were inserted or deleted.
struct FormulaShift<'a> {
    sheet_name: &'a str,
    /// Whether a reference with no sheet name is on the shifted sheet.
    local: bool,
    axis: Axis,
    at: u32,
    n: i64,
}

/// Moves references in `src` for a row or column insert (`n > 0`) or delete (`n < 0`) at `at`.
/// Absolute references move when the cell they name moves. A reference on another sheet stays.
/// Same rules as Excel: a range grows when rows are inserted inside it and shrinks when rows
/// are deleted from it.
fn adjust_formula(src: &str, sheet_name: &str, axis: Axis, at: u32, n: i64) -> String {
    adjust_formula_on(src, sheet_name, true, axis, at, n)
}

/// [`adjust_formula`] for a formula that may not be on the shifted sheet: unless `local`, only
/// references naming `sheet_name` move.
pub(super) fn adjust_formula_on(src: &str, sheet_name: &str, local: bool, axis: Axis, at: u32, n: i64) -> String {
    let shift = FormulaShift { sheet_name, local, axis, at, n };
    let b = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    while i < b.len() {
        let c = src[i..].chars().next().unwrap();
        match c {
            '[' => {
                let end = crate::formula::bracket_end(b, i).unwrap_or(b.len());
                out.push_str(&src[i..end]);
                i = end;
            }
            '"' => {
                out.push('"');
                i += 1;
                while i < b.len() {
                    if b[i] == b'"' {
                        out.push('"');
                        i += 1;
                        if b.get(i) == Some(&b'"') {
                            out.push('"');
                            i += 1;
                        } else {
                            break;
                        }
                    } else {
                        let ch = src[i..].chars().next().unwrap();
                        out.push(ch);
                        i += ch.len_utf8();
                    }
                }
            }
            '#' => {
                if let Some(e) = crate::formula::ERRORS.iter().find(|e| src[i..].to_ascii_uppercase().starts_with(**e)) {
                    out.push_str(&src[i..i + e.len()]);
                    i += e.len();
                } else {
                    out.push('#');
                    i += 1;
                }
            }
            '\'' => {
                if let Some((sheet, coord)) = quoted_sheet(src, i) {
                    if let Some((r, len)) = parse_ref(src, coord, Some(sheet)) {
                        rewrite(&mut out, src, i, coord, coord + len, r, &shift);
                        i = coord + len;
                        continue;
                    }
                }
                out.push('\'');
                i += 1;
            }
            c if c == '$' || c == '_' || c == '\\' || c.is_alphabetic() => {
                let word_end = scan_word(src, i);
                if word_end > i && b.get(word_end) == Some(&b'!') {
                    // A sheet in another workbook (`[1]Data!A1`) is never the shifted one.
                    let external = i > 0 && b[i - 1] == b']';
                    let sheet = if external { format!("]{}", &src[i..word_end]) } else { src[i..word_end].to_string() };
                    if let Some((r, len)) = parse_ref(src, word_end + 1, Some(sheet)) {
                        rewrite(&mut out, src, i, word_end + 1, word_end + 1 + len, r, &shift);
                        i = word_end + 1 + len;
                        continue;
                    }
                }
                if let Some((r, len)) = parse_ref(src, i, None).filter(|(_, len)| b.get(i + len) != Some(&b'[')) {
                    rewrite(&mut out, src, i, i, i + len, r, &shift);
                    i += len;
                    continue;
                }
                let end = if word_end > i { word_end } else { i + c.len_utf8() };
                out.push_str(&src[i..end]);
                i = end;
            }
            '0'..='9' | '.' => {
                if let Some((r, len)) = parse_ref(src, i, None) {
                    rewrite(&mut out, src, i, i, i + len, r, &shift);
                    i += len;
                } else {
                    out.push(c);
                    i += c.len_utf8();
                }
            }
            _ => {
                out.push(c);
                i += c.len_utf8();
            }
        }
    }
    out
}

/// The sheets a formula names. One of another workbook has that in brackets.
pub(super) fn sheets_named(src: &str) -> Vec<String> {
    let b = src.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        let start = i;
        if b[i] == b'"' {
            i = quoted_end(src, i, b'"').unwrap_or(b.len());
        } else if b[i] == b'[' {
            i = crate::formula::bracket_end(b, i).unwrap_or(b.len());
            if sheet_label(src, i).is_some_and(|(_, end)| b.get(end) == Some(&b'!')) {
                out.push(src[start..i].to_string());
            }
        } else if let Some((name, end)) = sheet_label(src, i) {
            i = end;
            let error = start > 0 && b[start - 1] == b'#';
            if b.get(i) == Some(&b'!') && !error {
                out.extend(name.split(':').map(str::to_string));
            }
        } else {
            i += src[i..].chars().next().map_or(1, char::len_utf8);
        }
    }
    out
}

pub(super) struct SheetRename<'a> {
    old: &'a str,
    new: &'a str,
    quoted: String,
}

impl<'a> SheetRename<'a> {
    pub(super) fn new(old: &'a str, new: &'a str) -> Self {
        Self { old, new, quoted: quote_sheet(new) }
    }

    /// Rewrite only sheet qualifiers, including in formulas the evaluator doesn't understand.
    /// The rest of the original text (coordinates, functions, and whitespace) stays verbatim.
    pub(super) fn formula(&self, src: &str) -> Option<String> {
        let b = src.as_bytes();
        let mut out = String::new();
        let mut copied = 0;
        let mut i = 0;
        while i < b.len() {
            let start = i;
            match b[i] {
                b'"' => {
                    i = quoted_end(src, i, b'"').unwrap_or(b.len());
                    continue;
                }
                b'[' => {
                    i = crate::formula::bracket_end(b, i).unwrap_or(b.len());
                    continue;
                }
                _ => {}
            }
            let Some((first, end)) = sheet_label(src, i) else {
                if b[i] == b'\'' {
                    break;
                }
                i += src[i..].chars().next().unwrap().len_utf8();
                continue;
            };
            i = end;
            // A 3-D reference may quote the two sheet names together or separately.
            let (first, last) = if b.get(i) == Some(&b':') && (b[start] == b'\'' || CellRef::parse(&first).is_none()) {
                if let Some((last, end)) = sheet_label(src, i + 1).filter(|(_, end)| b.get(*end) == Some(&b'!')) {
                    i = end;
                    (first, Some(last))
                } else {
                    (first, None)
                }
            } else {
                (first, None)
            };
            if b.get(i) != Some(&b'!') {
                continue;
            }
            let end = i;
            i += 1;
            // An external workbook qualifier isn't local; neither is the #REF! error token.
            if start > 0 && matches!(b[start - 1], b']' | b'#')
                || first.contains(['[', ']'])
                || last.as_ref().is_some_and(|s| s.contains(['[', ']']))
            {
                continue;
            }
            let (first, last) = match first.split_once(':') {
                Some((a, z)) if last.is_none() => (a, Some(z)),
                _ => (first.as_ref(), last.as_deref()),
            };
            let first_matches = first.eq_ignore_ascii_case(self.old);
            let last_matches = last.is_some_and(|s| s.eq_ignore_ascii_case(self.old));
            if first_matches || last_matches {
                out.push_str(&src[copied..start]);
                if let Some(last) = last {
                    let a = if first_matches { self.new } else { first };
                    let z = if last_matches { self.new } else { last };
                    if quote_sheet(a) == a && quote_sheet(z) == z {
                        out.push_str(&format!("{a}:{z}"));
                    } else {
                        out.push_str(&quote_sheet(&format!("{a}:{z}")));
                    }
                } else {
                    out.push_str(&self.quoted);
                }
                copied = end;
            }
        }
        if copied == 0 {
            return None;
        }
        out.push_str(&src[copied..]);
        Some(out)
    }
}

fn quoted_end(src: &str, start: usize, quote: u8) -> Option<usize> {
    let b = src.as_bytes();
    let mut j = start + 1;
    loop {
        match b.get(j) {
            Some(&c) if c == quote && b.get(j + 1) == Some(&quote) => j += 2,
            Some(&c) if c == quote => return Some(j + 1),
            Some(_) => j += 1,
            None => return None,
        }
    }
}

fn sheet_label(src: &str, start: usize) -> Option<(Cow<'_, str>, usize)> {
    if src.as_bytes().get(start) == Some(&b'\'') {
        let end = quoted_end(src, start, b'\'')?;
        let name = &src[start + 1..end - 1];
        let name = if name.contains('\'') { Cow::Owned(name.replace("''", "'")) } else { Cow::Borrowed(name) };
        Some((name, end))
    } else {
        let end = scan_word(src, start);
        (end > start).then(|| (Cow::Borrowed(&src[start..end]), end))
    }
}

pub(super) fn quoted_sheet(src: &str, i: usize) -> Option<(String, usize)> {
    let (name, end) = sheet_label(src, i)?;
    (src.as_bytes().get(end) == Some(&b'!')).then(|| (name.into_owned(), end + 1))
}

fn scan_word(src: &str, i: usize) -> usize {
    let mut j = i;
    while j < src.len() {
        let ch = src[j..].chars().next().unwrap();
        if ch.is_alphanumeric() || matches!(ch, '_' | '.' | '\\' | '$') {
            j += ch.len_utf8();
        } else {
            break;
        }
    }
    j
}

fn rewrite(out: &mut String, src: &str, start: usize, coord: usize, end: usize, reference: Reference, shift: &FormulaShift<'_>) {
    let same_sheet = reference.sheet.as_ref().map(|s| s.eq_ignore_ascii_case(shift.sheet_name)).unwrap_or(shift.local);
    if !same_sheet {
        out.push_str(&src[start..end]);
        return;
    }
    let Some((a, b)) = shift_ends(reference.start, reference.end, shift.axis, shift.at, shift.n) else {
        out.push_str("#REF!");
        return;
    };
    let coords = write_coords(&a, b.as_ref());
    if coords == src[coord..end] {
        out.push_str(&src[start..end]);
    } else {
        out.push_str(&src[start..coord]);
        out.push_str(&coords);
    }
}

/// A reference at `at`, matching the formula parser: `A1`, `$A$1`, `A1:B2`, `A:C`, `1:3`.
fn parse_ref(src: &str, at: usize, sheet: Option<String>) -> Option<(Reference, usize)> {
    let s = src.as_bytes();
    let (first, n1) = crate::formula::ref_part(s, at)?;
    let mut len = n1;
    let mut end = None;
    if s.get(at + len) == Some(&b':') {
        if let Some((second, n2)) = crate::formula::ref_part(s, at + len + 1) {
            let kind = |p: &RefPart| (p.row.is_some(), p.col.is_some());
            if kind(&first) == kind(&second) {
                end = Some(second);
                len += 1 + n2;
            }
        }
    }
    if end.is_none() && (first.row.is_none() || first.col.is_none()) {
        return None;
    }
    let next = src[at + len..].chars().next();
    if next.is_some_and(|c| c == '(' || c.is_alphanumeric() || c == '_' || c == '.') {
        return None;
    }
    Some((Reference { sheet, start: first, end }, len))
}

/// Applies `patch` to the format of the cell at `at`. Outside borders go around `range`.
pub(super) fn apply_patch(f: &mut crate::CellFormat, patch: &FormatPatch, at: CellRef, range: Range) {
    if let Some(whole) = &patch.whole {
        *f = (**whole).clone();
    }
    if let Some(b) = patch.bold {
        f.font.bold = b;
    }
    if let Some(i) = patch.italic {
        f.font.italic = i;
    }
    if let Some(u) = patch.underline {
        f.font.underline = u.then(|| "single".into());
    }
    if let Some(s) = patch.strike {
        f.font.strike = s;
    }
    if let Some(n) = &patch.font {
        f.font.name = Some(n.clone());
    }
    if let Some(s) = patch.size {
        f.font.size = Some(s.clamp(1.0, 409.0));
    }
    if let Some(c) = &patch.color {
        f.font.color = picked(c);
    }
    if let Some(c) = &patch.fill {
        let fg = picked(c);
        f.fill = crate::Fill { pattern: if fg.is_some() { "solid" } else { "none" }.into(), fg, ..Default::default() };
    }
    if let Some(p) = &patch.pattern {
        super::fills::set_pattern(&mut f.fill, p);
    }
    if let Some(g) = &patch.gradient {
        super::fills::set_gradient(&mut f.fill, g);
    }
    if let Some(a) = &patch.align {
        f.alignment.horizontal = (!a.is_empty()).then(|| a.clone());
    }
    if let Some(a) = &patch.valign {
        f.alignment.vertical = (!a.is_empty() && a != "bottom").then(|| a.clone());
    }
    if let Some(w) = patch.wrap {
        f.alignment.wrap = w;
        f.alignment.shrink &= !w;
    }
    if let Some(s) = patch.shrink {
        f.alignment.shrink = s;
        f.alignment.wrap &= !s;
    }
    f.locked = patch.locked.unwrap_or(f.locked);
    f.hidden = patch.hidden.unwrap_or(f.hidden);
    if let Some(code) = &patch.number_format {
        f.number_format = code.clone();
    }
    let color = patch.border_color.as_deref().and_then(picked);
    let thin = || crate::BorderSide { style: Some(patch.border_style.clone().unwrap_or_else(|| "thin".into())), color: color.clone() };
    if let Some(b) = &patch.borders {
        let none = crate::BorderSide::default;
        match b.as_str() {
            "all" => {
                f.border.top = thin();
                f.border.bottom = thin();
                f.border.left = thin();
                f.border.right = thin();
            }
            "outside" => {
                if at.row == range.start.row {
                    f.border.top = thin();
                }
                if at.row == range.end.row {
                    f.border.bottom = thin();
                }
                if at.col == range.start.col {
                    f.border.left = thin();
                }
                if at.col == range.end.col {
                    f.border.right = thin();
                }
            }
            "bottom" => {
                if at.row == range.end.row {
                    f.border.bottom = thin();
                }
            }
            _ => {
                f.border.top = none();
                f.border.bottom = none();
                f.border.left = none();
                f.border.right = none();
                f.border.diagonal = none();
                (f.border.diagonal_up, f.border.diagonal_down) = (false, false);
            }
        }
    }
    let b = &mut f.border;
    let restyle = |l: &mut crate::BorderSide| {
        if patch.border_color.is_some() {
            l.color.clone_from(&color);
        }
        if patch.border_style.is_some() {
            l.style.clone_from(&patch.border_style);
        }
    };
    if patch.diagonal_up.is_some() || patch.diagonal_down.is_some() {
        b.diagonal_up = patch.diagonal_up.unwrap_or(b.diagonal_up);
        b.diagonal_down = patch.diagonal_down.unwrap_or(b.diagonal_down);
        if !(b.diagonal_up || b.diagonal_down) {
            b.diagonal = Default::default();
        } else if b.diagonal.style.is_none() {
            b.diagonal = thin();
        } else {
            // Both go in one color and style.
            restyle(&mut b.diagonal);
        }
    }
    if patch.borders.is_none() && patch.diagonal_up.or(patch.diagonal_down).is_none() {
        let lines = [&mut b.left, &mut b.right, &mut b.top, &mut b.bottom, &mut b.diagonal];
        lines.into_iter().filter(|l| l.style.is_some()).for_each(restyle);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheet_rename_rewrites_qualifiers_not_formula_literals_or_external_workbooks() {
        let rename = SheetRename { old: "Sheet2", new: "Bob's Data", quoted: quote_sheet("Bob's Data") };
        for (before, after) in [
            ("SUM(sheet2!$a$5 : $b$7, 'SHEET2'!LocalName)", "SUM('Bob''s Data'!$a$5 : $b$7, 'Bob''s Data'!LocalName)"),
            ("_xlfn.FUTURE(Sheet2!A:A, Sheet20!B1, A1:Sheet2!B5)", "_xlfn.FUTURE('Bob''s Data'!A:A, Sheet20!B1, A1:'Bob''s Data'!B5)"),
            (
                "SUM(Sheet2:Last!A1,'First Tab:Sheet2'!A2,First:'Sheet2'!A3)",
                "SUM('Bob''s Data:Last'!A1,'First Tab:Bob''s Data'!A2,'First:Bob''s Data'!A3)",
            ),
            (r#"IF(A1="a ""Sheet2!A1"" b", Sheet2!A1, #REF!)"#, r#"IF(A1="a ""Sheet2!A1"" b", 'Bob''s Data'!A1, #REF!)"#),
        ] {
            assert_eq!(rename.formula(before).as_deref(), Some(after), "{before}");
        }
        for untouched in [
            r#"INDIRECT("Sheet2!A1")"#,
            "Table1[[Sheet2!A1],[escaped '] Sheet2!A1]]",
            "[1]Sheet2!A1 + '[2]Sheet2'!A1 + [3]Start:Sheet2!A5",
            "Sheet20!A1 + 'Not Sheet2'!A1",
        ] {
            assert_eq!(rename.formula(untouched), None, "{untouched}");
        }
        let rename_again = SheetRename { old: "Bob's Data", new: "Q1", quoted: quote_sheet("Q1") };
        assert_eq!(rename_again.formula("'Bob''s Data'!A1").as_deref(), Some("'Q1'!A1"));
    }

    fn adj(src: &str, axis: Axis, at: u32, n: i64) -> String {
        adjust_formula(src, "Data", axis, at, n)
    }

    #[test]
    fn inserted_and_deleted_rows_move_references() {
        assert_eq!(adj("$A$1+A5", Axis::Row, 3, 1), "$A$1+A6");
        assert_eq!(adj("SUM(A1:A10)", Axis::Row, 4, 1), "SUM(A1:A11)", "an insertion inside a range expands it");
        assert_eq!(adj("SUM(Z6:Z8)", Axis::Row, 5, 1), "SUM(Z7:Z9)", "a range at the insertion point moves with it");
        assert_eq!(adj("SUM(A1:A10)", Axis::Row, 0, -1), "SUM(A1:A9)");
        assert_eq!(adj("A1", Axis::Row, 0, -1), "#REF!");
        assert_eq!(adj("Other!A5+A5", Axis::Row, 0, 1), "Other!A5+A6");
        assert_eq!(adj("\"A1\"&A1", Axis::Row, 0, 1), "\"A1\"&A2");
        assert_eq!(adj("Data!A1", Axis::Row, 0, 1), "Data!A2");
        assert_eq!(adj("'Data'!$B$2", Axis::Row, 0, 2), "'Data'!$B$4");
        assert_eq!(adj("'Bob''s'!A1", Axis::Row, 0, 1), "'Bob''s'!A1", "another sheet, even with a quote in the name");
        assert_eq!(adj("Z:Z", Axis::Row, 0, 1), "Z:Z");
        assert_eq!(adj("2:3", Axis::Row, 1, 1), "3:4");
        assert_eq!(adj("A1+B1", Axis::Col, 1, 1), "A1+C1");
        assert_eq!(adj("SUM(B1:D1)", Axis::Col, 2, -1), "SUM(B1:C1)");
        assert_eq!(adj("SUM(A1:A3)+\"A1\"+Other!B2", Axis::Row, 10, 1), "SUM(A1:A3)+\"A1\"+Other!B2");
    }
}
