//! What the app shows of a pivot table beside its cells: its fields and where they are, what's under
//! the selected cell, and the buttons on its labels.

use office_core::model::CellRef;
use serde::Serialize;

use super::arrange::{field_name, label_text, Kind, Level, Words};
use super::cache::{Cache, Item};
use super::def::{Def, Entry, Fun, ShowAs, Shown, DATA, NEXT, PREVIOUS};
use super::edit::{Area, FilterSpec, Form};
use super::group;
use super::source;
use super::write::read_side;
use crate::numfmt;
use crate::view::SheetsView;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PivotView {
    pub name: String,
    pub sheet: usize,
    pub range: String,
    pub source: String,
    /// Whether the source is in this workbook, so it can be refreshed.
    pub live: bool,
    /// Why it can't be changed, if it can't.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locked: Option<&'static str>,
    pub fields: Vec<FieldView>,
    /// Fields by their numbers. -2 is the values.
    pub rows: Vec<i64>,
    pub columns: Vec<i64>,
    pub filters: Vec<usize>,
    pub values: Vec<ValueView>,
    pub options: OptionsView,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub here: Option<Here>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldView {
    pub name: String,
    /// What the source calls it, when that's another name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub area: Option<Area>,
    pub numeric: bool,
    pub dates: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub formula: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub groups: Option<GroupView>,
    /// Whether some of its items are left out.
    pub filtered: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter: Option<FilterSpec>,
    /// Whether it's sorted from the last down, and by which value. None for by hand.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort: Option<SortView>,
    pub subtotals: bool,
    pub functions: Vec<Fun>,
    pub on_top: bool,
    pub form: Form,
    pub repeat: bool,
    pub blank_rows: bool,
    pub show_empty: bool,
}

#[derive(Debug, Serialize)]
pub struct SortView {
    pub down: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<usize>,
}

/// How a field is grouped: `dates` with their units, `numbers` with their steps, or `items`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupView {
    pub of: &'static str,
    pub units: Vec<&'static str>,
    pub start: String,
    pub end: String,
    pub step: f64,
    pub auto: (bool, bool),
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ValueView {
    pub field: usize,
    pub name: String,
    pub function: Fun,
    pub show: ShowAs,
    pub base_field: usize,
    /// An item's number, `previous` or `next`.
    pub base_item: serde_json::Value,
    pub format: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OptionsView {
    pub form: Form,
    pub grand_rows: bool,
    pub grand_columns: bool,
    pub style: String,
    pub row_headers: bool,
    pub column_headers: bool,
    pub row_stripes: bool,
    pub column_stripes: bool,
    pub empty_text: String,
    pub error_text: String,
    pub fit_columns: bool,
    pub refresh_on_open: bool,
    pub merge_labels: bool,
    pub show_buttons: bool,
    pub show_headers: bool,
}

/// What's under a cell.
#[derive(Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Here {
    /// `field` for a field's name, `item`, `value`, `total`, `name` for a value's name, or `none`.
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<usize>,
    /// Whether the item can be folded, and is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folded: Option<bool>,
    /// The field whose items a value is one of, and the items across from them that it's under.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub of: Option<(usize, Vec<(usize, u32)>)>,
}

/// A style, with the colors that say what it looks like (CSS).
#[derive(Debug, Serialize)]
pub struct StyleView {
    pub name: String,
    /// The fill and text of the header, the body and the total, and the lines.
    pub header: (Option<String>, Option<String>),
    pub body: (Option<String>, Option<String>),
    pub total: (Option<String>, Option<String>),
    pub line: Option<String>,
}

/// One of a field's items, as its list shows them.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemView {
    pub item: u32,
    pub label: String,
    pub on: bool,
    pub folded: bool,
    /// What it works out from the others.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub formula: Option<String>,
}

/// A button on a label: a field's menu, or one that folds an item.
#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Mark {
    pub row: u32,
    pub col: u32,
    pub table: String,
    /// The fields in its menu, for a field's.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<usize>,
    /// Whether one of them is filtered.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub active: bool,
    /// The field and item it folds, and whether that's folded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fold: Option<(usize, u32, bool)>,
}

fn form(compact: bool, outline: bool) -> Form {
    match (compact, outline) {
        (_, false) => Form::Tabular,
        (true, _) => Form::Compact,
        _ => Form::Outline,
    }
}

