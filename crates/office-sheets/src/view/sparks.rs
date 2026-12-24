//! Sparklines, the small charts Excel draws in cells. They're only in the 2010 extension list
//! (`x14:sparklineGroups`), where [`super::commands`] moves and renames their references with the
//! rules'. Writan draws them and keeps them, but doesn't make them.

use std::cell::Cell;
use std::fmt::Write;

use office_core::formats::xlsx::read_color;
use office_core::model::{CellRef, Document, Range, Sheet, Value};
use office_core::units::parse_bool;
use office_core::xml::{ns, Element};
use office_engine::display::{r, Item};

use super::{filter, Grid};
use crate::conditional::sheets;
use crate::formula::{self, Expr, Reference};

/// As many cells as a chart reads of a reference.
const MAX_POINTS: usize = 100_000;
/// With more than twice as many points, a sparkline draws two for each of this many parts.
const MAX_DRAWN: usize = 1000;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Line,
    Column,
    WinLoss,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Blanks {
    Gap,
    Zero,
    Span,
}

/// Where the lowest or highest value of a sparkline's axis comes from.
#[derive(Clone, Copy, Debug)]
enum Limit {
    Own,
    Group,
    Fixed(f64),
}

/// Sparklines that look the same, as the file groups them.
#[derive(Clone, Debug)]
pub(super) struct Sparks {
    kind: Kind,
    /// Pixels.
    line: f64,
    blanks: Blanks,
    show_hidden: bool,
    rtl: bool,
    limits: [Limit; 2],
    color: String,
    axis: Option<String>,
    high: Option<String>,
    low: Option<String>,
    first: Option<String>,
    last: Option<String>,
    negative: Option<String>,
    markers: Option<String>,
    dates: Option<String>,
    /// The cells they're in, and what each shows.
    cells: Vec<(CellRef, String)>,
    /// The lowest and highest value of them all, as of a revision of the workbook.
    range: Cell<Option<(u64, (f64, f64))>>,
}

/// A value, where it is along the sparkline, and whether a line runs to it from the one before.
struct Point {
    at: f64,
    v: f64,
    joined: bool,
}

pub(super) fn read(doc: &Document, s: &Sheet) -> Vec<Sparks> {
    let lists = s.origin.get().and_then(|root| root.child(ns::X, "extLst")).into_iter().flat_map(Element::elements);
    let groups = lists.flat_map(Element::elements).filter(|e| e.local == "sparklineGroups").flat_map(Element::elements);
    groups.filter(|e| e.local == "sparklineGroup").map(|g| read_group(doc, g)).collect()
}

fn read_group(doc: &Document, g: &Element) -> Sparks {
    let child = |el: &Element, name: &str| el.elements().find(|e| e.local == name).map(Element::text);
    let on = |k: &str| g.attr(k).and_then(parse_bool).unwrap_or(false);
    let number = |k: &str| g.attr(k).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite());
    let color = |k: &str| {
        let c = read_color(g.elements().find(|e| e.local == k)?)?;
        Some(c.resolve(&|n| doc.theme.as_ref()?.scheme_color(n)).css())
    };
    let series = color("colorSeries").unwrap_or_else(|| "#376092".into());
    let mark = |show: &str, k: &str| on(show).then(|| color(k).unwrap_or_else(|| series.clone()));
    let limit = |kind: &str, value: &str| match g.attr(kind) {
        Some("group") => Limit::Group,
        Some("custom") => number(value).map_or(Limit::Own, Limit::Fixed),
        _ => Limit::Own,
    };
    let sparklines = g.elements().filter(|e| e.local == "sparklines").flat_map(Element::elements);
    Sparks {
        kind: match g.attr("type") {
            Some("column") => Kind::Column,
            Some("stacked") => Kind::WinLoss,
            _ => Kind::Line,
        },
        line: number("lineWeight").unwrap_or(0.75).clamp(0.25, 100.0) * 96.0 / 72.0,
        blanks: match g.attr("displayEmptyCellsAs") {
            Some("gap") => Blanks::Gap,
            Some("span") => Blanks::Span,
            _ => Blanks::Zero,
        },
        show_hidden: on("displayHidden"),
        rtl: on("rightToLeft"),
        limits: [limit("minAxisType", "manualMin"), limit("maxAxisType", "manualMax")],
        axis: on("displayXAxis").then(|| color("colorAxis").unwrap_or_else(|| "#000000".into())),
        high: mark("high", "colorHigh"),
        low: mark("low", "colorLow"),
        first: mark("first", "colorFirst"),
        last: mark("last", "colorLast"),
        negative: mark("negative", "colorNegative"),
        markers: mark("markers", "colorMarkers"),
        dates: if on("dateAxis") { child(g, "f") } else { None },
        cells: sparklines.filter_map(|e| Some((Range::parse(child(e, "sqref")?.trim())?.start, child(e, "f")?))).collect(),
        range: Cell::new(None),
        color: series,
    }
}

