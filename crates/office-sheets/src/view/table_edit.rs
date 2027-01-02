//! How a table looks and which parts it has, as people change them: its style, its bands and end columns, and its header and
//! total rows. A row goes in where the sheet is empty, and nothing else on it moves.

use std::collections::HashSet;

use office_core::formats::xlsx::unescape;
use office_core::model::{CellRef, Range, Value};
use office_core::xml::{ns, Element, Node, XmlDoc};
use serde::Deserialize;
use serde_json::Value as Json;

use super::pivot::StyleView;
use super::rules::{put_part, same_name, TABLE_TYPE};
use super::{table_look, CStep, SheetsView};
use crate::tables;

/// The children of `table`, in schema order.
const TABLE: &[&[&str]] = &[&["autoFilter"], &["sortState"], &["tableColumns"], &["tableStyleInfo"], &["extLst"]];

/// The children of `tableColumn`, in schema order.
pub(super) const TABLE_COLUMN: &[&[&str]] = &[&["calculatedColumnFormula"], &["totalsRowFormula"], &["xmlColumnPr"], &["extLst"]];

/// What changes about a table.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TablePatch {
    /// A style's name, or empty for none.
    pub style: Option<String>,
    pub header: Option<bool>,
    pub total: Option<bool>,
    pub row_bands: Option<bool>,
    pub column_bands: Option<bool>,
    pub first_column: Option<bool>,
    pub last_column: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Ask {
    /// The styles there are: the workbook's own, then Excel's.
    Styles,
    Set {
        name: String,
        patch: TablePatch,
        /// Only says whether it can.
        #[serde(default)]
        trying: bool,
    },
}

pub fn answer(v: &mut SheetsView, ask: Ask) -> Result<Json, String> {
    match ask {
        Ask::Styles => Ok(serde_json::to_value(v.table_styles()).unwrap_or_default()),
        Ask::Set { name, patch, trying } => v.set_table(&name, &patch, trying).map(|()| Json::Null),
    }
}

pub(super) fn count(table: &Element, k: &str, or: u32) -> u32 {
    table.attr(k).and_then(|n| n.parse().ok()).unwrap_or(or)
}

impl SheetsView {
    fn table_styles(&self) -> Vec<StyleView> {
        let Some(styles) = crate::excel(&self.doc).map(|x| &x.styles) else { return Vec::new() };
        let css =
            |c: &Option<office_core::drawing::Color>| c.as_ref().map(|c| c.resolve(&|n| self.doc.theme.as_ref()?.scheme_color(n)).css());
        let names = table_look::own_names(styles).into_iter().chain(table_look::names());
        let one = |name: String| {
            let s = table_look::swatch(styles, &name)?;
            let pair = |p: &(Option<_>, Option<_>)| (css(&p.0), css(&p.1));
            Some(StyleView { name, header: pair(&s.header), body: pair(&s.body), total: pair(&s.total), line: css(&s.line) })
        };
        names.filter_map(one).collect()
    }

    fn set_table(&mut self, name: &str, patch: &TablePatch, trying: bool) -> Result<(), String> {
        self.editable_rules()?;
        let gone = "That table is gone";
        let pkg = self.doc.package.as_ref().ok_or(gone)?;
        let found = self.sheets().iter().enumerate().flat_map(|(i, s)| tables::parts(pkg, s).into_iter().map(move |(_, part)| (i, part)));
        let named = |x: &XmlDoc| x.root.is(ns::X, "table") && x.root.attr("displayName").is_some_and(|n| same_name(n, name));
        let (sheet, part) = found.into_iter().find(|(_, part)| pkg.xml_shared(part).is_ok_and(|x| named(&x))).ok_or(gone)?;
        let mut xml = pkg.xml(&part).map_err(|e| e.to_string())?;
        let was = xml.root.clone();
        restyle(&mut xml.root, patch);
        let has_header = count(&xml.root, "headerRowCount", 1) > 0;
        let has_total = count(&xml.root, "totalsRowCount", 0) > 0;
        let mut cells = Vec::new();
        if let Some(on) = patch.header.filter(|&on| on != has_header) {
            cells.extend(self.header_row(sheet, &mut xml.root, on)?);
        }
        if let Some(on) = patch.total.filter(|&on| on != has_total) {
            cells.extend(self.total_row(sheet, &mut xml.root, on)?);
        }
        if trying || xml.root == was {
            return Ok(());
        }
        let sel = self.sel;
        let pkg = self.doc.package.as_mut().ok_or(gone)?;
        let before = pkg.part(&part).map_err(|e| e.to_string())?.to_vec();
        let after = xml.to_bytes();
        put_part(pkg, &part, &after);
        debug_assert_eq!(pkg.content_type(&part), Some(TABLE_TYPE));
        // The formulas of a total row name the table with the row in it.
        self.calc = None;
        let mut steps = vec![CStep::Part { name: part, before, after }];
        let at: Vec<CellRef> = cells.iter().map(|c| c.0).collect();
        let mut cells = cells.into_iter();
        steps.extend(self.cell_changes(sheet, &at, |v, at| match cells.next() {
            Some((_, Put::Formula(f))) => v.put_total(sheet, at, &f),
            Some((_, Put::Text(t))) => v.put_text(sheet, at, Value::Text(t.as_str().into())),
            _ => v.put_text(sheet, at, Value::Empty),
        }));
        self.changed(None);
        self.record(steps, sel);
        Ok(())
    }

