//! Editing conditional formatting, data validation and tables: each change is one undo step.
//!
//! Rules live in the sheet's markup, so changing one records the sheet. A new rule's format
//! goes into the style sheet's differential formats first. A table is a part of its own,
//! related from its sheet, so making one records the new part, the sheet's relationships and
//! the sheet; renaming one records its part and every formula that names it.

use office_core::model::{CellRef, Kind, Origin, Range, Value};
use office_core::opc::content_types::types;
use office_core::opc::names::rels_part;
use office_core::opc::Package;
use office_core::xml::{ns, Element, XmlDoc};
use serde::Serialize;

use super::commands::{rewrite_formula_nodes, set_formula_markup};
use super::{CStep, SheetsView};
use crate::rules::{self, RuleSpec, RuleView, ValidationSpec};
use crate::tables;

/// A table's part's media type.
pub(crate) const TABLE_TYPE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.table+xml";
const PIVOT_TYPE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.pivotCacheDefinition+xml";

/// A table, as the inspector shows it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TableView {
    pub name: String,
    pub range: String,
}

/// Puts a part back as `bytes`: none removes it, and a part the package hasn't got is added.
pub(crate) fn put_part(pkg: &mut Package, name: &str, bytes: &[u8]) {
    if bytes.is_empty() {
        pkg.remove(name);
    } else if pkg.has(name) {
        let _ = pkg.replace(name, bytes.to_vec());
    } else {
        let media = if name.ends_with(".rels") {
            types::RELS
        } else if name.starts_with("xl/tables/") {
            TABLE_TYPE
        } else if name.starts_with("xl/worksheets/") {
            types::XLSX_SHEET
        } else {
            types::XML
        };
        pkg.put(name, bytes.to_vec(), media);
    }
}

pub(super) fn new_worksheet() -> Element {
    let mut ws = Element::new(ns::X, "worksheet");
    ws.declare(None, ns::X);
    ws.declare(Some("r"), ns::R);
    ws.push(Element::new(ns::X, "sheetData"));
    ws
}

/// Whether two table or column names are the same name: case doesn't count, in any script.
fn same_name(a: &str, b: &str) -> bool {
    a.to_uppercase() == b.to_uppercase()
}

/// A table name Excel takes: a letter, `_` or `\` first, then letters, digits, `_` and `.`,
/// and nothing that reads as a cell (`A1`, `R1C1`, `R`, `C`).
pub fn valid_table_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else { return false };
    if !(first.is_alphabetic() || first == '_' || first == '\\') || name.chars().count() > 255 {
        return false;
    }
    if !chars.all(|c| c.is_alphanumeric() || c == '_' || c == '.') {
        return false;
    }
    let upper = name.to_ascii_uppercase();
    if upper == "R" || upper == "C" || CellRef::parse(name).is_some() {
        return false;
    }
    // R1C1-style names: R, digits, C, digits (either number may be missing).
    let rc = upper.strip_prefix('R').map(|s| s.trim_start_matches(|c: char| c.is_ascii_digit())).and_then(|s| s.strip_prefix('C'));
    !rc.is_some_and(|s| s.chars().all(|c| c.is_ascii_digit()))
}

impl SheetsView {
    pub(super) fn editable_rules(&self) -> Result<(), String> {
        if self.kind == Kind::Csv {
            return Err("CSV files hold only cells. Save as an Excel workbook first.".into());
        }
        Ok(())
    }

    /// Changes a sheet's markup through `f`, as one step. Nothing is recorded if `f` refuses.
    pub(super) fn change_rules(&mut self, sheet: usize, f: impl FnOnce(&mut Element) -> Result<(), &'static str>) -> Result<(), String> {
        self.editable_rules()?;
        let Some(s) = self.sheets().get(sheet) else { return Err("That sheet is gone".into()) };
        let before_origin = s.origin.clone();
        let size = s.size;
        let old = before_origin.get();
        let mut root = old.cloned().unwrap_or_else(new_worksheet);
        f(&mut root)?;
        if old == Some(&root) {
            return Ok(());
        }
        let before_sel = self.sel;
        let after_origin = Origin::new(root);
        self.sheets_mut()[sheet].origin = after_origin.clone();
        self.changed(Some(sheet));
        self.record(vec![CStep::SheetMeta { sheet, before_origin, after_origin, before_size: size, after_size: size }], before_sel);
        Ok(())
    }

    /// A sheet's conditional formatting rules, highest priority first.
    pub fn conditional_rules(&self, sheet: usize) -> Vec<RuleView> {
        rules::conditional_rules(&self.doc, sheet)
    }

    /// Adds a conditional formatting rule (`id: None`) or changes rule `id`.
    pub fn set_conditional(&mut self, sheet: usize, id: Option<&str>, spec: &RuleSpec) -> Result<(), String> {
        self.editable_rules()?;
        let dxf = rules::rule_dxf(spec).map(|d| crate::excel_mut(&mut self.doc).styles.add_dxf(&d));
        self.change_rules(sheet, |root| rules::set_rule(root, id, spec, dxf))
    }

