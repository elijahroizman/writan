//! Charts in the view: what each one shows (worked out from the cells now), where it sits in
//! grid pixels, and the commands that make, change, move and delete them.

use std::collections::HashMap;

use office_core::drawing::{split_pie::SplitPie, AltText, Theme};
use office_core::model::{
    make_ref, parse_ref, ref_cells, ref_numbers, AnchorPoint, AxisLook, Chart, ChartAnchor, ChartGrouping, ChartKind, ChartSeries,
    ChartVariant, ErrorAmount, ErrorBars, GroupLook, Ink, LegendPosition, Range, SeriesLook, SeriesPlot, Sheet, Stroke, TrendKind,
    TrendLook, Trendline, UpDown, Value,
};
use office_core::model::{Body, CellRef, SheetCell, SheetPicture};
use office_core::xml::{ns, Element};
use office_engine::display::Item;
use office_engine::measure::Measurer;
use office_engine::para::Ctx;
use serde::{Deserialize, Serialize};

use super::date_axis::{self, DatePlaces};
use super::{on_demand, trends, CStep, CachedChart, ChartSheetCache, Grid, SheetsView, MAX_CHART_CACHE_SHEETS};
use office_core::formats::xlsx::{dates::DateSystem, numfmt};

/// EMUs in a pixel at 96 dpi.
const EMU_PX: f64 = 9525.0;

/// What a link finds a chart by.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct KnownChart {
    pub title: Option<String>,
    /// Its own, which it keeps. Only some files have them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Its shape's number in the drawing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<u32>,
    /// The first cell each series plots.
    pub cells: String,
}

/// A chart as the app draws it.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChartView {
    pub kind: ChartKind,
    pub grouping: ChartGrouping,
    pub variant: ChartVariant,
    pub title: Option<String>,
    /// The category axis's title (a scatter chart's x axis).
    pub cat_title: Option<String>,
    /// The value axis's title (a scatter chart's y axis).
    pub val_title: Option<String>,
    /// The second value axis's title.
    pub second_title: Option<String>,
    pub legend: Option<LegendPosition>,
    /// Whether it plots a PivotTable, which a scatter chart can't.
    pub pivot: bool,
    pub alt: AltText,
    /// Grid pixels.
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// Category labels as the cells show them (a scatter chart's x values as text).
    pub categories: Vec<String>,
    pub series: Vec<SeriesView>,
    /// The theme's accent colors, `#RRGGBB`, for series and pie slices without their own.
    pub palette: Vec<String>,
    /// The cells it plots, `A1:C7` (with the sheet if it's another), when they're one block.
    pub range: Option<String>,
    /// The kinds the chart holds, with their axes, when there's more to say than its one kind.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub groups: Option<Vec<GroupView>>,
    /// The level over the categories, when they have two: a name, and the first and last place it covers.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub above: Vec<(String, usize, usize)>,
    /// Where the categories are on a date axis.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dates: Option<DatePlaces>,
    /// The categories of the groups with their own, which aren't at the chart's.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub own_categories: Vec<OwnCategories>,
    /// What an empty cell is in a line, when the file says: `gap`, `zero` or `span`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blanks: Option<String>,
    /// The series the legend lists, in its order, when the file says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub listed: Option<Vec<usize>>,
}

/// The categories of the groups on a second category axis, when they aren't the first one's.
#[derive(Clone, Debug, Serialize)]
pub struct OwnCategories {
    /// The [`AxisLook::id`] of those groups' category axis.
    pub axis: String,
    pub categories: Vec<String>,
    /// Where they are on a date axis. Without it, they're evenly apart.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dates: Option<DatePlaces>,
}

/// A [`GroupLook`] with what only some kinds have in CSS colors.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupView {
    #[serde(flatten)]
    pub look: GroupLook,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub high_low: Option<StrokeInk>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drop: Option<StrokeInk>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub up_down: Option<UpDownInk>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub widths: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub negative: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub bands: Vec<(usize, String)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view: Option<(f64, f64)>,
    /// A pie's second one, and the lines to it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub split: Option<SplitPie>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub joins: Option<StrokeInk>,
}

impl std::ops::Deref for GroupView {
    type Target = GroupLook;
    fn deref(&self) -> &GroupLook {
        &self.look
    }
}

/// A [`Stroke`] in a CSS color, where `none` draws nothing.
#[derive(Clone, Debug, Default, Serialize)]
pub struct StrokeInk {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ink: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dash: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpDownInk {
    pub gap: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub up: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub down: Option<String>,
    pub up_line: StrokeInk,
    pub down_line: StrokeInk,
}

fn css_of(ink: &Ink, theme: Option<&Theme>) -> String {
    match ink {
        Ink::None => "none".to_string(),
        Ink::Color(c) => c.resolve(&|name| theme.and_then(|t| t.scheme_color(name))).css(),
    }
}

impl StrokeInk {
    fn new(s: &Stroke, theme: Option<&Theme>) -> StrokeInk {
        StrokeInk { ink: s.ink.as_ref().map(|i| css_of(i, theme)), width: s.width, dash: s.dash.clone() }
    }
}

impl GroupView {
    fn new(g: &GroupLook, theme: Option<&Theme>, split: Option<SplitPie>) -> GroupView {
        let mut look = g.clone();
        let extra = look.extra.take().map(|e| *e).unwrap_or_default();
        let stroke = |s: &Stroke| StrokeInk::new(s, theme);
        let fill = |i: &Option<Ink>| i.as_ref().map(|i| css_of(i, theme));
        let up_down = |u: &UpDown| UpDownInk {
            gap: u.gap,
            up: fill(&u.up),
            down: fill(&u.down),
            up_line: stroke(&u.up_line),
            down_line: stroke(&u.down_line),
        };
        GroupView {
            look,
            high_low: extra.high_low.as_ref().map(stroke),
            drop: extra.drop.as_ref().map(stroke),
            up_down: extra.up_down.as_ref().map(up_down),
            scale: extra.scale,
            widths: extra.widths,
            negative: extra.negative,
            bands: extra.bands.iter().map(|(i, ink)| (*i, css_of(ink, theme))).collect(),
            view: extra.view,
            split,
            joins: extra.joins.as_ref().map(stroke),
        }
    }
}

/// A trendline as drawn.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrendView {
    #[serde(flatten)]
    pub line: Trendline,
    /// What the legend calls it.
    pub called: String,
    /// Where it goes: across, in places along the categories or x values, and up. Empty when the series can't have it.
    pub points: Vec<(f64, f64)>,
    /// Its equation and how well it fits.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub label: Vec<String>,
    pub look: StrokeInk,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unlisted: bool,
}

/// Error bars as drawn.
#[derive(Clone, Debug, Serialize)]
pub struct ErrorView {
    #[serde(flatten)]
    pub bars: ErrorBars,
    /// How far from each value they start and end.
    pub ends: Vec<Option<(f64, f64)>>,
    pub look: StrokeInk,
}

