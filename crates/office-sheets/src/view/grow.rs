//! Tables that grow as someone types, as in Excel: something right under a table's last row or right beside its last column
//! becomes part of it, and a formula typed in an empty column fills it. Each is a change of its own after the typing, so
//! undo takes it back first. While sharing it's never lost, as what was typed after it would be too: where someone else
//! changed the table or its cells first, it does what still can be done ([`growth`]).

use std::collections::{BTreeMap, HashMap, HashSet};

use office_core::formats::xlsx::escape;
use office_core::model::{CellRef, Kind, Range, Value};
use office_core::xml::{ns, Element, XmlDoc};
use office_engine::collab;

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

/// The cells a step puts something in that had nothing.
pub(super) fn filled(step: &CStep, on: usize) -> Vec<CellRef> {
    let CStep::Cells { sheet, cells } = step else { return Vec::new() };
    let blank = |c: &Option<_>| c.as_ref().is_none_or(is_blank);
    cells.iter().filter(|(_, old, new)| *sheet == on && blank(old) && !blank(new)).map(|c| c.0).collect()
}

fn is_blank(c: &office_core::model::SheetCell) -> bool {
    c.value.is_empty() && !crate::cell_has_formula(c)
}

/// What a table's range becomes with the cells of `with`, which are right under it or right beside it.
fn reach(table: Range, with: Range) -> Option<Range> {
    let CellRef { row, col, .. } = table.end;
    let under = with.start.row == row + 1 && with.start.col >= table.start.col && with.end.col <= col;
    let beside = with.start.col == col + 1 && with.start.row >= table.start.row && with.end.row <= row;
    let end = if under { CellRef::new(with.end.row, col) } else { CellRef::new(row, with.end.col) };
    (under || beside).then_some(Range { end, ..table })
}

/// The rows of a table between its headers and its totals.
fn data_rows(table: &Element, range: Range) -> std::ops::RangeInclusive<u32> {
    let end = range.end.row + 1 - count(table, "totalsRowCount", 0).min(range.rows());
    range.start.row + count(table, "headerRowCount", 1)..=end.saturating_sub(1)
}

impl SheetsView {
    /// Has the table that `new`, cells just filled in, are right under or beside take them in. `typed`, a formula in an empty
    /// column of a table fills that.
    pub(super) fn grow_tables(&mut self, sheet: usize, new: &[CellRef], typed: bool) {
        if new.is_empty() || self.kind == Kind::Csv || self.protection(sheet).is_some() {
            return;
        }
        let (Some(s), Some(pkg)) = (self.sheets().get(sheet), &self.doc.package) else { return };
        for (_, part) in tables::parts(pkg, s) {
            let Ok(xml) = pkg.xml_shared(&part) else { continue };
            let Some(range) = tables::range(&xml.root).filter(|_| xml.root.is(ns::X, "table")) else { continue };
            let mut grown = None;
            let mut outside = new.iter().filter(|at| !range.contains(**at));
            let steps = match outside.next() {
                None => match new {
                    [at] if typed && s.cell(*at).is_some_and(crate::cell_has_formula) => {
                        self.column_filled(sheet, &part, (*xml).clone(), range, *at)
                    }
                    _ => None,
                },
                Some(first) => {
                    let one = Range { start: *first, end: *first };
                    let all = outside.fold(one, |r, at| Range {
                        start: CellRef::new(r.start.row.min(at.row), r.start.col.min(at.col)),
                        end: CellRef::new(r.end.row.max(at.row), r.end.col.max(at.col)),
                    });
                    let Some(to) = reach(range, all) else { continue };
                    grown = Some((data_rows(&xml.root, range), to));
                    self.table_grown(sheet, &part, (*xml).clone(), (range, to), new, typed)
                }
            };
            if let Some(steps) = steps {
                self.changed(None);
                // Apart from what was typed, and from what's typed next.
                collab::stage(self);
                self.begin_group();
                self.record(steps, self.sel);
                if let Some((rows, to)) = grown.filter(|(rows, to)| !rows.is_empty() && *rows.end() < to.end.row) {
                    self.lengthen_rules(sheet, rows, to);
                }
                self.end_group();
                collab::stage(self);
            }
            return;
        }
    }

