//! Tables that grow as someone types, as in Excel: something right under a table's last row or right beside its last column
//! becomes part of it, and a formula typed in an empty column fills it. Each is a change of its own after the typing, so
//! undo takes it back first.
//!
//! While sharing it can't be lost, as what its author typed next would be lost with it. So a copy that takes such a change
//! goes by what it's for ([`Growth`]) and makes it anew from the workbook as it is by then ([`SheetsView::planned`]), which
//! may leave nothing of it. Its author's copy does too.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use office_core::formats::xlsx::escape;
use office_core::model::{CellRef, Range, SheetCell, Value};
use office_core::xml::{ns, Element, Node, XmlDoc};
use office_engine::collab;
use serde::{Deserialize, Serialize};

use super::collab::following;
use super::commands::{rewrite_formula, CellChange};
use super::follow::Place;
use super::headers::{columns, columns_mut, free, header_row, named};
use super::rules::put_part;
use super::table_edit::{count, TABLE_COLUMN};
use super::{CStep, SheetsView};
use crate::formula::{file_text, leaves_out_table, shift, with_tables};
use crate::tables;

/// A formula as it would be typed, and the cell it's for.
type Typed = (String, CellRef);

/// What a change that has a table grow, or fills columns with a formula, is for. It's a step of its own before those that do
/// it ([`CStep::Grow`]): the table's part, its cells, and the rules on them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Growth {
    /// The table's part.
    pub(super) part: String,
    pub(super) rows: u32,
    /// The ids of its new columns, which two people's have in common, and where the header of one has a formula, that and what
    /// it's called: it can come to something else on another copy.
    pub(super) cols: Vec<(String, Option<HeaderFormula>)>,
    /// The ids of the columns that get a formula.
    pub(super) fills: Vec<String>,
    /// For a row from [`SheetsView::add_table_row`], how its author's copy had each column's cells locked, by the columns'
    /// ids. Without these the table of a protected sheet doesn't grow.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) locks: Vec<(String, Lock)>,
    /// Those steps take it back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) undone: bool,
}

/// A header's formula, and what its column is called.
pub(super) type HeaderFormula = (String, String);

/// What a table should become.
pub(super) struct Wanted {
    pub to: Range,
    /// The columns to fill with the one formula in them.
    pub fills: Vec<u32>,
    /// The new columns, with what [`Growth::cols`] says of them, unless it's this copy that has the table grow.
    pub names: Option<BTreeMap<u32, Option<HeaderFormula>>>,
}

/// What goes in the cells of a table that grows.
#[derive(Default)]
pub(super) struct Put {
    /// Headers.
    names: HashMap<CellRef, String>,
    /// By their columns.
    formulas: HashMap<u32, Typed>,
    /// The rows that cells of each column look like.
    like: HashMap<u32, u32>,
    /// How those that are empty are locked, by their columns, where that's not up to how they look.
    pub locks: HashMap<u32, Lock>,
    /// The cells that get those: a formula only where they're empty.
    cells: Vec<CellRef>,
}

/// Whether a protected sheet keeps a cell from changing, and its formula from showing.
pub(super) type Lock = (bool, bool);

/// The formats of two cells, and how the second is to be locked.
type Looks = (u32, u32, Option<Lock>);

/// The last row a table had, and its range with the new ones.
pub(super) type Rows = (u32, Range);

/// Where a copy is in taking a change that has a table grow.
pub(super) enum Growing {
    Part(Growth),
    Cells(String, Option<Put>, Option<Rows>),
    Rules(String, Option<Rows>),
}

impl Growing {
    /// The kind of step it goes on with.
    pub fn next(&self) -> &'static str {
        match self {
            Growing::Part(_) => "part",
            Growing::Cells(..) => "cells",
            Growing::Rules(..) => "follow",
        }
    }
}

/// The cells a step puts something in that had nothing.
pub(super) fn filled(step: &CStep, on: usize) -> Vec<CellRef> {
    let CStep::Cells { sheet, cells } = step else { return Vec::new() };
    let blank = |c: &Option<_>| c.as_ref().is_none_or(is_blank);
    cells.iter().filter(|(_, old, new)| *sheet == on && blank(old) && !blank(new)).map(|c| c.0).collect()
}

/// What an array fills a cell with isn't its own, and other copies may not have it yet.
fn is_blank(c: &SheetCell) -> bool {
    (c.value.is_empty() || c.spilled.yes()) && !crate::cell_has_formula(c)
}

/// What a table's range becomes with the cells of `with`, which are right under it or right beside it.
fn reach(table: Range, with: Range) -> Option<Range> {
    let CellRef { row, col, .. } = table.end;
    let under = with.start.row == row + 1 && with.start.col >= table.start.col && with.end.col <= col;
    let beside = with.start.col == col + 1 && with.start.row >= table.start.row && with.end.row <= row;
    let end = if under { CellRef::new(with.end.row, col) } else { CellRef::new(row, with.end.col) };
    (under || beside).then_some(Range { end, ..table })
}

/// What a table's range becomes with the cells of `new`: [`reach`] for those that aren't in it.
fn with_cells(table: Range, new: &[CellRef]) -> Option<Range> {
    let mut outside = new.iter().filter(|at| !table.contains(**at));
    let Some(first) = outside.next() else { return Some(table) };
    let all = outside.fold(Range { start: *first, end: *first }, |r, at| Range {
        start: CellRef::new(r.start.row.min(at.row), r.start.col.min(at.col)),
        end: CellRef::new(r.end.row.max(at.row), r.end.col.max(at.col)),
    });
    reach(table, all)
}

/// The rows of a table between its headers and its totals.
fn data_rows(table: &Element, range: Range) -> std::ops::RangeInclusive<u32> {
    let end = range.end.row + 1 - count(table, "totalsRowCount", 0).min(range.rows());
    range.start.row + count(table, "headerRowCount", 1)..=end.saturating_sub(1)
}

impl SheetsView {
    /// The table that `new`, cells just filled in, are in, right under or right beside, with room for them: its part, and its
    /// range as it is and with them.
    fn table_for(&self, sheet: usize, new: &[CellRef]) -> Option<(String, Arc<XmlDoc>, Range, Range)> {
        let pkg = self.doc.package.as_ref().filter(|_| !new.is_empty())?;
        let all: Vec<_> = tables::parts(pkg, self.sheets().get(sheet)?)
            .into_iter()
            .filter_map(|(_, part)| {
                let xml = pkg.xml_shared(&part).ok().filter(|x| x.root.is(ns::X, "table"))?;
                let range = tables::range(&xml.root)?;
                Some((part, xml, range))
            })
            .collect();
        let inside = |range: &Range| new.iter().all(|at| range.contains(*at));
        if let Some((part, xml, range)) = all.iter().find(|t| inside(&t.2)) {
            return Some((part.clone(), xml.clone(), *range, *range));
        }
        let but = new.iter().copied().collect();
        all.into_iter().find_map(|(part, xml, range)| {
            let to = with_cells(range, new).filter(|to| strips(range, *to).all(|r| self.room(sheet, r, &but)))?;
            Some((part, xml, range, to))
        })
    }