/// What Excel calls a trendline without a name of its own.
fn trend_name(t: &Trendline, series: &str) -> String {
    if let Some(name) = &t.name {
        return name.clone();
    }
    match t.kind {
        TrendKind::Linear => format!("Linear ({series})"),
        TrendKind::Exponential => format!("Expon. ({series})"),
        TrendKind::Logarithmic => format!("Log. ({series})"),
        TrendKind::Polynomial => format!("Poly. ({series})"),
        TrendKind::Power => format!("Power ({series})"),
        TrendKind::MovingAverage => format!("{} per. Mov. Avg. ({series})", t.order.unwrap_or(2)),
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SeriesView {
    pub name: String,
    pub color: Option<String>,
    /// Its kind, how it stacks and whether it's on the second axes.
    #[serde(flatten)]
    pub plot: SeriesPlot,
    pub values: Vec<Option<f64>>,
    /// A bubble chart's sizes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sizes: Vec<Option<f64>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub trends: Vec<TrendView>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<ErrorView>,
    /// A scatter chart's x values.
    pub x: Option<Vec<Option<f64>>>,
    /// All its cells are in hidden rows or columns, so it isn't drawn.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// How the file draws it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub look: Option<SeriesInk>,
}

/// A series' [`SeriesLook`] in CSS colors, where `none` draws nothing.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SeriesInk {
    pub group: usize,
    pub index: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dash: Option<String>,
    pub marker: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub smooth: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub marker_fill: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<(usize, String)>,
    /// The points with a label: what it says, and where the file puts it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<(usize, String, Option<String>)>,
    /// What the label of the slice that stands for a pie's second one says, and where it goes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other: Option<(String, Option<String>)>,
    /// How its pie is split in two, for its group.
    #[serde(skip)]
    split: Option<SplitPie>,
}

impl SeriesInk {
    fn new(s: &SeriesLook, theme: Option<&Theme>) -> SeriesInk {
        let css = |ink: &Ink| css_of(ink, theme);
        SeriesInk {
            group: s.group,
            index: s.index,
            fill: s.fill.as_ref().map(css),
            line: s.line.as_ref().map(css),
            width: s.width,
            dash: s.dash.clone(),
            marker: s.marker,
            symbol: s.symbol.clone(),
            size: s.size,
            smooth: s.smooth,
            marker_fill: s.marker_fill.as_ref().map(css),
            points: s.points.iter().map(|(i, ink)| (*i, css(ink))).collect(),
            labels: Vec::new(),
            other: None,
            split: None,
        }
    }

    /// Leaves out the points that aren't `shown`, and counts the rest again without them.
    fn keep(&mut self, shown: &[bool]) {
        let place = |i: usize| shown.get(i).copied()?.then(|| shown[..i].iter().filter(|s| **s).count());
        self.points = std::mem::take(&mut self.points).into_iter().filter_map(|(i, c)| Some((place(i)?, c))).collect();
        self.labels = std::mem::take(&mut self.labels).into_iter().filter_map(|(i, t, p)| Some((place(i)?, t, p))).collect();
    }
}

/// What each point's label says. `number` shows a value as the label's format has it, or its cell.
fn labels(
    look: &SeriesLook,
    name: &str,
    categories: &[String],
    values: &[Option<f64>],
    // What a slice that stands for others comes to.
    other: Option<f64>,
    number: impl Fn(usize, f64, Option<&str>) -> String,
) -> Vec<(usize, String, Option<String>)> {
    if look.label.is_none() && look.own_labels.is_empty() {
        return Vec::new();
    }
    let sum: f64 = values.iter().flatten().map(|v| v.abs()).sum();
    let mut out = Vec::new();
    let other = other.map(Some);
    for (i, v) in values.iter().chain(&other).enumerate() {
        let own = look.own_labels.iter().find(|(p, _)| *p == i).map(|(_, l)| l.as_ref());
        let (Some(label), Some(v)) = (own.unwrap_or(look.label.as_ref()), *v) else { continue };
        let text = label.text.clone().unwrap_or_else(|| {
            let format = label.format.as_deref();
            let parts = [
                label.series.then(|| name.to_string()),
                label.category.then(|| if i == values.len() { "Other".into() } else { categories.get(i).cloned().unwrap_or_default() }),
                label.value.then(|| number(i, v, format.filter(|_| !label.percent))),
                (label.percent && sum > 0.0).then(|| number(i, v.abs() / sum, format.or(Some("0%")))),
            ];
            parts.into_iter().flatten().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(", ")
        });
        if !text.trim().is_empty() {
            out.push((i, text, label.place.clone().or_else(|| look.label.as_ref()?.place.clone())));
        }
    }
    out
}

/// Categories named on two levels, a year over its quarters: each point's own name, and what the
/// level above calls the points from one place to the next.
type Levels = (Vec<String>, Vec<(String, usize, usize)>);

fn category_levels(sheets: &[Sheet], ser: &ChartSeries, show: impl Fn(usize, CellRef) -> String) -> Option<Levels> {
    let (_, range) = parse_ref(ser.categories.as_deref()?)?;
    let (_, values) = parse_ref(&ser.values)?;
    let (rows, cols) = (range.rows(), range.cols());
    if rows < 2 || cols < 2 {
        return None;
    }
    // The levels lie across the values.
    let down = values.cols() == 1;
    let (sheet, cells) = ref_cells(sheets, ser.categories.as_deref()?)?;
    let last = if down { range.end.col } else { range.end.row };
    let level = |at: u32| cells.iter().filter(move |c| if down { c.col == at } else { c.row == at });
    let names: Vec<String> = level(last).map(|&c| show(sheet, c)).collect();
    let mut above: Vec<(String, usize, usize)> = Vec::new();
    for (i, &c) in level(last - 1).enumerate() {
        let text = show(sheet, c);
        match above.last_mut() {
            Some(a) if text.is_empty() => a.2 = i + 1,
            _ => above.push((text, i, i + 1)),
        }
    }
    Some((names, above))
}

/// The categories of the groups on one axis.
#[derive(Default)]
struct Categories<'a> {
    axis: Option<&'a AxisLook>,
    /// The series they're read from.
    from: usize,
    names: Vec<String>,
    above: Vec<(String, usize, usize)>,
    /// Their dates, or numbers.
    dated: Vec<Option<f64>>,
    /// The dates' number format.
    code: Option<String>,
    /// The ones inside the axis's limits, when some aren't.
    inside: Option<Vec<bool>>,
}

impl Categories<'_> {
    /// Whether every value has a date to be at.
    fn has_dates_for<'s>(&self, mut series: impl Iterator<Item = &'s SeriesView>) -> bool {
        series.all(|s| s.values.iter().enumerate().all(|(i, v)| v.is_none() || self.dated.get(i).is_some_and(Option::is_some)))
    }
}

/// Which of a date axis's categories are inside its limits, when some aren't.
fn dates_shown(x: &AxisLook, dates: &[Option<f64>], system: DateSystem) -> Option<Vec<bool>> {
    if x.min.is_none() && x.max.is_none() {
        return None;
    }
    // A limit takes in all of its day, month or year.
    let base = date_axis::base_unit(x, dates);
    let at = |d: f64| base.and_then(|b| date_axis::place(d, b, system)).unwrap_or(d);
    let inside = |d: &Option<f64>| d.is_none_or(|d| x.min.is_none_or(|m| at(d) >= at(m)) && x.max.is_none_or(|m| at(d) <= at(m)));
    let shown: Vec<bool> = dates.iter().map(inside).collect();
    (shown.contains(&false) && shown.contains(&true)).then_some(shown)
}

/// A sheet's hidden rows, in order, and its hidden columns, from one to another.
type HiddenLines = (Vec<u32>, Vec<(u32, u32)>);

fn hidden_lines(s: &Sheet) -> HiddenLines {
    let rows = s.rows.iter().filter(|r| super::filter::is_hidden(r)).map(|r| r.index).collect();
    let cols = s.origin.get().and_then(|o| o.child(ns::X, "cols")).into_iter().flat_map(|c| c.children_named(ns::X, "col"));
    let place = |c: &Element, k: &str| c.attr(k).and_then(|v| v.parse::<u32>().ok()?.checked_sub(1));
    let cols = cols.filter(|c| c.attr("hidden").and_then(office_core::units::parse_bool) == Some(true));
    (rows, cols.filter_map(|c| Some((place(c, "min")?, place(c, "max")?))).collect())
}

/// Which of a reference's cells are in rows and columns that show, when some aren't. Of names on two
/// levels, the points' own: the last column when they go `down`, or the last row.
fn cells_shown(sheets: &[Sheet], hidden: &mut HashMap<usize, HiddenLines>, f: &str, down: Option<bool>) -> Option<Vec<bool>> {
    let (name, range) = parse_ref(f)?;
    let sheet = sheets.iter().position(|s| s.name.eq_ignore_ascii_case(&name))?;
    let (rows, cols) = hidden.entry(sheet).or_insert_with(|| hidden_lines(&sheets[sheet]));
    if rows.is_empty() && cols.is_empty() {
        return None;
    }
    let (_, mut cells) = ref_cells(sheets, f)?;
    if let Some(down) = down {
        cells.retain(|c| if down { c.col == range.end.col } else { c.row == range.end.row });
    }
    let shows = |c: &CellRef| rows.binary_search(&c.row).is_err() && !cols.iter().any(|(from, to)| (*from..=*to).contains(&c.col));
    let shown: Vec<bool> = cells.iter().map(shows).collect();
    shown.contains(&false).then_some(shown)
}

/// The amounts of error bars from cells: up, and down.
fn error_cells(sheets: &[Sheet], e: &ErrorBars) -> [Vec<Option<f64>>; 2] {
    if e.amount != ErrorAmount::Custom {
        return Default::default();
    }
    [(&e.plus, &e.plus_cache), (&e.minus, &e.minus_cache)]
        .map(|(f, cache)| f.as_deref().and_then(|f| ref_numbers(sheets, f)).unwrap_or_else(|| cache.clone()))
}

/// The points in both, when either leaves some out.
fn both(a: Option<Vec<bool>>, b: Option<&[bool]>) -> Option<Vec<bool>> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.iter().zip(b).map(|(a, b)| *a && *b).collect()),
        (a, b) => a.or_else(|| b.map(<[bool]>::to_vec)),
    }
}

fn keep<T>(items: &mut Vec<T>, shown: &[bool]) {
    let mut i = 0;
    items.retain(|_| {
        i += 1;
        shown.get(i - 1).copied().unwrap_or(false)
    });
}

/// A change to a chart, from the inspector. Absent fields stay as they are.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ChartPatch {
    /// For all of its series.
    pub kind: Option<ChartKind>,
    /// Of the series of its main kind.
    pub grouping: Option<ChartGrouping>,
    pub variant: Option<ChartVariant>,
    /// Makes a combination chart of it: columns, with its last series as a line.
    pub combine: bool,
    /// Whether a stock chart's first series is how much was traded, not a price.
    pub volume: Option<bool>,
    #[serde(deserialize_with = "one_series")]
    pub series: Option<SeriesPatch>,
    /// Empty for no title.
    pub title: Option<String>,
    /// The category (x) axis's title; empty for none.
    pub cat_title: Option<String>,
    /// The value (y) axis's title; empty for none.
    pub val_title: Option<String>,
    /// The second value axis's.
    pub second_title: Option<String>,
    /// `none`, `right`, `bottom`, `top`, `left`.
    pub legend: Option<String>,
    pub alt: Option<AltText>,
    /// New cells to plot, `A1:C7` or `Sheet2!A1:C7`.
    pub range: Option<String>,
    /// `RRGGBB` for one series, by index; empty for automatic.
    pub color: Option<(usize, String)>,
    /// `RRGGBB` per series, in order; empty for automatic, null to leave it.
    pub colors: Option<Vec<Option<String>>>,
}

/// By way of a JSON value, which is what the code that reads it from someone else's change takes too.
fn one_series<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Option<SeriesPatch>, D::Error> {
    let value = serde_json::Value::deserialize(from)?;
    serde_json::from_value(value).map_err(serde::de::Error::custom)
}

/// A change to one series.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeriesPatch {
    pub index: usize,
    pub kind: Option<ChartKind>,
    /// Also of the others of its kind on its axes, which stack with it.
    pub grouping: Option<ChartGrouping>,
    /// Whether it's on the second axes.
    pub second: Option<bool>,
    /// All of its trendlines, or error bars, as they should be.
    pub trends: Option<Vec<Trendline>>,
    pub errors: Option<Vec<ErrorBars>>,
}

/// The kinds a stock chart's series are plotted as: what was traded as columns, and prices on axes of their own.
/// None when there aren't as many series as it takes.
fn stock_plots(count: usize, volume: bool) -> Option<Vec<SeriesPlot>> {
    let plot = |kind, second| SeriesPlot { kind, grouping: ChartGrouping::Standard, second };
    match (count, volume) {
        (3 | 4, false) => Some(vec![plot(ChartKind::Stock, false); count]),
        (4, true) | (5, _) => {
            let mut plots = vec![plot(ChartKind::Stock, true); count];
            plots[0] = plot(ChartKind::Column, false);
            Some(plots)
        }
        _ => None,
    }
}

