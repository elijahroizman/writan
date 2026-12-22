//! Spreadsheet autofill: extending a selection across rows or columns by continuing series
//! (numbers, dates, times, weekdays, months, quarters, ordinals, numbered labels), shifting
//! relative formula references while keeping absolute ones fixed, or repeating non-series
//! patterns and cell styles.

use std::collections::HashMap;

use office_core::model::{CellRef, InlineFlag, Range, Sheet, Value};

use super::commands::{drop_formula_markup, move_formula_edits};
use super::{SheetSel, SheetsView};
use crate::dates::{from_serial, to_serial, DateSystem, DateTime};
use crate::{format_of, numfmt, SheetFormulas, MAX_COLS, MAX_ROWS};

/// Hard cap on the number of destination cells filled in a single operation.
const MAX_AUTOFILL_CELLS: usize = 100_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FillDir {
    Down,
    Up,
    Right,
    Left,
}

#[derive(Clone, Debug)]
struct SourceCell {
    at: CellRef,
    value: Value,
    formula: Option<String>,
    style: Option<u32>,
    number_format: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TextCase {
    Upper,
    Title,
    Lower,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MonthKind {
    Abbr,
    Full,
    Ambiguous, // "May"
}

#[derive(Clone, Debug)]
struct MonthYearFormat {
    year_first: bool,
    abbr: bool,
    case: TextCase,
    sep: String,
    apostrophe: bool,
    two_digit_year: bool,
}

#[derive(Clone, Debug)]
struct QuarterFormat {
    prefix: String,
    q_sep: String,
    year: Option<QuarterYearFormat>,
}

#[derive(Clone, Debug)]
struct QuarterYearFormat {
    year_first: bool,
    sep: String,
    apostrophe: bool,
    two_digit_year: bool,
}

#[derive(Clone, Debug)]
enum LaneSeries {
    Number { start: f64, step: f64, exact_int: Option<(i128, i128)>, dec_scale: Option<f64> },
    DateMonths { start_total_months: i64, step_months: i64, anchor_day: u32, time_frac: f64, system: DateSystem },
    DateSerial { start: f64, step: f64 },
    Weekday { start: i64, step: i64, abbr: bool, case: TextCase },
    Month { start: i64, step: i64, abbr: bool, case: TextCase },
    MonthYear { start_total_months: i64, step_months: i64, spec: MonthYearFormat },
    Quarter { start: i64, step: i64, spec: QuarterFormat },
    Ordinal { prefix: String, suffix: String, start: i128, step: i128, upper: bool },
    TextNumber { prefix: String, suffix: String, start: i128, step: i128, pad_width: usize },
    Copy,
}

#[derive(Clone, Debug)]
struct FilledCell {
    value: Value,
    formula: Option<String>,
    style: Option<u32>,
}

const WEEKDAYS_FULL: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const WEEKDAYS_ABBR: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const MONTHS_FULL: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const MONTHS_ABBR: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

impl SheetsView {
    /// Extends `source` into `target` along one axis as a single undo step.
    /// Returns whether any destination cells were filled.
    pub fn autofill(&mut self, sheet: usize, source: Range, target: Range) -> bool {
        let Some((dir, target)) = resolve_fill_target(source, target) else {
            return false;
        };
        let Some(s) = self.sheets().get(sheet) else {
            return false;
        };
        let system = crate::excel(&self.doc).map(|x| x.date_system).unwrap_or_default();
        let dest_range = destination_range(source, target, dir);

        // Read all source cells up front (expanding any shared formulas).
        let mut formulas = SheetFormulas::new(s);
        let mut source_lanes: Vec<Vec<SourceCell>> = Vec::new();
        match dir {
            FillDir::Down | FillDir::Up => {
                for c in source.start.col..=source.end.col {
                    let mut lane = Vec::with_capacity(source.rows() as usize);
                    for r in source.start.row..=source.end.row {
                        lane.push(read_source_cell(&self.doc, sheet, s, &mut formulas, CellRef::new(r, c)));
                    }
                    source_lanes.push(lane);
                }
            }
            FillDir::Right | FillDir::Left => {
                for r in source.start.row..=source.end.row {
                    let mut lane = Vec::with_capacity(source.cols() as usize);
                    for c in source.start.col..=source.end.col {
                        lane.push(read_source_cell(&self.doc, sheet, s, &mut formulas, CellRef::new(r, c)));
                    }
                    source_lanes.push(lane);
                }
            }
        }

        // Preserve any shared-formula followers outside the overwritten region whose leader is inside it.
        let outside = move_formula_edits(s, Some(dest_range), None);

        // Compute every destination cell's new value, formula, and style.
        let mut planned: HashMap<CellRef, FilledCell> = HashMap::new();
        let mut dest_cells: Vec<CellRef> = Vec::new();
        match dir {
            FillDir::Down | FillDir::Up => {
                let row_iter: Vec<u32> = (dest_range.start.row..=dest_range.end.row).collect();
                for (lane_idx, lane) in source_lanes.iter().enumerate() {
                    let col = source.start.col + lane_idx as u32;
                    let series = detect_series(lane, system);
                    let m = lane.len() as i64;
                    for &row in &row_iter {
                        let dest = CellRef::new(row, col);
                        let pos = i64::from(row) - i64::from(source.start.row);
                        let src_idx = pos.rem_euclid(m) as usize;
                        let cell = generate_cell(&series, lane, src_idx, pos, dest);
                        planned.insert(dest, cell);
                        dest_cells.push(dest);
                    }
                }
            }
            FillDir::Right | FillDir::Left => {
                let col_iter: Vec<u32> = (dest_range.start.col..=dest_range.end.col).collect();
                for (lane_idx, lane) in source_lanes.iter().enumerate() {
                    let row = source.start.row + lane_idx as u32;
                    let series = detect_series(lane, system);
                    let m = lane.len() as i64;
                    for &col in &col_iter {
                        let dest = CellRef::new(row, col);
                        let pos = i64::from(col) - i64::from(source.start.col);
                        let src_idx = pos.rem_euclid(m) as usize;
                        let cell = generate_cell(&series, lane, src_idx, pos, dest);
                        planned.insert(dest, cell);
                        dest_cells.push(dest);
                    }
                }
            }
        }

        // Filling down a filtered list fills the rows that show, as in Excel.
        let out = self.filtered_out(sheet, dest_range.start.row..=dest_range.end.row);
        dest_cells.retain(|c| !out.contains(&c.row));
        let mut all_cells = dest_cells;
        all_cells.extend(outside.keys().copied());
        all_cells.sort_unstable();
        all_cells.dedup();

        let before = self.sel;
        let step = self.cell_changes(sheet, &all_cells, |v, at| {
            if let Some(formula) = outside.get(&at) {
                let Some(s) = v.sheets_mut().get_mut(sheet) else { return };
                let cell = s.cell_mut(at);
                cell.formula = Some(Box::new(formula.clone()));
                drop_formula_markup(&mut cell.origin);
                return;
            }
            let Some(next) = planned.get(&at) else { return };
            let Some(s) = v.sheets_mut().get_mut(sheet) else { return };
            if next.formula.is_none() && next.value.is_empty() && next.style.is_none() {
                super::commands::put_cell(s, at, None);
                return;
            }
            let cell = s.cell_mut(at);
            cell.value = next.value.clone();
            cell.formula = next.formula.clone().map(Box::new);
            cell.style = next.style;
            cell.origin = Default::default();
            cell.inline_str = InlineFlag(false);
        });

        let new_sel = match dir {
            FillDir::Down | FillDir::Right => {
                SheetSel { sheet, anchor: (target.start.row, target.start.col), focus: (target.end.row, target.end.col) }
            }
            FillDir::Up | FillDir::Left => {
                SheetSel { sheet, anchor: (target.end.row, target.end.col), focus: (target.start.row, target.start.col) }
            }
        };
        self.sel = new_sel;

        if let Some(step) = step {
            self.cells_changed(sheet, &all_cells);
            self.record(vec![step], before);
            true
        } else {
            // Even when destination cells already held identical values, selection still updates.
            false
        }
    }

    /// Computes the fill-down target when double-clicking the fill handle on `source`:
    /// follows the contiguous non-empty run in the adjacent column (left first, then right).
    pub fn autofill_double_click_target(&self, sheet: usize, source: Range) -> Option<Range> {
        let s = self.sheets().get(sheet)?;
        let next_row = source.end.row.checked_add(1)?;
        if next_row >= MAX_ROWS {
            return None;
        }
        let mut adj_cols = Vec::with_capacity(2);
        if source.start.col > 0 {
            adj_cols.push(source.start.col - 1);
        }
        if source.end.col + 1 < MAX_COLS {
            adj_cols.push(source.end.col + 1);
        }
        for col in adj_cols {
            if let Some(end_row) = contiguous_non_empty_end(s, col, next_row) {
                return Some(Range { start: source.start, end: CellRef::new(end_row, source.end.col) });
            }
        }
        None
    }

    /// Fills down on double-click of the fill handle. Returns whether a fill was performed.
    pub fn autofill_double_click(&mut self, sheet: usize, source: Range) -> bool {
        let Some(target) = self.autofill_double_click_target(sheet, source) else {
            return false;
        };
        self.autofill(sheet, source, target)
    }
}

fn cell_has_data(s: &Sheet, at: CellRef) -> bool {
    let Some(c) = s.cell(at) else { return false };
    if c.formula.is_some() {
        return true;
    }
    match &c.value {
        Value::Empty => false,
        Value::Text(t) => !t.is_empty(),
        _ => true,
    }
}

fn contiguous_non_empty_end(s: &Sheet, col: u32, start_row: u32) -> Option<u32> {
    if !cell_has_data(s, CellRef::new(start_row, col)) {
        return None;
    }
    let Ok(mut idx) = s.rows.binary_search_by_key(&start_row, |r| r.index) else {
        return None;
    };
    let mut last = start_row;
    while idx + 1 < s.rows.len() {
        let next_row = &s.rows[idx + 1];
        if next_row.index != last + 1 {
            break;
        }
        let has = next_row.cells.binary_search_by_key(&col, |c| c.col).ok().is_some_and(|ci| {
            let c = &next_row.cells[ci];
            c.formula.is_some()
                || match &c.value {
                    Value::Empty => false,
                    Value::Text(t) => !t.is_empty(),
                    _ => true,
                }
        });
        if !has {
            break;
        }
        last = next_row.index;
        idx += 1;
        if last >= MAX_ROWS - 1 {
            break;
        }
    }
    Some(last)
}

fn resolve_fill_target(source: Range, mut target: Range) -> Option<(FillDir, Range)> {
    target.end.row = target.end.row.min(MAX_ROWS - 1);
    target.end.col = target.end.col.min(MAX_COLS - 1);
    let same_cols = target.start.col == source.start.col && target.end.col == source.end.col;
    let same_rows = target.start.row == source.start.row && target.end.row == source.end.row;

    let dir = if same_cols && target.start.row == source.start.row && target.end.row > source.end.row {
        FillDir::Down
    } else if same_cols && target.end.row == source.end.row && target.start.row < source.start.row {
        FillDir::Up
    } else if same_rows && target.start.col == source.start.col && target.end.col > source.end.col {
        FillDir::Right
    } else if same_rows && target.end.col == source.end.col && target.start.col < source.start.col {
        FillDir::Left
    } else {
        return None;
    };

    let lanes = match dir {
        FillDir::Down | FillDir::Up => source.cols() as usize,
        FillDir::Right | FillDir::Left => source.rows() as usize,
    }
    .max(1);
    let max_steps = (MAX_AUTOFILL_CELLS / lanes) as u32;
    if max_steps == 0 {
        return None;
    }
    match dir {
        FillDir::Down => {
            target.end.row = target.end.row.min(source.end.row.saturating_add(max_steps)).min(MAX_ROWS - 1);
        }
        FillDir::Up => {
            target.start.row = target.start.row.max(source.start.row.saturating_sub(max_steps));
        }
        FillDir::Right => {
            target.end.col = target.end.col.min(source.end.col.saturating_add(max_steps)).min(MAX_COLS - 1);
        }
        FillDir::Left => {
            target.start.col = target.start.col.max(source.start.col.saturating_sub(max_steps));
        }
    }
    Some((dir, target))
}

fn destination_range(source: Range, target: Range, dir: FillDir) -> Range {
    match dir {
        FillDir::Down => Range { start: CellRef::new(source.end.row + 1, source.start.col), end: target.end },
        FillDir::Up => Range { start: target.start, end: CellRef::new(source.start.row - 1, source.end.col) },
        FillDir::Right => Range { start: CellRef::new(source.start.row, source.end.col + 1), end: target.end },
        FillDir::Left => Range { start: target.start, end: CellRef::new(source.end.row, source.start.col - 1) },
    }
}

fn read_source_cell<'a>(
    doc: &office_core::model::Document,
    sheet: usize,
    s: &'a Sheet,
    formulas: &mut SheetFormulas<'a>,
    at: CellRef,
) -> SourceCell {
    let cell = s.cell(at);
    let formula = cell.and_then(|c| formulas.read(at, c));
    let value = cell.map(|c| c.value.clone()).unwrap_or(Value::Empty);
    let style = cell.and_then(|c| c.style);
    let number_format = format_of(doc, sheet, at).number_format;
    SourceCell { at, value, formula, style, number_format }
}

fn generate_cell(series: &LaneSeries, lane: &[SourceCell], src_idx: usize, pos: i64, dest: CellRef) -> FilledCell {
    let src = &lane[src_idx];
    let style = src.style;
    match series {
        LaneSeries::Number { start, step, exact_int, dec_scale } => {
            let n = if let Some((s0, st)) = exact_int {
                i128::from(pos).checked_mul(*st).and_then(|d| s0.checked_add(d)).map(|v| v as f64).unwrap_or(start + (pos as f64) * step)
            } else {
                let raw = start + (pos as f64) * step;
                let cleaned = if let Some(scale) = dec_scale {
                    let scaled = raw * scale;
                    if (scaled - scaled.round()).abs() <= 1e-6 {
                        scaled.round() / scale
                    } else {
                        raw
                    }
                } else {
                    raw
                };
                if cleaned == 0.0 {
                    0.0
                } else {
                    cleaned
                }
            };
            FilledCell { value: Value::Number(n), formula: None, style }
        }
        LaneSeries::DateMonths { start_total_months, step_months, anchor_day, time_frac, system } => {
            let min_year = match system {
                DateSystem::From1900 => 1900,
                DateSystem::From1904 => 1904,
            };
            let value = pos
                .checked_mul(*step_months)
                .and_then(|d| start_total_months.checked_add(d))
                .and_then(|total| {
                    let year = total.div_euclid(12);
                    if !(min_year..=9999).contains(&year) {
                        return None;
                    }
                    let y = year as i32;
                    let month = (total.rem_euclid(12) + 1) as u32;
                    let day = (*anchor_day).min(days_in_month(y, month));
                    let serial = to_serial(DateTime::date(y, month, day), *system) + time_frac;
                    Some(Value::Number(serial))
                })
                .unwrap_or_else(|| Value::Error("#NUM!".into()));
            FilledCell { value, formula: None, style }
        }
        LaneSeries::DateSerial { start, step } => {
            let raw = start + (pos as f64) * step;
            // Clean sub-millisecond floating-point drift on whole days or common time fractions.
            let n = if (raw - raw.round()).abs() <= 1e-9 {
                raw.round()
            } else {
                // Round to nearest millisecond (1 / 86_400_000) if close.
                let ms = raw * 86_400_000.0;
                if (ms - ms.round()).abs() <= 1e-3 {
                    ms.round() / 86_400_000.0
                } else {
                    raw
                }
            };
            FilledCell { value: Value::Number(if n == 0.0 { 0.0 } else { n }), formula: None, style }
        }
        LaneSeries::Weekday { start, step, abbr, case } => {
            let idx = (start + pos.rem_euclid(7) * step.rem_euclid(7)).rem_euclid(7) as usize;
            let base = if *abbr { WEEKDAYS_ABBR[idx] } else { WEEKDAYS_FULL[idx] };
            FilledCell { value: Value::Text(apply_case(base, *case).into()), formula: None, style }
        }
        LaneSeries::Month { start, step, abbr, case } => {
            let idx = (start + pos.rem_euclid(12) * step.rem_euclid(12)).rem_euclid(12) as usize;
            let base = if *abbr { MONTHS_ABBR[idx] } else { MONTHS_FULL[idx] };
            FilledCell { value: Value::Text(apply_case(base, *case).into()), formula: None, style }
        }
        LaneSeries::MonthYear { start_total_months, step_months, spec } => {
            let value = pos
                .checked_mul(*step_months)
                .and_then(|d| start_total_months.checked_add(d))
                .map(|total| {
                    let year = total.div_euclid(12);
                    let month_idx = total.rem_euclid(12) as usize;
                    let month_str = apply_case(if spec.abbr { MONTHS_ABBR[month_idx] } else { MONTHS_FULL[month_idx] }, spec.case);
                    let year_str = format_year(year, spec.two_digit_year, spec.apostrophe);
                    let text = if spec.year_first {
                        format!("{year_str}{}{month_str}", spec.sep)
                    } else {
                        format!("{month_str}{}{year_str}", spec.sep)
                    };
                    Value::Text(text.into())
                })
                .unwrap_or_else(|| src.value.clone());
            FilledCell { value, formula: None, style }
        }
        LaneSeries::Quarter { start, step, spec } => {
            let value = pos
                .checked_mul(*step)
                .and_then(|d| start.checked_add(d))
                .map(|total| {
                    let q = total.rem_euclid(4) + 1;
                    let q_part = format!("{}{}{q}", spec.prefix, spec.q_sep);
                    let text = match &spec.year {
                        Some(yf) => {
                            let year = total.div_euclid(4);
                            let year_str = format_year(year, yf.two_digit_year, yf.apostrophe);
                            if yf.year_first {
                                format!("{year_str}{}{q_part}", yf.sep)
                            } else {
                                format!("{q_part}{}{year_str}", yf.sep)
                            }
                        }
                        None => q_part,
                    };
                    Value::Text(text.into())
                })
                .unwrap_or_else(|| src.value.clone());
            FilledCell { value, formula: None, style }
        }
        LaneSeries::Ordinal { prefix, suffix, start, step, upper } => {
            let value = i128::from(pos)
                .checked_mul(*step)
                .and_then(|d| start.checked_add(d))
                .map(|n| {
                    let ord = ordinal_suffix(n, *upper);
                    Value::Text(format!("{prefix}{n}{ord}{suffix}").into())
                })
                .unwrap_or_else(|| src.value.clone());
            FilledCell { value, formula: None, style }
        }
        LaneSeries::TextNumber { prefix, suffix, start, step, pad_width } => {
            let value = i128::from(pos)
                .checked_mul(*step)
                .and_then(|d| start.checked_add(d))
                .map(|n| {
                    let num_str = if *pad_width > 0 && n >= 0 { format!("{n:0width$}", width = *pad_width) } else { n.to_string() };
                    Value::Text(format!("{prefix}{num_str}{suffix}").into())
                })
                .unwrap_or_else(|| src.value.clone());
            FilledCell { value, formula: None, style }
        }
        LaneSeries::Copy => {
            if let Some(f) = &src.formula {
                let dr = i64::from(dest.row) - i64::from(src.at.row);
                let dc = i64::from(dest.col) - i64::from(src.at.col);
                let shifted = crate::formula::shift(f, dr, dc).unwrap_or_else(|_| f.clone());
                FilledCell { value: Value::Empty, formula: Some(shifted), style }
            } else {
                FilledCell { value: src.value.clone(), formula: None, style }
            }
        }
    }
}

// ---- Series detection ----

fn detect_series(lane: &[SourceCell], system: DateSystem) -> LaneSeries {
    if lane.is_empty() || lane.iter().any(|c| c.formula.is_some()) {
        return LaneSeries::Copy;
    }

    // All numbers (plain numbers, dates, times).
    if lane.iter().all(|c| matches!(c.value, Value::Number(_))) {
        let nums: Vec<f64> = lane
            .iter()
            .map(|c| match c.value {
                Value::Number(n) => n,
                _ => unreachable!(),
            })
            .collect();
        if nums.iter().any(|n| !n.is_finite()) {
            return LaneSeries::Copy;
        }
        let all_dates = lane.iter().zip(&nums).all(|(c, &n)| numfmt::has_calendar_date(&c.number_format, n));
        if all_dates {
            if nums.len() == 1 {
                return LaneSeries::DateSerial { start: nums[0], step: 1.0 };
            }
            if let Some(series) = detect_date_months(&nums, system) {
                return series;
            }
            if let Some(series) = detect_serial_series(&nums) {
                return series;
            }
            return LaneSeries::Copy;
        }
        let all_times = lane
            .iter()
            .zip(&nums)
            .all(|(c, &n)| !numfmt::has_calendar_date(&c.number_format, n) && numfmt::is_date_format(&c.number_format));
        if all_times {
            if nums.len() == 1 {
                return LaneSeries::DateSerial { start: nums[0], step: 1.0 / 24.0 };
            }
            if let Some(series) = detect_serial_series(&nums) {
                return series;
            }
            return LaneSeries::Copy;
        }
        // Plain numbers: copy a single value, continue arithmetic series for 2+ values.
        if nums.len() == 1 {
            return LaneSeries::Copy;
        }
        if let Some(series) = detect_number_series(&nums) {
            return series;
        }
        return LaneSeries::Copy;
    }

    // All text cells.
    if lane.iter().all(|c| matches!(c.value, Value::Text(_))) {
        let texts: Vec<&str> = lane
            .iter()
            .map(|c| match &c.value {
                Value::Text(t) => t.as_ref(),
                _ => unreachable!(),
            })
            .collect();
        if texts.iter().any(|t| t.trim().is_empty()) {
            return LaneSeries::Copy;
        }
        if let Some(s) = detect_weekday_series(&texts) {
            return s;
        }
        if let Some(s) = detect_month_series(&texts) {
            return s;
        }
        if let Some(s) = detect_month_year_series(&texts) {
            return s;
        }
        if let Some(s) = detect_quarter_series(&texts) {
            return s;
        }
        if let Some(s) = detect_ordinal_series(&texts) {
            return s;
        }
        if let Some(s) = detect_text_number_series(&texts) {
            return s;
        }
    }

    LaneSeries::Copy
}

fn detect_number_series(nums: &[f64]) -> Option<LaneSeries> {
    if nums.len() < 2 {
        return None;
    }
    let step = nums[1] - nums[0];
    let scale = nums.iter().fold(1.0f64, |acc, n| acc.max(n.abs()));
    let tol = 1e-9 * scale;
    for w in nums.windows(2) {
        if ((w[1] - w[0]) - step).abs() > tol {
            return None;
        }
    }
    // Exact integer arithmetic when all inputs are integers within safe f64 range.
    let all_int = nums.iter().all(|n| n.fract() == 0.0 && n.abs() < 4.5e15);
    if all_int {
        let s0 = nums[0] as i128;
        let st = (nums[1] as i128) - s0;
        if nums.windows(2).all(|w| (w[1] as i128) - (w[0] as i128) == st) {
            return Some(LaneSeries::Number { start: nums[0], step, exact_int: Some((s0, st)), dec_scale: None });
        }
    }
    let dec_scale = common_decimal_scale(nums);
    Some(LaneSeries::Number { start: nums[0], step, exact_int: None, dec_scale })
}

/// Finds a power-of-10 scale (up to 10^10) that makes all input numbers integral, so decimal
/// arithmetic like `0.1, 0.2 -> 0.3` avoids IEEE-754 trailing dust.
fn common_decimal_scale(nums: &[f64]) -> Option<f64> {
    for p in 1..=10 {
        let scale = 10f64.powi(p);
        if nums.iter().all(|n| {
            let s = n * scale;
            s.abs() < 4.5e15 && (s - s.round()).abs() <= 1e-7 * s.abs().max(1.0)
        }) {
            return Some(scale);
        }
    }
    None
}

fn detect_serial_series(nums: &[f64]) -> Option<LaneSeries> {
    if nums.len() < 2 {
        return None;
    }
    let step = nums[1] - nums[0];
    let tol = 1e-7 * nums.iter().fold(1.0f64, |acc, n| acc.max(n.abs()));
    for w in nums.windows(2) {
        if ((w[1] - w[0]) - step).abs() > tol {
            return None;
        }
    }
    Some(LaneSeries::DateSerial { start: nums[0], step })
}

fn detect_date_months(nums: &[f64], system: DateSystem) -> Option<LaneSeries> {
    if nums.len() < 2 {
        return None;
    }
    let mut dates = Vec::with_capacity(nums.len());
    let mut fracs = Vec::with_capacity(nums.len());
    for &n in nums {
        let dt = from_serial(n, system)?;
        if dt.day == 0 {
            return None;
        }
        dates.push(dt);
        fracs.push(n - n.floor());
    }
    // Time-of-day must be consistent across the series.
    let time_frac = fracs[0];
    if fracs.iter().any(|f| (f - time_frac).abs() > 1e-6) {
        return None;
    }
    let months: Vec<i64> = dates.iter().map(|d| i64::from(d.year) * 12 + i64::from(d.month) - 1).collect();
    let step_months = months[1] - months[0];
    if step_months == 0 {
        return None;
    }
    if !months.windows(2).all(|w| w[1] - w[0] == step_months) {
        return None;
    }
    let all_eom = dates.iter().all(|d| d.day == days_in_month(d.year, d.month));
    let days_differ = dates.windows(2).any(|w| w[0].day != w[1].day);
    let max_day = dates.iter().map(|d| d.day).max().unwrap_or(1);

    let anchor_day = if all_eom && (days_differ || max_day == 31) {
        31
    } else if dates.iter().all(|d| d.day == max_day.min(days_in_month(d.year, d.month))) {
        max_day
    } else {
        return None;
    };

    Some(LaneSeries::DateMonths { start_total_months: months[0], step_months, anchor_day, time_frac, system })
}

fn days_in_month(year: i32, month: u32) -> u32 {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

fn classify_case(s: &str) -> TextCase {
    let letters: Vec<char> = s.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.is_empty() {
        return TextCase::Title;
    }
    if letters.iter().all(|c| c.is_uppercase()) {
        TextCase::Upper
    } else if letters.iter().all(|c| c.is_lowercase()) {
        TextCase::Lower
    } else {
        TextCase::Title
    }
}

fn apply_case(word: &str, case: TextCase) -> String {
    match case {
        TextCase::Upper => word.to_ascii_uppercase(),
        TextCase::Lower => word.to_ascii_lowercase(),
        TextCase::Title => word.to_string(),
    }
}

fn parse_weekday(s: &str) -> Option<(usize, bool, TextCase)> {
    let t = s.trim();
    for (i, &w) in WEEKDAYS_FULL.iter().enumerate() {
        if t.eq_ignore_ascii_case(w) {
            return Some((i, false, classify_case(t)));
        }
    }
    for (i, &w) in WEEKDAYS_ABBR.iter().enumerate() {
        if t.eq_ignore_ascii_case(w) {
            return Some((i, true, classify_case(t)));
        }
    }
    None
}

fn detect_weekday_series(texts: &[&str]) -> Option<LaneSeries> {
    let parsed: Vec<_> = texts.iter().map(|t| parse_weekday(t)).collect::<Option<_>>()?;
    let abbr = parsed[0].1;
    if parsed.iter().any(|p| p.1 != abbr) {
        return None;
    }
    let case = parsed[0].2;
    let start = parsed[0].0 as i64;
    let step = if parsed.len() == 1 {
        1
    } else {
        let d = (parsed[1].0 as i64 - start).rem_euclid(7);
        if !parsed.windows(2).all(|w| (w[1].0 as i64 - w[0].0 as i64).rem_euclid(7) == d) {
            return None;
        }
        d
    };
    Some(LaneSeries::Weekday { start, step, abbr, case })
}

fn parse_month(s: &str) -> Option<(usize, MonthKind, TextCase)> {
    let t = s.trim();
    if t.eq_ignore_ascii_case("May") {
        return Some((4, MonthKind::Ambiguous, classify_case(t)));
    }
    for (i, &m) in MONTHS_FULL.iter().enumerate() {
        if t.eq_ignore_ascii_case(m) {
            return Some((i, MonthKind::Full, classify_case(t)));
        }
    }
    for (i, &m) in MONTHS_ABBR.iter().enumerate() {
        if t.eq_ignore_ascii_case(m) {
            return Some((i, MonthKind::Abbr, classify_case(t)));
        }
    }
    None
}

fn resolve_month_abbr(kinds: &[MonthKind]) -> Option<bool> {
    let mut resolved: Option<bool> = None;
    for &k in kinds {
        match k {
            MonthKind::Ambiguous => {}
            MonthKind::Abbr => {
                if resolved == Some(false) {
                    return None;
                }
                resolved = Some(true);
            }
            MonthKind::Full => {
                if resolved == Some(true) {
                    return None;
                }
                resolved = Some(false);
            }
        }
    }
    // Single "May" defaults to abbreviated (matches Excel's built-in custom list order).
    Some(resolved.unwrap_or(true))
}

fn detect_month_series(texts: &[&str]) -> Option<LaneSeries> {
    let parsed: Vec<_> = texts.iter().map(|t| parse_month(t)).collect::<Option<_>>()?;
    let kinds: Vec<MonthKind> = parsed.iter().map(|p| p.1).collect();
    let abbr = resolve_month_abbr(&kinds)?;
    let case = parsed[0].2;
    let start = parsed[0].0 as i64;
    let step = if parsed.len() == 1 {
        1
    } else {
        let d = (parsed[1].0 as i64 - start).rem_euclid(12);
        if !parsed.windows(2).all(|w| (w[1].0 as i64 - w[0].0 as i64).rem_euclid(12) == d) {
            return None;
        }
        d
    };
    Some(LaneSeries::Month { start, step, abbr, case })
}

fn parse_year_token(s: &str) -> Option<(i64, bool, bool)> {
    let (apostrophe, digits) = match s.strip_prefix('\'') {
        Some(rest) => (true, rest),
        None => (false, s),
    };
    if !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    match digits.len() {
        4 if !apostrophe => {
            let y: i64 = digits.parse().ok()?;
            Some((y, false, false))
        }
        2 if apostrophe => {
            let y: i64 = digits.parse().ok()?;
            // Anchor 2-digit apostrophe years ('26) to 2000..2099.
            Some((2000 + y, true, true))
        }
        _ => None,
    }
}

fn format_year(year: i64, two_digit: bool, apostrophe: bool) -> String {
    if two_digit {
        let y2 = year.rem_euclid(100);
        if apostrophe {
            format!("'{y2:02}")
        } else {
            format!("{y2:02}")
        }
    } else {
        format!("{year:04}")
    }
}

struct ParsedMonthYear {
    total_months: i64,
    kind: MonthKind,
    year_first: bool,
    case: TextCase,
    sep: String,
    apostrophe: bool,
    two_digit_year: bool,
}

fn parse_month_year(s: &str) -> Option<ParsedMonthYear> {
    let t = s.trim();
    for sep in [", ", " ", "-", "/"] {
        if let Some((a, b)) = t.split_once(sep) {
            if let (Some((mi, kind, case)), Some((year, two_digit, apo))) = (parse_month(a), parse_year_token(b)) {
                return Some(ParsedMonthYear {
                    total_months: year * 12 + mi as i64,
                    kind,
                    year_first: false,
                    case,
                    sep: sep.to_string(),
                    apostrophe: apo,
                    two_digit_year: two_digit,
                });
            }
            if let (Some((year, two_digit, apo)), Some((mi, kind, case))) = (parse_year_token(a), parse_month(b)) {
                return Some(ParsedMonthYear {
                    total_months: year * 12 + mi as i64,
                    kind,
                    year_first: true,
                    case,
                    sep: sep.to_string(),
                    apostrophe: apo,
                    two_digit_year: two_digit,
                });
            }
        }
    }
    None
}

fn detect_month_year_series(texts: &[&str]) -> Option<LaneSeries> {
    let parsed: Vec<_> = texts.iter().map(|t| parse_month_year(t)).collect::<Option<_>>()?;
    let first = &parsed[0];
    if parsed.iter().any(|p| {
        p.year_first != first.year_first
            || p.sep != first.sep
            || p.two_digit_year != first.two_digit_year
            || p.apostrophe != first.apostrophe
    }) {
        return None;
    }
    let kinds: Vec<MonthKind> = parsed.iter().map(|p| p.kind).collect();
    let abbr = resolve_month_abbr(&kinds)?;
    let start = first.total_months;
    let step = if parsed.len() == 1 {
        1
    } else {
        let d = parsed[1].total_months - start;
        if !parsed.windows(2).all(|w| w[1].total_months - w[0].total_months == d) {
            return None;
        }
        d
    };
    Some(LaneSeries::MonthYear {
        start_total_months: start,
        step_months: step,
        spec: MonthYearFormat {
            year_first: first.year_first,
            abbr,
            case: first.case,
            sep: first.sep.clone(),
            apostrophe: first.apostrophe,
            two_digit_year: first.two_digit_year,
        },
    })
}

struct ParsedQuarter {
    q: i64, // 0..4
    prefix: String,
    q_sep: String,
    year: Option<(i64, QuarterYearFormat)>,
}

fn parse_quarter_only(s: &str) -> Option<(i64, String, String)> {
    let t = s.trim();
    for word in ["Quarter", "Qtr", "Q"] {
        if t.len() <= word.len() || !t.as_bytes().get(..word.len()).is_some_and(|b| b.eq_ignore_ascii_case(word.as_bytes())) {
            continue;
        }
        let prefix = &t[..word.len()];
        let rest = &t[word.len()..];
        let (q_sep, digit) = if let Some(d) = rest.strip_prefix(' ') {
            (" ", d)
        } else if let Some(d) = rest.strip_prefix('-') {
            ("-", d)
        } else {
            ("", rest)
        };
        if digit.len() == 1 {
            if let Some(q) = digit.as_bytes()[0].checked_sub(b'1').filter(|&q| q < 4) {
                return Some((i64::from(q), prefix.to_string(), q_sep.to_string()));
            }
        }
    }
    None
}

fn parse_quarter(s: &str) -> Option<ParsedQuarter> {
    let t = s.trim();
    if let Some((q, prefix, q_sep)) = parse_quarter_only(t) {
        return Some(ParsedQuarter { q, prefix, q_sep, year: None });
    }
    for sep in [" ", "-", "/"] {
        // Try splitting at the last separator first (handles "Quarter 1 2026"),
        // then at the first separator (handles "2026 Quarter 1").
        if let Some((a, b)) = t.rsplit_once(sep) {
            if let (Some((q, prefix, q_sep)), Some((year, two_digit, apo))) = (parse_quarter_only(a), parse_year_token(b)) {
                return Some(ParsedQuarter {
                    q,
                    prefix,
                    q_sep,
                    year: Some((
                        year,
                        QuarterYearFormat { year_first: false, sep: sep.to_string(), apostrophe: apo, two_digit_year: two_digit },
                    )),
                });
            }
        }
        if let Some((a, b)) = t.split_once(sep) {
            if let (Some((year, two_digit, apo)), Some((q, prefix, q_sep))) = (parse_year_token(a), parse_quarter_only(b)) {
                return Some(ParsedQuarter {
                    q,
                    prefix,
                    q_sep,
                    year: Some((
                        year,
                        QuarterYearFormat { year_first: true, sep: sep.to_string(), apostrophe: apo, two_digit_year: two_digit },
                    )),
                });
            }
        }
    }
    None
}

fn detect_quarter_series(texts: &[&str]) -> Option<LaneSeries> {
    let parsed: Vec<_> = texts.iter().map(|t| parse_quarter(t)).collect::<Option<_>>()?;
    let first = &parsed[0];
    let has_year = first.year.is_some();
    if parsed.iter().any(|p| {
        p.prefix != first.prefix
            || p.q_sep != first.q_sep
            || p.year.is_some() != has_year
            || match (&p.year, &first.year) {
                (Some((_, a)), Some((_, b))) => {
                    a.year_first != b.year_first || a.sep != b.sep || a.two_digit_year != b.two_digit_year || a.apostrophe != b.apostrophe
                }
                _ => false,
            }
    }) {
        return None;
    }
    if has_year {
        let totals: Vec<i64> = parsed.iter().map(|p| p.year.as_ref().unwrap().0 * 4 + p.q).collect();
        let step = if totals.len() == 1 {
            1
        } else {
            let d = totals[1] - totals[0];
            if !totals.windows(2).all(|w| w[1] - w[0] == d) {
                return None;
            }
            d
        };
        Some(LaneSeries::Quarter {
            start: totals[0],
            step,
            spec: QuarterFormat {
                prefix: first.prefix.clone(),
                q_sep: first.q_sep.clone(),
                year: first.year.as_ref().map(|(_, f)| f.clone()),
            },
        })
    } else {
        let step = if parsed.len() == 1 {
            1
        } else {
            let d = (parsed[1].q - first.q).rem_euclid(4);
            if !parsed.windows(2).all(|w| (w[1].q - w[0].q).rem_euclid(4) == d) {
                return None;
            }
            d
        };
        Some(LaneSeries::Quarter {
            start: first.q,
            step,
            spec: QuarterFormat { prefix: first.prefix.clone(), q_sep: first.q_sep.clone(), year: None },
        })
    }
}

fn ordinal_suffix(n: i128, upper: bool) -> &'static str {
    let abs = n.unsigned_abs();
    let suffix = match abs % 100 {
        11..=13 => "th",
        _ => match abs % 10 {
            1 => "st",
            2 => "nd",
            3 => "rd",
            _ => "th",
        },
    };
    if upper {
        match suffix {
            "st" => "ST",
            "nd" => "ND",
            "rd" => "RD",
            _ => "TH",
        }
    } else {
        suffix
    }
}

/// Parses an ordinal token like `"1st"`, `"2nd Place"`, or `"Floor 3rd"`.
fn parse_ordinal(s: &str) -> Option<(String, i128, String, bool)> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let num_start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i + 2 <= bytes.len() && bytes[i].is_ascii_alphabetic() && bytes[i + 1].is_ascii_alphabetic() {
                let suf = &s[i..i + 2];
                let after_ok = s[i + 2..].chars().next().is_none_or(|c| !c.is_alphanumeric());
                let before_ok = s[..num_start].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
                if before_ok && after_ok {
                    if let Ok(n) = s[num_start..i].parse::<i128>() {
                        let expected = ordinal_suffix(n, false);
                        if suf.eq_ignore_ascii_case(expected) {
                            let upper = suf.bytes().all(|b| b.is_ascii_uppercase());
                            return Some((s[..num_start].to_string(), n, s[i + 2..].to_string(), upper));
                        }
                    }
                }
            }
        } else {
            i += 1;
        }
    }
    None
}

