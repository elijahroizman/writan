//! Filters: a sheet's own (`autoFilter` in its markup) and each table's (in the table's part).
//!
//! A filter's criteria are markup, one `filterColumn` for each filtered column, and the rows it
//! leaves out are hidden rows like any others. So changing one records the markup and each row
//! whose hiding changed, and other apps open the file filtered the same way.

use std::collections::{HashMap, HashSet};

use office_core::model::{CellRef, Document, Origin, Range, Sheet, Value};
use office_core::units::parse_bool;
use office_core::xml::{ns, Element, Node};
use serde::{Deserialize, Serialize};

use super::{CStep, SheetsView};
use crate::dates::{self, DateSystem, DateTime};
use crate::rules::WORKSHEET;
use crate::{numfmt, tables};

/// The children of `autoFilter` and of `table`, in schema order.
pub(super) const AUTO_FILTER: &[&[&str]] = &[&["filterColumn"], &["sortState"], &["extLst"]];
const TABLE: &[&[&str]] = &[&["autoFilter"], &["sortState"], &["tableColumns"], &["tableStyleInfo"], &["extLst"]];

/// A filter as the grid draws it: its header cells, each with a button, and its rows.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilterView {
    /// The header row, the first and last columns, and the last row.
    pub row: u32,
    pub c0: u32,
    pub c1: u32,
    pub r1: u32,
    /// The columns with criteria.
    pub active: Vec<u32>,
    /// The columns whose button the file hides.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub no_button: Vec<u32>,
    /// The column the rows were last sorted by, and whether from the last down.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sorted: Option<(u32, bool)>,
}

/// A condition on a filtered column, as the filter menu edits it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Condition {
    /// `equals`, `notEqual`, `contains`, `notContains`, `beginsWith`, `endsWith`, `greaterThan`,
    /// `greaterThanOrEqual`, `lessThan`, `lessThanOrEqual` or `between`.
    pub op: String,
    pub value: String,
    pub value2: String,
}

/// One of the values a column shows, for the filter menu's list. Blank cells have an empty label.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterItem {
    pub label: String,
    pub on: bool,
}

/// What the filter menu shows for a column.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilterColumn {
    pub header: String,
    pub items: Vec<FilterItem>,
    pub condition: Option<Condition>,
    /// It's filtered in a way Writan keeps but can't change, such as by color.
    pub other: bool,
    pub active: bool,
    /// Most of its values are numbers or dates.
    pub numeric: bool,
}

/// Where a filter's markup is.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Home {
    Sheet,
    Table(String),
}

#[derive(Clone, Debug)]
pub(super) struct Found {
    pub home: Home,
    /// The `autoFilter` element.
    pub el: Element,
    /// Its header row and the rows it filters.
    pub range: Range,
    /// The `sortState`, wherever it is.
    sort: Option<Element>,
}

/// The sheet's filters, its own first.
pub(super) fn find(doc: &Document, s: &Sheet) -> Vec<Found> {
    let Some(root) = s.origin.get() else { return Vec::new() };
    let mut out = Vec::new();
    if let Some(el) = root.child(ns::X, "autoFilter") {
        if let Some(range) = tables::range(el) {
            out.push(Found { home: Home::Sheet, el: el.clone(), range, sort: el.child(ns::X, "sortState").cloned() });
        }
    }
    let Some(pkg) = doc.package.as_ref().filter(|_| root.child(ns::X, "tableParts").is_some()) else { return out };
    for (_, part) in tables::parts(pkg, s) {
        let Ok(xml) = pkg.xml_shared(&part) else { continue };
        let table = &xml.root;
        if table.attr("headerRowCount") == Some("0") {
            continue;
        }
        let Some(el) = table.child(ns::X, "autoFilter") else { continue };
        let Some(range) = tables::range(el).or_else(|| tables::range(table)) else { continue };
        let sort = table.child(ns::X, "sortState").or_else(|| el.child(ns::X, "sortState")).cloned();
        out.push(Found { home: Home::Table(part), el: el.clone(), range, sort });
    }
    out
}

impl Found {
    fn columns(&self) -> impl Iterator<Item = (u32, &Element)> {
        self.el.children_named(ns::X, "filterColumn").filter_map(|fc| Some((fc.attr("colId")?.parse::<u32>().ok()?, fc)))
    }

    fn criteria(&self) -> Vec<(u32, Criterion)> {
        self.columns().filter_map(|(id, fc)| Some((self.range.start.col.checked_add(id)?, Criterion::read(fc)?))).collect()
    }

    fn view(&self) -> FilterView {
        let start = self.range.start.col;
        let no_button = |fc: &Element| {
            fc.attr("hiddenButton").and_then(parse_bool) == Some(true) || fc.attr("showButton").and_then(parse_bool) == Some(false)
        };
        let sorted = self.sort.as_ref().and_then(|s| {
            let mut by = s.children_named(ns::X, "sortCondition");
            let first = by.next().filter(|c| c.attr("sortBy").is_none_or(|v| v == "value"))?;
            Some((tables::range(first)?.start.col, first.attr("descending").and_then(parse_bool) == Some(true)))
        });
        FilterView {
            row: self.range.start.row,
            c0: start,
            c1: self.range.end.col,
            r1: self.range.end.row,
            active: self.columns().filter(|(_, fc)| Criterion::read(fc).is_some()).map(|(id, _)| start.saturating_add(id)).collect(),
            no_button: self.columns().filter(|(_, fc)| no_button(fc)).map(|(id, _)| start.saturating_add(id)).collect(),
            sorted,
        }
    }
}

pub(super) fn views(doc: &Document, s: &Sheet) -> Vec<FilterView> {
    find(doc, s).iter().map(Found::view).collect()
}

/// A cell as a filter sees it.
struct Shown<'a> {
    text: String,
    value: &'a Value,
    /// Its date, for a cell that shows one: dates are filtered by calendar day.
    date: Option<DateTime>,
}

impl Shown<'_> {
    fn blank(&self) -> bool {
        self.text.trim().is_empty()
    }

    fn number(&self) -> Option<f64> {
        match self.value {
            Value::Number(n) => Some(*n),
            _ => None,
        }
    }
}

/// Reads cells as they show, looking each style's number format up once.
struct Reader<'a> {
    doc: &'a Document,
    sheet: &'a Sheet,
    system: DateSystem,
    formats: HashMap<u32, String>,
}

impl<'a> Reader<'a> {
    fn new(doc: &'a Document, sheet: &'a Sheet) -> Self {
        let system = crate::excel(doc).map(|x| x.date_system).unwrap_or_default();
        Reader { doc, sheet, system, formats: HashMap::new() }
    }

    fn read(&mut self, at: CellRef) -> Shown<'a> {
        static EMPTY: Value = Value::Empty;
        let Some(cell) = self.sheet.cell(at) else { return Shown { text: String::new(), value: &EMPTY, date: None } };
        if let Value::Text(t) = &cell.value {
            return Shown { text: t.to_string(), value: &cell.value, date: None };
        }
        let doc = self.doc;
        let code = self
            .formats
            .entry(cell.style.unwrap_or(0))
            .or_insert_with_key(|&style| crate::excel(doc).map_or_else(|| "General".into(), |x| x.styles.format(style).number_format));
        let day = match cell.value {
            Value::Number(n) if numfmt::has_calendar_date(code, n) => Some(n),
            _ => None,
        };
        let date = day.and_then(|n| dates::from_serial(n, self.system));
        let whole = date.and(day).map(|n| Value::Number(n.floor()));
        let text = numfmt::format(whole.as_ref().unwrap_or(&cell.value), code, self.system).text;
        Shown { text, value: &cell.value, date }
    }
}

/// `dateGroupItem`: a year, month, day, hour, minute or second, as far as it says.
type DateGroup = Vec<u32>;

enum Criterion {
    Values {
        texts: HashSet<String>,
        dates: Vec<DateGroup>,
        blank: bool,
    },
    Custom {
        all: bool,
        tests: Vec<(String, String)>,
    },
    /// By color, icon, rank or a moving date: kept as the file has it.
    Other,
}