/// Which way a kind of chart reads its cells: points of x and y, of x, y and size, or values by category.
fn reads_as(kind: ChartKind) -> u8 {
    match kind {
        ChartKind::Scatter => 1,
        ChartKind::Bubble => 2,
        _ => 0,
    }
}

fn is_stock(c: &Chart) -> bool {
    (0..c.series.len()).any(|i| c.plot_of(i).kind == ChartKind::Stock)
}

/// Gives a chart other series. What someone chose for one stays with its place, and one past the last goes by that.
pub(super) fn replace_series(chart: &mut Chart, series: Vec<ChartSeries>) {
    let was = std::mem::replace(&mut chart.series, series);
    let last = was.last().and_then(|s| s.plot);
    for (i, s) in chart.series.iter_mut().enumerate() {
        match was.get(i) {
            Some(w) => (s.color, s.plot, s.trends, s.errors) = (w.color.clone(), w.plot, w.trends.clone(), w.errors.clone()),
            None => s.plot = last,
        }
    }
}

/// A chart with a change made to it, or `None` when its series can't be plotted that way.
pub(super) fn plotted(mut chart: Chart, patch: &ChartPatch) -> Option<Chart> {
    let count = chart.series.len();
    let stock = is_stock(&chart);
    let volume = stock && chart.plot_of(0).kind != ChartKind::Stock;
    if patch.combine && count > 1 && !(chart.combined() && !stock) {
        let line = |i: usize| i + 1 == count;
        let kind = |i| if line(i) { ChartKind::Line } else { ChartKind::Column };
        chart.set_plots((0..count).map(|i| SeriesPlot { kind: kind(i), ..Default::default() }).collect());
    } else if patch.combine {
        return (count > 1).then_some(chart);
    }
    match patch.kind {
        Some(ChartKind::Stock) => chart.set_plots(stock_plots(count, patch.volume.unwrap_or(volume))?),
        Some(kind) => {
            // A surface needs two edges.
            if kind == ChartKind::Surface && count < 2 {
                return None;
            }
            let grouping = if kind.stacks() { chart.grouping } else { ChartGrouping::Standard };
            for s in &mut chart.series {
                s.plot = None;
            }
            (chart.kind, chart.grouping) = (kind, grouping);
            if !kind.has_axes() && chart.legend.is_none() {
                chart.legend = Some(LegendPosition::Bottom);
            }
        }
        // Other cells can leave a stock chart with too many prices, or too few.
        None if stock && (patch.range.is_some() || patch.volume.is_some()) => {
            chart.set_plots(stock_plots(count, patch.volume.unwrap_or(volume))?)
        }
        None => {}
    }
    let mut plots: Vec<SeriesPlot> = (0..count).map(|i| chart.plot_of(i)).collect();
    if let Some(grouping) = patch.grouping {
        let main = SeriesPlot { kind: chart.kind, grouping: chart.grouping, second: false };
        plots.iter_mut().filter(|p| **p == main).for_each(|p| p.grouping = grouping);
        if chart.kind.stacks() {
            chart.grouping = grouping;
        }
    }
    if let Some((own, s)) = patch.series.as_ref().and_then(|p| Some((p, *plots.get(p.index)?))) {
        let mut to = s;
        if let Some(kind) = own.kind.filter(|k| *k != s.kind) {
            // Its neighbors have to be of kinds that go with others too.
            if !kind.combines() || !plots.iter().all(|p| p.kind.combines()) {
                return None;
            }
            to.kind = kind;
            // It stacks as the ones it joins do.
            let joins = plots.iter().enumerate().find(|(i, p)| *i != own.index && p.kind == kind && p.second == s.second);
            to.grouping = joins.map_or(ChartGrouping::Standard, |(_, p)| p.grouping);
        }
        if let Some(second) = own.second.filter(|_| !stock && (s.kind.stacks() || s.kind == ChartKind::Scatter)) {
            to.second = second;
            let joins = plots.iter().enumerate().find(|(i, p)| *i != own.index && p.kind == to.kind && p.second == second);
            to.grouping = joins.map_or(to.grouping, |(_, p)| p.grouping);
        }
        if let Some(grouping) = own.grouping {
            to.grouping = grouping;
            plots.iter_mut().filter(|p| p.kind == to.kind && p.second == to.second).for_each(|p| p.grouping = grouping);
        }
        plots[own.index] = to;
    }
    if !plots.is_empty() && (0..count).any(|i| plots[i] != chart.plot_of(i)) {
        chart.set_plots(plots);
    }
    chart.variant = patch.variant.unwrap_or(chart.variant).of(chart.kind);
    if !(0..count).any(|i| chart.plot_of(i).second) {
        chart.second_title = None;
    }
    for i in 0..count {
        let (takes_trends, kind) = (chart.takes_trends(i), chart.plot_of(i).kind);
        let s = &mut chart.series[i];
        if !takes_trends {
            s.trends.clear();
        }
        s.errors.retain(|e| (kind.has_trends() || kind == ChartKind::Stock) && (!e.x || kind.has_x()));
    }
    Some(chart)
}

impl Grid {
    /// The cell at a pixel position and how far into it, as an anchor point.
    pub(super) fn point_at(&self, x: f64, y: f64) -> AnchorPoint {
        let x = if x.is_finite() { x.max(0.0) } else { 0.0 };
        let y = if y.is_finite() { y.max(0.0) } else { 0.0 };
        let (col, cx) = self.col_axis.locate(x);
        let (row, ry) = self.row_axis.locate(y);
        AnchorPoint { col, col_off: ((x - cx).max(0.0) * EMU_PX).round() as i64, row, row_off: ((y - ry).max(0.0) * EMU_PX).round() as i64 }
    }

    fn anchor_px(&self, p: &AnchorPoint) -> (f64, f64) {
        (self.x(p.col) + p.col_off as f64 / EMU_PX, self.y(p.row) + p.row_off as f64 / EMU_PX)
    }

    /// The anchor of a box in pixels.
    pub(super) fn anchor_of(&self, x: f64, y: f64, w: f64, h: f64) -> ChartAnchor {
        let (x, y) = (x.max(0.0), y.max(0.0));
        ChartAnchor { from: self.point_at(x, y), to: Some(self.point_at(x + w.max(0.0), y + h.max(0.0))), size: None }
    }

    /// A chart's box in pixels.
    pub fn chart_rect(&self, a: &ChartAnchor) -> (f64, f64, f64, f64) {
        let (x, y, w, h) = self.picture_rect(a);
        (x, y, w.max(8.0), h.max(8.0))
    }

    /// A picture's or shape's box in pixels, which has no height for a level line.
    pub(super) fn picture_rect(&self, a: &ChartAnchor) -> (f64, f64, f64, f64) {
        let (x0, y0) = self.anchor_px(&a.from);
        let (x1, y1) = match (a.to, a.size) {
            (Some(to), _) => self.anchor_px(&to),
            (None, Some((cx, cy))) => (x0 + cx as f64 / EMU_PX, y0 + cy as f64 / EMU_PX),
            (None, None) => (x0 + 480.0, y0 + 288.0),
        };
        (x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
    }

    /// Where a chart is, in pixels: its anchor's box, or its part of its group's.
    pub(super) fn chart_box(&self, c: &Chart) -> (f64, f64, f64, f64) {
        let (x, y, w, h) = self.chart_rect(&c.anchor);
        match c.source.as_ref().and_then(|s| s.within) {
            Some([left, top, width, height]) => (x + left * w, y + top * h, (width * w).max(8.0), (height * h).max(8.0)),
            None => (x, y, w, h),
        }
    }
}

/// A chart on top of filled cells.
#[derive(Clone, Debug, Serialize)]
pub struct CoveringChart {
    pub index: usize,
    /// The cells, like `D3:D9`, and the first of them.
    pub cells: String,
    pub row: u32,
    pub col: u32,
    /// How far right it would have to go to cover none, in grid pixels.
    pub x: f64,
}

/// A picture as the app draws it: its box in grid pixels and the part its image is in.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PictureView {
    /// What tells it from the others, or 0 for one that can't be changed.
    pub id: u32,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// The image, or empty for a shape or control, which [`SheetsView::paint_shapes`] draws.
    pub media: String,
    /// Whether it's over the charts, not under them.
    pub front: bool,
    /// Whether it changes with the cells.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub live: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crop: Option<[f64; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The name of a slicer or timeline, which can be used.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slicer: Option<String>,
}

/// Where a picture or shape is: with the chart it's grouped with, which can be moved, or by itself.
pub(super) fn picture_anchor(s: &Sheet, p: &SheetPicture) -> ChartAnchor {
    with_chart(s, p).map_or(p.anchor, |c| c.anchor)
}

/// The chart a shape is grouped with, if it is.
pub(super) fn with_chart<'a>(s: &'a Sheet, p: &SheetPicture) -> Option<&'a Chart> {
    let source = p.source.as_ref().filter(|_| p.media.is_empty())?;
    s.charts
        .iter()
        .find(|c| c.source.as_ref().is_some_and(|c| c.within.is_some() && c.drawing == source.part && Some(c.read_as.anchor) == p.read_as))
}

/// Concrete `(sheet_index, Range)` dependencies for every reference formula in `c`.
/// Returns `None` if any non-empty formula isn't a plain cell/range reference so the caller
/// conservatively rebuilds the chart on edits.
fn chart_source_refs(sheets: &[Sheet], default_sheet: usize, c: &Chart) -> Option<Vec<(usize, Range)>> {
    let mut out = Vec::new();
    let mut push = |formula: &str| -> bool {
        let f = formula.trim();
        if f.is_empty() {
            return true;
        }
        let Some((name, range)) = parse_ref(f) else { return false };
        let si = if name.is_empty() {
            default_sheet
        } else {
            let Some(i) = sheets.iter().position(|s| s.name.eq_ignore_ascii_case(&name)) else { return false };
            i
        };
        out.push((si, range));
        true
    };
    for ser in &c.series {
        if !push(&ser.values) {
            return None;
        }
        if let Some(cat) = &ser.categories {
            if !push(cat) {
                return None;
            }
        }
        if let Some(nr) = &ser.name_ref {
            if !push(nr) {
                return None;
            }
        }
        if let Some(sz) = &ser.sizes {
            if !push(sz) {
                return None;
            }
        }
        for e in &ser.errors {
            if let Some(p) = &e.plus {
                if !push(p) {
                    return None;
                }
            }
            if let Some(m) = &e.minus {
                if !push(m) {
                    return None;
                }
            }
        }
    }
    Some(out)
}

