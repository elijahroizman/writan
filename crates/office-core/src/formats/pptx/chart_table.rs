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
    ns::{A, C, CX},
    Element, Node,
};

pub mod extended;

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
    /// Or the x values of a scatter or bubble chart, when its series share them.
    pub categories: Vec<String>,
    /// What the categories are grouped in, the widest groups first, each said on its first row.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<Vec<String>>,
    pub series: Vec<TableSeries>,
    /// Which row of the chart each was, so that points keep their looks. None when they're the same ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<Vec<Option<usize>>>,
    /// Whether each series says which one of the chart it was. They're the same ones, in order, if not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tracked: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TableSeries {
    pub name: String,
    pub values: Vec<Option<f64>>,
    /// Its own x values, when the chart's series each have some.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<Vec<String>>,
    /// How big a bubble chart's are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sizes: Option<Vec<Option<f64>>>,
    /// The series it was, in a table that's `tracked`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<usize>,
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
                .map(|(name, values)| TableSeries {
                    name: name.to_string(),
                    values: values.iter().map(|v| Some(*v)).collect(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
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

    pub fn parse(json: &str) -> Option<ChartTable> {
        let table: ChartTable = serde_json::from_str(json).ok()?;
        let rows = table.categories.len();
        let fits = (1..=MOST_SERIES).contains(&table.series.len()) && rows >= 1 && rows * table.series.len() <= MOST_CELLS;
        let finite = |v: &[Option<f64>]| v.len() == rows && v.iter().flatten().all(|v| v.is_finite());
        let square = table
            .series
            .iter()
            .all(|s| finite(&s.values) && s.sizes.as_ref().is_none_or(|v| finite(v)) && s.x.as_ref().is_none_or(|x| x.len() == rows));
        let square = square && table.groups.len() <= 8 && table.groups.iter().all(|g| g.len() == rows);
        let square = square && table.rows.as_ref().is_none_or(|r| r.len() == rows);
        (fits && square && table.kind != Some(ChartKind::Other)).then_some(table)
    }

    /// Which series of the chart one of the table's was.
    fn was(&self, series: usize) -> Option<usize> {
        if self.tracked {
            self.series[series].from
        } else {
            Some(series)
        }
    }

    /// Has it say what its series and rows were before `earlier`, which it takes the place of.
    pub fn after(&mut self, earlier: &ChartTable) {
        let rows = |i: usize| earlier.rows.as_ref().map_or(Some(i), |r| r.get(i).copied().flatten());
        let now: Vec<Option<usize>> = match &self.rows {
            Some(r) => r.iter().map(|i| i.and_then(rows)).collect(),
            None => (0..self.categories.len()).map(rows).collect(),
        };
        self.rows = (self.rows.is_some() || earlier.rows.is_some()).then_some(now);
        if self.tracked || earlier.tracked {
            let from: Vec<_> = (0..self.series.len()).map(|i| self.was(i).filter(|w| *w < earlier.series.len())).collect();
            for (s, from) in self.series.iter_mut().zip(from) {
                s.from = from.and_then(|i| earlier.was(i));
            }
            self.tracked = true;
        }
    }
}

/// Where a chart's data is in its workbook: each kind of value in a column of its own, all on the same rows,
/// with each series' name over its values. Or the same lying on its side, each in a row.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Region {
    pub sheet: String,
    /// Whether each series is in a row.
    across: bool,
    /// The row with the names, and the last with values.
    lines: (u32, u32),
    /// The categories', the widest groups' first, or the x values the series share.
    categories: Vec<u32>,
    series: Vec<Columns>,
}

#[derive(Clone, Debug, PartialEq)]
struct Columns {
    x: Option<u32>,
    values: u32,
    sizes: Option<u32>,
}

/// The sheet a chart's data goes on when what it had is all over the place.
const SHEET: &str = "Chart data";

impl Region {
    /// Side by side from the first cell of `sheet`, as PowerPoint puts a chart's data.
    fn beside(sheet: &str, table: &ChartTable) -> Region {
        let own = table.series.iter().any(|s| s.x.is_some());
        let mut next = 0;
        let mut column = || {
            next += 1;
            next - 1
        };
        let categories = if own { Vec::new() } else { (0..=table.groups.len()).map(|_| column()).collect() };
        let sizes = table.series.iter().any(|s| s.sizes.is_some());
        let series = table.series.iter().map(|_| Columns { x: own.then(&mut column), values: column(), sizes: sizes.then(&mut column) });
        let series = series.collect();
        Region { sheet: sheet.into(), across: false, lines: (0, table.categories.len() as u32), categories, series }
    }

    fn used(&self) -> impl Iterator<Item = u32> + '_ {
        let own = self.series.iter().flat_map(|c| [c.x, Some(c.values), c.sizes]).flatten();
        self.categories.iter().copied().chain(own)
    }

    /// Room for `table`: new series go after the last column in use, and new rows after the last.
    fn fitted(&self, table: &ChartTable) -> Region {
        let mut out = self.clone();
        out.lines.1 = self.lines.0 + table.categories.len() as u32;
        out.series.truncate(table.series.len());
        let mut next = self.used().max().unwrap_or(0) + 1;
        let mut column = || {
            next += 1;
            next - 1
        };
        let like = self.series[0].clone();
        while out.series.len() < table.series.len() {
            out.series.push(Columns { x: like.x.map(|_| column()), values: column(), sizes: like.sizes.map(|_| column()) });
        }
        out
    }

    fn cell(&self, line: u32, column: u32) -> CellRef {
        if self.across {
            CellRef::new(column, line)
        } else {
            CellRef::new(line, column)
        }
    }

    /// The reference to some lines of some columns.
    fn at(&self, columns: (u32, u32), lines: (u32, u32)) -> String {
        let cell = |line: u32, column: u32| {
            let at = self.cell(line, column).to_string();
            let letters = at.trim_end_matches(|c: char| c.is_ascii_digit()).len();
            format!("${}${}", &at[..letters], &at[letters..])
        };
        let (from, to) = (cell(lines.0, columns.0), cell(lines.1, columns.1));
        let sheet = quote_sheet(&self.sheet);
        if from == to {
            format!("{sheet}!{from}")
        } else {
            format!("{sheet}!{from}:{to}")
        }
    }

    fn values(&self, column: u32) -> String {
        self.at((column, column), (self.lines.0 + 1, self.lines.1))
    }

    fn name(&self, series: usize) -> String {
        let column = self.series[series].values;
        self.at((column, column), (self.lines.0, self.lines.0))
    }

    /// The categories, or the x values, of a series.
    fn beside_of(&self, series: usize) -> Option<String> {
        match (self.series[series].x, self.categories.as_slice()) {
            (Some(x), _) => Some(self.values(x)),
            (None, [first, .., last]) => Some(self.at((*first, *last), (self.lines.0 + 1, self.lines.1))),
            (None, [one]) => Some(self.values(*one)),
            (None, []) => None,
        }
    }

    /// The cells it's in, from the corner over the categories to the last value, for a table over them.
    pub fn range(&self) -> Option<Range> {
        let (from, to) = (self.used().min()?, self.used().max()?);
        (!self.across).then(|| Range { start: self.cell(self.lines.0, from), end: self.cell(self.lines.1, to) })
    }
}

