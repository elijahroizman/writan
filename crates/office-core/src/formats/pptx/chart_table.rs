//! A chart's data as one table, a column for each series beside the categories: what makes a new chart, and
//! what adds and takes out rows and series, or changes the kind, of one that's there. Its workbook gets the
//! same table, which PowerPoint opens to edit the data.

use serde::{Deserialize, Serialize};

use super::chart::{CellChange, Changes};
use crate::formats::xlsx::chart::{chart_space, group_kind, read_chart, read_data, read_series, series_color};
use crate::model::{
    format_number, parse_ref, quote_sheet, CellRef, Chart, ChartGrouping, ChartKind, ChartSeries, LegendPosition, Range, SeriesCache, Value,
};
use crate::xml::{
    ns::{A, C},
    Element, Node,
};

/// More than any chart shows, and few enough to go through at each change.
const MOST_CELLS: usize = 100_000;
const MOST_SERIES: usize = 255;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChartTable {
    /// None leaves a chart of several kinds, or of one Writan doesn't make, as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ChartKind>,
    #[serde(default)]
    pub grouping: ChartGrouping,
    /// Or the x values of a scatter chart.
    pub categories: Vec<String>,
    pub series: Vec<TableSeries>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TableSeries {
    pub name: String,
    pub values: Vec<Option<f64>>,
}

impl ChartTable {
    /// What a new chart starts with, as PowerPoint's do.
    pub fn sample(kind: ChartKind, grouping: ChartGrouping) -> ChartTable {
        let table = |categories: &[&str], series: &[(&str, &[f64])]| ChartTable {
            kind: Some(kind),
            grouping,
            categories: categories.iter().map(|c| c.to_string()).collect(),
            series: series
                .iter()
                .map(|(name, values)| TableSeries { name: name.to_string(), values: values.iter().map(|v| Some(*v)).collect() })
                .collect(),
        };
        match kind {
            ChartKind::Pie | ChartKind::Doughnut => {
                table(&["1st Qtr", "2nd Qtr", "3rd Qtr", "4th Qtr"], &[("Sales", &[8.2, 3.2, 1.4, 1.2])])
            }
            ChartKind::Scatter => table(&["0.7", "1.8", "2.6"], &[("Y values", &[2.7, 3.2, 0.8])]),
            _ => table(
                &["Category 1", "Category 2", "Category 3", "Category 4"],
                &[("Series 1", &[4.3, 2.5, 3.5, 4.5]), ("Series 2", &[2.4, 4.4, 1.8, 2.8]), ("Series 3", &[2.0, 2.0, 3.0, 5.0])],
            ),
        }
    }

    pub(super) fn parse(json: &str) -> Option<ChartTable> {
        let table: ChartTable = serde_json::from_str(json).ok()?;
        let rows = table.categories.len();
        let fits = (1..=MOST_SERIES).contains(&table.series.len()) && rows >= 1 && rows * table.series.len() <= MOST_CELLS;
        let square = table.series.iter().all(|s| s.values.len() == rows && s.values.iter().flatten().all(|v| v.is_finite()));
        (fits && square && table.kind != Some(ChartKind::Other)).then_some(table)
    }
}

/// Where a chart's data is in its workbook: names over their values, side by side, after the categories.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Region {
    pub sheet: String,
    /// From the corner over the categories to the last value.
    pub range: Range,
}

impl Region {
    fn new() -> Region {
        let corner = CellRef::new(0, 0);
        Region { sheet: "Sheet1".into(), range: Range { start: corner, end: corner } }
    }

    /// The reference to some rows of a column, from the top one with the names.
    fn at(&self, col: usize, rows: std::ops::RangeInclusive<usize>) -> String {
        let start = self.range.start;
        let cell = |row: usize| {
            let at = CellRef::new(start.row + row as u32, start.col + col as u32).to_string();
            let letters = at.trim_end_matches(|c: char| c.is_ascii_digit()).len();
            format!("${}${}", &at[..letters], &at[letters..])
        };
        let (from, to) = (cell(*rows.start()), cell(*rows.end()));
        let sheet = quote_sheet(&self.sheet);
        if from == to {
            format!("{sheet}!{from}")
        } else {
            format!("{sheet}!{from}:{to}")
        }
    }
}