impl SheetsView {
    /// A sheet's pictures, shapes and controls, back to front.
    pub fn pictures(&mut self, sheet: usize) -> Vec<PictureView> {
        self.grid(sheet);
        let grid = &self.grids[&sheet];
        let Some(s) = self.sheets().get(sheet) else { return Vec::new() };
        let slicers = super::slicers::frames_of(s).into_iter().map(|f| {
            let (x, y, w, h) = grid.chart_rect(&f.at);
            // For clicking, so over the charts.
            let (media, name) = (String::new(), Some(f.name.clone()));
            PictureView { id: 0, x, y, w, h, media, front: true, live: true, crop: None, name, slicer: Some(f.name) }
        });
        s.pictures
            .iter()
            .map(|p| {
                let (x, y, w, h) = grid.picture_rect(&picture_anchor(s, p));
                PictureView {
                    id: if p.id != 0 && with_chart(s, p).is_none() { p.id } else { 0 },
                    x,
                    y,
                    w,
                    h,
                    media: p.media.clone(),
                    front: p.front,
                    live: p.live,
                    crop: p.crop,
                    name: p.description.clone().or_else(|| p.name.clone()),
                    slicer: None,
                }
            })
            .chain(slicers)
            .collect()
    }

    /// What each of a sheet's shapes and controls shows, by its place in [`Self::pictures`], in pixels
    /// from its box's top left. None until the code that draws them is here (`on_demand`).
    pub fn paint_shapes(&mut self, host: &mut dyn Measurer, sheet: usize) -> Vec<(usize, Vec<Item>)> {
        self.grid(sheet);
        let SheetsView { doc, measure, styles, grids, drawn, slicer_labels, slicer_places, .. } = self;
        let grid = &grids[&sheet];
        let Body::Workbook { sheets } = &doc.body else { return Vec::new() };
        let Some(s) = sheets.get(sheet) else { return Vec::new() };
        let mut ctx = Ctx { host, measure, styles };
        // Hold each distinct drawing part for the duration of this paint pass so an oversized
        // drawing above Package's persistent cache cap is parsed once rather than once per shape.
        let mut _pinned = Vec::new();
        if let Some(pkg) = doc.package.as_ref() {
            let mut seen: Vec<&str> = Vec::new();
            for p in s.pictures.iter().filter(|p| p.media.is_empty() && p.xml.get().is_none()) {
                if let Some(part) = p.source.as_ref().map(|src| src.part.as_str()) {
                    if !seen.contains(&part) {
                        seen.push(part);
                        if let Ok(xml) = pkg.xml_shared(part) {
                            _pinned.push(xml);
                        }
                    }
                }
            }
        }
        let shapes = s.pictures.iter().enumerate().filter(|(_, p)| p.media.is_empty());
        let mut out: Vec<(usize, Vec<Item>)> = shapes
            .map(|(i, p)| {
                let (_, _, w, h) = grid.picture_rect(&picture_anchor(s, p));
                (i, on_demand::shape(doc, &mut ctx, drawn, slicer_labels, sheet, p, (w, h)))
            })
            .collect();
        for (i, f) in super::slicers::frames_of(s).iter().enumerate() {
            let (_, _, w, h) = grid.chart_rect(&f.at);
            let from = slicer_places.get(&f.name).copied();
            out.push((s.pictures.len() + i, on_demand::slicer(doc, &mut ctx, drawn, slicer_labels, sheet, f, (from, (w, h)))));
        }
        out
    }

    /// [`Self::paint_shapes`] as escaped HTML. `media` gives a picture's URL.
    pub fn shapes_html(
        &mut self,
        host: &mut dyn Measurer,
        sheet: usize,
        prefix: &str,
        media: &mut impl FnMut(&str) -> Option<String>,
    ) -> Vec<(usize, String)> {
        let shapes = self.paint_shapes(host, sheet);
        let mut html = |items: &[Item]| office_engine::html::render_items_html(items, prefix, &self.styles, &mut self.measure, host, media);
        shapes.iter().map(|(i, items)| (*i, html(items))).collect()
    }

    /// A picture's bytes and media type, by part name.
    pub fn media(&self, part: &str) -> Option<(std::sync::Arc<[u8]>, Option<&str>)> {
        // One for a header is in the document, not a part.
        if let Some(office_core::model::Media { content_type, data: office_core::model::MediaData::Bytes(bytes), .. }) =
            self.doc.media(part)
        {
            return Some((bytes.clone(), Some(content_type)));
        }
        let pkg = self.doc.package.as_ref()?;
        Some((pkg.part_arc(part).ok()?, pkg.content_type(part)))
    }

    /// A picture's media type, without inflating its bytes.
    pub fn media_type(&self, part: &str) -> Option<&str> {
        let own = self.doc.media(part).map(|m| m.content_type.as_str());
        own.or_else(|| self.doc.package.as_ref()?.content_type(part))
    }

    /// What links find each of a sheet's charts by.
    pub fn known_charts(&self, sheet: usize) -> Vec<KnownChart> {
        let charts = self.sheets().get(sheet).map_or(&[][..], |s| &s.charts);
        let known = office_core::formats::xlsx::chart::known_by(charts, self.doc.package.as_ref());
        let of = |(c, (id, number)): (&Chart, _)| {
            let cells: Vec<_> = c.series.iter().map(|s| s.values.split(':').next().unwrap_or_default()).collect();
            KnownChart { title: c.title.clone(), id, number, cells: cells.join(",") }
        };
        charts.iter().zip(known).map(of).collect()
    }

    /// A sheet's charts as the app draws them.
    pub fn charts(&mut self, sheet: usize) -> Vec<ChartView> {
        if self.sheets().get(sheet).is_none_or(|s| s.charts.is_empty()) {
            return Vec::new();
        }
        on_demand::charts(self, sheet)
    }