impl Criterion {
    /// A column's criterion, or `None` when it only says something about its button.
    fn read(fc: &Element) -> Option<Criterion> {
        let c = fc.elements().find(|e| e.in_ns(ns::X) && e.local != "extLst")?;
        Some(match c.local.as_str() {
            "filters" => Criterion::Values {
                texts: c.children_named(ns::X, "filter").filter_map(|f| f.attr("val")).map(|v| v.trim().to_lowercase()).collect(),
                dates: c
                    .children_named(ns::X, "dateGroupItem")
                    .map(|d| {
                        let depth = match d.attr("dateTimeGrouping") {
                            Some("year") => 1,
                            Some("month") => 2,
                            Some("day") | None => 3,
                            Some("hour") => 4,
                            Some("minute") => 5,
                            _ => 6,
                        };
                        ["year", "month", "day", "hour", "minute", "second"]
                            .into_iter()
                            .take(depth)
                            .map(|k| d.attr(k).and_then(|v| v.parse().ok()).unwrap_or(0))
                            .collect()
                    })
                    .collect(),
                blank: c.attr("blank").and_then(parse_bool) == Some(true),
            },
            "customFilters" => Criterion::Custom {
                all: c.attr("and").and_then(parse_bool) == Some(true),
                tests: c
                    .children_named(ns::X, "customFilter")
                    .map(|t| (t.attr("operator").unwrap_or("equal").to_string(), t.attr("val").unwrap_or("").to_string()))
                    .collect(),
            },
            _ => Criterion::Other,
        })
    }

    /// Whether a cell passes. `None` when Writan can't tell.
    fn passes(&self, cell: &Shown<'_>) -> Option<bool> {
        Some(match self {
            Criterion::Other => return None,
            Criterion::Values { blank, .. } if cell.blank() => *blank,
            Criterion::Values { texts, dates, .. } => {
                let on_date = cell.date.is_some_and(|d| {
                    let parts = [d.year as u32, d.month, d.day, d.hour, d.minute, d.second];
                    dates.iter().any(|g| parts.starts_with(g))
                });
                // Excel writes a number as it shows. Other apps write the number itself.
                on_date
                    || texts.contains(cell.text.trim().to_lowercase().as_str())
                    || cell.number().is_some_and(|n| texts.contains(office_core::model::format_number(n).to_lowercase().as_str()))
            }
            Criterion::Custom { all, tests } => {
                let mut results = tests.iter().map(|(op, val)| custom(op, val, cell));
                if *all {
                    results.all(|r| r)
                } else {
                    results.any(|r| r)
                }
            }
        })
    }
}

fn custom(op: &str, val: &str, cell: &Shown<'_>) -> bool {
    use std::cmp::Ordering::*;
    if op == "equal" || op == "notEqual" {
        let same = match val.trim().parse::<f64>() {
            _ if val.trim().is_empty() => cell.blank(),
            Ok(n) if cell.number().is_some() => cell.number() == Some(n),
            _ => wildcard(&val.to_lowercase(), &cell.text.to_lowercase()),
        };
        return same == (op == "equal");
    }
    let order = match (val.trim().parse::<f64>(), cell.value) {
        (Ok(v), Value::Number(n)) => n.partial_cmp(&v),
        (Err(_), Value::Text(_) | Value::Rich(_)) if !cell.blank() => Some(cell.text.to_lowercase().cmp(&val.to_lowercase())),
        _ => None,
    };
    match op {
        "greaterThan" => order == Some(Greater),
        "greaterThanOrEqual" => matches!(order, Some(Greater | Equal)),
        "lessThan" => order == Some(Less),
        "lessThanOrEqual" => matches!(order, Some(Less | Equal)),
        _ => false,
    }
}

/// Whether `text` matches `pattern`, where `*` is any text, `?` any character and `~` takes the
/// next character as it is.
fn wildcard(pattern: &str, text: &str) -> bool {
    enum P {
        Any,
        One,
        Is(char),
    }
    let mut p = Vec::new();
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        p.push(match c {
            '*' => P::Any,
            '?' => P::One,
            '~' => P::Is(chars.next().unwrap_or('~')),
            c => P::Is(c),
        });
    }
    let text: Vec<char> = text.chars().collect();
    let (mut i, mut j, mut back) = (0, 0, None);
    while j < text.len() {
        match p.get(i) {
            Some(P::Any) => {
                back = Some((i, j));
                i += 1;
            }
            Some(P::One) => (i, j) = (i + 1, j + 1),
            Some(P::Is(c)) if *c == text[j] => (i, j) = (i + 1, j + 1),
            _ => {
                let Some((star, from)) = back else { return false };
                back = Some((star, from + 1));
                (i, j) = (star + 1, from + 1);
            }
        }
    }
    p[i..].iter().all(|p| matches!(p, P::Any))
}

fn x(local: &str) -> Element {
    Element::new(ns::X, local)
}

/// A condition as `customFilters`. A date or an amount is written as its number.
fn write_condition(c: &Condition, system: DateSystem) -> Result<Element, String> {
    let plain = |s: &str| match office_core::formats::typed::parse(s.trim(), system) {
        Some((n, _)) => office_core::model::format_number(n),
        None => s.to_string(),
    };
    let literal: String = c.value.chars().flat_map(|ch| matches!(ch, '*' | '?' | '~').then_some('~').into_iter().chain([ch])).collect();
    if c.value.trim().is_empty() && !matches!(c.op.as_str(), "equals" | "notEqual") || c.op == "between" && c.value2.trim().is_empty() {
        return Err("Enter a value to compare with".into());
    }
    let one = |op: &str, val: String| {
        let f = x("customFilter");
        if op == "equal" { f } else { f.with_attr("", "operator", op) }.with_attr("", "val", val)
    };
    let tests = match c.op.as_str() {
        // Excel writes "not blank" as not a space.
        "notEqual" if c.value.trim().is_empty() => vec![one("notEqual", " ".into())],
        "equals" => vec![one("equal", plain(&c.value))],
        "notEqual" => vec![one("notEqual", plain(&c.value))],
        "contains" => vec![one("equal", format!("*{literal}*"))],
        "notContains" => vec![one("notEqual", format!("*{literal}*"))],
        "beginsWith" => vec![one("equal", format!("{literal}*"))],
        "endsWith" => vec![one("equal", format!("*{literal}"))],
        op @ ("greaterThan" | "greaterThanOrEqual" | "lessThan" | "lessThanOrEqual") => vec![one(op, plain(&c.value))],
        "between" => vec![one("greaterThanOrEqual", plain(&c.value)), one("lessThanOrEqual", plain(&c.value2))],
        _ => return Err("That condition isn't one Writan knows".into()),
    };
    let mut el = x("customFilters");
    if tests.len() > 1 {
        el.set_attr("", "and", "1");
    }
    tests.into_iter().for_each(|t| {
        el.push(t);
    });
    Ok(el)
}

/// `customFilters` as a condition the menu can show, if it's one it can write.
fn read_condition(all: bool, tests: &[(String, String)], shown: impl Fn(&str) -> String) -> Option<Condition> {
    let made = |op: &str, value: String| Some(Condition { op: op.into(), value, value2: String::new() });
    match tests {
        [(op, val)] if op == "equal" || op == "notEqual" => {
            let not = op == "notEqual";
            let inner = val.strip_prefix('*').and_then(|v| v.strip_suffix('*'));
            let (op, text) = if let Some(v) = inner.filter(|v| !v.is_empty()) {
                (if not { "notContains" } else { "contains" }, v)
            } else if let (false, Some(v)) = (not, val.strip_suffix('*')) {
                ("beginsWith", v)
            } else if let (false, Some(v)) = (not, val.strip_prefix('*')) {
                ("endsWith", v)
            } else {
                return made(if not { "notEqual" } else { "equals" }, shown(val.trim()));
            };
            let mut out = String::new();
            let mut chars = text.chars();
            while let Some(c) = chars.next() {
                match c {
                    '*' | '?' => return None,
                    '~' => out.extend(chars.next()),
                    c => out.push(c),
                }
            }
            made(op, out)
        }
        [(op, val)] => made(op, shown(val)),
        [(a, low), (b, high)] if all && a == "greaterThanOrEqual" && b == "lessThanOrEqual" => {
            Some(Condition { op: "between".into(), value: shown(low), value2: shown(high) })
        }
        _ => None,
    }
}