fn detect_ordinal_series(texts: &[&str]) -> Option<LaneSeries> {
    let parsed: Vec<_> = texts.iter().map(|t| parse_ordinal(t)).collect::<Option<_>>()?;
    let (prefix, start, suffix, upper) = &parsed[0];
    if parsed.iter().any(|(p, _, s, _)| p != prefix || s != suffix) {
        return None;
    }
    let step = if parsed.len() == 1 {
        1
    } else {
        let d = parsed[1].1.checked_sub(*start)?;
        if !parsed.windows(2).all(|w| w[1].1.checked_sub(w[0].1) == Some(d)) {
            return None;
        }
        d
    };
    Some(LaneSeries::Ordinal { prefix: prefix.clone(), suffix: suffix.clone(), start: *start, step, upper: *upper })
}

fn detect_text_number_series(texts: &[&str]) -> Option<LaneSeries> {
    if texts.len() == 1 {
        return parse_single_text_number(texts[0]);
    }
    // Find longest common byte prefix and suffix (respecting UTF-8 boundaries).
    let first = texts[0];
    let mut prefix_len = first.len();
    for &t in &texts[1..] {
        prefix_len = common_prefix_len(&first[..prefix_len], t);
    }
    let mut suffix_len = first.len() - prefix_len;
    for &t in &texts[1..] {
        suffix_len = suffix_len.min(common_suffix_len(&first[prefix_len..], &t[prefix_len..]));
    }

    // If all strings are identical, check whether it ends with a number (copy with step 0).
    if texts.iter().all(|&t| t == first) {
        return None;
    }

    // Back prefix_len up if it landed in the middle of digits (e.g., "Item 10" and "Item 12").
    while prefix_len > 0 && first.as_bytes()[prefix_len - 1].is_ascii_digit() {
        prefix_len -= 1;
    }
    // Include a leading '-' as a negative sign only when it is preceded by start or whitespace
    // (so "Temp -2", "Temp -4" becomes prefix "Temp ", while "Item-1", "Item-2" stays "Item-").
    if prefix_len > 0 && first.as_bytes()[prefix_len - 1] == b'-' {
        let before_minus = prefix_len.checked_sub(2).map(|k| first.as_bytes()[k]);
        if before_minus.is_none_or(|b| b.is_ascii_whitespace()) {
            prefix_len -= 1;
        }
    }
    // Trim suffix_len forward if it landed in the middle of digits (e.g., "Item 10" and "Item 20").
    while suffix_len > 0 && first.as_bytes()[first.len() - suffix_len].is_ascii_digit() {
        suffix_len -= 1;
    }
    // Ensure prefix and suffix don't overlap on any string.
    if texts.iter().any(|t| prefix_len + suffix_len >= t.len()) {
        return None;
    }

    let prefix = &first[..prefix_len];
    let suffix = &first[first.len() - suffix_len..];
    let mut nums = Vec::with_capacity(texts.len());
    let mut pad_width = 0usize;
    for &t in texts {
        let mid = &t[prefix_len..t.len() - suffix_len];
        let (n, pad) = parse_signed_int_token(mid)?;
        nums.push(n);
        if pad > 0 {
            pad_width = pad_width.max(pad);
        }
    }
    let step = nums[1].checked_sub(nums[0])?;
    if !nums.windows(2).all(|w| w[1].checked_sub(w[0]) == Some(step)) {
        return None;
    }
    Some(LaneSeries::TextNumber { prefix: prefix.to_string(), suffix: suffix.to_string(), start: nums[0], step, pad_width })
}