fn series_of(plot: &Element) -> impl Iterator<Item = (&Element, &Element)> {
    let groups = plot.elements().filter(|g| g.in_ns(C) && g.local.ends_with("Chart"));
    groups.flat_map(|g| g.children_named(C, "ser").map(move |s| (g, s)))
}

fn plot(root: &Element) -> Option<&Element> {
    root.child(C, "chart")?.child(C, "plotArea")
}

fn formula(el: &Element) -> Option<String> {
    read_data(el).0
}

/// A range's columns and lines, as they are when each series is in a column. None on another sheet.
fn turn(sheet: &str, across: bool, on: &str, r: Range) -> Option<((u32, u32), (u32, u32))> {
    let (rows, columns) = ((r.start.row, r.end.row), (r.start.col, r.end.col));
    (on == sheet).then_some(if across { (rows, columns) } else { (columns, rows) })
}

/// Where a chart's data is, when its series are on the same rows of columns, or columns of rows, of one sheet.
fn region(root: &Element) -> Option<Region> {
    if root.in_ns(CX) {
        return extended::region(root);
    }
    let all: Vec<&Element> = series_of(plot(root)?).map(|(_, s)| s).collect();
    let read = |el: &Element| parse_ref(&formula(el)?);
    let values = |s: &Element| read(s.child(C, "val").or_else(|| s.child(C, "yVal"))?);
    let named = |s: &Element| parse_ref(read_series(s).name_ref.as_deref()?);
    let (sheet, first) = values(all.first()?)?;
    let across = if first.start == first.end { named(all[0])?.1.start.row == first.start.row } else { first.start.row == first.end.row };
    let turned = |(on, r): (String, Range)| turn(&sheet, across, &on, r);
    let lines = turned((sheet.clone(), first))?.1;
    let one = |r: (String, Range)| turned(r).filter(|(c, l)| c.0 == c.1 && *l == lines).map(|(c, _)| c.0);
    let top = lines.0.checked_sub(1)?;
    let mut series = Vec::new();
    let mut beside = Vec::new();
    for s in &all {
        let column = one(values(s)?)?;
        if turned(named(s)?)? != ((column, column), (top, top)) {
            return None;
        }
        let sizes = match s.child(C, "bubbleSize") {
            Some(el) => Some(one(read(el)?)?),
            None => None,
        };
        series.push(Columns { x: None, values: column, sizes });
        // One of a combination may leave them to the first.
        beside.push(match s.child(C, "cat").or_else(|| s.child(C, "xVal")) {
            Some(el) => Some(turned(read(el)?).filter(|(_, l)| *l == lines)?.0),
            None => None,
        });
    }
    let first = beside[0]?;
    let mut categories: Vec<u32> = (first.0..=first.1).collect();
    if beside.iter().flatten().any(|b| *b != first) {
        // Only points at an x and a y each have some of their own.
        if !all.iter().all(|s| s.child(C, "xVal").is_some()) || beside.iter().flatten().any(|b| b.0 != b.1) {
            return None;
        }
        categories.clear();
        series.iter_mut().zip(&beside).for_each(|(c, b)| c.x = b.map(|b| b.0));
        if series.iter().any(|c| c.x.is_none()) {
            return None;
        }
    }
    let out = Region { sheet, across, lines: (top, lines.1), categories, series };
    // Nothing in two places at once, and in a workbook of its own, not in another that's linked.
    let mut used: Vec<u32> = out.used().collect();
    used.sort_unstable();
    let apart = used.windows(2).all(|w| w[0] != w[1]);
    let levels = all[0].child(C, "cat").is_some_and(|c| c.child(C, "multiLvlStrRef").is_some());
    (apart && categories_fit(&out, levels) && !linked(&out.sheet)).then_some(out)
}