fn filtered(def: &Def, field: usize, shown: &Shown) -> bool {
    shown.hides() || def.filters.iter().any(|f| f.field == field) || def.pages.iter().any(|p| p.field == field && p.item.is_some())
}

impl SheetsView {
    /// The definition of the table called `name` on `sheet`, and its cache without the records.
    fn read_pivot(&self, sheet: usize, name: &str) -> Option<(Def, Cache)> {
        let pkg = self.doc.package.as_ref()?;
        self.pivot_parts(sheet).into_iter().find_map(|part| {
            let def = Def::read(pkg.xml(&part).ok()?.root).filter(|d| d.name.to_lowercase() == name.to_lowercase())?;
            let cache = pkg.related(&part, "pivotCacheDefinition").ok()?.into_iter().next()?.1;
            Some((def, Cache::read_definition(pkg, &cache, crate::excel(&self.doc)).ok()?))
        })
    }

    pub(in crate::view) fn pivot_view(&self, sheet: usize, name: &str, at: Option<CellRef>) -> Option<PivotView> {
        let (def, cache) = self.read_pivot(sheet, name)?;
        let source = self.pivot_source(&cache.root);
        let fields = (0..def.fields.len().min(cache.fields.len())).map(|i| {
            let (f, shown) = (&cache.fields[i], &def.fields[i]);
            let own = field_name(&cache, &def, i).to_string();
            let is = |list: &[i64]| list.contains(&(i as i64));
            let area = match () {
                () if is(&def.rows) => Some(Area::Rows),
                () if is(&def.cols) => Some(Area::Columns),
                () if def.pages.iter().any(|p| p.field == i) => Some(Area::Filters),
                () => None,
            };
            let kinds = |k: fn(&Item) -> bool| !f.items.is_empty() && f.items.iter().all(|v| matches!(v, Item::Blank) || k(v));
            let says = |k: &str, or: bool| cache.says(i, k).unwrap_or(or);
            FieldView {
                source: (own != f.name).then(|| f.name.clone()),
                area,
                numeric: f.formula.is_some()
                    || if f.items.is_empty() {
                        says("containsNumber", false) && !says("containsString", true)
                    } else {
                        kinds(|v| matches!(v, Item::Number(_)))
                    },
                dates: if f.items.is_empty() {
                    says("containsDate", false) && !says("containsNonDate", true)
                } else {
                    kinds(|v| matches!(v, Item::Date(_)))
                },
                formula: f.formula.clone(),
                groups: groups(&cache, i),
                filtered: filtered(&def, i, shown),
                filter: def.filters.iter().find(|x| x.field == i).map(|x| FilterSpec {
                    kind: x.kind.clone(),
                    first: self.filter_text(&x.kind, &x.first),
                    second: self.filter_text(&x.kind, &x.second),
                    value: x.measure,
                    bottom: !x.down,
                }),
                sort: shown.sort.as_ref().map(|s| SortView { down: s.down, by: s.by.as_ref().map(|b| b.0) }),
                subtotals: shown.subtotals,
                functions: shown.functions.clone(),
                on_top: shown.top,
                form: form(shown.compact, shown.outline),
                repeat: shown.repeat,
                blank_rows: shown.blank_row,
                show_empty: shown.all,
                name: own,
            }
        });
        let fields = fields.collect();
        let styles = crate::excel(&self.doc).map(|x| &x.styles);
        let values = def.values.iter().map(|v| ValueView {
            field: v.field,
            name: if v.name.is_empty() { field_name(&cache, &def, v.field).to_string() } else { v.name.clone() },
            function: v.fun,
            show: v.show,
            base_field: v.base_field,
            base_item: match v.base_item {
                PREVIOUS => "previous".into(),
                NEXT => "next".into(),
                i => i.into(),
            },
            format: v.format.and_then(|id| Some(styles?.number_format(id).to_string())).unwrap_or_else(|| "General".into()),
        });
        let info = def.root.child(office_core::xml::ns::X, "pivotTableStyleInfo");
        let look = |k: &str| info.is_some_and(|i| super::def::on(i, k, false));
        let said = |k: &str| def.root.attr(k).map(office_core::formats::xlsx::unescape).unwrap_or_default();
        Some(PivotView {
            sheet,
            range: def.range.to_string(),
            source: source::name_of(&cache.root),
            live: !matches!(source, source::Source::Away(_)),
            locked: match () {
                () if cache.is_olap() => Some("This PivotTable comes from a data model or an OLAP cube, which only Excel can work out."),
                () if self.kind == office_core::model::Kind::Csv => Some("CSV files hold only cells."),
                () => None,
            },
            fields,
            rows: def.rows.clone(),
            columns: def.cols.clone(),
            filters: def.pages.iter().map(|p| p.field).collect(),
            values: values.collect(),
            options: OptionsView {
                form: form(def.on("compact", true), def.on("outline", false)),
                grand_rows: def.on("rowGrandTotals", true),
                grand_columns: def.on("colGrandTotals", true),
                style: info.and_then(|i| i.attr("name")).unwrap_or_default().to_string(),
                row_headers: look("showRowHeaders"),
                column_headers: look("showColHeaders"),
                row_stripes: look("showRowStripes"),
                column_stripes: look("showColStripes"),
                empty_text: said("missingCaption"),
                error_text: if def.on("showError", false) { said("errorCaption") } else { String::new() },
                fit_columns: def.on("useAutoFormatting", false),
                refresh_on_open: super::def::on(&cache.root, "refreshOnLoad", false),
                merge_labels: def.on("mergeItem", false),
                show_buttons: def.on("showDrill", true),
                show_headers: def.on("showHeaders", true),
            },
            here: at.map(|at| here(&def, at)),
            name: def.name,
        })
    }

