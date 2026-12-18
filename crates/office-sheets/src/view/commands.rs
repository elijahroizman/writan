//! Editing workbooks: typing into cells, formatting them, columns and rows, merged cells,
//! sheets, the clipboard, find and replace, and undo. Formulas are worked out again after each
//! change.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use office_core::drawing::{Color, Rgb};
use office_core::model::{quote_sheet, Body, CellRef, Origin, Range, Sheet, SheetCell, SheetRow, Value};
use office_core::xml::{ns, Element, Node};
use serde::{Deserialize, Serialize};

use super::{CStep, SheetSel, SheetsView};
use crate::formula::{MovedRange, RefPart, Reference};
use crate::{format_of, set_format, DateSystem, DefinedName};

/// A change to cells' formatting, from the inspector.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormatPatch {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    pub font: Option<String>,
    /// Points.
    pub size: Option<f64>,
    /// `RRGGBB`, or empty for automatic.
    pub color: Option<String>,
    /// `RRGGBB`, or empty for none.
    pub fill: Option<String>,
    /// `left`, `center`, `right`, or empty for general.
    pub align: Option<String>,
    /// `top`, `center`, `bottom`.
    pub valign: Option<String>,
    pub wrap: Option<bool>,
    pub number_format: Option<String>,
    /// `all`, `outside`, `bottom`, `none`.
    pub borders: Option<String>,
}

/// The spreadsheet-only clipboard format, alongside the plain-text values for other apps.
#[derive(Deserialize, Serialize)]
pub struct ClipboardRange {
    source: Range,
    cut: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    move_id: Option<String>,
    #[serde(default)]
    date_1904: bool,
    cells: Vec<(CellRef, ClipboardCell)>,
}