pub(super) fn is_hidden(row: &office_core::model::SheetRow) -> bool {
    row.origin.get().and_then(|o| o.attr("hidden")).and_then(parse_bool).unwrap_or(false)
}

/// One of the values in a table's column, as a slicer shows it.
pub(super) struct ColumnValue {
    /// Empty for blank cells.
    pub label: String,
    /// Whether the column's filter leaves it in, and whether the other columns' do.
    pub on: bool,
    pub left: bool,
}

/// The values in column `index` of the table with this markup, sorted.
pub(super) fn column_values(doc: &Document, s: &Sheet, table: &Element, index: u32, desc: bool) -> Option<Vec<ColumnValue>> {
    let range = tables::range(table)?;
    let col = range.start.col.checked_add(index).filter(|c| *c <= range.end.col)?;
    let count = |k: &str, or: u32| table.attr(k).and_then(|n| n.parse::<u32>().ok()).unwrap_or(or).min(range.rows());
    let last = s.rows.last().map_or(0, |r| r.index);
    let rows = range.start.row + count("headerRowCount", 1)..(range.end.row + 1 - count("totalsRowCount", 0)).min(last + 1);
    let filter = table.child(ns::X, "autoFilter").and_then(|el| Some((el, tables::range(el).or(Some(range))?)));
    let criteria = filter.map(|(el, range)| Found { home: Home::Sheet, el: el.clone(), range, sort: None }.criteria()).unwrap_or_default();
    let own = criteria.iter().find(|(c, _)| *c == col).map(|(_, c)| c);
    let others: Vec<_> = criteria.iter().filter(|(c, _)| *c != col).collect();
    let mut cells = Reader::new(doc, s);
    let mut out: Vec<(super::sort::Key, ColumnValue)> = Vec::new();
    // A long column says the same few things over and over: each is read once, and values that show alike are one.
    let mut texts: HashMap<&str, usize> = HashMap::new();
    let mut numbers: HashMap<(u64, u32), usize> = HashMap::new();
    let mut labels: HashMap<String, usize> = HashMap::new();
    for row in rows {
        let at = CellRef::new(row, col);
        let cell = s.cell(at);
        let style = cell.and_then(|c| c.style).unwrap_or(0);
        let known = match cell.map(|c| &c.value) {
            Some(Value::Text(t)) => texts.get(&**t).copied(),
            Some(Value::Number(n)) => numbers.get(&(n.to_bits(), style)).copied(),
            _ => None,
        };
        let i = known.unwrap_or_else(|| {
            let shown = cells.read(at);
            let label = if shown.blank() { String::new() } else { shown.text.trim().to_string() };
            let i = *labels.entry(label.to_lowercase()).or_insert_with(|| {
                let on = own.is_none_or(|k| k.passes(&shown).unwrap_or(true));
                out.push((
                    super::sort::Key::new(if label.is_empty() { &Value::Empty } else { shown.value }),
                    ColumnValue { label, on, left: false },
                ));
                out.len() - 1
            });
            match shown.value {
                Value::Text(t) => drop(texts.insert(t, i)),
                Value::Number(n) => drop(numbers.insert((n.to_bits(), style), i)),
                _ => {}
            }
            i
        });
        if !out[i].1.left {
            out[i].1.left = others.iter().all(|(c, k)| k.passes(&cells.read(CellRef::new(row, *c))) != Some(false));
        }
    }
    out.sort_by(|a, b| a.0.compare(&b.0, desc));
    Some(out.into_iter().map(|(_, v)| v).collect())
}

impl SheetsView {
    fn found(&self, sheet: usize, pick: impl Fn(&Found) -> bool) -> Option<Found> {
        find(&self.doc, self.sheets().get(sheet)?).into_iter().find(pick)
    }

    /// The filter with the cell at `at` in its header or its rows.
    pub(super) fn filter_at(&self, sheet: usize, at: CellRef) -> Option<Found> {
        self.found(sheet, |f| f.range.contains(at))
    }

    /// The rows of `rows` that a filter leaves out, in order. Rows hidden by hand don't count:
    /// as in Excel, a change to a range skips only what a filter hides.
    pub(super) fn filtered_out(&self, sheet: usize, rows: std::ops::RangeInclusive<u32>) -> HashSet<u32> {
        let Some(s) = self.sheets().get(sheet) else { return HashSet::new() };
        let mut out = HashSet::new();
        for f in find(&self.doc, s).iter().filter(|f| f.columns().any(|(_, fc)| Criterion::read(fc).is_some())) {
            let (lo, hi) = (f.range.start.row.saturating_add(1).max(*rows.start()), f.range.end.row.min(*rows.end()));
            let from = s.rows.partition_point(|r| r.index < lo);
            out.extend(s.rows[from..].iter().take_while(|r| r.index <= hi).filter(|r| is_hidden(r)).map(|r| r.index));
        }
        out
    }

    /// What the filter menu shows for the header cell at `at`: the values in the rows the other
    /// columns leave in, as Excel lists them.
    pub fn filter_column(&self, sheet: usize, at: CellRef) -> Option<FilterColumn> {
        let f = self.found(sheet, |f| f.range.contains(at) && f.range.start.row == at.row)?;
        let s = self.sheets().get(sheet)?;
        let criteria = f.criteria();
        let own = criteria.iter().find(|(c, _)| *c == at.col).map(|(_, c)| c);
        let others: Vec<_> = criteria.iter().filter(|(c, _)| *c != at.col).collect();
        let mut cells = Reader::new(&self.doc, s);
        let mut seen: HashMap<String, bool> = HashMap::new();
        let mut items: Vec<(super::sort::Key, String)> = Vec::new();
        let (mut numbers, mut filled) = (0usize, 0usize);
        for row in self.filter_rows(sheet, &f) {
            if !others.iter().all(|(c, k)| k.passes(&cells.read(CellRef::new(row, *c))) != Some(false)) {
                continue;
            }
            let cell = cells.read(CellRef::new(row, at.col));
            let on = own.is_none_or(|k| k.passes(&cell).unwrap_or(true));
            if !cell.blank() {
                filled += 1;
                numbers += usize::from(cell.number().is_some());
            }
            let label = if cell.blank() { String::new() } else { cell.text.trim().to_string() };
            match seen.entry(label.to_lowercase()) {
                std::collections::hash_map::Entry::Occupied(mut e) => *e.get_mut() |= on,
                std::collections::hash_map::Entry::Vacant(e) => {
                    e.insert(on);
                    items.push((super::sort::Key::new(if label.is_empty() { &Value::Empty } else { cell.value }), label));
                }
            }
        }
        items.sort_by(|a, b| a.0.compare(&b.0, false));
        let numeric = numbers * 2 > filled;
        // A date's limits are numbers in the file. The menu shows them as dates.
        let first = self.filter_rows(sheet, &f).map(|r| CellRef::new(r, at.col)).find(|&c| cells.read(c).date.is_some());
        let shown = |v: &str| match (v.parse::<f64>(), first) {
            (Ok(n), Some(_)) => numfmt::format(&Value::Number(n), "yyyy-mm-dd", cells.system).text,
            _ => v.to_string(),
        };
        let condition = match own {
            Some(Criterion::Custom { all, tests }) => read_condition(*all, tests, shown),
            _ => None,
        };
        Some(FilterColumn {
            header: crate::display(&self.doc, sheet, at),
            other: matches!(own, Some(Criterion::Other)) || matches!(own, Some(Criterion::Custom { .. })) && condition.is_none(),
            items: items.into_iter().map(|(_, label)| FilterItem { on: seen[&label.to_lowercase()], label }).collect(),
            condition,
            active: own.is_some(),
            numeric,
        })
    }