    pub fn delete_conditional(&mut self, sheet: usize, id: &str) -> Result<(), String> {
        self.change_rules(sheet, |root| rules::remove_rule(root, id).map(|_| ()).ok_or("That rule is gone"))
    }

    /// The data validation on the cell at `at`, as the inspector shows it.
    pub fn validation_spec(&self, sheet: usize, at: CellRef) -> Option<ValidationSpec> {
        let system = crate::excel(&self.doc).map(|x| x.date_system).unwrap_or_default();
        crate::validation::at(&self.doc, sheet, at).map(|v| v.spec(system))
    }

    /// Gives the cells of `range` the validation `spec` says (kind `any` with no message clears it).
    pub fn set_validation(&mut self, sheet: usize, range: Range, spec: &ValidationSpec) -> Result<(), String> {
        let system = crate::excel(&self.doc).map(|x| x.date_system).unwrap_or_default();
        self.change_rules(sheet, |root| rules::set_validation(root, range, spec, system))
    }

    pub fn clear_validation(&mut self, sheet: usize, range: Range) -> Result<(), String> {
        self.change_rules(sheet, |root| {
            rules::clear_validation(root, range);
            Ok(())
        })
    }

    /// The table the cell at `at` is in.
    pub fn table_at(&self, sheet: usize, at: CellRef) -> Option<TableView> {
        let pkg = self.doc.package.as_ref()?;
        let s = self.sheets().get(sheet)?;
        tables::parts(pkg, s).into_iter().find_map(|(_, part)| {
            let xml = pkg.xml_shared(&part).ok()?;
            let range = tables::range(&xml.root).filter(|r| r.contains(at))?;
            Some(TableView { name: xml.root.attr("displayName")?.to_string(), range: range.to_string() })
        })
    }

    /// The block of filled cells around `at`, as Excel picks it for a table: cells touching,
    /// even at a corner, count as one block.
    pub(super) fn current_region(&self, sheet: usize, at: CellRef) -> Range {
        let mut r = Range { start: at, end: at };
        let Some(s) = self.sheets().get(sheet) else { return r };
        let filled = |row: u32, col: u32| !s.value(CellRef::new(row, col)).is_empty();
        let row_has =
            |row: u32, r: &Range| (r.start.col.saturating_sub(1)..=(r.end.col + 1).min(crate::MAX_COLS - 1)).any(|c| filled(row, c));
        let col_has =
            |col: u32, r: &Range| (r.start.row.saturating_sub(1)..=(r.end.row + 1).min(crate::MAX_ROWS - 1)).any(|row| filled(row, col));
        loop {
            let before = r;
            while r.end.row + 1 < crate::MAX_ROWS && row_has(r.end.row + 1, &r) {
                r.end.row += 1;
            }
            while r.start.row > 0 && row_has(r.start.row - 1, &r) {
                r.start.row -= 1;
            }
            while r.end.col + 1 < crate::MAX_COLS && col_has(r.end.col + 1, &r) {
                r.end.col += 1;
            }
            while r.start.col > 0 && col_has(r.start.col - 1, &r) {
                r.start.col -= 1;
            }
            if r == before {
                return r;
            }
        }
    }

    /// Every table's name in the workbook and the defined names, which a new table name can't be.
    fn names_in_use(&self) -> Vec<String> {
        let mut out: Vec<String> = crate::names(&self.doc).iter().map(|n| n.name.to_lowercase()).collect();
        if let Some(pkg) = &self.doc.package {
            for s in self.sheets() {
                for (_, part) in tables::parts(pkg, s) {
                    if let Ok(xml) = pkg.xml_shared(&part) {
                        for k in ["name", "displayName"] {
                            out.extend(xml.root.attr(k).map(str::to_lowercase));
                        }
                    }
                }
            }
        }
        out
    }