/// More than one column of categories goes with levels of them.
fn categories_fit(region: &Region, levels: bool) -> bool {
    region.categories.len() < 2 || levels
}

fn linked(sheet: &str) -> bool {
    sheet.contains([']', '|'])
}

/// Whether a chart's data can be put in order on a sheet of its own: it has a workbook here for it.
fn movable(root: &Element) -> bool {
    if root.in_ns(CX) {
        return extended::movable(root);
    }
    let Some(plot) = plot(root) else { return false };
    let mut refs = Vec::new();
    fn formulas(el: &Element, out: &mut Vec<String>) {
        for e in el.elements() {
            if e.is(C, "f") {
                out.push(e.text());
            } else {
                formulas(e, out);
            }
        }
    }
    series_of(plot).for_each(|(_, s)| formulas(s, &mut refs));
    root.child(C, "externalData").is_some() && root.child(C, "pivotSource").is_none() && !refs.is_empty() && !refs.iter().any(|f| linked(f))
}

/// Whether rows can be added to a chart's data and taken out.
pub fn grows(root: &Element) -> bool {
    region(root).is_some() || movable(root)
}

/// Whether series can be, too: a stock chart's are always the same few, and most newer kinds show one.
pub fn grows_series(root: &Element) -> bool {
    if root.in_ns(CX) {
        return grows(root) && extended::many(root);
    }
    grows(root) && !plot(root).is_some_and(|p| p.child(C, "stockChart").is_some())
}

/// The groups the categories of a chart's `c:plotArea` are in, the widest first.
pub fn groups(plot: &Element) -> Vec<Vec<String>> {
    let first = series_of(plot).next().and_then(|(_, s)| s.child(C, "cat"));
    let Some(cache) = first.and_then(|c| c.path(C, &["multiLvlStrRef", "multiLvlStrCache"])) else { return Vec::new() };
    let count = cache.child(C, "ptCount").and_then(|c| c.attr("val")?.parse::<usize>().ok()).unwrap_or(0).min(MOST_CELLS);
    let level = |l: &Element| {
        let mut out = vec![String::new(); count];
        for p in l.children_named(C, "pt") {
            let at = p.attr("idx").and_then(|i| i.parse::<usize>().ok()).and_then(|i| out.get_mut(i));
            if let Some(at) = at {
                *at = p.child(C, "v").map(Element::text).unwrap_or_default();
            }
        }
        out
    };
    let mut all: Vec<Vec<String>> = cache.children_named(C, "lvl").skip(1).map(level).collect();
    all.reverse();
    all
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
    &["bubbleSize"],
    &["bubble3D"],
    &["smooth"],
    &["shape"],
    &["extLst"],
];

