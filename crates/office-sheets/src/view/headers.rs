//! A table's columns are called what its header cells say, as in Excel, which offers to repair a file where the two
//! disagree. A change to a header cell, whatever made it, renames the column in the same step ([`SheetsView::name_columns`]),
//! with every formula that says its name.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

use office_core::formats::xlsx::{escape, unescape};
use office_core::model::{CellRef, Document, Kind, Origin, Range, Sheet, SheetCell, Value};
use office_core::xml::{ns, Element, Node, XmlDoc};

use super::commands::{cell_changes_values, is_table_formula, new_cell, rewrite_formula_nodes, rewrite_sheet_formulas, set_formula_markup};
use super::rules::{put_part, same_name, TABLE_TYPE};
use super::{CStep, SheetsView};
use crate::formula::rename_columns;
use crate::{tables, DefinedName};

/// The most characters Excel lets a column's name have.
const MAX_NAME: usize = 255;
/// Where what slicers pick from is.
pub(super) const SLICERS: &str = "xl/slicerCaches/";

/// The columns of a table that a change to its part calls something else.
#[derive(Clone, Debug)]
pub(super) struct Renamed {
    /// What the table is called: its two names, which are mostly the same.
    table: Vec<String>,
    id: Option<String>,
    range: Range,
    /// Where the table is on the other side of the history's entry being gone past, when that says.
    pub far: Option<Range>,
    /// From what to what.
    pub columns: Vec<(String, String)>,
}

impl Renamed {
    /// What the change from `before` to `after`, a table's part each, renames.
    pub fn of(before: &[u8], after: &[u8]) -> Option<Renamed> {
        if !has_columns(before) || !has_columns(after) {
            return None;
        }
        Renamed::between(&table(before)?, &table(after)?)
    }

    fn between(before: &Element, after: &Element) -> Option<Renamed> {
        let was: HashMap<String, String> = columns(before).filter_map(|c| Some((c.attr("id")?.to_string(), named(c)))).collect();
        let columns =
            columns(after).filter_map(|c| Some((was.get(c.attr("id")?)?.clone(), named(c)))).filter(|(old, new)| old != new).collect();
        let out =
            Renamed { table: called(before), id: before.attr("id").map(str::to_string), range: tables::range(after)?, far: None, columns };
        (!out.columns.is_empty()).then_some(out)
    }

    /// What a step renames.
    pub fn by(step: &CStep) -> Option<Renamed> {
        match step {
            CStep::Part { before, after, .. } => Renamed::of(before, after),
            _ => None,
        }
    }

