//! The same for the kinds of chart Office 2016 brought, such as waterfalls and treemaps (`cx:chartSpace`). Each
//! series names its data by id, and the data is beside the chart: `cx:strDim` and `cx:numDim`, with their cells.

use super::*;
use crate::xml::ns::CX;

const PLOT: [&str; 3] = ["chart", "plotArea", "plotAreaRegion"];

/// The series with data of their own. A Pareto chart's line goes by its columns'.
fn series(root: &Element) -> impl Iterator<Item = &Element> {
    root.path(CX, &PLOT).into_iter().flat_map(|p| p.children_named(CX, "series")).filter(|s| own(s))
}

pub fn own(series: &Element) -> bool {
    series.attr("ownerIdx").is_none() && series.attr("layoutId") != Some("paretoLine")
}

fn data_id(series: &Element) -> Option<&str> {
    series.child(CX, "dataId")?.attr("val")
}

fn data<'a>(root: &'a Element, series: &Element) -> Option<&'a Element> {
    let id = data_id(series)?;
    root.child(CX, "chartData")?.children_named(CX, "data").find(|d| d.attr("id") == Some(id))
}

fn is_dimension(el: &Element) -> bool {
    el.is(CX, "strDim") || el.is(CX, "numDim")
}

fn dimension(data: &Element, category: bool) -> Option<&Element> {
    data.elements().find(|d| super::super::chart::dimension(d, category))
}

/// What a row has besides a category and a value, such as which country a map means by a name. It may be only in
/// the chart, with no cells.
fn others(data: &Element) -> impl Iterator<Item = &Element> {
    let main = |d: &Element| [true, false].iter().any(|c| super::super::chart::dimension(d, *c));
    data.elements().filter(move |d| is_dimension(d) && !main(d))
}

fn cells(el: Option<&Element>) -> Option<(String, Range)> {
    parse_ref(&el?.child(CX, "f")?.text())
}

/// Where the data is, when it's in columns or rows side by side.
pub(super) fn region(root: &Element) -> Option<Region> {
    let all: Vec<&Element> = series(root).collect();
    let value = |s: &Element| cells(dimension(data(root, s)?, false));
    let (sheet, first) = value(all.first()?)?;
    let named = |s: &Element| cells(s.path(CX, &["tx", "txData"]));
    let across = if first.start == first.end { named(all[0])?.1.start.row == first.start.row } else { first.start.row == first.end.row };
    let turned = |(on, r): (String, Range)| turn(&sheet, across, &on, r);
    let lines = turned((sheet.clone(), first))?.1;
    let top = lines.0.checked_sub(1)?;
    let mut out = Region { sheet: sheet.clone(), across, lines: (top, lines.1), categories: Vec::new(), series: Vec::new() };
    for (i, s) in all.iter().enumerate() {
        let (columns, on) = turned(value(s)?)?;
        if columns.0 != columns.1 || on != lines || turned(named(s)?)? != (columns, (top, top)) {
            return None;
        }
        out.series.push(Columns { x: None, values: columns.0, sizes: None });
        // One that counts how often values come up has none.
        let categories = match dimension(data(root, s)?, true) {
            Some(d) => {
                let (columns, on) = turned(cells(Some(d))?)?;
                if on != lines || (columns.1 - columns.0 + 1) as usize != d.children_named(CX, "lvl").count().max(1) {
                    return None;
                }
                (columns.0..=columns.1).collect()
            }
            None => Vec::new(),
        };
        if i > 0 && categories != out.categories {
            return None;
        }
        out.categories = categories;
    }
    let mut used: Vec<u32> = out.used().collect();
    for d in all.iter().filter_map(|s| data(root, s)).flat_map(others).filter(|d| d.child(CX, "f").is_some()) {
        let (columns, on) = turned(cells(Some(d))?)?;
        if columns.0 != columns.1 || on != lines {
            return None;
        }
        used.push(columns.0);
    }
    used.sort_unstable();
    (used.windows(2).all(|w| w[0] != w[1]) && !linked(&sheet)).then_some(out)
}

/// Whether the data can go on a sheet of its own.
pub(super) fn movable(root: &Element) -> bool {
    let mut refs = root.child(CX, "chartData").into_iter().flat_map(|d| d.children_named(CX, "data")).flat_map(Element::elements);
    root.descendant(CX, "externalData").is_some()
        && series(root).next().is_some()
        && series(root)
            .all(|s| data(root, s).is_some_and(|d| dimension(d, false).is_some() && others(d).all(|o| o.child(CX, "f").is_none())))
        && refs.all(|d| d.child(CX, "f").is_none_or(|f| !linked(&f.text())))
}

/// Only boxes and whiskers come in several series. PowerPoint shows the first of any other's.
pub(super) fn many(root: &Element) -> bool {
    series(root).all(|s| s.attr("layoutId") == Some("boxWhisker"))
}