    /// The steps, just done, that take a table from one range to another, which is longer or wider. `None` when something is
    /// in the way.
    fn table_grown(
        &mut self,
        sheet: usize,
        part: &str,
        mut xml: XmlDoc,
        (from, to): (Range, Range),
        new: &[CellRef],
        typed: bool,
    ) -> Option<Vec<CStep>> {
        let wider = to.end.col > from.end.col;
        let start = if wider { CellRef::new(from.start.row, from.end.col + 1) } else { CellRef::new(from.end.row + 1, from.start.col) };
        let more = Range { start, ..to };
        let only = if let ([at], true) = (new, typed) { Some(*at) } else { None };
        let new: HashSet<CellRef> = new.iter().copied().collect();
        // A query's columns are listed with the query too.
        let queried = xml.root.attr("tableType").is_some_and(|t| t != "worksheet");
        if count(&xml.root, "totalsRowCount", 0) > 0
            || wider && queried
            || new.iter().any(|at| self.spills(sheet, *at))
            || !self.room(sheet, more, &new)
            || !self.filtered_out(sheet, from.start.row..=from.end.row).is_empty()
        {
            return None;
        }
        set_range(&mut xml.root, to);
        xml.root.remove_attr("", "insertRow");
        let called = xml.root.attr("displayName").unwrap_or_default().to_string();
        let mut put = Put::default();
        if wider {
            let header = header_row(&xml.root, to);
            self.add_columns(sheet, &mut xml.root, (from, to), header, &mut put.names);
            if let Some(at) = only {
                self.plan_column(sheet, &mut xml.root, to, at, &mut put);
            }
            put.cells.extend(&new);
        } else {
            let rows = data_rows(&xml.root, from);
            for (col, column) in (from.start.col..).zip(columns_mut(&mut xml.root)) {
                if let Some(f) = self.column_formula(sheet, column, &called, col, &rows) {
                    self.note_formula(sheet, column, &called, CellRef::new(*rows.start(), col), &f);
                    put.formulas.insert(col, f);
                }
            }
            put.like = (!rows.is_empty()).then_some(*rows.end());
            put.cells =
                (more.start.row..=more.end.row).flat_map(|r| (more.start.col..=more.end.col).map(move |c| CellRef::new(r, c))).collect();
        }
        put.called = called;
        self.put_table(sheet, part, xml, put)
    }

    /// Has the rules that are on the last of a table's `rows`, and on the one over it, go on to the end of `to`.
    fn lengthen_rules(&mut self, sheet: usize, rows: std::ops::RangeInclusive<u32>, to: Range) {
        const RULES: [Place; 4] = [Place::Format, Place::Validation, Place::ExtFormat, Place::ExtValidation];
        let origin = self.sheets()[sheet].origin.clone();
        let Some(root) = origin.get() else { return };
        let last = *rows.end();
        let over = last.saturating_sub(1).max(*rows.start());
        let mut put = Vec::new();
        for place in RULES {
            for e in place.all(root) {
                let area = place.area(e);
                let on = area.iter().filter(|r| r.start.row <= over && r.end.row == last);
                let on = on.filter(|r| r.start.col <= to.end.col && r.end.col >= to.start.col).map(|r| Range {
                    start: CellRef::new(last + 1, r.start.col.max(to.start.col)),
                    end: CellRef::new(to.end.row, r.end.col.min(to.end.col)),
                });
                let on: Vec<Range> = on.collect();
                if !on.is_empty() {
                    put.push((place, on, e));
                }
            }
        }
        if !put.is_empty() {
            self.carry(sheet, &[], &RULES, &put);
        }
    }

    /// The steps, just done, that fill the column of a table with the formula at `at`, if it has nothing else in it.
    fn column_filled(&mut self, sheet: usize, part: &str, mut xml: XmlDoc, range: Range, at: CellRef) -> Option<Vec<CStep>> {
        let rows = data_rows(&xml.root, range);
        if !rows.contains(&at.row) || rows.start() == rows.end() || !self.filtered_out(sheet, rows).is_empty() {
            return None;
        }
        let mut put = Put::default();
        self.plan_column(sheet, &mut xml.root, range, at, &mut put);
        if put.cells.is_empty() {
            return None;
        }
        self.put_table(sheet, part, xml, put)
    }