    /// The rows a filter goes through, never past the sheet's last used row.
    fn filter_rows(&self, sheet: usize, f: &Found) -> std::ops::RangeInclusive<u32> {
        let last = self.sheets().get(sheet).and_then(|s| s.rows.last()).map_or(0, |r| r.index);
        f.range.start.row.saturating_add(1)..=f.range.end.row.min(last)
    }

    /// Turns filtering on for the cells around `range` (or exactly it, for several cells), or off
    /// when the selection is in a filter already, which shows every row again.
    pub fn toggle_filter(&mut self, sheet: usize, range: Range) -> Result<(), String> {
        self.editable_rules()?;
        if let Some(f) = self.filter_at(sheet, range.start).or_else(|| self.found(sheet, |f| f.home == Home::Sheet)) {
            return self.put_filter(sheet, f, None);
        }
        let el = |r: Range| x("autoFilter").with_attr("", "ref", r.to_string());
        // A table whose filter was turned off gets its own back.
        if let Some((part, range)) = self.table_part_at(sheet, range.start) {
            return self.put_filter(sheet, Found { home: Home::Table(part), el: el(range), range, sort: None }, Some(el(range)));
        }
        let range = self.block_of(sheet, range).ok_or("There's nothing here to filter")?;
        self.put_filter(sheet, Found { home: Home::Sheet, el: el(range), range, sort: None }, Some(el(range)))
    }

    /// The part and the filterable range (without its totals row) of the table `at` is in.
    pub(super) fn table_part_at(&self, sheet: usize, at: CellRef) -> Option<(String, Range)> {
        let pkg = self.doc.package.as_ref()?;
        tables::parts(pkg, self.sheets().get(sheet)?).into_iter().find_map(|(_, part)| {
            let xml = pkg.xml_shared(&part).ok()?;
            let mut range = tables::range(&xml.root).filter(|r| r.contains(at) && xml.root.attr("headerRowCount") != Some("0"))?;
            let totals = xml.root.attr("totalsRowCount").and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
            range.end.row = range.end.row.saturating_sub(totals).max(range.start.row);
            Some((part, range))
        })
    }

    /// Filters the column under the header cell at `at` to the values with the labels `off` left
    /// out, or by `condition`, or not at all.
    pub fn set_filter(&mut self, sheet: usize, at: CellRef, off: &[String], condition: Option<&Condition>) -> Result<(), String> {
        self.editable_rules()?;
        let f = self.found(sheet, |f| f.range.contains(at) && f.range.start.row == at.row).ok_or("That filter is gone")?;
        let system = crate::excel(&self.doc).map(|x| x.date_system).unwrap_or_default();
        let criterion = match condition {
            Some(c) => Some(write_condition(c, system)?),
            None if off.is_empty() => None,
            None => Some(self.values_left(sheet, &f, at.col, off).ok_or("Pick at least one value to show")?),
        };
        let id = at.col - f.range.start.col;
        let mut el = f.el.clone();
        let mut column = f.columns().find(|(c, _)| *c == id).map(|(_, fc)| fc.clone()).unwrap_or_else(|| x("filterColumn"));
        column.set_attr("", "colId", id.to_string());
        column.children = criterion.into_iter().map(Node::Element).collect();
        let keep = !column.children.is_empty() || column.attrs.len() > 1;
        let same = |n: &Node| matches!(n, Node::Element(e) if e.is(ns::X, "filterColumn") && e.attr("colId") == column.attr("colId"));
        el.children.retain(|n| !same(n));
        if keep {
            let after = |n: &Node| match n {
                Node::Element(e) if e.is(ns::X, "filterColumn") => {
                    e.attr("colId").and_then(|v| v.parse::<u32>().ok()).is_some_and(|c| c > id)
                }
                Node::Element(_) => true,
                _ => false,
            };
            let i = el.children.iter().position(after).unwrap_or(el.children.len());
            el.children.insert(i, Node::Element(column));
        }
        self.put_filter(sheet, f, Some(el))
    }

    /// Clears every column's criteria in the filter at `at`, keeping its buttons.
    pub fn clear_filter(&mut self, sheet: usize, at: CellRef) -> Result<(), String> {
        self.editable_rules()?;
        let f = self.filter_at(sheet, at).ok_or("That filter is gone")?;
        let mut el = f.el.clone();
        for fc in el.elements_mut().filter(|e| e.is(ns::X, "filterColumn")) {
            fc.children.clear();
        }
        el.children.retain(|n| !matches!(n, Node::Element(e) if e.is(ns::X, "filterColumn") && e.attrs.len() <= 1));
        self.put_filter(sheet, f, Some(el))
    }

    /// Goes through the rows again with the same criteria, after their cells changed.
    pub fn reapply_filter(&mut self, sheet: usize, at: CellRef) -> Result<(), String> {
        self.editable_rules()?;
        let f = self.filter_at(sheet, at).ok_or("That filter is gone")?;
        let el = f.el.clone();
        self.put_filter(sheet, f, Some(el))
    }

    /// `filters` for the column's values the other columns leave in, without the labels in `off`.
    fn values_left(&self, sheet: usize, f: &Found, col: u32, off: &[String]) -> Option<Element> {
        let s = self.sheets().get(sheet)?;
        let off: HashSet<String> = off.iter().map(|l| l.to_lowercase()).collect();
        let criteria = f.criteria();
        let mut cells = Reader::new(&self.doc, s);
        let mut texts: Vec<String> = Vec::new();
        let mut days: std::collections::BTreeSet<(i32, u32, u32)> = Default::default();
        let mut seen = HashSet::new();
        let mut blank = false;
        for row in self.filter_rows(sheet, f) {
            if !criteria.iter().all(|(c, k)| *c == col || k.passes(&cells.read(CellRef::new(row, *c))) != Some(false)) {
                continue;
            }
            let cell = cells.read(CellRef::new(row, col));
            let label = cell.text.trim();
            if off.contains(label.to_lowercase().as_str()) {
                continue;
            }
            if label.is_empty() {
                blank = true;
            } else if let Some(d) = cell.date {
                days.insert((d.year, d.month, d.day));
            } else if seen.insert(label.to_lowercase()) {
                texts.push(cell.text.clone());
            }
        }
        if texts.is_empty() && days.is_empty() && !blank {
            return None;
        }
        let mut el = x("filters");
        if blank {
            el.set_attr("", "blank", "1");
        }
        for t in texts {
            el.push(x("filter").with_attr("", "val", t));
        }
        for (y, m, d) in days {
            el.push(
                x("dateGroupItem")
                    .with_attr("", "year", y.to_string())
                    .with_attr("", "month", m.to_string())
                    .with_attr("", "day", d.to_string())
                    .with_attr("", "dateTimeGrouping", "day"),
            );
        }
        Some(el)
    }

    /// Puts `el` where filter `f` is (or takes the filter away), then hides and shows its rows,
    /// as one change.
    fn put_filter(&mut self, sheet: usize, mut f: Found, el: Option<Element>) -> Result<(), String> {
        let before = self.sel;
        let old = f.criteria();
        // Rows typed under the list since are part of it, as Excel takes them in.
        if let (Home::Sheet, Some(_)) = (&f.home, &el) {
            f.range.end.row = self.list_end(sheet, f.range);
        }
        let el = el.map(|e| {
            let mut e = e.with_attr("", "ref", f.range.to_string());
            e.sort_children(AUTO_FILTER);
            e
        });
        let mut steps = self.write_filter(sheet, &f.home, el.as_ref(), None)?;
        f.el = el.unwrap_or_else(|| x("autoFilter"));
        steps.extend(self.hide_rows(sheet, &f, &old, self.filter_rows(sheet, &f)));
        // Writan doesn't work out the functions that read only what a filter shows.
        if self.has_formulas && steps.iter().any(|s| matches!(s, CStep::RowOrigin { .. })) && self.reads_visible_rows() {
            crate::excel_mut(&mut self.doc).recalc_on_open = true;
        }
        if !steps.is_empty() {
            self.changed(Some(sheet));
            self.record(steps, before);
        }
        Ok(())
    }