fn parse_single_text_number(s: &str) -> Option<LaneSeries> {
    let bytes = s.as_bytes();
    // Find the last contiguous run of ASCII digits.
    let end = bytes.iter().rposition(|b| b.is_ascii_digit())? + 1;
    let mut start = end - 1;
    while start > 0 && bytes[start - 1].is_ascii_digit() {
        start -= 1;
    }
    // Treat a preceding '-' as a negative sign only if preceded by start-of-string or whitespace.
    let sign_start = if start > 0 && bytes[start - 1] == b'-' {
        let before = start.checked_sub(2).map(|k| bytes[k]);
        if before.is_none_or(|b| b.is_ascii_whitespace()) {
            start - 1
        } else {
            start
        }
    } else {
        start
    };
    let mid = &s[sign_start..end];
    let (n, pad_width) = parse_signed_int_token(mid)?;
    Some(LaneSeries::TextNumber { prefix: s[..sign_start].to_string(), suffix: s[end..].to_string(), start: n, step: 1, pad_width })
}

fn parse_signed_int_token(s: &str) -> Option<(i128, usize)> {
    if s.is_empty() {
        return None;
    }
    let (neg, digits) = match s.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, s),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: i128 = s.parse().ok()?;
    let pad = if !neg && digits.len() > 1 && digits.starts_with('0') { digits.len() } else { 0 };
    Some((n, pad))
}