    /// [`Self::by`], with the table's part.
    pub fn in_part(step: &CStep) -> Option<(String, Renamed)> {
        if let CStep::Part { name, .. } = step {
            Some((name.clone(), Renamed::by(step)?))
        } else {
            None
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

    /// Whether all a change to a cell does is have its formula say the new names.
    pub fn is_all(&self, old: Option<&SheetCell>, new: Option<&SheetCell>) -> bool {
        let text = |c: Option<&SheetCell>| c.and_then(|c| c.formula.as_deref().cloned());
        let style = |c: Option<&SheetCell>| c.and_then(|c| c.style);
        style(old) == style(new) && text(old).and_then(|f| self.formula(&f, true)).is_some_and(|f| Some(f) == text(new))
    }

    /// Has a cell's formula say the new names.
    pub fn cell(&self, cell: &mut SheetCell, inside: bool) {
        if let Some(f) = cell.formula.as_deref().and_then(|f| self.formula(f, inside)) {
            set_formula_markup(&mut cell.origin, &f);
            cell.formula = Some(Box::new(f));
        }
    }

    /// The same, for the table where it is now.
    pub fn at(self, range: Range) -> Renamed {
        Renamed { range, ..self }
    }

    /// The same, without what the entry it went past said once `used`.
    pub fn left(self, used: bool) -> Renamed {
        Renamed { far: self.far.filter(|_| !used), ..self }
    }

    /// With where an entry of the history that moves rows or columns says the table is on its other side: before it, when
    /// it's `done`. Moving the range alone doesn't bring back a first or last row that was deleted.
    pub fn past(self, steps: &[CStep], done: bool) -> Renamed {
        let far = steps.iter().find_map(|step| match step {
            CStep::Part { name, before, after } if !name.is_empty() => {
                let table = table(if done { before } else { after })?;
                tables::range(&table).filter(|_| table.attr("id") == self.id.as_deref())
            }
            _ => None,
        });
        Renamed { far, ..self }
    }

    pub fn range(&self) -> Range {
        self.range
    }

    /// The workbook's names, with its markup, that say the new names.
    pub fn names(&self, names: &(Vec<DefinedName>, Origin)) -> (Vec<DefinedName>, Origin) {
        let mut doc = Document::new(Kind::Sheets);
        doc.origin = names.1.clone();
        crate::excel_mut(&mut doc).names = names.0.clone();
        let mut v = SheetsView::scratch(doc, Kind::Sheets);
        v.rewrite_names(|_, f| self.formula(f, false).unwrap_or_else(|| f.to_string()));
        (crate::names(&v.doc).to_vec(), v.doc.origin.clone())
    }

    pub fn covers(&self, at: CellRef) -> bool {
        self.range.contains(at)
    }

    /// Has the formulas of the sheet at `i` say the new names, for a table on the sheet at `on`. The steps for that.
    pub fn follow(&self, i: usize, on: Option<usize>, sheet: &mut Sheet) -> Vec<CStep> {
        let inside = |at: Option<CellRef>| Some(i) == on && at.is_some_and(|at| self.range.contains(at));
        rewrite_sheet_formulas(i, sheet, &|at, f| self.formula(f, inside(at)), |_| false)
    }

    /// Whether a formula says a name that no column has any more.
    pub fn misses(&self, f: &str, inside: bool) -> bool {
        let gone: Vec<_> =
            self.columns.iter().filter(|(old, _)| !self.columns.iter().any(|(_, new)| same_name(old, new))).cloned().collect();
        !gone.is_empty() && Renamed { columns: gone, ..self.clone() }.formula(f, inside).is_some()
    }

    /// Whether a step writes a formula that says a name no column has any more, where the one before it didn't, or makes a
    /// slicer that does.
    pub fn missed_by(&self, step: &CStep, on: Option<usize>) -> bool {
        match step {
            CStep::Cells { sheet, cells } => cells.iter().any(|(at, old, new)| {
                let inside = Some(*sheet) == on && self.range.contains(*at);
                let misses = |c: &Option<SheetCell>| c.as_ref().and_then(|c| c.formula.as_deref()).is_some_and(|f| self.misses(f, inside));
                misses(new) && !misses(old)
            }),
            CStep::Names { before, after } => {
                after.0.iter().any(|n| !before.0.iter().any(|b| b.formula == n.formula) && self.misses(&n.formula, false))
            }
            CStep::Part { name, before, after } if before.is_empty() && name.starts_with(SLICERS) => {
                let xml = office_core::xml::parse(after).ok();
                xml.is_some_and(|x| {
                    let of = sliced(&x.root).filter(|of| of.attr("tableId") == self.id.as_deref());
                    of.is_some() && x.root.attr("sourceName").is_some_and(|n| self.columns.iter().any(|(old, _)| *old == unescape(n)))
                })
            }
            _ => false,
        }
    }
}

/// Whether a part may be a table's. Others, such as what a PivotTable has of its data, can be big to read.
fn has_columns(part: &[u8]) -> bool {
    std::str::from_utf8(part).is_ok_and(|text| text.contains("tableColumns"))
}

fn table(part: &[u8]) -> Option<Element> {
    office_core::xml::parse(part).ok().map(|x| x.root).filter(|root| root.is(ns::X, "table"))
}

/// Which column of which table a slicer picks from, by their ids. (The slicers' own code isn't here until something needs it.)
fn sliced(cache: &Element) -> Option<&Element> {
    cache.elements().flat_map(Element::elements).flat_map(Element::elements).find(|e| e.local == "tableSlicerCache")
}

/// What the part `name` is with the column it's a slicer of called what `like`, the same part, says. Others stay.
pub(super) fn slicer_of<'p>(name: &str, part: &'p [u8], like: &[u8]) -> Cow<'p, [u8]> {
    let read = |part: &[u8]| office_core::xml::parse(part).ok().filter(|x| sliced(&x.root).is_some());
    let both = if name.starts_with(SLICERS) { read(part).zip(read(like)) } else { None };
    let Some((mut xml, like)) = both else { return part.into() };
    let Some(called) = like.root.attr("sourceName").filter(|n| xml.root.attr("sourceName") != Some(*n)) else { return part.into() };
    xml.root.set_attr("", "sourceName", called);
    xml.to_bytes().into()
}