    pub(super) fn charts_inner(&mut self, sheet: usize) -> Vec<ChartView> {
        self.grid(sheet);
        let grid_rev = self.grid_revision;
        let chart_count = self.sheets().get(sheet).map_or(0, |s| s.charts.len());
        if chart_count == 0 {
            self.chart_cache.remove(&sheet);
            return Vec::new();
        }
        let mut cache =
            self.chart_cache.remove(&sheet).filter(|c| c.grid_rev == grid_rev && c.entries.len() == chart_count).unwrap_or_else(|| {
                ChartSheetCache {
                    grid_rev,
                    version: self.next_chart_version(),
                    entries: (0..chart_count).map(|_| CachedChart { view: None, look: None, refs: None }).collect(),
                }
            });
        if cache.entries.iter().all(|e| e.view.is_some()) {
            let out = cache.entries.iter().map(|e| e.view.clone().unwrap()).collect();
            if self.chart_cache.len() >= MAX_CHART_CACHE_SHEETS {
                if let Some(&evict) = self.chart_cache.keys().find(|&&k| k != sheet) {
                    self.chart_cache.remove(&evict);
                }
            }
            self.chart_cache.insert(sheet, cache);
            return out;
        }
        let grid = &self.grids[&sheet];
        let doc = &self.doc;
        let sheets = self.sheets();
        let Some(s) = sheets.get(sheet) else { return Vec::new() };
        let theme = doc.theme.clone();
        let dates = crate::excel(doc).map(|x| x.date_system).unwrap_or_default();
        let accent = |i: usize| {
            let rgb = theme.as_ref().and_then(|t| t.scheme_color(&format!("accent{}", i % 6 + 1)));
            format!(
                "#{}",
                rgb.map(|c| c.hex()).unwrap_or_else(|| ["4472C4", "ED7D31", "A5A5A5", "FFC000", "5B9BD5", "70AD47"][i % 6].into())
            )
        };
        let palette: Vec<String> = (0..6).map(accent).collect();
        let css = |c: &str| {
            if c.len() == 6 && c.chars().all(|c| c.is_ascii_hexdigit()) {
                Some(format!("#{c}"))
            } else {
                theme.as_ref().and_then(|t| t.scheme_color(c)).map(|rgb| format!("#{}", rgb.hex()))
            }
        };
        let mut hidden = HashMap::new();
        let mut out = Vec::with_capacity(chart_count);
        for (c, entry) in s.charts.iter().zip(cache.entries.iter_mut()) {
            if let Some(view) = &entry.view {
                out.push(view.clone());
                continue;
            }
            let (x, y, w, h) = grid.chart_box(c);
            let (look_opt, listed) = entry.look.get_or_insert_with(|| office_core::formats::xlsx::chart::drawn_as(c, doc.package.as_ref()));
            if entry.refs.is_none() {
                entry.refs = chart_source_refs(sheets, sheet, c);
            }
            let look = look_opt.as_ref();
            let listed = listed.clone();
            let mut shown_of = |f: &str, down: Option<bool>| {
                let all = look.is_some_and(|l| l.plots_hidden);
                (!all).then(|| cells_shown(sheets, &mut hidden, f, down)).flatten()
            };
            let group_of = |i: usize| look.map(|l| &l.groups[l.series[i].group]);
            // Whether it has x values, and none of the categories.
            let is_scatter = |i: usize| c.plot_of(i).kind.has_x();
            let data: Vec<_> = c
                .series
                .iter()
                .enumerate()
                .map(|(i, ser)| office_core::formats::xlsx::chart::series_values(ser, sheets, is_scatter(i)))
                .collect();
            // The categories of a series' axis. Labels as the cells show them: dates as dates, numbers in their format.
            let read = |i: usize, rules: Option<&AxisLook>| {
                let (ser, data, axis) = (&c.series[i], &data[i], group_of(i).map(|g| &g.x));
                let mut out = Categories { axis, from: i, ..Default::default() };
                let format = axis.and_then(|x| x.format.as_deref());
                if let Some((names, over)) = category_levels(sheets, ser, |s, at| crate::display(doc, s, at)) {
                    (out.names, out.above) = (names, over);
                } else if let Some((format, xs)) = format.zip(data.cat_numbers.as_ref()) {
                    let show = |v: &Option<f64>| v.map_or(String::new(), |v| numfmt::format(&Value::Number(v), format, dates).text);
                    out.names = xs.iter().map(show).collect();
                } else {
                    let cells = ser.categories.as_deref().and_then(|f| ref_cells(sheets, f));
                    out.names = match cells {
                        Some((si, cells)) => cells.iter().map(|&at| crate::display(doc, si, at)).collect(),
                        None => data.cat_text.clone(),
                    };
                }
                if look.is_some() && !is_scatter(i) {
                    // Rows without a date are left out of a date axis.
                    let on_dates = rules.is_some_and(|x| x.dates.is_some());
                    let found =
                        if on_dates { ser.categories.as_deref().and_then(|f| ref_numbers(sheets, f)) } else { data.cat_numbers.clone() };
                    out.dated = found.unwrap_or_default();
                    out.code = format.map(str::to_string).or_else(|| {
                        let (sheet, cells) = ref_cells(sheets, ser.categories.as_deref()?)?;
                        Some(crate::format_of(doc, sheet, *cells.first()?).number_format.to_string())
                    });
                }
                out
            };
            // The first group's are the chart's. One on a second axis may have its own.
            let main = look.and_then(|l| l.groups.iter().find(|g| !g.kind.has_x())).map(|g| &g.x);
            let named = |i: &usize| (!is_scatter(*i) || c.kind.has_x()) && !data[*i].cat_text.is_empty();
            let on = |i: usize, x: Option<&AxisLook>| group_of(i).zip(x).is_none_or(|(g, x)| g.x.id == x.id);
            let count = c.series.len();
            let first = (0..count).filter(named).find(|&i| on(i, main)).or_else(|| (0..count).find(named));
            let mut sets = vec![first.map_or_else(Categories::default, |i| read(i, main))];
            // A deleted axis leaves its groups on the first one's scale.
            let mut seen: Vec<&str> = Vec::new();
            // Dots counted along the categories have no date to go by, and count the first group's.
            let counted = look.is_some_and(|l| l.groups.iter().any(|g| g.kind == ChartKind::Scatter && g.x.categories));
            for i in (0..count).filter(|&i| look.is_some() && !counted && !is_scatter(i) && !on(i, main) && named(&i)) {
                // An axis has its first series' categories.
                let Some(x) = group_of(i).map(|g| &g.x).filter(|x| !seen.contains(&x.id.as_str())) else { continue };
                seen.push(&x.id);
                let rules = if x.deleted { main } else { Some(x) };
                let same = first.is_some_and(|f| c.series[f].categories.is_some() && c.series[f].categories == c.series[i].categories);
                if same || x.deleted && rules.is_none_or(|r| r.dates.is_none()) {
                    continue;
                }
                let own = read(i, rules);
                let dated = own.above.is_empty() && own.dated.iter().any(Option::is_some);
                let on_dates = dated && rules.is_some_and(|r| r.dates.is_some());
                // The same names can be of other dates, and the same dates can be named another way.
                let same = dated && own.dated == sets[0].dated || !on_dates && own.names == sets[0].names;
                if !same && (on_dates || !x.deleted) {
                    sets.push(own);
                }
            }
            let set_of = |sets: &[Categories], i: usize| {
                let own = |s: &Categories| s.axis.zip(group_of(i)).is_some_and(|(x, g)| x.id == g.x.id);
                sets.iter().skip(1).position(own).map_or(0, |at| at + 1)
            };
            // Each scale has the dates of all the groups on it.
            let mut scales: Vec<(Option<&AxisLook>, Vec<usize>)> = vec![(main, vec![0])];
            for (at, x) in sets.iter().enumerate().skip(1).filter_map(|(at, s)| Some((at, s.axis?))) {
                if x.deleted {
                    scales[0].1.push(at);
                } else {
                    scales.push((Some(x), vec![at]));
                }
            }
            let dates_on = |sets: &[Categories], on: &[usize]| on.iter().flat_map(|&at| sets[at].dated.iter().copied()).collect::<Vec<_>>();
            for (x, on) in &scales {
                let Some(mut inside) = x.and_then(|x| dates_shown(x, &dates_on(&sets, on), dates)) else { continue };
                for &at in on {
                    let rest = inside.split_off(sets[at].dated.len());
                    sets[at].inside = Some(std::mem::replace(&mut inside, rest));
                }
            }
            let mut series = c
                .series
                .iter()
                .zip(data)
                .enumerate()
                .map(|(i, (ser, data))| {
                    let ink = look.map(|l| &l.series[i]);
                    let scatter = is_scatter(i);
                    let set = &sets[set_of(&sets, i)];
                    let (mut xs, mut values, mut sizes) = (data.cat_numbers.filter(|_| scatter), data.values, data.sizes);
                    let shown_values = shown_of(&ser.values, None);
                    let hidden = shown_values.as_ref().is_some_and(|s| !s.contains(&true));
                    // Labels' percents are of what shows.
                    for (v, _) in values.iter_mut().zip(shown_values.iter().flatten()).filter(|(_, shows)| !**shows) {
                        *v = None;
                    }
                    let name = data.name.unwrap_or_else(|| format!("Series {}", i + 1));
                    let shown = both(shown_values, set.inside.as_deref().filter(|_| !scatter));
                    let mut look = ink.map(|s| {
                        let mut ink = SeriesInk::new(s, theme.as_ref());
                        let cells = ref_cells(sheets, &ser.values);
                        // A split pie goes by what shows, as it's drawn.
                        let split = look.and_then(|l| l.groups.get(s.group)?.extra.as_ref()?.split.as_ref());
                        let other = split.and_then(|split| {
                            let mut left = values.clone();
                            shown.iter().for_each(|shown| keep(&mut left, shown));
                            let pie = split.among(shown.as_deref()).of(&left)?;
                            let all = pie.second.iter().filter_map(|&i| left[i]).filter(|v| v.is_finite());
                            let other = all.map(f64::abs).sum();
                            ink.split = Some(pie);
                            Some(other)
                        });
                        ink.labels = labels(s, &name, &set.names, &values, other, |i, v, format| match (format, &cells) {
                            (Some(f), _) => numfmt::format(&Value::Number(v), f, dates).text,
                            (None, Some((sheet, cells))) if i < cells.len() => crate::display(doc, *sheet, cells[i]),
                            _ => numfmt::general(v),
                        });
                        if ink.labels.last().is_some_and(|l| l.0 == values.len()) {
                            ink.other = ink.labels.pop().map(|(_, text, place)| (text, place));
                        }
                        ink
                    });
                    let mut bars: Vec<[Vec<Option<f64>>; 2]> = ser.errors.iter().map(|e| error_cells(sheets, e)).collect();
                    if let Some(shown) = shown {
                        keep(&mut values, &shown);
                        keep(&mut sizes, &shown);
                        // One amount for every point stays one.
                        bars.iter_mut().flatten().filter(|side| side.len() > 1).for_each(|side| keep(side, &shown));
                        if let Some(xs) = &mut xs {
                            keep(xs, &shown);
                        }
                        if let Some(ink) = &mut look {
                            ink.keep(&shown);
                        }
                    }
                    let color = ser.color.as_deref().and_then(css);
                    let errors = ser.errors.iter().zip(&bars).enumerate().map(|(k, (e, cells))| {
                        let from = if e.x { xs.as_deref().unwrap_or(&[]) } else { values.as_slice() };
                        let ends = trends::reach(e, from, [cells[0].as_slice(), cells[1].as_slice()]);
                        let look = ink.and_then(|s| s.errors.get(k)).map(|s| StrokeInk::new(s, theme.as_ref())).unwrap_or_default();
                        // Only its cells matter to whoever changes it, not what the file noted of them.
                        let bars = ErrorBars { plus_cache: Vec::new(), minus_cache: Vec::new(), ..e.clone() };
                        ErrorView { bars, ends, look }
                    });
                    let errors = errors.collect();
                    let plot = c.plot_of(i);
                    SeriesView { name, color, plot, values, sizes, trends: Vec::new(), errors, x: xs, hidden, look }
                })
                .collect::<Vec<SeriesView>>();
            for set in &mut sets {
                let Some(ser) = c.series.get(set.from) else { continue };
                let down = (!set.above.is_empty()).then(|| parse_ref(&ser.values).is_some_and(|(_, r)| r.cols() == 1));
                let own = ser.categories.as_deref().and_then(|f| shown_of(f, down));
                if let Some(shown) = both(own, set.inside.as_deref()) {
                    keep(&mut set.names, &shown);
                    keep(&mut set.dated, &shown);
                    let place = |i: usize| shown.iter().take(i).filter(|s| **s).count();
                    let above = std::mem::take(&mut set.above).into_iter();
                    set.above = above.map(|(name, from, to)| (name, place(from), place(to))).filter(|a| a.1 < a.2).collect();
                }
            }
            let lined = |at: usize| {
                let (sets, series) = (&sets, &series);
                (0..count).filter(move |&i| !is_scatter(i) && set_of(sets, i) == at).map(move |i| &series[i])
            };
            let mut places: Vec<Option<DatePlaces>> = sets.iter().map(|_| None).collect();
            let flat = |on: &[usize]| on.iter().all(|&at| sets[at].above.is_empty());
            for (x, on) in scales.iter().filter(|(_, on)| look.is_some() && !counted && flat(on)) {
                let Some(x) = x.filter(|_| on.iter().all(|&at| sets[at].has_dates_for(lined(at)))) else { continue };
                let along = if c.kind == ChartKind::Bar { h } else { w };
                let code = sets[on[0]].code.as_deref().unwrap_or("");
                let Some(all) = DatePlaces::new(x, &dates_on(&sets, on), code, dates, along, c.kind == ChartKind::Bar) else {
                    continue;
                };
                let mut from = 0;
                for &set in on {
                    let to = from + sets[set].dated.len();
                    places[set] = Some(DatePlaces { at: all.at[from..to].to_vec(), ..all.clone() });
                    from = to;
                }
            }
            // Trendlines go by where the points are, so they come last.
            for (i, view) in series.iter_mut().enumerate().filter(|(i, _)| !c.series[*i].trends.is_empty() && c.takes_trends(*i)) {
                let group = group_of(i);
                let even = group.is_none_or(|g| g.x.log.is_none() && g.y.log.is_none());
                let dated = places[set_of(&sets, i)].as_ref().filter(|_| !is_scatter(i));
                let start = dated.map_or(1.0, |d| d.start);
                let across = |k: usize| match (dated, &view.x) {
                    (Some(d), _) => Some(d.at.get(k).copied().flatten()? + start),
                    (None, Some(x)) => x.get(k).copied().flatten(),
                    (None, None) => Some(k as f64 + 1.0),
                };
                let points: Vec<_> = view.values.iter().enumerate().filter_map(|(k, v)| Some((across(k)?, (*v)?))).collect();
                // Points with x values are at those, others at their place along the categories.
                let off = if is_scatter(i) { 0.0 } else { start };
                let looks = look.map_or(&[][..], |l| l.series[i].trends.as_slice());
                let plain = TrendLook::default();
                let drawn = c.series[i].trends.iter().enumerate().map(|(k, t)| {
                    let look = looks.get(k).unwrap_or(&plain);
                    let drawn = trends::draw(t, &points, even, look.format.as_deref(), dates);
                    let (points, label) = drawn.map(|d| (d.points, d.label)).unwrap_or_default();
                    TrendView {
                        line: t.clone(),
                        called: trend_name(t, &view.name),
                        points: points.into_iter().map(|(x, y)| (x - off, y)).collect(),
                        label,
                        look: StrokeInk::new(&look.line, theme.as_ref()),
                        unlisted: look.unlisted,
                    }
                });
                view.trends = drawn.collect();
            }
            // A pie is its first series that shows.
            let split_of = |group: usize| {
                let mut inks = series.iter().filter(|s| !s.hidden).filter_map(|s| s.look.as_ref());
                inks.find(|ink| ink.group == group)?.split.clone()
            };
            let groups = look.map(|l| l.groups.iter().enumerate().map(|(i, g)| GroupView::new(g, theme.as_ref(), split_of(i))).collect());
            let view = ChartView {
                kind: c.kind,
                grouping: c.grouping,
                variant: c.variant,
                second_title: c.second_title.clone(),
                title: c.title.clone(),
                cat_title: c.cat_title.clone(),
                val_title: c.val_title.clone(),
                legend: c.legend,
                pivot: c.pivot.is_some(),
                alt: c.alt.clone(),
                x,
                y,
                w,
                h,
                categories: std::mem::take(&mut sets[0].names),
                series,
                palette: palette.clone(),
                range: data_range(c, &s.name),
                groups,
                blanks: look.and_then(|l| l.blanks.clone()),
                above: std::mem::take(&mut sets[0].above),
                dates: places[0].take(),
                // Without places for its dates, a group on a deleted axis goes by the first one's rows.
                own_categories: sets
                    .into_iter()
                    .zip(places)
                    .skip(1)
                    .filter_map(|(s, dates)| Some((s.axis.filter(|x| dates.is_some() || !x.deleted)?, s.names, dates)))
                    .map(|(x, categories, dates)| OwnCategories { axis: x.id.clone(), categories, dates })
                    .collect(),
                listed,
            };
            entry.view = Some(view.clone());
            out.push(view);
        }
        if self.chart_cache.len() >= MAX_CHART_CACHE_SHEETS {
            if let Some(&evict) = self.chart_cache.keys().find(|&&k| k != sheet) {
                self.chart_cache.remove(&evict);
            }
        }
        self.chart_cache.insert(sheet, cache);
        out
    }

