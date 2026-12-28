//! Charts on a sheet: what they plot, from which cells, and where they sit.
//!
//! A chart read from a file remembers its parts ([`ChartSource`]); saving leaves the chart's part
//! alone while the chart is as it was read, and changes only what's different otherwise. A chart of
//! a kind the model doesn't have (a pie with a second one for its small slices) is read as
//! [`ChartKind::Other`] and kept as it is unless it's changed.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use super::{CellRef, Range, Sheet, Value};
use crate::drawing::{AltText, Color, ColorBase, Rgb};

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChartKind {
    #[default]
    Column,
    Bar,
    Line,
    Area,
    Pie,
    Doughnut,
    Scatter,
    Radar,
    Stock,
    Bubble,
    Surface,
    /// A kind the model doesn't draw or write.
    Other,
}

impl ChartKind {
    /// Whether the chart has axes (pies and doughnuts don't).
    pub fn has_axes(self) -> bool {
        !matches!(self, ChartKind::Pie | ChartKind::Doughnut)
    }

    /// Whether its points have an x value of their own, not a category.
    pub fn has_x(self) -> bool {
        matches!(self, ChartKind::Scatter | ChartKind::Bubble)
    }

    /// Whether its series can be side by side, stacked, or stacked to 100%.
    pub fn stacks(self) -> bool {
        matches!(self, ChartKind::Column | ChartKind::Bar | ChartKind::Line | ChartKind::Area)
    }

    /// Whether a chart can have series of this kind among others, as Excel allows.
    pub fn combines(self) -> bool {
        matches!(self, ChartKind::Column | ChartKind::Line | ChartKind::Area | ChartKind::Scatter)
    }

    /// Whether its series can have trendlines and error bars. In Excel, stacked ones can't have trendlines.
    pub fn has_trends(self) -> bool {
        self.stacks() || self.has_x()
    }
}

/// The look of a kind of chart that has several.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChartVariant {
    #[default]
    Plain,
    /// A radar chart with a dot at each point, or filled.
    Markers,
    Filled,
    /// A surface as lines alone, seen from above, or both.
    Wireframe,
    Contour,
    WireContour,
    /// Bubbles shaded like balls.
    Shaded,
}

impl ChartVariant {
    /// This look, if `kind` has it.
    pub fn of(self, kind: ChartKind) -> ChartVariant {
        let has = match self {
            ChartVariant::Plain => true,
            ChartVariant::Markers | ChartVariant::Filled => kind == ChartKind::Radar,
            ChartVariant::Wireframe | ChartVariant::Contour | ChartVariant::WireContour => kind == ChartKind::Surface,
            ChartVariant::Shaded => kind == ChartKind::Bubble,
        };
        if has {
            self
        } else {
            ChartVariant::Plain
        }
    }

    pub fn is_plain(&self) -> bool {
        *self == ChartVariant::Plain
    }
}

/// How the series of a column, bar, line or area chart share the space.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChartGrouping {
    /// Side by side (columns and bars) or each on its own (lines and areas).
    #[default]
    Standard,
    Stacked,
    PercentStacked,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LegendPosition {
    Right,
    Bottom,
    Top,
    Left,
}

impl LegendPosition {
    /// Whether a legend there is one beside the chart, which lists a stack from the top down.
    pub fn beside(at: Option<LegendPosition>) -> bool {
        matches!(at, Some(LegendPosition::Right | LegendPosition::Left))
    }
}

/// A corner of a chart: a cell and how far into it, in EMUs.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnchorPoint {
    pub col: u32,
    pub col_off: i64,
    pub row: u32,
    pub row_off: i64,
}

/// Where a chart sits: from a cell to a cell, or from a cell with a size.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChartAnchor {
    pub from: AnchorPoint,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<AnchorPoint>,
    /// Width and height in EMUs, when there's no `to`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<(i64, i64)>,
}

/// Where the file's markup of a drawing is: the n-th element of a part.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DrawingSource {
    pub part: String,
    pub index: u32,
}

impl DrawingSource {
    /// Whether it's in a legacy (VML) drawing, which has form controls and embedded objects.
    pub fn is_legacy(&self) -> bool {
        self.part.ends_with(".vml")
    }
}

