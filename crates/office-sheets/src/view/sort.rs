//! Sorting the rows of a range by one or more of its columns, the way Excel does: whole rows of
//! the range move with their formats, relative references in their formulas follow them, and
//! blanks go last either way.

use std::cmp::Ordering;
use std::collections::HashMap;

use office_core::model::{CellRef, Kind, Origin, Range, SheetCell, Value};
use office_core::xml::{ns, Element};
use serde::{Deserialize, Serialize};

use super::filter::{is_hidden, Found, Home};
use super::{CStep, SheetsView};
use crate::{format_of, tables};

/// A column to sort by.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct SortKey {
    pub col: u32,
    #[serde(default)]
    pub desc: bool,
}

/// What sorting the selection would sort, for the sort dialog.
#[derive(Clone, Debug, Serialize)]
pub struct SortPlan {
    /// The rows and columns, with the header row if there is one.
    pub range: String,
    pub header: bool,
    /// Each column and what its first cell shows.
    pub columns: Vec<(u32, String)>,
    #[serde(skip)]
    cells: Range,
    #[serde(skip)]
    filter: Option<Found>,
}

/// A value as sorting compares it: numbers, then text, then FALSE and TRUE, then errors.
pub(super) enum Key {
    Number(f64),
    /// Without accents, case, hyphens and apostrophes, then as it is.
    Text(String, String),
    Bool(bool),
    Error,
    Blank,
}

impl Key {
    pub(super) fn new(v: &Value) -> Key {
        match v {
            Value::Empty => Key::Blank,
            Value::Number(n) => Key::Number(*n),
            Value::Bool(b) => Key::Bool(*b),
            Value::Error(_) => Key::Error,
            v => {
                let text = v.display().to_lowercase();
                Key::Text(text.chars().filter(|c| !matches!(c, '-' | '\'' | '\u{2019}')).flat_map(plain).collect(), text)
            }
        }
    }

    pub(super) fn compare(&self, other: &Key, desc: bool) -> Ordering {
        let rank = |k: &Key| match k {
            Key::Number(_) => 0,
            Key::Text(..) => 1,
            Key::Bool(_) => 2,
            Key::Error => 3,
            Key::Blank => 4,
        };
        let order = match (self, other) {
            (Key::Blank, _) | (_, Key::Blank) => return rank(self).cmp(&rank(other)),
            (Key::Number(a), Key::Number(b)) => a.total_cmp(b),
            (Key::Text(a, x), Key::Text(b, y)) => a.cmp(b).then_with(|| x.cmp(y)),
            (Key::Bool(a), Key::Bool(b)) => a.cmp(b),
            _ => rank(self).cmp(&rank(other)),
        };
        if desc {
            order.reverse()
        } else {
            order
        }
    }
}

/// A lowercase letter without its accent, so `é` sorts with `e` and not after `z`.
fn plain(c: char) -> impl Iterator<Item = char> {
    const FROM: &str = "àáâãäåāăąçćĉċčďđèéêëēĕėęěĝğġģĥħìíîïĩīĭįıĵķĺļľŀłñńņňòóôõöøōŏőŕŗřśŝşšșţťŧțùúûüũūŭůűųŵýÿŷźżž";
    const TO: &str = "aaaaaaaaacccccddeeeeeeeeegggghhiiiiiiiiijklllllnnnnooooooooorrrsssssttttuuuuuuuuuuwyyyzzz";
    let two = match c {
        'ß' => Some(['s', 's']),
        'æ' => Some(['a', 'e']),
        'œ' => Some(['o', 'e']),
        _ => None,
    };
    let one = match c {
        _ if c.is_ascii() => c,
        c => FROM.chars().position(|f| f == c).and_then(|i| TO.chars().nth(i)).unwrap_or(c),
    };
    let [a, b] = two.map_or([Some(one), None], |[a, b]| [Some(a), Some(b)]);
    a.into_iter().chain(b)
}