    /// The cells with something in them under a box in grid pixels, as the smallest range that
    /// holds them all.
    fn filled_under(&self, sheet: usize, (x, y, w, h): (f64, f64, f64, f64)) -> Option<Range> {
        let (grid, s) = (self.grids.get(&sheet)?, self.sheets().get(sheet)?);
        // A cell a chart's edge only touches isn't under it.
        const EDGE: f64 = 2.0;
        let (c0, r0) = (grid.col_at(x + EDGE), grid.row_at(y + EDGE));
        let (c1, r1) = (grid.col_at((x + w - EDGE).max(x)), grid.row_at((y + h - EDGE).max(y)));
        // Rows and columns that are hidden have nothing to cover.
        let shown = |at: CellRef| grid.height(at.row) > 0.0 && grid.width(at.col) > 0.0;
        let filled = |c: &SheetCell| !c.value.is_empty() || crate::cell_has_formula(c);
        let mut found: Option<Range> = None;
        let mut add = |r: Range| {
            let all = found.get_or_insert(r);
            all.start = CellRef::new(all.start.row.min(r.start.row), all.start.col.min(r.start.col));
            all.end = CellRef::new(all.end.row.max(r.end.row), all.end.col.max(r.end.col));
        };
        let from = s.rows.partition_point(|r| r.index < r0);
        for row in s.rows[from..].iter().take_while(|r| r.index <= r1) {
            for c in row.cells.iter().filter(|c| (c0..=c1).contains(&c.col) && filled(c)) {
                let at = CellRef::new(row.index, c.col);
                if shown(at) {
                    add(Range { start: at, end: at });
                }
            }
        }
        // What a merged cell says shows across all of it.
        for m in s.merges.iter().filter(|m| m.start.row <= r1 && m.end.row >= r0 && m.start.col <= c1 && m.end.col >= c0) {
            if shown(m.start) && s.cell(m.start).is_some_and(filled) {
                add(*m);
            }
        }
        found
    }

    /// How far right of `x` a chart's or slicer's box goes to have no filled cells under it, and no
    /// slicer or chart but `skip`, itself.
    pub(super) fn clear_x(&mut self, sheet: usize, (mut x, y, w, h): (f64, f64, f64, f64), skip: Option<usize>) -> f64 {
        self.grid(sheet);
        let grid = &self.grids[&sheet];
        let Some(s) = self.sheets().get(sheet) else { return x };
        let gap = grid.default_width.min(64.0) / 2.0;
        let charts = s.charts.iter().enumerate().filter(|(i, _)| Some(*i) != skip).map(|(_, c)| grid.chart_box(c));
        let others: Vec<_> = charts.chain(super::slicers::frames_of(s).iter().map(|f| grid.chart_rect(&f.at))).collect();
        let start = x;
        // Each step passes a column or a chart; a sheet this full keeps the chart where it was.
        for _ in 0..1000 {
            let past = match self.filled_under(sheet, (x, y, w, h)) {
                Some(r) => grid.x(r.end.col.saturating_add(1)),
                None => match others.iter().find(|(ox, oy, ow, oh)| *ox < x + w && x < ox + ow && *oy < y + h && y < oy + oh) {
                    Some((ox, _, ow, _)) => ox + ow,
                    None => return x,
                },
            };
            if past + gap <= x {
                break;
            }
            x = past + gap;
        }
        start
    }

    /// The charts that cover cells with something in them, for the layout check.
    pub fn covering_charts(&mut self, sheet: usize) -> Vec<CoveringChart> {
        if self.sheets().get(sheet).is_none_or(|s| s.charts.is_empty()) {
            return Vec::new();
        }
        on_demand::covering_charts(self, sheet)
    }

    pub(super) fn covering_charts_inner(&mut self, sheet: usize) -> Vec<CoveringChart> {
        self.grid(sheet);
        let grid = &self.grids[&sheet];
        let boxes: Vec<_> = self.sheets().get(sheet).into_iter().flat_map(|s| &s.charts).map(|c| grid.chart_box(c)).collect();
        let mut out = Vec::new();
        for (i, b) in boxes.into_iter().enumerate() {
            let Some(cells) = self.filled_under(sheet, b) else { continue };
            let (row, col) = (cells.start.row, cells.start.col);
            let cells = if cells.start == cells.end { cells.start.to_string() } else { cells.to_string() };
            out.push(CoveringChart { index: i, row, col, cells, x: self.clear_x(sheet, b, Some(i)) });
        }
        out
    }

    /// Makes a chart of the cells in `range` (or, for one cell, the block of filled cells around
    /// it), beside them. Returns its index, or none if there's nothing to plot, or not what it takes.
    pub fn add_chart(&mut self, sheet: usize, range: Range, kind: ChartKind) -> Option<usize> {
        self.add_chart_as(sheet, range, kind, false, None)
    }

    /// [`SheetsView::add_chart`], or with `combine` a combination chart, with the last series as a line. `id` is its
    /// [`Chart::id`].
    pub fn add_chart_as(&mut self, sheet: usize, range: Range, kind: ChartKind, combine: bool, id: Option<String>) -> Option<usize> {
        on_demand::add_chart_as(self, sheet, range, kind, combine, id)
    }

    pub(super) fn add_chart_as_inner(
        &mut self,
        sheet: usize,
        range: Range,
        kind: ChartKind,
        combine: bool,
        id: Option<String>,
    ) -> Option<usize> {
        let s = self.sheets().get(sheet)?;
        let range = if range.start == range.end { current_region(s, range.start) } else { range };
        let (series, title) = self.series_for(sheet, range, kind)?;
        let legend = (series.len() > 1 || !kind.has_axes()).then_some(LegendPosition::Bottom);
        let chart = Chart { title, legend, series, id, ..Default::default() };
        let chart = plotted(chart, &ChartPatch { kind: (!combine).then_some(kind), combine, ..Default::default() })?;
        Some(self.put_chart_at(sheet, chart, CellRef::new(range.start.row, range.end.col.saturating_add(1))))
    }