/// A picture, text box, shape, control or embedded object on a worksheet, as its drawing places it.
/// They're shown, not edited: the drawing that holds them is saved as it was read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SheetPicture {
    pub anchor: ChartAnchor,
    /// The image part. Empty for what's drawn from its markup at `source`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub media: String,
    #[serde(default, skip_serializing_if = "crate::model::wire::off")]
    pub source: Option<DrawingSource>,
    /// Whether it's over the sheet's charts, not under them.
    #[serde(default, skip_serializing_if = "crate::model::wire::off")]
    pub front: bool,
    /// Whether it shows what's in some cells now: a control's list, or a slicer.
    #[serde(default, skip_serializing_if = "crate::model::wire::off")]
    pub live: bool,
    /// How much is cut off each side (left, top, right, bottom), as fractions of the image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<[f64; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Where the drawing had it when read, so one that moved with its cells is found again.
    #[serde(default, skip_serializing_if = "crate::model::wire::off")]
    pub read_as: Option<ChartAnchor>,
}

/// What a file had cached for a series, for references the app can't follow.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeriesCache {
    pub name: Option<String>,
    pub categories: Vec<String>,
    pub values: Vec<Option<f64>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sizes: Vec<Option<f64>>,
}

/// How a series is plotted when that isn't as its chart is, in a combination chart.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeriesPlot {
    pub kind: ChartKind,
    #[serde(default)]
    pub grouping: ChartGrouping,
    /// On the second pair of axes.
    #[serde(default)]
    pub second: bool,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TrendKind {
    #[default]
    Linear,
    Exponential,
    Logarithmic,
    Polynomial,
    Power,
    MovingAverage,
}

/// A line fitted to a series.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Trendline {
    pub kind: TrendKind,
    /// A polynomial's highest power (2 to 6), or how many points a moving average is of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<u32>,
    /// Its own name; without one it's called by its kind and series.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// How far it goes on past the last point and before the first, in categories or x values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forward: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backward: Option<f64>,
    /// Where it has to cross x = 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intercept: Option<f64>,
    #[serde(default)]
    pub equation: bool,
    #[serde(default)]
    pub r_squared: bool,
    /// As [`ChartSeries::color`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ErrorAmount {
    #[default]
    Fixed,
    Percent,
    Deviation,
    StandardError,
    /// From cells: [`ErrorBars::plus`] and [`ErrorBars::minus`].
    Custom,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ErrorSides {
    #[default]
    Both,
    Plus,
    Minus,
}

/// The bars at each of a series' points that show how far off it may be.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorBars {
    /// Along the x axis, in a scatter or bubble chart.
    #[serde(default)]
    pub x: bool,
    pub amount: ErrorAmount,
    /// The fixed amount, the percentage, or how many standard deviations.
    #[serde(default)]
    pub value: f64,
    #[serde(default)]
    pub sides: ErrorSides,
    /// Whether they end in a short line across.
    #[serde(default)]
    pub caps: bool,
    /// The cells with the amounts, as a reference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plus: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minus: Option<String>,
    /// The amounts the file had, for a reference the app can't follow, or without one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plus_cache: Vec<Option<f64>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub minus_cache: Vec<Option<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChartSeries {
    /// The cell holding the series' name, as a formula reference (`Sheet1!$B$1`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_ref: Option<String>,
    /// The name itself, when no cell holds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Category labels (or a scatter chart's x values), as a reference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub categories: Option<String>,
    /// The values, as a reference.
    #[serde(default)]
    pub values: String,
    /// How big a bubble chart's points are, as a reference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sizes: Option<String>,
    /// Set when it's not of its chart's kind, or on the second axes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plot: Option<SeriesPlot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trends: Vec<Trendline>,
    /// At most one along each axis.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<ErrorBars>,
    /// `RRGGBB`, or a theme slot (`accent2`); none for the theme's color in turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default)]
    pub cache: SeriesCache,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chart {
    pub kind: ChartKind,
    #[serde(default)]
    pub grouping: ChartGrouping,
    #[serde(default, skip_serializing_if = "ChartVariant::is_plain")]
    pub variant: ChartVariant,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The category axis's title (a scatter chart's x axis).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cat_title: Option<String>,
    /// The value axis's title (a scatter chart's y axis).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub val_title: Option<String>,
    /// The second value axis's title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legend: Option<LegendPosition>,
    pub series: Vec<ChartSeries>,
    /// In its frame in the drawing, not in its part.
    #[serde(default, skip_serializing_if = "AltText::is_none")]
    pub alt: AltText,
    pub anchor: ChartAnchor,
    /// For a PivotChart, the first cell of the PivotTable it plots (`Sheet2!$A$3`), so that it goes wherever
    /// that does. A file has the table's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pivot: Option<String>,
    /// Where it was read from, if it was.
    #[serde(default, skip_serializing_if = "crate::model::wire::off")]
    pub source: Option<ChartSource>,
}