    /// Has the table that `new`, cells just filled in, are right under or beside take them in. `typed`, a formula in an empty
    /// column of a table fills that.
    pub(super) fn grow_tables(&mut self, sheet: usize, new: &[CellRef], typed: bool) {
        let has_formula = |at: CellRef| self.sheets()[sheet].cell(at).is_some_and(crate::cell_has_formula);
        let formula = match new {
            [at] if typed && has_formula(*at) => Some(*at),
            _ => None,
        };
        if self.protection(sheet).is_some() {
            return;
        }
        let Some((part, xml, range, to)) = self.table_for(sheet, new) else { return };
        if to == range && formula.is_none() || new.iter().any(|at| self.spills(sheet, *at)) {
            return;
        }
        // Not a formula in a new row, whose column has others.
        let rows = data_rows(&xml.root, to);
        let empty = |at: &CellRef| {
            let mut others = rows.clone().filter(|r| *r != at.row).map(|r| self.sheets()[sheet].cell(CellRef::new(r, at.col))).peekable();
            others.peek().is_some() && others.all(|c| c.is_none_or(|c| c.value.is_empty() && !crate::cell_has_formula(c)))
        };
        let fills = formula.filter(|at| to.end.row == range.end.row && rows.contains(&at.row) && empty(at));
        if to == range && fills.is_none() {
            return;
        }
        let header = header_row(&xml.root, range);
        let formula_of = |col: u32| crate::formula(&self.doc, sheet, CellRef::new(header?, col));
        let formulas: Vec<Option<String>> = (range.end.col + 1..=to.end.col).map(formula_of).collect();
        let last = *data_rows(&xml.root, range).end();
        let wanted = Wanted { to, fills: fills.map(|at| at.col).into_iter().collect(), names: None };
        let Some((xml, put)) = self.planned(sheet, (*xml).clone(), wanted) else { return };
        let columns: Vec<&Element> = columns(&xml.root).collect();
        let id = fills.and_then(|at| columns.get((at.col - range.start.col) as usize)?.attr("id"));
        let new = columns[range.cols() as usize..].iter().zip(formulas);
        let cols = new.filter_map(|(c, f)| Some((c.attr("id")?.to_string(), f.map(|f| (f, named(c)))))).collect();
        let rows = to.rows() - range.rows();
        let growth = Growth {
            part: part.clone(),
            rows,
            cols,
            fills: id.map(str::to_string).into_iter().collect(),
            locks: Vec::new(),
            undone: false,
        };
        let mut steps = vec![CStep::Grow(growth), self.put_table(&part, &xml.to_bytes()), self.put_cells(sheet, put)];
        if rows > 0 {
            steps.push(self.lengthen_rules(sheet, (last, to)));
        }
        self.changed(None);
        // Apart from what was typed, and from what's typed next.
        collab::stage(self);
        self.record(steps, self.sel);
        collab::stage(self);
    }

    /// Gives a table on a protected sheet that allows putting in rows one more, when `at` is its last cell that can be picked.
    /// It has the formulas, formats and rules of the row over it, and is locked where that is. Gives whether it did.
    pub fn add_table_row(&mut self, sheet: usize, at: CellRef) -> bool {
        let Some(allows) = self.protection(sheet).map(|p| p.allows).filter(|a| a.contains(&"insertRows")) else { return false };
        let Some((part, xml, range, _)) = self.table_for(sheet, &[at]).filter(|t| t.2 == t.3) else { return false };
        let to = Range { end: CellRef::new(range.end.row + 1, range.end.col), ..range };
        let (last, s) = (range.end.row, &self.sheets()[sheet]);
        if !data_rows(&xml.root, range).contains(&last)
            || at.row != last
            || to.end.row >= s.size.map_or(crate::MAX_ROWS, |(rows, _)| rows)
            || super::hide::row_hidden(s, to.end.row)
            || !strips(range, to).all(|r| self.room(sheet, r, &HashSet::new()))
        {
            return false;
        }
        let Some(styles) = crate::excel(&self.doc).map(|x| &x.styles) else { return false };
        let locked = self.locks(sheet);
        let mut locks = HashMap::new();
        for col in range.start.col..=range.end.col {
            let (over, under) = (CellRef::new(last, col), CellRef::new(to.end.row, col));
            // Someone gave it a format, and left it locked.
            let kept = s.cell(under).and_then(|c| c.style).is_some_and(|own| !styles.same_format(own, 0));
            if kept && locked(under) && !locked(over) {
                return false;
            }
            locks.insert(col, (locked(over), styles.hides(super::lines::style_at(s, over))));
        }
        drop(locked);
        let (any, open) = (allows.contains(&"selectLockedCells"), allows.contains(&"selectUnlockedCells"));
        let picks = |col: &u32| (any || open && !locks[col].0) && !super::hide::column_hidden(s, *col);
        if (at.col + 1..=range.end.col).any(|col| picks(&col)) {
            return false;
        }
        let first = (range.start.col..=range.end.col).find(picks).unwrap_or(at.col);
        let Some((xml, mut put)) = self.planned(sheet, (*xml).clone(), Wanted { to, fills: Vec::new(), names: None }) else {
            return false;
        };
        let by_id = (range.start.col..).zip(columns(&xml.root)).map(|(col, c)| Some((c.attr("id")?.to_string(), *locks.get(&col)?)));
        let Some(by_id) = by_id.collect::<Option<Vec<_>>>() else { return false };
        put.locks = locks;
        let growth = Growth { part: part.clone(), rows: 1, cols: Vec::new(), fills: Vec::new(), locks: by_id, undone: false };
        let before = self.sel;
        let steps = vec![
            CStep::Grow(growth),
            self.put_table(&part, &xml.to_bytes()),
            self.put_cells(sheet, put),
            self.lengthen_rules(sheet, (last, to)),
        ];
        // On to its first cell that can be picked.
        self.select(sheet, (to.end.row, first), (to.end.row, first));
        self.changed(None);
        // Apart from what was typed, and from what's typed next.
        collab::stage(self);
        self.record(steps, before);
        collab::stage(self);
        true
    }