/// The sheet and cells a sparkline's reference names, which can be a defined name's.
fn resolve<'a>(doc: &'a Document, home: usize, f: &str) -> Option<(&'a Sheet, Range)> {
    let mut expr = formula::parse(f).ok()?;
    if let Expr::Name(on, name) = &expr {
        let home = match on {
            Some(on) => sheets(doc).iter().position(|s| s.name.eq_ignore_ascii_case(on))?,
            None => home,
        };
        let names = crate::names(doc);
        expr = formula::parse(&names[crate::find_name(names, Some(home), name)?].formula).ok()?;
    }
    let Expr::Ref(Reference { sheet, start, end }) = &expr else { return None };
    let s = match sheet {
        Some(name) => sheets(doc).iter().find(|s| s.name.eq_ignore_ascii_case(name))?,
        None => sheets(doc).get(home)?,
    };
    let end = end.as_ref().unwrap_or(start);
    let span = |a: Option<u32>, b: Option<u32>, max: u32| {
        let (a, b) = (a.unwrap_or(0).min(max - 1), b.unwrap_or(max - 1).min(max - 1));
        (a.min(b), a.max(b))
    };
    let (rows, cols) = (span(start.row, end.row, crate::MAX_ROWS), span(start.col, end.col, crate::MAX_COLS));
    Some((s, Range { start: CellRef::new(rows.0, cols.0), end: CellRef::new(rows.1, cols.1) }))
}

/// What's in the cells `f` names, in order: `None` for a blank one, and NaN for an error, which is
/// left out without a gap. Text counts as 0, as in Excel.
fn values(doc: &Document, home: usize, f: &str, show_hidden: bool) -> Option<Vec<Option<f64>>> {
    let (s, range) = resolve(doc, home, f)?;
    let hidden_cols: Vec<(u32, u32)> = s
        .origin
        .get()
        .filter(|_| !show_hidden)
        .and_then(|o| o.child(ns::X, "cols"))
        .into_iter()
        .flat_map(|cols| cols.children_named(ns::X, "col"))
        .filter(|c| c.attr("hidden").and_then(parse_bool).unwrap_or(false))
        .filter_map(|c| Some((c.attr("min")?.parse::<u32>().ok()?.checked_sub(1)?, c.attr("max")?.parse::<u32>().ok()?.checked_sub(1)?)))
        .collect();
    let (c0, c1) = (range.start.col, range.end.col);
    let cols: Vec<u32> = (c0..=c1).filter(|c| !hidden_cols.iter().any(|h| (h.0..=h.1).contains(c))).collect();
    let from = s.rows.partition_point(|row| row.index < range.start.row);
    let mut out: Vec<Option<f64>> = Vec::new();
    let mut hidden = 0;
    for row in s.rows[from..].iter().take_while(|row| row.index <= range.end.row) {
        if !show_hidden && filter::is_hidden(row) {
            hidden += 1;
            continue;
        }
        let start = ((row.index - range.start.row - hidden) as usize).saturating_mul(cols.len());
        for c in &row.cells {
            let Ok(i) = cols.binary_search(&c.col) else { continue };
            let v = match &c.value {
                Value::Empty => continue,
                Value::Number(n) if n.is_finite() => *n,
                Value::Number(_) | Value::Error(_) => f64::NAN,
                _ => 0.0,
            };
            if start >= MAX_POINTS - i.min(MAX_POINTS) {
                return Some(out);
            }
            out.resize(out.len().max(start + i + 1), None);
            out[start + i] = Some(v);
        }
    }
    // Blank cells at the end keep their room, but not a whole column's.
    if range.rows() <= 10_000 && range.cols() <= 1_000 {
        let rows = (range.rows() as usize).saturating_sub(hidden as usize);
        out.resize(out.len().max((rows * cols.len()).min(MAX_POINTS)), None);
    }
    Some(out)
}