/// A chart's parts in the file it was read from, and the chart as read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChartSource {
    pub drawing: String,
    pub part: String,
    pub read_as: Box<Chart>,
    /// How the file draws it, which a chart keeps while its part is kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<Box<ChartLook>>,
    /// Every reference in the part, in its order, as read and as they are now that rows moved or a
    /// sheet was renamed. They include ones the model doesn't hold, such as the title's cell.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refs: Vec<(String, String)>,
    /// Its place in the group of shapes it's in: left, top, width and height, as fractions of the
    /// group's box, which is what its anchor gives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within: Option<[f64; 4]>,
}

/// How a chart's part says to draw it, beyond what [`Chart`] holds. It's only drawn: a chart whose
/// kind or series change is written without it, and drawn that way too.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChartLook {
    /// The kinds a combination chart holds, or a plain chart's one.
    pub groups: Vec<GroupLook>,
    /// One for each of the chart's series.
    pub series: Vec<SeriesLook>,
    /// What an empty cell is in a line: `gap`, `zero` or `span`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blanks: Option<String>,
    /// It plots cells in hidden rows and columns too.
    #[serde(default)]
    pub plots_hidden: bool,
    /// The series the legend lists, in its order. A pie's legend lists its slices.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legend: Option<Vec<usize>>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupLook {
    pub kind: ChartKind,
    pub grouping: ChartGrouping,
    #[serde(default, skip_serializing_if = "ChartVariant::is_plain")]
    pub variant: ChartVariant,
    /// The category axis, or a scatter chart's x axis.
    pub x: AxisLook,
    /// The value axis. Groups with the same one share its scale.
    pub y: AxisLook,
    /// The space between columns, in percent of a column.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap: Option<f64>,
    /// How far a category's columns lie over each other, in percent of a column.
    pub overlap: f64,
    /// Whether values sit between the category axis's ticks, not on them.
    pub between: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra: Option<Box<GroupExtra>>,
}

/// What only some groups have.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupExtra {
    /// A line at each category from its highest value to its lowest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub high_low: Option<Stroke>,
    /// A line at each category from its highest value to the axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drop: Option<Stroke>,
    /// Bars from the first series to the last, for where it went up and where it went down.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up_down: Option<UpDown>,
    /// How big bubbles are, in percent of the usual.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    /// Their sizes are widths, not areas.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub widths: bool,
    /// Those with a size below 0 show.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub negative: bool,
    /// A surface's colors, band by band, where the file has its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bands: Vec<(usize, Ink)>,
    /// How far a surface is turned and tilted, in degrees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<(f64, f64)>,
}

/// A line of a chart that isn't a series.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stroke {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ink: Option<Ink>,
    /// In pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dash: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpDown {
    /// As [`GroupLook::gap`].
    pub gap: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up: Option<Ink>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub down: Option<Ink>,
    /// Their outlines.
    #[serde(default)]
    pub up_line: Stroke,
    #[serde(default)]
    pub down_line: Stroke,
}