fn series_of(plot: &Element) -> impl Iterator<Item = (&Element, &Element)> {
    let groups = plot.elements().filter(|g| g.in_ns(C) && g.local.ends_with("Chart"));
    groups.flat_map(|g| g.children_named(C, "ser").map(move |s| (g, s)))
}

fn plot(root: &Element) -> Option<&Element> {
    root.child(C, "chart")?.child(C, "plotArea")
}

/// Where a chart's data is, when it's laid out as PowerPoint lays it out, so that it can grow and shrink.
pub(super) fn region(root: &Element) -> Option<Region> {
    let mut found: Option<Region> = None;
    for (i, (group, ser)) in series_of(plot(root)?).enumerate() {
        if group.local == "bubbleChart" || group.local == "stockChart" {
            return None;
        }
        let s = read_series(ser);
        let cat = ser.child(C, "cat").or_else(|| ser.child(C, "xVal"));
        if cat.is_some_and(|c| c.child(C, "multiLvlStrRef").is_some()) {
            return None;
        }
        let (sheet, name) = parse_ref(s.name_ref.as_deref()?)?;
        let (same, values) = parse_ref(&s.values)?;
        let top = CellRef::new(name.start.row, name.start.col.checked_sub(i as u32 + 1)?);
        let this = Region { sheet, range: Range { start: top, end: CellRef::new(values.end.row, name.start.col) } };
        let column = |r: Range, col: u32| r.start == CellRef::new(top.row + 1, col) && r.end == CellRef::new(values.end.row, col);
        let there = name.start == name.end && same == this.sheet && column(values, name.start.col);
        let beside = match read_data(cat?).0 {
            Some(f) => parse_ref(&f).is_some_and(|(sheet, r)| sheet == this.sheet && column(r, top.col)),
            None => false,
        };
        // In a workbook of its own, not in another that's linked.
        if !there || !beside || this.sheet.contains([']', '|']) {
            return None;
        }
        match &mut found {
            None => found = Some(this),
            Some(f) if (f.sheet == this.sheet) && f.range.start == top && f.range.end.row == values.end.row => {
                f.range.end.col = name.start.col;
            }
            Some(_) => return None,
        }
    }
    found
}

/// Whether rows and series can be added to a chart's data and taken out.
pub fn grows(root: &Element) -> bool {
    region(root).is_some()
}

/// The one kind of chart it is, if it's one Writan makes.
pub fn kind(root: &Element) -> Option<(ChartKind, ChartGrouping)> {
    let mut groups = plot(root)?.elements().filter(|g| g.in_ns(C) && g.local.ends_with("Chart"));
    let first = groups.next()?;
    let flat = !first.local.contains("3D") && first.local != "ofPieChart";
    Some(group_kind(first)).filter(|(k, _)| flat && *k != ChartKind::Other && groups.next().is_none())
}

fn c(local: &str) -> Element {
    Element::new(C, local)
}

fn cache(local: &str, format: Option<&str>, points: impl Iterator<Item = Option<String>>) -> Element {
    let mut el = c(local);
    if let Some(code) = format {
        el.push(c("formatCode").with_text(code));
    }
    let points: Vec<Option<String>> = points.collect();
    el.push(c("ptCount").with_attr("", "val", points.len().to_string()));
    for (i, p) in points.into_iter().enumerate() {
        if let Some(p) = p {
            el.push(c("pt").with_attr("", "idx", i.to_string()).with_child(c("v").with_text(p)));
        }
    }
    el
}

fn text_ref(local: &str, f: String, points: Vec<String>) -> Element {
    let points = cache("strCache", None, points.into_iter().map(Some));
    c(local).with_child(c("strRef").with_child(c("f").with_text(f)).with_child(points))
}