    /// Whether someone has filled in the row that undoing one from [`Self::add_table_row`] would take. What they typed would be
    /// left under the table in locked cells, where nobody can take it out and no other row can go. It's the table's last row,
    /// or with `gone`, as the table is without it already, the one under that.
    pub(super) fn row_in_use(&self, growth: &Growth, gone: bool) -> bool {
        if !growth.undone || growth.locks.is_empty() {
            return false;
        }
        let xml = self.doc.package.as_ref().and_then(|pkg| pkg.xml_shared(&growth.part).ok());
        let Some((range, sheet)) = xml.and_then(|xml| tables::range(&xml.root)).zip(self.table_sheet(&growth.part)) else { return false };
        let cell = |row, col| self.sheets()[sheet].cell(CellRef::new(row, col)).filter(|c| !is_blank(c));
        let last = range.end.row + u32::from(gone);
        // A formula that the row over it has too came with the row.
        let came = |col| last > 0 && cell(last - 1, col).is_some_and(crate::cell_has_formula);
        (range.start.col..=range.end.col).any(|col| cell(last, col).is_some_and(|c| !crate::cell_has_formula(c) || !came(col)))
    }

    /// Has formulas in `new`, cells just filled in by `step`, say which table they mean, when one takes them in next: outside
    /// it, `[@Amount]` doesn't, and wouldn't follow the column's name.
    pub(super) fn say_table(&mut self, sheet: usize, new: &[CellRef], step: &mut CStep) {
        let CStep::Cells { cells, .. } = step else { return };
        let bare = |c: &SheetCell| c.formula.as_deref().is_some_and(|f| leaves_out_table(f));
        if !cells.iter().any(|c| c.2.as_ref().is_some_and(bare)) {
            return;
        }
        let Some((_, xml, range, _)) = self.table_for(sheet, new).filter(|t| t.2 != t.3) else { return };
        let Some(called) = xml.root.attr("displayName") else { return };
        let new: HashSet<CellRef> = new.iter().copied().collect();
        for (at, _, cell) in cells.iter_mut().filter(|c| !range.contains(c.0) && new.contains(&c.0)) {
            let Some(cell) = cell.as_mut().filter(|c| bare(c)) else { continue };
            let f = with_tables(cell.formula.as_deref().map_or("", |f| f), Some(called));
            rewrite_formula(cell, f);
            *self.sheets_mut()[sheet].cell_mut(*at) = cell.clone();
        }
    }

    /// A table as `wanted`, and what goes in its cells. `None` when it can't be, or is so already. It goes only by what every
    /// copy of a shared workbook has.
    pub(super) fn planned(&self, sheet: usize, mut xml: XmlDoc, wanted: Wanted) -> Option<(XmlDoc, Put)> {
        let table = &mut xml.root;
        let (from, to) = (tables::range(table)?, wanted.to);
        let (longer, wider) = (to.end.row > from.end.row, to.end.col > from.end.col);
        // A query's columns are listed with the query too.
        let queried = table.attr("tableType").is_some_and(|t| t != "worksheet");
        if from.start != to.start
            || !to.contains(from.end)
            || (longer || wider) && count(table, "totalsRowCount", 0) > 0
            || wider && queried
            || strips(from, to).any(|r| !self.free_of_others(sheet, r))
            || !self.filtered_out(sheet, from.start.row..=from.end.row).is_empty()
        {
            return None;
        }
        let called = table.attr("displayName").unwrap_or_default().to_string();
        let mut put = Put::default();
        if longer {
            let rows = data_rows(table, from);
            for (col, column) in (from.start.col..=from.end.col).zip(columns_mut(table)) {
                if let Some(f) = self.column_formula(sheet, column, &called, col, &rows) {
                    self.note_formula(sheet, column, &called, CellRef::new(*rows.start(), col), &f);
                    put.formulas.insert(col, f);
                }
                if !rows.is_empty() {
                    put.like.insert(col, *rows.end());
                }
                put.cells.extend((from.end.row + 1..=to.end.row).map(|row| CellRef::new(row, col)));
            }
        }
        set_range(table, to);
        table.remove_attr("", "insertRow");
        if wider {
            let header = header_row(table, to);
            if !self.add_columns(sheet, table, (from, to), header, wanted.names.as_ref(), &mut put.names) {
                return None;
            }
        }
        let rows = data_rows(table, to);
        for col in wanted.fills {
            let all = rows.clone().map(|row| CellRef::new(row, col));
            let mut formulas = all.clone().filter_map(|at| Some((crate::formula(&self.doc, sheet, at)?, at)));
            // Someone else's can be there too.
            let (Some((f, at)), None) = (formulas.next(), formulas.next()) else { continue };
            let f = (self.typed_formula(sheet, at, with_tables(&f, Some(&called))), at);
            if let Some(column) = columns_mut(table).nth((col - to.start.col) as usize) {
                self.note_formula(sheet, column, &called, CellRef::new(*rows.start(), col), &f);
            }
            put.formulas.insert(col, f);
            put.like.insert(col, at.row);
            put.cells.extend(all);
        }
        if !longer && !wider && put.formulas.is_empty() {
            return None;
        }
        put.cells.extend(put.names.keys());
        put.cells.sort_unstable();
        put.cells.dedup();
        Some((xml, put))
    }

    /// Puts a table's new markup in. The step for that.
    pub(super) fn put_table(&mut self, part: &str, after: &[u8]) -> CStep {
        // What formulas say of the table is worked out anew.
        self.calc = None;
        let mut before = Vec::new();
        if let Some(pkg) = self.doc.package.as_mut() {
            before = pkg.part(part).map(<[u8]>::to_vec).unwrap_or_default();
            put_part(pkg, part, after);
        }
        CStep::Part { name: part.to_string(), before, after: after.to_vec() }
    }

    /// The step for what goes in a table's cells, just done.
    pub(super) fn put_cells(&mut self, sheet: usize, put: Put) -> CStep {
        let mut looks = HashMap::new();
        let change = self.cell_changes(sheet, &put.cells, |v, at| {
            if let Some(name) = put.names.get(&at) {
                return v.put_text(sheet, at, Value::Text(name.as_str().into()));
            }
            let blank = v.sheets()[sheet].cell(at).is_none_or(is_blank);
            if let Some((text, from)) = put.formulas.get(&at.col).filter(|_| blank) {
                let f = shift(text, i64::from(at.row) - i64::from(from.row), 0).unwrap_or_else(|_| text.clone());
                v.put_text(sheet, at, Value::Empty);
                v.put_formula(sheet, at, &f);
            }
            if let Some(row) = put.like.get(&at.col) {
                // What someone put there stays locked as it is.
                let lock = put.locks.get(&at.col).map(|lock| if blank { *lock } else { v.lock_of(sheet, at) });
                v.look_like(sheet, CellRef::new(*row, at.col), at, lock, &mut looks);
            }
        });
        change.unwrap_or(CStep::Cells { sheet, cells: Vec::new() })
    }

