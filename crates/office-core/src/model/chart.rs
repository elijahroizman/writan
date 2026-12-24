//! Charts on a sheet: what they plot, from which cells, and where they sit.
//!
//! The model covers the common charts (column, bar, line, area, pie, doughnut, scatter). A chart
//! read from a file remembers its parts ([`ChartSource`]); saving leaves the chart's part alone
//! while the chart is as it was read, so its styling survives. A chart of another kind (radar,
//! stock, bubble…) is read as [`ChartKind::Other`] and kept as it is unless it's changed.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use super::{CellRef, Range, Sheet, Value};
use crate::drawing::{Color, ColorBase, Rgb};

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
    /// A kind the model doesn't draw or write.
    Other,
}

impl ChartKind {
    /// Whether the chart has axes (pies and doughnuts don't).
    pub fn has_axes(self) -> bool {
        !matches!(self, ChartKind::Pie | ChartKind::Doughnut)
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The category axis's title (a scatter chart's x axis).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cat_title: Option<String>,
    /// The value axis's title (a scatter chart's y axis).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub val_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legend: Option<LegendPosition>,
    pub series: Vec<ChartSeries>,
    pub anchor: ChartAnchor,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marker_fill: Option<Ink>,
    /// The points with a fill of their own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<(usize, Ink)>,
    /// Every point's label, and the points with one of their own, or none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<LabelLook>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub own_labels: Vec<(usize, Option<LabelLook>)>,
}

impl SeriesLook {
    /// Draws it in its new color, `was` being the one it was read with ([`ChartSeries::color`]). What
    /// was in that color changes, and saving changes the same in its part.
    fn recolor(&mut self, kind: ChartKind, was: Option<&str>, now: Option<&str>) {
        let ink = now.map(|c| Ink::Color(Rgb::parse(c).map_or_else(|| Color::scheme(c), Color::rgb)));
        let had = |own: &Option<Ink>| match own {
            Some(Ink::Color(c)) => match &c.base {
                ColorBase::Rgb { value } => was == Some(value.hex().as_str()),
                ColorBase::Scheme { name } => was == Some(name.as_str()),
                _ => false,
            },
            _ => false,
        };
        let lines = matches!(kind, ChartKind::Line | ChartKind::Scatter);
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

impl ChartLook {
    /// Every series in the order a legend lists them: kind by kind, and `beside` the chart a stack's
    /// from the top down.
    pub fn legend_order(&self, beside: bool) -> Vec<usize> {
        let depth = |k: ChartKind| match k {
            ChartKind::Area => 0,
            ChartKind::Column | ChartKind::Bar => 1,
            ChartKind::Line => 2,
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
                let kind = look.groups[look.series[i].group].kind;
                look.series[i].recolor(kind, was.color.as_deref(), now.color.as_deref());
            }
        }
        Some(look)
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
        read.kind == self.kind
            && read.grouping == self.grouping
            && read.series.len() == self.series.len()
            && read.series.iter().zip(&self.series).all(|(was, now)| {
                followed(was.name_ref.as_deref(), now.name_ref.as_deref())
                    && followed(was.categories.as_deref(), now.categories.as_deref())
                    && followed(Some(&was.values), Some(&now.values))
                    && (&was.name, &was.cache) == (&now.name, &now.cache)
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
                && r.title == self.title
                && r.cat_title == self.cat_title
                && r.val_title == self.val_title
                && r.legend == self.legend
                && r.series == self.series
        })
    }

    /// Its series' references, and its part's.
    pub fn refs(&self) -> impl Iterator<Item = &str> {
        let part = self.source.iter().flat_map(|s| s.refs.iter().map(|(_, now)| now.as_str()));
        self.series.iter().flat_map(|s| [s.name_ref.as_deref(), s.categories.as_deref(), Some(s.values.as_str())]).flatten().chain(part)
    }

    pub fn refs_mut(&mut self) -> impl Iterator<Item = &mut String> {
        let part = self.source.iter_mut().flat_map(|s| s.refs.iter_mut().map(|(_, now)| now));
        self.series.iter_mut().flat_map(|s| [s.name_ref.as_mut(), s.categories.as_mut(), Some(&mut s.values)]).flatten().chain(part)
    }

    /// Whether it's exactly as read.
    pub fn untouched(&self) -> bool {
        self.content_untouched() && self.source.as_ref().is_some_and(|s| s.read_as.anchor == self.anchor)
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

/// Points a reference to sheet `old` at the sheet's new name.
pub fn rename_in_ref(f: &str, old: &str, new: &str) -> String {
    match parse_ref(f) {
        Some((sheet, _)) if sheet.eq_ignore_ascii_case(old) => {
            let bang = f.rfind('!').unwrap();
            format!("{}{}", quote_sheet(new), &f[bang..])
        }
        _ => f.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references() {
        assert_eq!(parse_ref("Sheet1!$B$2:$B$5"), Some(("Sheet1".into(), Range::parse("B2:B5").unwrap())));
        assert_eq!(parse_ref("'It''s'!A1"), Some(("It's".into(), Range::parse("A1").unwrap())));
        assert_eq!(make_ref("My data", Range::parse("A2:A9").unwrap()), "'My data'!$A$2:$A$9");
        assert_eq!(make_ref("Sheet1", Range::parse("C3").unwrap()), "Sheet1!$C$3");
        assert_eq!(quote_sheet("A1"), "'A1'");
        assert_eq!(quote_sheet("٣ Data"), "'٣ Data'");
        assert_eq!(quote_sheet("٣Data"), "'٣Data'");
        assert_eq!(rename_in_ref("Sheet1!$A$1:$A$3", "sheet1", "Q 3"), "'Q 3'!$A$1:$A$3");
        assert_eq!(rename_in_ref("Other!$A$1", "Sheet1", "X"), "Other!$A$1");
    }
}
