//! A table's columns are called what its header cells say, as in Excel, which offers to repair a file where the two
//! disagree. A change to a header cell, whatever made it, renames the column in the same step ([`SheetsView::name_columns`]),
//! with every formula that says its name.

use std::collections::{BTreeMap, HashMap};

use office_core::formats::xlsx::{escape, unescape};
use office_core::model::{CellRef, Range, Sheet, SheetCell, Value};
use office_core::xml::{ns, Element, Node};

use super::commands::{cell_changes_values, is_table_formula, new_cell, rewrite_formula_nodes, rewrite_sheet_formulas};
use super::rules::{put_part, same_name, TABLE_TYPE};
use super::{CStep, SheetsView};
use crate::formula::rename_columns;
use crate::tables;

/// The most characters Excel lets a column's name have.
const MAX_NAME: usize = 255;

/// The columns of a table that a change to its part calls something else.
#[derive(Clone, Debug)]
pub(super) struct Renamed {
    /// What the table is called: its two names, which are mostly the same.
    table: Vec<String>,
    range: Range,
    /// From what to what.
    columns: Vec<(String, String)>,
}

impl Renamed {
    /// What the change from `before` to `after`, a table's part each, renames.
    pub fn of(before: &[u8], after: &[u8]) -> Option<Renamed> {
        if before.is_empty() || after.is_empty() {
            return None;
        }
        let (before, after) = (table(before)?, table(after)?);
        let was: HashMap<String, String> = columns(&before).filter_map(|c| Some((c.attr("id")?.to_string(), named(c)))).collect();
        let columns =
            columns(&after).filter_map(|c| Some((was.get(c.attr("id")?)?.clone(), named(c)))).filter(|(old, new)| old != new).collect();
        let out = Renamed { table: called(&before), range: tables::range(&after)?, columns };
        (!out.columns.is_empty()).then_some(out)
    }

    /// What a step renames.
    pub fn by(step: &CStep) -> Option<Renamed> {
        match step {
            CStep::Part { before, after, .. } => Renamed::of(before, after),
            _ => None,
        }
    }

    pub fn back(self) -> Renamed {
        Renamed { columns: self.columns.into_iter().map(|(old, new)| (new, old)).collect(), ..self }
    }

    /// A formula with the new names. `inside`, it's in the table, and may not say which one it means.
    pub fn formula(&self, f: &str, inside: bool) -> Option<String> {
        let is = |name: Option<&str>| name.map_or(inside, |name| self.table.iter().any(|t| same_name(t, name)));
        rename_columns(f, is, |column| self.columns.iter().find(|(old, _)| same_name(old, column)).map(|(_, new)| new.as_str()))
    }

    /// Has the formulas of the sheet at `i` say the new names, for a table on the sheet at `on`. The steps for that.
    pub fn follow(&self, i: usize, on: Option<usize>, sheet: &mut Sheet) -> Vec<CStep> {
        let inside = |at: Option<CellRef>| Some(i) == on && at.is_some_and(|at| self.range.contains(at));
        rewrite_sheet_formulas(i, sheet, &|at, f| self.formula(f, inside(at)), |_| false)
    }

    /// Whether a formula says a name that no column has any more.
    fn misses(&self, f: &str, inside: bool) -> bool {
        let gone: Vec<_> =
            self.columns.iter().filter(|(old, _)| !self.columns.iter().any(|(_, new)| same_name(old, new))).cloned().collect();
        !gone.is_empty() && Renamed { columns: gone, ..self.clone() }.formula(f, inside).is_some()
    }

    /// Whether a step writes a formula that says a name no column has any more.
    pub fn missed_by(&self, step: &CStep, on: Option<usize>) -> bool {
        match step {
            CStep::Cells { sheet, cells } => cells.iter().any(|(at, old, new)| {
                let text = |c: &Option<SheetCell>| c.as_ref().and_then(|c| c.formula.as_deref().cloned());
                let new = text(new);
                new.is_some() && new != text(old) && self.misses(&new.unwrap_or_default(), Some(*sheet) == on && self.range.contains(*at))
            }),
            CStep::Names { before, after } => {
                after.0.iter().any(|n| !before.0.iter().any(|b| b.formula == n.formula) && self.misses(&n.formula, false))
            }
            _ => false,
        }
    }
}