    /// A filter's value as someone would type it.
    fn filter_text(&self, kind: &str, value: &str) -> String {
        let system = crate::excel(&self.doc).map(|x| x.date_system).unwrap_or_default();
        match value.parse::<f64>() {
            Ok(n) if kind.starts_with("date") => numfmt::format(&office_core::model::Value::Number(n), "yyyy-mm-dd", system).text,
            _ => value.to_string(),
        }
    }

    /// A field's items, in the order the table has them.
    pub(in crate::view) fn pivot_items(&self, sheet: usize, name: &str, field: usize) -> Option<Vec<ItemView>> {
        let (def, cache) = self.read_pivot(sheet, name)?;
        let shown = def.fields.get(field)?;
        let blank = Words::default().blank;
        let only = def.pages.iter().find(|p| p.field == field).and_then(|p| p.item);
        // What's before and after a range's groups shows only with something in it.
        let range = cache.fields.get(field).and_then(|f| f.group.as_ref()).filter(|g| !g.items.is_empty() && g.discrete().is_none());
        let ends = range.map(|g| {
            let used = |at: u32| cache.fields[g.base].items.iter().any(|v| g.place(v, cache.system) == at);
            let last = g.items.len() as u32 - 1;
            [0, last].map(|at| (at, used(at)))
        });
        let made = cache.calculated_items();
        let formula = |at: u32| made.iter().find(|(f, i, _)| (*f, *i) == (field, at)).map(|m| m.2.clone());
        let entries = shown.entries.iter().enumerate().filter_map(|(i, e)| {
            let Entry::Value { at, hidden, folded, missing: false, .. } = e else { return None };
            if !hidden && ends.is_some_and(|ends| ends.contains(&(*at, false))) {
                return None;
            }
            let i = i as u32;
            Some(ItemView {
                item: i,
                label: label_text(&cache, &def, field, i, &blank),
                on: only.map_or(!hidden, |o| o == i),
                folded: *folded,
                formula: formula(*at),
            })
        });
        let mut list: Vec<ItemView> = entries.collect();
        if list.is_empty() {
            // One that isn't in the table has no list yet, so this is the cache's.
            let mut own: Vec<u32> = (0..cache.listed(field).len() as u32).collect();
            own.sort_by(|a, b| super::arrange::by_name(&cache, field, *a, *b));
            list = own
                .into_iter()
                .map(|i| ItemView {
                    item: i,
                    label: cache.listed(field)[i as usize].value().display(),
                    on: true,
                    folded: false,
                    formula: None,
                })
                .collect();
        }
        Some(list)
    }

    /// The pivot tables of a sheet by name, with where they are.
    pub(in crate::view) fn pivot_list(&self, sheet: usize) -> Vec<(String, String)> {
        let Some(pkg) = &self.doc.package else { return Vec::new() };
        let one = |part: String| Def::read(pkg.xml(&part).ok()?.root).map(|d| (d.name, d.range.to_string()));
        self.pivot_parts(sheet).into_iter().filter_map(one).collect()
    }