    /// Whether every cell of a range, `but` for some, is empty and in no other table.
    pub(super) fn room(&self, sheet: usize, range: Range, but: &HashSet<CellRef>) -> bool {
        let s = &self.sheets()[sheet];
        let empty = super::commands::existing_cells(Some(s), range)
            .into_iter()
            .all(|at| but.contains(&at) || s.cell(at).is_none_or(|c| c.value.is_empty() && !crate::cell_has_formula(c)));
        empty && self.free_of_others(sheet, range)
    }

    /// Whether no other table, no merged cell and no PivotTable is on any cell of a range.
    pub(super) fn free_of_others(&self, sheet: usize, range: Range) -> bool {
        let s = &self.sheets()[sheet];
        let pkg = self.doc.package.as_ref();
        let other = pkg.is_some_and(|pkg| {
            let ranges = tables::parts(pkg, s).into_iter().filter_map(|(_, part)| tables::range(&pkg.xml_shared(&part).ok()?.root));
            ranges.into_iter().any(|r| super::commands::overlaps(&r, &range))
        });
        !other && !s.merges.iter().any(|m| super::commands::overlaps(m, &range)) && self.pivot_in(sheet, range) == 0
    }

    /// Puts a table's header row in over it, or takes it out.
    fn header_row(&self, sheet: usize, table: &mut Element, on: bool) -> Result<Vec<(CellRef, Put)>, String> {
        let mut range = tables::range(table).ok_or("That table is gone")?;
        let row =
            if on { range.start.row.checked_sub(1).ok_or("There’s no row over the table for its headers")? } else { range.start.row };
        let line = Range { start: CellRef::new(row, range.start.col), end: CellRef::new(row, range.end.col) };
        let columns = table.child(ns::X, "tableColumns").into_iter().flat_map(|l| l.children_named(ns::X, "tableColumn"));
        let names: Vec<String> = columns.map(|c| unescape(c.attr("name").unwrap_or(""))).collect();
        if on {
            if !self.room(sheet, line, &HashSet::new()) {
                return Err("The row over the table has to be empty for its headers".into());
            }
            range.start.row = row;
            table.remove_attr("", "headerRowCount");
        } else {
            // (Filter buttons that are off, and how it's sorted, are there too.)
            let filtering = table.child(ns::X, "autoFilter").is_some_and(super::filter::filters);
            if filtering {
                return Err("Clear the table’s filter first".into());
            }
            if range.start.row == range.end.row {
                return Err("The table has no other rows".into());
            }
            // Its columns' names are what comes back.
            let said = |i: usize| crate::display(&self.doc, sheet, CellRef::new(row, range.start.col + i as u32));
            if let Some(name) = names.iter().enumerate().find(|(i, n)| said(*i).trim() != n.trim()).map(|(_, n)| n) {
                return Err(format!("The table still calls a column “{name}”. Type that over it first, as its header would come back so."));
            }
            range.start.row += 1;
            table.set_attr("", "headerRowCount", "0");
            table.remove_children(ns::X, "autoFilter");
        }
        table.set_attr("", "ref", range.to_string());
        if on {
            let mut filtered = range;
            filtered.end.row -= count(table, "totalsRowCount", 0).min(range.rows() - 1);
            table.place(Element::new(ns::X, "autoFilter").with_attr("", "ref", filtered.to_string()), TABLE);
        }
        let cells = (line.start.col..=line.end.col).map(|c| CellRef::new(row, c));
        Ok(cells.zip(names).map(|(at, name)| (at, if on { Put::Text(name) } else { Put::Nothing })).collect())
    }

