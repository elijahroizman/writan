//! Sorting a range's rows by one of its columns, as Excel's Sort A to Z and Z to A do,
//! and filtering them to one value of a column.

use std::cmp::Ordering;
use std::collections::HashMap;

use office_core::model::{CellRef, Origin, Range, SheetCell, Value};
use office_core::xml::{ns, Element, Node};

use super::{CStep, SheetsView};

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
    /// isn't all text), or the rows of the table it is in.
    pub fn sort_range(&self, sheet: usize, at: CellRef) -> Range {
        // A table sorts its rows under its header row, as Excel does.
        if let Some((_, mut r)) = self.table_filter(sheet, at) {
            if at.row > r.start.row && r.start.row < r.end.row {
                r.start.row += 1;
            }
            return r;
        }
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

    /// What a filter from the cell at `at` covers, header row first: the table the cell is
    /// in, or the sheet's filter when the cell is in it, or else the cell's block of filled cells.
    pub fn filter_region(&self, sheet: usize, at: CellRef) -> Range {
        if let Some((_, range)) = self.table_filter(sheet, at) {
            return range;
        }
        self.filter_range(sheet).filter(|r| r.contains(at)).unwrap_or_else(|| self.current_region(sheet, at))
    }

    /// The range a sheet's own filter covers, header row first, if it has one.
    pub fn filter_range(&self, sheet: usize) -> Option<Range> {
        let root = self.sheets().get(sheet)?.origin.get()?;
        Range::parse(root.child(ns::X, "autoFilter")?.attr("ref")?)
    }

    /// The filter that hides rows and that "Show all rows" clears from the cell at `at`: the
    /// table's when the cell is in a table, else the sheet's. None when it filters nothing.
    pub fn active_filter(&self, sheet: usize, at: CellRef) -> Option<Range> {
        let filtering = |auto: Option<&Element>| auto.is_some_and(|a| a.child(ns::X, "filterColumn").is_some());
        if let Some((part, range)) = self.table_filter(sheet, at) {
            let xml = self.doc.package.as_ref()?.xml_shared(&part).ok()?;
            return filtering(xml.root.child(ns::X, "autoFilter")).then_some(range);
        }
        let root = self.sheets().get(sheet)?.origin.get()?;
        let auto = root.child(ns::X, "autoFilter");
        filtering(auto).then(|| Range::parse(auto?.attr("ref")?)).flatten()
    }

    /// The table part around `at` and the range its filter covers, header row first and
    /// without a totals row. None for a table without a header row, which has nothing to
    /// filter by.
    fn table_filter(&self, sheet: usize, at: CellRef) -> Option<(String, Range)> {
        let pkg = self.doc.package.as_ref()?;
        let s = self.sheets().get(sheet)?;
        crate::tables::parts(pkg, s).into_iter().find_map(|(_, part)| {
            let xml = pkg.xml_shared(&part).ok()?;
            let root = &xml.root;
            let table = crate::tables::range(root).filter(|r| r.contains(at))?;
            let count = |name: &str, default: u32| root.attr(name).and_then(|n| n.parse::<u32>().ok()).unwrap_or(default);
            if count("headerRowCount", 1) == 0 {
                return None;
            }
            let mut range = table;
            range.end.row = range.end.row.saturating_sub(count("totalsRowCount", 0)).max(range.start.row);
            let range = root.child(ns::X, "autoFilter").and_then(|a| Range::parse(a.attr("ref")?)).unwrap_or(range);
            Some((part, range))
        })
    }

    /// Filters the rows under `range`'s header row to those whose column `col` shows `keep`,
    /// as Excel's AutoFilter does with one value ticked. `None` shows every row again. The
    /// filter is written where Excel keeps it: in the table's own `autoFilter` when `range` is
    /// a table's, else in the sheet's, which Excel allows one of. Clearing keeps the
    /// `autoFilter`, as Excel's Clear Filter does. One undo step.
    pub fn filter(&mut self, sheet: usize, range: Range, col: u32, keep: Option<&str>) {
        if sheet >= self.sheets().len() || !(range.start.col..=range.end.col).contains(&col) {
            return;
        }
        let table = self.table_filter(sheet, range.start).filter(|(_, r)| *r == range).map(|(part, _)| part);
        let mut hide: Vec<(u32, bool)> = ((range.start.row + 1)..=range.end.row)
            .map(|r| (r, keep.is_some_and(|k| crate::display(&self.doc, sheet, CellRef::new(r, col)) != k)))
            .collect();
        // A sheet holds one filter: moving it elsewhere shows the rows the old one hid.
        let old = self.filter_range(sheet).filter(|old| table.is_none() && *old != range);
        if let Some(old) = old {
            hide.extend(((old.start.row + 1)..=old.end.row).filter(|r| !(range.start.row..=range.end.row).contains(r)).map(|r| (r, false)));
        }
        let col_id = col - range.start.col;
        let before = self.sheets()[sheet].clone();
        let sel = self.sel;
        for &(row, hidden) in &hide {
            crate::set_row_hidden(&mut self.doc, sheet, row, hidden);
        }
        let mut steps = vec![];
        match table {
            None => {
                let s = &mut self.sheets_mut()[sheet];
                let mut root = s.origin.get().cloned().unwrap_or_else(|| {
                    let mut ws = Element::new(ns::X, "worksheet");
                    ws.declare(None, ns::X);
                    ws.push(Element::new(ns::X, "sheetData"));
                    ws
                });
                let reference = format!("{}:{}", range.start, range.end);
                if old.is_some() || root.child(ns::X, "autoFilter").is_none() {
                    root.remove_children(ns::X, "autoFilter");
                    root.place(Element::new(ns::X, "autoFilter").with_attr("", "ref", &reference), crate::rules::WORKSHEET);
                }
                if let Some(auto) = root.child_mut(ns::X, "autoFilter") {
                    set_filter_column(auto, col_id, keep);
                }
                s.origin = Origin::new(root);
            }
            Some(part) => {
                let Some(pkg) = self.doc.package.as_mut() else { return };
                let (Ok(mut xml), Ok(was)) = (pkg.xml(&part), pkg.part(&part).map(<[u8]>::to_vec)) else { return };
                if xml.root.child(ns::X, "autoFilter").is_none() {
                    let auto = Element::new(ns::X, "autoFilter").with_attr("", "ref", format!("{}:{}", range.start, range.end));
                    xml.root.children.insert(0, Node::Element(auto));
                }
                if let Some(auto) = xml.root.child_mut(ns::X, "autoFilter") {
                    set_filter_column(auto, col_id, keep);
                }
                let after = xml.to_bytes();
                super::rules::put_part(pkg, &part, &after);
                steps.push(CStep::Part { name: part, before: was, after });
            }
        }
        let after = self.sheets()[sheet].clone();
        steps.insert(0, CStep::Sheet { sheet, before: Box::new(before), after: Box::new(after) });
        self.changed(Some(sheet));
        self.record(steps, sel);
    }
}

/// Sets an `autoFilter` to keep the rows whose column `col_id` (from its first) shows `keep`,
/// or to filter nothing. Its other children, such as a sort state, stay.
fn set_filter_column(auto: &mut Element, col_id: u32, keep: Option<&str>) {
    auto.remove_children(ns::X, "filterColumn");
    let Some(keep) = keep else { return };
    let mut filters = Element::new(ns::X, "filters");
    if keep.is_empty() {
        filters.set_attr("", "blank", "1");
    } else {
        filters.push(Element::new(ns::X, "filter").with_attr("", "val", keep));
    }
    let mut column = Element::new(ns::X, "filterColumn").with_attr("", "colId", col_id.to_string());
    column.push(filters);
    // The schema puts filter columns before a sort state.
    auto.children.insert(0, Node::Element(column));
}