    /// Notes what fills the column of a table with the formula at `at`: nothing, if that isn't one or the column isn't empty.
    fn plan_column(&self, sheet: usize, table: &mut Element, range: Range, at: CellRef, put: &mut Put) {
        let rows = data_rows(table, range);
        let Some(text) = crate::formula(&self.doc, sheet, at).filter(|_| rows.contains(&at.row) && !self.spills(sheet, at)) else { return };
        let others: Vec<CellRef> = rows.clone().filter(|r| *r != at.row).map(|r| CellRef::new(r, at.col)).collect();
        let s = &self.sheets()[sheet];
        if others.iter().any(|at| s.cell(*at).is_some_and(|c| !is_blank(c))) {
            return;
        }
        let called = table.attr("displayName").unwrap_or_default().to_string();
        let f = (self.typed_formula(sheet, at, with_tables(&text, Some(&called))), at);
        if let Some(column) = columns_mut(table).nth((at.col - range.start.col) as usize) {
            self.note_formula(sheet, column, &called, CellRef::new(*rows.start(), at.col), &f);
        }
        put.formulas.insert(at.col, f);
        put.like = Some(at.row);
        put.cells = others;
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

    /// Gives a table that got wider its new columns, called what their headers say. `names` gets the headers that have to
    /// say something else than they do.
    fn add_columns(
        &self,
        sheet: usize,
        table: &mut Element,
        (from, to): (Range, Range),
        header: Option<u32>,
        names: &mut HashMap<CellRef, String>,
    ) {
        let mut all: BTreeMap<u32, String> = (0..).zip(columns(table).map(named)).collect();
        let mut id = columns(table).filter_map(|c| c.attr("id")?.parse::<u32>().ok()).max().unwrap_or(0);
        let Some(list) = table.child_mut(ns::X, "tableColumns") else { return };
        for col in from.end.col + 1..=to.end.col {
            let at = header.map(|row| CellRef::new(row, col));
            let name = free(&at.map_or_else(String::new, |at| self.header_text(sheet, at)), &all);
            if let Some(at) = at.filter(|at| !self.says_header(sheet, *at, &name)) {
                names.insert(at, name.clone());
            }
            id += 1;
            let said = escape(&name).replace('\n', "_x000a_");
            list.push(Element::new(ns::X, "tableColumn").with_attr("", "id", id.to_string()).with_attr("", "name", said));
            all.insert(col - to.start.col, name);
        }
        list.set_attr("", "count", all.len().to_string());
    }

    /// Puts a table's new markup in, and what goes in its cells. The steps for that.
    fn put_table(&mut self, sheet: usize, part: &str, xml: XmlDoc, put: Put) -> Option<Vec<CStep>> {
        let pkg = self.doc.package.as_mut()?;
        let (before, after) = (pkg.part(part).ok()?.to_vec(), xml.to_bytes());
        put_part(pkg, part, &after);
        // What formulas say of the table is worked out anew.
        self.calc = None;
        let mut steps = vec![CStep::Part { name: part.to_string(), before, after }];
        let mut cells: Vec<CellRef> = put.names.keys().copied().chain(put.cells).collect();
        cells.sort_unstable();
        cells.dedup();
        let mut looks = HashMap::new();
        let change = self.cell_changes(sheet, &cells, |v, at| {
            if let Some(name) = put.names.get(&at) {
                return v.put_text(sheet, at, Value::Text(name.as_str().into()));
            }
            let cell = v.sheets()[sheet].cell(at);
            let blank = cell.is_none_or(is_blank);
            // `[@Amount]` typed outside a table doesn't say which one it means.
            if let Some(f) = cell.and_then(|c| c.formula.as_deref()).filter(|f| leaves_out_table(f)) {
                let f = with_tables(f, Some(&put.called));
                rewrite_formula(v.sheets_mut()[sheet].cell_mut(at), f);
            }
            if let Some((text, from)) = put.formulas.get(&at.col).filter(|_| blank) {
                let f = shift(text, i64::from(at.row) - i64::from(from.row), 0).unwrap_or_else(|_| text.clone());
                v.put_formula(sheet, at, &f);
            }
            if let Some(row) = put.like {
                v.look_like(sheet, CellRef::new(row, at.col), at, &mut looks);
            }
        });
        // Even with nothing to change: on another copy a new column's header may have to ([`Self::say_names`]).
        steps.push(change.unwrap_or(CStep::Cells { sheet, cells: Vec::new() }));
        Some(steps)
    }

    /// Gives a cell the format of another, unless it has one of its own. A number that came with a format keeps that where
    /// the other has none. `known` has what formats came to.
    fn look_like(&mut self, sheet: usize, from: CellRef, at: CellRef, known: &mut HashMap<(u32, u32), Option<u32>>) {
        let s = &self.sheets()[sheet];
        let (like, own) = (super::lines::style_at(s, from), super::lines::style_at(s, at));
        if like == own {
            return;
        }
        let look = known.entry((like, own)).or_insert_with(|| {
            let styles = &mut crate::excel_mut(&mut self.doc).styles;
            let (mut look, now) = (styles.format(like), styles.format(own));
            if (crate::CellFormat { number_format: "General".into(), ..now.clone() }) != styles.format(0) {
                return None;
            }
            if look.number_format == "General" {
                look.number_format = now.number_format;
            }
            Some(styles.add(&look))
        });
        if let Some(look) = *look {
            self.sheets_mut()[sheet].cell_mut(at).style = (look != 0).then_some(look);
        }
    }
}

/// What goes in the cells of a table that grows.
#[derive(Default)]
struct Put {
    /// Headers.
    names: HashMap<CellRef, String>,
    /// By their columns.
    formulas: HashMap<u32, Typed>,
    /// The cells that get those where they're empty, and look like the one in the row `like`.
    cells: Vec<CellRef>,
    like: Option<u32>,
    /// What formulas in them call the table.
    called: String,
}

/// Has a table without a total row, and its filter, reach over `to`.
pub(super) fn set_range(table: &mut Element, to: Range) {
    table.set_attr("", "ref", to.to_string());
    if let Some(filter) = table.child_mut(ns::X, "autoFilter") {
        filter.set_attr("", "ref", to.to_string());
    }
}

/// How many rows and columns a table gets by a change to its part that only has it grow or fills a column with a formula.
pub(super) fn growth(before: &[u8], after: &[u8]) -> Option<(u32, u32)> {
    let table = |part| Some(office_core::xml::parse(part).ok()?.root).filter(|t| t.is(ns::X, "table"));
    let (was, is) = (table(before)?, table(after)?);
    let (from, to) = (tables::range(&was)?, tables::range(&is)?);
    if from.start != to.start || !to.contains(from.end) {
        return None;
    }
    // What's left of either without that.
    let rest = |mut t: Element| {
        set_range(&mut t, from);
        t.remove_attr("", "insertRow");
        if let Some(list) = t.child_mut(ns::X, "tableColumns") {
            list.children.truncate(from.cols() as usize);
            list.remove_attr("", "count");
        }
        columns_mut(&mut t).for_each(|c| _ = c.remove_children(ns::X, "calculatedColumnFormula"));
        t.to_xml_string()
    };
    let grows = count(&was, "totalsRowCount", 0) == count(&is, "totalsRowCount", 0) && rest(was) == rest(is);
    grows.then(|| (to.rows() - from.rows(), to.cols() - from.cols()))
}

impl SheetsView {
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