fn number_ref(local: &str, f: String, format: &str, points: impl Iterator<Item = Option<f64>>) -> Element {
    let points = cache("numCache", Some(format), points.map(|v| v.map(format_number)));
    c(local).with_child(c("numRef").with_child(c("f").with_text(f)).with_child(points))
}

/// A number as someone typed it.
pub(super) fn number(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// The order of what a series holds, each thing in a slot of its own but those that take each other's place.
const SERIES: &[&[&str]] = &[
    &["idx"],
    &["order"],
    &["tx"],
    &["spPr"],
    &["invertIfNegative"],
    &["pictureOptions"],
    &["marker"],
    &["explosion"],
    &["dPt"],
    &["dLbls"],
    &["trendline"],
    &["errBars"],
    &["cat", "xVal"],
    &["val", "yVal"],
    &["smooth"],
    &["shape"],
    &["extLst"],
];

/// Points a series at its columns of the table, and gives it what they say.
fn fill(ser: &mut Element, i: usize, table: &ChartTable, at: &Region) {
    let rows = table.categories.len();
    let s = &table.series[i];
    ser.place(text_ref("tx", at.at(i + 1, 0..=0), vec![s.name.clone()]), SERIES);
    let format = |el: Option<&Element>| {
        el.and_then(|e| e.descendant(C, "formatCode")).map(Element::text).filter(|f| !f.is_empty()).unwrap_or_else(|| "General".into())
    };
    let scatter = ser.child(C, "yVal").is_some();
    let (cat, val) = if scatter { ("xVal", "yVal") } else { ("cat", "val") };
    let numbers: Vec<Option<f64>> = table.categories.iter().map(|c| number(c)).collect();
    let was = ser.child(C, cat);
    let counts = scatter || was.is_some_and(|c| c.child(C, "numRef").is_some());
    let f = at.at(0, 1..=rows);
    let categories = if counts && (scatter || numbers.iter().all(Option::is_some)) {
        number_ref(cat, f, &format(was), numbers.into_iter())
    } else {
        text_ref(cat, f, table.categories.clone())
    };
    ser.place(categories, SERIES);
    let values = number_ref(val, at.at(i + 1, 1..=rows), &format(ser.child(C, val)), s.values.iter().copied());
    ser.place(values, SERIES);
    // The looks of points that aren't there any more.
    let past = |e: &Element| e.child(C, "idx").and_then(|x| x.attr("val")?.parse::<usize>().ok()).is_some_and(|n| n >= rows);
    ser.children.retain(|n| !matches!(n, Node::Element(e) if e.is(C, "dPt") && past(e)));
}

/// Paints everything about a series in the theme's color for its place.
fn paint(el: &mut Element, accent: &str) {
    let ours = |e: &Element| e.is(A, "schemeClr") && e.attr("val").is_some_and(|v| v.starts_with("accent"));
    for n in &mut el.children {
        let Node::Element(e) = n else { continue };
        if ours(e) {
            e.set_attr("", "val", accent);
        } else if e.is(A, "srgbClr") {
            *e = Element::new(A, "schemeClr").with_attr("", "val", accent);
        } else {
            paint(e, accent);
        }
    }
}

/// Makes a chart's data `table`. `None` when it can't be this one's.
pub(super) fn apply(root: &mut Element, table: &ChartTable, changes: &mut Changes) -> Option<()> {
    let new = plot(root).is_none();
    let was = if new { Region::new() } else { region(root)? };
    let count = (table.categories.len() as u32, table.series.len() as u32);
    let end = CellRef::new(was.range.start.row + count.0, was.range.start.col + count.1);
    let at = Region { range: Range { start: was.range.start, end }, ..was.clone() };
    let now = kind(root);
    let to = table.kind.map(|k| {
        (k, if matches!(k, ChartKind::Pie | ChartKind::Doughnut | ChartKind::Scatter) { Default::default() } else { table.grouping })
    });
    if to.is_some_and(|to| now != Some(to)) {
        remake(root, table, to?, &at);
    } else {
        resize(root, table)?;
    }
    let plot = root.child_mut(C, "chart")?.child_mut(C, "plotArea")?;
    let series = plot.elements_mut().filter(|g| g.in_ns(C) && g.local.ends_with("Chart")).flat_map(|g| g.elements_mut());
    for (i, ser) in series.filter(|s| s.is(C, "ser")).enumerate() {
        fill(ser, i, table, &at);
    }
    // The cells it had that it hasn't any more are emptied.
    let start = at.range.start;
    let height = count.0.max(was.range.end.row - start.row);
    let width = count.1.max(was.range.end.col - start.col);
    for row in 0..=height {
        for col in 0..=width {
            let (r, s) = (row as usize, col as usize);
            let value = match (r.checked_sub(1), s.checked_sub(1)) {
                // The corner says what it said.
                (None, None) => continue,
                (None, Some(s)) => table.series.get(s).map(|s| Value::Text(s.name.as_str().into())),
                (Some(r), None) => table.categories.get(r).map(|c| category(root, c)),
                (Some(r), Some(s)) => table.series.get(s).and_then(|s| s.values.get(r).copied().flatten()).map(Value::Number),
            };
            changes.cells.push(CellChange {
                sheet: at.sheet.clone(),
                at: CellRef::new(start.row + row, start.col + col),
                value: value.unwrap_or(Value::Empty),
            });
        }
    }
    changes.region = Some(at);
    Some(())
}

/// A category as its cell holds it: a number when the chart reads them as numbers.
fn category(root: &Element, text: &str) -> Value {
    let cat = plot(root).and_then(|p| series_of(p).next()).and_then(|(_, s)| s.child(C, "cat").or_else(|| s.child(C, "xVal")));
    let counts = cat.is_some_and(|c| c.child(C, "numRef").is_some());
    match number(text).filter(|_| counts) {
        Some(n) => Value::Number(n),
        None if text.is_empty() => Value::Empty,
        None => Value::Text(text.into()),
    }
}

/// Gives a chart as many series as the table has. A new one looks like the last, in the next color.
fn resize(root: &mut Element, table: &ChartTable) -> Option<()> {
    let plot = root.child_mut(C, "chart")?.child_mut(C, "plotArea")?;
    let mut left = table.series.len();
    let mut next = 0;
    for ser in series_of(plot).map(|(_, s)| s) {
        for name in ["idx", "order"] {
            let n = ser.child(C, name).and_then(|e| e.attr("val")?.parse::<usize>().ok()).unwrap_or(0);
            next = next.max(n + 1);
        }
    }
    let mut groups: Vec<&mut Element> = plot.elements_mut().filter(|g| g.in_ns(C) && g.local.ends_with("Chart")).collect();
    for g in groups.iter_mut() {
        g.children.retain(|n| {
            let ser = matches!(n, Node::Element(e) if e.is(C, "ser"));
            let keep = !ser || left > 0;
            left -= usize::from(ser && keep);
            keep
        });
    }
    let last = groups.iter_mut().rev().find(|g| g.child(C, "ser").is_some())?;
    let is = |n: &Node| matches!(n, Node::Element(e) if e.is(C, "ser"));
    let mut at = last.children.iter().rposition(is)?;
    for _ in 0..left {
        let Node::Element(from) = &last.children[at] else { return None };
        let mut ser = from.clone();
        for name in ["dPt", "extLst", "trendline", "errBars"] {
            ser.remove_children(C, name);
        }
        for name in ["order", "idx"] {
            ser.remove_children(C, name);
            ser.children.insert(0, Node::Element(c(name).with_attr("", "val", next.to_string())));
        }
        let accent = format!("accent{}", next % 6 + 1);
        for name in ["spPr", "marker", "dLbls"] {
            if let Some(part) = ser.child_mut(C, name) {
                paint(part, &accent);
            }
        }
        next += 1;
        at += 1;
        last.children.insert(at, Node::Element(ser));
    }
    // A combination left without one of its kinds.
    plot.children.retain(|n| !matches!(n, Node::Element(g) if g.in_ns(C) && g.local.ends_with("Chart") && g.child(C, "ser").is_none()));
    Some(())
}

/// Draws the data as another kind of chart, with the titles, legend and colors it had. A new one looks as
/// PowerPoint's do.
fn remake(root: &mut Element, table: &ChartTable, (kind, grouping): (ChartKind, ChartGrouping), at: &Region) {
    let old = read_chart(root);
    let new = old.is_none();
    let one = table.series.len() == 1;
    let had: Vec<Option<String>> = plot(root).map(|p| series_of(p).map(|(g, s)| series_color(s, g)).collect()).unwrap_or_default();
    let rows = table.categories.len();
    let series = table.series.iter().enumerate().map(|(i, s)| ChartSeries {
        name_ref: Some(at.at(i + 1, 0..=0)),
        categories: Some(at.at(0, 1..=rows)),
        values: at.at(i + 1, 1..=rows),
        // A pie's slices each have a color.
        color: kind.has_axes().then(|| had.get(i).cloned().flatten().unwrap_or_else(|| format!("accent{}", i % 6 + 1))),
        cache: SeriesCache { name: Some(s.name.clone()), categories: table.categories.clone(), values: s.values.clone() },
        name: None,
    });
    let old = old.unwrap_or_else(|| Chart {
        title: one.then(|| table.series[0].name.clone()),
        legend: (!one || !kind.has_axes()).then_some(LegendPosition::Bottom),
        ..Default::default()
    });
    let mut made = chart_space(&Chart { kind, grouping, series: series.collect(), ..old }, &[]);
    let Some(mut chart) = made.child(C, "chart").cloned() else { return };
    let title = root.child(C, "chart").and_then(|c| c.child(C, "title")).cloned();
    if let Some(title) = title {
        // In the font it had.
        chart.remove_children(C, "title");
        chart.children.insert(0, Node::Element(title));
    }
    if !new {
        root.remove_children(C, "chart");
        return root.place(chart, SPACE);
    }
    made.remove_children(C, "spPr");
    made.remove_children(C, "chart");
    soften(&mut chart);
    made.place(chart, SPACE);
    made.place(text_look(), SPACE);
    *root = made;
}

/// The order of what a chart's part holds.
pub(super) const SPACE: &[&[&str]] = &[
    &["date1904"],
    &["lang"],
    &["roundedCorners"],
    &["AlternateContent"],
    &["style"],
    &["clrMapOvr"],
    &["pivotSource"],
    &["protection"],
    &["chart"],
    &["spPr"],
    &["txPr"],
    &["externalData"],
    &["printSettings"],
    &["userShapes"],
    &["extLst"],
];

/// The slide's text color, lighter: what PowerPoint draws a new chart's words and lines in, so that they show
/// on a dark slide too.
fn tint(modulate: &str, offset: &str) -> Element {
    let part = |local: &str, val: &str| Element::new(A, local).with_attr("", "val", val);
    Element::new(A, "schemeClr").with_attr("", "val", "tx1").with_child(part("lumMod", modulate)).with_child(part("lumOff", offset))
}

fn text_look() -> Element {
    let fill = Element::new(A, "solidFill").with_child(tint("65000", "35000"));
    let look = Element::new(A, "defRPr").with_attr("", "sz", "1197").with_child(fill);
    let p = Element::new(A, "p").with_child(Element::new(A, "pPr").with_child(look));
    let p = p.with_child(Element::new(A, "endParaRPr").with_attr("", "lang", "en-US"));
    c("txPr").with_child(Element::new(A, "bodyPr")).with_child(Element::new(A, "lstStyle")).with_child(p)
}

/// Has a new chart's gray lines follow the slide, and its title as big as PowerPoint's.
fn soften(el: &mut Element) {
    for n in &mut el.children {
        let Node::Element(e) = n else { continue };
        if e.is(A, "srgbClr") && matches!(e.attr("val"), Some("D9D9D9" | "BFBFBF")) {
            *e = tint("15000", "85000");
        } else if (e.is(A, "defRPr") || e.is(A, "rPr")) && e.attr("sz") == Some("1400") {
            e.set_attr("", "sz", "1862");
        } else {
            soften(e);
        }
    }
}