    /// Makes the selected cells a table, with their first row as its headers. A single cell
    /// stands for the block of filled cells around it. Returns the table's name.
    pub fn create_table(&mut self, sheet: usize, range: Range) -> Result<String, String> {
        self.editable_rules()?;
        let mut range = if range.start == range.end { self.current_region(sheet, range.start) } else { range };
        if range.rows() == 1 {
            range.end.row = (range.end.row + 1).min(crate::MAX_ROWS - 1);
        }
        if range.rows() < 2 {
            return Err("A table needs a header row and a row under it".into());
        }
        let Some(s) = self.sheets().get(sheet) else { return Err("That sheet is gone".into()) };
        let overlaps = |a: &Range, b: &Range| {
            a.start.row <= b.end.row && b.start.row <= a.end.row && a.start.col <= b.end.col && b.start.col <= a.end.col
        };
        if s.merges.iter().any(|m| overlaps(m, &range)) {
            return Err("A table can't have merged cells. Unmerge them first.".into());
        }
        let Some(pkg) = &self.doc.package else { return Err("This workbook can't hold tables".into()) };
        for (_, part) in tables::parts(pkg, s) {
            if pkg.xml_shared(&part).ok().and_then(|x| tables::range(&x.root)).is_some_and(|t| overlaps(&t, &range)) {
                return Err("Those cells overlap a table".into());
            }
        }
        // Headers: each column's first cell as text, unique, with a name for each blank one.
        let mut columns: Vec<String> = Vec::new();
        for (i, col) in (range.start.col..=range.end.col).enumerate() {
            let shown = crate::display(&self.doc, sheet, CellRef::new(range.start.row, col)).replace(['\r', '\n'], " ");
            let base = if shown.trim().is_empty() { format!("Column{}", i + 1) } else { shown.trim().to_string() };
            let mut name = base.clone();
            let mut n = 2;
            while columns.iter().any(|c| same_name(c, &name)) {
                name = format!("{base}{n}");
                n += 1;
            }
            columns.push(name);
        }
        let taken = self.names_in_use();
        let name = (1..).map(|n| format!("Table{n}")).find(|n| !taken.contains(&n.to_lowercase())).unwrap();
        let pkg = self.doc.package.as_mut().unwrap();
        let id = pkg
            .part_names()
            .filter(|p| pkg.content_type(p) == Some(TABLE_TYPE))
            .filter_map(|p| pkg.xml_shared(p).ok()?.root.attr("id")?.parse::<u32>().ok())
            .max()
            .unwrap_or(0)
            + 1;
        let sel = self.sel;
        let before = self.sheets()[sheet].clone();
        let mut steps = Vec::new();
        let pkg = self.doc.package.as_mut().unwrap();
        // A sheet made in Writan has no part yet; the table's relationship needs one.
        let sheet_part = match before.part.clone().filter(|p| pkg.has(p)) {
            Some(p) => p,
            None => {
                let p = pkg.unused_name("xl/worksheets/sheet{}.xml");
                let bytes = XmlDoc::new(new_worksheet()).to_bytes();
                put_part(pkg, &p, &bytes);
                steps.push(CStep::Part { name: p.clone(), before: Vec::new(), after: bytes });
                p
            }
        };
        let table_part = pkg.unused_name("xl/tables/table{}.xml");
        let rels_name = rels_part(&sheet_part);
        let rels_before = pkg.part(&rels_name).map(<[u8]>::to_vec).unwrap_or_default();
        let mut table = Element::new(ns::X, "table");
        table.declare(None, ns::X);
        let x = |local: &str| Element::new(ns::X, local);
        let reference = range.to_string();
        table.set_attr("", "id", id.to_string());
        table.set_attr("", "name", &name);
        table.set_attr("", "displayName", &name);
        table.set_attr("", "ref", &reference);
        table.set_attr("", "totalsRowShown", "0");
        table.push(x("autoFilter").with_attr("", "ref", &reference));
        let mut list = x("tableColumns").with_attr("", "count", columns.len().to_string());
        for (i, c) in columns.iter().enumerate() {
            list.push(x("tableColumn").with_attr("", "id", (i + 1).to_string()).with_attr("", "name", c));
        }
        table.push(list);
        table.push(
            x("tableStyleInfo")
                .with_attr("", "name", "TableStyleMedium2")
                .with_attr("", "showFirstColumn", "0")
                .with_attr("", "showLastColumn", "0")
                .with_attr("", "showRowStripes", "1")
                .with_attr("", "showColumnStripes", "0"),
        );
        let table_bytes = XmlDoc::new(table).to_bytes();
        put_part(pkg, &table_part, &table_bytes);
        let rid = pkg.relate(&sheet_part, "table", &table_part).map_err(|e| e.to_string())?;
        let rels_after = pkg.part(&rels_name).map(<[u8]>::to_vec).unwrap_or_default();
        steps.push(CStep::Part { name: rels_name, before: rels_before, after: rels_after });
        steps.push(CStep::Part { name: table_part, before: Vec::new(), after: table_bytes });
        // The sheet: its part, its list of tables and the header cells, which Excel needs to
        // hold the column names exactly.
        let header = Range { start: range.start, end: CellRef::new(range.start.row, range.end.col) };
        // Shared formulas whose leader is a header cell keep working: each follower gets its text.
        let followers = super::commands::move_formula_edits(&before, Some(header), None);
        {
            let s = &mut self.sheets_mut()[sheet];
            s.part = Some(sheet_part);
            for (at, formula) in followers {
                let cell = s.cell_mut(at);
                cell.formula = Some(Box::new(formula));
                super::commands::drop_formula_markup(&mut cell.origin);
            }
            let mut root = s.origin.get().cloned().unwrap_or_else(new_worksheet);
            let mut parts = root.child(ns::X, "tableParts").cloned().unwrap_or_else(|| x("tableParts"));
            parts.push(x("tablePart").with_attr(ns::R, "id", rid));
            let n = parts.children_named(ns::X, "tablePart").count();
            parts.set_attr("", "count", n.to_string());
            root.remove_children(ns::X, "tableParts");
            root.place(parts, &[&["tableParts"], &["extLst"]]);
            s.origin = Origin::new(root);
            for (col, name) in (range.start.col..).zip(&columns) {
                let at = CellRef::new(range.start.row, col);
                // Already the name, and not a shared formula's follower, whose markup has to go.
                let shared = |c: &office_core::model::SheetCell| c.origin.get().is_some_and(|o| o.child(ns::X, "f").is_some());
                if s.cell(at).is_some_and(|c| c.formula.is_none() && !shared(c) && c.value == Value::Text(name.as_str().into())) {
                    continue;
                }
                let cell = s.cell_mut(at);
                cell.value = Value::Text(name.as_str().into());
                cell.formula = None;
                super::commands::drop_formula_markup(&mut cell.origin);
            }
        }
        let after = self.sheets()[sheet].clone();
        steps.push(CStep::Sheet { sheet, before: Box::new(before), after: Box::new(after), shift: None, moved: Some(Vec::new()) });
        self.changed(Some(sheet));
        self.record(steps, sel);
        Ok(name)
    }

