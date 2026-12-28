//! What someone can change about a pivot table. Each is one step to undo.

use std::collections::HashMap;

use office_core::formats::dml::set_opt;
use office_core::model::{CellRef, Range};
use office_core::xml::{ns, Element, Node};
use serde::Deserialize;

use super::arrange::{field_name, label_text, Words};
use super::cache::Item;
use super::def::{Axis, Def, Entry, Fun, ShowAs, DATA, FIELD_EXT, NEXT, ORDER, PREVIOUS, VALUE_EXT, X14};
use super::group::{unit_name, Group, Kind, Span, UNITS};
use super::open::{entries_of, put_entries, sort_entries, sync_entries, Open};
use super::write::{follow_items, place_list, write_axes, write_entries};
use crate::view::SheetsView;

/// One of a table's four lists of fields.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Area {
    Rows,
    Columns,
    Filters,
    Values,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Form {
    Compact,
    Outline,
    Tabular,
}

/// Which subtotals a field's items get.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Subtotals {
    /// `true`: as each value is summarized.
    On(bool),
    These(Vec<Fun>),
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FieldPatch {
    pub name: Option<String>,
    pub subtotals: Option<Subtotals>,
    /// Subtotals over what they sum, not under it.
    pub on_top: Option<bool>,
    pub form: Option<Form>,
    pub repeat: Option<bool>,
    pub blank_rows: Option<bool>,
    pub show_empty: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ValuePatch {
    pub name: Option<String>,
    pub function: Option<Fun>,
    pub show: Option<ShowAs>,
    pub base_field: Option<usize>,
    /// An item of that field, `previous` or `next`.
    pub base_item: Option<Base>,
    /// A number format's code.
    pub format: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Base {
    Item(u32),
    Named(String),
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Options {
    pub name: Option<String>,
    pub form: Option<Form>,
    pub grand_rows: Option<bool>,
    pub grand_columns: Option<bool>,
    pub subtotals: Option<bool>,
    pub on_top: Option<bool>,
    pub repeat: Option<bool>,
    pub blank_rows: Option<bool>,
    pub style: Option<String>,
    pub row_headers: Option<bool>,
    pub column_headers: Option<bool>,
    pub row_stripes: Option<bool>,
    pub column_stripes: Option<bool>,
    /// What empty cells show, and errors. Empty for as they are.
    pub empty_text: Option<String>,
    pub error_text: Option<String>,
    /// Whether columns fit what's in them after a change.
    pub fit_columns: Option<bool>,
    pub refresh_on_open: Option<bool>,
    pub merge_labels: Option<bool>,
    pub show_buttons: Option<bool>,
    pub show_headers: Option<bool>,
    pub indent: Option<u32>,
}

/// What refreshing every table did.
pub struct Refreshed {
    /// The names of those that couldn't be, each with why.
    pub left: Vec<(String, String)>,
    /// The sheets the others are on.
    pub sheets: std::collections::BTreeSet<usize>,
}

/// How to group a field.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "of")]
pub enum GroupBy {
    /// By some of `seconds`, `minutes`, `hours`, `days`, `months`, `quarters`, `years`. The ends are
    /// dates as typed. `step` is how many days go together.
    Dates {
        units: Vec<String>,
        start: Option<String>,
        end: Option<String>,
        step: Option<f64>,
    },
    Numbers {
        start: Option<f64>,
        end: Option<f64>,
        step: f64,
    },
    Items {
        items: Vec<u32>,
        name: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "do")]
pub enum PivotOp {
    /// Puts a field in an area, or in another place there. -2 is all the values as one.
    Place {
        field: i64,
        area: Area,
        at: Option<usize>,
        function: Option<Fun>,
    },
    /// Takes a field out of the rows, columns and filters.
    Remove {
        field: i64,
    },
    MoveValue {
        value: usize,
        to: usize,
    },
    RemoveValue {
        value: usize,
    },
    SetValue {
        value: usize,
        patch: ValuePatch,
    },
    SetField {
        field: usize,
        patch: FieldPatch,
    },
    /// `down` is none for by hand. `by` is the value to go by instead of the names: its totals, or `at`
    /// some items across from them.
    Sort {
        field: usize,
        down: Option<bool>,
        by: Option<usize>,
        #[serde(default)]
        at: Vec<(usize, u32)>,
    },
    /// Hides these of a field's items, and shows the others.
    Pick {
        field: usize,
        hidden: Vec<u32>,
    },
    /// A filter by name, date or total, or none.
    Filter {
        field: usize,
        filter: Option<FilterSpec>,
    },
    ClearFilters {
        field: Option<usize>,
    },
    /// Folds an item away, or all of a field's.
    Fold {
        field: usize,
        item: Option<u32>,
        folded: bool,
    },
    MoveItem {
        field: usize,
        item: u32,
        to: usize,
    },
    RenameItem {
        field: usize,
        item: u32,
        name: String,
    },
    Group {
        field: usize,
        by: GroupBy,
    },
    Ungroup {
        field: usize,
        items: Option<Vec<u32>>,
    },
    /// Adds or changes a calculated field. An empty formula takes it out.
    Calculate {
        field: Option<usize>,
        name: String,
        formula: String,
    },
    /// The same for one of a field's items, worked out from the others.
    CalculateItem {
        field: usize,
        item: Option<u32>,
        name: String,
        formula: String,
    },
    SetOptions {
        patch: Options,
    },
    Refresh,
    SetSource {
        source: String,
    },
    Move {
        sheet: usize,
        row: u32,
        col: u32,
    },
    /// Takes every field out.
    Clear,
    Delete,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilterSpec {
    /// As the file calls it, such as `captionContains`, `valueGreaterThan`, `count` or `dateBetween`.
    pub kind: String,
    #[serde(default)]
    pub first: String,
    #[serde(default)]
    pub second: String,
    /// The value it goes by, for one by total.
    #[serde(default)]
    pub value: Option<usize>,
    /// The bottom ones, not the top.
    #[serde(default)]
    pub bottom: bool,
}

type Done = Result<(), String>;

impl SheetsView {
    /// Changes the pivot table called `name` on `sheet`. `over` writes over cells in the way.
    pub(in crate::view) fn edit_pivot(&mut self, sheet: usize, name: &str, op: &PivotOp, over: bool) -> Done {
        self.editable_rules()?;
        let mut open = self.open_pivot(sheet, name)?;
        match op {
            PivotOp::Delete => {
                self.delete_pivot(open)?;
                self.tidy_slicers();
                return Ok(());
            }
            PivotOp::Refresh => self.refresh_open(&mut open)?,
            PivotOp::SetSource { source } => self.set_source(&mut open, sheet, source)?,
            PivotOp::Move { sheet, row, col } => {
                if *sheet >= self.sheets().len() {
                    return Err("That sheet is gone".into());
                }
                open.table().to = Some((*sheet, CellRef::new(*row, *col)));
            }
            _ => {
                // A cache saved without its records has to be read from the source first.
                if !open.cache.has_records {
                    self.refresh_open(&mut open)?;
                }
                self.apply_pivot(&mut open, op)?;
            }
        }
        open.table().touched = true;
        let gone = open.table().to.map(|t| t.0).filter(|to| *to != sheet);
        // What its slicers know its sheet by, before it goes.
        let from = if gone.is_some() && !self.slicer_caches().is_empty() { Some(self.tab_id(sheet)?) } else { None };
        self.commit_pivot(open, over)?;
        match gone.zip(from) {
            Some((to, from)) => self.slicers_follow(name, &from, to),
            None => Ok(()),
        }
    }

    /// Refreshes every pivot table in the workbook whose source is in it, or when `opening` it, those
    /// that ask for that and whose data is another. The names of those that couldn't be, with why.
    pub(in crate::view) fn refresh_pivots(&mut self, over: bool, opening: bool) -> Result<Refreshed, String> {
        self.editable_rules()?;
        let mut caches = std::collections::HashSet::new();
        let (mut left, mut sheets) = (Vec::new(), std::collections::BTreeSet::new());
        self.begin_group();
        for sheet in 0..self.sheets().len() {
            for part in self.pivot_parts(sheet) {
                let Some(pkg) = &self.doc.package else { break };
                let cache = pkg.related(&part, "pivotCacheDefinition").ok().and_then(|r| r.into_iter().next()).map(|(_, p)| p);
                let Some(cache) = cache else { continue };
                let asks = || pkg.xml_shared(&cache).is_ok_and(|x| super::def::on(&x.root, "refreshOnLoad", false));
                if opening && !asks() {
                    continue;
                }
                let name = pkg.xml_shared(&part).ok().and_then(|x| x.root.attr("name").map(office_core::formats::xlsx::unescape));
                let Some(name) = name.filter(|_| caches.insert(cache)) else { continue };
                let done = self.open_pivot(sheet, &name).and_then(|mut open| {
                    self.refresh_open(&mut open)?;
                    // Opening a workbook whose data is as it was doesn't change it.
                    if opening && !open.records_changed {
                        return Ok(());
                    }
                    sheets.extend(open.tables.iter().map(|t| t.sheet));
                    self.commit_pivot(open, over)
                });
                if let Err(why) = done {
                    left.push((name, why));
                }
            }
        }
        self.end_group();
        if left.iter().any(|(_, why)| why == super::open::OVER) {
            return Err(super::open::OVER.into());
        }
        Ok(Refreshed { left, sheets })
    }

    fn set_source(&mut self, open: &mut Open, sheet: usize, text: &str) -> Done {
        let (on, range) = self.pivot_place(sheet, text).ok_or("That isn’t a range, a table or a name in this workbook")?;
        let mut source = Element::new(ns::X, "worksheetSource");
        let typed = text.trim().trim_start_matches('=');
        // A range says where it is, and anything else goes by its name.
        if crate::formula::parse(typed).is_ok_and(|e| matches!(e, crate::formula::Expr::Ref(_))) {
            source.set_attr("", "ref", range.to_string());
            source.set_attr("", "sheet", &self.sheets()[on].name);
        } else {
            source.set_attr("", "name", typed);
        }
        let own = Element::new(ns::X, "cacheSource").with_attr("", "type", "worksheet").with_child(source);
        open.cache.root.place(own, super::cache::DEFINITION);
        open.cache_changed = true;
        self.refresh_open(open)
    }

    /// Reads the source of an open table again, for every table made from it.
    pub(super) fn refresh_open(&mut self, open: &mut Open) -> Done {
        let source = self.pivot_source(&open.cache.root);
        let mut columns = self.pivot_columns(&source)?;
        self.agree_formats(&mut columns);
        let was: Vec<Vec<Item>> = (0..open.cache.fields.len()).map(|f| open.cache.listed(f).to_vec()).collect();
        let (at, differs) = open.cache.refresh(columns);
        // Refreshing what's the same already changes nothing.
        open.records_changed |= differs;
        open.cache_changed |= differs || open.cache.is_changed();
        if let Some(now) = self.now.filter(|_| open.cache_changed) {
            open.cache.root.set_attr("", "refreshedDate", office_core::model::format_number(now));
        }
        for t in &mut open.tables {
            t.touched = true;
        }
        follow_cache(open, &at, &was);
        if let Some(now) = self.now {
            let system = open.cache.system;
            open.tables.iter_mut().for_each(|t| move_dates(&mut t.def, now, system));
        }
        Ok(())
    }

    /// Gives the columns' own number formats numbers that every copy has, while the workbook is shared.
    pub(super) fn agree_formats(&mut self, columns: &mut super::source::Columns) {
        if self.replica.is_none() {
            return;
        }
        let styles = &mut crate::excel_mut(&mut self.doc).styles;
        for c in columns.iter_mut().filter(|c| c.1 >= 164) {
            let code = styles.number_format(c.1).to_string();
            c.1 = styles.number_format_id(&code, true);
        }
    }

    /// Takes a pivot table out, with its cells, and its cache when no other table uses it.
    fn delete_pivot(&mut self, mut open: Open) -> Done {
        use office_core::opc::names::rels_part;
        let sel = self.sel;
        let at = open.at;
        let (sheet, part, range) = (open.tables[at].sheet, open.tables[at].part.clone(), open.tables[at].def.range);
        let mut steps = Vec::new();
        let last = open.tables.len() == 1;
        let here = self.sheets()[sheet].part.clone().ok_or("That sheet is gone")?;
        let cached = self.pivot_cache_ids().into_iter().find(|(_, p)| *p == open.cache_part).map(|c| c.0);
        let pkg = self.doc.package.as_mut().ok_or("That PivotTable is gone")?;
        let bytes = |pkg: &office_core::opc::Package, name: &str| pkg.part(name).map(<[u8]>::to_vec).unwrap_or_default();
        let mut unrelate = |pkg: &mut office_core::opc::Package, from: &str, kind: &str, to: &str| {
            let name = rels_part(from);
            let before = bytes(pkg, &name);
            let id = pkg.related(from, kind).ok().and_then(|r| r.into_iter().find(|(_, p)| p == to)).map(|(r, _)| r.id.clone());
            if let (Some(id), Ok(mut rels)) = (id, pkg.rels(from)) {
                rels.remove(&id);
                pkg.put_rels(from, &rels);
                steps.push(crate::view::CStep::Part { before, after: bytes(pkg, &name), name });
            }
        };
        unrelate(pkg, &here, "pivotTable", &part);
        let mut gone = vec![rels_part(&part), part];
        if last {
            if let Ok(main) = pkg.main_part() {
                unrelate(pkg, &main, "pivotCacheDefinition", &open.cache_part);
            }
            gone.extend(pkg.related(&open.cache_part, "pivotCacheRecords").unwrap_or_default().into_iter().map(|(_, p)| p));
            gone.push(rels_part(&open.cache_part));
            gone.push(open.cache_part.clone());
        }
        for name in gone {
            let before = bytes(pkg, &name);
            if !before.is_empty() {
                pkg.remove(&name);
                steps.push(crate::view::CStep::Part { name, before, after: Vec::new() });
            }
        }
        if let Some(id) = cached.filter(|_| last) {
            steps.extend(self.change_workbook(|w| {
                if let Some(list) = w.child_mut(ns::X, "pivotCaches") {
                    list.children.retain(|n| !matches!(n, Node::Element(e) if e.attr("cacheId") == Some(&id)));
                    if list.elements().next().is_none() {
                        w.remove_children(ns::X, "pivotCaches");
                    }
                }
            }));
        }
        let mut cells = crate::view::commands::all_cells(range, usize::MAX);
        cells.extend(open.tables[at].pages());
        steps.extend(self.cell_changes(sheet, &cells, |v, at| crate::view::commands::put_cell(&mut v.sheets_mut()[sheet], at, None)));
        if open.def().on("mergeItem", false) {
            let before = self.sheets()[sheet].merges.clone();
            let after: Vec<Range> = before.iter().filter(|m| !range.contains(m.start)).copied().collect();
            if before != after {
                self.sheets_mut()[sheet].merges = after.clone();
                steps.push(crate::view::CStep::Merges { sheet, before, after });
            }
        }
        // Its charts plot cells from now on, with nothing in them.
        let start = Range { start: range.start, end: range.start };
        let own = office_core::model::make_ref(&self.sheets()[sheet].name, start);
        for i in 0..self.sheets().len() {
            let before = self.sheets()[i].charts.clone();
            let mut after = before.clone();
            after.iter_mut().filter(|c| c.pivot.as_ref() == Some(&own)).for_each(|c| c.pivot = None);
            if after != before {
                self.sheets_mut()[i].charts = after.clone();
                steps.push(crate::view::CStep::Charts { sheet: i, before, after });
            }
        }
        self.changed(None);
        self.record(steps, sel);
        Ok(())
    }

    /// Changes the workbook's own markup, which its names are kept with.
    pub(super) fn change_workbook(&mut self, f: impl FnOnce(&mut Element)) -> Option<crate::view::CStep> {
        let names = crate::names(&self.doc).to_vec();
        let before = self.doc.origin.clone();
        let mut root = before.get()?.clone();
        f(&mut root);
        self.doc.origin = office_core::model::Origin::new(root);
        let after = self.doc.origin.clone();
        Some(crate::view::CStep::Names { before: Box::new((names.clone(), before)), after: Box::new((names, after)) })
    }

    pub(super) fn apply_pivot(&mut self, open: &mut Open, op: &PivotOp) -> Done {
        let count = open.cache.fields.len();
        let known = |f: usize| if f < count { Ok(f) } else { Err("That field is gone".to_string()) };
        match op {
            PivotOp::Place { field, area, at, function } => place(open, *field, *area, *at, *function),
            PivotOp::Remove { field } => {
                take_out(open.def(), *field);
                write_axes(open.def());
                open.def().reread();
                Ok(())
            }
            PivotOp::MoveValue { value, to } => {
                let count = open.def().values.len();
                if *value >= count {
                    return Err("That value is gone".into());
                }
                let to = (*to).min(count - 1);
                let order = moved((0..count as u32).collect(), *value, to);
                put_values(open.def(), &order);
                Ok(())
            }
            PivotOp::RemoveValue { value } => {
                let order: Vec<u32> = (0..open.def().values.len() as u32).filter(|v| *v as usize != *value).collect();
                put_values(open.def(), &order);
                Ok(())
            }
            PivotOp::SetValue { value, patch } => self.set_value(open, *value, patch),
            PivotOp::SetField { field, patch } => set_field(open, known(*field)?, patch),
            PivotOp::Sort { field, down, by, at } => sort(open, known(*field)?, *down, *by, at),
            PivotOp::Pick { field, hidden } => pick(open, known(*field)?, hidden),
            PivotOp::Filter { field, filter } => self.set_pivot_filter(open, known(*field)?, filter.as_ref()),
            PivotOp::ClearFilters { field } => {
                let fields: Vec<usize> = field.map_or_else(|| (0..count).collect(), |f| vec![f]);
                for f in fields {
                    known(f)?;
                    self.set_pivot_filter(open, f, None)?;
                    pick(open, f, &[])?;
                }
                Ok(())
            }
            PivotOp::Fold { field, item, folded } => {
                let field = known(*field)?;
                for (i, e) in open.def().fields[field].entries.iter_mut().enumerate() {
                    if let Entry::Value { folded: is, .. } = e {
                        if item.is_none_or(|item| item as usize == i) {
                            *is = *folded;
                        }
                    }
                }
                write_entries(open.def(), field);
                open.def().reread();
                Ok(())
            }
            PivotOp::MoveItem { field, item, to } => {
                let field = known(*field)?;
                let mut entries = entries_of(open.def(), field);
                if *item as usize >= entries.len() {
                    return Err("That item is gone".into());
                }
                let to = (*to).min(entries.len() - 1);
                entries = moved(entries, *item as usize, to);
                // It's in someone's own order from now on.
                set_sort(open.def(), field, None, None, &[]);
                put_entries(open.def(), field, entries);
                Ok(())
            }
            PivotOp::RenameItem { field, item, name } => rename_item(open, known(*field)?, *item, name),
            PivotOp::Group { field, by } => self.group(open, known(*field)?, by),
            PivotOp::Ungroup { field, items } => ungroup(open, known(*field)?, items.as_deref()),
            PivotOp::Calculate { field, name, formula } => calculate(open, *field, name, formula),
            PivotOp::CalculateItem { field, item, name, formula } => calculate_item(open, known(*field)?, *item, name, formula),
            PivotOp::SetOptions { patch } => self.set_options(open, patch),
            PivotOp::Clear => {
                let def = open.def();
                (def.rows, def.cols, def.pages) = (Vec::new(), Vec::new(), Vec::new());
                def.values.clear();
                for name in ["dataFields", "filters", "formats", "conditionalFormats", "chartFormats"] {
                    def.root.remove_children(ns::X, name);
                }
                write_axes(def);
                def.reread();
                for f in 0..count {
                    pick(open, f, &[])?;
                }
                Ok(())
            }
            PivotOp::Refresh | PivotOp::SetSource { .. } | PivotOp::Move { .. } | PivotOp::Delete => Ok(()),
        }
    }

    fn set_value(&mut self, open: &mut Open, value: usize, p: &ValuePatch) -> Done {
        let shared = self.replica.is_some();
        let cache = &open.cache;
        let def = &mut open.tables[open.at].def;
        let Some(was) = def.values.get(value).cloned() else { return Err("That value is gone".into()) };
        let mut v = was.clone();
        if let Some(fun) = p.function {
            // A name Excel would give follows what it says.
            if p.name.is_none() && is_own_name(cache, def, &v) {
                v.name.clear();
            }
            v.fun = fun;
        }
        if let Some(name) = &p.name {
            v.name = name.trim().to_string();
            let taken = def.values.iter().enumerate().any(|(i, o)| i != value && o.name.to_lowercase() == v.name.to_lowercase());
            if taken || cache.fields.iter().any(|f| f.name.to_lowercase() == v.name.to_lowercase()) {
                return Err("Another field is called that. Try a name with a space after it.".into());
            }
        }
        if v.name.is_empty() {
            v.name = value_name(cache, def, v.field, v.fun, Some(value));
        }
        if let Some(show) = p.show {
            v.show = show;
            // As Excel does, unless someone picked another.
            if show.is_percent() && v.format.is_none() {
                v.format = Some(10);
            } else if !show.is_percent() && was.show.is_percent() && v.format == Some(10) {
                v.format = None;
            }
            if show.has_base() && p.base_field.is_none() {
                // The innermost field there is to go along.
                let on = def.rows.iter().rev().chain(def.cols.iter().rev()).find_map(|f| usize::try_from(*f).ok());
                let has = |f: usize| def.rows.contains(&(f as i64)) || def.cols.contains(&(f as i64));
                if !has(v.base_field) || !was.show.has_base() {
                    v.base_field = on.ok_or("Put a field in the rows or columns first")?;
                    v.base_item = PREVIOUS;
                }
            }
        }
        if let Some(f) = p.base_field {
            if f >= def.fields.len() {
                return Err("That field is gone".into());
            }
            v.base_field = f;
        }
        match &p.base_item {
            Some(Base::Item(i)) => v.base_item = *i,
            Some(Base::Named(n)) => v.base_item = if n == "next" { NEXT } else { PREVIOUS },
            None => {}
        }
        if let Some(code) = &p.format {
            v.format = match code.trim() {
                "" | "General" => None,
                code => Some(crate::excel_mut(&mut self.doc).styles.number_format_id(code, shared)),
            };
        }
        let Some(e) = def.root.child_mut(ns::X, "dataFields").and_then(|l| l.elements_mut().nth(value)) else {
            return Err("That value is gone".into());
        };
        write_value(e, &v);
        def.reread();
        Ok(())
    }

    fn set_options(&mut self, open: &mut Open, p: &Options) -> Done {
        if let Some(name) = &p.name {
            let name = name.trim();
            if name.is_empty() || name.chars().count() > 255 {
                return Err("A PivotTable needs a name".into());
            }
            let own = open.def().name.clone();
            if name.to_lowercase() != own.to_lowercase() && self.pivot_names().iter().any(|n| n.to_lowercase() == name.to_lowercase()) {
                return Err("Another PivotTable is called that".into());
            }
            open.steps.extend(self.rename_in_slicers(&own, name));
            let (sheet, at) = (open.table().sheet, open.def().range.start);
            self.charts_renamed(sheet, at, name);
            open.def().root.set_attr("", "name", office_core::formats::xlsx::escape(name));
        }
        if let Some(on) = p.refresh_on_open {
            set_opt(&mut open.cache.root, "refreshOnLoad", on.then(|| "1".into()));
            open.cache_changed = true;
        }
        let def = open.def();
        let root = &mut def.root;
        let mut flag = |k: &str, v: Option<bool>, or: bool| {
            if let Some(v) = v {
                set_opt(root, k, (v != or).then(|| if v { "1" } else { "0" }.into()));
            }
        };
        flag("rowGrandTotals", p.grand_rows, true);
        flag("colGrandTotals", p.grand_columns, true);
        flag("mergeItem", p.merge_labels, false);
        flag("showDrill", p.show_buttons, true);
        flag("showHeaders", p.show_headers, true);
        flag("useAutoFormatting", p.fit_columns, false);
        if let Some(n) = p.indent {
            // How far in each level is, as the file says it.
            root.set_attr("", "indent", if n == 0 { "127".into() } else { (n.min(16) - 1).to_string() });
        }
        if let Some(t) = &p.empty_text {
            set_opt(root, "missingCaption", (!t.is_empty()).then(|| office_core::formats::xlsx::escape(t)));
        }
        if let Some(t) = &p.error_text {
            set_opt(root, "errorCaption", (!t.is_empty()).then(|| office_core::formats::xlsx::escape(t)));
            set_opt(root, "showError", (!t.is_empty()).then(|| "1".into()));
        }
        let looks = [
            ("showRowHeaders", p.row_headers),
            ("showColHeaders", p.column_headers),
            ("showRowStripes", p.row_stripes),
            ("showColStripes", p.column_stripes),
        ];
        if p.style.is_some() || looks.iter().any(|l| l.1.is_some()) {
            let mut info = root.child(ns::X, "pivotTableStyleInfo").cloned().unwrap_or_else(|| {
                let mut e = Element::new(ns::X, "pivotTableStyleInfo");
                for (k, v) in [
                    ("showRowHeaders", "1"),
                    ("showColHeaders", "1"),
                    ("showRowStripes", "0"),
                    ("showColStripes", "0"),
                    ("showLastColumn", "1"),
                ] {
                    e.set_attr("", k, v);
                }
                e
            });
            if let Some(style) = &p.style {
                info.remove_attr("", "name");
                if !style.is_empty() {
                    // It comes first in Excel's files.
                    let rest = std::mem::take(&mut info.attrs);
                    info.set_attr("", "name", style);
                    info.attrs.extend(rest);
                }
            }
            for (k, v) in looks {
                if let Some(v) = v {
                    info.set_attr("", k, if v { "1" } else { "0" });
                }
            }
            root.place(info, ORDER);
        }
        let every = FieldPatch {
            form: p.form,
            subtotals: p.subtotals.map(Subtotals::On),
            on_top: p.on_top,
            repeat: p.repeat,
            blank_rows: p.blank_rows,
            ..Default::default()
        };
        if let Some(form) = p.form {
            let compact = form == Form::Compact;
            for k in ["compact", "compactData"] {
                set_opt(root, k, (!compact).then(|| "0".into()));
            }
            for k in ["outline", "outlineData"] {
                set_opt(root, k, (form != Form::Tabular).then(|| "1".into()));
            }
            set_opt(root, "gridDropZones", None);
        }
        def.reread();
        if every != FieldPatch::default() {
            for f in 0..open.def().fields.len() {
                set_field(open, f, &every)?;
            }
        }
        Ok(())
    }

    /// The names of all the workbook's pivot tables.
    pub(super) fn pivot_names(&self) -> Vec<String> {
        let Some(pkg) = &self.doc.package else { return Vec::new() };
        let parts = (0..self.sheets().len()).flat_map(|s| self.pivot_parts(s));
        let name = |p: String| pkg.xml_shared(&p).ok().and_then(|x| x.root.attr("name").map(office_core::formats::xlsx::unescape));
        parts.filter_map(name).collect()
    }

    /// Slicers and timelines know their tables by name.
    fn rename_in_slicers(&mut self, old: &str, new: &str) -> Vec<crate::view::CStep> {
        let mut steps = Vec::new();
        let Some(pkg) = &mut self.doc.package else { return steps };
        let Ok(main) = pkg.main_part() else { return steps };
        for kind in ["slicerCache", "timelineCache"] {
            for (_, part) in pkg.related(&main, kind).unwrap_or_default() {
                let Ok(mut xml) = pkg.xml(&part) else { continue };
                let mut any = false;
                for list in xml.root.elements_mut().filter(|e| e.local == "pivotTables") {
                    for t in list.elements_mut() {
                        if t.attr("name").map(office_core::formats::xlsx::unescape).as_deref() == Some(old) {
                            t.set_attr("", "name", office_core::formats::xlsx::escape(new));
                            any = true;
                        }
                    }
                }
                if let (true, Ok(before)) = (any, pkg.part(&part).map(<[u8]>::to_vec)) {
                    let after = xml.to_bytes();
                    crate::view::rules::put_part(pkg, &part, &after);
                    steps.push(crate::view::CStep::Part { name: part, before, after });
                }
            }
        }
        steps
    }

    fn set_pivot_filter(&mut self, open: &mut Open, field: usize, f: Option<&FilterSpec>) -> Done {
        let (system, now) = (open.cache.system, self.now);
        let def = open.def();
        let mut list: Vec<Element> = def.root.child(ns::X, "filters").into_iter().flat_map(Element::elements).cloned().collect();
        let by_total = |e: &Element| super::filter::is_by_total(e.attr("type").unwrap_or_default());
        // Excel keeps one of each kind on a field, when someone lets it. Here a new one takes its place.
        list.retain(|e| e.attr("fld") != Some(&field.to_string()));
        if let Some(f) = f {
            let id = list.iter().filter_map(|e| e.attr("id")?.parse::<u32>().ok()).max().unwrap_or(0) + 1;
            let one = write_filter(f, field, id, def.values.len(), system, now)?;
            list.push(one);
            // Those by total count what the others leave.
            list.sort_by_key(by_total);
        }
        place_list(&mut def.root, "filters", list);
        if let Some(e) = def.field_mut(field) {
            set_opt(e, "measureFilter", None);
        }
        def.reread();
        Ok(())
    }

    fn group(&mut self, open: &mut Open, field: usize, by: &GroupBy) -> Done {
        match by {
            GroupBy::Items { items, name } => return group_items(open, field, items, name.as_deref()),
            _ if open.cache.fields[field].group.as_ref().is_some_and(|g| g.discrete().is_some()) => {
                return Err("Ungroup this field first".into());
            }
            _ => {}
        }
        let system = open.cache.system;
        // Grouping a group's field again changes the one under it.
        let base = open.cache.fields[field].group.as_ref().filter(|g| !g.items.is_empty()).map_or(field, |g| g.base);
        if !open.cache.fields[base].database {
            return Err("Only a field of the data can be grouped this way".into());
        }
        open.cache_changed = true;
        if open.cache.share(base) {
            open.records_changed = true;
        }
        let used = open.cache.used(base);
        let own: Vec<Item> = open.cache.fields[base].items.iter().zip(used).filter(|(_, u)| *u).map(|(v, _)| v.clone()).collect();
        let dates = matches!(by, GroupBy::Dates { .. });
        let fits = |v: &Item| matches!((v, dates), (Item::Blank, _) | (Item::Date(_), true) | (Item::Number(_), false));
        let numbers: Vec<f64> = own.iter().filter_map(Item::number).collect();
        if numbers.is_empty() || !own.iter().all(fits) {
            let what = if dates { "dates" } else { "numbers" };
            return Err(format!("This field isn’t all {what}, so it can’t be grouped that way"));
        }
        let (min, max) = numbers.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), n| (a.min(*n), b.max(*n)));
        let blanks = own.contains(&Item::Blank);
        // What's grouped now goes first.
        if open.cache.fields[base].group.is_some() {
            ungroup(open, base, None)?;
        }
        let base_was: Vec<Item> = open.cache.listed(base).to_vec();
        let spans: Vec<Span> = match by {
            GroupBy::Numbers { start, end, step } => {
                vec![Span {
                    unit: None,
                    start: start.unwrap_or(min),
                    end: end.unwrap_or(max),
                    step: *step,
                    auto: (start.is_none(), end.is_none()),
                }]
            }
            GroupBy::Items { .. } => Vec::new(),
            GroupBy::Dates { units, start, end, step } => {
                let day = |t: &Option<String>| match t.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
                    Some(t) => crate::eval::parse_date_text(t, system).map(|n| Some(n.floor())).ok_or(format!("{t} isn’t a date")),
                    None => Ok(None),
                };
                let (start, end) = (day(start)?, day(end)?);
                let auto = (start.is_none(), end.is_none());
                let (start, end) = (start.unwrap_or(min.floor()), end.unwrap_or(max.floor() + 1.0));
                let units: Vec<&'static str> = UNITS.into_iter().filter(|u| units.iter().any(|w| w == u)).collect();
                if units.is_empty() {
                    return Err("Pick at least one of days, months, quarters or years".into());
                }
                let step = step.filter(|s| *s >= 1.0 && units == ["days"]).unwrap_or(1.0);
                units.into_iter().map(|u| Span { unit: Some(u), start, end, step: if u == "days" { step } else { 1.0 }, auto }).collect()
            }
        };
        let name = open.cache.fields[base].name.clone();
        let mut made = Vec::new();
        for (i, span) in spans.into_iter().enumerate() {
            let unit = span.unit;
            let group = Group::span(base, span, blanks, system)?;
            if i == 0 {
                open.cache.fields[base].group = Some(group);
                open.cache.touch(base);
            } else {
                let title = free_name(open, &format!("{} ({name})", unit_name(unit.unwrap_or("years"))));
                made.push(open.cache.add(title, None, Some(group)));
            }
        }
        if let Some(last) = made.last() {
            open.cache.fields[base].group.as_mut().unwrap().parent = Some(*last);
        }
        add_fields(open, made.len());
        for t in &mut open.tables {
            sync_entries(&open.cache, &mut t.def, base, Some(&base_was));
            for f in &made {
                sync_entries(&open.cache, &mut t.def, *f, None);
            }
            t.touched |= is_used(&t.def, base);
        }
        // The bigger groups go outside the smaller ones, where the field is.
        let def = open.def();
        for axis in [Axis::Row, Axis::Col] {
            let list = if axis == Axis::Row { &mut def.rows } else { &mut def.cols };
            if let Some(at) = list.iter().position(|f| *f == base as i64) {
                list.splice(at..at, made.iter().rev().map(|f| *f as i64));
            }
        }
        write_axes(def);
        def.reread();
        Ok(())
    }
}

/// Has filters on dates that move on, such as this month, go by today.
fn move_dates(def: &mut Def, now: f64, system: crate::dates::DateSystem) {
    fn walk(e: &mut Element, now: f64, system: crate::dates::DateSystem) {
        for e in e.elements_mut() {
            if e.local != "dynamicFilter" {
                walk(e, now, system);
            } else if let Some((from, to)) = e.attr("type").and_then(|k| super::filter::moving(k, now, system)) {
                e.set_attr("", "val", office_core::model::format_number(from));
                e.set_attr("", "maxVal", office_core::model::format_number(to));
            }
        }
    }
    if let Some(filters) = def.root.child_mut(ns::X, "filters") {
        walk(filters, now, system);
        def.reread();
    }
}

/// A name for a new field that none has.
fn free_name(open: &Open, name: &str) -> String {
    let taken = |n: &str| open.cache.fields.iter().any(|f| f.name.to_lowercase() == n.to_lowercase());
    std::iter::once(name.to_string()).chain((2..).map(|i| format!("{name}{i}"))).find(|n| !taken(n)).unwrap()
}

fn is_used(def: &Def, field: usize) -> bool {
    let f = field as i64;
    def.rows.contains(&f)
        || def.cols.contains(&f)
        || def.pages.iter().any(|p| p.field == field)
        || def.values.iter().any(|v| v.field == field)
}

/// A list with the one at `from` at `to` instead.
fn moved<T>(mut list: Vec<T>, from: usize, to: usize) -> Vec<T> {
    let one = list.remove(from);
    list.insert(to.min(list.len()), one);
    list
}

fn take_out(def: &mut Def, field: i64) {
    def.rows.retain(|f| *f != field);
    def.cols.retain(|f| *f != field);
    def.pages.retain(|p| p.field as i64 != field);
}

/// What Excel calls a value: `Sum of Sales`.
pub fn value_name(cache: &super::cache::Cache, def: &Def, field: usize, fun: Fun, but: Option<usize>) -> String {
    let words = match fun {
        Fun::CountNums => "Count",
        f => f.label(),
    };
    let name = format!("{words} of {}", field_name(cache, def, field));
    let taken = |n: &str| {
        def.values.iter().enumerate().any(|(i, v)| Some(i) != but && v.name.to_lowercase() == n.to_lowercase())
            || cache.fields.iter().any(|f| f.name.to_lowercase() == n.to_lowercase())
    };
    std::iter::once(name.clone()).chain((2..).map(|i| format!("{name}{i}"))).find(|n| !taken(n)).unwrap()
}

/// Whether a value still has the name Excel gave it.
fn is_own_name(cache: &super::cache::Cache, def: &Def, v: &super::def::Value) -> bool {
    let of = format!(" of {}", field_name(cache, def, v.field));
    let rest = Fun::ALL.iter().find_map(|f| v.name.strip_prefix(f.label())?.strip_prefix(&of));
    rest.is_some_and(|r| r.chars().all(|c| c.is_ascii_digit()))
}

fn place(open: &mut Open, field: i64, area: Area, at: Option<usize>, fun: Option<Fun>) -> Done {
    let own = usize::try_from(field).ok();
    if own.is_none() && (field != DATA || !matches!(area, Area::Rows | Area::Columns)) || own.is_some_and(|f| f >= open.cache.fields.len())
    {
        return Err("That can’t go there".into());
    }
    if let Some(f) = own {
        let calculated = open.cache.fields[f].formula.is_some();
        if calculated && area != Area::Values {
            return Err("A calculated field can only be a value".into());
        }
        if area == Area::Values {
            // Numbers are added up, and anything else counted.
            let numbers = calculated || {
                let column = &open.cache.fields[f];
                let used = open.cache.used(f);
                let own: Vec<&Item> = match &column.column {
                    super::cache::Column::Own(v) => v.iter().collect(),
                    _ => column.items.iter().zip(&used).filter(|(_, u)| **u).map(|(v, _)| v).collect(),
                };
                !own.is_empty() && own.iter().all(|v| matches!(v, Item::Number(_)))
            };
            let fun = fun.unwrap_or(if numbers { Fun::Sum } else { Fun::Count });
            let (cache, at_table) = (&open.cache, open.at);
            let def = &mut open.tables[at_table].def;
            let name = value_name(cache, def, f, fun, None);
            let v = super::def::Value { field: f, name, fun, show: ShowAs::Normal, base_field: 0, base_item: 0, format: None };
            let mut e = Element::new(ns::X, "dataField");
            write_value(&mut e, &v);
            let mut list: Vec<Element> = def.root.child(ns::X, "dataFields").into_iter().flat_map(Element::elements).cloned().collect();
            list.push(e);
            let last = list.len() - 1;
            place_list(&mut def.root, "dataFields", list);
            def.values.push(v);
            values_on_axis(def);
            write_axes(def);
            def.reread();
            if let Some(to) = at.filter(|to| *to < last) {
                let order = moved((0..=last as u32).collect(), last, to);
                put_values(def, &order);
            }
            return Ok(());
        }
        if open.cache.share(f) {
            (open.cache_changed, open.records_changed) = (true, true);
        }
    }
    let (cache, table) = (&open.cache, open.at);
    let def = &mut open.tables[table].def;
    if let Some(f) = own {
        if def.fields[f].entries.is_empty() {
            sync_entries(cache, def, f, None);
        }
    }
    let page = def.pages.iter().find(|p| p.field as i64 == field).cloned();
    take_out(def, field);
    let into = |list: &mut Vec<i64>| {
        // Beside the values, they stay innermost.
        let end = list.iter().rposition(|f| *f == DATA).filter(|i| *i + 1 == list.len() && field != DATA).unwrap_or(list.len());
        list.insert(at.unwrap_or(end).min(list.len()), field);
    };
    match area {
        Area::Rows => into(&mut def.rows),
        Area::Columns => into(&mut def.cols),
        _ => {
            let page = page.unwrap_or(super::def::Page { field: field as usize, item: None });
            let end = def.pages.len();
            def.pages.insert(at.unwrap_or(end).min(end), page);
        }
    }
    write_axes(def);
    def.reread();
    if own.is_some_and(|f| def.fields[f].all) && area != Area::Filters {
        // Only when someone asks do items without data show.
        if let Some(e) = def.field_mut(own.unwrap()) {
            e.set_attr("", "showAll", "0");
        }
        def.reread();
    }
    Ok(())
}

/// Two values or more are a level of their own, of the columns unless someone says.
fn values_on_axis(def: &mut Def) {
    let there = def.rows.contains(&DATA) || def.cols.contains(&DATA);
    if def.values.len() > 1 && !there {
        if def.on("dataOnRows", false) {
            def.rows.push(DATA);
        } else {
            def.cols.push(DATA);
        }
    } else if def.values.len() < 2 {
        def.rows.retain(|f| *f != DATA);
        def.cols.retain(|f| *f != DATA);
    }
}

/// Puts a table's values in another order, without those that aren't in it.
fn put_values(def: &mut Def, order: &[u32]) {
    let list: Vec<Element> = def.root.child(ns::X, "dataFields").into_iter().flat_map(Element::elements).cloned().collect();
    let new: Vec<Element> = order.iter().filter_map(|i| list.get(*i as usize).cloned()).collect();
    place_list(&mut def.root, "dataFields", new);
    follow_values(def, order);
}

/// Has what goes by a value's place follow it to where `order` has it.
fn follow_values(def: &mut Def, order: &[u32]) {
    let to = |i: u32| order.iter().position(|o| *o == i).map(|p| p as u32);
    // Formats, sorts and filters go by a value's place.
    follow_items(&mut def.root, super::def::DATA_REF as usize, &to);
    if let Some(filters) = def.root.child_mut(ns::X, "filters") {
        filters.children.retain_mut(|n| {
            let Node::Element(f) = n else { return true };
            let Some(was) = f.attr("iMeasureFld").and_then(|v| v.parse().ok()) else { return true };
            to(was).is_some_and(|now| {
                f.set_attr("", "iMeasureFld", now.to_string());
                true
            })
        });
        let left: Vec<Element> = filters.elements().cloned().collect();
        place_list(&mut def.root, "filters", left);
    }
    // One sorted by a value that's gone is in the order of its names again.
    let was_sorted: Vec<usize> = (0..def.fields.len())
        .filter(|f| def.fields[*f].sort.as_ref().and_then(|s| s.by.as_ref()).is_some_and(|(v, _)| to(*v as u32).is_none()))
        .collect();
    for f in was_sorted {
        if let Some(e) = def.field_mut(f) {
            e.remove_children(ns::X, "autoSortScope");
            e.set_attr("", "sortType", "ascending");
        }
    }
    def.reread();
    values_on_axis(def);
    write_axes(def);
    def.reread();
}

fn write_value(e: &mut Element, v: &super::def::Value) {
    e.set_attr("", "name", office_core::formats::xlsx::escape(&v.name));
    e.set_attr("", "fld", v.field.to_string());
    set_opt(e, "subtotal", (v.fun != Fun::Sum).then(|| v.fun.attr().into()));
    set_opt(e, "showDataAs", (v.show != ShowAs::Normal && !v.show.is_new()).then(|| v.show.name().into()));
    e.set_attr("", "baseField", v.base_field.to_string());
    e.set_attr("", "baseItem", v.base_item.to_string());
    set_opt(e, "numFmtId", v.format.map(|f| f.to_string()));
    let new = v.show.is_new().then(|| {
        let mut x = Element::new(X14, "dataField").with_attr("", "pivotShowAs", v.show.name());
        x.prefix = Some("x14".into());
        x
    });
    set_extension(e, VALUE_EXT, new);
}

/// Puts something newer than the format in an element's list of extensions, or takes it out.
pub fn set_extension(e: &mut Element, uri: &str, what: Option<Element>) {
    let mut list = e.child(ns::X, "extLst").cloned().unwrap_or_else(|| Element::new(ns::X, "extLst"));
    list.children.retain(|n| !matches!(n, Node::Element(x) if x.attr("uri").is_some_and(|u| u.eq_ignore_ascii_case(uri))));
    if let Some(what) = what {
        let mut ext = Element::new(ns::X, "ext").with_attr("", "uri", uri);
        // The prefix it comes with.
        ext.declare(Some(what.prefix.as_deref().unwrap_or("x14")), what.ns.as_deref().unwrap_or(X14));
        list.children.insert(0, Node::Element(ext.with_child(what)));
    }
    e.remove_children(ns::X, "extLst");
    if list.elements().next().is_some() {
        e.push(list);
    }
}

fn set_field(open: &mut Open, field: usize, p: &FieldPatch) -> Done {
    let (cache, table) = (&open.cache, open.at);
    let def = &mut open.tables[table].def;
    if let Some(name) = &p.name {
        let name = name.trim();
        let taken = (0..def.fields.len()).any(|f| f != field && field_name(cache, def, f).to_lowercase() == name.to_lowercase());
        if taken || def.values.iter().any(|v| v.name.to_lowercase() == name.to_lowercase()) {
            return Err("Another field is called that".into());
        }
        let own = cache.fields[field].name.clone();
        let e = def.field_mut(field).ok_or("That field is gone")?;
        set_opt(e, "name", (!name.is_empty() && name != own).then(|| office_core::formats::xlsx::escape(name)));
    }
    let axis = def.rows.contains(&(field as i64)) || def.cols.contains(&(field as i64));
    let mut functions = def.fields[field].functions.clone();
    let mut subtotals = def.fields[field].subtotals;
    let e = def.field_mut(field).ok_or("That field is gone")?;
    if let Some(s) = &p.subtotals {
        (subtotals, functions) = match s {
            Subtotals::On(on) => (*on, Vec::new()),
            Subtotals::These(f) => (!f.is_empty(), Fun::ALL.into_iter().filter(|x| f.contains(x)).collect()),
        };
        for f in Fun::ALL {
            set_opt(e, f.flag(), functions.contains(&f).then(|| "1".into()));
        }
        // Excel leaves it out beside functions of its own.
        set_opt(e, "defaultSubtotal", (!subtotals).then(|| "0".into()));
    }
    let mut flag = |k: &str, v: Option<bool>, or: bool| {
        if let Some(v) = v {
            set_opt(e, k, (v != or).then(|| if v { "1" } else { "0" }.into()));
        }
    };
    flag("subtotalTop", p.on_top, true);
    flag("insertBlankRow", p.blank_rows, false);
    flag("compact", p.form.map(|f| f == Form::Compact), true);
    flag("outline", p.form.map(|f| f != Form::Tabular), true);
    if let Some(all) = p.show_empty {
        e.set_attr("", "showAll", if all { "1" } else { "0" });
    }
    if let Some(repeat) = p.repeat {
        let x = repeat.then(|| {
            let mut x = Element::new(X14, "pivotField").with_attr("", "fillDownLabels", "1");
            x.prefix = Some("x14".into());
            x
        });
        set_extension(e, FIELD_EXT, x);
    }
    def.reread();
    if p.subtotals.is_some() {
        (def.fields[field].subtotals, def.fields[field].functions) = (subtotals, functions);
        write_entries(def, field);
        def.reread();
    }
    // One field with its own form takes the whole table out of the compact one.
    if p.form.is_some_and(|f| f != Form::Compact) && axis {
        let compact = def.rows.iter().chain(&def.cols).filter_map(|f| usize::try_from(*f).ok()).any(|f| def.fields[f].compact);
        if !compact {
            set_opt(&mut def.root, "compact", Some("0".into()));
            set_opt(&mut def.root, "compactData", Some("0".into()));
            def.reread();
        }
    }
    Ok(())
}

fn set_sort(def: &mut Def, field: usize, down: Option<bool>, by: Option<usize>, at: &[(usize, u32)]) {
    let Some(e) = def.field_mut(field) else { return };
    set_opt(e, "sortType", down.map(|d| if d { "descending" } else { "ascending" }.into()));
    e.remove_children(ns::X, "autoSortScope");
    if let Some(by) = by.filter(|_| down.is_some()) {
        let x = |n: &str| Element::new(ns::X, n);
        let reference = |field: String, item: String| {
            x("reference")
                .with_attr("", "field", field)
                .with_attr("", "count", "1")
                .with_attr("", "selected", "0")
                .with_child(x("x").with_attr("", "v", item))
        };
        let mut references = x("references")
            .with_attr("", "count", (at.len() + 1).to_string())
            .with_child(reference(super::def::DATA_REF.to_string(), by.to_string()));
        for (field, item) in at {
            references = references.with_child(reference(field.to_string(), item.to_string()));
        }
        let area = x("pivotArea")
            .with_attr("", "dataOnly", "0")
            .with_attr("", "outline", "0")
            .with_attr("", "fieldPosition", "0")
            .with_child(references);
        e.place(x("autoSortScope").with_child(area), &[&["items"], &["autoSortScope"], &["extLst"]]);
    }
    def.reread();
}

fn sort(open: &mut Open, field: usize, down: Option<bool>, by: Option<usize>, at: &[(usize, u32)]) -> Done {
    let (cache, table) = (&open.cache, open.at);
    let def = &mut open.tables[table].def;
    if by.is_some_and(|v| v >= def.values.len()) {
        return Err("That value is gone".into());
    }
    set_sort(def, field, down, by, at);
    if let Some(down) = down {
        let mut entries = entries_of(def, field);
        sort_entries(cache, field, down && by.is_none(), &mut entries);
        put_entries(def, field, entries);
    }
    Ok(())
}

fn pick(open: &mut Open, field: usize, hidden: &[u32]) -> Done {
    let def = open.def();
    let left = def.fields[field]
        .entries
        .iter()
        .enumerate()
        .filter(|(i, e)| matches!(e, Entry::Value { missing: false, .. }) && !hidden.contains(&(*i as u32)));
    if left.count() == 0 && !hidden.is_empty() {
        return Err("Something has to show. Pick at least one.".into());
    }
    for (i, e) in def.fields[field].entries.iter_mut().enumerate() {
        if let Entry::Value { hidden: is, .. } = e {
            *is = hidden.contains(&(i as u32));
        }
    }
    let paged = def.pages.iter().any(|p| p.field == field);
    for p in def.pages.iter_mut().filter(|p| p.field == field) {
        p.item = None;
    }
    if paged {
        // One alone is what the filter over the table names.
        let left: Vec<u32> = (0..def.fields[field].entries.len() as u32)
            .filter(|i| matches!(def.fields[field].entries[*i as usize], Entry::Value { hidden: false, missing: false, .. }))
            .collect();
        let several = left.len() != 1 && !hidden.is_empty();
        if left.len() == 1 && !hidden.is_empty() {
            def.pages.iter_mut().filter(|p| p.field == field).for_each(|p| p.item = Some(left[0]));
            for e in &mut def.fields[field].entries {
                if let Entry::Value { hidden, .. } = e {
                    *hidden = false;
                }
            }
        }
        if let Some(e) = def.field_mut(field) {
            set_opt(e, "multipleItemSelectionAllowed", several.then(|| "1".into()));
        }
    }
    write_entries(def, field);
    write_axes(def);
    def.reread();
    Ok(())
}

fn rename_item(open: &mut Open, field: usize, item: u32, name: &str) -> Done {
    let (cache, table) = (&open.cache, open.at);
    let def = &mut open.tables[table].def;
    let name = name.trim();
    if name.is_empty() {
        return Err("An item needs a name".into());
    }
    let own = Words::default().blank;
    let count = def.fields[field].entries.len() as u32;
    if (0..count).any(|i| i != item && label_text(cache, def, field, i, &own).to_lowercase() == name.to_lowercase()) {
        return Err("Another item of this field is called that".into());
    }
    let Some(Entry::Value { name: is, .. }) = def.fields[field].entries.get_mut(item as usize) else {
        return Err("That item is gone".into());
    };
    *is = None;
    let same = label_text(cache, def, field, item, &own) == name;
    if let (false, Some(Entry::Value { name: is, .. })) = (same, def.fields[field].entries.get_mut(item as usize)) {
        *is = Some(name.to_string());
    }
    write_entries(def, field);
    def.reread();
    Ok(())
}

fn write_filter(
    f: &FilterSpec,
    field: usize,
    id: u32,
    values: usize,
    system: crate::dates::DateSystem,
    now: Option<f64>,
) -> Result<Element, String> {
    let x = |n: &str| Element::new(ns::X, n);
    let mut e = x("filter")
        .with_attr("", "fld", field.to_string())
        .with_attr("", "type", &f.kind)
        .with_attr("", "evalOrder", "-1")
        .with_attr("", "id", id.to_string());
    let mut column = x("filterColumn").with_attr("", "colId", "0");
    let kind = f.kind.as_str();
    let by_total = super::filter::is_by_total(kind);
    if by_total {
        let value = f.value.unwrap_or(0);
        if value >= values {
            return Err("Put a value in the PivotTable first, to filter by".into());
        }
        e.set_attr("", "iMeasureFld", value.to_string());
    }
    let need = |t: &str| if t.trim().is_empty() { Err("Type something to filter by".to_string()) } else { Ok(t.trim().to_string()) };
    let number = |t: &str| {
        let n = need(t)?.parse::<f64>().ok().or_else(|| crate::eval::text_number(t));
        n.map(office_core::model::format_number).ok_or(format!("{t} isn’t a number"))
    };
    if matches!(kind, "count" | "percent" | "sum") {
        let n = number(&f.first)?;
        let mut top = x("top10");
        set_opt(&mut top, "top", f.bottom.then(|| "0".into()));
        set_opt(&mut top, "percent", (kind == "percent").then(|| "1".into()));
        top.set_attr("", "val", &n);
        top.set_attr("", "filterVal", n);
        column.push(top);
    } else if let Some(kind) = Some(kind).filter(|k| !k.starts_with("caption") && !k.starts_with("value") && !k.starts_with("date")) {
        let mut one = x("dynamicFilter").with_attr("", "type", kind);
        if let Some((from, to)) = now.and_then(|now| super::filter::moving(kind, now, system)) {
            one.set_attr("", "val", office_core::model::format_number(from));
            one.set_attr("", "maxVal", office_core::model::format_number(to));
            column.push(one);
            e.push(x("autoFilter").with_attr("", "ref", "A1").with_child(column));
            return Ok(e);
        }
        let known = |p: char, most: u32| kind.strip_prefix(p).and_then(|n| n.parse::<u32>().ok()).is_some_and(|n| (1..=most).contains(&n));
        if !known('M', 12) && !known('Q', 4) {
            return Err(format!("{kind} isn’t a filter Writan knows"));
        }
        column.push(one);
    } else {
        let dates = kind.starts_with("date");
        let captions = kind.starts_with("caption");
        let how = kind.trim_start_matches("caption").trim_start_matches("value").trim_start_matches("date");
        let value = |t: &str| -> Result<String, String> {
            if captions {
                return need(t);
            }
            if !dates {
                return number(t);
            }
            crate::eval::parse_date_text(&need(t)?, system)
                .map(|n| office_core::model::format_number(n.floor()))
                .ok_or(format!("{t} isn’t a date"))
        };
        let first = value(&f.first)?;
        if captions {
            e.set_attr("", "stringValue1", office_core::formats::xlsx::escape(&first));
        }
        let operator = |how: &str| match how {
            "Equal" | "BeginsWith" | "EndsWith" | "Contains" => Some(None),
            "NotEqual" | "NotBeginsWith" | "NotEndsWith" | "NotContains" => Some(Some("notEqual")),
            "GreaterThan" | "NewerThan" => Some(Some("greaterThan")),
            "GreaterThanOrEqual" | "NewerThanOrEqual" => Some(Some("greaterThanOrEqual")),
            "LessThan" | "OlderThan" => Some(Some("lessThan")),
            "LessThanOrEqual" | "OlderThanOrEqual" => Some(Some("lessThanOrEqual")),
            _ => None,
        };
        let with_stars = |t: &str| match how.trim_start_matches("Not") {
            "BeginsWith" => format!("{t}*"),
            "EndsWith" => format!("*{t}"),
            "Contains" => format!("*{t}*"),
            _ => t.to_string(),
        };
        let one = |op: Option<&str>, v: String| {
            let mut c = x("customFilter");
            set_opt(&mut c, "operator", op.map(str::to_string));
            c.with_attr("", "val", v)
        };
        let mut list = x("customFilters");
        if matches!(how, "Between" | "NotBetween") {
            let second = value(&f.second)?;
            if captions {
                e.set_attr("", "stringValue2", office_core::formats::xlsx::escape(&second));
            }
            let within = how == "Between";
            set_opt(&mut list, "and", within.then(|| "1".into()));
            list.push(one(Some(if within { "greaterThanOrEqual" } else { "lessThan" }), first));
            list.push(one(Some(if within { "lessThanOrEqual" } else { "greaterThan" }), second));
        } else {
            let op = operator(how).ok_or(format!("{kind} isn’t a filter Writan knows"))?;
            list.push(one(op, with_stars(&first)));
        }
        column.push(list);
    }
    e.push(x("autoFilter").with_attr("", "ref", "A1").with_child(column));
    Ok(e)
}

// ---- fields that come and go ----

/// Gives every table the fields the cache got at its end.
fn add_fields(open: &mut Open, count: usize) {
    let total = open.cache.fields.len();
    let same: Vec<Option<usize>> = (0..total - count).map(Some).collect();
    for t in &mut open.tables {
        follow_fields(&mut t.def, &same, total);
        // Every table lists them, even those that don't show them.
        t.touched |= count > 0;
    }
}

/// Follows the cache's fields to where they are now.
fn follow_cache(open: &mut Open, at: &[Option<usize>], was: &[Vec<Item>]) {
    let total = open.cache.fields.len();
    for t in &mut open.tables {
        follow_fields(&mut t.def, at, total);
        for (old, now) in at.iter().enumerate() {
            let Some(now) = *now else { continue };
            if !t.def.fields[now].entries.is_empty() || is_used(&t.def, now) {
                sync_entries(&open.cache, &mut t.def, now, Some(&was[old]));
            }
        }
    }
}

/// Has a table's definition follow its fields: `at` says where each is now, of `total`.
fn follow_fields(def: &mut Def, at: &[Option<usize>], total: usize) {
    let to = |f: usize| at.get(f).copied().flatten();
    let old: Vec<Element> = def.root.child(ns::X, "pivotFields").into_iter().flat_map(Element::elements).cloned().collect();
    // A new one is like the others.
    let mut plain = Element::new(ns::X, "pivotField");
    if let Some(like) = old.first() {
        for k in ["compact", "outline", "subtotalTop", "includeNewItemsInFilter"] {
            set_opt(&mut plain, k, like.attr(k).map(str::to_string));
        }
    }
    plain.set_attr("", "showAll", "0");
    let mut new: Vec<Element> = vec![plain; total];
    for (i, e) in old.into_iter().enumerate() {
        if let Some(slot) = to(i).and_then(|i| new.get_mut(i)) {
            *slot = e;
        }
    }
    place_list(&mut def.root, "pivotFields", new);
    let follow = |list: &[i64]| -> Vec<i64> {
        list.iter().filter_map(|f| if *f == DATA { Some(DATA) } else { to(usize::try_from(*f).ok()?).map(|f| f as i64) }).collect()
    };
    (def.rows, def.cols) = (follow(&def.rows), follow(&def.cols));
    let pages: Vec<(usize, Option<u32>)> = def.pages.iter().filter_map(|p| Some((to(p.field)?, p.item))).collect();
    // Their markup goes by the field's number, so each gets its own back.
    let mut own: Vec<Element> = def.root.child(ns::X, "pageFields").into_iter().flat_map(Element::elements).cloned().collect();
    own.retain_mut(|e| {
        let now = e.attr("fld").and_then(|v| v.parse().ok()).and_then(to);
        now.is_some_and(|f| {
            e.set_attr("", "fld", f.to_string());
            true
        })
    });
    place_list(&mut def.root, "pageFields", own);
    def.pages = pages.into_iter().map(|(field, item)| super::def::Page { field, item }).collect();
    let mut kept = Vec::new();
    let mut values: Vec<Element> = Vec::new();
    for (i, e) in def.root.child(ns::X, "dataFields").into_iter().flat_map(Element::elements).enumerate() {
        let Some(f) = e.attr("fld").and_then(|v| v.parse().ok()).and_then(to) else { continue };
        let mut e = e.clone();
        e.set_attr("", "fld", f.to_string());
        let base = e.attr("baseField").and_then(|v| v.parse().ok()).and_then(to).unwrap_or(0);
        e.set_attr("", "baseField", base.to_string());
        values.push(e);
        kept.push(i as u32);
    }
    let order = kept.clone();
    let gone = kept.len() < def.values.len();
    place_list(&mut def.root, "dataFields", values);
    if let Some(filters) = def.root.child_mut(ns::X, "filters") {
        filters.children.retain_mut(|n| {
            let Node::Element(e) = n else { return true };
            let now = e.attr("fld").and_then(|v| v.parse().ok()).and_then(to);
            now.is_some_and(|f| {
                e.set_attr("", "fld", f.to_string());
                true
            })
        });
        let left: Vec<Element> = filters.elements().cloned().collect();
        place_list(&mut def.root, "filters", left);
    }
    follow_references(&mut def.root, &to);
    // Which fields are values goes by the ones left.
    def.values.retain({
        let mut i = 0;
        move |_| {
            i += 1;
            kept.contains(&(i - 1))
        }
    });
    let values: Vec<usize> = def.values.iter().map(|v| to(v.field).unwrap_or(0)).collect();
    def.values.iter_mut().zip(values).for_each(|(v, f)| v.field = f);
    write_axes(def);
    def.reread();
    if gone {
        follow_values(def, &order);
    }
}

/// Has formats and the like follow the fields they're for. One for a field that's gone goes.
fn follow_references(root: &mut Element, to: &impl Fn(usize) -> Option<usize>) {
    let number = |e: &Element, k: &str| e.attr(k).and_then(|v| v.parse::<usize>().ok());
    let data = super::def::DATA_REF as usize;
    fn gone(e: &Element, to: &impl Fn(usize) -> Option<usize>) -> bool {
        let of = |e: &Element| e.attr("field").and_then(|v| v.parse::<usize>().ok()).filter(|f| *f != super::def::DATA_REF as usize);
        matches!(e.local.as_str(), "reference" | "pivotArea") && of(e).is_some_and(|f| to(f).is_none()) || e.elements().any(|e| gone(e, to))
    }
    for name in ["formats", "conditionalFormats", "chartFormats"] {
        if let Some(list) = root.child_mut(ns::X, name) {
            list.children.retain(|n| !matches!(n, Node::Element(e) if gone(e, to)));
            let left: Vec<Element> = list.elements().cloned().collect();
            place_list(root, name, left);
        }
    }
    fn walk(e: &mut Element, f: &impl Fn(&mut Element)) {
        if matches!(e.local.as_str(), "reference" | "pivotArea") {
            f(e);
        }
        e.elements_mut().for_each(|e| walk(e, f));
    }
    walk(root, &|e| {
        if let Some(now) = number(e, "field").filter(|f| *f != data).and_then(to) {
            e.set_attr("", "field", now.to_string());
        }
    });
}

/// Takes a field out of the cache and every table made from it.
fn drop_field(open: &mut Open, field: usize) {
    open.cache.fields.remove(field);
    let at: Vec<Option<usize>> =
        (0..=open.cache.fields.len()).map(|f| if f == field { None } else { Some(f - usize::from(f > field)) }).collect();
    for i in 0..open.cache.fields.len() {
        let Some(g) = &mut open.cache.fields[i].group else { continue };
        let (base, parent) = (at.get(g.base).copied().flatten().unwrap_or(g.base), g.parent.and_then(|p| at.get(p).copied().flatten()));
        if (base, parent) != (g.base, g.parent) {
            (g.base, g.parent) = (base, parent);
            open.cache.touch(i);
        }
    }
    open.cache_changed = true;
    let total = open.cache.fields.len();
    for t in &mut open.tables {
        follow_fields(&mut t.def, &at, total);
        t.touched = true;
    }
}

/// Puts items someone picked in a group, in a field of their own outside theirs.
fn group_items(open: &mut Open, field: usize, items: &[u32], name: Option<&str>) -> Done {
    let places: Vec<u32> = items.iter().filter_map(|i| open.def().fields[field].value(*i).map(|v| v.0)).collect();
    if places.len() < 2 {
        return Err("Pick at least two items to group".into());
    }
    if open.cache.fields[field].group.as_ref().is_some_and(|g| !g.items.is_empty() && g.discrete().is_none()) {
        return Err("Ungroup this field first".into());
    }
    open.cache_changed = true;
    let listed = open.cache.listed(field).to_vec();
    let parent = open.cache.fields[field].group.as_ref().and_then(|g| g.parent);
    let over = match parent.filter(|p| open.cache.fields[*p].group.as_ref().is_some_and(|g| g.discrete().is_some())) {
        Some(p) => p,
        None => {
            // To begin with, each is in a group of its own.
            let map = (0..listed.len() as u32).collect();
            let title = free_name(open, &format!("{}2", open.cache.fields[field].name));
            let group = Group { base: field, parent: None, kind: Kind::Picked(map), items: listed.clone() };
            let made = open.cache.add(title, None, Some(group));
            match &mut open.cache.fields[field].group {
                Some(g) => g.parent = Some(made),
                none => *none = Some(Group { base: usize::MAX, parent: Some(made), kind: Kind::Only, items: Vec::new() }),
            }
            open.cache.touch(field);
            add_fields(open, 1);
            made
        }
    };
    let was = open.cache.listed(over).to_vec();
    let g = open.cache.fields[over].group.as_mut().unwrap();
    let taken = |n: &str| g.items.iter().any(|i| matches!(i, Item::Text(t) if t.eq_ignore_ascii_case(n)));
    let title = match name.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) if taken(n) => return Err("Another group is called that".into()),
        Some(n) => n.to_string(),
        None => (1..).map(|i| format!("Group{i}")).find(|n| !taken(n)).unwrap(),
    };
    let Kind::Picked(map) = &mut g.kind else { return Err("Ungroup this field first".into()) };
    let new = g.items.len() as u32;
    g.items.push(Item::Text(title.into()));
    for p in places {
        if let Some(slot) = map.get_mut(p as usize) {
            *slot = new;
        }
    }
    tidy(g);
    open.cache.touch(over);
    relist(open, over, &was);
    let def = open.def();
    if !is_used(def, over) {
        for list in [&mut def.rows, &mut def.cols] {
            if let Some(at) = list.iter().position(|f| *f == field as i64) {
                list.insert(at, over as i64);
            }
        }
        write_axes(def);
        def.reread();
        // As Excel does: the group sums up nothing until someone asks.
        set_field(open, over, &FieldPatch { subtotals: Some(Subtotals::On(false)), ..Default::default() })?;
    }
    Ok(())
}