    /// The styles a pivot table can have, the workbook's own first.
    pub(in crate::view) fn pivot_styles(&self) -> Vec<StyleView> {
        let styles = crate::excel(&self.doc).map(|x| &x.styles);
        let css = |c: &Option<office_core::drawing::Color>| {
            c.as_ref().map(|c| format!("#{}", c.resolve(&|n| self.doc.theme.as_ref()?.scheme_color(n)).rgb.hex()))
        };
        let own = styles.map(super::look::own_names).unwrap_or_default();
        let one = |name: String| {
            let s = super::look::swatch(&super::look::style(styles, &name)?);
            let pair = |p: &(Option<_>, Option<_>)| (css(&p.0), css(&p.1));
            Some(StyleView { name, header: pair(&s.header), body: pair(&s.body), total: pair(&s.total), line: css(&s.line) })
        };
        own.into_iter().chain(super::look::names()).filter_map(one).collect()
    }

    /// The buttons on a sheet's pivot tables.
    pub(in crate::view) fn pivot_marks(&self, sheet: usize) -> Vec<Mark> {
        let Some(pkg) = &self.doc.package else { return Vec::new() };
        let mut out = Vec::new();
        for part in self.pivot_parts(sheet) {
            if let Some(def) = pkg.xml(&part).ok().and_then(|x| Def::read(x.root)) {
                marks(&def, &mut out);
            }
        }
        out
    }
}

fn groups(cache: &Cache, field: usize) -> Option<GroupView> {
    let g = cache.fields[field].group.as_ref()?;
    let plain = |of| GroupView { of, units: Vec::new(), start: String::new(), end: String::new(), step: 1.0, auto: (true, true) };
    let s = match &g.kind {
        group::Kind::Picked(_) => return Some(plain("items")),
        group::Kind::Only => return None,
        group::Kind::Span(s) => s,
    };
    let units = cache.fields.iter().filter_map(|f| f.group.as_ref()).filter(|o| o.base == g.base).filter_map(|o| match &o.kind {
        group::Kind::Span(s) => s.unit,
        _ => None,
    });
    let day = |n: f64| numfmt::format(&office_core::model::Value::Number(n), "yyyy-mm-dd", cache.system).text;
    let (start, end) = match s.unit {
        Some(_) => (day(s.start), day(if s.auto.1 { s.end - 1.0 } else { s.end })),
        None => (numfmt::general(s.start), numfmt::general(s.end)),
    };
    Some(GroupView {
        units: units.collect(),
        start,
        end,
        step: s.step,
        auto: s.auto,
        of: if s.unit.is_some() { "dates" } else { "numbers" },
    })
}

/// Where each level of the rows has its labels, as the layout does.
fn label_columns(def: &Def, levels: &[Level]) -> Vec<u32> {
    let mut at = 0;
    let of = |level: &Level| {
        let shares = match level {
            Level::Field(f) => def.fields[*f].compact && def.fields[*f].outline,
            Level::Values => def.on("compactData", true) && def.on("outline", false),
        };
        let own = at;
        at += u32::from(!shares);
        own
    };
    levels.iter().map(of).collect()
}

struct Place {
    rows: super::arrange::Side,
    cols: super::arrange::Side,
    columns: Vec<u32>,
    data_row: u32,
    data_col: u32,
}

impl Place {
    fn of(def: &Def) -> Place {
        let number = |k: &str| {
            let l = def.root.child(office_core::xml::ns::X, "location");
            l.and_then(|l| l.attr(k)).and_then(|v| v.parse().ok()).unwrap_or(0)
        };
        let rows = read_side(def, "rowItems", &def.rows);
        Place {
            columns: label_columns(def, &rows.levels),
            rows,
            cols: read_side(def, "colItems", &def.cols),
            data_row: number("firstDataRow"),
            data_col: number("firstDataCol"),
        }
    }

    /// The row the columns' labels start in.
    fn top(&self) -> u32 {
        self.data_row.saturating_sub(self.cols.levels.len() as u32)
    }
}