impl SheetsView {
    /// The block of cells a command on a list works on: the filled cells around a single cell or
    /// a selection of one column, and otherwise the selection, no further than the used cells.
    pub(super) fn block_of(&self, sheet: usize, range: Range) -> Option<Range> {
        let s = self.sheets().get(sheet)?;
        let used = s.used_range()?;
        let mut range = range;
        range.end.row = range.end.row.min(used.end.row);
        range.end.col = range.end.col.min(used.end.col);
        if range.start.row > range.end.row || range.start.col > range.end.col {
            return None;
        }
        if range.start.col == range.end.col {
            // Start from the column's first filled cell: a whole column can begin with blanks.
            let first = (range.start.row..=range.end.row).find(|&r| !s.value(CellRef::new(r, range.start.col)).is_empty());
            range = self.current_region(sheet, CellRef::new(first.unwrap_or(range.start.row), range.start.col));
            // The region reaches for neighbours even from a blank cell: trim the blank edge rows.
            let filled = |r: u32| (range.start.col..=range.end.col).any(|c| !s.value(CellRef::new(r, c)).is_empty());
            range.start.row = (range.start.row..=range.end.row).find(|&r| filled(r))?;
        }
        Some(range)
    }

    /// What sorting `range` would sort, or why it can't.
    pub fn sort_plan(&self, sheet: usize, range: Range) -> Result<SortPlan, String> {
        let s = self.sheets().get(sheet).ok_or("That sheet is gone")?;
        // Cells picked in a filtered list or a table stand for all of it: sorting only some of its
        // columns would split its rows.
        let filter = self.filter_at(sheet, range.start);
        let (cells, header) = match &filter {
            Some(f) => (f.range, true),
            None => {
                let mut cells = self.block_of(sheet, range).ok_or("There's nothing here to sort")?;
                // A table keeps its totals under its rows, with or without its filter.
                let table = self.table_part_at(sheet, range.start);
                let header = table.is_some() || self.has_header(sheet, cells);
                if let Some((_, r)) = table {
                    cells = r;
                }
                (cells, header)
            }
        };
        let last = s.rows.last().map_or(0, |r| r.index);
        let cells = Range { end: CellRef::new(cells.end.row.min(last).max(cells.start.row), cells.end.col), ..cells };
        let columns = (cells.start.col..=cells.end.col)
            .take(1000)
            .map(|c| (c, crate::display(&self.doc, sheet, CellRef::new(cells.start.row, c))))
            .collect();
        Ok(SortPlan { range: cells.to_string(), header, columns, cells, filter })
    }

    /// Whether a block's first row reads as its headers: text over something else, formatted
    /// apart from the row under it, or frozen.
    fn has_header(&self, sheet: usize, r: Range) -> bool {
        let Some(s) = self.sheets().get(sheet) else { return false };
        if r.start.row == r.end.row {
            return false;
        }
        let cols = || r.start.col..=r.end.col;
        let top = |c: u32| s.value(CellRef::new(r.start.row, c));
        let text = |v: &Value| matches!(v, Value::Text(_) | Value::Rich(_));
        if !cols().all(|c| text(top(c)) || top(c).is_empty()) || !cols().any(|c| text(top(c))) {
            return false;
        }
        if super::freeze::frozen(&s.origin).0 == r.start.row + 1 {
            return true;
        }
        let under =
            |c: u32| (r.start.row + 1..=r.end.row.min(r.start.row + 50)).map(|row| s.value(CellRef::new(row, c))).find(|v| !v.is_empty());
        cols().any(|c| {
            let look = |row: u32| {
                let f = format_of(&self.doc, sheet, CellRef::new(row, c));
                (f.font.bold, f.fill.pattern == "solid", f.fill.fg)
            };
            text(top(c)) && (under(c).is_some_and(|v| !text(v)) || look(r.start.row) != look(r.start.row + 1))
        })
    }