fn called(table: &Element) -> Vec<String> {
    ["displayName", "name"].iter().filter_map(|k| table.attr(k)).map(str::to_string).collect()
}

pub(super) fn columns(table: &Element) -> impl Iterator<Item = &Element> {
    table.child(ns::X, "tableColumns").into_iter().flat_map(|l| l.children_named(ns::X, "tableColumn"))
}

pub(super) fn columns_mut(table: &mut Element) -> impl Iterator<Item = &mut Element> {
    table.child_mut(ns::X, "tableColumns").into_iter().flat_map(|l| l.elements_mut().filter(|c| c.is(ns::X, "tableColumn")))
}

pub(super) fn named(column: &Element) -> String {
    unescape(column.attr("name").unwrap_or(""))
}

/// The header cells of the columns that `steps`, which insert some, put in tables, with what those are called.
fn new_headers<'s>(steps: impl IntoIterator<Item = &'s CStep>) -> Vec<(CellRef, String)> {
    let mut out = Vec::new();
    for step in steps {
        let CStep::Part { before, after, .. } = step else { continue };
        if !has_columns(before) || !has_columns(after) {
            continue;
        }
        let Some((was, is)) = table(before).zip(table(after)) else { continue };
        let Some((range, row)) = tables::range(&is).and_then(|r| Some((r, header_row(&is, r)?))) else { continue };
        let old: Vec<_> = columns(&was).map(|c| c.attr("id")).collect();
        let new = (range.start.col..).zip(columns(&is)).filter(|(_, c)| !old.contains(&c.attr("id")));
        out.extend(new.map(|(col, c)| (CellRef::new(row, col), named(c))));
    }
    out
}