    /// Renames table `old` to `new`, and every formula that names it.
    pub fn rename_table(&mut self, old: &str, new: &str) -> Result<(), String> {
        self.editable_rules()?;
        let new = new.trim();
        if new == old {
            return Ok(());
        }
        if !valid_table_name(new) {
            return Err("A table name starts with a letter and has only letters, digits, _ and periods".into());
        }
        if !same_name(new, old) && self.names_in_use().contains(&new.to_lowercase()) {
            return Err("Another table or name is called that".into());
        }
        let Some(pkg) = &self.doc.package else { return Err("That table is gone".into()) };
        let found = self
            .sheets()
            .iter()
            .flat_map(|s| tables::parts(pkg, s))
            .any(|(_, part)| pkg.xml_shared(&part).is_ok_and(|x| x.root.attr("displayName").is_some_and(|n| same_name(n, old))));
        if !found {
            return Err("That table is gone".into());
        }
        let (old, new) = (old.to_string(), new.to_string());
        self.change_book_with_steps(Vec::new(), |v| {
            let rewrite = |f: &str| crate::formula::rename_table(f, &old, &new);
            for s in v.sheets_mut() {
                for row in &mut s.rows {
                    for cell in &mut row.cells {
                        if let Some(next) = cell.formula.as_deref().and_then(|f| rewrite(f)) {
                            set_formula_markup(&mut cell.origin, &next);
                            cell.formula = Some(Box::new(next));
                        }
                    }
                }
                for chart in &mut s.charts {
                    for series in &mut chart.series {
                        for f in [series.name_ref.as_mut(), series.categories.as_mut(), Some(&mut series.values)].into_iter().flatten() {
                            if let Some(next) = rewrite(f) {
                                *f = next;
                            }
                        }
                    }
                }
                if let Some(root) = s.origin.get() {
                    let mut root = root.clone();
                    const XM: &str = "http://schemas.microsoft.com/office/excel/2006/main";
                    let mut changed = false;
                    for e in
                        root.elements_mut().filter(|e| matches!(e.local.as_str(), "conditionalFormatting" | "dataValidations" | "extLst"))
                    {
                        changed |= rewrite_formula_nodes(e, &rewrite, |n| {
                            n.is(XM, "f") || ["formula", "formula1", "formula2"].iter().any(|name| n.is(ns::X, name))
                        });
                    }
                    if changed {
                        s.origin = Origin::new(root);
                    }
                }
            }
            let mut steps = rename_table_parts(&mut v.doc, &old, &new);
            steps.extend(v.rewrite_names(|_, f| rewrite(f).unwrap_or_else(|| f.to_string())));
            steps
        });
        Ok(())
    }
}

/// The table's own name, other tables' formulas that name it, and pivot tables made from it.
fn rename_table_parts(doc: &mut office_core::model::Document, old: &str, new: &str) -> Vec<CStep> {
    let Some(pkg) = &mut doc.package else { return Vec::new() };
    let names: Vec<String> = pkg.part_names().map(str::to_string).collect();
    let mut steps = Vec::new();
    for name in names {
        let media = pkg.content_type(&name);
        if !matches!(media, Some(TABLE_TYPE | PIVOT_TYPE)) {
            continue;
        }
        let Ok(mut xml) = pkg.xml(&name) else { continue };
        let mut changed = false;
        if media == Some(TABLE_TYPE) {
            if xml.root.attr("displayName").is_some_and(|n| same_name(n, old)) {
                xml.root.set_attr("", "displayName", new);
                xml.root.set_attr("", "name", new);
                changed = true;
            }
            changed |= rewrite_formula_nodes(&mut xml.root, &|f| crate::formula::rename_table(f, old, new), |e| {
                e.is(ns::X, "calculatedColumnFormula") || e.is(ns::X, "totalsRowFormula")
            });
        } else if let Some(source) = xml.root.child_mut(ns::X, "cacheSource").and_then(|c| c.child_mut(ns::X, "worksheetSource")) {
            if source.attr("name").is_some_and(|n| same_name(n, old)) {
                source.set_attr("", "name", new);
                changed = true;
            }
        }
        if !changed {
            continue;
        }
        let after = xml.to_bytes();
        if let Ok(before) = pkg.part(&name).map(<[u8]>::to_vec) {
            put_part(pkg, &name, &after);
            steps.push(CStep::Part { name, before, after });
        }
    }
    steps
}

#[cfg(test)]
mod tests {
    use office_core::model::{CellRef, Kind, Range};
    use office_core::opc::Package;
    use office_engine::display::Item;
    use office_engine::measure::FixedMeasurer;

    use super::*;