/// The categories with the groups they're in, as a chart keeps them: the narrowest first.
fn levels(f: String, table: &ChartTable) -> Element {
    let mut points = c("multiLvlStrCache").with_child(c("ptCount").with_attr("", "val", table.categories.len().to_string()));
    for level in std::iter::once(&table.categories).chain(table.groups.iter().rev()) {
        let mut lvl = c("lvl");
        for (i, text) in level.iter().enumerate().filter(|(_, t)| !t.is_empty()) {
            lvl.push(c("pt").with_attr("", "idx", i.to_string()).with_child(c("v").with_text(text)));
        }
        points.push(lvl);
    }
    c("cat").with_child(c("multiLvlStrRef").with_child(c("f").with_text(f)).with_child(points))
}

/// Points a series at its columns of the table, and gives it what they say.
fn fill(ser: &mut Element, i: usize, table: &ChartTable, at: &Region) {
    let s = &table.series[i];
    ser.place(text_ref("tx", at.name(i), vec![s.name.clone()]), SERIES);
    let format = |el: Option<&Element>| {
        el.and_then(|e| e.descendant(C, "formatCode")).map(Element::text).filter(|f| !f.is_empty()).unwrap_or_else(|| "General".into())
    };
    let scatter = ser.child(C, "yVal").is_some();
    let (cat, val) = if scatter { ("xVal", "yVal") } else { ("cat", "val") };
    let texts = s.x.as_ref().filter(|_| at.series[i].x.is_some()).unwrap_or(&table.categories);
    let numbers: Vec<Option<f64>> = texts.iter().map(|c| number(c)).collect();
    let was = ser.child(C, cat);
    let counts = scatter || was.is_some_and(|c| c.child(C, "numRef").is_some());
    if let Some(f) = at.beside_of(i) {
        let categories = if !scatter && at.categories.len() > 1 {
            levels(f, table)
        } else if counts && (scatter || numbers.iter().all(Option::is_some)) {
            number_ref(cat, f, &format(was), numbers.into_iter())
        } else {
            text_ref(cat, f, texts.clone())
        };
        ser.place(categories, SERIES);
    }
    let values = number_ref(val, at.values(at.series[i].values), &format(ser.child(C, val)), s.values.iter().copied());
    ser.place(values, SERIES);
    if let Some(column) = at.series[i].sizes {
        let sizes = s.sizes.clone().unwrap_or_else(|| vec![Some(1.0); s.values.len()]);
        ser.place(number_ref("bubbleSize", at.values(column), &format(ser.child(C, "bubbleSize")), sizes.into_iter()), SERIES);
    }
    follow_points(ser, table);
    if let Some(labels) = ser.child_mut(C, "dLbls") {
        follow_points(labels, table);
    }
}

/// The row that `was` a row of the chart.
fn place(table: &ChartTable, was: usize) -> Option<usize> {
    match &table.rows {
        Some(rows) => rows.iter().position(|r| *r == Some(was)),
        None => Some(was).filter(|w| *w < table.categories.len()),
    }
}

