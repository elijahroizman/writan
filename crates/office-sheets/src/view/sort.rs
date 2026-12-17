//! Sorting a range's rows by one of its columns, as Excel's Sort A to Z and Z to A do.

use std::cmp::Ordering;
use std::collections::HashMap;

use office_core::model::{CellRef, Range, SheetCell, Value};

use super::SheetsView;

/// How a value sorts: numbers, then text, then booleans, then errors, as Excel orders
/// them ascending. Blanks are last whichever way the sort goes.
#[derive(Debug, PartialEq, PartialOrd)]
enum Key {
    Number(f64),
    Text(String),
    Bool(bool),
    Error,
}

fn key(v: &Value) -> Option<Key> {
    Some(match v {
        Value::Empty => return None,
        Value::Number(n) => Key::Number(*n),
        Value::Bool(b) => Key::Bool(*b),
        Value::Error(_) => Key::Error,
        v => {
            let text = v.display();
            if text.is_empty() {
                return None;
            }
            Key::Text(text.to_lowercase())
        }
    })
}

/// The order Excel puts two keys in, blanks always last.
fn order(a: &Option<Key>, b: &Option<Key>, descending: bool) -> Ordering {
    match (a, b) {
        (None, None) => Ordering::Equal,
        (None, _) => Ordering::Greater,
        (_, None) => Ordering::Less,
        (Some(a), Some(b)) => {
            let o = a.partial_cmp(b).unwrap_or(Ordering::Equal);
            if descending {
                o.reverse()
            } else {
                o
            }
        }
    }
}

impl SheetsView {
    /// What a sort from the cell at `at` covers when only that cell is selected: its block
    /// of filled cells, less a first row that reads as headers (text above a column that
    /// isn't all text).
    pub fn sort_range(&self, sheet: usize, at: CellRef) -> Range {
        let mut r = self.current_region(sheet, at);
        let Some(s) = self.sheets().get(sheet) else { return r };
        let text = |row: u32, col: u32| matches!(s.value(CellRef::new(row, col)), Value::Text(_) | Value::Rich(_));
        let header = r.start.row < r.end.row
            && (r.start.col..=r.end.col).all(|c| text(r.start.row, c) || s.value(CellRef::new(r.start.row, c)).is_empty())
            && (r.start.col..=r.end.col)
                .any(|c| ((r.start.row + 1)..=r.end.row).any(|row| !text(row, c) && !s.value(CellRef::new(row, c)).is_empty()));
        if header && at.row > r.start.row {
            r.start.row += 1;
        }
        r
    }

    /// Sorts the rows of `range` by the values in column `by`, keeping rows that tie in their
    /// order. Cells move with their formatting; formulas move with their rows, their relative
    /// references shifted by as many rows, as Excel moves them. One undo step. Refuses
    /// (returns false) a range that cuts through merged cells.
    pub fn sort(&mut self, sheet: usize, range: Range, by: u32, descending: bool) -> bool {
        let Some(s) = self.sheets().get(sheet) else { return false };
        if !(range.start.col..=range.end.col).contains(&by) || range.start.row >= range.end.row {
            return false;
        }
        if s.merges.iter().any(|m| {
            m.start.row <= range.end.row && m.end.row >= range.start.row && m.start.col <= range.end.col && m.end.col >= range.start.col
        }) {
            return false;
        }
        let rows: Vec<u32> = (range.start.row..=range.end.row).collect();
        let keys: Vec<Option<Key>> = rows.iter().map(|&r| key(s.value(CellRef::new(r, by)))).collect();
        let mut order_of: Vec<usize> = (0..rows.len()).collect();
        order_of.sort_by(|&a, &b| order(&keys[a], &keys[b], descending));
        if order_of.iter().enumerate().all(|(i, &j)| i == j) {
            return true;
        }
        let mut moved: HashMap<CellRef, Option<SheetCell>> = HashMap::new();
        for (i, &j) in order_of.iter().enumerate() {
            let (to, from) = (rows[i], rows[j]);
            for col in range.start.col..=range.end.col {
                let cell = s.cell(CellRef::new(from, col)).cloned().map(|mut c| {
                    if let Some(f) = &c.formula {
                        let shifted = crate::formula::shift(f, i64::from(to) - i64::from(from), 0).unwrap_or_else(|_| (**f).clone());
                        c.formula = Some(Box::new(shifted));
                        c.value = Value::Empty;
                    }
                    c
                });
                moved.insert(CellRef::new(to, col), cell);
            }
        }
        let cells: Vec<CellRef> = moved.keys().copied().collect();
        self.change_cells(sheet, &cells, |v, at| {
            let Some(s) = v.sheets_mut().get_mut(sheet) else { return };
            let cell = s.cell_mut(at);
            match &moved[&at] {
                Some(from) => {
                    *cell = SheetCell { col: at.col, ..from.clone() };
                }
                None => {
                    cell.value = Value::Empty;
                    cell.formula = None;
                    cell.style = None;
                    cell.origin = Default::default();
                }
            }
        });
        true
    }
}