    fn reads_visible_rows(&self) -> bool {
        let reads = |f: &str| {
            let f = f.to_ascii_uppercase();
            f.contains("SUBTOTAL(") || f.contains("AGGREGATE(")
        };
        self.sheets().iter().flat_map(|s| &s.rows).flat_map(|r| &r.cells).any(|c| c.formula.as_deref().is_some_and(|f| reads(f)))
    }

    /// The last row of the list `range` starts, with the filled rows right under it.
    fn list_end(&self, sheet: usize, range: Range) -> u32 {
        let Some(s) = self.sheets().get(sheet) else { return range.end.row };
        let mut end = range.end.row;
        let from = s.rows.partition_point(|r| r.index <= end);
        for row in &s.rows[from..] {
            let filled = |c: &office_core::model::SheetCell| (range.start.col..=range.end.col).contains(&c.col) && !c.value.is_empty();
            if row.index != end + 1 || !row.cells.iter().any(filled) {
                break;
            }
            end = row.index;
        }
        end
    }

    /// Records a filter's markup where it lives, and for a table's what it's sorted by.
    pub(super) fn write_filter(
        &mut self,
        sheet: usize,
        home: &Home,
        el: Option<&Element>,
        sort: Option<Element>,
    ) -> Result<Vec<CStep>, String> {
        let place = |root: &mut Element, order| match el {
            Some(el) => root.place(el.clone(), order),
            None => {
                root.remove_children(ns::X, "autoFilter");
            }
        };
        if let Home::Table(part) = home {
            let pkg = self.doc.package.as_mut().ok_or("That table is gone")?;
            let mut xml = pkg.xml(part).map_err(|e| e.to_string())?;
            place(&mut xml.root, TABLE);
            if let Some(sort) = sort {
                xml.root.place(sort, TABLE);
            }
            let after = xml.to_bytes();
            let bytes = pkg.part(part).map_err(|e| e.to_string())?.to_vec();
            if bytes == after {
                return Ok(Vec::new());
            }
            super::rules::put_part(pkg, part, &after);
            return Ok(vec![CStep::Part { name: part.clone(), before: bytes, after }]);
        }
        let s = self.sheets_mut().get_mut(sheet).ok_or("That sheet is gone")?;
        let (before_origin, size) = (s.origin.clone(), s.size);
        let mut root = before_origin.get().cloned().unwrap_or_else(super::rules::new_worksheet);
        place(&mut root, WORKSHEET);
        let active = el.is_some_and(|e| e.children_named(ns::X, "filterColumn").any(|fc| Criterion::read(fc).is_some()));
        let mut pr = root.child(ns::X, "sheetPr").cloned().unwrap_or_else(|| x("sheetPr"));
        if active {
            pr.set_attr("", "filterMode", "1");
        } else {
            pr.remove_attr("", "filterMode");
        }
        if pr.attrs.is_empty() && pr.children.is_empty() {
            root.remove_children(ns::X, "sheetPr");
        } else {
            root.place(pr, WORKSHEET);
        }
        if before_origin.get() == Some(&root) {
            return Ok(Vec::new());
        }
        s.origin = Origin::new(root);
        let after_origin = s.origin.clone();
        Ok(vec![CStep::SheetMeta { sheet, before_origin, after_origin, before_size: size, after_size: size }])
    }

    /// Hides those of `rows` filter `f` leaves out and shows the rest. `old` is what it filtered by
    /// before: a hidden row all of that would show was hidden by a column Writan can't work out,
    /// and stays hidden as long as that column is filtered.
    fn hide_rows(&mut self, sheet: usize, f: &Found, old: &[(u32, Criterion)], rows: std::ops::RangeInclusive<u32>) -> Vec<CStep> {
        let criteria = f.criteria();
        let unknown = |by: &[(u32, Criterion)]| by.iter().any(|(_, c)| matches!(c, Criterion::Other));
        // A table beside this one, or the sheet's own filter, can hide the same rows.
        let beside: Vec<(Range, Vec<(u32, Criterion)>)> = self
            .sheets()
            .get(sheet)
            .map_or_else(Vec::new, |s| find(&self.doc, s))
            .into_iter()
            .filter(|o| o.home != f.home)
            .map(|o| (o.range, o.criteria()))
            .collect();
        let mut changes: Vec<(u32, bool)> = Vec::new();
        {
            let Some(s) = self.sheets().get(sheet) else { return Vec::new() };
            let mut cells = Reader::new(&self.doc, s);
            let mut all =
                |row: u32, by: &[(u32, Criterion)]| by.iter().all(|(c, k)| k.passes(&cells.read(CellRef::new(row, *c))) != Some(false));
            for row in rows {
                let hidden = s.rows.binary_search_by_key(&row, |r| r.index).is_ok_and(|i| is_hidden(&s.rows[i]));
                let mut hide = !all(row, &criteria) || unknown(&criteria) && hidden && all(row, old);
                for (_, by) in beside.iter().filter(|(r, _)| row > r.start.row && row <= r.end.row) {
                    hide |= !all(row, by) || unknown(by) && hidden;
                }
                if hide != hidden {
                    changes.push((row, hide));
                }
            }
        }
        let Some(s) = self.sheets_mut().get_mut(sheet) else { return Vec::new() };
        changes.into_iter().map(|(row, hide)| set_hidden(s, sheet, row, hide)).collect()
    }

    /// The sheet's filters that leave rows out.
    pub(super) fn active_filters(&self, sheet: usize) -> Vec<Found> {
        let found = self.sheets().get(sheet).map_or_else(Vec::new, |s| find(&self.doc, s));
        found.into_iter().filter(|f| !f.criteria().is_empty()).collect()
    }

    /// After columns or rows went, and filters with them: shows the rows left out by a column
    /// that's gone, or by a filter that is. [`Self::shift_filter`] did so for the sheet's own, but
    /// before the tables beside it moved.
    pub(super) fn release_rows(&mut self, sheet: usize, before: Vec<Found>, rows: bool, at: u32, n: i64) {
        for old in before {
            let now = self.found(sheet, |f| f.home == old.home);
            if now.as_ref().is_none_or(|f| f.criteria().len() < old.criteria().len()) {
                self.release(sheet, old, now, rows, at, n);
            }
        }
    }

    /// Goes through the rows filter `old` did, wherever they are now that rows or columns went, with
    /// what's left of it in `now`. Its header may be gone, so its range can't say which they are.
    fn release(&mut self, sheet: usize, old: Found, now: Option<Found>, rows: bool, at: u32, n: i64) {
        let (mut first, mut last) = (old.range.start.row.saturating_add(1), old.range.end.row);
        if rows {
            let Some(moved) = super::commands::shift_span(first, last, at, n, crate::MAX_ROWS) else { return };
            (first, last) = moved;
        }
        let used = self.sheets().get(sheet).and_then(|s| s.rows.last()).map_or(0, |r| r.index);
        let f = now.unwrap_or(Found { el: x("autoFilter"), sort: None, ..old });
        self.hide_rows(sheet, &f, &[], first..=last.min(used));
    }

    /// After rows or columns went in or out: moves the sheet's own filter with its cells. One whose
    /// header row or every column is gone goes too, and what it hid shows.
    pub(super) fn shift_filter(&mut self, sheet: usize, rows: bool, at: u32, n: i64) {
        let Some(old) = self.found(sheet, |f| f.home == Home::Sheet) else { return };
        let Some(s) = self.sheets_mut().get_mut(sheet) else { return };
        let mut root = s.origin.get().cloned().unwrap_or_else(super::rules::new_worksheet);
        let moved = |mut r: Range| {
            if rows {
                (r.start.row, r.end.row) = super::commands::shift_span(r.start.row, r.end.row, at, n, crate::MAX_ROWS)?;
            } else {
                (r.start.col, r.end.col) = super::commands::shift_span(r.start.col, r.end.col, at, n, crate::MAX_COLS)?;
            }
            Some(r)
        };
        let new = moved(old.range);
        let headless = rows && n < 0 && (i64::from(at)..i64::from(at) - n).contains(&i64::from(old.range.start.row));
        super::commands::shift_table_filters(&mut root, &moved, (!rows).then_some((old.range, new.unwrap_or(old.range), at, n)));
        if headless {
            root.remove_children(ns::X, "autoFilter");
        }
        if s.origin.get() == Some(&root) {
            return;
        }
        s.origin = Origin::new(root);
        let now = self.found(sheet, |f| f.home == Home::Sheet);
        let lost = now.as_ref().map_or(0, |f| f.criteria().len()) < old.criteria().len();
        if lost {
            let _ = self.write_filter(sheet, &Home::Sheet, now.as_ref().map(|f| &f.el), None);
            self.release(sheet, old, now, rows, at, n);
        }
    }
}