fn table(part: &[u8]) -> Option<Element> {
    office_core::xml::parse(part).ok().map(|x| x.root).filter(|root| root.is(ns::X, "table"))
}

fn called(table: &Element) -> Vec<String> {
    ["displayName", "name"].iter().filter_map(|k| table.attr(k)).map(str::to_string).collect()
}

fn columns(table: &Element) -> impl Iterator<Item = &Element> {
    table.child(ns::X, "tableColumns").into_iter().flat_map(|l| l.children_named(ns::X, "tableColumn"))
}

fn columns_mut(table: &mut Element) -> impl Iterator<Item = &mut Element> {
    table.child_mut(ns::X, "tableColumns").into_iter().flat_map(|l| l.elements_mut().filter(|c| c.is(ns::X, "tableColumn")))
}

fn named(column: &Element) -> String {
    unescape(column.attr("name").unwrap_or(""))
}

/// The row a table's headers are in.
fn header_row(table: &Element, range: Range) -> Option<u32> {
    (table.attr("headerRowCount") != Some("0")).then_some(range.start.row)
}

/// A change to a table's part, `was` to `made`, made to `live`, where someone else called other columns something else, or
/// where this one only does that. `None` when both changed the same, unless this one goes `over` theirs.
pub(super) fn beside(was: &[u8], live: &[u8], made: &[u8], over: bool) -> Option<Vec<u8>> {
    /// What a column is called, and its formulas, which can say what others are.
    type Said = (String, Vec<String>);
    fn said(column: &Element) -> Said {
        (column.attr("name").unwrap_or("").to_string(), column.elements().filter(|e| is_table_formula(e)).map(Element::text).collect())
    }
    /// The table without those.
    fn rest(table: &Element) -> String {
        let mut table = table.clone();
        for c in columns_mut(&mut table) {
            c.set_attr("", "name", "");
            c.elements_mut().filter(|e| is_table_formula(e)).for_each(|e| e.children.clear());
        }
        table.to_xml_string()
    }
    let (was, live, made) = (table(was)?, table(live)?, table(made)?);
    let (mut out, other) = if rest(&was) == rest(&made) {
        (live, made)
    } else if rest(&was) == rest(&live) && !over {
        (made, live)
    } else {
        return None;
    };
    let by_id =
        |table: &Element| -> HashMap<String, Said> { columns(table).filter_map(|c| Some((c.attr("id")?.to_string(), said(c)))).collect() };
    let (was, other) = (by_id(&was), by_id(&other));
    for c in columns_mut(&mut out) {
        let Some((was, new)) = c.attr("id").and_then(|id| was.get(id).zip(other.get(id))) else { continue };
        let now = said(c);
        if was == new || now == *new {
            continue;
        }
        if new.0 != was.0 {
            if now.0 != was.0 && !over {
                return None;
            }
            c.set_attr("", "name", &new.0);
        }
        if new.1 != was.1 {
            if now.1 != was.1 && !over {
                return None;
            }
            for (e, text) in c.elements_mut().filter(|e| is_table_formula(e)).zip(&new.1) {
                e.children = vec![Node::Text(text.clone())];
            }
        }
    }
    let names: Vec<String> = columns(&out).map(named).collect();
    let unique = names.iter().enumerate().all(|(i, n)| !names[..i].iter().any(|b| same_name(b, n)));
    unique.then(|| office_core::xml::XmlDoc::new(out).to_bytes())
}