pub(super) struct PendingCut {
    id: String,
    sheet: String,
    source: Range,
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum ClipboardCell {
    Text(String),
    Formula {
        formula: String,
    },
    Value {
        value: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        number_format: Option<String>,
    },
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

    pub(super) fn record_step(&mut self, step: CStep, before: SheetSel) {
        self.record(vec![step], before);
    }

    pub(super) fn record(&mut self, steps: Vec<CStep>, before: SheetSel) {
        let recalculate = steps.iter().any(step_changes_values);
        let mut all_cells_only = true;
        let mut changed_cells: Vec<crate::CellKey> = Vec::new();
        for s in &steps {
            self.note_step_formulas(s);
            match s {
                CStep::Cells { sheet, cells } => {
                    if let Some(calc) = &mut self.calc {
                        if !calc.patch_cells(*sheet, cells) {
                            self.calc = None;
                        }
                    }
                    for (at, _, _) in cells {
                        changed_cells.push((*sheet, at.row, at.col));
                    }
                }
                CStep::Charts { .. } => {}
                CStep::Sheet { .. } | CStep::Book { .. } | CStep::Names { .. } | CStep::Part { .. } => {
                    all_cells_only = false;
                    self.calc = None;
                }
            }
        }
        let after = self.sel;
        self.shared_made(&steps);
        self.history.record(steps, before, after, None);
        if recalculate {
            if all_cells_only {
                self.recalculate_changed(&changed_cells);
            } else {
                self.recalculate();
            }
        }
    }

    /// Changes cells through `f`, recording each cell's before and after.
    pub(super) fn change_cells(&mut self, sheet: usize, cells: &[CellRef], mut f: impl FnMut(&mut SheetsView, CellRef)) {
        let before = self.sel;
        if let Some(step) = self.cell_changes(sheet, cells, &mut f) {
            self.cells_changed(sheet, cells);
            self.record(vec![step], before);
        }
    }

    pub(super) fn cell_changes(&mut self, sheet: usize, cells: &[CellRef], mut f: impl FnMut(&mut SheetsView, CellRef)) -> Option<CStep> {
        let mut steps = Vec::with_capacity(cells.len());
        for &at in cells {
            let old = self.sheets().get(sheet).and_then(|s| s.cell(at)).cloned();
            f(self, at);
            let new = self.sheets().get(sheet).and_then(|s| s.cell(at)).cloned();
            if old != new || old.as_ref().map(|c| c.origin.id()) != new.as_ref().map(|c| c.origin.id()) {
                steps.push((at, old, new));
            }
        }
        if self.cut_on_sheet(sheet).is_some_and(|cut| {
            steps
                .iter()
                .any(|(at, _, new)| cut.source.contains(*at) && new.as_ref().is_some_and(|c| c.formula.is_some() || !c.value.is_empty()))
        }) {
            self.pending_cut = None;
        }
        (!steps.is_empty()).then_some(CStep::Cells { sheet, cells: steps })
    }

    /// Changes a whole sheet through `f` (rows and columns, widths, merges), as one step.
    pub(super) fn change_sheet(&mut self, sheet: usize, f: impl FnOnce(&mut SheetsView)) {
        let Some(before) = self.sheets().get(sheet).cloned() else { return };
        let sel = self.sel;
        f(self);
        let Some(after) = self.sheets().get(sheet).cloned() else { return };
        self.changed(Some(sheet));
        self.record(vec![CStep::Sheet { sheet, before: Box::new(before), after: Box::new(after) }], sel);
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
        f(self);
        let mut steps = shift_tables(&mut self.doc, sheet, &name, axis, at, n);
        for (i, s) in self.sheets_mut().iter_mut().enumerate() {
            if i == sheet {
                continue;
            }
            let old = prepare_shift(s, &name, axis, at, n);
            shift_rules(s, &name, false, axis, at, n);
            if !book && !old.is_empty() {
                let cells = old.into_iter().map(|(at, before)| (at, Some(before), s.cell(at).cloned())).collect();
                steps.push(CStep::Cells { sheet: i, cells });
            }
        }
        let main = if book {
            CStep::Book { before, after: self.sheets().to_vec() }
        } else {
            let before = before.into_iter().next().unwrap();
            CStep::Sheet { sheet, before: Box::new(before), after: Box::new(self.sheets()[sheet].clone()) }
        };
        steps.insert(0, main);
        steps.extend(self.shift_names(&name, axis, at, n));
        self.changed(if book || steps.len() > 1 { None } else { Some(sheet) });
        self.record(steps, sel);
    }

    /// Moves defined names' references to `target` for a row or column insert or delete, in the
    /// names the formulas use and in the workbook XML they're saved in.
    fn shift_names(&mut self, target: &str, axis: Axis, at: u32, n: i64) -> Option<CStep> {
        self.rewrite_names(|name, f| {
            if name.eq_ignore_ascii_case(crate::SIZE_NAME) {
                f.to_string()
            } else {
                adjust_formula_on(f, target, false, axis, at, n)
            }
        })
    }

    pub(super) fn rewrite_names(&mut self, adjust: impl Fn(&str, &str) -> String) -> Option<CStep> {
        let before = crate::names(&self.doc).to_vec();
        let after: Vec<DefinedName> = before.iter().map(|d| DefinedName { formula: adjust(&d.name, &d.formula), ..d.clone() }).collect();
        if after == before {
            return None;
        }
        let old_origin = self.doc.origin.clone();
        if let Some(workbook) = self.doc.origin.get() {
            let mut workbook = workbook.clone();
            if let Some(list) = workbook.child_mut(ns::X, "definedNames") {
                for e in list.elements_mut().filter(|e| e.is(ns::X, "definedName")) {
                    let text = e.text();
                    let next = adjust(e.attr("name").unwrap_or(""), &text);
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

    fn change_book(&mut self, f: impl FnOnce(&mut SheetsView)) {
        self.change_book_with_steps(|v| {
            f(v);
            Vec::new()
        });
    }

    pub(super) fn change_book_with_steps(&mut self, f: impl FnOnce(&mut SheetsView) -> Vec<CStep>) {
        let before = self.sheets().to_vec();
        let sel = self.sel;
        let mut steps = f(self);
        let after = self.sheets().to_vec();
        self.changed(None);
        self.sel.sheet = self.sel.sheet.min(after.len().saturating_sub(1));
        steps.insert(0, CStep::Book { before, after });
        self.record(steps, sel);
    }

    pub fn undo(&mut self) -> bool {
        let Some(e) = self.history.undo() else { return false };
        self.pending_cut = None;
        let mut all_cells_only = self.replica.is_none();
        let mut changed_cells: Vec<crate::CellKey> = Vec::new();
        if self.replica.is_some() {
            if !self.shared_replay(e.steps.iter().rev().map(CStep::inverse).collect()) {
                return false;
            }
            self.calc = None;
        } else {
            for s in e.steps.iter().rev() {
                if let CStep::Cells { sheet, cells } = s {
                    for (at, _, _) in cells {
                        changed_cells.push((*sheet, at.row, at.col));
                    }
                } else if !matches!(s, CStep::Charts { .. }) {
                    all_cells_only = false;
                }
                self.apply(s, true);
            }
            self.journal_made(e.steps.iter().rev().map(CStep::inverse));
        }
        self.sel = e.before;
        // Always worked out again: the history keeps cells with the results they had then, which a
        // volatile formula (RAND, NOW) has since changed.
        if all_cells_only {
            self.recalculate_changed(&changed_cells);
        } else {
            self.calc = None;
            self.recalculate();
        }
        self.changed(None);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(e) = self.history.redo() else { return false };
        self.pending_cut = None;
        let mut all_cells_only = self.replica.is_none();
        let mut changed_cells: Vec<crate::CellKey> = Vec::new();
        if self.replica.is_some() {
            if !self.shared_replay(e.steps.clone()) {
                return false;
            }
            self.calc = None;
        } else {
            for s in &e.steps {
                if let CStep::Cells { sheet, cells } = s {
                    for (at, _, _) in cells {
                        changed_cells.push((*sheet, at.row, at.col));
                    }
                } else if !matches!(s, CStep::Charts { .. }) {
                    all_cells_only = false;
                }
                self.apply(s, false);
            }
            self.journal_made(e.steps.iter().cloned());
        }
        self.sel = e.after;
        // Always worked out again: the history keeps cells with the results they had then, which a
        // volatile formula (RAND, NOW) has since changed.
        if all_cells_only {
            self.recalculate_changed(&changed_cells);
        } else {
            self.calc = None;
            self.recalculate();
        }
        self.changed(None);
        true
    }

    pub(crate) fn apply(&mut self, step: &CStep, undo: bool) {
        self.note_step_formulas(step);
        match step {
            CStep::Cells { sheet, cells } => {
                if let Some(calc) = &mut self.calc {
                    let ok = if undo {
                        let rev: Vec<_> = cells.iter().map(|(at, old, new)| (*at, new.clone(), old.clone())).collect();
                        calc.patch_cells(*sheet, &rev)
                    } else {
                        calc.patch_cells(*sheet, cells)
                    };
                    if !ok {
                        self.calc = None;
                    }
                }
                for (at, old, new) in cells {
                    let target = if undo { old } else { new };
                    if let Some(s) = self.sheets_mut().get_mut(*sheet) {
                        put_cell(s, *at, target.clone());
                    }
                }
            }
            CStep::Sheet { sheet, before, after } => {
                self.calc = None;
                if let Some(s) = self.sheets_mut().get_mut(*sheet) {
                    *s = if undo { (**before).clone() } else { (**after).clone() };
                }
            }
            CStep::Book { before, after } => {
                self.calc = None;
                *self.sheets_mut() = if undo { before.clone() } else { after.clone() };
            }
            CStep::Charts { sheet, before, after } => {
                if let Some(s) = self.sheets_mut().get_mut(*sheet) {
                    s.charts = if undo { before.clone() } else { after.clone() };
                }
            }
            CStep::Names { before, after } => {
                self.calc = None;
                let (names, origin) = if undo { &**before } else { &**after };
                self.doc.origin = origin.clone();
                crate::excel_mut(&mut self.doc).names = names.clone();
            }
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
        self.change_cells(sheet, &[at], |v, at| v.put_input(sheet, at, &input));
    }

    /// Excel's Ctrl+Enter: `input`, typed at `from`, goes into every cell of `range` as one
    /// step. A formula's relative references move with each cell, as Excel's do. Cells whose
    /// validation refuses the value outright keep theirs.
    pub fn fill_input(&mut self, sheet: usize, range: Range, from: CellRef, input: &str) {
        let cells = all_cells(range, 20_000);
        let formula = input.trim_start().strip_prefix('=');
        let input = input.to_string();
        self.change_cells(sheet, &cells, |v, at| {
            let text = match formula {
                Some(f) => {
                    let (dr, dc) = (i64::from(at.row) - i64::from(from.row), i64::from(at.col) - i64::from(from.col));
                    crate::formula::shift(f, dr, dc).map_or_else(|_| input.clone(), |f| format!("={f}"))
                }
                None if v.refusal(sheet, at, &input).is_some_and(|r| r.style == "stop") => return,
                None => input.clone(),
            };
            v.put_input(sheet, at, &text)
        });
    }

    /// Why typing `input` into the cell at `at` would be refused by its data validation.
    /// Formulas aren't checked: their results are only known once they're in.
    pub fn refusal(&self, sheet: usize, at: CellRef, input: &str) -> Option<crate::validation::Refusal> {
        let trimmed = input.trim();
        let system = crate::excel(&self.doc).map(|x| x.date_system).unwrap_or_default();
        if trimmed.starts_with('=') || trimmed.is_empty() {
            return None;
        }
        // A list's own choice is taken as written, before `001` could read as the number 1.
        let rule = crate::validation::at(&self.doc, sheet, at)?;
        if rule.kind == "list" && rule.items(&self.doc, sheet, at, self.now).iter().any(|i| i.to_lowercase() == trimmed.to_lowercase()) {
            return None;
        }
        let value = if trimmed.eq_ignore_ascii_case("true") || trimmed.eq_ignore_ascii_case("false") {
            Value::Bool(trimmed.eq_ignore_ascii_case("true"))
        } else if let Some(n) = crate::check::parse_number(trimmed) {
            Value::Number(n)
        } else if let Some((date, _)) = parse_date(trimmed) {
            Value::Number(crate::dates::to_serial(date, system))
        } else {
            Value::Text(input.into())
        };
        crate::validation::refusal(&self.doc, sheet, at, &value, self.now)
    }

    fn put_input(&mut self, sheet: usize, at: CellRef, input: &str) {
        let trimmed = input.trim();
        let system = crate::excel(&self.doc).map(|x| x.date_system).unwrap_or_default();
        let mut format: Option<&str> = None;
        let (value, formula) = if let Some(f) = trimmed.strip_prefix('=').filter(|f| !f.is_empty()) {
            (Value::Empty, Some(crate::formula::close_brackets(f)))
        } else if trimmed.is_empty() {
            (Value::Empty, None)
        } else if trimmed.eq_ignore_ascii_case("true") || trimmed.eq_ignore_ascii_case("false") {
            (Value::Bool(trimmed.eq_ignore_ascii_case("true")), None)
        } else if let Some(n) = crate::check::parse_number(trimmed) {
            if trimmed.ends_with('%') {
                format = Some("0%");
            } else if let Some(sym) = trimmed.trim_start_matches(['-', '(']).chars().next().filter(|c| matches!(c, '$' | '€' | '£')) {
                format = Some(match sym {
                    '€' => "\"€\"#,##0.00",
                    '£' => "\"£\"#,##0.00",
                    _ => "\"$\"#,##0.00",
                });
            }
            (Value::Number(n), None)
        } else if let Some((date, fmt)) = parse_date(trimmed) {
            format = Some(fmt);
            (Value::Number(crate::dates::to_serial(date, system)), None)
        } else {
            (Value::Text(input.into()), None)
        };
        let Some(s) = self.sheets_mut().get_mut(sheet) else { return };
        let cell = s.cell_mut(at);
        cell.value = value;
        cell.formula = formula.map(Box::new);
        // The cell's markup said what its value was; that no longer holds.
        cell.origin = Default::default();
        self.set_general_format(sheet, at, format);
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
        self.change_cells(sheet, &cells, |v, at| v.clear_cell(sheet, at));
    }

    fn clear_cell(&mut self, sheet: usize, at: CellRef) {
        if let Some(s) = self.sheets_mut().get_mut(sheet) {
            let c = s.cell_mut(at);
            c.value = Value::Empty;
            c.formula = None;
            c.origin = Default::default();
        }
    }

    // ---- formatting ----

    /// Formats every cell in a range (empty ones too, as Excel does).
    pub fn format(&mut self, sheet: usize, range: Range, patch: &FormatPatch) {
        let cells = all_cells(range, 20_000);
        let p = patch.clone();
        let (r0, r1, c0, c1) = (range.start.row, range.end.row, range.start.col, range.end.col);
        let mut style_map: HashMap<Option<u32>, Option<u32>> = HashMap::new();
        let no_borders = p.borders.is_none();
        self.change_cells(sheet, &cells, |v, at| {
            let old_style = crate::sheet(&v.doc, sheet).and_then(|s| s.cell(at)).and_then(|c| c.style);
            if no_borders {
                if let Some(&new_style) = style_map.get(&old_style) {
                    if let Some(s) = crate::sheet_mut(&mut v.doc, sheet) {
                        s.cell_mut(at).style = new_style;
                    }
                    return;
                }
            }
            let mut f = format_of(&v.doc, sheet, at);
            if let Some(b) = p.bold {
                f.font.bold = b;
            }
            if let Some(i) = p.italic {
                f.font.italic = i;
            }
            if let Some(u) = p.underline {
                f.font.underline = u.then(|| "single".into());
            }
            if let Some(s) = p.strike {
                f.font.strike = s;
            }
            if let Some(n) = &p.font {
                f.font.name = Some(n.clone());
            }
            if let Some(s) = p.size {
                f.font.size = Some(s.clamp(1.0, 409.0));
            }
            if let Some(c) = &p.color {
                f.font.color = Rgb::parse(c).map(Color::rgb);
            }
            if let Some(c) = &p.fill {
                match Rgb::parse(c) {
                    Some(rgb) => {
                        f.fill.pattern = "solid".into();
                        f.fill.fg = Some(Color::rgb(rgb));
                    }
                    None => {
                        f.fill.pattern = "none".into();
                        f.fill.fg = None;
                    }
                }
            }
            if let Some(a) = &p.align {
                f.alignment.horizontal = (!a.is_empty()).then(|| a.clone());
            }
            if let Some(a) = &p.valign {
                f.alignment.vertical = (!a.is_empty() && a != "bottom").then(|| a.clone());
            }
            if let Some(w) = p.wrap {
                f.alignment.wrap = w;
            }
            if let Some(code) = &p.number_format {
                f.number_format = code.clone();
            }
            if let Some(b) = &p.borders {
                let thin = || crate::BorderSide { style: Some("thin".into()), color: None };
                let none = crate::BorderSide::default;
                match b.as_str() {
                    "all" => {
                        f.border.top = thin();
                        f.border.bottom = thin();
                        f.border.left = thin();
                        f.border.right = thin();
                    }
                    "outside" => {
                        if at.row == r0 {
                            f.border.top = thin();
                        }
                        if at.row == r1 {
                            f.border.bottom = thin();
                        }
                        if at.col == c0 {
                            f.border.left = thin();
                        }
                        if at.col == c1 {
                            f.border.right = thin();
                        }
                    }
                    "bottom" => {
                        if at.row == r1 {
                            f.border.bottom = thin();
                        }
                    }
                    _ => {
                        f.border.top = none();
                        f.border.bottom = none();
                        f.border.left = none();
                        f.border.right = none();
                    }
                }
            }
            set_format(&mut v.doc, sheet, at, &f);
            if no_borders {
                let new_style = crate::sheet(&v.doc, sheet).and_then(|s| s.cell(at)).and_then(|c| c.style);
                style_map.insert(old_style, new_style);
            }
        });
    }

    // ---- columns and rows ----

    /// Sets a column's width in pixels (`None`: back to the default).
    pub fn set_column_width(&mut self, sheet: usize, col: u32, px: Option<f64>) {
        self.change_sheet(sheet, |v| crate::set_column_width(&mut v.doc, sheet, col, px.map(|p| ((p - 5.0) / 7.0).max(0.0))));
    }

    /// Sets a row's height in pixels (`None`: back to the default).
    pub fn set_row_height(&mut self, sheet: usize, row: u32, px: Option<f64>) {
        self.change_sheet(sheet, |v| crate::set_row_height(&mut v.doc, sheet, row, px.map(|p| p * 72.0 / 96.0)));
    }

    /// Keeps the first `rows` rows and `cols` columns on screen while the rest scrolls.
    /// Zero for both unfreezes. One undo step.
    pub fn freeze(&mut self, sheet: usize, rows: u32, cols: u32) {
        if sheet >= self.sheets().len() {
            return;
        }
        let g = self.grid(sheet);
        let (rows, cols) = (rows.min(g.rows.saturating_sub(1)), cols.min(g.cols.saturating_sub(1)));
        if g.frozen == (rows, cols) {
            return;
        }
        self.change_sheet(sheet, |v| crate::set_frozen(&mut v.doc, sheet, rows, cols));
    }

    /// Inserts `n` rows above row `at` (or deletes `n` rows from it, for a negative `n`).
    pub fn shift_rows(&mut self, sheet: usize, at: u32, n: i64) {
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
            let Some(s) = v.sheets_mut().get_mut(sheet) else { return };
            // Shared followers keep their formula only on the group's origin. Copy every formula in a
            // group that this shift touches before those origins are cleared, and move references the
            // way inserting or deleting rows does.
            let name = s.name.clone();
            prepare_shift(s, &name, Axis::Row, at, n);
            super::charts::shift_charts(s, true, at, n, |f| adjust_formula(f, &name, Axis::Row, at, n));
            shift_rules(s, &name, true, Axis::Row, at, n);
            super::charts::shift_other_chart_refs(v.sheets_mut(), sheet, |f| adjust_formula(f, &name, Axis::Row, at, n));
            let Some(s) = v.sheets_mut().get_mut(sheet) else { return };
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
                        c.origin = Default::default();
                    }
                }
            }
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
        });
    }

    /// Inserts `n` columns left of column `at` (or deletes `n` from it, for a negative `n`).
    pub fn shift_cols(&mut self, sheet: usize, at: u32, n: i64) {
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
            let Some(s) = v.sheets_mut().get_mut(sheet) else { return };
            let name = s.name.clone();
            prepare_shift(s, &name, Axis::Col, at, n);
            super::charts::shift_charts(s, false, at, n, |f| adjust_formula(f, &name, Axis::Col, at, n));
            shift_rules(s, &name, true, Axis::Col, at, n);
            super::charts::shift_other_chart_refs(v.sheets_mut(), sheet, |f| adjust_formula(f, &name, Axis::Col, at, n));
            let Some(s) = v.sheets_mut().get_mut(sheet) else { return };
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
                        c.origin = Default::default();
                    }
                }
                r.origin = clear_attr(&r.origin, "spans");
            }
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
        });
    }

    /// Sets how many rows and columns a sheet shows. It never shows fewer than it has in use.
    pub fn set_sheet_size(&mut self, sheet: usize, rows: u32, cols: u32) {
        let size = (rows.clamp(1, crate::MAX_ROWS), cols.clamp(1, crate::MAX_COLS));
        if self.sheets().get(sheet).is_none_or(|s| s.size == Some(size)) {
            return;
        }
        self.change_sheet(sheet, |v| {
            if let Some(s) = v.sheets_mut().get_mut(sheet) {
                s.size = Some(size);
            }
        });
    }

    /// Merges a range (keeping the top-left value), or unmerges any merge it touches.
    pub fn toggle_merge(&mut self, sheet: usize, range: Range) {
        self.change_sheet(sheet, |v| {
            let Some(s) = v.sheets_mut().get_mut(sheet) else { return };
            let touching: Vec<usize> = s.merges.iter().enumerate().filter(|(_, m)| overlaps(m, &range)).map(|(i, _)| i).collect();
            if !touching.is_empty() {
                for i in touching.into_iter().rev() {
                    s.merges.remove(i);
                }
                return;
            }
            if range.start == range.end {
                return;
            }
            for r in &mut s.rows {
                if r.index < range.start.row || r.index > range.end.row {
                    continue;
                }
                for c in &mut r.cells {
                    let at = CellRef::new(r.index, c.col);
                    if range.contains(at) && at != range.start {
                        c.value = Value::Empty;
                        c.formula = None;
                    }
                }
            }
            s.merges.push(range);
        });
    }

    // ---- sheets ----

    pub fn add_sheet(&mut self) {
        let n = self.sheets().len();
        let name =
            (n + 1..).map(|k| format!("Sheet{k}")).find(|name| !self.sheets().iter().any(|s| s.name.eq_ignore_ascii_case(name))).unwrap();
        self.change_book(|v| v.sheets_mut().push(Sheet::new(name)));
        self.sel = SheetSel { sheet: n, ..Default::default() };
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
        self.change_book_with_steps(|v| {
            let rename = SheetRename { old: &old, new: &name, quoted: quote_sheet(&name) };
            for s in v.sheets_mut() {
                rename_sheet_references(s, &rename);
            }
            let mut steps = rename_package_references(&mut v.doc, &rename);
            steps.extend(v.rewrite_names(|_, f| rename.formula(f).unwrap_or_else(|| f.to_string())));
            v.sheets_mut()[sheet].name = name;
            steps
        });
    }

    /// Deletes a sheet; a workbook keeps at least one.
    /// Deletes a sheet and selects the nearest shown sheet before it, else after it. A
    /// workbook keeps at least one shown sheet, as Excel requires.
    pub fn delete_sheet(&mut self, sheet: usize) {
        let shown = |i: &usize| self.sheets().get(*i).is_some_and(|s| !s.hidden);
        let Some(next) = (0..sheet).rev().find(shown).or_else(|| (sheet + 1..self.sheets().len()).find(shown)) else {
            return;
        };
        self.cancel_cut_on_sheet(sheet);
        self.change_book(|v| {
            v.sheets_mut().remove(sheet);
        });
        self.sel = SheetSel { sheet: if next > sheet { next - 1 } else { next }, ..Default::default() };
    }

    pub fn move_sheet(&mut self, from: usize, to: usize) {
        let n = self.sheets().len();
        if from >= n || to >= n || from == to {
            return;
        }
        self.change_book(|v| {
            let s = v.sheets_mut().remove(from);
            v.sheets_mut().insert(to, s);
        });
        self.sel.sheet = to;
    }

    // ---- clipboard ----

    fn cut_on_sheet(&self, sheet: usize) -> Option<&PendingCut> {
        self.pending_cut.as_ref().filter(|cut| self.sheets().get(sheet).is_some_and(|s| s.name == cut.sheet))
    }

    /// The id of the cut that a paste would move, while its cells are untouched since.
    pub fn pending_cut_id(&self) -> Option<&str> {
        self.pending_cut.as_ref().map(|cut| cut.id.as_str())
    }

    fn cancel_cut_on_sheet(&mut self, sheet: usize) {
        if self.cut_on_sheet(sheet).is_some() {
            self.pending_cut = None;
        }
    }

    /// A range as displayed TSV, plus spreadsheet data for formulas and cuts.
    pub fn copy(&self, sheet: usize, range: Range, move_id: Option<&str>) -> (String, Option<ClipboardRange>) {
        let range = clipboard_bounds(range);
        let mut cells = Vec::new();
        let mut has_formula = false;
        if let Some(s) = self.sheets().get(sheet) {
            let mut reader = crate::SheetFormulas::new(s);
            for row in s.rows.iter().filter(|r| (range.start.row..=range.end.row).contains(&r.index)) {
                for cell in row.cells.iter().filter(|c| (range.start.col..=range.end.col).contains(&c.col)) {
                    let at = CellRef::new(row.index, cell.col);
                    if let Some(formula) = reader.read(at, cell) {
                        has_formula = true;
                        cells.push((at, ClipboardCell::Formula { formula }));
                    } else if move_id.is_some() && !cell.value.is_empty() {
                        let code = format_of(&self.doc, sheet, at).number_format;
                        let number_format = (code != "General").then_some(code);
                        cells.push((at, ClipboardCell::Value { value: cell.value.clone(), number_format }));
                    }
                }
            }
        }
        let mut clipboard = (has_formula || move_id.is_some()).then(|| ClipboardRange {
            source: range,
            cut: move_id.is_some(),
            move_id: move_id.map(str::to_string),
            date_1904: move_id.is_some() && crate::excel(&self.doc).is_some_and(|x| x.date_system == DateSystem::From1904),
            cells,
        });
        let mut formulas =
            clipboard.as_mut().filter(|c| !c.cut).map(|c| std::mem::take(&mut c.cells).into_iter().collect::<HashMap<_, _>>());
        let mut text = String::new();
        let sheet_ref = self.sheets().get(sheet);
        let date_system = crate::excel(&self.doc).map(|x| x.date_system).unwrap_or_default();
        for r in range.start.row..=range.end.row {
            let row_ref = sheet_ref.and_then(|s| s.rows.binary_search_by_key(&r, |row| row.index).ok().map(|i| &s.rows[i]));
            for c in range.start.col..=range.end.col {
                if c > range.start.col {
                    text.push('\t');
                }
                let cell = row_ref.and_then(|row| row.cells.binary_search_by_key(&c, |cell| cell.col).ok().map(|i| &row.cells[i]));
                let Some(cell) = cell else { continue };
                if cell.value.is_empty() {
                    continue;
                }
                let code = crate::excel(&self.doc)
                    .map(|x| x.styles.format(cell.style.unwrap_or(0)).number_format)
                    .unwrap_or_else(|| "General".into());
                let display = crate::numfmt::format(&cell.value, &code, date_system).text;
                push_tsv_field(&mut text, &display);
                if let (Some(clipboard), Some(formulas)) = (&mut clipboard, &mut formulas) {
                    let at = CellRef::new(r, c);
                    if let Some(cell) = formulas.remove(&at) {
                        clipboard.cells.push((at, cell));
                    } else if !display.is_empty() {
                        clipboard.cells.push((at, ClipboardCell::Text(display)));
                    }
                }
            }
            text.push('\n');
        }
        (text, clipboard)
    }

    /// Clear the cut cells and remember which clipboard item can retarget this workbook.
    pub fn cut(&mut self, sheet: usize, range: Range, move_id: String) {
        let source = clipboard_bounds(range);
        let Some(s) = self.sheets().get(sheet) else { return };
        let sheet_name = s.name.clone();
        let mut cells = existing_cells(Some(s), source);
        let formulas = move_formula_edits(s, Some(source), None);
        cells.extend(formulas.keys().copied());
        self.change_cells(sheet, &cells, |v, at| {
            if let Some(formula) = formulas.get(&at) {
                let cell = v.sheets_mut()[sheet].cell_mut(at);
                cell.formula = Some(Box::new(formula.clone()));
                drop_formula_markup(&mut cell.origin);
            } else {
                v.clear_cell(sheet, at);
            }
        });
        self.pending_cut = Some(PendingCut { id: move_id, sheet: sheet_name, source });
    }

    /// Pastes a range at `at`; a single cell fills the selection.
    pub fn paste(&mut self, sheet: usize, at: Range, text: &str, clipboard: Option<ClipboardRange>) {
        if let Some(clipboard) = clipboard {
            self.paste_clipboard(sheet, at, clipboard);
            return;
        }
        let rows = parse_tsv(text);
        if rows.is_empty() {
            return;
        }
        let single = rows.len() == 1 && rows[0].len() == 1;
        let cells = if single {
            all_cells(at, 20_000)
        } else {
            rows.iter()
                .enumerate()
                .flat_map(|(r, row)| (0..row.len()).map(move |c| CellRef::new(at.start.row + r as u32, at.start.col + c as u32)))
                .collect()
        };
        self.change_cells(sheet, &cells, |v, dest| {
            let (r, c) = if single { (0, 0) } else { (dest.row - at.start.row, dest.col - at.start.col) };
            v.put_input(sheet, dest, &rows[r as usize][c as usize]);
        });
    }

    fn paste_clipboard(&mut self, sheet: usize, at: Range, clipboard: ClipboardRange) {
        let source = clipboard.source;
        let end = CellRef::new(
            at.start.row.saturating_add(source.end.row - source.start.row),
            at.start.col.saturating_add(source.end.col - source.start.col),
        );
        let destination = Range { start: at.start, end };
        let local_cut = self
            .pending_cut
            .as_ref()
            .filter(|cut| clipboard.cut && clipboard.move_id.as_deref() == Some(cut.id.as_str()) && source == cut.source);
        if local_cut.is_some() && (end.row > 1_048_575 || end.col > 16_383 || sheet >= self.sheets().len()) {
            return;
        }
        let moved = local_cut
            .and_then(|cut| Some(MovedRange { source, from_sheet: &cut.sheet, to: at.start, to_sheet: &self.sheets().get(sheet)?.name }));
        let single = source.start == source.end && moved.is_none();
        let inputs: HashMap<_, _> = clipboard
            .cells
            .into_iter()
            .filter(|(src, _)| source.contains(*src))
            .filter_map(|(src, cell)| {
                let row = at.start.row.checked_add(src.row - source.start.row)?;
                let col = at.start.col.checked_add(src.col - source.start.col)?;
                let cell = match (&moved, cell) {
                    (Some(m), ClipboardCell::Formula { formula }) => {
                        ClipboardCell::Formula { formula: m.rewrite(&formula, m.from_sheet, m.to_sheet).unwrap_or(formula) }
                    }
                    (_, cell) => cell,
                };
                Some((CellRef::new(row, col), (src, cell)))
            })
            .collect();
        let cells = if single {
            all_cells(at, 20_000)
        } else {
            let mut cells = existing_cells(self.sheets().get(sheet), destination);
            cells.extend(inputs.keys().copied());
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
        let keep_cut_formula_text = moved.is_some() || (clipboard.cut && clipboard.move_id.is_none());
        let from_dates = if clipboard.date_1904 { DateSystem::From1904 } else { DateSystem::From1900 };
        let to_dates = crate::excel(&self.doc).map(|x| x.date_system).unwrap_or_default();
        let paste = |v: &mut SheetsView, dest| match inputs.get(&if single { at.start } else { dest }) {
            Some((_, ClipboardCell::Text(input))) => v.put_input(sheet, dest, input),
            Some((_, ClipboardCell::Value { value, number_format })) => {
                let Some(s) = v.sheets_mut().get_mut(sheet) else { return };
                let cell = s.cell_mut(dest);
                cell.value = match value {
                    Value::Number(n)
                        if from_dates != to_dates && number_format.as_deref().is_some_and(|f| crate::numfmt::has_calendar_date(f, *n)) =>
                    {
                        let n = crate::dates::from_serial(n.trunc(), from_dates)
                            .map(|day| crate::dates::to_serial(day, to_dates) + n.fract())
                            .unwrap_or(*n);
                        Value::Number(n)
                    }
                    _ => value.clone(),
                };
                cell.formula = None;
                cell.origin = Default::default();
                v.set_general_format(sheet, dest, number_format.as_deref());
            }
            Some((src, ClipboardCell::Formula { formula })) => {
                let Some(s) = v.sheets_mut().get_mut(sheet) else { return };
                let cell = s.cell_mut(dest);
                cell.value = Value::Empty;
                cell.formula = Some(Box::new(if keep_cut_formula_text {
                    formula.clone()
                } else {
                    crate::formula::shift(formula, i64::from(dest.row) - i64::from(src.row), i64::from(dest.col) - i64::from(src.col))
                        .unwrap_or_else(|_| formula.clone())
                }));
                cell.origin = Default::default();
            }
            None => v.put_input(sheet, dest, ""),
        };
        let Some(dependents) = dependents else {
            self.change_cells(sheet, &cells, paste);
            return;
        };
        self.pending_cut = None;
        let before = self.sel;
        let mut steps = self.cell_changes(sheet, &cells, paste).into_iter().collect::<Vec<_>>();
        for (sheet, edits) in dependents.into_iter().enumerate() {
            let mut cells: Vec<_> = edits.keys().copied().collect();
            cells.sort_unstable();
            steps.extend(self.cell_changes(sheet, &cells, |v, at| {
                let cell = v.sheets_mut()[sheet].cell_mut(at);
                cell.formula = Some(Box::new(edits[&at].clone()));
                drop_formula_markup(&mut cell.origin);
            }));
        }
        if !steps.is_empty() {
            self.changed(None);
            self.record(steps, before);
        }
    }

    // ---- find and replace ----

    /// Cells showing `query` (any case), in reading order, on every sheet: (sheet, cell).
    pub fn find(&self, query: &str) -> Vec<(usize, CellRef)> {
        let mut out = Vec::new();
        if query.is_empty() {
            return out;
        }
        for (si, s) in self.sheets().iter().enumerate() {
            for r in &s.rows {
                for c in &r.cells {
                    let at = CellRef::new(r.index, c.col);
                    if office_engine::text::contains_ci(&crate::display(&self.doc, si, at), query) {
                        out.push((si, at));
                    }
                }
            }
        }
        out
    }

    /// Replaces `query` (any case) with `by` in the given cells' values (not formulas).
    /// Returns how many cells were actually changed.
    pub fn replace(&mut self, matches: &[(usize, CellRef)], query: &str, by: &str) -> usize {
        let mut by_sheet: std::collections::BTreeMap<usize, Vec<CellRef>> = Default::default();
        for (s, c) in matches {
            by_sheet.entry(*s).or_default().push(*c);
        }
        let mut replaced = 0usize;
        self.history.begin_group(self.sel);
        for (sheet, cells) in by_sheet {
            let (q, b) = (query.to_string(), by.to_string());
            self.change_cells(sheet, &cells, |v, at| {
                if crate::formula(&v.doc, sheet, at).is_some() {
                    return;
                }
                let text = v.cell_info(sheet, at).input;
                let (next, any) = office_engine::text::replace_ci(&text, &q, &b);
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

/// Whether a recorded step can change what a formula comes to: a cell's value or formula (a
/// cell's origin can carry the markup of a shared formula the `formula` field doesn't hold), a
/// sheet's name, merges or tables, or the sheets, defined names and imported parts the formulas
/// read. Steps that only change presentation — styles, number formats, column widths, row
/// heights, a sheet's shown size, charts — leave every calculated value as it was, so the
/// workbook isn't worked out again.
fn step_changes_values(step: &CStep) -> bool {
    match step {
        CStep::Cells { cells, .. } => cells.iter().any(|(_, old, new)| cell_changes_values(old.as_ref(), new.as_ref())),
        CStep::Sheet { before, after, .. } => sheet_changes_values(before, after),
        CStep::Book { .. } | CStep::Names { .. } | CStep::Part { .. } => true,
        CStep::Charts { .. } => false,
    }
}

fn cell_changes_values(old: Option<&SheetCell>, new: Option<&SheetCell>) -> bool {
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

/// Puts a cell back as it was (or removes it).
pub(crate) fn put_cell(s: &mut Sheet, at: CellRef, cell: Option<SheetCell>) {
    match cell {
        Some(c) => *s.cell_mut(at) = c,
        None => {
            if let Ok(i) = s.rows.binary_search_by_key(&at.row, |r| r.index) {
                s.rows[i].cells.retain(|c| c.col != at.col);
                // A row made for the cell goes with it, so taking a change back leaves the sheet
                // as it was. A row read from the file keeps its markup (its height).
                if s.rows[i].cells.is_empty() && s.rows[i].origin.get().is_none() {
                    s.rows.remove(i);
                }
            }
        }
    }
}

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
fn all_cells(range: Range, max: usize) -> Vec<CellRef> {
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

/// Writes a cell's text for the clipboard as Excel does: quoted, with its quotes doubled,
/// when it holds a tab, a line break or a quote, so other apps read it as one cell.
fn push_tsv_field(out: &mut String, field: &str) {
    if field.contains(['\t', '\n', '\r', '"']) {
        out.push('"');
        out.push_str(&field.replace('"', "\"\""));
        out.push('"');
    } else {
        out.push_str(field);
    }
}

/// Splits tab-separated text from the clipboard into rows of cells. A cell that starts with
/// a quote runs to its closing quote, across tabs and line breaks, with `""` for a quote, as
/// Excel, LibreOffice and Google Sheets write cells that hold them. A quote that doesn't
/// close a cell is kept as text. Line breaks at the end are dropped.
pub(super) fn parse_tsv(text: &str) -> Vec<Vec<String>> {
    let text = text.trim_end_matches(['\n', '\r']);
    let mut rows = vec![];
    let mut row = vec![];
    let mut rest = text;
    loop {
        let mut field = String::new();
        let mut quoted = false;
        if let Some(body) = rest.strip_prefix('"') {
            // Find the closing quote: one not doubled, followed by a tab, a line break or the end.
            let mut out = String::new();
            let mut chars = body.char_indices().peekable();
            while let Some((i, ch)) = chars.next() {
                if ch != '"' {
                    out.push(ch);
                    continue;
                }
                if matches!(chars.peek(), Some((_, '"'))) {
                    chars.next();
                    out.push('"');
                    continue;
                }
                let after = &body[i + 1..];
                if after.is_empty() || after.starts_with(['\t', '\n', '\r']) {
                    field = out;
                    rest = after;
                    quoted = true;
                }
                break;
            }
        }
        if !quoted {
            let end = rest.find(['\t', '\n']).unwrap_or(rest.len());
            field = rest[..end].trim_end_matches('\r').to_string();
            rest = &rest[end..];
        }
        row.push(field);
        let rest_trimmed = rest.strip_prefix('\r').unwrap_or(rest);
        if let Some(r) = rest_trimmed.strip_prefix('\t') {
            rest = r;
        } else if let Some(r) = rest_trimmed.strip_prefix('\n') {
            rows.push(std::mem::take(&mut row));
            rest = r;
        } else {
            rows.push(row);
            break;
        }
    }
    rows
}

fn overlaps(a: &Range, b: &Range) -> bool {
    a.start.row <= b.end.row && b.start.row <= a.end.row && a.start.col <= b.end.col && b.start.col <= a.end.col
}

fn clear_attr(o: &office_core::model::Origin, k: &str) -> office_core::model::Origin {
    match o.get() {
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

fn rename_sheet_references(sheet: &mut Sheet, rename: &SheetRename<'_>) {
    for row in &mut sheet.rows {
        for cell in &mut row.cells {
            if let Some(next) = cell.formula.as_deref().and_then(|f| rename.formula(f)) {
                // Shared followers still use their leader at the same offset.
                set_formula_markup(&mut cell.origin, &next);
                cell.formula = Some(Box::new(next));
            }
        }
    }
    for chart in &mut sheet.charts {
        for series in &mut chart.series {
            for formula in [series.name_ref.as_mut(), series.categories.as_mut(), Some(&mut series.values)].into_iter().flatten() {
                if let Some(next) = rename.formula(formula) {
                    *formula = next;
                }
            }
        }
    }
    let Some(root) = sheet.origin.get() else { return };
    if !root
        .elements()
        .any(|e| matches!(e.local.as_str(), "conditionalFormatting" | "dataValidations" | "dataConsolidate" | "hyperlinks" | "extLst"))
    {
        return;
    }
    let mut root = root.clone();
    let mut changed = false;
    for e in root.elements_mut() {
        match e.local.as_str() {
            "conditionalFormatting" | "dataValidations" | "extLst" => {
                const XM: &str = "http://schemas.microsoft.com/office/excel/2006/main";
                changed |= rewrite_formula_nodes(e, &|f| rename.formula(f), |node| {
                    node.is(XM, "f") || ["formula", "formula1", "formula2"].iter().any(|name| node.is(ns::X, name))
                });
            }
            "dataConsolidate" => {
                if let Some(refs) = e.child_mut(ns::X, "dataRefs") {
                    for source in refs.elements_mut().filter(|node| node.is(ns::X, "dataRef")) {
                        changed |= rename_source_sheet(source, rename);
                    }
                }
            }
            "hyperlinks" => {
                for link in e.elements_mut().filter(|e| e.is(ns::X, "hyperlink") && e.attr_ns(ns::R, "id").is_none()) {
                    if let Some(next) = link.attr("location").and_then(|f| rename.formula(f)) {
                        link.set_attr("", "location", next);
                        changed = true;
                    }
                }
            }
            _ => {}
        }
    }
    if changed {
        sheet.origin = Origin::new(root);
    }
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
    for child in el.elements_mut() {
        changed |= rewrite_formula_nodes(child, rewrite, is_formula);
    }
    changed
}

fn is_table_formula(el: &Element) -> bool {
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
    const PIVOT: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.pivotCacheDefinition+xml";
    let Some(pkg) = &mut doc.package else { return Vec::new() };
    let changes: Vec<_> = pkg
        .part_names()
        .filter_map(|name| {
            let media_type = pkg.content_type(name)?;
            if !matches!(media_type, TABLE | PIVOT) {
                return None;
            }
            let mut xml = pkg.xml(name).ok()?;
            let changed = if media_type == TABLE {
                rewrite_formula_nodes(&mut xml.root, &|f| rename.formula(f), is_table_formula)
            } else {
                let source = xml.root.child_mut(ns::X, "cacheSource")?.child_mut(ns::X, "worksheetSource")?;
                rename_source_sheet(source, rename)
            };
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
        .collect()
}

fn shift_tables(doc: &mut office_core::model::Document, sheet: usize, target: &str, axis: Axis, at: u32, n: i64) -> Vec<CStep> {
    let Body::Workbook { sheets } = &mut doc.body else { return Vec::new() };
    let Some(pkg) = &mut doc.package else { return Vec::new() };
    let mut steps = Vec::new();
    for (i, s) in sheets.iter_mut().enumerate() {
        let shift = FormulaShift { sheet_name: target, local: i == sheet, axis, at, n };
        steps.extend(shift_sheet_tables(s, pkg, &shift));
    }
    steps
}

fn shift_sheet_tables(s: &mut Sheet, pkg: &mut office_core::opc::Package, shift: &FormulaShift<'_>) -> Vec<CStep> {
    use office_core::formats::common::rel_attr;

    let mut steps = Vec::new();
    let mut removed = Vec::new();
    let rewrite = |f: &str| {
        let next = adjust_formula_on(f, shift.sheet_name, shift.local, shift.axis, shift.at, shift.n);
        (next != f).then_some(next)
    };
    for (id, part) in crate::tables::parts(pkg, s) {
        let Ok(mut xml) = pkg.xml(&part) else { continue };
        if !xml.root.is(ns::X, "table") {
            continue;
        }
        let resized = if shift.local {
            let res = match shift.axis {
                Axis::Row => shift_table_rows(&mut xml.root, shift.at, shift.n),
                Axis::Col => shift_table_cols(&mut xml.root, shift.at, shift.n),
            };
            let Some(resized) = res else {
                removed.push(id);
                continue;
            };
            resized
        } else {
            false
        };
        let rewritten = rewrite_formula_nodes(&mut xml.root, &rewrite, is_table_formula);
        if !resized && !rewritten {
            continue;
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

fn shift_table_filters(el: &mut Element, shifted: &impl Fn(Range) -> Option<Range>, col_shift: Option<(Range, Range, u32, i64)>) {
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
/// (`local`), the ranges the rules cover. A rule whose ranges are all deleted goes with them.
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
    for el in root.elements_mut().filter(|e| matches!(e.local.as_str(), "conditionalFormatting" | "dataValidations" | "extLst")) {
        walk(el, &sqref, &rebase, &formula, (0, 0));
        changed = true;
    }
    root.children.retain(
        |c| !matches!(c, Node::Element(e) if e.local == "conditionalFormatting" && e.attr("sqref").is_some_and(|v| v.trim().is_empty())),
    );
    if changed {
        s.origin = office_core::model::Origin::new(root);
    }
}

/// A date as typed: `2026-01-31` or `1/31/2026`, with the format to show it in.
/// A date as typed into a cell (`2026-01-31` or `1/31/2026`), and the format it was typed in.
pub(crate) fn parse_typed_date(s: &str) -> Option<(crate::DateTime, &'static str)> {
    parse_date(s)
}

fn parse_date(s: &str) -> Option<(crate::DateTime, &'static str)> {
    let parts: Vec<&str> = s.split(['-', '/']).collect();
    if parts.len() != 3 || !parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    let n: Vec<i32> = parts.iter().map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let (y, m, d, fmt) = if s.contains('-') && parts[0].len() == 4 {
        (n[0], n[1], n[2], "yyyy-mm-dd")
    } else if s.contains('/') && parts[2].len() == 4 {
        (n[2], n[0], n[1], "m/d/yyyy")
    } else {
        return None;
    };
    if !(1900..=9999).contains(&y) || !(1..=12).contains(&m) {
        return None;
    }
    // 1900 is not a leap year. A day the month doesn't have stays text, as Excel keeps it.
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if !(1..=days[m as usize - 1]).contains(&d) {
        return None;
    }
    Some((crate::DateTime::date(y, m as u32, d as u32), fmt))
}

#[derive(Clone, Copy)]
enum Axis {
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
/// only part of it shrinks it; a range that disappears entirely is `None`.
fn map_span(a: u32, b: u32, at: u32, n: i64, max: u32) -> Option<(u32, u32)> {
    let (lo, hi, flipped) = if a <= b { (a, b, false) } else { (b, a, true) };
    let (nlo, nhi) = if n > 0 {
        let add = u32::try_from(n).ok()?;
        if lo >= at {
            (lo.checked_add(add)?, hi.checked_add(add)?)
        } else if hi >= at {
            (lo, hi.checked_add(add)?)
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
fn adjust_formula_on(src: &str, sheet_name: &str, local: bool, axis: Axis, at: u32, n: i64) -> String {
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
                const ERRORS: [&str; 8] = ["#NULL!", "#DIV/0!", "#VALUE!", "#REF!", "#NAME?", "#NUM!", "#N/A", "#GETTING_DATA"];
                if let Some(e) = ERRORS.iter().find(|e| src[i..].to_ascii_uppercase().starts_with(**e)) {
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

struct SheetRename<'a> {
    old: &'a str,
    new: &'a str,
    quoted: String,
}

impl SheetRename<'_> {
    /// Rewrite only sheet qualifiers, including in formulas the evaluator doesn't understand.
    /// The rest of the original text (coordinates, functions, and whitespace) stays verbatim.
    fn formula(&self, src: &str) -> Option<String> {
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

fn quoted_sheet(src: &str, i: usize) -> Option<(String, usize)> {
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

    #[test]
    fn numbers_and_dates_as_typed() {
        use crate::check::parse_number;
        assert_eq!(parse_number("1,234.5"), Some(1234.5));
        assert_eq!(parse_number("12%"), Some(0.12));
        assert_eq!(parse_number("$9.99"), Some(9.99));
        assert_eq!(parse_number("€5"), Some(5.0));
        assert_eq!(parse_number("£2.5"), Some(2.5));
        assert_eq!(parse_number("(€4)"), Some(-4.0));
        assert_eq!(parse_number("(4)"), Some(-4.0));
        assert_eq!(parse_number("12,34"), None);
        assert_eq!(parse_number("abc"), None);
        assert!(parse_date("2026-01-31").is_some());
        assert!(parse_date("1/31/2026").is_some());
        assert!(parse_date("2024-02-29").is_some(), "a leap day");
        assert!(parse_date("2000-02-29").is_some(), "a century divisible by 400");
        assert!(parse_date("2026-02-29").is_none(), "2026 is not a leap year");
        assert!(parse_date("2026-02-31").is_none());
        assert!(parse_date("2/31/2026").is_none());
        assert!(parse_date("4/31/2026").is_none(), "April has 30 days");
        assert!(parse_date("1900-02-29").is_none(), "1900 is not a Gregorian leap year");
        assert!(parse_date("31/31/2026").is_none());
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