/// What the categories are grouped in, the widest first.
pub fn groups(root: &Element) -> Vec<Vec<String>> {
    let first = series(root).next().and_then(|s| dimension(data(root, s)?, true));
    let mut all: Vec<_> = first.into_iter().flat_map(|d| d.children_named(CX, "lvl")).skip(1).map(points).collect();
    all.reverse();
    all
}

fn points(level: &Element) -> Vec<String> {
    let count = level.attr("ptCount").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0).min(MOST_CELLS);
    let mut out = vec![String::new(); count];
    for p in level.children_named(CX, "pt") {
        if let Some(at) = p.attr("idx").and_then(|i| i.parse::<usize>().ok()).and_then(|i| out.get_mut(i)) {
            *at = p.text();
        }
    }
    out
}

/// A level of `had`'s with other points.
fn level(had: Option<&Element>, points: impl Iterator<Item = Option<String>>) -> Element {
    let mut out = had.cloned().unwrap_or_else(|| Element::new(CX, "lvl"));
    out.children.clear();
    let mut count = 0;
    for (i, p) in points.enumerate() {
        count = i + 1;
        if let Some(p) = p.filter(|p| !p.is_empty()) {
            out.push(Element::new(CX, "pt").with_attr("", "idx", i.to_string()).with_text(p));
        }
    }
    out.set_attr("", "ptCount", count.to_string());
    out
}

fn put(dimension: &mut Element, f: Option<String>, levels: Vec<Element>, moved: bool) {
    if let Some(f) = f {
        let mut formula = dimension.child(CX, "f").cloned().unwrap_or_else(|| Element::new(CX, "f"));
        formula.children = vec![Node::Text(f)];
        if moved {
            // Now in columns, with nothing that names them.
            formula.remove_attr("", "dir");
            dimension.remove_children(CX, "nf");
        }
        dimension.remove_children(CX, "f");
        dimension.children.insert(0, Node::Element(formula));
    }
    dimension.remove_children(CX, "lvl");
    let at =
        dimension.children.iter().position(|n| matches!(n, Node::Element(e) if e.is(CX, "extLst"))).unwrap_or(dimension.children.len());
    dimension.children.splice(at..at, levels.into_iter().map(Node::Element));
}

pub(super) fn apply(root: &mut Element, table: &ChartTable, changes: &mut Changes) -> Option<()> {
    // It stays the kind it is.
    if table.kind.is_some() {
        return None;
    }
    let was = region(root);
    let at = match &was {
        Some(was) => was.fitted(table),
        None if movable(root) => {
            let mut at = Region::beside(SHEET, table);
            if series(root).all(|s| data(root, s).is_none_or(|d| dimension(d, true).is_none())) {
                at.categories.clear();
            }
            at
        }
        None => return None,
    };
    resize(root, table)?;
    let ids: Vec<String> = series(root).filter_map(data_id).map(str::to_string).collect();
    let mut beside = Vec::new();
    for (i, id) in ids.iter().enumerate() {
        let of = root.child_mut(CX, "chartData")?.elements_mut().find(|d| d.is(CX, "data") && d.attr("id") == Some(id))?;
        for d in of.elements_mut().filter(|d| is_dimension(d)) {
            let had: Vec<Element> = d.children_named(CX, "lvl").cloned().collect();
            if super::super::chart::dimension(d, false) {
                let values = table.series[i].values.iter().map(|v| v.map(format_number));
                put(d, Some(at.values(at.series[i].values)), vec![level(had.first(), values)], was.is_none());
                if let Some(name) = d.child_mut(CX, "nf") {
                    name.children = vec![Node::Text(at.name(i))];
                }
            } else if super::super::chart::dimension(d, true) {
                let all = std::iter::once(&table.categories).chain(table.groups.iter().rev()).take(at.categories.len().max(1));
                let levels = all.enumerate().map(|(n, l)| level(had.get(n), l.iter().cloned().map(Some))).collect();
                put(d, at.beside_of(i), levels, was.is_none());
            } else {
                // It goes with its row. PowerPoint finds out a new one's.
                let old = had.first().map(points).unwrap_or_default();
                let rows = (0..table.categories.len()).map(|n| table.rows.as_ref().map_or(Some(n), |r| r[n]));
                let now: Vec<Option<String>> = rows.map(|r| old.get(r?).cloned().filter(|v| !v.is_empty())).collect();
                let Some((_, range)) = cells(Some(d)) else {
                    put(d, None, vec![level(had.first(), now.into_iter())], false);
                    continue;
                };
                let column = if at.across { range.start.row } else { range.start.col };
                let number = d.is(CX, "numDim");
                put(d, Some(at.values(column)), vec![level(had.first(), now.iter().cloned())], was.is_none());
                beside.push((column, number, now));
            }
        }
    }
    for (i, ser) in root
        .child_mut(CX, "chart")?
        .child_mut(CX, "plotArea")?
        .child_mut(CX, "plotAreaRegion")?
        .elements_mut()
        .filter(|s| s.is(CX, "series") && own(s))
        .enumerate()
    {
        let name = Element::new(CX, "txData")
            .with_child(Element::new(CX, "f").with_text(at.name(i)))
            .with_child(Element::new(CX, "v").with_text(&table.series[i].name));
        ser.remove_children(CX, "tx");
        ser.children.insert(0, Node::Element(Element::new(CX, "tx").with_child(name)));
        follow_rows(ser, table);
    }
    write_cells(root, table, was.as_ref(), &at, changes);
    let last = was.as_ref().map_or(at.lines.1, |w| w.lines.1.max(at.lines.1));
    for (column, number, values) in beside {
        let mut values = values.into_iter();
        for line in at.lines.0 + 1..=last {
            let value = match values.next().flatten() {
                Some(v) if number => super::number(&v).map_or(Value::Empty, Value::Number),
                Some(v) => Value::Text(v.as_str().into()),
                None => Value::Empty,
            };
            changes.cells.push(CellChange { sheet: at.sheet.clone(), at: at.cell(line, column), value });
        }
    }
    changes.region = Some(at);
    Some(())
}