    /// Has the rules on the last row a table had go on to its new ones. The step for that, just done.
    pub(super) fn lengthen_rules(&mut self, sheet: usize, (last, to): Rows) -> CStep {
        const RULES: [Place; 4] = [Place::Format, Place::Validation, Place::ExtFormat, Place::ExtValidation];
        let origin = self.sheets()[sheet].origin.clone();
        let mut put = Vec::new();
        for place in RULES {
            for e in origin.get().map_or(Vec::new(), |root| place.all(root)) {
                let area = place.area(e);
                let on = area.iter().filter(|r| r.end.row == last && r.start.col <= to.end.col && r.end.col >= to.start.col);
                let on = on.map(|r| Range {
                    start: CellRef::new(last + 1, r.start.col.max(to.start.col)),
                    end: CellRef::new(to.end.row, r.end.col.min(to.end.col)),
                });
                let on: Vec<Range> = on.collect();
                if !on.is_empty() {
                    put.push((place, on, e));
                }
            }
        }
        self.carry_step(sheet, &[], &RULES, &put).0.unwrap_or_else(|| following(Vec::new(), Vec::new()))
    }

    /// Whether the formula in a cell fills others too. Excel has no room for those in a table.
    fn spills(&self, sheet: usize, at: CellRef) -> bool {
        let s = &self.sheets()[sheet];
        let is = |row, col| s.cell(CellRef::new(row, col)).is_some_and(|c| c.spilled.yes());
        s.cell(at).is_some_and(crate::spill::is_array) && (is(at.row + 1, at.col) || is(at.row, at.col + 1))
    }

    /// The formula a table's new rows get in a column: the one its last rows have, or else the one its part says.
    fn column_formula(&self, sheet: usize, column: &Element, table: &str, col: u32, rows: &std::ops::RangeInclusive<u32>) -> Option<Typed> {
        let read = |row: u32| Some(with_tables(&crate::formula(&self.doc, sheet, CellRef::new(row, col))?, Some(table)));
        let last = CellRef::new(*rows.end(), col);
        if let Some(f) = read(last.row).filter(|_| !rows.is_empty()) {
            if rows.start() == rows.end() || read(last.row - 1).and_then(|above| shift(&above, 1, 0).ok()).as_ref() == Some(&f) {
                return Some((self.typed_formula(sheet, last, f), last));
            }
        }
        let of_part = column.child(ns::X, "calculatedColumnFormula")?;
        let array = of_part.attr("array").is_some_and(|a| a != "0");
        let below = CellRef::new(last.row + 1, col);
        let text = if array { of_part.text() } else { self.typed_formula(sheet, below, of_part.text()) };
        Some((text, CellRef::new(*rows.start(), col)))
    }

    /// Has a table's part say the formula of a column, as it is in the first row under the headers.
    fn note_formula(&self, sheet: usize, column: &mut Element, table: &str, first: CellRef, (text, from): &Typed) {
        let Ok(text) = shift(text, i64::from(first.row) - i64::from(from.row), 0) else { return };
        let (text, origin) = self.settled(sheet, first, text);
        let text = with_tables(&file_text(&text), Some(table));
        if leaves_out_table(&text) {
            return;
        }
        let mut el = Element::new(ns::X, "calculatedColumnFormula").with_text(text);
        if origin.get().is_some() {
            el.set_attr("", "array", "1");
        }
        column.remove_children(ns::X, "calculatedColumnFormula");
        column.place(el, TABLE_COLUMN);
    }

    /// Gives a table that got wider its new columns, called what their headers say, or as in `names` where that depends on
    /// the copy. `put` gets the headers that have to say something else than they do. `false` when someone else just typed a
    /// formula in one: only their own copy knows what the column is called, and has the table take it in next.
    fn add_columns(
        &self,
        sheet: usize,
        table: &mut Element,
        (from, to): (Range, Range),
        header: Option<u32>,
        names: Option<&BTreeMap<u32, Option<HeaderFormula>>>,
        put: &mut HashMap<CellRef, String>,
    ) -> bool {
        let mut all: BTreeMap<u32, String> = (0..).zip(columns(table).map(named)).collect();
        let mut id = columns(table).filter_map(|c| c.attr("id")?.parse::<u32>().ok()).max().unwrap_or(0);
        let Some(list) = table.child_mut(ns::X, "tableColumns") else { return false };
        for col in from.end.col + 1..=to.end.col {
            let at = header.map(|row| CellRef::new(row, col));
            let cell = at.and_then(|at| self.sheets()[sheet].cell(at));
            let varies = cell.is_some_and(|c| c.spilled.yes() || crate::cell_has_formula(c));
            let says = match (names.filter(|_| varies), at) {
                (Some(names), _) => match names.get(&col) {
                    Some(Some((f, name))) if at.and_then(|at| crate::formula(&self.doc, sheet, at)).as_ref() == Some(f) => name.clone(),
                    _ => return false,
                },
                (None, Some(at)) => self.header_text(sheet, at),
                (None, None) => String::new(),
            };
            let name = free(&says, &all);
            if let Some(at) = at.filter(|at| varies || !self.says_header(sheet, *at, &name)) {
                put.insert(at, name.clone());
            }
            id += 1;
            list.push(Element::new(ns::X, "tableColumn").with_attr("", "id", id.to_string()).with_attr("", "name", in_part(&name)));
            all.insert(col - to.start.col, name);
        }
        list.set_attr("", "count", all.len().to_string());
        true
    }

    /// How a cell's format has it locked.
    fn lock_of(&self, sheet: usize, at: CellRef) -> Lock {
        let style = super::lines::style_at(&self.sheets()[sheet], at);
        crate::excel(&self.doc).map_or((true, false), |x| (x.styles.locks(style), x.styles.hides(style)))
    }

    /// Gives a cell the format of another, unless it has one of its own. A number that came with a format keeps that where
    /// the other has none. It's locked as `lock` says, if that's given, whichever format it has. `known` has what formats
    /// came to.
    fn look_like(&mut self, sheet: usize, from: CellRef, at: CellRef, lock: Option<Lock>, known: &mut HashMap<Looks, Option<u32>>) {
        let s = &self.sheets()[sheet];
        let (like, own) = (super::lines::style_at(s, from), super::lines::style_at(s, at));
        let styles = &mut crate::excel_mut(&mut self.doc).styles;
        if like == own && lock.is_none_or(|lock| lock == (styles.locks(own), styles.hides(own))) {
            return;
        }
        let look = known.entry((like, own, lock)).or_insert_with(|| {
            let (mut look, now, usual) = (styles.format(like), styles.format(own), styles.format(0));
            let mut plain = crate::CellFormat { number_format: "General".into(), ..now.clone() };
            if lock.is_some() {
                (plain.locked, plain.hidden) = (usual.locked, usual.hidden);
            }
            if plain != usual {
                lock?;
                look = now;
            } else if look.number_format == "General" {
                look.number_format = now.number_format;
            }
            if let Some(lock) = lock {
                (look.locked, look.hidden) = lock;
            }
            Some(styles.add(&look))
        });
        if let Some(look) = *look {
            self.sheets_mut()[sheet].cell_mut(at).style = (look != 0).then_some(look);
        }
    }