fn here(def: &Def, at: CellRef) -> Here {
    let start = def.range.start;
    let field = |f: i64| Here { kind: "field", field: Some(f), ..Default::default() };
    if !def.range.contains(at) {
        // One of the filters over it.
        let rows =
            def.root.child(office_core::xml::ns::X, "location").and_then(|l| l.attr("rowPageCount")?.parse::<u32>().ok()).unwrap_or(0);
        let top = start.row.saturating_sub(rows + 1);
        let page = at.row.checked_sub(top).filter(|r| *r < rows).and_then(|r| {
            let column = at.col.checked_sub(start.col)? / 3;
            let across = (def.pages.len() as u32).div_ceil(rows);
            def.pages.get(if def.on("pageOverThenDown", false) { r * across + column } else { column * rows + r } as usize)
        });
        return page.map_or(Here { kind: "none", ..Default::default() }, |p| field(p.field as i64));
    }
    let p = Place::of(def);
    let (row, col) = (at.row - start.row, at.col - start.col);
    let of_level = |side: &super::arrange::Side, line: &super::arrange::Line, level: usize| -> Here {
        match side.levels.get(level) {
            Some(Level::Values) => {
                Here { kind: "name", field: Some(DATA), value: line.path.get(level).map(|v| *v as usize), ..Default::default() }
            }
            Some(Level::Field(f)) => {
                let item = line.path.get(level).copied();
                let inner = side.levels[level + 1..].iter().any(|l| matches!(l, Level::Field(_)));
                let folded = item.and_then(|i| def.fields[*f].value(i)).map(|v| v.2).filter(|_| inner);
                Here { kind: "item", field: Some(*f as i64), item, folded, ..Default::default() }
            }
            None => Here { kind: "none", ..Default::default() },
        }
    };
    let row_line = row.checked_sub(p.data_row).and_then(|r| p.rows.lines.get(r as usize));
    let col_line = col.checked_sub(p.data_col).and_then(|c| p.cols.lines.get(c as usize));
    match (row_line, col_line) {
        (Some(r), Some(c)) => {
            let under = |side: &super::arrange::Side, line: &super::arrange::Line| -> Vec<(usize, u32)> {
                let levels = side.levels.iter().zip(&line.path);
                levels
                    .filter(|_| line.kind != Kind::Grand)
                    .filter_map(|(l, item)| if let Level::Field(f) = l { Some((*f, *item)) } else { None })
                    .collect()
            };
            let (down, across) = (under(&p.rows, r), under(&p.cols, c));
            let of = down.last().map(|f| (f.0, across.clone())).or(across.last().map(|f| (f.0, Vec::new())));
            Here { kind: "value", value: r.value.or(c.value).or((!def.values.is_empty()).then_some(0)), of, ..Default::default() }
        }
        (Some(r), None) if r.kind == Kind::Item => {
            // The last level that has its labels in that column.
            let level = (0..r.path.len()).rev().find(|l| p.columns.get(*l) == Some(&col));
            level.map_or(Here { kind: "none", ..Default::default() }, |l| of_level(&p.rows, r, l))
        }
        (Some(_), None) => Here { kind: "total", ..Default::default() },
        (None, Some(c)) => {
            let top = p.top();
            match row.checked_sub(top) {
                Some(level) if c.kind == Kind::Item && !p.cols.levels.is_empty() => of_level(&p.cols, c, level as usize),
                Some(_) if c.kind != Kind::Item => Here { kind: "total", ..Default::default() },
                _ if row + 1 == p.data_row && p.cols.levels.is_empty() && def.values.len() == 1 => {
                    Here { kind: "name", field: Some(DATA), value: Some(0), ..Default::default() }
                }
                _ => col
                    .checked_sub(p.data_col)
                    .and_then(|c| def.cols.get(c as usize))
                    .map_or(Here { kind: "none", ..Default::default() }, |f| field(*f)),
            }
        }
        (None, None) => {
            let level = p.columns.iter().position(|c| *c == col).filter(|_| row + 1 == p.data_row);
            match level.and_then(|l| p.rows.levels.get(l)) {
                Some(Level::Field(f)) => field(*f as i64),
                Some(Level::Values) => field(DATA),
                None => Here { kind: "none", ..Default::default() },
            }
        }
    }
}