fn common_prefix_len(a: &str, b: &str) -> usize {
    let mut len = 0;
    for (ca, cb) in a.chars().zip(b.chars()) {
        if ca != cb {
            break;
        }
        len += ca.len_utf8();
    }
    len
}

fn common_suffix_len(a: &str, b: &str) -> usize {
    let mut len = 0;
    for (ca, cb) in a.chars().rev().zip(b.chars().rev()) {
        if ca != cb {
            break;
        }
        len += ca.len_utf8();
    }
    len
}

#[cfg(test)]
mod tests {
    use office_core::model::{CellRef, Kind, Range, Value};

    use crate::view::{FormatPatch, SheetsView};

    fn range(s: &str) -> Range {
        Range::parse(s).unwrap()
    }

    fn cell(s: &str) -> CellRef {
        CellRef::parse(s).unwrap()
    }

    fn displays(v: &SheetsView, sheet: usize, cells: &[&str]) -> Vec<String> {
        cells.iter().map(|c| v.cell_info(sheet, cell(c)).display).collect()
    }

    fn inputs(v: &SheetsView, sheet: usize, cells: &[&str]) -> Vec<String> {
        cells.iter().map(|c| v.cell_info(sheet, cell(c)).input).collect()
    }

    #[test]
    fn fills_number_series_and_copies_single_number() {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.set_input(0, cell("A1"), "1");
        v.set_input(0, cell("A2"), "2");
        v.set_input(0, cell("A3"), "3");
        assert!(v.autofill(0, range("A1:A3"), range("A1:A7")));
        assert_eq!(displays(&v, 0, &["A1", "A2", "A3", "A4", "A5", "A6", "A7"]), ["1", "2", "3", "4", "5", "6", "7"]);
        assert_eq!(v.selection().range(), range("A1:A7"));

        // Single number copies instead of incrementing.
        v.set_input(0, cell("B1"), "42");
        assert!(v.autofill(0, range("B1:B1"), range("B1:B4")));
        assert_eq!(displays(&v, 0, &["B1", "B2", "B3", "B4"]), ["42", "42", "42", "42"]);

        // Decimal step without floating-point dust.
        v.set_input(0, cell("C1"), "0.1");
        v.set_input(0, cell("C2"), "0.2");
        assert!(v.autofill(0, range("C1:C2"), range("C1:C6")));
        assert_eq!(inputs(&v, 0, &["C1", "C2", "C3", "C4", "C5", "C6"]), ["0.1", "0.2", "0.3", "0.4", "0.5", "0.6"]);

        // Negative step and fill upwards.
        v.set_input(0, cell("D4"), "10");
        v.set_input(0, cell("D5"), "20");
        assert!(v.autofill(0, range("D4:D5"), range("D1:D5")));
        assert_eq!(displays(&v, 0, &["D1", "D2", "D3", "D4", "D5"]), ["-20", "-10", "0", "10", "20"]);
    }