    /// Has the headers of the last `n` columns of the table in `part` say what those are called, as part of `cells`, a change
    /// just made on its sheet.
    pub(super) fn say_names(&mut self, sheet: usize, part: &str, n: u32, cells: &mut Vec<CellChange>) {
        let Some(xml) = self.doc.package.as_ref().and_then(|pkg| pkg.xml_shared(part).ok()) else { return };
        let Some((range, row)) = tables::range(&xml.root).and_then(|r| Some((r, header_row(&xml.root, r)?))) else { return };
        let names = (range.start.col..=range.end.col).zip(columns(&xml.root).map(named));
        for (col, name) in names.skip(range.cols().saturating_sub(n) as usize) {
            let at = CellRef::new(row, col);
            if self.says_header(sheet, at, &name) {
                continue;
            }
            let before = self.sheets()[sheet].cell(at).cloned();
            self.put_text(sheet, at, Value::Text(name.into()));
            let after = self.sheets()[sheet].cell(at).cloned();
            match cells.iter_mut().find(|c| c.0 == at) {
                Some(change) => change.2 = after,
                None => cells.push((at, before, after)),
            }
        }
        cells.sort_unstable_by_key(|c| c.0);
    }
}

/// Has a table without a total row, and its filter, reach over `to`.
pub(super) fn set_range(table: &mut Element, to: Range) {
    table.set_attr("", "ref", to.to_string());
    if let Some(filter) = table.child_mut(ns::X, "autoFilter") {
        filter.set_attr("", "ref", to.to_string());
    }
}

/// A column's name as Excel writes it in the table's part.
fn in_part(name: &str) -> String {
    escape(name).replace('\n', "_x000a_")
}

/// The last row a table in `xml` has, and `to`, when that's longer.
pub(super) fn new_rows(xml: &XmlDoc, to: Range) -> Option<Rows> {
    let range = tables::range(&xml.root).filter(|r| r.end.row < to.end.row)?;
    Some((*data_rows(&xml.root, range).end(), to))
}

/// `live`, a table's part, without the rows, columns and formulas that it has in `made` and not in `was`, the same part after
/// and before it grew. `None` where others have changed it so that these can't go.
pub(super) fn without(live: &[u8], made: &[u8], was: &[u8]) -> Option<Vec<u8>> {
    let root = |part| office_core::xml::parse(part).ok().map(|x| x.root);
    let (mut table, made, was) = (root(live)?, root(made)?, root(was)?);
    let (mut range, sent, from) = (tables::range(&table)?, tables::range(&made)?, tables::range(&was)?);
    let id = |c: &Element| c.attr("id").map(str::to_string);
    let before: HashMap<_, bool> = columns(&was).map(|c| (id(c), c.child(ns::X, "calculatedColumnFormula").is_some())).collect();
    let added: Vec<_> = columns(&made).map(id).filter(|id| !before.contains_key(id)).collect();
    let left = (range.cols() as usize).checked_sub(added.len()).filter(|left| *left > 0)?;
    let filtered = table.child(ns::X, "autoFilter").is_some_and(super::filter::filters);
    if count(&table, "totalsRowCount", 0) > 0
        || !columns(&table).skip(left).map(id).eq(added.iter().cloned())
        || !added.is_empty() && filtered
    {
        return None;
    }
    let rows = sent.rows().checked_sub(from.rows())?;
    // Those may not be the last ones now.
    if rows > 0 && range.rows() != sent.rows() {
        return None;
    }
    (range.end.row, range.end.col) = (range.end.row - rows, range.start.col + left as u32 - 1);
    if let Some(list) = table.child_mut(ns::X, "tableColumns").filter(|_| !added.is_empty()) {
        // There can be space between them.
        list.children.retain(|n| !matches!(n, Node::Element(c) if c.is(ns::X, "tableColumn") && added.contains(&id(c))));
        list.set_attr("", "count", left.to_string());
    }
    for c in columns_mut(&mut table).filter(|c| before.get(&id(c)) == Some(&false)) {
        c.remove_children(ns::X, "calculatedColumnFormula");
    }
    set_range(&mut table, range);
    Some(XmlDoc::new(table).to_bytes())
}

/// The cells a table gets under it and beside it.
pub(super) fn strips(from: Range, to: Range) -> impl Iterator<Item = Range> {
    let under = Range { start: CellRef::new(from.end.row + 1, from.start.col), end: to.end };
    let beside = Range { start: CellRef::new(from.start.row, from.end.col + 1), end: CellRef::new(from.end.row, to.end.col) };
    [under, beside].into_iter().filter(|r| r.start.row <= r.end.row && r.start.col <= r.end.col)
}

#[cfg(test)]
pub(super) mod tests {
    use office_core::model::Kind;
    use office_core::opc::Package;

    use super::*;
    use crate::view::table_edit::{Ask, TablePatch};
    use crate::view::FormatPatch;

    fn at(a: &str) -> CellRef {
        CellRef::parse(a).unwrap()
    }

    /// Bags with their price in B2:D4, and what they come to.
    fn sales() -> SheetsView {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.paste(0, Range::parse("B2").unwrap(), "Bags\tPrice\tTotal\n2\t3\n4\t5", None);
        v.create_table(0, Range::parse("B2:D4").unwrap()).unwrap();
        v
    }

    fn table(v: &SheetsView) -> String {
        v.tables(0)[0].range.clone()
    }

    fn input(v: &SheetsView, cells: &[&str]) -> Vec<String> {
        cells.iter().map(|c| v.cell_info(0, at(c)).input).collect()
    }

    fn shows(v: &SheetsView, cells: &[&str]) -> Vec<String> {
        cells.iter().map(|c| crate::display(v.doc(), 0, at(c))).collect()
    }

    fn in_file(file: &[u8], name: &str) -> String {
        String::from_utf8(Package::read(file).unwrap().part(name).unwrap().to_vec()).unwrap()
    }

    fn part(v: &mut SheetsView, name: &str) -> String {
        in_file(&v.save().unwrap(), name)
    }

    #[test]
    fn a_row_under_a_table_gets_its_formulas_and_formats() {
        let mut v = sales();
        v.set_input(0, at("D3"), "=[@Bags]*[@Price]");
        assert_eq!(shows(&v, &["D3", "D4"]), ["6", "20"], "the formula fills its empty column");
        let money = FormatPatch { number_format: Some("0.00".into()), fill: Some("FFFF00".into()), ..Default::default() };
        v.format(0, Range::parse("C3:D4").unwrap(), &money);
        v.set_input(0, at("F1"), "=SUM(Table1[Total])");
        v.set_input(0, at("B5"), "6");
        assert_eq!(table(&v), "B2:D5");
        v.set_input(0, at("C5"), "7");
        assert_eq!(shows(&v, &["C5", "D5", "F1"]), ["7.00", "42.00", "68"]);
        assert_eq!(input(&v, &["D5"]), ["=[@Bags]*[@Price]"]);
        assert_eq!(crate::format_of(&v.doc, 0, at("C5")), crate::format_of(&v.doc, 0, at("C4")));
        let xml = part(&mut v, "xl/tables/table1.xml");
        for has in [
            r#"ref="B2:D5""#,
            r#"<autoFilter ref="B2:D5"/>"#,
            "<calculatedColumnFormula>Table1[[#This Row],[Bags]]*Table1[[#This Row],[Price]]</calculatedColumnFormula>",
        ] {
            assert!(xml.contains(has), "{has} in {xml}");
        }
    }