/// How a trendline is drawn.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrendLook {
    pub line: Stroke,
    /// The number format of its equation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// The author took it out of the legend.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unlisted: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxisLook {
    pub id: String,
    /// It names categories or dates, not numbers.
    pub categories: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// Between labels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<f64>,
    /// The base of a logarithmic axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<f64>,
    pub reversed: bool,
    /// Its labels don't show.
    pub hidden: bool,
    /// The author deleted it, so its groups go by the chart's other one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deleted: bool,
    /// On the right or at the top.
    pub far: bool,
    /// Its labels' number format, when that isn't General.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// Set on a date axis, where a point's place is its date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dates: Option<DateSteps>,
}

/// What a date axis counts in. Without a base, that comes from the dates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DateSteps {
    /// Points in the same one share a place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<TimeUnit>,
    /// What [`AxisLook::unit`] counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub major: Option<TimeUnit>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TimeUnit {
    Days,
    Months,
    Years,
}

/// What a point's label says and where it sits.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelLook {
    pub series: bool,
    pub category: bool,
    pub value: bool,
    pub percent: bool,
    /// The author's own words, in place of all of those.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The number format; without one, the cells'.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// `ctr`, `inEnd`, `inBase`, `outEnd`, `t`, `b`, `l`, `r` or `bestFit`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
}

impl LabelLook {
    pub fn says_something(&self) -> bool {
        self.series || self.category || self.value || self.percent || self.text.is_some()
    }
}

/// What a series, point or line is drawn with, when the file says.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Ink {
    None,
    Color(Color),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeriesLook {
    /// Its place in [`ChartLook::groups`].
    pub group: usize,
    /// Which of the theme's colors it takes when it has none of its own.
    pub index: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<Ink>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<Ink>,
    /// The line's, in pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    /// A preset dash: `dash`, `sysDot`…
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dash: Option<String>,
    pub marker: bool,
    /// The marker's shape, when it's not a dot, and its size in points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marker_fill: Option<Ink>,
    /// The line curves from point to point.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub smooth: bool,
    /// The points with a fill of their own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<(usize, Ink)>,
    /// Every point's label, and the points with one of their own, or none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<LabelLook>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub own_labels: Vec<(usize, Option<LabelLook>)>,
    /// One for each of its trendlines and error bars.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trends: Vec<TrendLook>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<Stroke>,
}

impl SeriesLook {
    /// Draws it in its new color, `was` being the one it was read with ([`ChartSeries::color`]). What
    /// was in that color changes, and saving changes the same in its part.
    fn recolor(&mut self, lines: bool, was: Option<&str>, now: Option<&str>) {
        let ink = now.map(|c| Ink::Color(Rgb::parse(c).map_or_else(|| Color::scheme(c), Color::rgb)));
        let had = |own: &Option<Ink>| match own {
            Some(Ink::Color(c)) => match &c.base {
                ColorBase::Rgb { value } => was == Some(value.hex().as_str()),
                ColorBase::Scheme { name } => was == Some(name.as_str()),
                _ => false,
            },
            _ => false,
        };
        let line = lines && was.is_none() && (self.line != Some(Ink::None) || !self.marker);
        let marker = lines && was.is_none() && self.marker && self.marker_fill != Some(Ink::None);
        let fill = !lines && (was.is_none() || now.is_none());
        for (own, main) in [(&mut self.fill, fill), (&mut self.line, line), (&mut self.marker_fill, marker)] {
            if had(own) || main {
                own.clone_from(&ink);
            }
        }
        if !lines {
            // A point's own color goes, but not one that hides it.
            self.points.retain_mut(|(_, own)| match &ink {
                _ if *own == Ink::None => true,
                Some(ink) => {
                    own.clone_from(ink);
                    true
                }
                None => false,
            });
        }
    }
}

impl GroupLook {
    /// Whether its series are lines and markers, not filled shapes.
    pub fn lines(&self) -> bool {
        match self.kind {
            ChartKind::Line | ChartKind::Scatter | ChartKind::Stock => true,
            ChartKind::Radar => self.variant != ChartVariant::Filled,
            _ => false,
        }
    }
}