    /// Sorts the rows of `range` by `keys`, the first first. `header` says whether its first row
    /// stays where it is. Rows that don't show stay put, as in Excel.
    pub fn sort(&mut self, sheet: usize, range: Range, keys: &[SortKey], header: Option<bool>) -> Result<(), String> {
        let plan = self.sort_plan(sheet, range)?;
        let header = header.unwrap_or(plan.header) || plan.filter.is_some();
        let mut data = plan.cells;
        data.start.row += u32::from(header);
        if data.start.row > data.end.row || keys.is_empty() {
            return Err("There's nothing here to sort".into());
        }
        if keys.iter().any(|k| !(data.start.col..=data.end.col).contains(&k.col)) {
            return Err("Pick a column in the cells to sort".into());
        }
        let overlaps = |r: &Range| {
            r.start.row <= data.end.row && data.start.row <= r.end.row && r.start.col <= data.end.col && data.start.col <= r.end.col
        };
        let s = &self.sheets()[sheet];
        if s.merges.iter().any(overlaps) {
            return Err("Cells to sort can't be merged. Unmerge them first.".into());
        }
        let array = |c: &SheetCell| {
            let f = c.origin.get()?.child(ns::X, "f").filter(|f| f.attr("t") == Some("array"))?;
            Range::parse(f.attr("ref")?)
        };
        if s.rows.iter().flat_map(|r| &r.cells).filter_map(array).any(|r| overlaps(&r)) {
            return Err("These cells hold an array formula, whose cells can't move apart.".into());
        }

        // The rows that move, and which row goes where.
        let rows: Vec<u32> = {
            let hidden = |r: u32| s.rows.binary_search_by_key(&r, |r| r.index).is_ok_and(|i| is_hidden(&s.rows[i]));
            (data.start.row..=data.end.row).filter(|&r| !hidden(r)).collect()
        };
        let sort_keys: Vec<Vec<Key>> =
            rows.iter().map(|&r| keys.iter().map(|k| Key::new(s.value(CellRef::new(r, k.col)))).collect()).collect();
        let mut order: Vec<usize> = (0..rows.len()).collect();
        order.sort_by(|&a, &b| {
            keys.iter()
                .enumerate()
                .map(|(i, k)| sort_keys[a][i].compare(&sort_keys[b][i], k.desc))
                .find(|o| o.is_ne())
                .unwrap_or(Ordering::Equal)
        });
        drop(sort_keys);
        let from: HashMap<u32, u32> = rows.iter().zip(&order).map(|(&to, &i)| (to, rows[i])).filter(|(to, from)| to != from).collect();

        // Each cell's new content. A shared formula's cells part ways, so each gets its own text.
        let csv = self.kind == Kind::Csv;
        let mut next: HashMap<CellRef, Option<SheetCell>> = HashMap::new();
        let mut formulas = crate::SheetFormulas::new(s);
        let lo = s.rows.partition_point(|r| r.index < data.start.row);
        let to: HashMap<u32, u32> = from.iter().map(|(&to, &from)| (from, to)).collect();
        if !from.is_empty() {
            for row in s.rows[lo..].iter().take_while(|r| r.index <= data.end.row) {
                let dest = to.get(&row.index).copied().unwrap_or(row.index);
                let first = row.cells.partition_point(|c| c.col < data.start.col);
                for c in row.cells[first..].iter().take_while(|c| c.col <= data.end.col) {
                    let at = CellRef::new(row.index, c.col);
                    let shared = crate::shared(&c.origin).is_some();
                    if dest == row.index && !shared {
                        continue;
                    }
                    let mut cell = c.clone();
                    if let Some(f) = formulas.read(at, c) {
                        let f = crate::formula::shift(&f, i64::from(dest) - i64::from(row.index), 0).unwrap_or(f);
                        cell.formula = Some(Box::new(f));
                    }
                    if shared || !csv {
                        cell.origin = Origin::default();
                    }
                    next.insert(CellRef::new(dest, c.col), Some(cell));
                    if dest != row.index {
                        next.entry(at).or_insert(None);
                    }
                }
            }
        }
        let outside = if from.is_empty() { HashMap::new() } else { super::commands::move_formula_edits(s, Some(data), None) };
        let mut cells: Vec<CellRef> = next.keys().chain(outside.keys()).copied().collect();
        cells.sort_unstable();
        cells.dedup();

        let before = self.sel;
        let mut steps: Vec<CStep> = Vec::new();
        steps.extend(self.cell_changes(sheet, &cells, |v, at| {
            let s = &mut v.sheets_mut()[sheet];
            if let Some(f) = outside.get(&at) {
                let cell = s.cell_mut(at);
                cell.formula = Some(Box::new(f.clone()));
                super::commands::drop_formula_markup(&mut cell.origin);
            } else if let Some(cell) = next.remove(&at) {
                super::commands::put_cell(s, at, cell);
            }
        }));
        steps.extend(self.move_links(sheet, data, &to));
        if let Some(f) = plan.filter.filter(|_| !csv) {
            steps.extend(self.note_sort(sheet, f, data, keys)?);
        }
        if !steps.is_empty() {
            self.changed(Some(sheet));
            self.record(steps, before);
        }
        Ok(())
    }