    #[test]
    fn a_new_row_gets_the_rules_of_those_over_it() {
        let mut v = sales();
        let rule = |range: &str| crate::rules::RuleSpec {
            range: range.into(),
            kind: "cellIs".into(),
            operator: "greaterThan".into(),
            value1: "=$C3".into(),
            fill: Some("FFC7CE".into()),
            ..Default::default()
        };
        for range in ["B3:B4", "D4", "C1:C9"] {
            v.set_conditional(0, None, &rule(range)).unwrap();
        }
        let list = r#"{ "kind": "list", "value1": "2,4,6" }"#;
        v.set_validation(0, Range::parse("B3:B4").unwrap(), &serde_json::from_str(list).unwrap()).unwrap();
        let ranges = |v: &SheetsView| v.conditional_rules(0).iter().map(|r| r.spec.range.clone()).collect::<Vec<_>>();
        let was = ranges(&v);
        v.paste(0, Range::parse("B5").unwrap(), "6\n8", None);
        assert_eq!(
            (was, ranges(&v)),
            (["C1:C9", "D4", "B3:B4"].map(String::from).to_vec(), ["C1:C9", "D4:D6", "B3:B6"].map(String::from).to_vec())
        );
        assert!(crate::validation::at(&v.doc, 0, at("B6")).is_some());
        v.undo();
        assert_eq!((table(&v).as_str(), ranges(&v)[2].as_str()), ("B2:D4", "B3:B4"));
    }

    #[test]
    fn undo_takes_the_growing_back_first() {
        let mut v = sales();
        v.set_input(0, at("D3"), "=[@Bags]*2");
        v.undo();
        assert_eq!(input(&v, &["D3", "D4"]), ["=[@Bags]*2", ""]);
        v.redo();
        v.set_input(0, at("B5"), "6");
        v.undo();
        assert_eq!((table(&v), input(&v, &["B5", "D5"])), ("B2:D4".into(), vec!["6".to_string(), String::new()]));
        // What's typed over it now stays outside.
        v.set_input(0, at("B5"), "7");
        assert_eq!(table(&v), "B2:D4");
        v.undo();
        v.undo();
        assert_eq!(input(&v, &["B5"]), [""]);
        v.redo();
        v.redo();
        assert_eq!((table(&v), input(&v, &["B5"])), ("B2:D4".into(), vec!["7".to_string()]));
        v.set_input(0, at("E2"), "2026");
        assert_eq!(table(&v), "B2:E4");
        v.undo();
        assert_eq!((table(&v), v.sheets()[0].value(at("E2"))), ("B2:D4".into(), &Value::Number(2026.0)));
    }

