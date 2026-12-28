//! What a pivot table shows where, for GETPIVOTDATA. The table's cells are plain values, and its
//! own part says which items each of its rows and columns is for.

use office_core::model::{Body, CellRef, Document, Range};
use office_core::xml::{ns, Element};

use crate::eval::{self, V};
use crate::parse_bool;

/// A row or column: the item it's for of each field, and which of the values it has.
struct Line {
    items: Vec<(usize, usize)>,
    value: usize,
    subtotal: bool,
}

/// Whether `root` is a pivot table's definition.
pub(crate) fn is_pivot(root: &Element) -> bool {
    root.is(ns::X, "pivotTableDefinition")
}

/// The number in an attribute. The only one of its kind here: the engine's start and its on-demand part both need it, and
/// the compiler would merge copies and could name the shared one after either.
pub(crate) fn parsed<T: std::str::FromStr>(el: &Element, name: &str) -> Option<T> {
    el.attr(name)?.parse().ok()
}

fn number(el: &Element, name: &str) -> Option<i64> {
    parsed(el, name)
}

fn list<'a>(root: &'a Element, name: &str) -> Vec<&'a Element> {
    root.child(ns::X, name).map(|l| l.elements().collect()).unwrap_or_default()
}

/// The rows (or columns) of the table, from its `rowItems` and `rowFields`.
fn lines(root: &Element, items: &str, fields: &str) -> Vec<Line> {
    // -2 stands for the values.
    let fields: Vec<i64> = list(root, fields).into_iter().map(|f| number(f, "x").unwrap_or(0)).collect();
    let mut last: Vec<usize> = Vec::new();
    let mut out = Vec::new();
    for i in list(root, items) {
        // The first `r` are the same as the line before's.
        let kept = number(i, "r").unwrap_or(0).max(0) as usize;
        let mut own = last[..kept.min(last.len())].to_vec();
        own.extend(i.children_named(ns::X, "x").map(|x| number(x, "v").unwrap_or(0).max(0) as usize));
        let grand = i.attr("t") == Some("grand");
        let placed = fields.iter().zip(&own).filter(|(f, _)| **f >= 0 && !grand).map(|(f, x)| (*f as usize, *x)).collect();
        let value = number(i, "i").unwrap_or(0).max(0) as usize;
        out.push(Line { items: placed, value, subtotal: i.attr("t").is_some_and(|t| t != "data") });
        last = own;
    }
    if out.is_empty() {
        out.push(Line { items: Vec::new(), value: 0, subtotal: true });
    }
    out
}

/// What an item of the pivot cache is.
fn item(e: &Element) -> V {
    let v = e.attr("v").unwrap_or_default();
    match e.local.as_str() {
        "n" => v.parse().map_or(V::Empty, V::Num),
        "b" => V::Bool(parse_bool(v) == Some(true)),
        "m" => V::Text("(blank)".into()),
        // `2026-01-31T00:00:00`
        "d" => eval::text_number(&v.replace('T', " ")).map_or(V::Empty, V::Num),
        _ => V::Text(v.into()),
    }
}

/// The cells a pivot table has: its own, and those of the filters over it.
pub(crate) fn areas(root: &Element) -> Vec<Range> {
    let Some(location) = root.child(ns::X, "location") else { return Vec::new() };
    let Some(own) = crate::tables::range(location) else { return Vec::new() };
    let count = |k: &str| number(location, k).and_then(|n| u32::try_from(n).ok()).unwrap_or(0);
    let (rows, cols) = (count("rowPageCount"), count("colPageCount").max(1));
    let top = own.start.row.checked_sub(rows + 1).filter(|_| rows > 0);
    let over = top.map(|top| Range {
        start: CellRef::new(top, own.start.col),
        end: CellRef::new(top + rows - 1, (own.start.col + cols * 3 - 2).min(crate::MAX_COLS - 1)),
    });
    std::iter::once(own).chain(over).collect()
}

/// The cells of a sheet's pivot tables, each with those of the filters over it.
pub(crate) fn on_sheet(doc: &Document, sheet: usize) -> Vec<Vec<Range>> {
    let found = || {
        let Body::Workbook { sheets } = &doc.body else { return None };
        let pkg = doc.package.as_ref()?;
        let parts = pkg.related(sheets.get(sheet)?.part.as_deref()?, "pivotTable").ok()?;
        Some(parts.into_iter().filter_map(|(_, p)| Some(areas(&pkg.xml_shared(&p).ok()?.root))).filter(|a| !a.is_empty()).collect())
    };
    found().unwrap_or_default()
}