    /// Moves the links on sorted cells with them.
    fn move_links(&mut self, sheet: usize, data: Range, to: &HashMap<u32, u32>) -> Option<CStep> {
        let s = self.sheets_mut().get_mut(sheet)?;
        let mut root = s.origin.get().filter(|r| r.child(ns::X, "hyperlinks").is_some())?.clone();
        let mut moved = false;
        for link in root.child_mut(ns::X, "hyperlinks")?.elements_mut() {
            let Some(r) = tables::range(link).filter(|r| r.start == r.end && data.contains(r.start)) else { continue };
            if let Some(&row) = to.get(&r.start.row) {
                link.set_attr("", "ref", CellRef::new(row, r.start.col).to_string());
                moved = true;
            }
        }
        if !moved {
            return None;
        }
        let (before_origin, size) = (s.origin.clone(), s.size);
        s.origin = Origin::new(root);
        Some(CStep::SheetMeta { sheet, before_origin, after_origin: s.origin.clone(), before_size: size, after_size: size })
    }

    /// Saves what a filtered list was sorted by, which its button shows.
    fn note_sort(&mut self, sheet: usize, f: Found, data: Range, keys: &[SortKey]) -> Result<Vec<CStep>, String> {
        let mut state = Element::new(ns::X, "sortState").with_attr("", "ref", data.to_string());
        for k in keys {
            let mut by = Element::new(ns::X, "sortCondition");
            if k.desc {
                by.set_attr("", "descending", "1");
            }
            let col = Range { start: CellRef::new(data.start.row, k.col), end: CellRef::new(data.end.row, k.col) };
            state.push(by.with_attr("", "ref", format!("{}:{}", col.start, col.end)));
        }
        let mut el = f.el;
        el.remove_children(ns::X, "sortState");
        // A sheet's filter holds its own. A table's is beside its filter.
        let beside = matches!(f.home, Home::Table(_)).then(|| state.clone());
        if beside.is_none() {
            el.place(state, super::filter::AUTO_FILTER);
        }
        self.write_filter(sheet, &f.home, Some(&el), beside)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(rows: &[&str]) -> SheetsView {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.paste(0, Range::parse("A1").unwrap(), &rows.join("\n"), None);
        v
    }

    fn column(v: &SheetsView, col: u32) -> Vec<String> {
        let last = v.sheets()[0].rows.last().map_or(0, |r| r.index);
        (0..=last).map(|r| crate::display(v.doc(), 0, CellRef::new(r, col))).collect()
    }

    fn sort(v: &mut SheetsView, range: &str, col: u32, desc: bool) -> Result<(), String> {
        v.sort(0, Range::parse(range).unwrap(), &[SortKey { col, desc }], None)
    }

    #[test]
    fn sorts_whole_rows_by_type_with_blanks_last_both_ways() {
        let mut v = book(&["b\t1", "\t2", "10\t3", "TRUE\t4", "A\t5", "9\t6", "é\t7", "f\t8", "co-op\t9", "coon\t10"]);
        sort(&mut v, "A1", 0, false).unwrap();
        assert_eq!(column(&v, 0), ["9", "10", "A", "b", "coon", "co-op", "é", "f", "TRUE", ""]);
        assert_eq!(column(&v, 1), ["6", "3", "5", "1", "10", "9", "7", "8", "4", "2"]);
        sort(&mut v, "A1", 0, true).unwrap();
        assert_eq!(column(&v, 0), ["TRUE", "f", "é", "co-op", "coon", "b", "A", "10", "9", ""]);
        v.undo();
        v.undo();
        assert_eq!(column(&v, 0)[..4], ["b", "", "10", "TRUE"]);
    }

    #[test]
    fn keeps_a_header_moves_formats_and_adjusts_formulas() {
        let mut v = book(&["Name\tQty\tPrice\tTotal", "Pear\t3\t2\t=B2*C2", "Apple\t5\t1\t=B3*C3", "Fig\t1\t9\t=B4*C4+$B$2"]);
        v.set_input(0, CellRef::new(6, 3), "=SUM(D2:D4)");
        let bold = super::super::FormatPatch { bold: Some(true), ..Default::default() };
        v.format(0, Range::parse("A2").unwrap(), &bold);
        // One cell stands for the block around it, and its first row reads as headers.
        sort(&mut v, "A3", 0, false).unwrap();
        assert_eq!(column(&v, 0)[..4], ["Name", "Apple", "Fig", "Pear"]);
        assert_eq!(v.cell_info(0, CellRef::parse("D2").unwrap()).input, "=B2*C2");
        assert_eq!(v.cell_info(0, CellRef::parse("D3").unwrap()).input, "=B3*C3+$B$2");
        assert_eq!(column(&v, 3)[..4], ["Total", "5", "14", "6"]);
        assert_eq!(column(&v, 3)[6], "25");
        assert!(v.cell_info(0, CellRef::parse("A4").unwrap()).bold && !v.cell_info(0, CellRef::parse("A2").unwrap()).bold);
        // Two columns, and a header the caller says isn't one.
        let keys = [SortKey { col: 1, desc: true }, SortKey { col: 0, desc: false }];
        v.sort(0, Range::parse("A2:D4").unwrap(), &keys, Some(false)).unwrap();
        assert_eq!(column(&v, 1)[1..4], ["5", "3", "1"]);
    }

    #[test]
    fn refuses_what_excel_refuses() {
        let mut v = book(&["b\t1", "a\t2"]);
        v.toggle_merge(0, Range::parse("A1:B1").unwrap());
        assert!(sort(&mut v, "A1:B2", 0, false).unwrap_err().contains("merged"));
        assert!(sort(&mut SheetsView::blank(Kind::Sheets), "A1", 0, false).is_err());
        let mut v = book(&["b\t1", "a\t2"]);
        assert!(sort(&mut v, "A1:B2", 5, false).is_err());
    }

    #[test]
    fn a_csv_keeps_how_its_fields_were_written() {
        let mut v = SheetsView::open(b"Item,Cost\r\nb,4250.00\r\na,\"1,000.50\"\r\n", "x.csv").unwrap();
        sort(&mut v, "A2", 0, false).unwrap();
        assert_eq!(String::from_utf8(v.save().unwrap()).unwrap(), "Item,Cost\r\na,\"1,000.50\"\r\nb,4250.00\r\n");
    }

    #[test]
    fn shared_formulas_part_ways() {
        let mut pkg = office_core::opc::Package::read(&SheetsView::blank(Kind::Sheets).save().unwrap()).unwrap();
        let xml = format!(
            r#"<worksheet xmlns="{}"><sheetData><row r="1"><c r="A1"><v>3</v></c><c r="B1"><f t="shared" ref="B1:B4" si="0">A1*2</f><v>6</v></c></row><row r="2"><c r="A2"><v>1</v></c><c r="B2"><f t="shared" si="0"/><v>2</v></c></row><row r="3"><c r="A3"><v>4</v></c><c r="B3"><f t="shared" si="0"/><v>8</v></c></row><row r="4"><c r="A4"><v>9</v></c><c r="B4"><f t="shared" si="0"/><v>18</v></c></row></sheetData></worksheet>"#,
            ns::X
        );
        pkg.replace("xl/worksheets/sheet1.xml", xml.into_bytes()).unwrap();
        let mut v = SheetsView::open(&pkg.to_bytes().unwrap(), "s.xlsx").unwrap();
        v.sort(0, Range::parse("A1:B3").unwrap(), &[SortKey { col: 0, desc: true }], Some(false)).unwrap();
        assert_eq!(column(&v, 1), ["8", "6", "2", "18"]);
        let back = SheetsView::open(&v.save().unwrap(), "s.xlsx").unwrap();
        let inputs: Vec<_> = (0..4).map(|r| back.cell_info(0, CellRef::new(r, 1)).input).collect();
        assert_eq!(inputs, ["=A1*2", "=A2*2", "=A3*2", "=A4*2"]);
    }
}