/// The row a table's headers are in.
pub(super) fn header_row(table: &Element, range: Range) -> Option<u32> {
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
    // Two people's new columns can have the same id, so theirs are told by place. An agent's can be there on one side only.
    let id = |i: usize, c: &Element| if over { c.attr("id").unwrap_or("").to_string() } else { i.to_string() };
    let each = |table: &Element| -> HashMap<String, Said> { columns(table).enumerate().map(|(i, c)| (id(i, c), said(c))).collect() };
    if !over && columns(&was).count() != columns(&out).count() {
        return None;
    }
    let renamed = Renamed::between(&was, &other);
    let (was, other) = (each(&was), each(&other));
    for (i, c) in columns_mut(&mut out).enumerate() {
        let id = id(i, c);
        let Some((was, new)) = was.get(&id).zip(other.get(&id)) else { continue };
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
            // One can say both what this one and what the other calls something else.
            let follow = |f: &String| renamed.as_ref().and_then(|r| r.formula(f, true)).unwrap_or_else(|| f.clone());
            let text: Vec<String> = if now.1 == was.1 || over {
                new.1.clone()
            } else if was.1.iter().map(follow).eq(new.1.iter().cloned()) {
                now.1.iter().map(follow).collect()
            } else {
                return None;
            };
            for (e, text) in c.elements_mut().filter(|e| is_table_formula(e)).zip(text) {
                e.children = vec![Node::Text(text)];
            }
        }
    }
    let names: Vec<String> = columns(&out).map(named).collect();
    let unique = names.iter().enumerate().all(|(i, n)| !names[..i].iter().any(|b| same_name(b, n)));
    unique.then(|| XmlDoc::new(out).to_bytes())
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
            let id = xml.root.attr("id").map(str::to_string);
            let renamed = Renamed { table: called(&xml.root), id, range, far: None, columns: renamed };
            self.rename_columns(sheet, &part, xml, &renamed, steps);
        }
    }

    /// Has the header cells of columns just inserted on a sheet, with `steps`, say what their tables call them. The step for
    /// that goes last of those: undo takes it back before the columns, and others make it anew with them.
    pub(super) fn head_columns(&mut self, sheet: usize, steps: &mut Vec<CStep>) {
        let new = new_headers(steps.iter());
        let Some(s) = self.sheets_mut().get_mut(sheet).filter(|_| !new.is_empty()) else { return };
        let mut cells = Vec::new();
        for (at, name) in new {
            let before = s.cell(at).cloned();
            let cell = new_cell(s, at);
            cell.value = Value::Text(name.into());
            cells.push((at, before, Some(cell.clone())));
        }
        steps.push(CStep::Cells { sheet, cells });
    }

    /// What a header cell says. One with a formula says what that comes to.
    pub(super) fn header_text(&self, sheet: usize, at: CellRef) -> String {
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

    /// Whether a header cell says `name`, as text.
    pub(super) fn says_header(&self, sheet: usize, at: CellRef, name: &str) -> bool {
        // Its text can have parts that look different.
        let says = |v: &Value| matches!(v, Value::Text(_) | Value::Rich(_)) && v.display() == name;
        self.sheets().get(sheet).and_then(|s| s.cell(at)).is_some_and(|c| says(&c.value) && !crate::cell_has_formula(c))
    }

    /// Has a header cell say `name`, as text, in the last of `steps` that changed it.
    fn say_header(&mut self, sheet: usize, at: CellRef, name: &str, steps: &mut [CStep]) {
        if self.says_header(sheet, at, name) {
            return;
        }
        let Some(s) = self.sheets_mut().get_mut(sheet) else { return };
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
    fn rename_columns(&mut self, on: usize, part: &str, mut table: XmlDoc, renamed: &Renamed, steps: &mut Vec<CStep>) {
        rewrite_formula_nodes(&mut table.root, &|f| renamed.formula(f, true), is_table_formula);
        let Some(pkg) = self.doc.package.as_mut() else { return };
        let (before, after) = (pkg.part(part).map(<[u8]>::to_vec).unwrap_or_default(), table.to_bytes());
        put_part(pkg, part, &after);
        steps.push(CStep::Part { name: part.to_string(), before, after });
        steps.extend(self.follow_columns(Some(on), part, renamed));
        self.calc = None;
        self.changed(None);
    }

    /// Has everything outside the table's own part say its columns' new names. The steps for that.
    pub(super) fn follow_columns(&mut self, on: Option<usize>, part: &str, renamed: &Renamed) -> Vec<CStep> {
        let mut steps = Vec::new();
        for (i, s) in self.sheets_mut().iter_mut().enumerate() {
            steps.extend(renamed.follow(i, on, s));
        }
        steps.extend(self.rewrite_names(|_, f| renamed.formula(f, false).unwrap_or_else(|| f.to_string())));
        let Some(pkg) = self.doc.package.as_mut() else { return steps };
        let tables = pkg.part_names().filter(|name| *name != part && pkg.content_type(name) == Some(TABLE_TYPE));
        for name in tables.map(str::to_string).collect::<Vec<_>>() {
            let Ok(mut xml) = pkg.xml(&name) else { continue };
            if rewrite_formula_nodes(&mut xml.root, &|f| renamed.formula(f, false), is_table_formula) {
                let (before, after) = (pkg.part(&name).map(<[u8]>::to_vec).unwrap_or_default(), xml.to_bytes());
                put_part(pkg, &name, &after);
                steps.push(CStep::Part { name, before, after });
            }
        }
        steps.extend(self.name_slicers(part));
        steps
    }

    /// Takes what only follows columns' new names out of `steps`, which undo or redo those: it's done anew from the
    /// workbook as it is by then ([`Self::follow_columns`]).
    pub(super) fn without_following(steps: &mut Vec<CStep>) {
        let renames: Vec<Renamed> = steps.iter().filter_map(Renamed::by).collect();
        if renames.is_empty() {
            return;
        }
        let follows = |f: &str| renames.iter().fold(f.to_string(), |f, r| r.formula(&f, true).unwrap_or(f));
        steps.retain_mut(|step| match step {
            CStep::Cells { cells, .. } => {
                cells.retain(|(_, old, new)| !renames.iter().any(|r| r.is_all(old.as_ref(), new.as_ref())));
                !cells.is_empty()
            }
            CStep::Names { before, after } => {
                let same = |(a, b): (&crate::DefinedName, &crate::DefinedName)| {
                    (&a.name, a.sheet, a.hidden) == (&b.name, b.sheet, b.hidden) && follows(&a.formula) == b.formula
                };
                !(before.0.len() == after.0.len() && before.0.iter().zip(&after.0).all(same))
            }
            CStep::Part { name, .. } => !name.starts_with(SLICERS),
            _ => true,
        });
    }

    /// Has the slicers of the table in `part` say what the columns they pick from are called.
    pub(super) fn name_slicers(&mut self, part: &str) -> Vec<CStep> {
        let Some(pkg) = self.doc.package.as_mut() else { return Vec::new() };
        let Ok(table) = pkg.xml(part) else { return Vec::new() };
        let mut steps = Vec::new();
        let caches: Vec<String> = pkg.part_names().filter(|name| name.starts_with(SLICERS)).map(str::to_string).collect();
        for name in caches {
            let Ok(mut xml) = pkg.xml(&name) else { continue };
            let of = sliced(&xml.root).filter(|of| of.attr("tableId") == table.root.attr("id"));
            let column = of.and_then(|of| columns(&table.root).find(|c| c.attr("id") == of.attr("column")));
            let called = column.and_then(|c| c.attr("name"));
            let Some(called) = called.filter(|n| xml.root.attr("sourceName") != Some(*n)) else { continue };
            xml.root.set_attr("", "sourceName", called);
            let (before, after) = (pkg.part(&name).map(<[u8]>::to_vec).unwrap_or_default(), xml.to_bytes());
            put_part(pkg, &name, &after);
            steps.push(CStep::Part { name, before, after });
        }
        steps
    }

    /// The sheet with the table in the part `name`.
    pub(super) fn table_sheet(&self, name: &str) -> Option<usize> {
        let pkg = self.doc.package.as_ref()?;
        self.sheets().iter().position(|s| tables::parts(pkg, s).iter().any(|(_, part)| part == name))
    }
}

/// The name a column gets that says `text`, beside `others`.
pub(super) fn free(text: &str, others: &BTreeMap<u32, String>) -> String {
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
        let names: Vec<String> = names;
        let cells = (0..names.len() as u32).map(|col| match back.sheets()[0].value(CellRef::new(0, col)) {
            v @ (Value::Text(_) | Value::Rich(_)) => v.display(),
            v => format!("not text: {v:?}"),
        });
        (names, cells.collect())
    }

    fn same<const N: usize>(v: &mut SheetsView, names: [&str; N]) {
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
        assert_eq!(input(&v, 0, "C3"), "=[@[Unit price '#1]]*2");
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
        v.set_input(0, at("F1"), "Beside");
        v.set_input(0, at("B2"), "5");
        assert_eq!(v.doc.package.as_ref().unwrap().part("xl/tables/table1.xml").unwrap(), revision);
    }

    /// What the formulas in the first sheet's column C are in the file.
    fn in_file(bytes: &[u8]) -> Vec<String> {
        let pkg = Package::read(bytes).unwrap();
        let sheet = pkg.xml("xl/worksheets/sheet1.xml").unwrap().root;
        let rows = sheet.child(ns::X, "sheetData").unwrap().elements().cloned().collect::<Vec<_>>();
        let cells = rows.iter().flat_map(Element::elements).filter(|c| c.attr("r").is_some_and(|r| r.starts_with('C')));
        cells.filter_map(|c| Some(c.child(ns::X, "f")?.text())).collect()
    }

    #[test]
    fn a_file_names_the_table_and_the_row_a_formula_means() {
        let mut v = sales();
        v.set_input(0, at("C3"), "=SUM([Amount])+Table1[@Amount]");
        v.set_input(0, at("E2"), "=[@Amount]");
        let bytes = v.save().unwrap();
        let whole = ["Table1[[#This Row],[Amount]]*2", "SUM(Table1[Amount])+Table1[[#This Row],[Amount]]"];
        assert_eq!(in_file(&bytes), whole);
        // It's still as it was typed here, and shows the short way once it's opened, as in Excel.
        assert_eq!(input(&v, 0, "C2"), "=[@Amount]*2");
        let back = SheetsView::open(&bytes, "Book.xlsx").unwrap();
        assert_eq!([input(&back, 0, "C2"), input(&back, 0, "C3")], ["=[@Amount]*2", "=SUM(Table1[Amount])+[@Amount]"]);
        assert_eq!(back.cell_info(0, at("C3")).display, "11");

        // So does one that also reads another workbook.
        let mut other = sales();
        other.set_input(0, at("C2"), "=IFNA([@Amount]*[1]Rates!$B$2,0)");
        assert_eq!(in_file(&other.save().unwrap())[0], "_xlfn.IFNA(Table1[[#This Row],[Amount]]*[1]Rates!$B$2,0)");

        // One that fills more cells is still marked as one that does.
        let mut fills = sales();
        fills.set_input(0, at("E2"), "=SEQUENCE(Table1[@Amount])");
        let pkg = Package::read(&fills.save().unwrap()).unwrap();
        let sheet = String::from_utf8(pkg.part("xl/worksheets/sheet1.xml").unwrap().to_vec()).unwrap();
        assert!(sheet.contains(r#"<f t="array" ref="E2:E4">_xlfn.SEQUENCE(Table1[[#This Row],[Amount]])</f>"#), "{sheet}");

        // A file Writan saved the way it was typed is right again once it's saved.
        let mut pkg = Package::read(&bytes).unwrap();
        let sheet = String::from_utf8(pkg.part("xl/worksheets/sheet1.xml").unwrap().to_vec()).unwrap();
        let typed = sheet.replace(whole[0], "[@Amount]*2");
        assert_ne!(sheet, typed);
        pkg.put("xl/worksheets/sheet1.xml", typed.into_bytes(), office_core::opc::content_types::types::XLSX_SHEET);
        let mut old = SheetsView::open(&pkg.to_bytes().unwrap(), "Book.xlsx").unwrap();
        assert_eq!(old.cell_info(0, at("C2")).display, "6");
        assert_eq!(in_file(&old.save().unwrap()), whole);
    }

    #[test]
    fn edits_after_a_save_come_back_over_formulas_the_file_says_another_way() {
        for typed in ["=CONCAT(A2,B2)", "=[@Amount]*2", "=SUM(@B2:B3)"] {
            let mut v = sales();
            v.set_input(0, at("C2"), typed);
            let bytes = v.save().unwrap();
            v.recovery_start();
            v.set_input(0, at("C2"), "=B2*3");
            v.set_input(0, at("C2"), typed);
            v.set_input(0, at("C3"), "9");
            let office_engine::collab::JournalTake::Delta(op) = v.recovery_take() else { panic!("{typed}: no edits kept") };
            let mut back = SheetsView::open(&bytes, "Book.xlsx").unwrap();
            assert!(back.recovery_apply(&op), "{typed}");
            assert_eq!((input(&back, 0, "C2").as_str(), input(&back, 0, "C3").as_str()), (typed, "9"));
        }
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
    fn an_inserted_columns_header_says_its_name() {
        let mut v = sales();
        v.shift_cols(0, 1, 1);
        same(&mut v, ["Name", "Column1", "Amount", "Twice"]);
        v.undo();
        assert_eq!(v.sheets()[0].cell(at("D1")).map(|c| c.value.display()), None);
        same(&mut v, ["Name", "Amount", "Twice"]);
        v.redo();
        same(&mut v, ["Name", "Column1", "Amount", "Twice"]);
        v.shift_cols(0, 2, 1);
        same(&mut v, ["Name", "Column1", "Column2", "Amount", "Twice"]);
        // Before the table there's no new column in it.
        v.shift_cols(0, 0, 1);
        assert!(v.sheets()[0].value(at("A1")).is_empty());
    }

    #[test]
    fn a_slicer_follows_the_column_it_picks_from() {
        let mut v = sales();
        let ask = serde_json::json!({ "slicer": "add", "sheet": 0, "of": { "table": "Table1" }, "fields": ["Amount"] });
        super::super::slicers::answer(&mut v, &mut FixedMeasurer::default(), super::super::pivot::ask::read_tagged(ask, "slicer").unwrap())
            .unwrap();
        v.set_input(0, at("B1"), "Price");
        let pkg = Package::read(&v.save().unwrap()).unwrap();
        let cache = pkg.part_names().find(|n| n.starts_with(SLICERS)).unwrap().to_string();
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