    /// Puts a row of totals in under a table, or takes it out.
    fn total_row(&self, sheet: usize, table: &mut Element, on: bool) -> Result<Vec<(CellRef, Put)>, String> {
        let mut range = tables::range(table).ok_or("That table is gone")?;
        let row = if on { range.end.row + 1 } else { range.end.row };
        let line = Range { start: CellRef::new(row, range.start.col), end: CellRef::new(row, range.end.col) };
        let called = table.attr("displayName").unwrap_or_default().to_string();
        if on {
            if row >= crate::MAX_ROWS || !self.room(sheet, line, &HashSet::new()) {
                return Err("The row under the table has to be empty for its totals".into());
            }
            table.set_attr("", "totalsRowCount", "1");
            table.remove_attr("", "totalsRowShown");
        } else {
            table.remove_attr("", "totalsRowCount");
        }
        range.end.row = if on { row } else { row - 1 };
        table.set_attr("", "ref", range.to_string());
        let Some(columns) = table.child_mut(ns::X, "tableColumns") else { return Err("That table is gone".into()) };
        let is = |c: &Element| c.is(ns::X, "tableColumn");
        // As Excel starts one: a label first, and the last column's total. One it had before comes back.
        let fresh = !columns.elements().any(|c| c.attr("totalsRowFunction").or_else(|| c.attr("totalsRowLabel")).is_some());
        let n = columns.elements().filter(|c| is(c)).count();
        let numbers = {
            let last = range.end.col;
            let rows = range.start.row..row;
            rows.clone().any(|r| matches!(self.sheets()[sheet].value(CellRef::new(r, last)), Value::Number(_)))
        };
        let mut out = Vec::new();
        for (i, column) in columns.elements_mut().filter(|c| is(c)).enumerate() {
            if on && fresh && i == 0 && n > 1 {
                column.set_attr("", "totalsRowLabel", "Total");
            }
            if on && fresh && i + 1 == n {
                column.set_attr("", "totalsRowFunction", if numbers { "sum" } else { "count" });
            }
            let at = CellRef::new(row, range.start.col + i as u32);
            if !on {
                self.keep_total(sheet, at, column, &called);
            }
            let put = match (on, column.attr("totalsRowLabel"), column.attr("totalsRowFunction")) {
                (true, Some(label), _) => Put::Text(label.to_string()),
                (true, _, Some("custom")) => column.child(ns::X, "totalsRowFormula").map_or(Put::Nothing, |f| Put::Formula(f.text())),
                (true, _, Some(function)) => {
                    subtotal(function, &called, &unescape(column.attr("name").unwrap_or(""))).map_or(Put::Nothing, Put::Formula)
                }
                _ => Put::Nothing,
            };
            out.push((at, put));
        }
        Ok(out)
    }

    /// Writes what a cell of a total row says now into its column, for the row to come back with.
    fn keep_total(&self, sheet: usize, at: CellRef, column: &mut Element, table: &str) {
        for k in ["totalsRowLabel", "totalsRowFunction"] {
            column.remove_attr("", k);
        }
        column.remove_children(ns::X, "totalsRowFormula");
        let custom = |column: &mut Element, f: String| {
            column.set_attr("", "totalsRowFunction", "custom");
            let el =
                Element::new(ns::X, "totalsRowFormula").with_text(crate::formula::with_tables(&crate::formula::file_text(&f), Some(table)));
            column.place(el, TABLE_COLUMN);
        };
        let name = unescape(column.attr("name").unwrap_or(""));
        if let Some(f) = crate::formula(&self.doc, sheet, at) {
            let plain = |f: &str| f.replace(' ', "").to_uppercase();
            let known = FUNCTIONS.iter().find(|(n, _)| subtotal(n, table, &name).is_some_and(|own| plain(&own) == plain(&f)));
            match known {
                Some((function, _)) => column.set_attr("", "totalsRowFunction", *function),
                None => custom(column, f),
            }
        } else {
            match self.sheets()[sheet].value(at) {
                // One without a total says so, or the row would come back as a new one does.
                Value::Empty => column.set_attr("", "totalsRowFunction", "none"),
                // A label is always text.
                Value::Number(n) => custom(column, n.to_string()),
                Value::Bool(b) => custom(column, if *b { "TRUE" } else { "FALSE" }.into()),
                _ => column.set_attr("", "totalsRowLabel", crate::display(&self.doc, sheet, at)),
            }
        }
    }