    #[test]
    fn copies_non_series_pattern_cyclically() {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.set_input(0, cell("A1"), "Apple");
        v.set_input(0, cell("A2"), "Banana");
        assert!(v.autofill(0, range("A1:A2"), range("A1:A6")));
        assert_eq!(displays(&v, 0, &["A1", "A2", "A3", "A4", "A5", "A6"]), ["Apple", "Banana", "Apple", "Banana", "Apple", "Banana"]);

        // Non-arithmetic numbers repeat as a pattern.
        v.set_input(0, cell("B1"), "1");
        v.set_input(0, cell("B2"), "2");
        v.set_input(0, cell("B3"), "1");
        assert!(v.autofill(0, range("B1:B3"), range("B1:B6")));
        assert_eq!(displays(&v, 0, &["B1", "B2", "B3", "B4", "B5", "B6"]), ["1", "2", "1", "1", "2", "1"]);
    }

    #[test]
    fn fills_dates_daily_weekly_monthly_and_end_of_month() {
        let mut v = SheetsView::blank(Kind::Sheets);
        // Single date increments by 1 day.
        v.set_input(0, cell("A1"), "2026-01-30");
        assert!(v.autofill(0, range("A1:A1"), range("A1:A4")));
        assert_eq!(displays(&v, 0, &["A1", "A2", "A3", "A4"]), ["2026-01-30", "2026-01-31", "2026-02-01", "2026-02-02"]);

        // Weekly dates across month boundary.
        v.set_input(0, cell("B1"), "2026-01-25");
        v.set_input(0, cell("B2"), "2026-02-01");
        assert!(v.autofill(0, range("B1:B2"), range("B1:B4")));
        assert_eq!(displays(&v, 0, &["B1", "B2", "B3", "B4"]), ["2026-01-25", "2026-02-01", "2026-02-08", "2026-02-15"]);

        // End-of-month dates.
        v.set_input(0, cell("C1"), "2026-01-31");
        v.set_input(0, cell("C2"), "2026-02-28");
        assert!(v.autofill(0, range("C1:C2"), range("C1:C5")));
        assert_eq!(
            displays(&v, 0, &["C1", "C2", "C3", "C4", "C5"]),
            ["2026-01-31", "2026-02-28", "2026-03-31", "2026-04-30", "2026-05-31"]
        );

        // Same day-of-month monthly progression.
        v.set_input(0, cell("D1"), "1/15/2026");
        v.set_input(0, cell("D2"), "2/15/2026");
        assert!(v.autofill(0, range("D1:D2"), range("D1:D5")));
        assert_eq!(displays(&v, 0, &["D1", "D2", "D3", "D4", "D5"]), ["1/15/2026", "2/15/2026", "3/15/2026", "4/15/2026", "5/15/2026"]);
    }

