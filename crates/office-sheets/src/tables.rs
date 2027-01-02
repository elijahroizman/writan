use office_core::formats::common::rel_attr;
use office_core::model::{CellRef, Document, Range, Sheet};
use office_core::opc::Package;
use office_core::xml::{ns, Element};

use crate::formula::{RefPart, Reference, TableReference, TableRows};
use crate::{MAX_COLS, MAX_ROWS};

pub(crate) fn parts(pkg: &Package, sheet: &Sheet) -> Vec<(String, String)> {
    let Some((source, list)) = sheet.part.as_deref().zip(sheet.origin.get().and_then(|s| s.child(ns::X, "tableParts"))) else {
        return Vec::new();
    };
    let Ok(rels) = pkg.rels(source) else { return Vec::new() };
    list.children_named(ns::X, "tablePart")
        .filter_map(|entry| {
            let id = rel_attr(entry, "id")?;
            let rel = rels.get(id).filter(|r| r.is("table"))?;
            Some((id.to_string(), pkg.target(source, rel)?))
        })
        .collect()
}

/// [`parts`], and those of the pivot tables on the sheet: every part that says where on it something is.
pub(crate) fn placed(pkg: &Package, sheet: &Sheet) -> Vec<String> {
    let pivots = sheet.part.as_deref().and_then(|p| pkg.related(p, "pivotTable").ok()).unwrap_or_default();
    parts(pkg, sheet).into_iter().map(|(_, part)| part).chain(pivots.into_iter().map(|(_, part)| part)).collect()
}

pub(crate) fn range(el: &Element) -> Option<Range> {
    Range::parse(el.attr("ref")?).filter(|r| r.end.row < MAX_ROWS && r.end.col < MAX_COLS)
}

/// A table's total row: where it is, its columns, and the first of the rows it sums up.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct TotalRow {
    pub row: u32,
    pub c0: u32,
    pub c1: u32,
    pub first: u32,
}

pub(crate) fn total_rows(doc: &Document, sheet: &Sheet) -> Vec<TotalRow> {
    let Some(pkg) = doc.package.as_ref() else { return Vec::new() };
    let of = |part: &str| {
        let xml = pkg.xml_shared(part).ok()?;
        let count = |k: &str, or: u32| xml.root.attr(k).and_then(|n| n.parse::<u32>().ok()).unwrap_or(or);
        let range = range(&xml.root).filter(|_| count("totalsRowCount", 0) > 0)?;
        let first = range.start.row.saturating_add(count("headerRowCount", 1));
        (first < range.end.row).then_some(TotalRow { row: range.end.row, c0: range.start.col, c1: range.end.col, first })
    };
    parts(pkg, sheet).iter().filter_map(|(_, part)| of(part)).collect()
}

#[derive(Clone, Debug)]
pub(crate) struct Table {
    sheet: String,
    index: usize,
    name: String,
    display_name: String,
    range: Range,
    headers: u32,
    totals: u32,
    columns: Vec<String>,
}

impl Table {
    pub(crate) fn read(pkg: &Package, sheets: &[Sheet]) -> Vec<Self> {
        sheets
            .iter()
            .enumerate()
            .flat_map(|(i, s)| {
                parts(pkg, s).into_iter().filter_map(move |(_, part)| {
                    let el = pkg.xml(&part).ok()?.root;
                    if !el.is(ns::X, "table") {
                        return None;
                    }
                    let range = range(&el)?;
                    let headers = el.attr("headerRowCount").and_then(|n| n.parse::<u32>().ok()).unwrap_or(1).min(range.rows());
                    let totals = el.attr("totalsRowCount").and_then(|n| n.parse::<u32>().ok()).unwrap_or(0).min(range.rows() - headers);
                    let display_name = el.attr("displayName")?.to_string();
                    Some(Self {
                        sheet: s.name.clone(),
                        index: i,
                        name: el.attr("name").unwrap_or(&display_name).to_string(),
                        display_name,
                        range,
                        headers,
                        totals,
                        columns: el
                            .child(ns::X, "tableColumns")?
                            .children_named(ns::X, "tableColumn")
                            .map(|c| office_core::formats::xlsx::unescape(c.attr("name").unwrap_or("")))
                            .collect(),
                    })
                })
            })
            .collect()
    }

    pub(crate) fn remap_index(&mut self, map: impl Fn(usize) -> usize) {
        self.index = map(self.index);
    }

    pub(crate) fn overlaps(&self, sheet: usize, range: &Range) -> bool {
        self.index == sheet && crate::view::commands::overlaps(&self.range, range)
    }

    /// What formulas call it.
    pub(crate) fn called(&self) -> &str {
        &self.display_name
    }

    /// Whether that's `name`.
    pub(crate) fn is_called(&self, name: &str) -> bool {
        self.display_name.eq_ignore_ascii_case(name) || self.name.eq_ignore_ascii_case(name)
    }

    pub(crate) fn find<'b>(tables: &'b [Self], name: Option<&str>, here: Option<(usize, CellRef)>) -> Option<&'b Self> {
        let name = name.map(str::to_uppercase);
        tables.iter().find(|t| match &name {
            Some(n) => t.display_name.to_uppercase() == *n || t.name.to_uppercase() == *n,
            None => here.is_some_and(|(index, at)| index == t.index && t.range.contains(at)),
        })
    }

    pub(crate) fn resolve(&self, r: &TableReference, here: Option<(usize, CellRef)>) -> Result<Vec<Reference>, &'static str> {
        let column = |name: &str| {
            let name = name.to_uppercase();
            self.columns
                .iter()
                .position(|c| c.to_uppercase() == name)
                .and_then(|c| u32::try_from(c).ok())
                .filter(|&c| c < self.range.cols())
                .map(|c| self.range.start.col + c)
                .ok_or("#REF!")
        };
        let first = r.first_column.as_deref().map(column).transpose()?;
        let last = r.last_column.as_deref().map(column).transpose()?;
        let (left, right) = match (first, last) {
            (Some(a), Some(b)) => (a.min(b), a.max(b)),
            (Some(c), None) => (c, c),
            _ => (self.range.start.col, self.range.end.col),
        };
        let top = self.range.start.row;
        let bottom = self.range.end.row + 1;
        let data = top + self.headers..bottom - self.totals;
        let sections = if r.rows.is_empty() { &[TableRows::Data] } else { r.rows.as_slice() };
        let mut spans = Vec::new();
        for section in sections {
            let span = match section {
                TableRows::All => top..bottom,
                TableRows::Headers => top..data.start,
                TableRows::Data => data.clone(),
                TableRows::Totals => data.end..bottom,
                TableRows::ThisRow => {
                    let (_, at) = here.filter(|(index, at)| *index == self.index && data.contains(&at.row)).ok_or("#VALUE!")?;
                    at.row..at.row + 1
                }
            };
            if !span.is_empty() {
                spans.push(span);
            }
        }
        spans.sort_unstable_by_key(|r| r.start);
        let mut joined: Vec<std::ops::Range<u32>> = Vec::new();
        for span in spans {
            if let Some(last) = joined.last_mut().filter(|last| last.end >= span.start) {
                last.end = last.end.max(span.end);
            } else {
                joined.push(span);
            }
        }
        let part = |row, col| RefPart { row: Some(row), col: Some(col), row_abs: true, col_abs: true };
        Ok(joined
            .into_iter()
            .map(|span| Reference {
                sheet: (!here.is_some_and(|(index, _)| index == self.index)).then(|| self.sheet.to_string()),
                start: part(span.start, left),
                end: Some(part(span.end - 1, right)),
            })
            .collect())
    }
}