/// Takes groups nothing is in out of a field of groups.
fn tidy(g: &mut Group) {
    let Kind::Picked(map) = &mut g.kind else { return };
    let mut at: Vec<Option<u32>> = vec![None; g.items.len()];
    let mut items = Vec::new();
    for (i, item) in g.items.iter().enumerate() {
        if map.contains(&(i as u32)) {
            at[i] = Some(items.len() as u32);
            items.push(item.clone());
        }
    }
    map.iter_mut().for_each(|m| *m = at[*m as usize].unwrap_or(0));
    g.items = items;
}

/// Has every table list a field's groups as they are now.
fn relist(open: &mut Open, field: usize, was: &[Item]) {
    for t in &mut open.tables {
        sync_entries(&open.cache, &mut t.def, field, Some(was));
        t.touched = true;
    }
}

/// Takes groups apart: those of some items, or all of a field's.
fn ungroup(open: &mut Open, field: usize, items: Option<&[u32]>) -> Done {
    let Some(g) = open.cache.fields[field].group.clone() else { return Err("This field has no groups".into()) };
    open.cache_changed = true;
    if g.discrete().is_some() {
        if let Some(items) = items {
            let places: Vec<u32> = items.iter().filter_map(|i| open.def().fields[field].value(*i).map(|v| v.0)).collect();
            let was = open.cache.listed(field).to_vec();
            let under = open.cache.listed(g.base).to_vec();
            let own = open.cache.fields[field].group.as_mut().unwrap();
            let Kind::Picked(map) = &mut own.kind else { unreachable!() };
            for (i, slot) in map.iter_mut().enumerate().filter(|(_, s)| places.contains(s)) {
                *slot = own.items.len() as u32;
                own.items.push(under.get(i).cloned().unwrap_or(Item::Blank));
            }
            tidy(own);
            let left = own.items.len() < under.len();
            open.cache.touch(field);
            if left {
                relist(open, field, &was);
                return Ok(());
            }
        }
        // Nothing is grouped any more. A field of groups over this one goes too.
        if let Some(over) = g.parent {
            ungroup(open, over, None)?;
        }
        if let Some(b) = open.cache.fields.get_mut(g.base).and_then(|b| b.group.as_mut()) {
            b.parent = None;
            if b.kind == Kind::Only {
                open.cache.fields[g.base].group = None;
            }
            open.cache.touch(g.base);
        }
        drop_field(open, field);
        return Ok(());
    }
    if g.items.is_empty() {
        let over = g.parent.ok_or("This field has no groups")?;
        return ungroup(open, over, items);
    }
    // Dates and numbers: all the fields made of the same one go.
    let mut base = g.base;
    let mut others: Vec<usize> = (0..open.cache.fields.len())
        .filter(|f| {
            *f != base
                && open.cache.fields[*f].group.as_ref().is_some_and(|o| o.base == base && o.discrete().is_none() && !o.items.is_empty())
        })
        .collect();
    others.reverse();
    open.cache.fields[base].group = None;
    open.cache.touch(base);
    // Its groups' places mean nothing among its own values, so they're listed anew.
    for t in &mut open.tables {
        t.def.fields[base].entries.clear();
        for p in t.def.pages.iter_mut().filter(|p| p.field == base) {
            p.item = None;
        }
        sync_entries(&open.cache, &mut t.def, base, None);
        t.touched = true;
    }
    for f in others {
        // Someone who had only the years sees the dates again.
        for t in &mut open.tables {
            if !is_used(&t.def, base) {
                for list in [&mut t.def.rows, &mut t.def.cols] {
                    if let Some(at) = list.iter().position(|x| *x == f as i64) {
                        list.insert(at, base as i64);
                    }
                }
                write_axes(&mut t.def);
                t.def.reread();
            }
        }
        drop_field(open, f);
        base -= usize::from(f < base);
    }
    Ok(())
}