impl ChartLook {
    /// Every series in the order a legend lists them: kind by kind, and `beside` the chart a stack's
    /// from the top down.
    pub fn legend_order(&self, beside: bool) -> Vec<usize> {
        let depth = |k: ChartKind| match k {
            ChartKind::Area => 0,
            ChartKind::Column | ChartKind::Bar => 1,
            ChartKind::Line | ChartKind::Stock => 2,
            _ => 3,
        };
        let mut groups: Vec<_> = self.groups.iter().enumerate().collect();
        groups.sort_by_key(|(_, g)| depth(g.kind));
        let mut order = Vec::new();
        for (i, g) in groups {
            let mut own: Vec<usize> = (0..self.series.len()).filter(|&s| self.series[s].group == i).collect();
            if beside && g.grouping != ChartGrouping::Standard && matches!(g.kind, ChartKind::Column | ChartKind::Area) {
                own.reverse();
            }
            order.extend(own);
        }
        order
    }
}

impl Chart {
    /// Whether it and `other` are in one group of shapes, so they move together.
    pub fn grouped_with(&self, other: &Chart) -> bool {
        match (&self.source, &other.source) {
            (Some(a), Some(b)) => {
                a.within.is_some() && b.within.is_some() && a.drawing == b.drawing && a.read_as.anchor == b.read_as.anchor
            }
            _ => false,
        }
    }