/// Keeps the looks of points, and of their labels, on the rows they were for, and takes out those of rows that
/// are gone.
fn follow_points(el: &mut Element, table: &ChartTable) {
    el.children.retain_mut(|n| {
        let Node::Element(e) = n else { return true };
        if !e.is(C, "dPt") && !e.is(C, "dLbl") {
            return true;
        }
        let Some(idx) = e.child_mut(C, "idx") else { return true };
        let Some(now) = idx.attr("val").and_then(|v| v.parse().ok()).and_then(|was| place(table, was)) else { return false };
        idx.set_attr("", "val", now.to_string());
        true
    });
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
    if root.in_ns(CX) {
        return extended::apply(root, table, changes);
    }
    let was = if plot(root).is_none() { None } else { region(root) };
    let mut at = match &was {
        Some(was) => was.fitted(table),
        None if plot(root).is_none() => Region::beside("Sheet1", table),
        None if movable(root) => Region::beside(SHEET, table),
        None => return None,
    };
    let now = kind(root);
    let to = table.kind.map(|k| {
        (k, if matches!(k, ChartKind::Pie | ChartKind::Doughnut | ChartKind::Scatter) { Default::default() } else { table.grouping })
    });
    let mut sorted = table.clone();
    if to.is_some_and(|to| now != Some(to)) {
        // Only bubbles have sizes, and points have one x each. What's in those cells stays there.
        at.series.iter_mut().for_each(|c| c.sizes = None);
        if to?.0 != ChartKind::Scatter {
            // Other kinds share the first one's.
            at.categories.extend(at.series[0].x.filter(|_| at.categories.is_empty()));
            at.series.iter_mut().for_each(|c| c.x = None);
        }
        if to?.0 == ChartKind::Scatter && at.categories.len() > 1 {
            at.categories.drain(..at.categories.len() - 1);
        }
        remake(root, table, to?, &at);
    } else {
        sorted.series = resize(root, table)?;
    }
    let table = &sorted;
    let plot = root.child_mut(C, "chart")?.child_mut(C, "plotArea")?;
    let series = plot.elements_mut().filter(|g| g.in_ns(C) && g.local.ends_with("Chart")).flat_map(|g| g.elements_mut());
    for (i, ser) in series.filter(|s| s.is(C, "ser")).enumerate() {
        fill(ser, i, table, &at);
    }
    write_cells(root, table, was.as_ref(), &at, changes);
    changes.region = Some(at);
    Some(())
}