    /// Puts a new chart on a sheet, just in from the corner of `at` or past what's there. Its index.
    pub(super) fn put_chart_at(&mut self, sheet: usize, chart: Chart, at: CellRef) -> usize {
        self.grid(sheet);
        let grid = &self.grids[&sheet];
        let x = grid.x(at.col) + grid.default_width.min(64.0) / 2.0;
        let y = grid.y(at.row) + grid.default_height.min(20.0) / 2.0;
        let (w, h) = (480.0, 288.0);
        let x = self.clear_x(sheet, (x, y, w, h), None);
        let grid = &self.grids[&sheet];
        let anchor = ChartAnchor { from: grid.point_at(x, y), to: Some(grid.point_at(x + w, y + h)), size: None };
        let index = self.sheets()[sheet].charts.len();
        self.change_charts(sheet, |charts| charts.push(Chart { anchor, ..chart }));
        index
    }

    /// Changes a chart's kind, title, legend, colors, cells, or how one of its series is plotted. False when
    /// what it plots can't be that kind of chart, which leaves it as it was.
    pub fn set_chart(&mut self, sheet: usize, index: usize, patch: &ChartPatch) -> bool {
        self.set_chart_inner(sheet, index, patch)
    }

    pub(super) fn set_chart_inner(&mut self, sheet: usize, index: usize, patch: &ChartPatch) -> bool {
        let Some(old) = self.sheets().get(sheet).and_then(|s| s.charts.get(index)).cloned() else { return false };
        let mut chart = old.clone();
        let kind = patch.kind.filter(|k| *k != ChartKind::Other);
        // As in Excel, one of a PivotTable has rows and columns, not points or prices.
        if chart.pivot.is_some() && matches!(kind, Some(ChartKind::Scatter | ChartKind::Bubble | ChartKind::Stock)) {
            return false;
        }
        if let Some(t) = &patch.second_title {
            chart.second_title = (!t.trim().is_empty()).then(|| t.trim().to_string());
        }
        if let Some(t) = &patch.title {
            chart.title = (!t.trim().is_empty()).then(|| t.trim().to_string());
        }
        if let Some(t) = &patch.cat_title {
            chart.cat_title = (!t.trim().is_empty()).then(|| t.trim().to_string());
        }
        if let Some(t) = &patch.val_title {
            chart.val_title = (!t.trim().is_empty()).then(|| t.trim().to_string());
        }
        if let Some(alt) = &patch.alt {
            chart.alt = AltText::new(alt.description().as_deref(), alt.decorative);
        }
        if let Some(l) = &patch.legend {
            chart.legend = match l.as_str() {
                "right" => Some(LegendPosition::Right),
                "bottom" => Some(LegendPosition::Bottom),
                "top" => Some(LegendPosition::Top),
                "left" => Some(LegendPosition::Left),
                _ => None,
            };
        }
        let set_color = |s: &mut ChartSeries, color: &str| {
            let hex = color.trim().trim_start_matches('#').to_ascii_uppercase();
            s.color = (hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit())).then_some(hex);
        };
        if let Some((i, color)) = &patch.color {
            if let Some(s) = chart.series.get_mut(*i) {
                set_color(s, color);
            }
        }
        if let Some(colors) = &patch.colors {
            for (s, color) in chart.series.iter_mut().zip(colors.iter()) {
                if let Some(color) = color {
                    set_color(s, color);
                }
            }
        }
        if let Some(p) = &patch.series {
            let Some(was) = old.series.get(p.index) else { return false };
            let name = self.sheets()[sheet].name.clone();
            if let Some(trends) = &p.trends {
                chart.series[p.index].trends = trends.iter().map(settled_trend).collect();
            }
            if let Some(errors) = &p.errors {
                chart.series[p.index].errors = settled_errors(errors, &was.errors, &name);
            }
        }
        // The kind that decides how cells are read: x values go with points alone.
        let (reads, read) = (reads_as(if patch.combine { ChartKind::Column } else { kind.unwrap_or(old.kind) }), reads_as(old.kind));
        let layout =
            if patch.combine { ChartKind::Column } else { kind.unwrap_or(if is_stock(&old) { ChartKind::Stock } else { old.kind }) };
        if let Some(r) = &patch.range {
            let name = self.sheets()[sheet].name.clone();
            let text = r.trim().trim_start_matches('=');
            let parsed = if text.contains('!') { parse_ref(text) } else { Range::parse(&text.replace('$', "")).map(|r| (name.clone(), r)) };
            if let Some((sheet_name, range)) = parsed {
                if let Some(data_sheet) = self.sheets().iter().position(|s| s.name.eq_ignore_ascii_case(&sheet_name)) {
                    if let Some((series, _)) = self.series_for(data_sheet, range, layout) {
                        // It plots cells of someone's own choice now, not a PivotTable's.
                        chart.pivot = None;
                        replace_series(&mut chart, series);
                    }
                }
            }
        } else if reads != read {
            // Between points and the rest, x values and categories trade places: plot the same cells again.
            let block = data_block(&old).and_then(|(n, r)| Some((self.sheets().iter().position(|s| s.name.eq_ignore_ascii_case(&n))?, r)));
            let series = block.and_then(|(data_sheet, range)| self.series_for(data_sheet, range, layout));
            match series {
                Some((series, _)) => replace_series(&mut chart, series),
                // Without sizes there are no bubbles.
                None if reads == reads_as(ChartKind::Bubble) => return false,
                None => {}
            }
        }
        let patch = &ChartPatch { kind, ..patch.clone() };
        let Some(chart) = plotted(chart, patch) else { return false };
        if chart != old {
            self.change_charts(sheet, |charts| charts[index] = chart);
        }
        true
    }

    /// Moves or resizes a chart to a box in grid pixels.
    pub fn move_chart(&mut self, sheet: usize, index: usize, x: f64, y: f64, w: f64, h: f64) {
        on_demand::move_chart(self, sheet, index, (x, y, w, h));
    }

    pub(super) fn move_chart_inner(&mut self, sheet: usize, index: usize, x: f64, y: f64, w: f64, h: f64) {
        if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() {
            return;
        }
        self.grid(sheet);
        let grid = &self.grids[&sheet];
        let Some(chart) = self.sheets().get(sheet).and_then(|s| s.charts.get(index)) else { return };
        // A chart in a group takes the group with it.
        let [left, top, width, height] = chart.source.as_ref().and_then(|s| s.within).unwrap_or([0.0, 0.0, 1.0, 1.0]);
        let (w, h) = (w / width, h / height);
        let x0 = (x - left * w).max(0.0);
        let y0 = (y - top * h).max(0.0);
        let anchor = ChartAnchor { from: grid.point_at(x0, y0), to: Some(grid.point_at(x0 + w.max(24.0), y0 + h.max(24.0))), size: None };
        if chart.anchor == anchor {
            return;
        }
        let moved = chart.clone();
        self.change_charts(sheet, |charts| {
            charts[index].anchor = anchor;
            charts.iter_mut().filter(|c| c.grouped_with(&moved)).for_each(|c| c.anchor = anchor);
        });
    }

    pub fn delete_chart(&mut self, sheet: usize, index: usize) {
        on_demand::delete_chart(self, sheet, index);
    }

    pub(super) fn delete_chart_inner(&mut self, sheet: usize, index: usize) {
        if self.sheets().get(sheet).and_then(|s| s.charts.get(index)).is_none() {
            return;
        }
        self.change_charts(sheet, |charts| {
            charts.remove(index);
        });
    }

    /// Changes a sheet's charts as one step.
    fn change_charts(&mut self, sheet: usize, f: impl FnOnce(&mut Vec<Chart>)) {
        let before = self.sheets()[sheet].charts.clone();
        let sel = self.sel;
        f(&mut self.sheets_mut()[sheet].charts);
        let after = self.sheets()[sheet].charts.clone();
        self.changed(Some(sheet));
        self.record_step(CStep::Charts { sheet, before, after }, sel);
    }

    /// Series for the cells in `range` on sheet `sheet`, the way Excel lays them out: a header
    /// row and a first column of labels if they're there, and a series per column when the block
    /// is taller than it is wide (per row otherwise). Also a title, for a chart of one series.
    fn series_for(&self, sheet: usize, range: Range, kind: ChartKind) -> Option<(Vec<ChartSeries>, Option<String>)> {
        let s = self.sheets().get(sheet)?;
        let doc = &self.doc;
        let number = |r: u32, c: u32| matches!(s.value(CellRef::new(r, c)), Value::Number(_));
        let date =
            |r: u32, c: u32| number(r, c) && crate::numfmt::is_date_format(&crate::format_of(doc, sheet, CellRef::new(r, c)).number_format);
        let text = |r: u32, c: u32| matches!(s.value(CellRef::new(r, c)), Value::Text(_) | Value::Rich(_));
        let (r0, r1, c0, c1) = (range.start.row, range.end.row, range.start.col, range.end.col);
        let header = r1 > r0 && (c0..=c1).all(|c| !number(r0, c) || date(r0, c)) && (c0..=c1).any(|c| text(r0, c) || date(r0, c));
        let dr0 = if header { r0 + 1 } else { r0 };
        let labels = c1 > c0 && (dr0..=r1).all(|r| !number(r, c0) || date(r, c0)) && (dr0..=r1).any(|r| text(r, c0) || date(r, c0))
            || (c1 > c0 && header && s.value(CellRef::new(r0, c0)).is_empty() && !kind.has_x());
        let dc0 = if labels { c0 + 1 } else { c0 };
        if dr0 > r1 || dc0 > c1 {
            return None;
        }
        let name = &s.name;
        let block = |a: (u32, u32), b: (u32, u32)| make_ref(name, Range { start: CellRef::new(a.0, a.1), end: CellRef::new(b.0, b.1) });
        let (rows, cols) = (r1 - dr0 + 1, c1 - dc0 + 1);
        // A stock chart's prices are in columns when there are as many as it takes, however few the days.
        let prices = kind == ChartKind::Stock && (3..=5).contains(&cols);
        let by_cols = kind.has_x() || prices || rows >= cols;
        let mut series = Vec::new();
        if by_cols {
            for c in dc0..=c1 {
                series.push(ChartSeries {
                    name_ref: header.then(|| block((r0, c), (r0, c))),
                    name: (!header).then(|| format!("Series {}", c - dc0 + 1)),
                    categories: labels.then(|| block((dr0, c0), (r1, c0))),
                    values: block((dr0, c), (r1, c)),
                    ..Default::default()
                });
            }
        } else {
            for r in dr0..=r1 {
                series.push(ChartSeries {
                    name_ref: labels.then(|| block((r, c0), (r, c0))),
                    name: (!labels).then(|| format!("Series {}", r - dr0 + 1)),
                    categories: header.then(|| block((r0, dc0), (r0, c1))),
                    values: block((r, dc0), (r, c1)),
                    ..Default::default()
                });
            }
        }
        // A scatter chart's first column of numbers is x. So is a bubble chart's, whose others are y and size in turn.
        let own_x = match kind {
            ChartKind::Scatter => series.len() > 1,
            ChartKind::Bubble => series.len() % 2 == 1,
            _ => false,
        };
        // Names beside a bubble's three numbers aren't any of them.
        if own_x && (kind == ChartKind::Bubble || series[0].categories.is_none()) {
            let x = series.remove(0);
            for s in &mut series {
                s.categories = Some(x.values.clone());
            }
        }
        if kind == ChartKind::Bubble {
            let mut columns = std::mem::take(&mut series).into_iter();
            while let (Some(y), Some(size)) = (columns.next(), columns.next()) {
                series.push(ChartSeries { sizes: Some(size.values), ..y });
            }
            if series.is_empty() {
                return None;
            }
        }
        let title = match series.as_slice() {
            [one] => {
                one.name_ref.as_deref().and_then(parse_ref).map(|(_, r)| crate::display(doc, sheet, r.start)).filter(|t| !t.is_empty())
            }
            _ => None,
        };
        Some((series, title))
    }
}