    pub(super) fn put_text(&mut self, sheet: usize, at: CellRef, value: Value) {
        let Some(s) = self.sheets_mut().get_mut(sheet) else { return };
        let cell = super::commands::new_cell(s, at);
        cell.value = value;
        cell.formula = None;
        cell.origin = Default::default();
        cell.spilled = Default::default();
    }

    /// A total, which shows its number as the ones over it do.
    fn put_total(&mut self, sheet: usize, at: CellRef, formula: &str) {
        self.put_text(sheet, at, Value::Empty);
        self.put_formula(sheet, at, formula);
        let over = crate::format_of(&self.doc, sheet, CellRef::new(at.row.saturating_sub(1), at.col)).number_format;
        let mut format = crate::format_of(&self.doc, sheet, at);
        if format.number_format == "General" && over != "General" && !formula.starts_with("SUBTOTAL(103") {
            format.number_format = over;
            crate::set_format(&mut self.doc, sheet, at, &format);
        }
    }
}

enum Put {
    Nothing,
    Text(String),
    Formula(String),
}

/// What a column's total can be, and the number SUBTOTAL has for it.
const FUNCTIONS: [(&str, u32); 8] =
    [("average", 101), ("countNums", 102), ("count", 103), ("max", 104), ("min", 105), ("stdDev", 107), ("sum", 109), ("var", 110)];

/// The formula Excel has for a column's total (ISO 29500-1, 18.18.90): SUBTOTAL's, which leaves out rows a filter hides.
fn subtotal(function: &str, table: &str, column: &str) -> Option<String> {
    let number = FUNCTIONS.iter().find(|(name, _)| *name == function)?.1;
    Some(format!("SUBTOTAL({number},{table}[{}])", crate::formula::column_text(column)))
}

fn restyle(table: &mut Element, patch: &TablePatch) {
    let flags = [
        ("showFirstColumn", patch.first_column),
        ("showLastColumn", patch.last_column),
        ("showRowStripes", patch.row_bands),
        ("showColumnStripes", patch.column_bands),
    ];
    if patch.style.is_none() && flags.iter().all(|f| f.1.is_none()) {
        return;
    }
    let mut info = table.child(ns::X, "tableStyleInfo").cloned().unwrap_or_else(|| Element::new(ns::X, "tableStyleInfo"));
    match patch.style.as_deref() {
        Some("") => _ = info.remove_attr("", "name"),
        Some(name) => info.set_attr("", "name", name),
        None => {}
    }
    for (k, on) in flags {
        if on.is_some() || info.attr(k).is_none() {
            info.set_attr("", k, if on == Some(true) { "1" } else { "0" });
        }
    }
    table.children.retain(|n| !matches!(n, Node::Element(e) if e.is(ns::X, "tableStyleInfo")));
    table.place(info, TABLE);
}

#[cfg(test)]
mod tests {
    use office_core::model::Kind;

    use super::*;

    fn sales() -> SheetsView {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.paste(0, Range::parse("B2").unwrap(), "Who\tAmount\nAda\t2\nBo\t3", None);
        v.create_table(0, Range::parse("B2:C4").unwrap()).unwrap();
        v
    }

    fn set(v: &mut SheetsView, patch: TablePatch) -> Result<(), String> {
        v.set_table("Table1", &patch, false)
    }

    fn table(v: &mut SheetsView) -> String {
        let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
        let xml = String::from_utf8(pkg.part("xl/tables/table1.xml").unwrap().to_vec()).unwrap();
        xml.split_once("displayName=\"Table1\" ").unwrap().1.to_string()
    }

    fn shows(v: &SheetsView, cells: &[&str]) -> Vec<String> {
        cells.iter().map(|c| crate::display(v.doc(), 0, CellRef::parse(c).unwrap())).collect()
    }