impl SheetsView {
    /// Calls the columns whose header cells `steps`, just made, changed what those say now, as Excel does: an empty one gets
    /// a name, and so does one that says what another column's does. The cell then says just that, as text.
    pub(super) fn name_columns(&mut self, steps: &mut Vec<CStep>) {
        let Some(pkg) = &self.doc.package else { return };
        let mut tables = Vec::new();
        for (sheet, s) in self.sheets().iter().enumerate() {
            let on = |step: &&CStep| matches!(step, CStep::Cells { sheet: i, .. } if *i == sheet);
            if !steps.iter().any(|step| on(&step)) {
                continue;
            }
            for (_, part) in tables::parts(pkg, s) {
                let Ok(xml) = pkg.xml_shared(&part) else { continue };
                let Some(range) = tables::range(&xml.root).filter(|_| xml.root.is(ns::X, "table")) else { continue };
                let Some(row) = header_row(&xml.root, range) else { continue };
                let header = Range { start: CellRef::new(row, range.start.col), end: CellRef::new(row, range.end.col) };
                let changed: std::collections::BTreeSet<u32> = steps
                    .iter()
                    .filter(on)
                    .flat_map(|step| if let CStep::Cells { cells, .. } = step { cells.as_slice() } else { &[] })
                    .filter(|(at, old, new)| header.contains(*at) && cell_changes_values(old.as_ref(), new.as_ref()))
                    .map(|c| c.0.col - range.start.col)
                    .collect();
                if !changed.is_empty() {
                    tables.push((sheet, part, row, range, changed));
                }
            }
        }
        for (sheet, part, row, range, changed) in tables {
            let Some(mut xml) = self.doc.package.as_ref().and_then(|pkg| pkg.xml(&part).ok()) else { continue };
            let was: Vec<String> = columns(&xml.root).map(named).collect();
            // Those that keep their names keep them from the others.
            let mut names: BTreeMap<u32, String> =
                (0..).zip(&was).filter(|(i, _)| !changed.contains(i)).map(|(i, n)| (i, n.clone())).collect();
            for i in changed.into_iter().filter(|i| (*i as usize) < was.len()) {
                let at = CellRef::new(row, range.start.col + i);
                let name = free(&self.header_text(sheet, at), &names);
                self.say_header(sheet, at, &name, steps);
                names.insert(i, name);
            }
            let renamed: Vec<(String, String)> =
                was.iter().zip(names.values()).filter(|(old, new)| old != new).map(|(old, new)| (old.clone(), new.clone())).collect();
            if renamed.is_empty() {
                continue;
            }
            for (c, name) in columns_mut(&mut xml.root).zip(names.values()) {
                if named(c) != *name {
                    // As Excel writes line breaks there.
                    c.set_attr("", "name", escape(name).replace('\n', "_x000a_"));
                }
            }
            let renamed = Renamed { table: called(&xml.root), range, columns: renamed };
            self.rename_columns(sheet, &part, xml, &renamed, steps);
        }
    }

    /// What a header cell says. One with a formula says what that comes to.
    fn header_text(&self, sheet: usize, at: CellRef) -> String {
        let mut text = match crate::formula(&self.doc, sheet, at).and_then(|f| crate::formula::parse(&f).ok()) {
            Some(f) => {
                let mut book = crate::conditional::Stored::new(&self.doc, sheet, self.now);
                let pkg = self.doc.package.as_ref();
                book.formula = Some((at, pkg.map(|pkg| tables::Table::read(pkg, self.sheets())).unwrap_or_default()));
                let value = crate::eval::eval(&f, &mut book).to_value();
                let system = crate::excel(&self.doc).map(|x| x.date_system).unwrap_or_default();
                crate::numfmt::format(&value, &crate::format_of(&self.doc, sheet, at).number_format, system).text
            }
            None => crate::display(&self.doc, sheet, at),
        };
        text.retain(|c| c != '\r');
        text.chars().take(MAX_NAME).collect()
    }

    /// Has a header cell say `name`, as text, in the last of `steps` that changed it.
    fn say_header(&mut self, sheet: usize, at: CellRef, name: &str, steps: &mut [CStep]) {
        let Some(s) = self.sheets_mut().get_mut(sheet) else { return };
        // Its text can have parts that look different.
        let says = |v: &Value| matches!(v, Value::Text(_) | Value::Rich(_)) && v.display() == name;
        if s.cell(at).is_some_and(|c| says(&c.value) && !crate::cell_has_formula(c)) {
            return;
        }
        let cell = new_cell(s, at);
        cell.value = Value::Text(name.into());
        cell.formula = None;
        cell.origin = Default::default();
        cell.spilled = Default::default();
        let cell = cell.clone();
        let change = steps.iter_mut().rev().find_map(|step| match step {
            CStep::Cells { sheet: i, cells } if *i == sheet => cells.iter_mut().rev().find(|c| c.0 == at),
            _ => None,
        });
        if let Some(change) = change {
            change.2 = Some(cell);
        }
        self.cells_changed(sheet, &[at]);
    }