fn low_high(values: impl Iterator<Item = f64>) -> (f64, f64) {
    values.fold((f64::INFINITY, f64::NEG_INFINITY), |a, v| (a.0.min(v), a.1.max(v)))
}

impl Sparks {
    /// The cells they're in.
    pub fn cells(&self) -> impl Iterator<Item = CellRef> + '_ {
        self.cells.iter().map(|c| c.0)
    }

    /// The points of the sparkline that shows `f`, and how many it has room for.
    fn points(&self, doc: &Document, home: usize, f: &str) -> (Vec<Point>, f64) {
        let values = values(doc, home, f, self.show_hidden).unwrap_or_default();
        let dates = self.dates.as_deref().and_then(|f| self::values(doc, home, f, self.show_hidden));
        let mut room = values.len() as f64;
        let mut cells: Vec<(f64, Option<f64>)> = values.into_iter().enumerate().map(|(i, v)| (i as f64, v)).collect();
        if let Some(dates) = dates {
            let date = |i: f64| dates.get(i as usize).copied().flatten().filter(|d| !d.is_nan());
            cells = cells.into_iter().filter_map(|(i, v)| Some((date(i)?, v))).collect();
            cells.sort_by(|a, b| a.0.total_cmp(&b.0));
            let first = cells.first().map_or(0.0, |c| c.0);
            let step = cells.windows(2).map(|w| w[1].0 - w[0].0).filter(|d| *d > 0.0).fold(f64::INFINITY, f64::min);
            for c in &mut cells {
                c.0 = if step.is_finite() { (c.0 - first) / step } else { 0.0 };
            }
            room = cells.last().map_or(0.0, |c| c.0) + 1.0;
        }
        let mut out: Vec<Point> = Vec::new();
        let mut joined = false;
        for (at, v) in cells {
            let v = match v {
                Some(v) if v.is_nan() => continue,
                Some(v) => v,
                None if self.blanks == Blanks::Zero => 0.0,
                None => {
                    joined &= self.blanks == Blanks::Span;
                    continue;
                }
            };
            out.push(Point { at, v, joined });
            joined = true;
        }
        if self.rtl {
            for p in &mut out {
                p.at = room - 1.0 - p.at;
            }
        }
        (out, room)
    }

    /// The lowest and highest value in the whole group.
    fn group_range(&self, doc: &Document, home: usize, revision: u64) -> (f64, f64) {
        if let Some((_, range)) = self.range.get().filter(|(at, _)| *at == revision) {
            return range;
        }
        let ranges = self.cells.iter().map(|(_, f)| low_high(self.points(doc, home, f).0.iter().map(|p| p.v)));
        let range = ranges.fold((f64::INFINITY, f64::NEG_INFINITY), |a, b| (a.0.min(b.0), a.1.max(b.1)));
        self.range.set(Some((revision, range)));
        range
    }

    /// The color of a point that's marked, if it is.
    fn mark(&self, i: usize, points: &[Point], (low, high): (f64, f64)) -> Option<&str> {
        let v = points[i].v;
        let marks = [
            (&self.first, i == 0),
            (&self.last, i + 1 == points.len()),
            (&self.high, v == high),
            (&self.low, v == low),
            (&self.negative, v < 0.0),
        ];
        marks.into_iter().find_map(|(color, on)| color.as_deref().filter(|_| on))
    }

    /// Draws the sparkline that shows `f` in a cell `w` by `h`.
    fn draw(&self, doc: &Document, home: usize, revision: u64, f: &str, (w, h): (f64, f64)) -> Vec<Item> {
        if w <= 0.0 || h <= 0.0 {
            return Vec::new();
        }
        let (points, room) = self.points(doc, home, f);
        if points.is_empty() || !room.is_finite() {
            return Vec::new();
        }
        let own = low_high(points.iter().map(|p| p.v));
        let group = if self.limits.iter().any(|l| matches!(l, Limit::Group)) { self.group_range(doc, home, revision) } else { own };
        let limit = |l: Limit, own: f64, group: f64| match l {
            Limit::Own => own,
            Limit::Group => group,
            Limit::Fixed(v) => v,
        };
        let (mut lo, mut hi) = (limit(self.limits[0], own.0, group.0), limit(self.limits[1], own.1, group.1));
        if self.kind == Kind::WinLoss {
            (lo, hi) = (-1.0, 1.0);
        } else if self.kind == Kind::Column && lo >= hi {
            // All alike: whole columns.
            (lo, hi) = (lo.min(0.0), hi.max(0.0));
        }
        let points = thin(points);
        let marked = [&self.first, &self.last, &self.high, &self.low, &self.negative, &self.markers].iter().any(|m| m.is_some());
        let dot = self.line + 1.0;
        let pad = match self.kind {
            Kind::Line if marked => 2.0 + dot,
            Kind::Line => 2.0 + self.line / 2.0,
            _ => 2.0,
        };
        let (iw, ih) = (w - 2.0 * pad, h - 2.0 * pad);
        // Values too far apart to measure would put NaN in the outline.
        if iw <= 0.0 || ih <= 0.0 || !(hi - lo).is_finite() {
            return Vec::new();
        }
        let y = |v: f64| {
            let share = if hi > lo { (v - lo) / (hi - lo) } else { 0.5 };
            // Past a limit someone set, but not so far that it can't be drawn.
            pad + ih * (1.0 - share.clamp(-100.0, 100.0))
        };
        let path = |d: String, fill: Option<&str>, stroke: Option<&str>, sw: f64| Item::Path {
            x: 0.0,
            y: 0.0,
            d,
            fill: fill.map(Into::into),
            stroke: stroke.map(Into::into),
            sw: r(sw),
            dash: "solid",
            // On a dark page they turn light, as lines do.
            ink: fill.is_some(),
        };
        // One path for each color, as there can be hundreds of points.
        let mut shapes: Vec<(&str, String)> = Vec::new();
        let mut line = String::new();
        if self.kind == Kind::Line {
            let x = |p: &Point| pad + if room > 1.0 { iw * (p.at / (room - 1.0)) } else { iw / 2.0 };
            for (i, p) in points.iter().enumerate() {
                let _ = write!(line, "{}{} {}", if p.joined && i > 0 { 'L' } else { 'M' }, r(x(p)), r(y(p.v)));
                if let Some(color) = self.mark(i, &points, own).or(self.markers.as_deref()) {
                    let d = shape(&mut shapes, color);
                    let _ = write!(d, "M{} {}a{2} {2} 0 1 0 {3} 0a{2} {2} 0 1 0 -{3} 0Z", r(x(p) - dot), r(y(p.v)), r(dot), r(2.0 * dot));
                }
            }
        } else {
            let slot = iw / room;
            let zero = y(0.0f64.clamp(lo.min(hi), hi.max(lo)));
            // On the other side of zero from limits someone set, nothing shows.
            let shows = |v: f64| if v < 0.0 { lo < 0.0 } else { v > 0.0 && hi > 0.0 };
            for (i, p) in points.iter().enumerate().filter(|(_, p)| shows(p.v)) {
                let v = if self.kind == Kind::WinLoss { p.v.signum() } else { p.v.clamp(lo.min(hi), hi.max(lo)) };
                let (top, bottom) = if v < 0.0 { (zero, y(v).max(zero + 1.0)) } else { (y(v).min(zero - 1.0), zero) };
                let left = pad + slot * (p.at + 0.125);
                let d = shape(&mut shapes, self.mark(i, &points, own).unwrap_or(&self.color));
                let _ = write!(d, "M{} {}H{}V{}H{0}Z", r(left), r(top), r(left + slot * 0.75), r(bottom));
            }
        }
        let mut items = Vec::new();
        if !line.is_empty() {
            items.push(path(line, None, Some(&self.color), self.line));
        }
        items.extend(shapes.into_iter().map(|(color, d)| path(d, Some(color), None, 0.0)));
        if let Some(color) = self.axis.as_deref().filter(|_| lo <= 0.0 && hi >= 0.0) {
            items.push(path(format!("M{} {}H{}", r(pad), r(y(0.0)), r(pad + iw)), None, Some(color), 1.0));
        }
        items
    }
}