    fn at(s: &str) -> CellRef {
        CellRef::parse(s).unwrap()
    }

    fn range(s: &str) -> Range {
        Range::parse(s).unwrap()
    }

    fn part(bytes: &[u8], name: &str) -> String {
        String::from_utf8(Package::read(bytes).unwrap().part(name).unwrap().to_vec()).unwrap()
    }

    /// Fills of the cells in column A, rows 1 to `rows`, as drawn.
    fn fills(v: &mut SheetsView, rows: u32) -> Vec<Option<String>> {
        let mut host = FixedMeasurer::default();
        let p = v.paint(&mut host, 0, 0, rows, 0, 2);
        let grid = v.grid(0).clone();
        (0..rows)
            .map(|row| {
                p.items.iter().find_map(|i| match i {
                    Item::Rect { x, y, fill: Some(f), .. } if (*x - grid.x(0)).abs() < 0.5 && (*y - grid.y(row)).abs() < 0.5 => {
                        Some(f.clone())
                    }
                    _ => None,
                })
            })
            .collect()
    }

    fn numbers() -> SheetsView {
        let mut v = SheetsView::blank(Kind::Sheets);
        for (i, n) in [1, 5, 2, 8].iter().enumerate() {
            v.set_input(0, CellRef::new(i as u32, 0), &n.to_string());
        }
        v
    }