    /// How the file it came from draws it, while its part is kept, in the colors its series have now.
    pub fn look(&self) -> Option<Cow<'_, ChartLook>> {
        let source = self.source.as_ref().filter(|_| self.keeps_part())?;
        let mut look = Cow::Borrowed(source.look.as_deref().filter(|l| l.series.len() == self.series.len())?);
        for (i, (was, now)) in source.read_as.series.iter().zip(&self.series).enumerate() {
            if was.color != now.color {
                let look = look.to_mut();
                let lines = look.groups[look.series[i].group].lines();
                look.series[i].recolor(lines, was.color.as_deref(), now.color.as_deref());
            }
        }
        Some(look)
    }

    /// How a series is plotted.
    pub fn plot_of(&self, series: usize) -> SeriesPlot {
        let own = self.series.get(series).and_then(|s| s.plot);
        own.unwrap_or(SeriesPlot { kind: self.kind, grouping: self.grouping, second: false })
    }

    /// Its series, by how they're plotted: each kind on each pair of axes, in the order of a file's plots.
    pub fn plots(&self) -> Vec<(SeriesPlot, Vec<usize>)> {
        let mut out: Vec<(SeriesPlot, Vec<usize>)> = Vec::new();
        for i in 0..self.series.len() {
            let plot = self.plot_of(i);
            match out.iter_mut().find(|(p, _)| p.kind == plot.kind && p.second == plot.second) {
                Some((_, series)) => series.push(i),
                None => out.push((plot, vec![i])),
            }
        }
        if out.is_empty() {
            out.push((SeriesPlot { kind: self.kind, grouping: self.grouping, second: false }, Vec::new()));
        }
        out
    }

    /// Whether it has series of several kinds, or on two pairs of axes.
    pub fn combined(&self) -> bool {
        self.series.iter().any(|s| s.plot.is_some())
    }

    /// Plots its series this way: the first one's kind is the chart's, and series of one kind on one
    /// pair of axes stack alike, as in a file. Something has to be on the first axes.
    pub fn set_plots(&mut self, mut plots: Vec<SeriesPlot>) {
        let all_second = plots.iter().all(|p| p.second);
        for p in &mut plots {
            p.second &= !all_second;
            if !p.kind.stacks() {
                p.grouping = ChartGrouping::Standard;
            }
        }
        for i in 1..plots.len() {
            let own = plots[i];
            if let Some(like) = plots[..i].iter().find(|p| p.kind == own.kind && p.second == own.second) {
                plots[i].grouping = like.grouping;
            }
        }
        let Some(main) = plots.iter().find(|p| !p.second).copied() else { return };
        (self.kind, self.grouping) = (main.kind, main.grouping);
        for (s, p) in self.series.iter_mut().zip(plots) {
            s.plot = (p != main).then_some(p);
        }
    }

    /// Whether the series `i` can have trendlines: ones that stack can't.
    pub fn takes_trends(&self, i: usize) -> bool {
        let plot = self.plot_of(i);
        plot.kind.has_trends() && plot.grouping == ChartGrouping::Standard
    }

    /// The series its legend lists, in its order, where the file says and the legend is now.
    pub fn listed(&self) -> Option<Vec<usize>> {
        let look = self.look()?;
        let mut listed = look.legend.clone()?;
        let read = self.source.as_ref()?.read_as.legend;
        if LegendPosition::beside(read) != LegendPosition::beside(self.legend) {
            let order = look.legend_order(LegendPosition::beside(self.legend));
            listed = order.into_iter().filter(|s| listed.contains(s)).collect();
        }
        Some(listed)
    }

    /// Whether saving can keep its part and only change that part's references, titles, legend and
    /// colors: what it plots is as read, but for references that followed their cells.
    pub fn keeps_part(&self) -> bool {
        let Some(source) = &self.source else { return false };
        let read = &source.read_as;
        let followed = |was: Option<&str>, now: Option<&str>| match (was, now) {
            (Some(was), Some(now)) => was == now || source.refs.iter().find(|(r, _)| r == was).is_some_and(|(_, n)| n == now),
            (was, now) => was == now,
        };
        if self.plots_pivot() {
            return true;
        }
        read.kind == self.kind
            && read.grouping == self.grouping
            && read.variant == self.variant
            && read.series.len() == self.series.len()
            && read.series.iter().zip(&self.series).all(|(was, now)| {
                followed(was.name_ref.as_deref(), now.name_ref.as_deref())
                    && followed(was.categories.as_deref(), now.categories.as_deref())
                    && followed(Some(&was.values), Some(&now.values))
                    && followed(was.sizes.as_deref(), now.sizes.as_deref())
                    && was.plot == now.plot
                    && (&was.name, &was.cache) == (&now.name, &now.cache)
            })
    }

    /// Whether it's a PivotChart of the kind it was read as. Its part is kept whatever it plots, and gets the
    /// series it has now.
    pub fn plots_pivot(&self) -> bool {
        self.pivot.is_some()
            && self.source.as_ref().is_some_and(|s| {
                let read = &s.read_as;
                read.kind == self.kind
                    && read.grouping == self.grouping
                    && read.variant == self.variant
                    && (0..self.series.len().min(read.series.len())).all(|i| read.series[i].plot == self.series[i].plot)
            })
    }

    /// Whether what it plots and how is as read (where it sits may have changed), references the
    /// model doesn't hold included.
    pub fn content_untouched(&self) -> bool {
        self.source.as_ref().is_some_and(|s| {
            let r = &s.read_as;
            s.refs.iter().all(|(was, now)| was == now)
                && r.kind == self.kind
                && r.grouping == self.grouping
                && r.variant == self.variant
                && r.second_title == self.second_title
                && r.title == self.title
                && r.cat_title == self.cat_title
                && r.val_title == self.val_title
                && r.legend == self.legend
                && r.series == self.series
                && r.pivot == self.pivot
        })
    }

    /// Its series' references, and its part's.
    pub fn refs(&self) -> impl Iterator<Item = &str> {
        let part = self.source.iter().flat_map(|s| s.refs.iter().map(|(_, now)| now.as_str()));
        self.series
            .iter()
            .flat_map(|s| {
                let errors = s.errors.iter().flat_map(|e| [e.plus.as_deref(), e.minus.as_deref()]);
                [s.name_ref.as_deref(), s.categories.as_deref(), Some(s.values.as_str()), s.sizes.as_deref()].into_iter().chain(errors)
            })
            .flatten()
            .chain(part)
            .chain(self.pivot.as_deref())
    }

    pub fn refs_mut(&mut self) -> impl Iterator<Item = &mut String> {
        let part = self.source.iter_mut().flat_map(|s| s.refs.iter_mut().map(|(_, now)| now));
        self.series
            .iter_mut()
            .flat_map(|s| {
                let errors = s.errors.iter_mut().flat_map(|e| [e.plus.as_mut(), e.minus.as_mut()]);
                [s.name_ref.as_mut(), s.categories.as_mut(), Some(&mut s.values), s.sizes.as_mut()].into_iter().chain(errors)
            })
            .flatten()
            .chain(part)
            .chain(self.pivot.as_mut())
    }

    /// Whether it's exactly as read.
    pub fn untouched(&self) -> bool {
        self.content_untouched() && self.source.as_ref().is_some_and(|s| s.read_as.anchor == self.anchor && s.read_as.alt == self.alt)
    }
}