    #[test]
    fn fills_weekdays_months_quarters_ordinals_and_numbered_text() {
        let mut v = SheetsView::blank(Kind::Sheets);
        // Weekdays (full, abbreviated, uppercase, step 2).
        v.set_input(0, cell("A1"), "Friday");
        assert!(v.autofill(0, range("A1:A1"), range("A1:A4")));
        assert_eq!(displays(&v, 0, &["A1", "A2", "A3", "A4"]), ["Friday", "Saturday", "Sunday", "Monday"]);

        v.set_input(0, cell("B1"), "MON");
        v.set_input(0, cell("B2"), "WED");
        assert!(v.autofill(0, range("B1:B2"), range("B1:B5")));
        assert_eq!(displays(&v, 0, &["B1", "B2", "B3", "B4", "B5"]), ["MON", "WED", "FRI", "SUN", "TUE"]);

        // Months (wrapping across December, full vs abbr with May).
        v.set_input(0, cell("C1"), "Nov");
        v.set_input(0, cell("C2"), "Dec");
        assert!(v.autofill(0, range("C1:C2"), range("C1:C5")));
        assert_eq!(displays(&v, 0, &["C1", "C2", "C3", "C4", "C5"]), ["Nov", "Dec", "Jan", "Feb", "Mar"]);

        v.set_input(0, cell("D1"), "April");
        v.set_input(0, cell("D2"), "May");
        assert!(v.autofill(0, range("D1:D2"), range("D1:D4")));
        assert_eq!(displays(&v, 0, &["D1", "D2", "D3", "D4"]), ["April", "May", "June", "July"]);

        // Month + Year.
        v.set_input(0, cell("E1"), "Nov 2026");
        v.set_input(0, cell("E2"), "Dec 2026");
        assert!(v.autofill(0, range("E1:E2"), range("E1:E4")));
        assert_eq!(displays(&v, 0, &["E1", "E2", "E3", "E4"]), ["Nov 2026", "Dec 2026", "Jan 2027", "Feb 2027"]);

        // Quarters with and without year.
        v.set_input(0, cell("F1"), "Q1 2026");
        v.set_input(0, cell("F2"), "Q2 2026");
        assert!(v.autofill(0, range("F1:F2"), range("F1:F6")));
        assert_eq!(
            displays(&v, 0, &["F1", "F2", "F3", "F4", "F5", "F6"]),
            ["Q1 2026", "Q2 2026", "Q3 2026", "Q4 2026", "Q1 2027", "Q2 2027"]
        );

        // Ordinals.
        v.set_input(0, cell("G1"), "1st");
        assert!(v.autofill(0, range("G1:G1"), range("G1:G5")));
        assert_eq!(displays(&v, 0, &["G1", "G2", "G3", "G4", "G5"]), ["1st", "2nd", "3rd", "4th", "5th"]);

        // Text ending in a number, zero-padded, and embedded number.
        v.set_input(0, cell("H1"), "Item 1");
        v.set_input(0, cell("H2"), "Item 2");
        assert!(v.autofill(0, range("H1:H2"), range("H1:H5")));
        assert_eq!(displays(&v, 0, &["H1", "H2", "H3", "H4", "H5"]), ["Item 1", "Item 2", "Item 3", "Item 4", "Item 5"]);

        v.set_input(0, cell("I1"), "INV-008");
        assert!(v.autofill(0, range("I1:I1"), range("I1:I4")));
        assert_eq!(displays(&v, 0, &["I1", "I2", "I3", "I4"]), ["INV-008", "INV-009", "INV-010", "INV-011"]);

        v.set_input(0, cell("J1"), "Step 1 of 5");
        v.set_input(0, cell("J2"), "Step 2 of 5");
        assert!(v.autofill(0, range("J1:J2"), range("J1:J4")));
        assert_eq!(displays(&v, 0, &["J1", "J2", "J3", "J4"]), ["Step 1 of 5", "Step 2 of 5", "Step 3 of 5", "Step 4 of 5"]);
    }