    #[test]
    fn conditional_rules_are_added_changed_and_deleted_and_saved_for_excel() {
        let mut v = numbers();
        let spec = RuleSpec {
            range: "A1:A4".into(),
            kind: "cellIs".into(),
            operator: "greaterThan".into(),
            value1: "4".into(),
            fill: Some("FFC7CE".into()),
            color: Some("9C0006".into()),
            ..Default::default()
        };
        v.set_conditional(0, None, &spec).unwrap();
        let red = Some("#ffc7ce".to_string());
        assert_eq!(fills(&mut v, 4), vec![None, red.clone(), None, red.clone()]);
        let bytes = v.save().unwrap();
        let sheet = part(&bytes, "xl/worksheets/sheet1.xml");
        assert!(
            sheet.contains(r#"<conditionalFormatting sqref="A1:A4"><cfRule type="cellIs" dxfId="0" priority="1" operator="greaterThan"><formula>4</formula></cfRule></conditionalFormatting>"#),
            "{sheet}"
        );
        let styles = part(&bytes, "xl/styles.xml");
        assert!(styles.contains(r#"<dxfs count="1"><dxf><font><color rgb="FF9C0006"/></font><fill><patternFill><bgColor rgb="FFFFC7CE"/></patternFill></fill></dxf></dxfs>"#), "{styles}");

        let mut back = SheetsView::open(&bytes, "rules.xlsx").unwrap();
        let rules = back.conditional_rules(0);
        assert_eq!(rules.len(), 1);
        assert!(rules[0].editable);
        assert_eq!(rules[0].spec, spec);
        // A second rule comes first; changing the first keeps its place.
        let top = RuleSpec { range: "A1:A4".into(), kind: "top10".into(), rank: 1, bold: true, ..Default::default() };
        back.set_conditional(0, None, &top).unwrap();
        let ids: Vec<_> = back.conditional_rules(0).into_iter().map(|r| (r.id, r.spec.kind)).collect();
        assert_eq!(ids, vec![("m1".to_string(), "top10".to_string()), ("m0".into(), "cellIs".into())]);
        back.set_conditional(0, Some("m0"), &RuleSpec { value1: "1".into(), ..spec.clone() }).unwrap();
        assert_eq!(fills(&mut back, 4), vec![None, red.clone(), red.clone(), red.clone()]);
        let rules = back.conditional_rules(0);
        assert_eq!((rules[1].id.as_str(), rules[1].spec.value1.as_str()), ("m0", "1"));
        // Moving it to other cells gives it a container of its own.
        back.set_conditional(0, Some("m0"), &RuleSpec { range: "A3:A4".into(), ..spec.clone() }).unwrap();
        assert_eq!(fills(&mut back, 4), vec![None, None, None, red.clone()]);
        back.delete_conditional(0, "m0").unwrap();
        back.delete_conditional(0, "m0").unwrap();
        assert!(back.conditional_rules(0).is_empty());
        assert!(!part(&back.save().unwrap(), "xl/worksheets/sheet1.xml").contains("conditionalFormatting"));
        back.undo();
        assert_eq!(back.conditional_rules(0).len(), 1);
        assert!(back.set_conditional(0, None, &RuleSpec { range: "nope".into(), ..spec.clone() }).is_err());
        assert!(back.set_conditional(0, None, &RuleSpec { value1: String::new(), ..spec }).is_err());
    }

    #[test]
    fn scales_bars_and_text_rules_save_as_excel_writes_them() {
        let mut v = numbers();
        let rule = |kind: &str| RuleSpec { range: "A1:A4".into(), kind: kind.into(), ..Default::default() };
        v.set_conditional(0, None, &RuleSpec { colors: vec!["F8696B".into(), "63BE7B".into()], ..rule("colorScale") }).unwrap();
        v.set_conditional(0, None, &RuleSpec { colors: vec!["638EC6".into()], ..rule("dataBar") }).unwrap();
        v.set_conditional(0, None, &RuleSpec { text: "a\"b".into(), fill: Some("FFEB9C".into()), ..rule("containsText") }).unwrap();
        let sheet = part(&v.save().unwrap(), "xl/worksheets/sheet1.xml");
        assert!(sheet.contains(r#"<cfRule type="colorScale" priority="3"><colorScale><cfvo type="min"/><cfvo type="max"/><color rgb="FFF8696B"/><color rgb="FF63BE7B"/></colorScale></cfRule>"#), "{sheet}");
        assert!(sheet.contains(r#"<cfRule type="dataBar" priority="2"><dataBar><cfvo type="min"/><cfvo type="max"/><color rgb="FF638EC6"/></dataBar></cfRule>"#), "{sheet}");
        assert!(sheet.contains(r#"operator="containsText" text="a&quot;b"><formula>NOT(ISERROR(SEARCH("a""b",A1)))</formula>"#), "{sheet}");
        // A new color for a scale keeps its thresholds.
        let mut root = v.sheets()[0].origin.get().unwrap().clone();
        let scale = root.descendant(ns::X, "colorScale").unwrap().clone();
        let mut custom = scale.clone();
        custom.elements_mut().next().unwrap().set_attr("", "type", "num");
        custom.elements_mut().next().unwrap().set_attr("", "val", "2");
        let cf = root.elements_mut().find(|e| e.local == "conditionalFormatting").unwrap();
        *cf.elements_mut().next().unwrap().elements_mut().next().unwrap() = custom;
        v.sheets_mut()[0].origin = office_core::model::Origin::new(root);
        let id = v.conditional_rules(0).into_iter().find(|r| r.spec.kind == "colorScale").unwrap();
        v.set_conditional(0, Some(&id.id), &RuleSpec { colors: vec!["000000".into(), "FFFFFF".into()], ..id.spec }).unwrap();
        let sheet = part(&v.save().unwrap(), "xl/worksheets/sheet1.xml");
        assert!(sheet.contains(r#"<colorScale><cfvo type="num" val="2"/><cfvo type="max"/><color rgb="FF000000"/>"#), "{sheet}");
        let kinds: Vec<_> = v.conditional_rules(0).into_iter().map(|r| (r.spec.kind, r.spec.colors, r.spec.text)).collect();
        assert_eq!(kinds[0], ("containsText".to_string(), vec![], "a\"b".to_string()));
        assert_eq!(kinds[2].1, vec!["000000".to_string(), "FFFFFF".into()]);
    }

    #[test]
    fn deleting_a_data_bar_takes_its_2010_twin() {
        use crate::conditional::tests::{book, n, row};
        let rules = r#"<conditionalFormatting sqref="A1:A2"><cfRule type="dataBar" priority="1"><dataBar><cfvo type="min"/><cfvo type="max"/><color rgb="FF638EC6"/></dataBar><extLst><ext uri="{B025F937-C7B1-47D3-B67F-A62EFF666E3E}" xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main"><x14:id>{1}</x14:id></ext></extLst></cfRule></conditionalFormatting><conditionalFormatting sqref="A1"><cfRule type="iconSet" priority="2"><iconSet><cfvo type="percent" val="0"/><cfvo type="percent" val="33"/><cfvo type="percent" val="67"/></iconSet></cfRule></conditionalFormatting><extLst><ext uri="{78C0D931-6437-407d-A8EE-F0AAD7539E65}" xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main" xmlns:xm="http://schemas.microsoft.com/office/excel/2006/main"><x14:conditionalFormattings><x14:conditionalFormatting><x14:cfRule type="dataBar" id="{1}"><x14:dataBar minLength="0" maxLength="100"><x14:cfvo type="autoMin"/><x14:cfvo type="autoMax"/></x14:dataBar></x14:cfRule><xm:sqref>A1:A2</xm:sqref></x14:conditionalFormatting></x14:conditionalFormattings></ext></extLst>"#;
        let doc = book(&(row(1, &[n("A1", 1.0)]) + &row(2, &[n("A2", 2.0)])), rules, "", "");
        let bytes = office_core::Compiler::new().with_layer(crate::Sheets).write(&doc, Kind::Sheets).unwrap();
        let mut v = SheetsView::open(&bytes, "bars.xlsx").unwrap();
        let listed: Vec<_> = v.conditional_rules(0).into_iter().map(|r| (r.id, r.spec.kind, r.editable)).collect();
        assert_eq!(listed, vec![("m0".to_string(), "dataBar".to_string(), true), ("m1".into(), "iconSet".into(), false)]);
        // A new color keeps the bar's 2010 settings.
        let bar = v.conditional_rules(0).remove(0).spec;
        v.set_conditional(0, Some("m0"), &RuleSpec { colors: vec!["FF0000".into()], ..bar }).unwrap();
        let sheet = part(&v.save().unwrap(), "xl/worksheets/sheet1.xml");
        assert!(
            sheet.contains(r#"<color rgb="FFFF0000"/>"#) && sheet.contains(r#"<x14:dataBar minLength="0" maxLength="100">"#),
            "{sheet}"
        );
        v.delete_conditional(0, "m0").unwrap();
        let sheet = part(&v.save().unwrap(), "xl/worksheets/sheet1.xml");
        assert!(!sheet.contains("dataBar") && !sheet.contains("extLst"), "{sheet}");
        assert!(sheet.contains("iconSet"), "{sheet}");
    }

    #[test]
    fn validation_is_set_cleared_and_saved_for_excel() {
        let mut v = numbers();
        let list = ValidationSpec {
            kind: "list".into(),
            value1: "Yes, No".into(),
            allow_blank: true,
            dropdown: true,
            show_error: true,
            error_style: "stop".into(),
            ..Default::default()
        };
        v.set_validation(0, range("B1:B5"), &list).unwrap();
        let info = v.cell_info(0, at("B3"));
        assert_eq!(info.validation.unwrap().list, Some(vec!["Yes".to_string(), "No".into()]));
        assert_eq!(info.validation_rule.as_ref().map(|r| (r.range.as_str(), r.value1.as_str())), Some(("B1:B5", "Yes, No")));
        assert!(v.refusal(0, at("B3"), "Maybe").is_some());
        // A number rule on part of the list's cells takes them from it.
        let whole = ValidationSpec {
            kind: "whole".into(),
            operator: "between".into(),
            value1: "1".into(),
            value2: "10".into(),
            prompt: "1 to 10".into(),
            show_error: true,
            ..Default::default()
        };
        v.set_validation(0, range("B2:B3"), &whole).unwrap();
        assert!(v.refusal(0, at("B2"), "11").is_some());
        assert!(v.refusal(0, at("B2"), "7").is_none());
        let bytes = v.save().unwrap();
        let sheet = part(&bytes, "xl/worksheets/sheet1.xml");
        assert!(
            sheet.contains(r#"<dataValidations count="2"><dataValidation type="list" allowBlank="1" showErrorMessage="1" sqref="B1 B4:B5"><formula1>"Yes,No"</formula1></dataValidation><dataValidation type="whole" showInputMessage="1" showErrorMessage="1" prompt="1 to 10" sqref="B2:B3"><formula1>1</formula1><formula2>10</formula2></dataValidation></dataValidations>"#),
            "{sheet}"
        );
        let mut back = SheetsView::open(&bytes, "valid.xlsx").unwrap();
        assert_eq!(back.validation_spec(0, at("B2")).unwrap().value2, "10");
        let date =
            ValidationSpec { kind: "date".into(), operator: "greaterThan".into(), value1: "2026-01-31".into(), ..Default::default() };
        back.set_validation(0, range("C1"), &date).unwrap();
        assert_eq!(back.validation_spec(0, at("C1")).unwrap().value1, "2026-01-31");
        assert!(back.set_validation(0, range("C1"), &ValidationSpec { value1: "soon".into(), ..date }).is_err());
        back.clear_validation(0, range("A1:C5")).unwrap();
        assert!(!part(&back.save().unwrap(), "xl/worksheets/sheet1.xml").contains("dataValidation"));
        back.undo();
        assert!(back.validation_spec(0, at("C1")).is_some());
        let long = ValidationSpec { kind: "list".into(), value1: vec!["choice"; 40].join(","), ..Default::default() };
        assert!(back.set_validation(0, range("D1"), &long).is_err());
    }

    #[test]
    fn clearing_the_first_cell_keeps_the_rest_comparing_to_their_own_row() {
        let mut v = numbers();
        for (cell, n) in [("B1", "5"), ("B2", "5"), ("B3", "5")] {
            v.set_input(0, at(cell), n);
        }
        let more = ValidationSpec {
            kind: "decimal".into(),
            operator: "greaterThan".into(),
            value1: "=A1".into(),
            show_error: true,
            ..Default::default()
        };
        v.set_validation(0, range("B1:B3"), &more).unwrap();
        // A2 holds 5: 6 fits in B2, 4 doesn't.
        assert!(v.refusal(0, at("B2"), "4").is_some());
        v.clear_validation(0, range("B1")).unwrap();
        assert_eq!(v.validation_spec(0, at("B2")).map(|s| (s.range, s.value1)), Some(("B2:B3".into(), "=A2".into())));
        assert!(v.refusal(0, at("B2"), "4").is_some());
        assert!(v.refusal(0, at("B2"), "6").is_none());
    }

    #[test]
    fn a_range_becomes_a_table_that_formulas_use_and_saves_for_excel() {
        let mut v = SheetsView::blank(Kind::Sheets);
        for (cell, text) in [("A1", "Name"), ("B1", "Amount"), ("A2", "Pens"), ("B2", "3"), ("A3", "Ink"), ("B3", "4"), ("C1", "=1+1")] {
            v.set_input(0, at(cell), text);
        }
        // One cell stands for the block around it. The formula header becomes text.
        assert_eq!(v.create_table(0, range("A2")).unwrap(), "Table1");
        assert_eq!(v.cell_info(0, at("B3")).table, Some(TableView { name: "Table1".into(), range: "A1:C3".into() }));
        assert_eq!(v.cell_info(0, at("C1")).input, "2");
        assert!(v.create_table(0, range("B2:D4")).is_err(), "tables can't overlap");
        v.set_input(0, at("E1"), "=SUM(Table1[Amount])");
        assert_eq!(v.cell_info(0, at("E1")).display, "7");
        let bytes = v.save().unwrap();
        let table = part(&bytes, "xl/tables/table1.xml");
        assert!(
            table.contains(r#"<table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" id="1" name="Table1" displayName="Table1" ref="A1:C3" totalsRowShown="0"><autoFilter ref="A1:C3"/><tableColumns count="3"><tableColumn id="1" name="Name"/><tableColumn id="2" name="Amount"/><tableColumn id="3" name="2"/></tableColumns><tableStyleInfo name="TableStyleMedium2""#),
            "{table}"
        );
        assert_eq!(Package::read(&bytes).unwrap().content_type("xl/tables/table1.xml"), Some(TABLE_TYPE));
        assert!(part(&bytes, "xl/worksheets/_rels/sheet1.xml.rels").contains(r#"relationships/table" Target="../tables/table1.xml""#));
        let sheet = part(&bytes, "xl/worksheets/sheet1.xml");
        assert!(sheet.contains(r#"<tableParts count="1"><tablePart r:id="rId1"/></tableParts></worksheet>"#), "{sheet}");

        let mut back = SheetsView::open(&bytes, "table.xlsx").unwrap();
        assert_eq!(back.cell_info(0, at("E1")).display, "7");
        assert!(back.rename_table("Table1", "1st").is_err());
        assert!(back.rename_table("Table1", "A1").is_err());
        back.rename_table("Table1", "Sales").unwrap();
        assert_eq!(back.cell_info(0, at("E1")).input, "=SUM(Sales[Amount])");
        back.set_input(0, at("B2"), "10");
        assert_eq!(back.cell_info(0, at("E1")).display, "14");
        let renamed = back.save().unwrap();
        assert!(part(&renamed, "xl/tables/table1.xml").contains(r#"name="Sales" displayName="Sales""#));
        assert_eq!(SheetsView::open(&renamed, "table.xlsx").unwrap().cell_info(0, at("E1")).display, "14");
        back.undo();
        back.undo();
        assert_eq!(back.cell_info(0, at("E1")).input, "=SUM(Table1[Amount])");
        // A second table gets the next name and id.
        back.set_input(0, at("G1"), "Item");
        back.set_input(0, at("G2"), "x");
        assert_eq!(back.create_table(0, range("G1:G2")).unwrap(), "Table2");
        assert!(part(&back.save().unwrap(), "xl/tables/table2.xml").contains(r#"id="2" name="Table2""#));
    }

    #[test]
    fn a_header_that_leads_a_shared_formula_leaves_its_followers_working() {
        use crate::conditional::tests::book;
        let cells = r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><f t="shared" si="0" ref="B1:B3">A1+1</f><v>2</v></c></row><row r="2"><c r="A2"><v>10</v></c><c r="B2"><f t="shared" si="0"/><v>11</v></c></row><row r="3"><c r="A3"><v>20</v></c><c r="B3"><f t="shared" si="0"/><v>21</v></c></row>"#;
        let doc = book(cells, "", "", "");
        let bytes = office_core::Compiler::new().with_layer(crate::Sheets).write(&doc, Kind::Sheets).unwrap();
        let mut v = SheetsView::open(&bytes, "shared.xlsx").unwrap();
        assert_eq!(v.cell_info(0, at("B3")).input, "=A3+1");
        v.create_table(0, range("A1:B3")).unwrap();
        let mut back = SheetsView::open(&v.save().unwrap(), "shared.xlsx").unwrap();
        assert_eq!(back.cell_info(0, at("B3")).input, "=A3+1");
        back.set_input(0, at("A3"), "30");
        assert_eq!(back.cell_info(0, at("B3")).display, "31");
    }

    #[test]
    fn a_table_on_a_new_sheet_saves_and_undoes() {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.add_sheet();
        v.set_input(1, at("A1"), "Region");
        v.set_input(1, at("A2"), "North");
        v.create_table(1, range("A1")).unwrap();
        v.set_input(0, at("A1"), "=COUNTA(Table1)");
        let bytes = v.save().unwrap();
        let back = SheetsView::open(&bytes, "two.xlsx").unwrap();
        assert_eq!(back.cell_info(1, at("A2")).table.map(|t| t.range).as_deref(), Some("A1:A2"));
        assert_eq!(back.cell_info(0, at("A1")).display, "1");
        v.undo();
        v.undo();
        let pkg = Package::read(&v.save().unwrap()).unwrap();
        assert!(!pkg.part_names().any(|p| p.starts_with("xl/tables/")));
        v.redo();
        assert!(v.cell_info(1, at("A1")).table.is_some());
    }

    #[test]
    fn table_names_excel_takes() {
        for ok in ["Sales", "_t", "\\x", "Q1.Sales", "Tbl_2", "RC1x"] {
            assert!(valid_table_name(ok), "{ok}");
        }
        for bad in ["", "1st", "A1", "R", "c", "R1C1", "RC", "has space", "a-b"] {
            assert!(!valid_table_name(bad), "{bad}");
        }
    }
}