    /// Puts a table's new markup in, and its columns' new names wherever the workbook says them.
    fn rename_columns(&mut self, on: usize, part: &str, table: office_core::xml::XmlDoc, renamed: &Renamed, steps: &mut Vec<CStep>) {
        for (i, s) in self.sheets_mut().iter_mut().enumerate() {
            steps.extend(renamed.follow(i, Some(on), s));
        }
        steps.extend(self.rewrite_names(|_, f| renamed.formula(f, false).unwrap_or_else(|| f.to_string())));
        let id = table.root.attr("id").map(str::to_string);
        let new_name: HashMap<String, String> =
            columns(&table.root).filter_map(|c| Some((c.attr("id")?.to_string(), c.attr("name")?.to_string()))).collect();
        let Some(pkg) = self.doc.package.as_mut() else { return };
        let mut parts = vec![(part.to_string(), table)];
        for name in pkg.part_names().filter(|name| *name != part) {
            let (is_table, slicer) = (pkg.content_type(name) == Some(TABLE_TYPE), name.starts_with("xl/slicerCaches/"));
            if is_table || slicer {
                parts.extend(pkg.xml(name).ok().map(|xml| (name.to_string(), xml)));
            }
        }
        // The table's own last.
        for (name, mut xml) in parts.into_iter().rev() {
            let own = name == part;
            let mut changed = rewrite_formula_nodes(&mut xml.root, &|f| renamed.formula(f, own), is_table_formula) || own;
            // A slicer says what the column it picks from is called.
            let of = super::slicers::within(&xml.root, "tableSlicerCache").filter(|of| of.attr("tableId") == id.as_deref());
            if let Some(new) = of.and_then(|of| new_name.get(of.attr("column")?)) {
                if xml.root.attr("sourceName") != Some(new) {
                    xml.root.set_attr("", "sourceName", new);
                    changed = true;
                }
            }
            let Some(before) = pkg.part(&name).ok().map(<[u8]>::to_vec).filter(|_| changed) else { continue };
            let after = xml.to_bytes();
            put_part(pkg, &name, &after);
            steps.push(CStep::Part { name, before, after });
        }
        self.calc = None;
        self.changed(None);
    }

    /// Whether a formula or name says what a column was called before one of `steps`, which renamed it.
    pub(super) fn misses_columns(&self, steps: &[CStep]) -> bool {
        steps.iter().any(|step| {
            let (Some(renamed), CStep::Part { name, .. }) = (Renamed::by(step), step) else { return false };
            let on = self.table_sheet(name);
            let cells = |(i, s): (usize, &Sheet)| {
                s.rows.iter().any(|r| {
                    r.cells.iter().any(|c| {
                        let inside = on == Some(i) && renamed.range.contains(CellRef::new(r.index, c.col));
                        c.formula.as_deref().is_some_and(|f| renamed.misses(f, inside))
                    })
                })
            };
            self.sheets().iter().enumerate().any(cells) || crate::names(&self.doc).iter().any(|n| renamed.misses(&n.formula, false))
        })
    }

    /// The sheet with the table in the part `name`.
    pub(super) fn table_sheet(&self, name: &str) -> Option<usize> {
        let pkg = self.doc.package.as_ref()?;
        self.sheets().iter().position(|s| tables::parts(pkg, s).iter().any(|(_, part)| part == name))
    }
}