    #[test]
    fn shifts_relative_formulas_keeps_absolute_and_recalculates() {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.set_input(0, cell("A1"), "10");
        v.set_input(0, cell("A2"), "20");
        v.set_input(0, cell("A3"), "30");
        v.set_input(0, cell("B1"), "100");
        v.set_input(0, cell("C1"), "=A1+$B$1");
        v.set_input(0, cell("D1"), "=SUM($A$1:A1)");

        assert!(v.autofill(0, range("C1:D1"), range("C1:D3")));
        assert_eq!(inputs(&v, 0, &["C1", "C2", "C3"]), ["=A1+$B$1", "=A2+$B$1", "=A3+$B$1"]);
        assert_eq!(displays(&v, 0, &["C1", "C2", "C3"]), ["110", "120", "130"]);
        assert_eq!(inputs(&v, 0, &["D1", "D2", "D3"]), ["=SUM($A$1:A1)", "=SUM($A$1:A2)", "=SUM($A$1:A3)"]);
        assert_eq!(displays(&v, 0, &["D1", "D2", "D3"]), ["10", "30", "60"]);

        // Horizontal fill shifts columns.
        v.set_input(0, cell("A5"), "5");
        v.set_input(0, cell("B5"), "6");
        v.set_input(0, cell("C5"), "7");
        v.set_input(0, cell("A6"), "=A5*10");
        assert!(v.autofill(0, range("A6:A6"), range("A6:C6")));
        assert_eq!(inputs(&v, 0, &["A6", "B6", "C6"]), ["=A5*10", "=B5*10", "=C5*10"]);
        assert_eq!(displays(&v, 0, &["A6", "B6", "C6"]), ["50", "60", "70"]);
    }

    #[test]
    fn double_click_fills_to_adjacent_column_end() {
        let mut v = SheetsView::blank(Kind::Sheets);
        for r in 0..5u32 {
            v.set_input(0, CellRef::new(r, 0), &(r + 1).to_string());
        }
        v.set_input(0, cell("B1"), "=A1*10");
        assert!(v.autofill_double_click(0, range("B1:B1")));
        assert_eq!(displays(&v, 0, &["B1", "B2", "B3", "B4", "B5"]), ["10", "20", "30", "40", "50"]);
        assert_eq!(v.selection().range(), range("B1:B5"));

        // Falls back to the right column when the left column has no data (column A).
        let mut v2 = SheetsView::blank(Kind::Sheets);
        for r in 0..4u32 {
            v2.set_input(0, CellRef::new(r, 1), &format!("Row {}", r + 1));
        }
        v2.set_input(0, cell("A1"), "1");
        v2.set_input(0, cell("A2"), "2");
        assert!(v2.autofill_double_click(0, range("A1:A2")));
        assert_eq!(displays(&v2, 0, &["A1", "A2", "A3", "A4"]), ["1", "2", "3", "4"]);
    }

    #[test]
    fn single_undo_step_copies_styles_and_roundtrips_xlsx() {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.set_input(0, cell("A1"), "10");
        v.set_input(0, cell("A2"), "20");
        v.format(0, range("A1:A2"), &FormatPatch { bold: Some(true), number_format: Some("\"$\"#,##0.00".into()), ..Default::default() });
        v.set_input(0, cell("B1"), "=A1*2");
        v.set_input(0, cell("B2"), "=A2*2");
        v.select(0, (0, 0), (1, 1));

        assert!(v.autofill(0, range("A1:B2"), range("A1:B5")));
        assert_eq!(displays(&v, 0, &["A3", "A4", "A5"]), ["$30.00", "$40.00", "$50.00"]);
        assert_eq!(displays(&v, 0, &["B3", "B4", "B5"]), ["60", "80", "100"]);
        assert!(v.cell_info(0, cell("A5")).bold);

        // Save and reopen .xlsx.
        let bytes = v.save().unwrap();
        let reopened = SheetsView::open(&bytes, "autofill.xlsx").unwrap();
        assert_eq!(displays(&reopened, 0, &["A1", "A2", "A3", "A4", "A5"]), ["$10.00", "$20.00", "$30.00", "$40.00", "$50.00"]);
        assert_eq!(inputs(&reopened, 0, &["B3", "B4", "B5"]), ["=A3*2", "=A4*2", "=A5*2"]);
        assert_eq!(displays(&reopened, 0, &["B3", "B4", "B5"]), ["60", "80", "100"]);
        assert!(reopened.cell_info(0, cell("A5")).bold);

        // One undo restores all filled cells and the prior selection.
        assert!(v.undo());
        assert_eq!(v.sheets()[0].value(cell("A3")), &Value::Empty);
        assert_eq!(v.sheets()[0].value(cell("A5")), &Value::Empty);
        assert_eq!(v.sheets()[0].value(cell("B3")), &Value::Empty);
        assert_eq!(v.selection().range(), range("A1:B2"));

        // Redo brings it back.
        assert!(v.redo());
        assert_eq!(displays(&v, 0, &["A5", "B5"]), ["$50.00", "100"]);
        assert_eq!(v.selection().range(), range("A1:B5"));
    }