fn shape<'a, 'b>(shapes: &'b mut Vec<(&'a str, String)>, color: &'a str) -> &'b mut String {
    let i = shapes.iter().position(|s| s.0 == color).unwrap_or_else(|| {
        shapes.push((color, String::new()));
        shapes.len() - 1
    });
    &mut shapes[i].1
}

/// The points that shape a sparkline of thousands: the lowest and highest of each few in a row.
fn thin(points: Vec<Point>) -> Vec<Point> {
    if points.len() <= 2 * MAX_DRAWN {
        return points;
    }
    let (few, end) = (points.len().div_ceil(MAX_DRAWN), points.len() - 1);
    let mut out = Vec::with_capacity(2 * MAX_DRAWN + 4);
    let mut joined = true;
    for (n, chunk) in points.chunks(few).enumerate() {
        let pick = |better: fn(f64, f64) -> bool| (0..chunk.len()).fold(0, |a, b| if better(chunk[b].v, chunk[a].v) { b } else { a });
        let (low, high) = (pick(|a, b| a < b), pick(|a, b| a > b));
        for (i, p) in chunk.iter().enumerate() {
            joined &= p.joined;
            if i == low || i == high || n * few + i == 0 || n * few + i == end {
                out.push(Point { joined, ..*p });
                joined = true;
            }
        }
    }
    out
}