/// The block of filled cells around `at`, as Excel picks for a chart from one cell.
fn current_region(s: &Sheet, at: CellRef) -> Range {
    let filled = |r: u32, c: u32| !s.value(CellRef::new(r, c)).is_empty();
    let (mut r0, mut r1, mut c0, mut c1) = (at.row, at.row, at.col, at.col);
    for _ in 0..10_000 {
        let mut grew = false;
        let (lo_c, hi_c) = (c0.saturating_sub(1), c1.saturating_add(1));
        if r0 > 0 && (lo_c..=hi_c).any(|c| filled(r0 - 1, c)) {
            r0 -= 1;
            grew = true;
        }
        if r1 < u32::MAX && (lo_c..=hi_c).any(|c| filled(r1 + 1, c)) {
            r1 += 1;
            grew = true;
        }
        let (lo_r, hi_r) = (r0.saturating_sub(1), r1.saturating_add(1));
        if c0 > 0 && (lo_r..=hi_r).any(|r| filled(r, c0 - 1)) {
            c0 -= 1;
            grew = true;
        }
        if c1 < u32::MAX && (lo_r..=hi_r).any(|r| filled(r, c1 + 1)) {
            c1 += 1;
            grew = true;
        }
        if !grew {
            break;
        }
    }
    Range { start: CellRef::new(r0, c0), end: CellRef::new(r1, c1) }
}

/// A trendline as it can be: a color as one, and numbers in range.
fn settled_trend(t: &Trendline) -> Trendline {
    // A moving average only goes over the points, and has no equation.
    let fitted = t.kind != TrendKind::MovingAverage;
    let past = |v: Option<f64>| v.filter(|v| fitted && v.is_finite() && *v > 0.0);
    Trendline {
        order: match t.kind {
            TrendKind::Polynomial => Some(t.order.unwrap_or(2).clamp(2, 6)),
            TrendKind::MovingAverage => Some(t.order.unwrap_or(2).clamp(2, 255)),
            _ => None,
        },
        name: t.name.as_ref().map(|n| n.trim().to_string()).filter(|n| !n.is_empty()),
        forward: past(t.forward),
        backward: past(t.backward),
        intercept: t
            .intercept
            .filter(|v| v.is_finite() && matches!(t.kind, TrendKind::Linear | TrendKind::Exponential | TrendKind::Polynomial)),
        equation: t.equation && fitted,
        r_squared: t.r_squared && fitted,
        color: own_color(t.color.as_deref()),
        ..t.clone()
    }
}

/// `RRGGBB`, or the theme's name for one.
fn own_color(color: Option<&str>) -> Option<String> {
    let color = color?.trim().trim_start_matches('#');
    let hex = color.len() == 6 && color.chars().all(|c| c.is_ascii_hexdigit());
    let named = !hex && (4..=8).contains(&color.len()) && color.chars().all(|c| c.is_ascii_alphanumeric());
    (hex || named).then(|| if hex { color.to_ascii_uppercase() } else { color.to_string() })
}

/// Error bars as they can be, one for each axis, with cells of `sheet` where they name no other. `was` are the ones
/// they take the place of, whose amounts can be in the file alone.
fn settled_errors(errors: &[ErrorBars], was: &[ErrorBars], sheet: &str) -> Vec<ErrorBars> {
    let mut out: Vec<ErrorBars> = Vec::new();
    for e in errors {
        if out.iter().any(|o| o.x == e.x) {
            continue;
        }
        let old = was.iter().find(|w| w.x == e.x && w.amount == ErrorAmount::Custom);
        // Cells someone typed, and what the file noted for them if they're the ones it had.
        let cells = |f: &Option<String>, had: Option<(&Option<String>, &Vec<Option<f64>>)>| {
            if e.amount != ErrorAmount::Custom {
                return Default::default();
            }
            let text = f.as_deref().unwrap_or("").trim().trim_start_matches('=');
            let named =
                if text.contains('!') { parse_ref(text) } else { Range::parse(&text.replace('$', "")).map(|r| (sheet.to_string(), r)) };
            let f = named.map(|(name, r)| make_ref(&name, r));
            let noted = had.filter(|(o, _)| **o == f).map(|(_, noted)| noted.clone()).unwrap_or_default();
            (f, noted)
        };
        let (plus, plus_cache) = cells(&e.plus, old.map(|o| (&o.plus, &o.plus_cache)));
        let (minus, minus_cache) = cells(&e.minus, old.map(|o| (&o.minus, &o.minus_cache)));
        let set = matches!(e.amount, ErrorAmount::Fixed | ErrorAmount::Percent | ErrorAmount::Deviation) && e.value.is_finite();
        let value = if set { e.value.abs() } else { 0.0 };
        out.push(ErrorBars { value, plus, plus_cache, minus, minus_cache, color: own_color(e.color.as_deref()), ..e.clone() });
    }
    out
}

/// The one block a chart's references cover, with its sheet's name.
fn data_block(c: &Chart) -> Option<(String, Range)> {
    let mut sheet: Option<String> = None;
    let mut out: Option<Range> = None;
    let refs = c
        .series
        .iter()
        .flat_map(|s| [s.name_ref.as_deref(), s.categories.as_deref(), Some(s.values.as_str()), s.sizes.as_deref()])
        .flatten();
    for f in refs {
        let (name, r) = parse_ref(f)?;
        match &sheet {
            Some(n) if !n.eq_ignore_ascii_case(&name) => return None,
            _ => sheet = Some(name),
        }
        out = Some(match out {
            None => r,
            Some(o) => Range {
                start: CellRef::new(o.start.row.min(r.start.row), o.start.col.min(r.start.col)),
                end: CellRef::new(o.end.row.max(r.end.row), o.end.col.max(r.end.col)),
            },
        });
    }
    Some((sheet?, out?))
}

fn data_range(c: &Chart, here: &str) -> Option<String> {
    let (sheet, r) = data_block(c)?;
    Some(if sheet.eq_ignore_ascii_case(here) { r.to_string() } else { format!("{}!{}", office_core::model::quote_sheet(&sheet), r) })
}

/// A reference that followed its cells: the `place`th that `chart` has, and what it said and says.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RefMove {
    pub chart: usize,
    pub place: usize,
    pub from: String,
    pub to: String,
}

impl RefMove {
    /// Changes the reference, if it says what it did. Whether it did.
    pub(super) fn apply(&self, charts: &mut [Chart], undo: bool) -> bool {
        let (from, to) = if undo { (&self.to, &self.from) } else { (&self.from, &self.to) };
        let says = |c: &Chart| c.refs().nth(self.place) == Some(from.as_str());
        // Someone may have deleted a chart before it.
        let at = charts.get(self.chart).filter(|c| says(c)).map(|_| self.chart).or_else(|| charts.iter().position(says));
        let found = at.and_then(|i| charts[i].refs_mut().nth(self.place));
        found.map(|f| f.clone_from(to)).is_some()
    }
}

/// Moves references into sheet `skip` held by the other sheets' charts (chart references always
/// name their sheet, so `adjust` leaves references to any other sheet alone).
pub(super) fn shift_other_chart_refs(sheets: &mut [Sheet], skip: usize, adjust: impl Fn(&str) -> String) {
    for (i, s) in sheets.iter_mut().enumerate() {
        if i == skip {
            continue;
        }
        for c in &mut s.charts {
            c.refs_mut().for_each(|f| *f = adjust(f));
        }
    }
}

/// Moves a sheet's charts and pictures, and the charts' references, for rows (`rows`) or columns inserted at `at`
/// (`n > 0`) or deleted (`n < 0`), with `adjust` moving one reference.
pub(super) fn shift_charts(s: &mut Sheet, rows: bool, at: u32, n: i64, adjust: impl Fn(&str) -> String) {
    let shift = |i: u32| -> u32 {
        if i < at {
            i
        } else if n < 0 && (i as i64) < at as i64 - n {
            at
        } else {
            (i as i64 + n).max(0) as u32
        }
    };
    let move_anchor = |a: &mut ChartAnchor| {
        for p in [Some(&mut a.from), a.to.as_mut()].into_iter().flatten() {
            if rows {
                p.row = shift(p.row);
            } else {
                p.col = shift(p.col);
            }
        }
    };
    for p in &mut s.pictures {
        super::shape_steps::shift(p, rows, at, n);
    }
    for c in &mut s.charts {
        move_anchor(&mut c.anchor);
        c.refs_mut().for_each(|f| *f = adjust(f));
    }
}