    #[test]
    fn fills_times_utf8_text_left_up_and_large_series() {
        let mut v = SheetsView::blank(Kind::Sheets);
        // Single time increments by 1 hour; 2-cell time increments by 30 minutes.
        v.sheets_mut()[0].set(cell("A1"), Value::Number(9.0 / 24.0));
        v.format(0, range("A1:A1"), &FormatPatch { number_format: Some("h:mm AM/PM".into()), ..Default::default() });
        assert!(v.autofill(0, range("A1:A1"), range("A1:A3")));
        assert_eq!(displays(&v, 0, &["A1", "A2", "A3"]), ["9:00 AM", "10:00 AM", "11:00 AM"]);

        v.sheets_mut()[0].set(cell("B1"), Value::Number(9.0 / 24.0));
        v.sheets_mut()[0].set(cell("B2"), Value::Number(9.5 / 24.0));
        v.format(0, range("B1:B2"), &FormatPatch { number_format: Some("h:mm AM/PM".into()), ..Default::default() });
        assert!(v.autofill(0, range("B1:B2"), range("B1:B5")));
        assert_eq!(displays(&v, 0, &["B1", "B2", "B3", "B4", "B5"]), ["9:00 AM", "9:30 AM", "10:00 AM", "10:30 AM", "11:00 AM"]);

        // A date by its Japanese era steps by a day.
        v.sheets_mut()[0].set(cell("C1"), Value::Number(46022.0));
        v.format(0, range("C1:C1"), &FormatPatch { number_format: Some("[$-411]gge".into()), ..Default::default() });
        assert!(v.autofill(0, range("C1:C1"), range("C1:C2")));
        assert_eq!(v.sheets()[0].value(cell("C2")), &Value::Number(46023.0));

        // UTF-8 numbered text filled right.
        v.set_input(0, cell("A5"), "Étude 1");
        v.set_input(0, cell("B5"), "Étude 2");
        assert!(v.autofill(0, range("A5:B5"), range("A5:D5")));
        assert_eq!(displays(&v, 0, &["A5", "B5", "C5", "D5"]), ["Étude 1", "Étude 2", "Étude 3", "Étude 4"]);

        // Fill left shifts formulas and produces #REF! when shifted before column A.
        v.set_input(0, cell("B7"), "=A7+1");
        assert!(v.autofill(0, range("B7:B7"), range("A7:B7")));
        assert_eq!(inputs(&v, 0, &["A7"]), ["=#REF!+1"]);

        // Fill up reverses weekdays, months, and quarters.
        v.set_input(0, cell("C3"), "Monday");
        assert!(v.autofill(0, range("C3:C3"), range("C1:C3")));
        assert_eq!(displays(&v, 0, &["C1", "C2", "C3"]), ["Saturday", "Sunday", "Monday"]);

        v.set_input(0, cell("D3"), "Q1 2026");
        assert!(v.autofill(0, range("D3:D3"), range("D1:D3")));
        assert_eq!(displays(&v, 0, &["D1", "D2", "D3"]), ["Q3 2025", "Q4 2025", "Q1 2026"]);

        // Large 500-row fill expands grid and undoes in one step.
        let mut big = SheetsView::blank(Kind::Sheets);
        big.set_input(0, cell("A1"), "1");
        big.set_input(0, cell("A2"), "2");
        big.set_input(0, cell("A3"), "3");
        assert!(big.autofill(0, range("A1:A3"), range("A1:A500")));
        assert_eq!(displays(&big, 0, &["A500"]), ["500"]);
        assert!(big.grid(0).rows >= 700);
        assert!(big.undo());
        assert_eq!(big.sheets()[0].value(cell("A500")), &Value::Empty);
        assert_eq!(big.sheets()[0].value(cell("A4")), &Value::Empty);
        assert_eq!(displays(&big, 0, &["A3"]), ["3"]);
    }

    #[test]
    fn handles_shared_formulas_when_reading_and_overwriting_leaders() {
        let mut base = SheetsView::blank(Kind::Sheets);
        base.set_input(0, cell("A1"), "2");
        let part = base.sheets()[0].part.clone().unwrap();
        let bytes = base.save().unwrap();
        let mut pkg = office_core::opc::Package::read(&bytes).unwrap();
        let xml = String::from_utf8(pkg.part(&part).unwrap().to_vec()).unwrap();
        let start = xml.find("<sheetData").unwrap();
        let end = xml.find("</sheetData>").map(|e| e + "</sheetData>".len()).unwrap_or_else(|| xml.find("/>").unwrap() + 2);
        let data = r#"<sheetData><row r="1"><c r="A1"><v>2</v></c><c r="B1"><f t="shared" ref="B1:B3" si="0">A1*10</f><v>20</v></c></row><row r="2"><c r="A2"><v>3</v></c><c r="B2"><f t="shared" si="0"/><v>30</v></c></row><row r="3"><c r="A3"><v>4</v></c><c r="B3"><f t="shared" si="0"/><v>40</v></c></row><row r="4"><c r="A4"><v>5</v></c></row></sheetData>"#;
        pkg.replace(&part, format!("{}{data}{}", &xml[..start], &xml[end..]).into_bytes()).unwrap();
        let bytes = pkg.to_bytes().unwrap();

        // Filling from a shared follower shifts its expanded formula.
        let mut v = SheetsView::open(&bytes, "shared.xlsx").unwrap();
        assert!(v.autofill(0, range("B3:B3"), range("B3:B4")));
        assert_eq!(inputs(&v, 0, &["B4"]), ["=A4*10"]);
        assert_eq!(displays(&v, 0, &["B4"]), ["50"]);

        // Overwriting a shared leader preserves remaining outside followers.
        let mut v2 = SheetsView::open(&bytes, "shared.xlsx").unwrap();
        assert!(v2.autofill(0, range("A1:A1"), range("A1:B1")));
        assert_eq!(displays(&v2, 0, &["B1"]), ["2"]);
        assert_eq!(inputs(&v2, 0, &["B2", "B3"]), ["=A2*10", "=A3*10"]);
        assert_eq!(displays(&v2, 0, &["B2", "B3"]), ["30", "40"]);
    }

    #[test]
    fn review_regressions_overflow_dates_years_and_cap() {
        let mut v = SheetsView::blank(Kind::Sheets);

        // 1. i128 overflow in numbered text, ordinals, and opposite-sign subtraction never panics.
        let max_id = format!("ID {}", i128::MAX);
        v.set_input(0, cell("A1"), &max_id);
        assert!(v.autofill(0, range("A1:A1"), range("A1:A3")));
        assert_eq!(displays(&v, 0, &["A2", "A3"]), [max_id.as_str(), max_id.as_str()]);

        let max_ord = format!("{}th", i128::MAX - 2); // 170141183460469231731687303715884105725th
        v.set_input(0, cell("B1"), &max_ord);
        assert!(v.autofill(0, range("B1:B1"), range("B1:B5")));
        assert_eq!(displays(&v, 0, &["B5"]), [max_ord.as_str()]);

        v.set_input(0, cell("C1"), &format!("Val {}", i128::MIN));
        v.set_input(0, cell("C2"), &format!("Val {}", i128::MAX));
        assert!(v.autofill(0, range("C1:C2"), range("C1:C4")));
        assert_eq!(displays(&v, 0, &["C3"]), [format!("Val {}", i128::MIN)]);

        // 2. Filling monthly dates upward before 1900 yields #NUM! instead of repeating source dates.
        v.set_input(0, cell("D4"), "1900-02-15");
        v.set_input(0, cell("D5"), "1900-03-15");
        assert!(v.autofill(0, range("D4:D5"), range("D1:D5")));
        assert_eq!(displays(&v, 0, &["D1", "D2", "D3", "D4", "D5"]), ["#NUM!", "#NUM!", "1900-01-15", "1900-02-15", "1900-03-15"]);

        // 3. Two-digit numbers after a month need an apostrophe to count as a year.
        v.set_input(0, cell("E1"), "Jan 15");
        assert!(v.autofill(0, range("E1:E1"), range("E1:E3")));
        assert_eq!(displays(&v, 0, &["E1", "E2", "E3"]), ["Jan 15", "Jan 16", "Jan 17"]);

        v.set_input(0, cell("F1"), "Jan '26");
        assert!(v.autofill(0, range("F1:F1"), range("F1:F3")));
        assert_eq!(displays(&v, 0, &["F1", "F2", "F3"]), ["Jan '26", "Feb '26", "Mar '26"]);

        // 4. Hard cap refuses fills whose lane count alone exceeds MAX_AUTOFILL_CELLS.
        assert!(!v.autofill(0, range("A1:A200000"), range("A1:B200000")));
    }
}