/// Draws the sparklines in rows `rows` and columns `cols` (ends excluded) of sheet `sheet`.
pub(super) fn paint(
    doc: &Document,
    sheet: usize,
    grid: &Grid,
    revision: u64,
    rows: std::ops::Range<u32>,
    cols: std::ops::Range<u32>,
    items: &mut Vec<Item>,
) {
    let shows = |m: &&Range| m.start.row < rows.end && m.end.row >= rows.start && m.start.col < cols.end && m.end.col >= cols.start;
    let merges: Vec<&Range> = sheets(doc).get(sheet).into_iter().flat_map(|s| &s.merges).filter(shows).collect();
    for group in &grid.sparks {
        for (at, f) in &group.cells {
            // One in a merged cell has all of its room, and shows wherever some of the cell does.
            let end = match merges.iter().find(|m| m.start == *at) {
                Some(m) => m.end,
                None if rows.contains(&at.row) && cols.contains(&at.col) => *at,
                None => continue,
            };
            let ((x, right), y) = (grid.across(at.col, end.col + 1), grid.y(at.row));
            let (w, h) = (right - x, grid.y(end.row + 1) - y);
            let drawn = group.draw(doc, sheet, revision, f, (w, h));
            if !drawn.is_empty() {
                items.push(Item::Group {
                    x: r(x),
                    y: r(y),
                    w: r(w),
                    h: r(h),
                    rot: 0.0,
                    fh: false,
                    fv: false,
                    clip: true,
                    id: None,
                    items: drawn,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use office_core::model::Kind;
    use office_core::Compiler;
    use office_engine::measure::FixedMeasurer;

    use super::super::SheetsView;
    use super::*;
    use crate::conditional::tests::{book, n, row, s};

    /// A sheet with `cells`, and a group for each of `groups`: its attributes and what's in it.
    fn view(cells: &str, groups: &[(&str, &str)]) -> SheetsView {
        const X14: &str = r#"xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main" xmlns:xm="http://schemas.microsoft.com/office/excel/2006/main""#;
        let groups: String = groups
            .iter()
            .map(|(attrs, inner)| {
                format!(r#"<x14:sparklineGroup {attrs}>{COLORS}<x14:sparklines>{inner}</x14:sparklines></x14:sparklineGroup>"#)
            })
            .collect();
        let ext = format!(
            r#"<extLst><ext uri="{{05C60535-1F16-4fd2-B633-F4F36F0B64E0}}" {X14}><x14:sparklineGroups>{groups}</x14:sparklineGroups></ext></extLst>"#
        );
        let bytes = Compiler::new().with_layer(crate::Sheets).write(&book(cells, &ext, "", ""), Kind::Sheets).unwrap();
        SheetsView::open(&bytes, "sparks.xlsx").unwrap()
    }

    const COLORS: &str = r##"<x14:colorSeries rgb="FF000001"/><x14:colorNegative rgb="FF000002"/><x14:colorAxis rgb="FF000003"/><x14:colorMarkers rgb="FF000004"/><x14:colorFirst rgb="FF000005"/><x14:colorLast rgb="FF000006"/><x14:colorHigh rgb="FF000007"/><x14:colorLow rgb="FF000008"/>"##;

    fn spark(f: &str, at: &str) -> String {
        format!("<x14:sparkline><xm:f>{f}</xm:f><xm:sqref>{at}</xm:sqref></x14:sparkline>")
    }

    /// Each sparkline drawn: its row, and each path's color and outline.
    fn drawn(v: &mut SheetsView) -> Vec<(u32, Vec<(String, String)>)> {
        let items = v.paint(&mut FixedMeasurer::default(), 0, 0, 20, 0, 20).items;
        let paths = |items: &[Item]| -> Vec<(String, String)> {
            let path = |i: &Item| match i {
                Item::Path { d, fill, stroke, .. } => Some((fill.clone().or(stroke.clone())?, d.clone())),
                _ => None,
            };
            items.iter().filter_map(path).collect()
        };
        items
            .iter()
            .filter_map(|i| match i {
                Item::Group { y, items, .. } if !paths(items).is_empty() => Some(((*y / 20.0) as u32, paths(items))),
                _ => None,
            })
            .collect()
    }

    /// The runs of a line, each as how many points it joins.
    fn runs(d: &str) -> Vec<usize> {
        d.split('M').skip(1).map(|run| run.split('L').count()).collect()
    }

    /// Each column's top and bottom.
    fn bars(d: &str) -> Vec<(f64, f64)> {
        let bar = |b: &str| {
            let (top, rest) = b.split_once(' ')?.1.split_once('H')?;
            Some((top.parse().ok()?, rest.split_once('V')?.1.split_once('H')?.0.parse().ok()?))
        };
        d.split('M').skip(1).filter_map(bar).collect()
    }

    #[test]
    fn blank_cells_errors_and_text_are_drawn_as_excel_does() {
        let cells =
            row(1, &[n("A1", 1.0), n("B1", 3.0), n("D1", 2.0), r#"<c r="E1" t="e"><v>#N/A</v></c>"#.into(), n("F1", 5.0), s("G1", "x")]);
        for (blanks, expect) in [("gap", vec![2, 3]), ("span", vec![5]), ("zero", vec![6])] {
            let mut v = view(&cells, &[(&format!(r#"displayEmptyCellsAs="{blanks}""#), &spark("Data!A1:G1", "H1"))]);
            assert_eq!(runs(&drawn(&mut v)[0].1[0].1), expect, "{blanks}");
        }
    }

    #[test]
    fn columns_rise_and_hang_from_zero_and_follow_edits() {
        let cells = row(1, &[n("A1", 4.0), n("B1", -4.0), n("C1", 2.0)]);
        let mut v = view(&cells, &[(r#"type="column" negative="1" displayXAxis="1""#, &spark("Data!A1:C1", "E1"))]);
        let look = |v: &mut SheetsView| drawn(v).remove(0).1;
        let before = look(&mut v);
        assert_eq!(before.iter().map(|p| p.0.as_str()).collect::<Vec<_>>(), ["#000001", "#000002", "#000003"]);
        assert_eq!((bars(&before[0].1), bars(&before[1].1)), (vec![(2.0, 10.0), (6.0, 10.0)], vec![(10.0, 18.0)]));
        v.set_input(0, CellRef::new(0, 1), "4");
        let after = look(&mut v);
        assert!(after.iter().all(|p| p.0 != "#000002") && bars(&after[0].1).len() == 3, "{after:?}");
    }

    #[test]
    fn a_date_axis_joins_dates_in_order_however_theyre_listed() {
        let cells = row(1, &[n("A1", 1.0), n("B1", 3.0), n("C1", 2.0)]) + &row(2, &[n("A2", 45004.0), n("B2", 45002.0), n("C2", 45001.0)]);
        let mut v = view(&cells, &[(r#"dateAxis="1"><xm:f>Data!A2:C2</xm:f"#, &spark("Data!A1:C1", "E1"))]);
        assert_eq!(runs(&drawn(&mut v)[0].1[0].1), [3]);
    }

    #[test]
    fn names_on_a_sheet_give_the_cells_and_the_dates() {
        let cells = row(1, &[n("A1", 1.0), n("B1", 3.0), n("C1", 2.0)]) + &row(2, &[n("A2", 45004.0), n("B2", 45002.0)]);
        let mut v = view(&cells, &[(r#"dateAxis="1"><xm:f>Data!Days</xm:f"#, &spark("Data!Sales", "E1"))]);
        assert!(drawn(&mut v).is_empty());
        let name =
            |name: &str, sheet, formula: &str| crate::DefinedName { name: name.into(), sheet, formula: formula.into(), hidden: false };
        crate::excel_mut(&mut v.doc).names = vec![name("Sales", Some(0), "Data!$A$1:$C$1"), name("Days", None, "Data!$A$2:$C$2")];
        v.changed(None);
        // The one without a date is left out.
        assert_eq!(runs(&drawn(&mut v)[0].1[0].1), [2]);
    }

    #[test]
    fn marks_sit_on_the_line() {
        let cells = row(1, &[n("A1", 1.0), n("B1", 3.0), n("C1", 2.0)]);
        let mut v = view(&cells, &[(r#"high="1" low="1""#, &spark("Data!A1:C1", "E1"))]);
        let paths = drawn(&mut v).remove(0).1;
        assert_eq!(paths.iter().map(|p| p.0.as_str()).collect::<Vec<_>>(), ["#000001", "#000008", "#000007"]);
        assert_eq!(paths[0].1, "M4 16L32 4L60 10");
        assert!(paths[1].1.starts_with("M2 16a2 2 ") && paths[2].1.starts_with("M30 4a2 2 "), "{paths:?}");
    }

    #[test]
    fn columns_stay_inside_limits_someone_set() {
        let cells = row(1, &[n("A1", -5.0), n("B1", 5.0), n("C1", 50.0)]);
        let limits = r#"type="column" minAxisType="custom" manualMin="0" maxAxisType="custom" manualMax="10""#;
        let mut v = view(&cells, &[(limits, &spark("Data!A1:C1", "E1"))]);
        assert_eq!(bars(&drawn(&mut v)[0].1[0].1), [(10.0, 18.0), (2.0, 18.0)]);
    }

    #[test]
    fn a_groups_axis_follows_an_edit_to_any_of_it() {
        let cells = row(1, &[n("A1", 1.0), n("B1", 2.0)]) + &row(2, &[n("A2", 0.0), n("B2", 4.0)]);
        let two = spark("Data!A1:B1", "D1") + &spark("Data!A2:B2", "D2");
        let mut v = view(&cells, &[(r#"type="column" minAxisType="group" maxAxisType="group""#, &two)]);
        let first = |v: &mut SheetsView| bars(&drawn(v)[0].1[0].1);
        assert_eq!(first(&mut v), [(14.0, 18.0), (10.0, 18.0)]);
        v.set_input(0, CellRef::new(1, 1), "=4*2");
        assert_eq!(first(&mut v), [(16.0, 18.0), (14.0, 18.0)]);
    }

    #[test]
    fn hidden_cells_are_left_out_unless_the_file_shows_them() {
        let cells = row(1, &[n("A1", 1.0)]) + r#"<row r="2" hidden="1"><c r="A2"><v>9</v></c></row>"# + &row(3, &[n("A3", 2.0)]);
        for (attrs, expect) in [("", 2), (r#"displayHidden="1""#, 3)] {
            let mut v = view(&cells, &[(attrs, &spark("Data!$A:$A", "C1"))]);
            assert_eq!(runs(&drawn(&mut v)[0].1[0].1), [expect]);
        }
    }

    #[test]
    fn thousands_of_points_keep_their_peaks_and_ends() {
        let points = (0..50_000).map(|i| Point { at: i as f64, v: if i == 31_234 { 99.0 } else { (i % 7) as f64 }, joined: i > 0 });
        let thinned = thin(points.collect());
        assert!(thinned.len() <= 2 * MAX_DRAWN + 2 && thinned.iter().any(|p| p.v == 99.0));
        assert_eq!((thinned[0].at, thinned.last().unwrap().at), (0.0, 49_999.0));
        assert!(thinned.iter().skip(1).all(|p| p.joined));
    }

    /// Excel says a file with an empty group is damaged.
    #[test]
    fn deleting_rows_moves_sparklines_and_leaves_no_empty_group() {
        let cells = row(1, &[n("A1", 1.0), n("B1", 2.0)]) + &row(3, &[n("A3", 3.0), n("B3", 4.0)]);
        let mut v = view(&cells, &[("", &spark("Data!A1:B1", "D1")), ("", &spark("Data!A3:B3", "D3"))]);
        let sheet = |v: &mut SheetsView| {
            let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
            String::from_utf8(pkg.part("xl/worksheets/sheet1.xml").unwrap().to_vec()).unwrap()
        };
        v.shift_rows(0, 0, -1);
        assert_eq!(drawn(&mut v).iter().map(|d| d.0).collect::<Vec<_>>(), [1]);
        let xml = sheet(&mut v);
        assert!(xml.contains("<xm:f>Data!A2:B2</xm:f><xm:sqref>D2</xm:sqref>"), "{xml}");
        assert_eq!(xml.matches("<x14:sparklineGroup>").count() + xml.matches("<x14:sparklineGroup ").count(), 1, "{xml}");
        v.shift_rows(0, 1, -1);
        assert!(drawn(&mut v).is_empty() && !sheet(&mut v).contains("extLst"));
        v.undo();
        assert_eq!(drawn(&mut v).len(), 1);
    }
}