/// Hides or shows a row, as a step already done.
fn set_hidden(s: &mut Sheet, sheet: usize, row: u32, hide: bool) -> CStep {
    let before = s.rows.binary_search_by_key(&row, |r| r.index).ok().map(|i| s.rows[i].origin.clone());
    let mut el = before.as_ref().and_then(Origin::get).cloned().unwrap_or_else(|| x("row"));
    if hide {
        el.set_attr("", "hidden", "1");
    } else {
        el.remove_attr("", "hidden");
    }
    let bare = el.attrs.is_empty() && el.children.is_empty();
    let after = Some(if bare { Origin::default() } else { Origin::new(el) });
    super::commands::apply_row_origin(s, row, after.as_ref());
    CStep::RowOrigin { sheet, row, before, after }
}

/// The hidden name Excel keeps for a sheet's filter, for sheets whose filter is new or moved.
/// LibreOffice and older Excel find the filter by it.
pub(crate) fn write_names(doc: &Document, workbook: &mut Element) -> bool {
    const NAME: &str = "_xlnm._FilterDatabase";
    let office_core::model::Body::Workbook { sheets } = &doc.body else { return false };
    let mut changed = false;
    for (i, s) in sheets.iter().enumerate() {
        let Some(range) = s.origin.get().and_then(|r| r.child(ns::X, "autoFilter")).and_then(tables::range) else { continue };
        let abs = |c: CellRef| format!("${}${}", CellRef::column_name(c.col), c.row + 1);
        let text = format!("{}!{}:{}", office_core::model::quote_sheet(&s.name), abs(range.start), abs(range.end));
        let own =
            |e: &Element| e.attr("name").is_some_and(|n| n.eq_ignore_ascii_case(NAME)) && e.attr("localSheetId") == Some(&i.to_string());
        let names = workbook.child(ns::X, "definedNames");
        let old = names.and_then(|d| d.elements().find(|e| own(e))).map(Element::text);
        if old.as_deref().is_some_and(|t| t.trim_start_matches('=') == text) || old.is_none() && s.untouched() {
            continue;
        }
        let mut names = names.cloned().unwrap_or_else(|| x("definedNames"));
        match old {
            Some(_) => names.elements_mut().filter(|e| own(e)).for_each(|e| e.children = vec![Node::Text(text.clone())]),
            None => {
                names.push(
                    x("definedName")
                        .with_attr("", "name", NAME)
                        .with_attr("", "localSheetId", i.to_string())
                        .with_attr("", "hidden", "1")
                        .with_text(text),
                );
            }
        }
        workbook.place(names, crate::WORKBOOK_ORDER);
        changed = true;
    }
    changed
}

/// The rows of a range a change goes to, in runs, when a filter leaves some out.
pub(super) fn visible_runs(range: Range, out: &HashSet<u32>) -> Vec<(u32, u32)> {
    let mut runs: Vec<(u32, u32)> = Vec::new();
    let mut gaps: Vec<u32> = out.iter().copied().filter(|r| (range.start.row..=range.end.row).contains(r)).collect();
    gaps.sort_unstable();
    let mut from = range.start.row;
    for gap in gaps {
        if gap > from {
            runs.push((from, gap - 1));
        }
        from = gap + 1;
    }
    if from <= range.end.row {
        runs.push((from, range.end.row));
    }
    runs
}

#[cfg(test)]
mod tests {
    use office_core::model::Kind;
    use office_core::opc::Package;

    use super::*;

    const LIST: &str =
        "Region\tSales\tDay\nNorth\t10\t1/5/2026\nSouth\t25\t1/6/2026\nnorth\t30\t2/1/2026\n\t5\t2/2/2026\nEast\t25\t1/5/2026";

    fn at(s: &str) -> CellRef {
        CellRef::parse(s).unwrap()
    }

    fn range(s: &str) -> Range {
        Range::parse(s).unwrap()
    }

    fn list() -> SheetsView {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.paste(0, range("A1"), LIST, None);
        v.toggle_filter(0, range("B3")).unwrap();
        v
    }

    /// The rows that show, numbered from 1.
    fn shown(v: &mut SheetsView) -> Vec<u32> {
        let g = v.grid(0);
        (0..g.content.0).filter(|&r| g.height(r) > 0.0).map(|r| r + 1).collect()
    }

    fn off(labels: &[&str]) -> Vec<String> {
        labels.iter().map(|s| s.to_string()).collect()
    }

    fn cond(op: &str, value: &str, value2: &str) -> Condition {
        Condition { op: op.into(), value: value.into(), value2: value2.into() }
    }

    fn part(v: &mut SheetsView, name: &str) -> String {
        String::from_utf8(Package::read(&v.save().unwrap()).unwrap().part(name).unwrap().to_vec()).unwrap()
    }