/// A reference in a chart, `'My sheet'!$A$2:$A$9`: the sheet's name and the range.
pub fn parse_ref(f: &str) -> Option<(String, Range)> {
    let f = f.trim().trim_start_matches('=');
    let f = f.strip_prefix('(').and_then(|f| f.strip_suffix(')')).unwrap_or(f);
    let bang = f.rfind('!')?;
    let (sheet, range) = (&f[..bang], &f[bang + 1..]);
    let sheet = match sheet.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        Some(q) => q.replace("''", "'"),
        None => sheet.to_string(),
    };
    if sheet.is_empty() || range.contains(',') {
        return None;
    }
    Some((sheet, Range::parse(range)?))
}

/// A sheet's name as a formula writes it: quoted when it has to be.
pub fn quote_sheet(name: &str) -> String {
    let plain = !name.is_empty()
        && name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.')
        && name.starts_with(|c: char| c.is_alphabetic() || c == '_')
        && CellRef::parse(name).is_none()
        && !name.eq_ignore_ascii_case("TRUE")
        && !name.eq_ignore_ascii_case("FALSE")
        && !looks_like_r1c1(name);
    if plain {
        name.to_string()
    } else {
        format!("'{}'", name.replace('\'', "''"))
    }
}

fn looks_like_r1c1(name: &str) -> bool {
    let u = name.to_ascii_uppercase();
    let b = u.as_bytes();
    (b.first() == Some(&b'R') || b.first() == Some(&b'C')) && b[1..].iter().all(|c| c.is_ascii_digit() || *c == b'C')
}

/// An absolute reference to `range` on sheet `name`: `Sheet1!$A$2:$A$9`.
pub fn make_ref(name: &str, range: Range) -> String {
    let abs = |c: CellRef| format!("${}${}", CellRef::column_name(c.col), c.row + 1);
    if range.start == range.end {
        format!("{}!{}", quote_sheet(name), abs(range.start))
    } else {
        format!("{}!{}:{}", quote_sheet(name), abs(range.start), abs(range.end))
    }
}

/// The cells a reference names, in order (a row's or column's worth, or a block row by row).
pub fn ref_cells(sheets: &[Sheet], f: &str) -> Option<(usize, Vec<CellRef>)> {
    let (name, range) = parse_ref(f)?;
    let sheet = sheets.iter().position(|s| s.name.eq_ignore_ascii_case(&name))?;
    // A whole column (A1:A1048576) is cut to what the sheet uses.
    let used = sheets[sheet].used_range();
    let last_row = used.map(|u| u.end.row).unwrap_or(0).min(range.end.row);
    let last_col = used.map(|u| u.end.col).unwrap_or(0).min(range.end.col);
    let (r1, c1) =
        (if range.rows() > 10_000 { last_row } else { range.end.row }, if range.cols() > 1_000 { last_col } else { range.end.col });
    let mut cells = Vec::new();
    for r in range.start.row..=r1.max(range.start.row) {
        for c in range.start.col..=c1.max(range.start.col) {
            cells.push(CellRef::new(r, c));
            if cells.len() >= 100_000 {
                return Some((sheet, cells));
            }
        }
    }
    Some((sheet, cells))
}

/// A reference's values as numbers (`None` for a cell without one).
pub fn ref_numbers(sheets: &[Sheet], f: &str) -> Option<Vec<Option<f64>>> {
    let (sheet, cells) = ref_cells(sheets, f)?;
    Some(
        cells
            .iter()
            .map(|&at| match sheets[sheet].value(at) {
                Value::Number(n) => Some(*n),
                _ => None,
            })
            .collect(),
    )
}

/// A reference's values as text, as the file's cache holds them.
pub fn ref_texts(sheets: &[Sheet], f: &str) -> Option<Vec<String>> {
    let (sheet, cells) = ref_cells(sheets, f)?;
    Some(cells.iter().map(|&at| sheets[sheet].value(at).display()).collect())
}