/// Adds or changes a calculated field, or takes one out.
fn calculate(open: &mut Open, field: Option<usize>, name: &str, formula: &str) -> Done {
    let name = name.trim();
    let formula = formula.trim().trim_start_matches('=').trim();
    if let Some(f) = field {
        if open.cache.fields.get(f).is_none_or(|f| f.formula.is_none()) {
            return Err("That isn’t a calculated field".into());
        }
        if formula.is_empty() {
            drop_field(open, f);
            return Ok(());
        }
    }
    if name.is_empty() || formula.is_empty() {
        return Err("A calculated field needs a name and a formula".into());
    }
    if open.cache.fields.iter().enumerate().any(|(i, f)| Some(i) != field && f.name.to_lowercase() == name.to_lowercase()) {
        return Err("Another field is called that".into());
    }
    // Every name in it has to be a field's.
    let mut unknown = None;
    let names: HashMap<String, usize> = open.cache.fields.iter().enumerate().map(|(i, f)| (f.name.trim().to_lowercase(), i)).collect();
    let plain = super::tally::rewrite_fields(formula, |n| {
        let low = n.trim().to_lowercase();
        if matches!(low.as_str(), "true" | "false") {
            return None;
        }
        match names.get(&low) {
            Some(f) if Some(*f) == field => unknown = Some(format!("{n} can’t use itself")),
            Some(_) => {}
            None => unknown = Some(format!("There’s no field called {n}")),
        }
        Some("1".into())
    });
    if let Some(why) = unknown {
        return Err(why);
    }
    match crate::formula::parse(&plain) {
        Ok(e) if !refers(&e) => {}
        Ok(_) => return Err("A calculated field can only use the PivotTable’s fields, not cells".into()),
        Err(_) => return Err("Writan can’t read that formula".into()),
    }
    open.cache_changed = true;
    match field {
        Some(f) => {
            open.cache.fields[f].name = name.to_string();
            open.cache.fields[f].formula = Some(formula.to_string());
            open.cache.touch(f);
            for t in &mut open.tables {
                t.touched |= is_used(&t.def, f);
            }
        }
        None => {
            let made = open.cache.add(name.to_string(), Some(formula.to_string()), None);
            add_fields(open, 1);
            for t in &mut open.tables {
                if let Some(e) = t.def.field_mut(made) {
                    for k in ["dragToRow", "dragToCol", "dragToPage"] {
                        e.set_attr("", k, "0");
                    }
                    e.set_attr("", "defaultSubtotal", "0");
                }
                t.def.reread();
            }
            place(open, made as i64, Area::Values, None, Some(Fun::Sum))?;
        }
    }
    Ok(())
}