    #[test]
    fn a_total_row_adds_up_and_goes() {
        let mut v = sales();
        let money = super::super::FormatPatch { number_format: Some("0.0".into()), ..Default::default() };
        v.format(0, Range::parse("C4").unwrap(), &money);
        set(&mut v, TablePatch { total: Some(true), ..Default::default() }).unwrap();
        assert_eq!(shows(&v, &["B5", "C5"]), ["Total", "5.0"]);
        let info = v.cell_info(0, CellRef::parse("C5").unwrap());
        assert_eq!((info.input.as_str(), info.table.unwrap().total), ("=SUBTOTAL(109,Table1[Amount])", true));
        let xml = table(&mut v);
        for part in [
            r#"ref="B2:C5" totalsRowCount="1"><autoFilter ref="B2:C4"/>"#,
            r#"name="Who" totalsRowLabel="Total"/>"#,
            r#"name="Amount" totalsRowFunction="sum"/>"#,
        ] {
            assert!(xml.contains(part), "{part} in {xml}");
        }
        v.set_input(0, CellRef::parse("C3").unwrap(), "10");
        assert_eq!(shows(&v, &["C5"]), ["13.0"]);
        set(&mut v, TablePatch { total: Some(false), ..Default::default() }).unwrap();
        assert_eq!(shows(&v, &["B5", "C5"]), ["", ""]);
        assert!(table(&mut v).starts_with(r#"ref="B2:C4">"#));
        v.undo();
        assert_eq!(shows(&v, &["B5", "C5"]), ["Total", "13.0"]);
    }

    #[test]
    fn the_grid_says_where_total_rows_are() {
        let mut v = sales();
        let totals = |v: &mut SheetsView| v.grid(0).totals.iter().map(|t| (t.row, t.c0, t.c1, t.first)).collect::<Vec<_>>();
        assert_eq!(totals(&mut v), []);
        // A table without a style has one too.
        set(&mut v, TablePatch { total: Some(true), style: Some(String::new()), ..Default::default() }).unwrap();
        assert_eq!(totals(&mut v), [(4, 1, 2, 2)]);
        v.shift_rows(0, 0, 3);
        assert_eq!(totals(&mut v), [(7, 1, 2, 5)]);
        v.undo();
        set(&mut v, TablePatch { header: Some(false), ..Default::default() }).unwrap();
        assert_eq!(totals(&mut v), [(4, 1, 2, 2)]);
        set(&mut v, TablePatch { total: Some(false), ..Default::default() }).unwrap();
        assert_eq!(totals(&mut v), []);
    }

    #[test]
    fn a_total_row_comes_back_as_it_was() {
        let mut v = sales();
        set(&mut v, TablePatch { total: Some(true), ..Default::default() }).unwrap();
        v.set_input(0, CellRef::parse("B5").unwrap(), "In all");
        v.set_input(0, CellRef::parse("C5").unwrap(), "=SUM(C3:C4)*2");
        set(&mut v, TablePatch { total: Some(false), ..Default::default() }).unwrap();
        assert!(table(&mut v).contains(r#"totalsRowLabel="In all"/>"#));
        assert!(table(&mut v).contains(r#"totalsRowFunction="custom"><totalsRowFormula>SUM(C3:C4)*2</totalsRowFormula>"#));
        set(&mut v, TablePatch { total: Some(true), ..Default::default() }).unwrap();
        assert_eq!(shows(&v, &["B5", "C5"]), ["In all", "10"]);
        // It's kept as a file says it.
        v.set_input(0, CellRef::parse("C5").unwrap(), "=SUM([Amount])*2");
        set(&mut v, TablePatch { total: Some(false), ..Default::default() }).unwrap();
        assert!(table(&mut v).contains("<totalsRowFormula>SUM(Table1[Amount])*2</totalsRowFormula>"));
        set(&mut v, TablePatch { total: Some(true), ..Default::default() }).unwrap();
        assert_eq!(shows(&v, &["C5"]), ["10"]);
        for (typed, value) in [("123.456", Value::Number(123.456)), ("", Value::Empty)] {
            v.set_input(0, CellRef::parse("B5").unwrap(), "");
            v.set_input(0, CellRef::parse("C5").unwrap(), typed);
            v.set_table("Table1", &TablePatch { total: Some(false), ..Default::default() }, true).unwrap();
            assert!(v.cell_info(0, CellRef::parse("B5").unwrap()).table.unwrap().total, "only asked");
            for on in [false, true] {
                set(&mut v, TablePatch { total: Some(on), ..Default::default() }).unwrap();
            }
            assert_eq!((v.sheets()[0].value(CellRef::parse("C5").unwrap()), shows(&v, &["B5"])), (&value, vec![String::new()]));
        }
        // A header someone typed over comes back so.
        v.set_input(0, CellRef::parse("C2").unwrap(), "Sum");
        for on in [false, true] {
            set(&mut v, TablePatch { header: Some(on), ..Default::default() }).unwrap();
        }
        assert_eq!(shows(&v, &["C2"]), ["Sum"]);
        // In a file from before that renamed the column, the table still calls it something else.
        v.sheets_mut()[0].set(CellRef::parse("C2").unwrap(), Value::Text("Other".into()));
        assert!(set(&mut v, TablePatch { header: Some(false), ..Default::default() }).is_err());
    }

    #[test]
    fn a_pivot_table_reads_a_table_without_headers() {
        let mut v = sales();
        let mut host = office_engine::measure::FixedMeasurer::default();
        let mut ask = |v: &mut SheetsView, ask: &str| v.pivot(&mut host, ask);
        let made = ask(&mut v, r#"{"ask":"create","sheet":0,"source":"Table1","to":null}"#);
        assert!(made.contains("name"), "{made}");
        set(&mut v, TablePatch { header: Some(false), ..Default::default() }).unwrap();
        assert_eq!(ask(&mut v, r#"{"ask":"refreshAll"}"#), r#"{"left":[]}"#);
        let name = serde_json::from_str::<Json>(&made).unwrap()["name"].as_str().unwrap().to_string();
        let items = ask(
            &mut v,
            &format!(r#"{{"ask":"items","sheet":{},"name":"{name}","field":0}}"#, serde_json::from_str::<Json>(&made).unwrap()["sheet"]),
        );
        // Cells that only start where the table does have their headers in them.
        let more = ask(&mut v, r#"{"ask":"create","sheet":0,"source":"Sheet1!B3:C5","to":null}"#);
        let more: Json = serde_json::from_str(&more).unwrap();
        let view = ask(&mut v, &format!(r#"{{"ask":"view","sheet":{},"name":{}}}"#, more["sheet"], more["name"]));
        assert!(view.contains(r#""name":"Ada""#) && !view.contains(r#""name":"Who""#), "{view}");
        assert!(items.contains("Ada") && items.contains("Bo") && !items.contains("Who"), "{items}");
    }

    #[test]
    fn icons_start_from_a_cell_that_moves() {
        let mut v = sales();
        let icons = r#"{"range":"C3:C4","kind":"iconSet","icons":{"set":"3Arrows","from":[{"kind":"num","value":"F1"},{"kind":"num","value":"9"}]}}"#;
        let spec: Json = serde_json::from_str(icons).unwrap();
        let mut rule = crate::rules::RuleSpec { range: "C3:C4".into(), kind: "iconSet".into(), ..Default::default() };
        rule.icons = Some(serde_json::from_value(spec["icons"].clone()).unwrap());
        v.set_conditional(0, None, &rule).unwrap();
        v.shift_rows(0, 0, 1);
        assert_eq!(v.conditional_rules(0)[0].spec.icons.as_ref().unwrap().from[0].value, "$F$2");
        v.rename_sheet(0, "Data");
        assert_eq!(v.conditional_rules(0)[0].spec.range, "C4:C5");
    }

    #[test]
    fn a_header_row_goes_and_comes_back() {
        let mut v = sales();
        set(&mut v, TablePatch { header: Some(false), ..Default::default() }).unwrap();
        assert_eq!(shows(&v, &["B2", "C2", "B3"]), ["", "", "Ada"]);
        let xml = table(&mut v);
        assert!(xml.starts_with(r#"ref="B3:C4" "#) && xml.contains(r#"headerRowCount="0""#) && !xml.contains("autoFilter"), "{xml}");
        v.set_input(0, CellRef::parse("B2").unwrap(), "x");
        assert!(set(&mut v, TablePatch { header: Some(true), ..Default::default() }).is_err(), "it would go over something");
        v.set_input(0, CellRef::parse("B2").unwrap(), "");
        set(&mut v, TablePatch { header: Some(true), ..Default::default() }).unwrap();
        assert_eq!(shows(&v, &["B2", "C2"]), ["Who", "Amount"]);
        assert!(table(&mut v).contains(r#"<autoFilter ref="B2:C4"/>"#));
    }

    #[test]
    fn a_tables_style_and_bands_change() {
        let mut v = sales();
        let patch =
            TablePatch { style: Some("TableStyleDark3".into()), row_bands: Some(false), last_column: Some(true), ..Default::default() };
        set(&mut v, patch).unwrap();
        let style =
            r#"<tableStyleInfo name="TableStyleDark3" showFirstColumn="0" showLastColumn="1" showRowStripes="0" showColumnStripes="0"/>"#;
        assert!(table(&mut v).contains(style), "{}", table(&mut v));
        set(&mut v, TablePatch { style: Some(String::new()), ..Default::default() }).unwrap();
        assert_eq!(v.cell_info(0, CellRef::parse("B2").unwrap()).table.unwrap().style, None);
        assert_eq!(v.table_styles().len(), 60);
    }
}