/// The name a column gets that says `text`, beside `others`.
fn free(text: &str, others: &BTreeMap<u32, String>) -> String {
    let taken = |name: &str| others.values().any(|other| same_name(other, name));
    if text.trim().is_empty() {
        return (1..).map(|n| format!("Column{n}")).find(|n| !taken(n)).unwrap_or_default();
    }
    if !taken(text) {
        return text.to_string();
    }
    let numbered = |n: u32| {
        let n = n.to_string();
        let kept: String = text.chars().take(MAX_NAME - n.len()).collect();
        kept + &n
    };
    (2..).map(numbered).find(|n| !taken(n)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use office_core::model::Kind;
    use office_core::opc::Package;
    use office_engine::measure::FixedMeasurer;

    use super::*;

    fn at(a: &str) -> CellRef {
        CellRef::parse(a).unwrap()
    }

    /// A table of pens and ink, with what they cost, and formulas about it in it, beside it, on another sheet and in a name.
    pub(in crate::view) fn sales() -> SheetsView {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.add_sheet();
        for (cell, text) in [("A1", "Name"), ("B1", "Amount"), ("C1", "Twice"), ("A2", "Pens"), ("B2", "3"), ("A3", "Ink"), ("B3", "4")] {
            v.set_input(0, at(cell), text);
        }
        v.create_table(0, Range::parse("A1:C3").unwrap()).unwrap();
        v.set_input(0, at("C2"), "=[@Amount]*2");
        v.set_input(0, at("C3"), "=Table1[[#This Row],[Amount]]*2");
        v.set_input(0, at("E1"), r#"=SUM(Table1[Amount])&"Table1[Amount]""#);
        v.set_input(1, at("A1"), "=SUM(Table1[[Amount]:[Twice]])");
        let all = super::super::names::Name { name: "All".into(), sheet: None, refers: "Table1[Amount]".into() };
        v.set_name(None, Some(all), 0).unwrap();
        v.set_input(1, at("A2"), "=SUM(All)");
        v
    }

    /// The names in the table's part once it's saved, and what its header cells say then.
    fn saved(v: &mut SheetsView) -> (Vec<String>, Vec<String>) {
        let bytes = v.save().unwrap();
        let pkg = Package::read(&bytes).unwrap();
        let names = columns(&table(pkg.part("xl/tables/table1.xml").unwrap()).unwrap()).map(named).collect();
        let back = SheetsView::open(&bytes, "Book.xlsx").unwrap();
        let cells = ["A1", "B1", "C1"].map(|a| match back.sheets()[0].value(at(a)) {
            v @ (Value::Text(_) | Value::Rich(_)) => v.display(),
            v => format!("not text: {v:?}"),
        });
        (names, cells.into())
    }

    fn same(v: &mut SheetsView, names: [&str; 3]) {
        let (part, cells) = saved(v);
        assert_eq!(part, names);
        assert_eq!(cells, names);
    }

    fn input(v: &SheetsView, sheet: usize, a: &str) -> String {
        v.cell_info(sheet, at(a)).input
    }

    #[test]
    fn typing_over_a_header_renames_the_column_wherever_its_name_is() {
        let mut v = sales();
        let shows = |v: &SheetsView| [(0, "C2"), (0, "C3"), (0, "E1"), (1, "A1"), (1, "A2")].map(|(s, a)| v.cell_info(s, at(a)).display);
        let was = shows(&v);
        assert_eq!(was, ["6", "8", "7Table1[Amount]", "21", "7"]);
        v.set_input(0, at("B1"), "Unit price #1");
        assert_eq!(shows(&v), was);
        assert_eq!(input(&v, 0, "C2"), "=[@[Unit price '#1]]*2");
        assert_eq!(input(&v, 0, "C3"), "=Table1[[#This Row],[Unit price '#1]]*2");
        assert_eq!(input(&v, 0, "E1"), r#"=SUM(Table1[Unit price '#1])&"Table1[Amount]""#);
        assert_eq!(input(&v, 1, "A1"), "=SUM(Table1[[Unit price '#1]:[Twice]])");
        assert_eq!(v.names_shown()[0].refers, "Table1[Unit price '#1]");
        same(&mut v, ["Name", "Unit price #1", "Twice"]);
        // It's one step, there and back.
        v.undo();
        assert_eq!((input(&v, 0, "C2"), shows(&v)), ("=[@Amount]*2".to_string(), was.clone()));
        same(&mut v, ["Name", "Amount", "Twice"]);
        v.redo();
        assert_eq!(shows(&v), was);
        same(&mut v, ["Name", "Unit price #1", "Twice"]);
        // Only what's in the table's header does that, and only what it says.
        let revision = v.doc.package.as_ref().unwrap().part("xl/tables/table1.xml").unwrap().to_vec();
        v.set_input(0, at("D1"), "Beside");
        v.set_input(0, at("B2"), "5");
        assert_eq!(v.doc.package.as_ref().unwrap().part("xl/tables/table1.xml").unwrap(), revision);
    }

    #[test]
    fn a_header_that_cant_be_a_name_gets_one() {
        let mut v = sales();
        v.clear(0, Range::parse("B1").unwrap());
        same(&mut v, ["Name", "Column1", "Twice"]);
        assert_eq!(v.cell_info(1, at("A2")).display, "7");
        v.set_input(0, at("B1"), "name");
        same(&mut v, ["Name", "name2", "Twice"]);
        for (typed, name) in [("2026", "2026"), ("=1+1", "2"), ("12%", "12%"), ("true", "TRUE"), ("Per\nunit", "Per\nunit")] {
            v.set_input(0, at("B1"), typed);
            same(&mut v, ["Name", name, "Twice"]);
            assert_eq!(v.cell_info(1, at("A2")).display, "7", "{typed}");
        }
        let bytes = v.save().unwrap();
        let xml = String::from_utf8(Package::read(&bytes).unwrap().part("xl/tables/table1.xml").unwrap().to_vec()).unwrap();
        assert!(xml.contains(r#"name="Per_x000a_unit""#), "{xml}");
        let back = SheetsView::open(&bytes, "Book.xlsx").unwrap();
        assert_eq!(back.cell_info(1, at("A2")).display, "7");
        // Just the case of one.
        v.set_input(0, at("A1"), "NAME");
        same(&mut v, ["NAME", "Per\nunit", "Twice"]);
    }

    #[test]
    fn pasting_over_headers_renames_them_at_once() {
        let mut v = sales();
        // Two that trade names.
        v.paste(0, Range::parse("A1").unwrap(), "Amount\tName\tamount", None);
        same(&mut v, ["Amount", "Name", "amount2"]);
        assert_eq!(input(&v, 1, "A1"), "=SUM(Table1[[Name]:[amount2]])");
        assert_eq!((v.cell_info(1, at("A1")).display.as_str(), v.cell_info(1, at("A2")).display.as_str()), ("21", "7"));
        v.undo();
        same(&mut v, ["Name", "Amount", "Twice"]);
        assert_eq!(v.replace(&[(0, at("B1"))], "amo", "Disc"), 1);
        same(&mut v, ["Name", "Discunt", "Twice"]);
        assert_eq!(v.cell_info(1, at("A2")).display, "7");
    }

    #[test]
    fn a_slicer_follows_the_column_it_picks_from() {
        let mut v = sales();
        let ask = serde_json::json!({ "slicer": "add", "sheet": 0, "of": { "table": "Table1" }, "fields": ["Amount"] });
        super::super::slicers::answer(&mut v, &mut FixedMeasurer::default(), serde_json::from_value(ask).unwrap()).unwrap();
        v.set_input(0, at("B1"), "Price");
        let pkg = Package::read(&v.save().unwrap()).unwrap();
        let cache = pkg.part_names().find(|n| n.starts_with("xl/slicerCaches/")).unwrap().to_string();
        assert!(String::from_utf8_lossy(pkg.part(&cache).unwrap()).contains(r#"sourceName="Price""#));
    }

    #[test]
    fn column_names_change_only_where_they_are() {
        let of = |f: &str| rename_columns(f, |t| t.is_none_or(|t| t == "T"), |c| (c == "a").then_some("b c"));
        for (f, to) in [
            ("T[a]+U[a]", Some("T[b c]+U[a]")),
            ("T[@a]+[@a]", Some("T[@[b c]]+[@[b c]]")),
            ("T[[#Headers],[a]:[x]]", Some("T[[#Headers],[b c]:[x]]")),
            ("T[ [#Data] , [x]:[a] ]", Some("T[ [#Data] , [x]:[b c] ]")),
            (r#""T[a]"&'T[a]'!A1&T[#All]"#, None),
            ("[1]Sheet!A1+Book.xlsx!T[a]", None),
            ("[1]Sheet!A1*T[a]", Some("[1]Sheet!A1*T[b c]")),
            ("é+T[a", None),
            ("SUM(T[é])+T[a]", Some("SUM(T[é])+T[b c]")),
        ] {
            assert_eq!(of(f).as_deref(), to, "{f}");
        }
    }
}