/// Puts the table in the workbook, and empties the cells it had that it hasn't any more.
fn write_cells(root: &Element, table: &ChartTable, was: Option<&Region>, at: &Region, changes: &mut Changes) {
    let text = |t: &str| if t.is_empty() { Value::Empty } else { Value::Text(t.into()) };
    let numbers = |v: &[Option<f64>]| v.iter().map(|v| v.map_or(Value::Empty, Value::Number)).collect::<Vec<_>>();
    // Each column with what's over it, when that's ours to say, and its values.
    let mut columns: Vec<(u32, Option<Value>, Vec<Value>)> = Vec::new();
    for (i, column) in at.categories.iter().enumerate() {
        let level = table.groups.get(i).filter(|_| i + 1 < at.categories.len());
        let values =
            level.map_or_else(|| table.categories.iter().map(|c| category(root, c)).collect(), |g| g.iter().map(|t| text(t)).collect());
        columns.push((*column, None, values));
    }
    let new = |i: usize| was.is_none_or(|w| i >= w.series.len());
    for (i, (s, of)) in table.series.iter().zip(&at.series).enumerate() {
        if let Some(x) = of.x {
            let values = s.x.as_ref().unwrap_or(&table.categories).iter().map(|c| category(root, c)).collect();
            columns.push((x, new(i).then(|| Value::Text("X-Values".into())), values));
        }
        columns.push((of.values, Some(text(&s.name)), numbers(&s.values)));
        if let Some(column) = of.sizes {
            let sizes = s.sizes.clone().unwrap_or_else(|| vec![Some(1.0); s.values.len()]);
            columns.push((column, new(i).then(|| Value::Text("Size".into())), numbers(&sizes)));
        }
    }
    let mut put = |line: u32, column: u32, value: Value| {
        changes.cells.push(CellChange { sheet: at.sheet.clone(), at: at.cell(line, column), value });
    };
    let last = was.map_or(at.lines.1, |w| w.lines.1.max(at.lines.1));
    // A series that's gone takes its cells along.
    let gone = was.into_iter().flat_map(|w| w.series.iter().skip(at.series.len())).flat_map(|c| [c.x, Some(c.values), c.sizes]).flatten();
    for column in gone.filter(|c| !columns.iter().any(|(n, ..)| n == c)) {
        (at.lines.0..=last).for_each(|line| put(line, column, Value::Empty));
    }
    for (column, over, values) in columns {
        if let Some(over) = over {
            put(at.lines.0, column, over);
        }
        let mut values = values.into_iter();
        for line in at.lines.0 + 1..=last {
            put(line, column, values.next().unwrap_or(Value::Empty));
        }
    }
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

/// Gives a chart the series the table has, each with the look it had. A new one looks like the last, in the
/// next color. Answers them in the order the chart has them in, which goes by its kinds.
fn resize(root: &mut Element, table: &ChartTable) -> Option<Vec<TableSeries>> {
    let plot = root.child_mut(C, "chart")?.child_mut(C, "plotArea")?;
    let mut next = 0;
    for ser in series_of(plot).map(|(_, s)| s) {
        for name in ["idx", "order"] {
            let n = ser.child(C, name).and_then(|e| e.attr("val")?.parse::<usize>().ok()).unwrap_or(0);
            next = next.max(n + 1);
        }
    }
    let is = |n: &Node| matches!(n, Node::Element(e) if e.is(C, "ser"));
    let mut groups: Vec<&mut Element> = plot.elements_mut().filter(|g| g.in_ns(C) && g.local.ends_with("Chart")).collect();
    // Each group's place for its series, and the series with the group they were in.
    let mut had: Vec<(usize, Element)> = Vec::new();
    let mut places = Vec::new();
    for (g, group) in groups.iter_mut().enumerate() {
        places.push(group.children.iter().position(is));
        had.extend(group.children_named(C, "ser").map(|s| (g, s.clone())));
        group.children.retain(|n| !is(n));
    }
    let fixed = groups.iter().any(|g| g.local == "stockChart");
    if fixed && had.len() != table.series.len() {
        return None;
    }
    let mut now: Vec<(usize, Element, &TableSeries)> = Vec::new();
    for (i, s) in table.series.iter().enumerate() {
        if let Some((g, ser)) = table.was(i).and_then(|w| had.get(w)) {
            now.push((*g, ser.clone(), s));
            continue;
        }
        let (g, from) = now.last().map(|(g, e, _)| (*g, e)).or_else(|| had.last().map(|(g, e)| (*g, e)))?;
        let mut ser = from.clone();
        for name in ["dPt", "extLst", "trendline", "errBars"] {
            ser.remove_children(C, name);
        }
        if let Some(labels) = ser.child_mut(C, "dLbls") {
            labels.remove_children(C, "dLbl");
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
        now.push((g, ser, s));
    }
    now.sort_by_key(|(g, ..)| *g);
    let order = now.iter().map(|(.., s)| (*s).clone()).collect();
    for (g, group) in groups.iter_mut().enumerate() {
        let Some(at) = places[g] else { continue };
        let own = now.iter().filter(|(of, ..)| *of == g).map(|(_, ser, _)| Node::Element(ser.clone())).collect::<Vec<_>>();
        group.children.splice(at..at, own);
    }
    // A combination left without one of its kinds.
    plot.children.retain(|n| !matches!(n, Node::Element(g) if g.in_ns(C) && g.local.ends_with("Chart") && g.child(C, "ser").is_none()));
    // And the axes only that one had.
    let id = |a: &Element| a.attr("val").map(str::to_string);
    let kinds = plot.elements().filter(|g| g.in_ns(C) && g.local.ends_with("Chart"));
    let used: Vec<String> = kinds.flat_map(|g| g.children_named(C, "axId")).filter_map(id).collect();
    plot.children.retain(|n| match n {
        Node::Element(a) if a.in_ns(C) && a.local.ends_with("Ax") => a.child(C, "axId").and_then(id).is_none_or(|i| used.contains(&i)),
        _ => true,
    });
    Some(order)
}

/// Draws the data as another kind of chart, with the titles, legend and colors it had. A new one looks as
/// PowerPoint's do.
fn remake(root: &mut Element, table: &ChartTable, (kind, grouping): (ChartKind, ChartGrouping), at: &Region) {
    let old = read_chart(root);
    let new = old.is_none();
    let one = table.series.len() == 1;
    let had: Vec<Option<String>> = plot(root).map(|p| series_of(p).map(|(g, s)| series_color(s, g)).collect()).unwrap_or_default();
    let series = table.series.iter().enumerate().map(|(i, s)| ChartSeries {
        name_ref: Some(at.name(i)),
        categories: at.beside_of(i),
        values: at.values(at.series[i].values),
        // A pie's slices each have a color.
        color: kind
            .has_axes()
            .then(|| table.was(i).and_then(|w| had.get(w).cloned()).flatten().unwrap_or_else(|| format!("accent{}", i % 6 + 1))),
        cache: SeriesCache {
            name: Some(s.name.clone()),
            categories: s.x.clone().unwrap_or_else(|| table.categories.clone()),
            values: s.values.clone(),
            ..Default::default()
        },
        ..Default::default()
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