    #[test]
    fn filters_by_values_and_saves_what_excel_writes() {
        let mut v = list();
        assert_eq!(v.grid(0).filters.iter().map(|f| (f.row, f.c0, f.c1, f.r1)).collect::<Vec<_>>(), [(0, 0, 2, 5)]);
        let menu = v.filter_column(0, at("A1")).unwrap();
        assert_eq!((menu.header.as_str(), menu.numeric), ("Region", false));
        assert_eq!(menu.items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["East", "North", "South", ""]);
        v.set_filter(0, at("A1"), &off(&["south", ""]), None).unwrap();
        assert_eq!(shown(&mut v), [1, 2, 4, 6]);
        // The next column lists only what the first leaves in.
        let menu = v.filter_column(0, at("B1")).unwrap();
        assert_eq!(menu.items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["10", "25", "30"]);
        v.set_filter(0, at("C1"), &off(&["2/1/2026"]), None).unwrap();
        assert_eq!(shown(&mut v), [1, 2, 6]);
        let xml = part(&mut v, "xl/worksheets/sheet1.xml");
        assert!(xml.contains(r#"<sheetPr filterMode="1"/>"#), "{xml}");
        assert!(
            xml.contains(r#"<autoFilter ref="A1:C6"><filterColumn colId="0"><filters><filter val="North"/><filter val="East"/></filters></filterColumn><filterColumn colId="2"><filters><dateGroupItem year="2026" month="1" day="5" dateTimeGrouping="day"/></filters></filterColumn></autoFilter>"#),
            "{xml}"
        );
        assert!(xml.contains(r#"<row hidden="1" r="3">"#), "{xml}");
        let book = part(&mut v, "xl/workbook.xml");
        assert!(
            book.contains(r#"<definedName name="_xlnm._FilterDatabase" localSheetId="0" hidden="1">Sheet1!$A$1:$C$6</definedName>"#),
            "{book}"
        );
        // Read back, it's the same filter and can be cleared.
        let mut back = SheetsView::open(&v.save().unwrap(), "f.xlsx").unwrap();
        assert_eq!(shown(&mut back), [1, 2, 6]);
        assert_eq!(back.grid(0).filters[0].active, [0, 2]);
        let days = back.filter_column(0, at("C1")).unwrap();
        assert_eq!(days.items.iter().map(|i| (i.label.as_str(), i.on)).collect::<Vec<_>>(), [("1/5/2026", true), ("2/1/2026", false)]);
        back.clear_filter(0, at("A1")).unwrap();
        assert_eq!(shown(&mut back), [1, 2, 3, 4, 5, 6]);
        assert!(!part(&mut back, "xl/worksheets/sheet1.xml").contains("filterMode"));
        back.undo();
        assert_eq!(shown(&mut back), [1, 2, 6]);
        back.toggle_filter(0, range("A1")).unwrap();
        assert_eq!((shown(&mut back).len(), back.grid(0).filters.len()), (6, 0));
        v.undo();
        v.undo();
        assert_eq!(shown(&mut v).len(), 6);
    }

    #[test]
    fn conditions_pass_what_they_say_and_read_back() {
        let mut v = list();
        for (col, c, rows) in [
            ("B1", cond("greaterThan", "10", ""), vec![1, 3, 4, 6]),
            ("B1", cond("between", "10", "25"), vec![1, 2, 3, 6]),
            ("B1", cond("notEqual", "25", ""), vec![1, 2, 4, 5]),
            ("A1", cond("contains", "ort", ""), vec![1, 2, 4]),
            ("A1", cond("notContains", "OUT", ""), vec![1, 2, 4, 5, 6]),
            ("A1", cond("beginsWith", "e", ""), vec![1, 6]),
            ("A1", cond("endsWith", "TH", ""), vec![1, 2, 3, 4]),
            ("A1", cond("equals", "", ""), vec![1, 5]),
            ("A1", cond("notEqual", "", ""), vec![1, 2, 3, 4, 6]),
            ("C1", cond("lessThan", "2026-02-01", ""), vec![1, 2, 3, 6]),
        ] {
            v.set_filter(0, at(col), &[], Some(&c)).unwrap();
            assert_eq!(shown(&mut v), rows, "{c:?}");
            let read = v.filter_column(0, at(col)).unwrap();
            assert_eq!(read.condition, Some(c));
            v.clear_filter(0, at(col)).unwrap();
        }
        assert!(v.set_filter(0, at("B1"), &[], Some(&cond("greaterThan", " ", ""))).is_err());
        assert!(wildcard("a~*b*", "a*bc") && !wildcard("a~*b", "axb") && wildcard("*a?c", "zzabc") && !wildcard("", "a"));
    }

    #[test]
    fn changes_to_the_selection_leave_filtered_rows_alone() {
        let mut v = list();
        v.set_input(0, at("D2"), "=B2*2");
        v.set_input(0, at("D4"), "=B4*2");
        v.set_filter(0, at("A1"), &off(&["south", "", "east"]), None).unwrap();
        assert_eq!(shown(&mut v), [1, 2, 4]);
        let (text, clip) = v.copy(0, range("A2:D6"), None);
        assert_eq!(text, "North\t10\t1/5/2026\t20\nnorth\t30\t2/1/2026\t60\n");
        v.paste(0, range("F10"), &text, clip);
        assert_eq!(v.cell_info(0, at("I11")).input, "=G11*2");
        assert_eq!(v.cell_info(0, at("I11")).display, "60");
        v.autofill(0, range("B2"), range("B2:B6"));
        assert_eq!(["B3", "B4", "B5", "B6"].map(|c| crate::display(v.doc(), 0, at(c))), ["25", "10", "5", "25"]);
        v.clear_visible(0, range("B2:B6"));
        assert_eq!(["B2", "B3", "B4", "B5"].map(|c| crate::display(v.doc(), 0, at(c))), ["", "25", "", "5"]);
        v.delete_visible_rows(0, 1..=5);
        assert_eq!(crate::display(v.doc(), 0, at("A2")), "South");
        assert_eq!(v.grid(0).filters[0].r1, 3);
        v.undo();
        assert_eq!(crate::display(v.doc(), 0, at("A2")), "North");
    }

    #[test]
    fn a_filter_moves_with_its_cells_and_takes_in_rows_typed_under_it() {
        let mut v = list();
        v.set_filter(0, at("B1"), &off(&["25"]), None).unwrap();
        v.shift_rows(0, 0, 2);
        v.shift_cols(0, 0, 1);
        let f = v.grid(0).filters[0].clone();
        assert_eq!((f.row, f.c0, f.c1, f.r1, f.active), (2, 1, 3, 7, vec![2]));
        assert_eq!(shown(&mut v), [1, 2, 3, 4, 6, 7]);
        v.set_input(0, at("B9"), "West");
        v.set_input(0, at("C9"), "25");
        assert_eq!(shown(&mut v), [1, 2, 3, 4, 6, 7, 9]);
        v.reapply_filter(0, at("B3")).unwrap();
        assert_eq!((v.grid(0).filters[0].r1, shown(&mut v)), (8, vec![1, 2, 3, 4, 6, 7]));
        // Without its filtered column nothing is left out, and without its header there's no filter.
        v.shift_cols(0, 2, -1);
        assert_eq!((v.grid(0).filters[0].active.len(), shown(&mut v).len()), (0, 9));
        v.undo();
        v.shift_rows(0, 2, -1);
        assert_eq!((v.grid(0).filters.len(), shown(&mut v).len()), (0, 8));
        v.undo();
        assert_eq!(shown(&mut v), [1, 2, 3, 4, 6, 7]);
    }

    #[test]
    fn a_filter_that_goes_shows_every_row_it_hid() {
        // One in a table, and one of the sheet's own.
        for table in [true, false] {
            let mut v = SheetsView::blank(Kind::Sheets);
            v.paste(0, range("C3"), "Name\tPick\tN\na\tyes\t1\nb\tno\t2\nc\tyes\t3\nd\tno\t4\ne\tyes\t5", None);
            v.set_input(0, at("A12"), "end");
            if table {
                v.create_table(0, range("C3:E8")).unwrap();
            } else {
                v.toggle_filter(0, range("C3:E8")).unwrap();
            }
            v.set_filter(0, at("D3"), &off(&["yes"]), None).unwrap();
            let filtered = [1, 2, 3, 5, 7, 9, 10, 11, 12];
            assert_eq!(shown(&mut v), filtered);
            // Its header row, with and without the row above, and then every column of it.
            for (rows, at, n) in [(true, 2, -1), (true, 1, -2), (false, 2, -3)] {
                if rows {
                    v.shift_rows(0, at, n)
                } else {
                    v.shift_cols(0, at, n)
                }
                let left = if rows { 12 + n as i32 } else { 12 };
                assert_eq!((v.grid(0).filters.len(), shown(&mut v)), (0, (1..=left as u32).collect()), "{table} {rows} {at}");
                assert!(!part(&mut v, "xl/worksheets/sheet1.xml").contains("filterMode"));
                v.undo();
                assert_eq!((v.grid(0).filters[0].active.clone(), shown(&mut v)), (vec![3], filtered.to_vec()));
            }
            // With all its rows gone, what's hidden under it was hidden by hand.
            set_hidden(&mut v.sheets_mut()[0], 0, 9, true);
            v.shift_rows(0, 2, -6);
            assert_eq!(shown(&mut v), [1, 2, 3, 5, 6], "{table}");
        }
        // One that hid nothing leaves what's hidden by hand.
        let mut v = list();
        v.set_input(0, at("E6"), "end");
        set_hidden(&mut v.sheets_mut()[0], 0, 3, true);
        v.shift_cols(0, 0, -3);
        assert_eq!((v.grid(0).filters.len(), shown(&mut v)), (0, vec![1, 2, 3, 5, 6]));
        // A filtered table beside it goes on hiding its own rows.
        let mut v = list();
        v.paste(0, range("E1"), "A\tB\n1\tx\n2\ty\n3\tz\n4\tx\n5\tx", None);
        v.create_table(0, range("E1:F6")).unwrap();
        v.set_filter(0, at("A1"), &off(&["South"]), None).unwrap();
        v.set_filter(0, at("F1"), &off(&["z"]), None).unwrap();
        assert_eq!(shown(&mut v), [1, 2, 5, 6]);
        v.shift_cols(0, 0, -3);
        assert_eq!(shown(&mut v), [1, 2, 3, 5, 6]);
    }

    #[test]
    fn a_table_filters_in_its_own_part_and_sorts_only_what_shows() {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.paste(0, range("A1"), LIST, None);
        v.create_table(0, range("A1:C6")).unwrap();
        v.set_filter(0, at("A1"), &off(&["East"]), None).unwrap();
        v.sort(0, range("B2"), &[super::super::SortKey { col: 1, desc: true }], None).unwrap();
        let sales = (1..6).map(|r| crate::display(v.doc(), 0, CellRef::new(r, 1))).collect::<Vec<_>>();
        assert_eq!(sales, ["30", "25", "10", "5", "25"], "the hidden row stays");
        let xml = part(&mut v, "xl/tables/table1.xml");
        assert!(
            xml.contains(r#"</autoFilter><sortState ref="A2:C6"><sortCondition descending="1" ref="B2:B6"/></sortState><tableColumns"#),
            "{xml}"
        );
        assert_eq!(v.grid(0).filters[0].sorted, Some((1, true)));
        assert!(!part(&mut v, "xl/worksheets/sheet1.xml").contains("autoFilter"));
        v.toggle_filter(0, range("B2")).unwrap();
        assert_eq!((v.grid(0).filters.len(), shown(&mut v).len()), (0, 6));
        v.toggle_filter(0, range("B2")).unwrap();
        assert_eq!(v.grid(0).filters.len(), 1);
    }

    #[test]
    fn a_filter_writan_cant_work_out_keeps_hiding_its_rows() {
        let mut v = list();
        v.set_filter(0, at("B1"), &off(&["25"]), None).unwrap();
        // The same rows, as if by color.
        let root = v.sheets()[0].origin.get().unwrap().to_xml_string();
        let a = root.find("<filters>").unwrap();
        let b = root.find("</filters>").unwrap() + "</filters>".len();
        let colored = format!(r#"{}<colorFilter dxfId="0"/>{}"#, &root[..a], &root[b..]);
        v.sheets_mut()[0].origin = Origin::new(office_core::xml::parse(colored.as_bytes()).unwrap().root);
        v.changed(None);
        assert!(v.filter_column(0, at("B1")).unwrap().other);
        v.set_filter(0, at("A1"), &off(&[""]), None).unwrap();
        assert_eq!(shown(&mut v), [1, 2, 4]);
        v.set_filter(0, at("A1"), &[], None).unwrap();
        assert_eq!(shown(&mut v), [1, 2, 4, 5]);
        v.set_filter(0, at("B1"), &[], None).unwrap();
        assert_eq!(shown(&mut v).len(), 6);
    }

    #[test]
    fn a_hidden_formula_that_shares_its_text_survives_what_replaces_the_visible_one() {
        let shared = |v: &mut SheetsView| {
            let mut pkg = Package::read(&v.save().unwrap()).unwrap();
            let xml = part(v, "xl/worksheets/sheet1.xml");
            let xml = xml.replace(r#"<f>B2*2</f>"#, r#"<f t="shared" ref="D2:D6" si="0">B2*2</f>"#);
            let xml = (3..=6).fold(xml, |x, r| x.replace(&format!("<f>B{r}*2</f>"), r#"<f t="shared" si="0"/>"#));
            assert_eq!(xml.matches("si=\"0\"").count(), 5, "{xml}");
            pkg.replace("xl/worksheets/sheet1.xml", xml.into_bytes()).unwrap();
            SheetsView::open(&pkg.to_bytes().unwrap(), "s.xlsx").unwrap()
        };
        let mut v = list();
        (2..=6).for_each(|r| v.set_input(0, at(&format!("D{r}")), &format!("=B{r}*2")));
        v.set_filter(0, at("A1"), &off(&["South"]), None).unwrap();
        let kept = |v: &SheetsView| v.cell_info(0, at("D3")).input == "=B3*2" && v.cell_info(0, at("D3")).display == "50";
        let mut clear = shared(&mut v);
        clear.clear_visible(0, range("D2:D6"));
        assert!(kept(&clear), "clear");
        clear.undo();
        assert_eq!(clear.cell_info(0, at("D4")).input, "=B4*2");
        let mut fill = shared(&mut v);
        fill.set_input(0, at("E2"), "7");
        fill.autofill(0, range("E2"), range("D2:E2"));
        assert_eq!(fill.cell_info(0, at("D4")).input, "=B4*2", "typing over the first one");
        fill.set_input(0, at("D1"), "1");
        fill.autofill(0, range("D1"), range("D1:D6"));
        assert!(kept(&fill), "fill");
        assert!(kept(&SheetsView::open(&fill.save().unwrap(), "s.xlsx").unwrap()), "saved");
    }

    #[test]
    fn two_tables_side_by_side_each_keep_their_rows_hidden() {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.paste(0, range("A1"), "A\tB\t\tC\tD\n1\tx\t\t1\tp\n2\ty\t\t2\tq\n3\tz\t\t3\tr", None);
        v.create_table(0, range("A1:B4")).unwrap();
        v.create_table(0, range("D1:E4")).unwrap();
        v.set_filter(0, at("A1"), &off(&["1"]), None).unwrap();
        v.set_filter(0, at("D1"), &off(&["2"]), None).unwrap();
        assert_eq!(shown(&mut v), [1, 4]);
        v.clear_filter(0, at("D1")).unwrap();
        assert_eq!(shown(&mut v), [1, 3, 4]);
        // Its filtered column gone, a table filters nothing.
        v.shift_cols(0, 0, -1);
        assert_eq!(shown(&mut v), [1, 2, 3, 4]);
        v.undo();
        assert_eq!(shown(&mut v), [1, 3, 4]);
        // Cells picked inside a table sort whole rows of it.
        v.sort(0, range("E2:E3"), &[super::super::SortKey { col: 4, desc: true }], None).unwrap();
        v.clear_filter(0, at("A1")).unwrap();
        v.sort(0, range("A2:A4"), &[super::super::SortKey { col: 0, desc: true }], None).unwrap();
        assert_eq!(["A2", "B2", "A4", "B4"].map(|c| crate::display(v.doc(), 0, at(c))), ["3", "z", "1", "x"]);
    }

    #[test]
    fn deleting_scattered_rows_is_one_small_step() {
        let mut v = SheetsView::blank(Kind::Sheets);
        let rows: Vec<String> = (0..200).map(|i| format!("{}\t{i}", if i % 2 == 0 { "a" } else { "b" })).collect();
        v.paste(0, range("A1"), &format!("K\tN\n{}", rows.join("\n")), None);
        v.set_input(0, at("D1"), "=SUM(B2:B201)");
        v.toggle_filter(0, range("A1")).unwrap();
        v.set_filter(0, at("A1"), &off(&["b"]), None).unwrap();
        v.delete_visible_rows(0, 1..=200);
        assert!(v.history.undo_bytes() < 1_000_000, "{}", v.history.undo_bytes());
        assert_eq!(v.cell_info(0, at("D1")).input, "=SUM(B2:B101)");
        assert_eq!(crate::display(v.doc(), 0, at("B2")), "1");
        v.undo();
        assert_eq!((crate::display(v.doc(), 0, at("B3")), v.cell_info(0, at("D1")).input), ("1".to_string(), "=SUM(B2:B201)".to_string()));
    }

    #[test]
    fn filtering_reaches_the_others_while_shared() {
        let mut a = list();
        let bytes = a.save().unwrap();
        let mut a = SheetsView::open(&bytes, "a.xlsx").unwrap();
        let mut b = SheetsView::open(&bytes, "a.xlsx").unwrap();
        a.collab_start("a");
        b.collab_start("b");
        a.set_filter(0, at("A1"), &off(&["South"]), None).unwrap();
        a.sort(0, range("B2"), &[super::super::SortKey { col: 1, desc: false }], None).unwrap();
        while let Some(op) = a.collab_take() {
            let mut op = op;
            op["seq"] = 1.into();
            b.collab_receive(&op);
        }
        assert_eq!(shown(&mut b), shown(&mut a));
        assert_eq!(crate::display(b.doc(), 0, at("B2")), "5");
    }
}