    /// The table in the part `live` with the rows and columns that `made`, the same table with `more` of them, got at the same
    /// time as someone changed it: as many as still go there.
    pub(super) fn grown_beside(&self, sheet: usize, live: &[u8], made: &Element, more: (u32, u32)) -> Option<Vec<u8>> {
        let mut table = office_core::xml::parse(live).ok()?.root;
        let (from, to) = (tables::range(&table)?, tables::range(made)?);
        if from.start != to.start || count(&table, "totalsRowCount", 0) > 0 {
            return None;
        }
        let mut end = from.end;
        if more.0 > 0 {
            end.row = end.row.max(to.end.row);
        }
        if more.1 > 0 && from.cols() + more.1 == to.cols() {
            end.col = to.end.col;
        }
        let to = Range { end, ..from };
        let new = [
            Range { start: CellRef::new(from.end.row + 1, from.start.col), end },
            Range { start: CellRef::new(from.start.row, from.end.col + 1), end },
        ];
        if to == from || new.iter().any(|r| r.start.row <= r.end.row && r.start.col <= r.end.col && !self.free_of_others(sheet, *r)) {
            return None;
        }
        if end.col > from.end.col {
            // Someone else can have typed a header since.
            let header = header_row(&table, to);
            self.add_columns(sheet, &mut table, (from, to), header, &mut HashMap::new());
            let formulas = columns(made).skip(from.cols() as usize).map(|c| c.child(ns::X, "calculatedColumnFormula").cloned());
            for (column, formula) in columns_mut(&mut table).skip(from.cols() as usize).zip(formulas) {
                column.children.extend(formula.map(office_core::xml::Node::Element));
            }
        }
        set_range(&mut table, to);
        Some(XmlDoc::new(table).to_bytes())
    }
}

#[cfg(test)]
pub(super) mod tests {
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

    fn part(v: &mut SheetsView, name: &str) -> String {
        String::from_utf8(Package::read(&v.save().unwrap()).unwrap().part(name).unwrap().to_vec()).unwrap()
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
            (["C1:C9", "D4", "B3:B4"].map(String::from).to_vec(), ["C1:C9", "D4", "B3:B6"].map(String::from).to_vec())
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