    #[test]
    fn a_part_with_space_between_its_columns_keeps_them() {
        let mut pkg = Package::read(&sales().save().unwrap()).unwrap();
        let xml =
            String::from_utf8(pkg.part("xl/tables/table1.xml").unwrap().to_vec()).unwrap().replace("<tableColumn ", "\n  <tableColumn ");
        pkg.replace("xl/tables/table1.xml", xml.clone().into_bytes()).unwrap();
        let live = xml.as_bytes();
        let mut v = SheetsView::open(&pkg.to_bytes().unwrap(), "Book.xlsx").unwrap();
        v.set_input(0, at("E3"), "=[@Bags]");
        let made = v.doc.package.as_ref().unwrap().part("xl/tables/table1.xml").unwrap().to_vec();
        v.set_input(0, at("B5"), "1");
        let longer = v.doc.package.as_ref().unwrap().part("xl/tables/table1.xml").unwrap().to_vec();
        let back = String::from_utf8(without(&longer, &made, live).unwrap()).unwrap();
        assert!(back.contains(r#"ref="B2:D5""#) && back.contains(r#"count="3""#) && back.matches("<tableColumn ").count() == 3, "{back}");
    }

    #[test]
    fn a_column_beside_a_table_is_called_what_its_header_says() {
        for (cell, typed, name, says) in [
            ("E2", "Tax", "Tax", "Tax"),
            // A number is text there, and a name that's taken gets another.
            ("E2", "2026", "2026", "2026"),
            ("E2", "price", "price2", "price2"),
            ("E4", "x", "Column1", "Column1"),
            ("E3", "=[@Bags]+1", "Column1", "Column1"),
        ] {
            let mut v = sales();
            v.set_input(0, at(cell), typed);
            assert_eq!((table(&v), shows(&v, &["E2"])), ("B2:E4".into(), vec![says.to_string()]), "{typed}");
            assert!(matches!(v.sheets()[0].value(at("E2")), Value::Text(_)));
            let xml = part(&mut v, "xl/tables/table1.xml");
            assert!(xml.contains(r#"<tableColumns count="4">"#) && xml.contains(&format!(r#"id="4" name="{name}""#)), "{xml}");
            if typed.starts_with('=') {
                assert_eq!(input(&v, &["E3", "E4"]), ["=[@Bags]+1", "=[@Bags]+1"]);
                assert_eq!(shows(&v, &["E3", "E4"]), ["3", "5"]);
            }
        }
    }

    #[test]
    fn a_paste_grows_a_table_by_all_its_rows_or_columns() {
        let mut v = sales();
        v.set_input(0, at("D3"), "=B3*C3");
        v.paste(0, Range::parse("B5").unwrap(), "1\t2\n3\t4\n5\t6", None);
        assert_eq!((table(&v), input(&v, &["D7"])), ("B2:D7".into(), vec!["=B7*C7".to_string()]));
        assert!(part(&mut v, "xl/tables/table1.xml").contains("<calculatedColumnFormula>B3*C3</calculatedColumnFormula>"));
        v.paste(0, Range::parse("E2").unwrap(), "One\tTwo\n1\t2", None);
        assert_eq!(table(&v), "B2:F7");
        // Copied cells, too, from inside the table to past its end.
        let (text, cells) = v.copy(0, Range::parse("B6:B7").unwrap(), None);
        v.paste(0, Range::parse("B7").unwrap(), &text, cells);
        assert_eq!((table(&v), input(&v, &["B8", "D8"])), ("B2:F8".into(), vec!["5".to_string(), "=B8*C8".to_string()]));
    }

    #[test]
    fn a_table_stays_as_it_is_where_growing_would_get_in_the_way() {
        let stays = |what: &str, set: &dyn Fn(&mut SheetsView), cell: &str, typed: &str| {
            let mut v = sales();
            set(&mut v);
            let (was, undo) = (table(&v), v.history.version());
            v.set_input(0, at(cell), typed);
            assert_eq!(table(&v), was, "{what}");
            v.undo();
            assert_eq!(v.history.version(), undo, "{what}: only the typing is there to undo");
        };
        let total = |v: &mut SheetsView| {
            let patch = TablePatch { total: Some(true), ..Default::default() };
            crate::view::table_edit::answer(v, Ask::Set { name: "Table1".into(), patch, trying: false }).unwrap();
        };
        stays("a total row", &total, "B6", "1");
        stays("a total row, beside it", &total, "E3", "1");
        stays("a filter", &|v| v.set_filter(0, at("B2"), &["2".to_string()], None).unwrap(), "B5", "1");
        stays("a filter, for a formula", &|v| v.set_filter(0, at("B2"), &["2".to_string()], None).unwrap(), "D4", "=B4");
        stays("something in the row", &|v| v.set_input(0, at("D5"), "note"), "B5", "1");
        stays("merged cells", &|v| v.toggle_merge(0, Range::parse("C5:C6").unwrap()), "B5", "1");
        stays("a gap", &|_| {}, "B6", "1");
        stays("a corner", &|_| {}, "E5", "1");
        stays("the row past the table's side", &|_| {}, "A5", "1");
        stays("a formula that fills more cells", &|_| {}, "B5", "=SEQUENCE(3)");
        stays("a formula beside others", &|v| v.set_input(0, at("D3"), "1"), "D4", "=B4");
        stays("a protected sheet", &|v| v.protect(0, &serde_json::from_str(r#"{"on":true}"#).unwrap()).unwrap(), "B5", "1");
        let mut v = sales();
        v.paste(0, Range::parse("A5").unwrap(), "1\t2", None);
        assert_eq!(table(&v), "B2:D4");
        v.set_input(0, at("D3"), "x");
        v.paste(0, Range::parse("D5:E5").unwrap(), "1\t2", None);
        assert_eq!(table(&v), "B2:D4");
    }

    /// [`sales`] with its total worked out, and only bags and prices to type on a protected sheet with what `allows` says.
    pub(in crate::view) fn form(allows: &[&str]) -> SheetsView {
        let mut v = sales();
        v.set_input(0, at("D3"), "=[@Bags]*[@Price]");
        v.format(0, Range::parse("B3:C4").unwrap(), &FormatPatch { locked: Some(false), ..Default::default() });
        v.format(0, Range::parse("C3:D4").unwrap(), &FormatPatch { number_format: Some("0.00".into()), ..Default::default() });
        v.format(0, Range::parse("D3:D4").unwrap(), &FormatPatch { hidden: Some(true), ..Default::default() });
        protect(&mut v, allows);
        v
    }

    pub(in crate::view) fn protect(v: &mut SheetsView, allows: &[&str]) {
        let allows = allows.iter().map(|a| a.to_string()).collect();
        v.protect(0, &crate::view::protect::ProtectionDraft { on: true, allows, ..Default::default() }).unwrap();
    }

    const ROWS: [&str; 3] = ["selectLockedCells", "selectUnlockedCells", "insertRows"];

    fn locked(v: &SheetsView, cells: &str) -> Vec<bool> {
        cells.split(' ').map(|c| v.locked_in(0, Range::parse(c).unwrap())).collect()
    }

    #[test]
    fn a_protected_table_gets_a_row_that_is_locked_as_the_one_over_it() {
        let mut v = form(&ROWS);
        let list = r#"{ "kind": "list", "value1": "2,4,6" }"#;
        v.set_validation(0, Range::parse("B3:B4").unwrap(), &serde_json::from_str(list).unwrap()).unwrap();
        v.select(0, (3, 3), (3, 3));
        assert!(v.add_table_row(0, at("D4")));
        assert_eq!((table(&v).as_str(), v.selection().focus), ("B2:D5", (4, 1)));
        assert_eq!(locked(&v, "B5 C5 D5 A5 E5 B6 D4"), [false, false, true, true, true, true, true]);
        let info = v.cell_info(0, at("D5"));
        assert!(info.formula_hidden && info.display == "0.00", "{info:?}");
        assert!(crate::validation::at(&v.doc, 0, at("B5")).is_some());
        v.set_input(0, at("B5"), "6");
        v.set_input(0, at("C5"), "7");
        assert_eq!(shows(&v, &["C5", "D5"]), ["7.00", "42.00"]);

        // It's the same in the file, which takes another one.
        let mut v = SheetsView::open(&v.save().unwrap(), "Book.xlsx").unwrap();
        assert_eq!((table(&v).as_str(), locked(&v, "B5 C5 D5")), ("B2:D5", vec![false, false, true]));
        assert!(v.add_table_row(0, at("D5")));
        v.set_input(0, at("B6"), "1");
        v.set_input(0, at("C6"), "3");
        assert_eq!((table(&v).as_str(), shows(&v, &["D5", "D6"])), ("B2:D6", vec!["42.00".to_string(), "3.00".into()]));
        v.protect(0, &Default::default()).unwrap();
        assert_eq!(input(&v, &["D6"]), ["=[@Bags]*[@Price]"]);
    }

    #[test]
    fn undo_takes_a_protected_tables_row_back_whole() {
        let mut v = form(&ROWS);
        let was = v.save().unwrap();
        let was = [in_file(&was, "xl/tables/table1.xml"), in_file(&was, "xl/worksheets/sheet1.xml")];
        v.select(0, (3, 3), (3, 3));
        v.set_input(0, at("C4"), "9");
        assert!(v.add_table_row(0, at("D4")));
        v.undo();
        assert_eq!((table(&v).as_str(), v.selection().focus), ("B2:D4", (3, 3)));
        assert_eq!((locked(&v, "B5 C5 D5"), shows(&v, &["C4", "D5"])), (vec![true; 3], vec!["9.00".to_string(), String::new()]));
        v.undo();
        assert!(!v.can_undo());
        let now = v.save().unwrap();
        assert_eq!(was, [in_file(&now, "xl/tables/table1.xml"), in_file(&now, "xl/worksheets/sheet1.xml")]);
        v.redo();
        v.redo();
        assert_eq!((table(&v).as_str(), locked(&v, "B5 C5 D5")), ("B2:D5", vec![false, false, true]));
    }

    #[test]
    fn a_protected_table_stays_as_it_is_where_a_row_would_get_in_the_way() {
        type Set = fn(&mut SheetsView);
        let open = FormatPatch { locked: Some(false), ..Default::default() };
        let cases: [(&str, Set); 9] = [
            ("rows aren't allowed", |v| protect(v, &ROWS[..2])),
            ("it isn't protected", |v| v.protect(0, &Default::default()).unwrap()),
            ("something under it", |v| v.set_input(0, at("B5"), "note")),
            ("a formula under it", |v| v.set_input(0, at("D5"), "=\"\"")),
            ("merged cells under it", |v| v.toggle_merge(0, Range::parse("C5:C6").unwrap())),
            ("another table under it", |v| _ = v.create_table(0, Range::parse("D5:E6").unwrap()).unwrap()),
            ("a locked cell someone gave a format", |v| {
                v.format(0, Range::parse("C5").unwrap(), &FormatPatch { fill: Some("FFFF00".into()), ..Default::default() })
            }),
            ("a filter", |v| v.set_filter(0, at("B2"), &["2".to_string()], None).unwrap()),
            ("a hidden row", |v| v.hide_lines(0, true, 4..=4, true).unwrap()),
        ];
        for (what, set) in cases {
            let mut v = form(&ROWS);
            set(&mut v);
            let (was, before) = (table(&v), v.history.version());
            let saved = v.save().unwrap();
            assert!(!v.add_table_row(0, at("D4")), "{what}");
            assert_eq!((table(&v), v.history.version()), (was, before), "{what}");
            assert!(saved == v.save().unwrap(), "{what}");
        }
        let mut v = form(&ROWS);
        for cell in ["C4", "D3", "D2", "D5", "E4", "A1"] {
            assert!(!v.add_table_row(0, at(cell)), "{cell}");
        }
        let total = TablePatch { total: Some(true), ..Default::default() };
        crate::view::table_edit::answer(&mut v, Ask::Set { name: "Table1".into(), patch: total, trying: false }).unwrap();
        assert!(!v.add_table_row(0, at("D4")) && !v.add_table_row(0, at("D5")));
        // One that's open already, with a format of its own, keeps that. So does a locked one over which another is.
        let mut v = form(&ROWS);
        let yellow = FormatPatch { fill: Some("FFFF00".into()), ..Default::default() };
        v.format(0, Range::parse("B5:D5").unwrap(), &yellow);
        v.format(0, Range::parse("B5:D5").unwrap(), &open);
        assert!(v.add_table_row(0, at("D4")));
        assert_eq!(locked(&v, "B5 C5 D5"), [false, false, true]);
        assert!(v.cell_info(0, at("D5")).hidden && v.cell_info(0, at("D5")).fill.is_some());
    }

    #[test]
    fn the_last_cell_is_the_last_that_can_be_picked() {
        let mut v = form(&ROWS[1..]);
        assert!(!v.add_table_row(0, at("B4")));
        assert!(v.add_table_row(0, at("C4")));
        assert_eq!((table(&v).as_str(), v.selection().focus), ("B2:D5", (4, 1)));
        // A hidden column isn't one to go to either.
        let mut v = form(&ROWS);
        v.hide_lines(0, false, 3..=3, true).unwrap();
        v.hide_lines(0, false, 1..=1, true).unwrap();
        assert!(v.add_table_row(0, at("C4")));
        assert_eq!(v.selection().focus, (4, 2));
    }

    #[test]
    fn a_new_row_is_open_where_a_range_or_column_over_it_is() {
        let mut v = form(&ROWS);
        v.change_rules(0, |root| {
            let open = Element::new(ns::X, "protectedRange").with_attr("", "sqref", "D3:D4").with_attr("", "name", "Open");
            root.place(Element::new(ns::X, "protectedRanges").with_child(open), crate::rules::WORKSHEET);
            Ok(())
        })
        .unwrap();
        let column = Range { start: at("C1"), end: CellRef::new(crate::MAX_ROWS - 1, 2) };
        v.format(0, column, &FormatPatch { locked: Some(false), ..Default::default() });
        assert!(v.add_table_row(0, at("D4")));
        assert_eq!(locked(&v, "B5 C5 D5"), [false; 3]);
        v.set_input(0, at("C5"), "3");
        assert_eq!(shows(&v, &["C5"]), ["3.00"], "a column that's only open has the format too");
    }

    #[test]
    fn a_formula_means_the_table_its_in_and_not_one_beside_it() {
        let mut v = sales();
        v.paste(0, Range::parse("E2").unwrap(), "Bags\tMore\n7\t\n8\tx", None);
        v.undo();
        v.create_table(0, Range::parse("E2:F4").unwrap()).unwrap();
        // Over something, and in an empty cell right beside the first table.
        v.set_input(0, at("F4"), "=[@Bags]*2");
        v.clear(0, Range::parse("E3:E4").unwrap());
        v.set_input(0, at("E4"), "=ROWS([Bags])");
        v.clear(0, Range::parse("E3").unwrap());
        v.set_input(0, at("E3"), "8");
        assert_eq!(v.cell_info(0, at("F4")).input, "=[@Bags]*2");
        let sheet = part(&mut v, "xl/worksheets/sheet1.xml");
        assert!(sheet.contains("Table2[[#This Row],[Bags]]*2") && sheet.contains("ROWS(Table2[Bags])"), "{sheet}");
        assert_eq!(v.tables(0).iter().map(|t| t.range.as_str()).collect::<Vec<_>>(), ["B2:D4", "E2:F4"]);
    }

    #[test]
    fn files_from_elsewhere_say_what_new_rows_get() {
        // The last row has something else than the column's formula, and there's no header row.
        let mut v = sales();
        v.set_input(0, at("D3"), "=C3*2");
        v.set_input(0, at("D4"), "9");
        let bytes = v.save().unwrap();
        let mut v = SheetsView::open(&bytes, "Book.xlsx").unwrap();
        v.set_input(0, at("B5"), "1");
        assert_eq!(input(&v, &["D4", "D5"]), ["9", "=C5*2"]);
        let patch = TablePatch { header: Some(false), ..Default::default() };
        crate::view::table_edit::answer(&mut v, Ask::Set { name: "Table1".into(), patch, trying: false }).unwrap();
        v.set_input(0, at("E4"), "1");
        assert_eq!((table(&v), shows(&v, &["E2", "E3"])), ("B3:E5".into(), vec![String::new(), String::new()]));
    }

    /// One that has grown both ways, for Microsoft's validator.
    pub(in crate::view) fn grown() -> SheetsView {
        let mut v = sales();
        v.set_input(0, at("D3"), "=IFNA([@Bags]*[@Price],0)");
        v.paste(0, Range::parse("B5").unwrap(), "1\t2\n3\t4", None);
        v.set_input(0, at("E2"), "2026");
        v.set_input(0, at("F3"), "=SUM(IF(Table1[Bags]>1,1))+[@[2026]]");
        v.set_input(0, at("G2"), "Per\nbag & \"box\"");
        assert_eq!(table(&v), "B2:G6");
        v
    }
}