/// Adds or changes an item worked out from a field's others, or takes one out.
fn calculate_item(open: &mut Open, field: usize, item: Option<u32>, name: &str, formula: &str) -> Done {
    let name = name.trim();
    let formula = formula.trim().trim_start_matches('=').trim();
    if open.cache.share(field) {
        open.records_changed = true;
    }
    let f = &open.cache.fields[field];
    if f.group.as_ref().is_some_and(|g| !g.items.is_empty()) || f.formula.is_some() {
        return Err("Only a field of the data that isn’t grouped can have calculated items".into());
    }
    let used_by = open.tables.iter().flat_map(|t| &t.def.values);
    if used_by.into_iter().any(|v| !matches!(v.fun, Fun::Sum | Fun::Count | Fun::Max | Fun::Min | Fun::Product | Fun::CountNums)) {
        return Err("Averages, deviations and variances don’t work with calculated items".into());
    }
    let place = match item {
        Some(i) => {
            let at = open.def().fields[field].value(i).map(|v| v.0).filter(|at| open.cache.fields[field].calculated.contains(at));
            Some(at.ok_or("That isn’t a calculated item")?)
        }
        None => None,
    };
    let mut all = open.cache.calculated_items();
    open.cache_changed = true;
    if let (Some(at), true) = (place, formula.is_empty()) {
        all.retain(|(f, i, _)| (*f, *i) != (field, at));
        open.cache.set_calculated_items(&all);
        open.cache.fields[field].calculated.retain(|i| *i != at);
        open.cache.touch(field);
        for t in &mut open.tables {
            // Its place in the cache stays, as the others' go by theirs.
            let mut entries = entries_of(&t.def, field);
            entries.retain(|(_, e)| !matches!(e, Entry::Value { at: a, .. } if *a == at));
            put_entries(&mut t.def, field, entries);
            t.touched |= is_used(&t.def, field);
        }
        return Ok(());
    }
    if name.is_empty() || formula.is_empty() {
        return Err("A calculated item needs a name and a formula".into());
    }
    let same = |i: &Item| i.value().display().to_lowercase() == name.to_lowercase();
    if open.cache.fields[field].items.iter().enumerate().any(|(i, v)| Some(i as u32) != place && same(v)) {
        return Err("Another item of this field is called that".into());
    }
    let read = super::tally::ItemFormula::new(formula, &open.cache.fields[field].items);
    if let Some(why) = read.problem(place) {
        return Err(why);
    }
    let at = place.unwrap_or(open.cache.fields[field].items.len() as u32);
    let own = Item::Text(name.into());
    match place {
        Some(at) => open.cache.fields[field].items[at as usize] = own,
        None => {
            open.cache.fields[field].items.push(own);
            open.cache.fields[field].calculated.push(at);
        }
    }
    all.retain(|(f, i, _)| (*f, *i) != (field, at));
    all.push((field, at, formula.to_string()));
    open.cache.set_calculated_items(&all);
    open.cache.touch(field);
    for t in &mut open.tables {
        if !t.def.fields[field].entries.is_empty() {
            sync_entries(&open.cache, &mut t.def, field, None);
        }
        t.touched |= is_used(&t.def, field);
    }
    Ok(())
}

fn refers(e: &crate::formula::Expr) -> bool {
    use crate::formula::Expr;
    match e {
        Expr::Ref(_) | Expr::Table(_) | Expr::Name(..) => true,
        Expr::Neg(a) | Expr::Percent(a) => refers(a),
        Expr::Binary(_, a, b) => refers(a) || refers(b),
        Expr::Call(_, args) => args.iter().any(refers),
        Expr::Array(rows) => rows.iter().flatten().any(refers),
        _ => false,
    }
}