/// Keeps what's about a row on it: a point's look and label, and which bars of a waterfall are totals.
fn follow_rows(el: &mut Element, table: &ChartTable) {
    el.children.retain_mut(|n| {
        let Node::Element(e) = n else { return true };
        let total = e.is(CX, "idx");
        if !total && !["dataPt", "dataLabel", "dataLabelHidden"].iter().any(|name| e.is(CX, name)) {
            if e.is(CX, "dataLabels") || e.is(CX, "layoutPr") || e.is(CX, "subtotals") {
                follow_rows(e, table);
            }
            return true;
        }
        let key = if total { "val" } else { "idx" };
        let Some(was) = e.attr(key).and_then(|v| v.parse::<usize>().ok()) else { return true };
        let Some(now) = place(table, was) else { return false };
        e.set_attr("", key, now.to_string());
        true
    });
}

/// Gives the chart the series the table has. A new one looks like the last.
fn resize(root: &mut Element, table: &ChartTable) -> Option<()> {
    let had: Vec<Element> = series(root).cloned().collect();
    let same = had.len() == table.series.len() && (0..had.len()).all(|i| table.was(i) == Some(i));
    if same {
        return Some(());
    }
    if !many(root) {
        return None;
    }
    let mut data: Vec<Element> = root.child(CX, "chartData")?.children_named(CX, "data").cloned().collect();
    let number = |v: Option<&str>| v.and_then(|v| v.parse::<u32>().ok());
    let mut id = data.iter().filter_map(|d| number(d.attr("id"))).max().map_or(0, |n| n + 1);
    let mut look = had.iter().filter_map(|s| number(s.attr("formatIdx"))).max().map_or(had.len() as u32, |n| n + 1);
    let mut now: Vec<Element> = Vec::new();
    for i in 0..table.series.len() {
        if let Some(s) = table.was(i).and_then(|w| had.get(w)) {
            now.push(s.clone());
            continue;
        }
        let mut s = now.last().or(had.last())?.clone();
        for name in ["dataPt", "extLst"] {
            s.remove_children(CX, name);
        }
        if let Some(labels) = s.child_mut(CX, "dataLabels") {
            labels.remove_children(CX, "dataLabel");
            labels.remove_children(CX, "dataLabelHidden");
        }
        if let Some(shape) = s.child_mut(CX, "spPr") {
            paint(shape, &format!("accent{}", look % 6 + 1));
        }
        s.set_attr("", "formatIdx", look.to_string());
        // Office numbers them in the first part of an id they share the rest of.
        if let Some(rest) = s.attr("uniqueId").and_then(|u| u.get(9..)).map(str::to_string) {
            s.set_attr("", "uniqueId", format!("{{{look:08X}{rest}"));
        }
        let mut own = data.iter().find(|d| d.attr("id") == data_id(&s))?.clone();
        own.set_attr("", "id", id.to_string());
        data.push(own);
        s.child_mut(CX, "dataId")?.set_attr("", "val", id.to_string());
        id += 1;
        look += 1;
        now.push(s);
    }
    let used = |d: &Element| now.iter().any(|s| data_id(s) == d.attr("id")) || !had.iter().any(|s| data_id(s) == d.attr("id"));
    data.retain(used);
    swap(root.child_mut(CX, "chartData")?, "data", data);
    let region = root.child_mut(CX, "chart")?.child_mut(CX, "plotArea")?.child_mut(CX, "plotAreaRegion")?;
    swap(region, "series", now);
    Some(())
}

/// Puts others in place of the elements called `name`.
fn swap(el: &mut Element, name: &str, with: Vec<Element>) {
    let is = |n: &Node| matches!(n, Node::Element(e) if e.is(CX, name));
    let at = el.children.iter().position(is).unwrap_or(el.children.len());
    el.children.retain(|n| !is(n));
    el.children.splice(at..at, with.into_iter().map(Node::Element));
}