/// The labels that make room for buttons that fold, and those with a menu's.
pub(super) fn buttons(def: &Def) -> (Vec<CellRef>, Vec<CellRef>) {
    let mut all = Vec::new();
    marks(def, &mut all);
    let of = |fold: bool| all.iter().filter(move |m| m.fold.is_some() == fold).map(|m| (m.row, m.col));
    let (mut folds, mut menus): (Vec<_>, Vec<_>) = (of(true).collect(), of(false).collect());
    let p = Place::of(def);
    let first = def.range.start.row + p.data_row;
    let columns: std::collections::BTreeSet<u32> = folds.iter().filter(|(row, _)| *row >= first).map(|(_, col)| *col).collect();
    for (row, line) in (first..).zip(&p.rows.lines).filter(|(_, l)| l.kind == Kind::Item) {
        let col = line.path.len().checked_sub(1).and_then(|l| p.columns.get(l)).map(|c| def.range.start.col + c);
        folds.extend(col.filter(|c| columns.contains(c)).map(|col| (row, col)));
    }
    let sorted = |list: &mut Vec<(u32, u32)>| {
        list.sort_unstable();
        list.dedup();
        list.iter().map(|(row, col)| CellRef::new(*row, *col)).collect()
    };
    (sorted(&mut folds), sorted(&mut menus))
}

fn marks(def: &Def, out: &mut Vec<Mark>) {
    let start = def.range.start;
    let p = Place::of(def);
    let mut menu = |row: u32, col: u32, fields: Vec<usize>| {
        let active = fields.iter().any(|f| filtered(def, *f, &def.fields[*f]));
        out.push(Mark { row, col, table: def.name.clone(), fields, active, fold: None });
    };
    let real = |list: &[i64]| list.iter().filter_map(|f| usize::try_from(*f).ok()).collect::<Vec<usize>>();
    let rows = def.root.child(office_core::xml::ns::X, "location").and_then(|l| l.attr("rowPageCount")?.parse::<u32>().ok()).unwrap_or(0);
    if let Some(top) = start.row.checked_sub(rows + 1).filter(|_| rows > 0) {
        for (i, page) in def.pages.iter().enumerate() {
            let i = i as u32;
            let columns = (def.pages.len() as u32).div_ceil(rows).max(1);
            let (r, c) = if def.on("pageOverThenDown", false) { (i / columns, i % columns) } else { (i % rows, i / rows) };
            menu(top + r, start.col + c * 3 + 1, vec![page.field]);
        }
    }
    if def.on("showHeaders", true) && p.data_row > 0 {
        let compact = def.on("compact", true);
        let (row_fields, col_fields) = (real(&def.rows), real(&def.cols));
        if !row_fields.is_empty() {
            let row = start.row + p.data_row - 1;
            if compact {
                menu(row, start.col, row_fields);
            } else {
                for (l, col) in p.rows.levels.iter().zip(&p.columns) {
                    if let Level::Field(f) = l {
                        menu(row, start.col + col, vec![*f]);
                    }
                }
            }
        }
        if !col_fields.is_empty() {
            if compact {
                menu(start.row, start.col + p.data_col, col_fields);
            } else {
                for (i, l) in p.cols.levels.iter().enumerate() {
                    if let Level::Field(f) = l {
                        menu(start.row, start.col + p.data_col + i as u32, vec![*f]);
                    }
                }
            }
        }
    }
    if !def.on("showDrill", true) {
        return;
    }
    let mut folds = |side: &super::arrange::Side, place: &dyn Fn(usize, usize) -> (u32, u32)| {
        let last = side.levels.iter().rposition(|l| matches!(l, Level::Field(_))).unwrap_or(0);
        let mut before: &[u32] = &[];
        for (i, line) in side.lines.iter().enumerate() {
            let same = line.path.iter().zip(before).take_while(|(a, b)| a == b).count();
            if line.kind == Kind::Item {
                for level in same..line.path.len().min(last) {
                    let Level::Field(f) = side.levels[level] else { continue };
                    let item = line.path[level];
                    let folded = def.fields[f].value(item).is_some_and(|v| v.2);
                    let (row, col) = place(i, level);
                    out.push(Mark { row, col, table: def.name.clone(), fields: Vec::new(), active: false, fold: Some((f, item, folded)) });
                }
            }
            if line.kind != Kind::Blank {
                before = &line.path;
            }
        }
    };
    folds(&p.rows, &|i, level| (start.row + p.data_row + i as u32, start.col + p.columns[level]));
    folds(&p.cols, &|i, level| (start.row + p.top() + level as u32, start.col + p.data_col + i as u32));
}