/// The cells of the pivot table over `at` that show `field` where each named field is the item
/// given, the likeliest first.
pub(crate) fn find(doc: &Document, sheet: usize, at: (u32, u32), field: &str, wanted: &[(String, V)]) -> Option<Vec<(u32, u32)>> {
    let Body::Workbook { sheets } = &doc.body else { return None };
    let pkg = doc.package.as_ref()?;
    let part = sheets.get(sheet)?.part.as_deref()?;
    let at = CellRef::new(at.0, at.1);
    let (table, part) = pkg.related(part, "pivotTable").ok()?.into_iter().find_map(|(_, part)| {
        let xml = pkg.xml_shared(&part).ok()?;
        let over = crate::tables::range(xml.root.child(ns::X, "location")?)?.contains(at);
        over.then_some((xml, part))
    })?;
    let root = &table.root;
    let cache = pkg.related(&part, "pivotCacheDefinition").ok()?.into_iter().next()?.1;
    let cache = pkg.xml_shared(&cache).ok()?;
    let cached = list(&cache.root, "cacheFields");
    let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
    let shown = list(root, "pivotFields");
    let named = |name: &str| {
        let is = |i: usize| {
            shown.get(i).and_then(|f| f.attr("name")).is_some_and(|n| same(n, name))
                || cached.get(i).and_then(|f| f.attr("name")).is_some_and(|n| same(n, name))
        };
        (0..cached.len()).find(|i| is(*i))
    };
    // By what the table calls it (`Sum of Sales`), or by its field.
    let values = list(root, "dataFields");
    let value = values.iter().position(|v| v.attr("name").is_some_and(|n| same(n, field))).or_else(|| {
        values.iter().position(|v| number(v, "fld").and_then(|f| usize::try_from(f).ok()) == named(field) && named(field).is_some())
    })?;
    // Which of the table's items shows what's in the cache at each place.
    let mut picked: Vec<(usize, usize)> = Vec::new();
    for (name, wanted) in wanted {
        let f = named(name)?;
        let shared = cached.get(f)?;
        let grouped = shared.child(ns::X, "fieldGroup").and_then(|g| g.child(ns::X, "groupItems"));
        let known: Vec<&Element> = grouped.or_else(|| shared.child(ns::X, "sharedItems"))?.elements().collect();
        let is = |v: &V| {
            eval::compare(v, wanted).is_ok_and(|o| o.is_eq())
                || matches!((v, wanted), (V::Num(n), V::Text(t)) if eval::text_number(t) == Some(*n))
                || matches!((v, wanted), (V::Text(a), V::Num(n)) if eval::text_number(a) == Some(*n))
        };
        let items = list(shown.get(f)?, "items");
        let place = items.iter().position(|i| {
            let named = i.attr("n").is_some_and(|n| is(&V::Text(n.into())));
            named || number(i, "x").and_then(|x| known.get(usize::try_from(x).ok()?)).is_some_and(|e| is(&item(e)))
        })?;
        // One the whole table is filtered to says nothing of rows or columns.
        let page = list(root, "pageFields").into_iter().find(|p| number(p, "fld") == Some(f as i64));
        match page {
            Some(p) if number(p, "item") == Some(place as i64) => {}
            Some(_) => return None,
            None => picked.push((f, place)),
        }
    }
    let (rows, cols) = (lines(root, "rowItems", "rowFields"), lines(root, "colItems", "colFields"));
    let location = root.child(ns::X, "location")?;
    let start = crate::tables::range(location)?.start;
    let first = |name: &str| number(location, name).and_then(|n| u32::try_from(n).ok()).unwrap_or(1);
    let (top, left) = (start.row + first("firstDataRow"), start.col + first("firstDataCol"));
    let mut found = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        for (c, col) in cols.iter().enumerate() {
            // Values are beside or under one another, so only one of the two says which it is.
            let fits = row.items.len() + col.items.len() == picked.len()
                && row.items.iter().chain(&col.items).all(|i| picked.contains(i))
                && row.value.max(col.value) == value;
            if fits {
                found.push((!(row.subtotal || col.subtotal), (top + r as u32, left + c as u32)));
            }
        }
    }
    found.sort_by_key(|f| f.0);
    Some(found.into_iter().map(|f| f.1).collect())
}
