//! Charts: reading a sheet's drawing and its chart parts into [`Chart`]s, and writing them back.
//!
//! A chart that's as it was read keeps its part, byte for byte, and its anchor in the drawing;
//! one that only moved gets a new anchor. One with another title, axis title, legend, color, trendline
//! or error bars has only those changed in its part, and one with another kind or series has its plots
//! made again and keeps what fits of the rest (`chart_plots.rs`). A new chart is written with Excel's
//! defaults. Pictures and shapes are in the same drawing, which is put together here (`shapes.rs`).

use std::collections::{HashMap, HashSet};

use super::chart_look::{read_look, strokes};
use super::chart_plots::{self, grouping_code, BEFORE_TRENDS};
use super::shapes::{self, Child};
use super::{drawings, frames};
use crate::drawing::{alt, AltText, Fill, Xfrm};
use crate::formats::common::{rel_attr, Out, PartCtx, PartRels};
use crate::model::{
    format_number, make_ref, parse_ref, ref_numbers, ref_texts, AnchorPoint, CellRef, Chart, ChartAnchor, ChartGrouping, ChartKind,
    ChartLook, ChartSeries, ChartSource, ChartVariant, Ink, LegendPosition, Range, SeriesLook, SeriesPlot, Sheet, SheetPicture,
};
use crate::opc::{rels::kind, Package};
use crate::xml::{ns, Element, Node, XmlDoc};
use crate::Result;

pub const DRAWING_TYPE: &str = "application/vnd.openxmlformats-officedocument.drawing+xml";
pub const CHART_TYPE: &str = "application/vnd.openxmlformats-officedocument.drawingml.chart+xml";
const CHART_REL: &str = "chart";
const CHART_URI: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";

// ---- reading ----

/// The charts in a worksheet's drawing, back to front.
pub(super) fn read_charts(pkg: &Package, sheet_part: &str) -> Result<Vec<Chart>> {
    let mut out = Vec::new();
    for (_, drawing) in pkg.related(sheet_part, kind::DRAWING)? {
        if !pkg.has(&drawing) {
            continue;
        }
        let Ok(doc) = pkg.xml(&drawing) else { continue };
        let rels = PartRels::new(pkg, &drawing)?;
        for anchor in doc.root.elements() {
            let Some(at) = read_anchor(anchor) else { continue };
            for Shown { part, within, alt, .. } in charts_in(anchor, &rels) {
                let Ok(xml) = pkg.xml(&part) else { continue };
                let Some(mut chart) = read_chart(&xml.root) else { continue };
                chart_plots::read_plots(&xml.root, &mut chart);
                chart.anchor = at;
                chart.alt = alt;
                chart.pivot = xml.root.child(ns::C, "pivotSource").and_then(|p| pivot_cell(pkg, &p.child(ns::C, "name")?.text()));
                chart.source = Some(ChartSource {
                    drawing: drawing.clone(),
                    part,
                    read_as: Box::new(chart.clone()),
                    refs: part_refs(&xml.root),
                    within,
                });
                out.push(chart);
            }
        }
    }
    Ok(out)
}

/// The first cell of the PivotTable a PivotChart names, `[Book1.xlsx]Sheet2!PivotTable1`.
fn pivot_cell(pkg: &Package, named: &str) -> Option<String> {
    let (sheet, table) = named.rsplit_once('!')?;
    let sheet = sheet.trim_matches('\'').rsplit(']').next()?.replace("''", "'");
    let main = pkg.main_part().ok()?;
    let book = pkg.xml_shared(&main).ok()?;
    let entry = book.root.child(ns::X, "sheets")?.elements().find(|s| s.attr("name").is_some_and(|n| n.eq_ignore_ascii_case(&sheet)))?;
    let part = pkg.target(&main, pkg.rels(&main).ok()?.get(rel_attr(entry, "id")?)?)?;
    let start = pivots_on(pkg, &part).into_iter().find(|(name, _)| name.eq_ignore_ascii_case(table))?.1;
    Some(make_ref(&sheet, Range { start, end: start }))
}

/// The PivotTables of a sheet's part: the name of each and its first cell.
fn pivots_on(pkg: &Package, sheet_part: &str) -> Vec<(String, CellRef)> {
    let one = |part: String| {
        let xml = pkg.xml_shared(&part).ok()?;
        let at = Range::parse(xml.root.child(ns::X, "location")?.attr("ref")?)?;
        Some((super::props::unescape(xml.root.attr("name")?), at.start))
    };
    pkg.related(sheet_part, "pivotTable").unwrap_or_default().into_iter().filter_map(|(_, p)| one(p)).collect()
}

/// What a PivotChart calls the PivotTable it plots now.
fn pivot_source(pkg: &Package, sheets: &[Sheet], chart: &Chart) -> Option<Element> {
    let (sheet, at) = parse_ref(chart.pivot.as_deref()?)?;
    let part = sheets.iter().find(|s| s.name.eq_ignore_ascii_case(&sheet))?.part.as_deref()?;
    let name = pivots_on(pkg, part).into_iter().find(|p| p.1 == at.start)?.0;
    let named = c("name").with_text(format!("[Workbook.xlsx]{sheet}!{name}"));
    Some(c("pivotSource").with_child(named).with_child(cv("fmtId", "0")))
}

/// Puts what a PivotChart plots in its part, or takes that out.
fn set_pivot_source(root: &mut Element, new: Option<Element>) {
    let was = root.child(ns::C, "pivotSource").cloned();
    root.remove_children(ns::C, "pivotSource");
    let Some(mut new) = new else { return };
    if let Some(was) = was {
        // The number of its formats is its own.
        new.children =
            new.elements().map(|e| Node::Element(was.child(ns::C, &e.local).filter(|_| e.local == "fmtId").unwrap_or(e).clone())).collect();
    }
    let at = insert_after(root, &["date1904", "lang", "roundedCorners", "AlternateContent", "style", "clrMapOvr"]);
    let at =
        at.max(root.children.iter().rposition(|n| matches!(n, Node::Element(e) if e.is(ns::MC, "AlternateContent"))).map_or(0, |i| i + 1));
    root.children.insert(at, Node::Element(new));
}

/// Gives a PivotChart's part the series it has now. Those that stay keep how they look, and new ones look like
/// the last, in a color of their own.
fn set_series(root: &mut Element, chart: &Chart, sheets: Option<&[Sheet]>) {
    let made = new_space(chart, sheets);
    let new = made.path(ns::C, &["chart", "plotArea"]).map(series_in).unwrap_or_default();
    let Some(plot) = root.child_mut(ns::C, "chart").and_then(|c| c.child_mut(ns::C, "plotArea")) else { return };
    // Which group each is in, in the order they're read.
    let groups = |e: &Element| e.in_ns(ns::C) && e.local.ends_with("Chart");
    let there: Vec<(usize, Element)> = series_in(plot).into_iter().map(|(g, s)| (g, s.clone())).collect();
    let next = there.iter().filter_map(|s| val(&s.1, "idx")?.parse::<u32>().ok()).max().map_or(0, |n| n + 1);
    let last = there.last().cloned();
    let mut out: Vec<Vec<Node>> = vec![Vec::new(); plot.elements().filter(|e| groups(e)).count()];
    for (i, (_, new)) in new.into_iter().enumerate() {
        let (group, mut ser) = match (there.get(i), &last) {
            (Some((g, s)), _) => (*g, s.clone()),
            (None, Some((g, like))) => {
                let mut s = like.clone();
                for own in ["spPr", "dPt", "trendline", "errBars"] {
                    s.remove_children(ns::C, own);
                }
                for (own, before) in [("spPr", &["idx", "order", "tx"][..]), ("trendline", BEFORE_TRENDS), ("errBars", BEFORE_TRENDS)] {
                    let made: Vec<Node> = new.children_named(ns::C, own).cloned().map(Node::Element).collect();
                    let at = insert_after(&s, before).max(insert_after(&s, &["trendline"]));
                    s.children.splice(at..at, made);
                }
                let number = next + (i - there.len()) as u32;
                for (k, v) in [("idx", number), ("order", i as u32)] {
                    if let Some(e) = s.child_mut(ns::C, k) {
                        e.set_attr("", "val", v.to_string());
                    }
                }
                (*g, s)
            }
            (None, None) => (0, new.clone()),
        };
        for (part, before) in [
            ("tx", &["idx", "order"][..]),
            (
                "cat",
                &[
                    "idx",
                    "order",
                    "tx",
                    "spPr",
                    "invertIfNegative",
                    "pictureOptions",
                    "explosion",
                    "marker",
                    "dPt",
                    "dLbls",
                    "trendline",
                    "errBars",
                ],
            ),
            (
                "val",
                &[
                    "idx",
                    "order",
                    "tx",
                    "spPr",
                    "invertIfNegative",
                    "pictureOptions",
                    "explosion",
                    "marker",
                    "dPt",
                    "dLbls",
                    "trendline",
                    "errBars",
                    "cat",
                ],
            ),
        ] {
            ser.remove_children(ns::C, part);
            if let Some(e) = new.child(ns::C, part) {
                let at = insert_after(&ser, before);
                ser.children.insert(at, Node::Element(e.clone()));
            }
        }
        if let Some(list) = out.get_mut(group) {
            list.push(Node::Element(ser));
        }
    }
    for (group, series) in plot.elements_mut().filter(|e| groups(e)).zip(out) {
        let at = group.children.iter().position(|n| matches!(n, Node::Element(e) if e.is(ns::C, "ser")));
        group.children.retain(|n| !matches!(n, Node::Element(e) if e.is(ns::C, "ser")));
        let at = at.unwrap_or_else(|| insert_after(group, &["barDir", "grouping", "scatterStyle", "radarStyle", "varyColors"]));
        group.children.splice(at..at, series);
    }
}

/// A chart in a drawing: its part, its place in a group, and what its frame says of it.
pub(super) struct Shown {
    part: String,
    within: Option<[f64; 4]>,
    alt: AltText,
    id: Option<String>,
    number: u32,
}

const CREATION: &str = "http://schemas.microsoft.com/office/drawing/2014/main";
const CREATION_URI: &str = "{FF2B5EF4-FFF2-40B4-BE49-F238E27FC236}";

/// The charts an anchor shows.
pub(super) fn charts_in(anchor: &Element, rels: &PartRels) -> Vec<Shown> {
    fn visit(el: &Element, rels: &PartRels, group: Option<&dyn Fn(Xfrm) -> [f64; 4]>, depth: usize, out: &mut Vec<Shown>) {
        if depth > 32 {
            return;
        }
        for e in el.elements() {
            let place = |x: Option<&Element>| group.and_then(|g| Some(g(Xfrm::parse(x?))).filter(|b| b.iter().all(|v| v.is_finite())));
            if e.is(ns::XDR, "graphicFrame") {
                let part = frame_chart(e).and_then(|id| rels.part(id)).filter(|p| rels.pkg.has(p));
                let props = e.path(ns::XDR, &["nvGraphicFramePr", "cNvPr"]);
                out.extend(part.map(|part| Shown {
                    part,
                    within: place(e.child(ns::XDR, "xfrm")).filter(|b| b[2] > 0.0 && b[3] > 0.0),
                    alt: props.map(AltText::read).unwrap_or_default(),
                    id: props.and_then(|p| p.descendant(CREATION, "creationId")?.attr("id")).map(str::to_string),
                    number: props.and_then(|p| p.attr("id")?.parse().ok()).unwrap_or(0),
                }));
            } else if e.is(ns::XDR, "grpSp") {
                let xfrm = e.path(ns::XDR, &["grpSpPr"]).and_then(|p| p.child(ns::A, "xfrm"));
                let [left, top, width, height] = place(xfrm).unwrap_or([0.0, 0.0, 1.0, 1.0]);
                let (cx, cy, cw, ch) = xfrm
                    .and_then(|x| Xfrm::parse(x).child)
                    .map_or((0.0, 0.0, 1.0, 1.0), |(x, y, w, h)| (x.0 as f64, y.0 as f64, w.0 as f64, h.0 as f64));
                let inner = |x: Xfrm| {
                    let (sx, sy) = (width / cw, height / ch);
                    [left + (x.x.0 as f64 - cx) * sx, top + (x.y.0 as f64 - cy) * sy, x.width.0 as f64 * sx, x.height.0 as f64 * sy]
                };
                visit(e, rels, Some(&inner), depth + 1, out);
            } else {
                visit(e, rels, group, depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    visit(anchor, rels, None, 0, &mut out);
    out
}

/// What links find each chart by: the `creationId` that no other chart gets and it keeps whatever changes, which files
/// from before Excel 2016 and from other apps don't have, and its shape's number, which a new chart can get once it's free.
pub fn known_by(charts: &[Chart], pkg: Option<&Package>) -> Vec<(Option<String>, Option<u32>)> {
    let mut drawings: HashMap<&str, Vec<Shown>> = HashMap::new();
    let read = |drawing: &str| {
        let (pkg, xml) = pkg.and_then(|p| Some((p, p.xml_shared(drawing).ok()?)))?;
        let rels = PartRels::new(pkg, drawing).ok()?;
        Some(xml.root.elements().flat_map(|a| charts_in(a, &rels)).collect())
    };
    let known = charts.iter().enumerate().map(|(i, c)| {
        let Some(source) = &c.source else { return (c.id.clone(), None) };
        let shown = drawings.entry(&source.drawing).or_insert_with(|| read(&source.drawing).unwrap_or_default());
        // Frames that share a part are in the order of their charts, while they all have one.
        let frames: Vec<_> = shown.iter().filter(|s| s.part == source.part).collect();
        let shares = |c: &&Chart| c.source.as_ref().is_some_and(|s| (&s.drawing, &s.part) == (&source.drawing, &source.part));
        let all = charts.iter().filter(shares).count() == frames.len();
        let frame = frames.get(charts[..i].iter().filter(shares).count()).filter(|_| all);
        (frame.and_then(|s| s.id.clone()), frame.map(|s| s.number).filter(|n| *n > 0))
    });
    known.collect()
}

/// The relationship of the chart a frame shows.
fn frame_chart(frame: &Element) -> Option<&str> {
    rel_attr(frame.descendant(ns::C, "chart")?, "id")
}

/// The non-visual properties of the frame whose chart's relationship `is` the one looked for.
fn frame_props<'a>(el: &'a mut Element, is: &dyn Fn(&str) -> bool) -> Option<&'a mut Element> {
    if el.is(ns::XDR, "graphicFrame") {
        frame_chart(el).filter(|id| is(id))?;
        return el.child_mut(ns::XDR, "nvGraphicFramePr")?.child_mut(ns::XDR, "cNvPr");
    }
    el.elements_mut().find_map(|e| frame_props(e, is))
}

/// Takes the frames of the charts with these relationships out of an anchor, wherever they're
/// grouped. Says whether it still shows anything.
fn remove_frames(el: &mut Element, gone: &[String]) -> bool {
    let mut any = false;
    el.children.retain_mut(|n| {
        let Node::Element(e) = n else { return true };
        if e.is(ns::XDR, "graphicFrame") {
            let stays = !frame_chart(e).is_some_and(|id| gone.iter().any(|g| g == id));
            any |= stays;
            return stays;
        }
        if e.is(ns::XDR, "grpSp") || !e.in_ns(ns::XDR) {
            let shows = remove_frames(e, gone);
            any |= shows;
            return shows || !e.is(ns::XDR, "grpSp");
        }
        any |= matches!(e.local.as_str(), "sp" | "cxnSp" | "pic" | "contentPart");
        true
    });
    any
}

fn read_point(el: &Element) -> AnchorPoint {
    let n = |local: &str| el.child(ns::XDR, local).map(|e| e.text().trim().parse::<i64>().unwrap_or(0)).unwrap_or(0);
    AnchorPoint { col: n("col").max(0) as u32, col_off: n("colOff"), row: n("row").max(0) as u32, row_off: n("rowOff") }
}

fn read_ext(el: &Element) -> Option<(i64, i64)> {
    let e = el.child(ns::XDR, "ext")?;
    Some((e.attr("cx")?.parse().ok()?, e.attr("cy")?.parse().ok()?))
}

pub(super) fn read_anchor(anchor: &Element) -> Option<ChartAnchor> {
    if !anchor.in_ns(ns::XDR) {
        return None;
    }
    match anchor.local.as_str() {
        "twoCellAnchor" => Some(ChartAnchor {
            from: read_point(anchor.child(ns::XDR, "from")?),
            to: Some(read_point(anchor.child(ns::XDR, "to")?)),
            size: None,
        }),
        "oneCellAnchor" => Some(ChartAnchor { from: read_point(anchor.child(ns::XDR, "from")?), to: None, size: read_ext(anchor) }),
        "absoluteAnchor" => {
            let pos = anchor.child(ns::XDR, "pos")?;
            let n = |k: &str| pos.attr(k).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
            Some(ChartAnchor { from: AnchorPoint { col: 0, col_off: n("x"), row: 0, row_off: n("y") }, to: None, size: read_ext(anchor) })
        }
        _ => None,
    }
}

#[inline(never)]
pub(super) fn val<'a>(el: &'a Element, local: &str) -> Option<&'a str> {
    el.child(ns::C, local)?.attr("val")
}

/// The series type and grouping of one plot in a combination chart.
pub fn group_kind(first: &Element) -> (ChartKind, ChartGrouping) {
    let kind = match first.local.as_str() {
        "barChart" | "bar3DChart" => {
            if val(first, "barDir") == Some("bar") {
                ChartKind::Bar
            } else {
                ChartKind::Column
            }
        }
        "lineChart" | "line3DChart" => ChartKind::Line,
        "areaChart" | "area3DChart" => ChartKind::Area,
        "pieChart" | "pie3DChart" => ChartKind::Pie,
        "doughnutChart" => ChartKind::Doughnut,
        "scatterChart" => ChartKind::Scatter,
        _ => ChartKind::Other,
    };
    let grouping = match val(first, "grouping") {
        Some("stacked") => ChartGrouping::Stacked,
        Some("percentStacked") => ChartGrouping::PercentStacked,
        _ => ChartGrouping::Standard,
    };
    (kind, grouping)
}

/// [`group_kind`], with the kinds only a workbook's charts are read as.
pub(super) fn plot_kind(group: &Element) -> (ChartKind, ChartGrouping) {
    let kind = match group.local.as_str() {
        "radarChart" => ChartKind::Radar,
        "stockChart" => ChartKind::Stock,
        "bubbleChart" => ChartKind::Bubble,
        "surfaceChart" | "surface3DChart" => ChartKind::Surface,
        "ofPieChart" => ChartKind::Pie,
        _ => return group_kind(group),
    };
    (kind, ChartGrouping::Standard)
}

/// Where each series of a plot area comes among them all, in the order the file has them in.
pub(super) fn series_places(plot: &Element) -> Vec<usize> {
    let groups = plot.elements().filter(|e| e.in_ns(ns::C) && e.local.ends_with("Chart"));
    let orders = groups.flat_map(|g| g.children_named(ns::C, "ser")).enumerate();
    let orders: Vec<usize> = orders.map(|(i, s)| val(s, "order").and_then(|v| v.parse().ok()).unwrap_or(i)).collect();
    let mut by_order: Vec<usize> = (0..orders.len()).collect();
    by_order.sort_by_key(|&i| orders[i]);
    let mut places = vec![0; orders.len()];
    by_order.into_iter().enumerate().for_each(|(place, i)| places[i] = place);
    places
}

/// A plot area's series in their order, each with its plot's place among the plots.
pub(super) fn series_in(plot: &Element) -> Vec<(usize, &Element)> {
    let groups = plot.elements().filter(|e| e.in_ns(ns::C) && e.local.ends_with("Chart")).enumerate();
    let all: Vec<(usize, &Element)> = groups.flat_map(|(g, group)| group.children_named(ns::C, "ser").map(move |s| (g, s))).collect();
    let mut out = all.clone();
    series_places(plot).into_iter().zip(all).for_each(|(place, s)| out[place] = s);
    out
}

/// A chart part's `chartSpace`, as far as the model goes.
pub fn read_chart(root: &Element) -> Option<Chart> {
    let chart = root.child(ns::C, "chart")?;
    let plot = chart.child(ns::C, "plotArea")?;
    let groups: Vec<&Element> = plot.elements().filter(|e| e.in_ns(ns::C) && e.local.ends_with("Chart")).collect();
    let first = groups.first()?;
    let (kind, grouping) = group_kind(first);
    let series = series_in(plot).into_iter().map(|(g, s)| ChartSeries { color: series_color(s, groups[g]), ..read_series(s) });
    let series: Vec<ChartSeries> = series.collect();
    let single_name = match series.as_slice() {
        [s] => s.cache.name.as_deref().or(s.name.as_deref()),
        _ => None,
    };
    let title = chart_title(chart, single_name);
    let legend = legend_position(chart);
    // Axis titles, from the axes the first group plots on. A scatter chart's two value axes
    // are told apart by the group's axId order (x first); other kinds read by the axis' kind.
    let ids: Vec<&str> = first.children_named(ns::C, "axId").filter_map(|a| a.attr("val")).collect();
    let (mut cat_title, mut val_title) = (None, None);
    for ax in plot.elements().filter(|e| e.in_ns(ns::C) && matches!(e.local.as_str(), "catAx" | "valAx" | "dateAx")) {
        let Some(t) = ax.child(ns::C, "title").and_then(title_text) else { continue };
        let slot = match names_values(ax, kind, &ids) {
            Some(true) => &mut val_title,
            Some(false) => &mut cat_title,
            None => continue,
        };
        if slot.is_none() {
            *slot = Some(t);
        }
    }
    Some(Chart { kind, grouping, title, cat_title, val_title, legend, series, ..Default::default() })
}

pub(super) fn legend_position(chart: &Element) -> Option<LegendPosition> {
    chart.child(ns::C, "legend").map(|l| match val(l, "legendPos") {
        Some("b") => LegendPosition::Bottom,
        Some("t") => LegendPosition::Top,
        Some("l") => LegendPosition::Left,
        _ => LegendPosition::Right,
    })
}

/// Whether an axis is the value (y) one of a group with these axes, not its category (x) one.
/// `None` for another group's.
fn names_values(ax: &Element, kind: ChartKind, ids: &[&str]) -> Option<bool> {
    let place = val(ax, "axId").and_then(|id| ids.iter().position(|i| *i == id))?;
    match (ax.local.as_str(), kind) {
        ("valAx", ChartKind::Scatter) => (place < 2).then_some(place == 1),
        (local, _) => Some(local == "valAx"),
    }
}

/// Read the title without parsing the series again. A single series supplies the
/// default title unless the author deleted it.
pub fn chart_title(chart: &Element, single_name: Option<&str>) -> Option<String> {
    match chart.child(ns::C, "title") {
        Some(t) => title_text(t).or_else(|| single_name.map(str::to_owned)),
        None if val(chart, "autoTitleDeleted").and_then(crate::units::parse_bool) == Some(true) => None,
        None => single_name.map(str::to_owned),
    }
}

pub(super) fn title_text(t: &Element) -> Option<String> {
    let tx = t.child(ns::C, "tx")?;
    if let Some(rich) = tx.child(ns::C, "rich") {
        let paras: Vec<String> = rich
            .children_named(ns::A, "p")
            .map(|p| p.elements().filter(|r| r.is(ns::A, "r") || r.is(ns::A, "fld")).map(|r| r.text()).collect())
            .collect();
        let text = paras.join(" ").trim().to_string();
        return (!text.is_empty()).then_some(text);
    }
    tx.child(ns::C, "strRef").and_then(|r| cache_texts(r).into_iter().next())
}

fn cache_texts(r: &Element) -> Vec<String> {
    let Some(cache) = r.child(ns::C, "strCache").or_else(|| r.child(ns::C, "numCache")).or_else(|| r.child(ns::C, "multiLvlStrCache"))
    else {
        return Vec::new();
    };
    let cache = cache.child(ns::C, "lvl").unwrap_or(cache);
    let count = r.child(ns::C, "strCache").or(r.child(ns::C, "numCache")).and_then(|c| val(c, "ptCount")).and_then(|v| v.parse().ok());
    points(cache, count)
}

fn points(cache: &Element, count: Option<usize>) -> Vec<String> {
    let pts: Vec<(usize, String)> = cache
        .children_named(ns::C, "pt")
        .filter_map(|p| Some((p.attr("idx")?.parse().ok()?, p.child(ns::C, "v").map(Element::text).unwrap_or_default())))
        .collect();
    let n = count
        .or_else(|| val(cache, "ptCount").and_then(|v| v.parse().ok()))
        .unwrap_or(0)
        .max(pts.iter().map(|(i, _)| i.saturating_add(1)).max().unwrap_or(0))
        .min(100_000);
    let mut out = vec![String::new(); n];
    for (i, v) in pts {
        if i < n {
            out[i] = v;
        }
    }
    out
}

/// A `cat`, `val`, `xVal` or `yVal`: its reference and cached points.
pub fn read_data(el: &Element) -> (Option<String>, Vec<String>) {
    for local in ["numRef", "strRef", "multiLvlStrRef"] {
        if let Some(r) = el.child(ns::C, local) {
            let f = r.child(ns::C, "f").map(Element::text).filter(|f| !f.trim().is_empty());
            return (f, cache_texts(r));
        }
    }
    for local in ["numLit", "strLit"] {
        if let Some(lit) = el.child(ns::C, local) {
            return (None, points(lit, None));
        }
    }
    (None, Vec::new())
}

fn numbers(cache: &[String]) -> Vec<Option<f64>> {
    cache.iter().map(|v| v.trim().parse::<f64>().ok().filter(|n| n.is_finite())).collect()
}

/// A series' names and values. Its color is [`series_color`]'s, which goes by its group.
pub fn read_series(s: &Element) -> ChartSeries {
    let mut out = ChartSeries::default();
    if let Some(tx) = s.child(ns::C, "tx") {
        if let Some(r) = tx.child(ns::C, "strRef") {
            out.name_ref = r.child(ns::C, "f").map(Element::text).filter(|f| !f.trim().is_empty());
            out.cache.name = cache_texts(r).into_iter().next();
        } else if let Some(v) = tx.child(ns::C, "v") {
            out.name = Some(v.text());
        }
    }
    if let Some(cat) = s.child(ns::C, "cat").or_else(|| s.child(ns::C, "xVal")) {
        let (f, cache) = read_data(cat);
        out.categories = f;
        out.cache.categories = cache;
    }
    if let Some(v) = s.child(ns::C, "val").or_else(|| s.child(ns::C, "yVal")) {
        let (f, cache) = read_data(v);
        out.values = f.unwrap_or_default();
        out.cache.values = numbers(&cache);
    }
    if let Some(v) = s.child(ns::C, "bubbleSize") {
        let (f, cache) = read_data(v);
        out.sizes = f;
        out.cache.sizes = numbers(&cache);
    }
    out
}

/// Whether a group's series are lines and markers, not filled shapes.
pub(super) fn draws_lines(g: &Element) -> bool {
    matches!(g.local.as_str(), "lineChart" | "scatterChart" | "stockChart")
        || (g.local == "radarChart" && val(g, "radarStyle") != Some("filled"))
}

/// The one color a shape or line is painted with, as [`ChartSeries::color`] names it.
pub(super) fn solid_name(parent: &Element) -> Option<String> {
    let c = parent.child(ns::A, "solidFill")?.elements().next()?;
    match c.local.as_str() {
        "srgbClr" => c.attr("val").map(|v| v.to_ascii_uppercase()),
        "schemeClr" => c.attr("val").map(str::to_string),
        _ => None,
    }
}

/// The color a series is seen by: its fill's, or its outline's when it has no fill. A line's own, or
/// its markers' when there's no line.
pub(crate) fn series_color(s: &Element, g: &Element) -> Option<String> {
    let part = |path: &[&str]| place(s, path);
    if draws_lines(g) {
        let markers = || {
            matches!(strokes(s, g), (Some(Ink::None), true))
                .then(|| part(MARKER).and_then(solid_name).or_else(|| part(MARKER_LINE).and_then(solid_name)))
                .flatten()
        };
        return part(LINE).and_then(solid_name).or_else(markers);
    }
    match Fill::in_children(part(SHAPE)?)? {
        Fill::None => part(LINE).and_then(solid_name),
        _ => part(SHAPE).and_then(solid_name),
    }
}

/// What comes before an axis's title, and before a plot's series.
pub(super) const AXIS_HEAD: &[&str] = &["axId", "scaling", "delete", "axPos", "majorGridlines", "minorGridlines"];
pub(super) const SERIES_HEAD: &[&str] = &["barDir", "grouping", "scatterStyle", "radarStyle", "wireframe", "ofPieType", "varyColors"];

/// Where a series or one of its points has its colors.
const SHAPE: &[&str] = &["spPr"];
const LINE: &[&str] = &["spPr", "ln"];
const MARKER: &[&str] = &["marker", "spPr"];
const MARKER_LINE: &[&str] = &["marker", "spPr", "ln"];

fn place<'a>(el: &'a Element, path: &[&str]) -> Option<&'a Element> {
    path.iter().try_fold(el, |e, name| e.child(if *name == "ln" { ns::A } else { ns::C }, name))
}

// ---- writing ----

/// What saving did to a sheet's drawing, for the sheet's own `<drawing>` element.
pub(super) enum DrawingLink {
    /// Nothing changed.
    Same,
    /// The sheet shows this drawing (by relationship id).
    Linked(String),
    /// The sheet has no drawing any more.
    Gone,
}

/// Writes a sheet's charts, pictures and shapes into its drawing (made if it hasn't one), when they've changed.
/// `same` says the package being written is the one the sheet was read from. `controls` are the ones
/// that moved ([`drawings::move_controls`]).
pub(super) fn write_charts(
    sheet: &Sheet,
    sheet_part: &str,
    sheets: &[Sheet],
    same: bool,
    controls: &[(String, ChartAnchor)],
    out: &mut Out,
) -> Result<DrawingLink> {
    let pkg = &mut out.pkg;
    let existing =
        if same && pkg.has(sheet_part) { pkg.related(sheet_part, kind::DRAWING)?.into_iter().find(|(_, p)| pkg.has(p)) } else { None };
    // Another workbook's package has no parts for these.
    let frames = sheet.origin.get().filter(|_| same).map(frames::all).unwrap_or_default();
    let charts: Vec<&Chart> = sheet.charts.iter().filter(|c| c.kind != ChartKind::Other || (same && c.source.is_some())).collect();
    let pictures: Vec<&SheetPicture> = sheet.pictures.iter().filter(|p| p.id != 0).collect();
    let (rid, drawing) = match &existing {
        Some((rel, drawing)) => (rel.id.clone(), drawing.clone()),
        None if charts.is_empty() && frames.is_empty() && pictures.is_empty() => return Ok(DrawingLink::Same),
        None => {
            let drawing = pkg.unused_name("xl/drawings/drawing{}.xml");
            let mut root = Element::new(ns::XDR, "wsDr");
            root.declare(Some("xdr"), ns::XDR);
            root.declare(Some("a"), ns::A);
            pkg.put_xml(&drawing, &XmlDoc::new(root), DRAWING_TYPE);
            (pkg.relate(sheet_part, kind::DRAWING, &drawing)?, drawing)
        }
    };
    let was = if existing.is_some() { drawings::read_part(pkg, &drawing)? } else { Vec::new() };

    let mut doc = pkg.xml(&drawing)?;
    let rels = PartRels::new(pkg, &drawing)?;
    // The chart parts the drawing shows now, in order.
    let shown: Vec<Vec<String>> = doc
        .root
        .elements()
        .map(|a| if read_anchor(a).is_some() { charts_in(a, &rels).into_iter().map(|c| c.part).collect() } else { Vec::new() })
        .collect();
    drop(rels);
    let kept: HashSet<&str> =
        charts.iter().filter_map(|c| c.source.as_ref().filter(|s| s.drawing == drawing).map(|s| s.part.as_str())).collect();
    let in_drawing: Vec<&str> = shown.iter().flatten().map(String::as_str).collect();
    let pictures_same = shapes::same(&was, &pictures);
    let unchanged = charts.iter().all(|c| c.untouched() && c.source.as_ref().is_some_and(|s| s.drawing == drawing))
        && in_drawing.len() == charts.len()
        && in_drawing.iter().all(|p| kept.contains(p))
        && pictures_same
        && controls.is_empty()
        && frames::same(&doc.root, &frames);
    if unchanged && existing.is_some() {
        return Ok(DrawingLink::Same);
    }

    // Every anchor stays where it is, over and under the same ones, unless someone moved it. New ones go on top.
    let before = (!pictures_same).then(|| doc.root.clone());
    let mut ids = pictures.iter().map(|p| p.id).fold(doc.root.descendants_max_id(), u32::max);
    let new_frames = frames::new_anchors(Some(&doc.root), &frames, &mut ids);
    let mut old_anchors: Vec<(Vec<String>, Option<Element>)> = Vec::new();
    // The shapes grouped with a chart, which go where it does.
    let mut grouped: Vec<u32> = Vec::new();
    let mut children: Vec<(Child, Node)> = Vec::new();
    let mut index = 0;
    let mut ctx = PartCtx::load(&out.pkg, &drawing)?;
    for n in std::mem::take(&mut doc.root.children) {
        let Node::Element(mut e) = n else {
            children.push((Child::Other, n));
            continue;
        };
        let (at, own) = (index, shapes::picture_at(&was, index));
        index += 1;
        let parts = shown.get(at).filter(|p| !p.is_empty());
        let with_chart = parts.is_some_and(|p| p.iter().any(|p| kept.contains(p.as_str())));
        if let Some(own) = own.filter(|_| !with_chart) {
            match shapes::follow(e, own, &pictures, &mut ctx, out)? {
                Some(now) => e = now,
                None => continue,
            }
        }
        if let Some(parts) = parts {
            grouped.extend(own.filter(|_| with_chart).map(|p| p.id));
            old_anchors.push((parts.clone(), Some(e)));
            let last = old_anchors.len() - 1;
            children.push((Child::Chart { at: last, left: own.filter(|_| !with_chart).map(|p| p.id) }, Node::Text(String::new())));
        } else if let Some(own) = own {
            children.push((Child::Picture(own.id), Node::Element(e)));
        } else if frames::is_frame(&e) {
            children.extend(frames::follow(e, &frames).map(|e| (Child::Other, Node::Element(e))));
        } else {
            children.push((Child::Other, Node::Element(drawings::follow(e, controls))));
        }
    }
    ctx.finish(&mut out.pkg);
    let pkg = &mut out.pkg;
    let mut drawing_rels = pkg.rels(&drawing)?;
    // Charts that are gone take their parts with them. What else is in their group stays.
    for (parts, anchor) in &mut old_anchors {
        let gone: Vec<&String> = parts.iter().filter(|p| !kept.contains(p.as_str())).collect();
        if gone.is_empty() {
            continue;
        }
        let rels = PartRels::new(pkg, &drawing)?;
        let ids: Vec<String> =
            drawing_rels.0.iter().filter(|r| rels.part(&r.id).is_some_and(|p| gone.contains(&&p))).map(|r| r.id.clone()).collect();
        drop(rels);
        if anchor.as_mut().is_some_and(|a| !remove_frames(a, &ids)) {
            *anchor = None;
        }
        for id in &ids {
            drawing_rels.remove(id);
        }
        for part in gone {
            pkg.remove(part);
        }
    }
    pkg.put_rels(&drawing, &drawing_rels);
    for chart in &charts {
        let old = chart
            .source
            .as_ref()
            .filter(|s| s.drawing == drawing)
            .and_then(|s| Some((s, old_anchors.iter_mut().find(|(p, _)| p.contains(&s.part))?)));
        match old {
            Some((source, (_, anchor))) => {
                if !chart.content_untouched() {
                    let mut xml = pkg.xml(&source.part)?;
                    edit_part(&mut xml.root, source, chart, Some(sheets));
                    if chart.pivot != source.read_as.pivot {
                        set_pivot_source(&mut xml.root, pivot_source(pkg, sheets, chart));
                    }
                    pkg.put_xml(&source.part, &xml, CHART_TYPE);
                }
                // The charts of a group all have its place.
                if source.read_as.anchor != chart.anchor {
                    *anchor = anchor.take().map(|a| moved_anchor(a, &chart.anchor));
                }
                if let (Some(anchor), true) = (anchor, source.read_as.alt != chart.alt) {
                    let rels = PartRels::new(pkg, &drawing)?;
                    if let Some(props) = frame_props(anchor, &|id| rels.part(id).is_some_and(|p| p == source.part)) {
                        alt::patch(props, chart.alt.description().as_deref(), chart.alt.decorative);
                    }
                }
            }
            None => {
                let part = new_chart_part(pkg);
                put_chart(pkg, &part, chart, sheets)?;
                let rid = pkg.relate(&drawing, CHART_REL, &part)?;
                ids = ids.saturating_add(1);
                old_anchors.push((Vec::new(), Some(new_anchor(chart, &rid, ids))));
                // Over the other charts, and under the shapes that are over all of them, as it shows.
                let over = |c: &Child| matches!(c, Child::Picture(id) if was.iter().any(|p| p.id == *id && p.front));
                let last = children.iter().rposition(|(c, _)| matches!(c, Child::Chart { .. })).map(|i| i + 1);
                let at = last.or_else(|| children.iter().position(|(c, _)| over(c))).unwrap_or(children.len());
                children.insert(at, (Child::Chart { at: old_anchors.len() - 1, left: None }, Node::Text(String::new())));
            }
        }
    }
    children.retain_mut(|(child, node)| {
        let Child::Chart { at, left } = *child else { return true };
        let Some(anchor) = old_anchors[at].1.take() else { return false };
        *node = Node::Element(anchor);
        // What was grouped with charts that are gone is a shape by itself.
        *child = left.map_or(*child, Child::Picture);
        true
    });
    let pictures: Vec<&SheetPicture> = pictures.into_iter().filter(|p| !grouped.contains(&p.id)).collect();
    let mut ctx = PartCtx::load(&out.pkg, &drawing)?;
    let source = out.doc.package.as_ref();
    let children = shapes::arrange(children, &was, &pictures, source, &mut ctx, out)?;
    doc.root.children = children.into_iter().map(|(_, n)| n).chain(new_frames.into_iter().map(Node::Element)).collect();
    // What only deleted or changed pictures used goes with them.
    let unused = before.map(|before| shapes::drop_unused(&mut ctx.rels, &before, &doc.root, &drawing, &out.pkg)).unwrap_or_default();
    ctx.finish(&mut out.pkg);
    let pkg = &mut out.pkg;
    super::header_pictures::remove_unused(unused, pkg)?;
    let empty = !doc.root.elements().any(|e| e.local.ends_with("Anchor") || e.is(ns::MC, "AlternateContent"));
    if empty {
        pkg.remove(&drawing);
        let mut sheet_rels = pkg.rels(sheet_part)?;
        sheet_rels.remove(&rid);
        pkg.put_rels(sheet_part, &sheet_rels);
        return Ok(DrawingLink::Gone);
    }
    pkg.put_xml(&drawing, &doc, DRAWING_TYPE);
    Ok(DrawingLink::Linked(rid))
}

trait MaxId {
    fn descendants_max_id(&self) -> u32;
}

impl MaxId for Element {
    /// The highest shape id (`cNvPr id`) in a drawing, so new ones don't clash.
    fn descendants_max_id(&self) -> u32 {
        let own = if self.local == "cNvPr" { self.attr("id").and_then(|v| v.parse().ok()).unwrap_or(0) } else { 0 };
        self.elements().map(|e| e.descendants_max_id()).fold(own, u32::max)
    }
}

fn new_chart_part(pkg: &Package) -> String {
    pkg.unused_name("xl/charts/chart{}.xml")
}

/// Every reference in a chart part, in order: series', the title's, error bars', labels'.
fn part_refs(root: &Element) -> Vec<(String, String)> {
    fn visit(el: &Element, out: &mut Vec<(String, String)>) {
        for e in el.elements() {
            if e.local == "f" {
                out.push((e.text(), e.text()));
            } else {
                visit(e, out);
            }
        }
    }
    let mut out = Vec::new();
    visit(root, &mut out);
    out
}

fn set_part_refs<'a>(el: &mut Element, refs: &mut impl Iterator<Item = &'a str>) {
    for n in &mut el.children {
        let Node::Element(e) = n else { continue };
        if e.local != "f" {
            set_part_refs(e, refs);
        } else if let Some(now) = refs.next() {
            e.children = vec![Node::Text(now.into())];
        }
    }
}

/// Changes a chart's part to what the chart is now. Without `sheets`, the values it notes aren't there.
fn edit_part(root: &mut Element, source: &ChartSource, chart: &Chart, sheets: Option<&[Sheet]>) {
    let look = read_look(root).unwrap_or_default();
    set_part_refs(root, &mut source.refs.iter().map(|(_, now)| now.as_str()));
    set_words(root, source, &look, chart);
    if !chart.keeps_part() {
        chart_plots::replot(root, source, &look, chart, sheets);
        return;
    }
    set_colors(root, source, &look, chart);
    chart_plots::set_trends(root, &source.read_as, chart, sheets);
    if chart.plots_pivot() && source.read_as.series != chart.series {
        set_series(root, chart, sheets);
    }
}

/// An element without the values noted in it.
fn without_values(el: &Element) -> Element {
    let values = |n: &Node| matches!(n, Node::Element(e) if e.in_ns(ns::C) && (e.local.ends_with("Cache") || e.local.ends_with("Lit")));
    let child = |n: &Node| match n {
        Node::Element(e) => Node::Element(without_values(e)),
        n => n.clone(),
    };
    let children = el.children.iter().filter(|n| !values(n)).map(child).collect();
    Element { prefix: el.prefix.clone(), local: el.local.clone(), ns: el.ns.clone(), attrs: el.attrs.clone(), children }
}

/// How a chart is drawn, where that's more than the model says, and the series its legend lists: as its
/// file has it, or as it would be saved now.
pub fn drawn_as(chart: &Chart, pkg: Option<&Package>) -> (Option<ChartLook>, Option<Vec<usize>>) {
    let same = |s: &ChartSource| {
        let series = s.read_as.series.iter().zip(&chart.series);
        chart.series.len() == s.read_as.series.len() && series.clone().all(|(a, b)| a.trends == b.trends && a.errors == b.errors)
    };
    let part = chart.source.as_ref().and_then(|s| Some((s, pkg?.xml_shared(&s.part).ok()?)));
    if let Some((_, xml)) = part.as_ref().filter(|(s, _)| same(s)) {
        if let Some(look) = read_look(&xml.root).and_then(|look| chart.look(look)) {
            let listed = chart.listed(&look);
            return (Some(look), listed);
        }
    }
    if !chart.needs_look() {
        return (None, None);
    }
    let look = match part {
        Some((source, xml)) => {
            let mut root = without_values(&xml.root);
            edit_part(&mut root, source, chart, None);
            read_look(&root)
        }
        None => read_look(&new_space(chart, None)),
    };
    let look = look.filter(|l| l.series.len() == chart.series.len());
    let listed = look.as_ref().and_then(|l| l.legend.clone());
    (look, listed)
}

/// Gives a chart a title of its own, or none.
pub(super) fn put_title(space: &mut Element, title: Option<&str>) {
    set_title(space, title, &[], "1400", false);
    space.remove_children(ns::C, "autoTitleDeleted");
    let after = insert_after(space, &["title"]);
    space.children.insert(after, Node::Element(cv("autoTitleDeleted", if title.is_some() { "0" } else { "1" })));
}

/// Changes the titles and legend in a chart's part to the chart's, where they aren't as read.
fn set_words(root: &mut Element, source: &ChartSource, look: &ChartLook, chart: &Chart) {
    let read = &source.read_as;
    let Some(space) = root.child_mut(ns::C, "chart") else { return };
    if read.title != chart.title {
        put_title(space, chart.title.as_deref());
    }
    if read.legend != chart.legend {
        set_legend(space, source, look, chart);
    }
    let Some(plot) = space.child_mut(ns::C, "plotArea") else { return };
    chart_plots::set_axis_titles(plot, read, chart);
}

/// Moves a chart's legend, adds one or takes it out.
pub(crate) fn put_legend(space: &mut Element, at: Option<LegendPosition>) {
    let Some(at) = at else {
        space.remove_children(ns::C, "legend");
        return;
    };
    let Some(legend) = space.child_mut(ns::C, "legend") else {
        let after = insert_after(space, &["plotArea"]);
        return space.children.insert(after, Node::Element(new_legend(at)));
    };
    legend.remove_children(ns::C, "layout");
    legend.remove_children(ns::C, "legendPos");
    legend.children.insert(0, Node::Element(cv("legendPos", legend_code(at))));
}

/// Names one of the axes a chart's first group plots on: the values', or the other. Without `text` it has no
/// title. `None` when there's no such axis.
pub(crate) fn put_axis_title(plot: &mut Element, values: bool, text: &str) -> Option<()> {
    let group = plot.elements().find(|e| e.in_ns(ns::C) && e.local.ends_with("Chart"))?;
    let kind = group_kind(group).0;
    let ids: Vec<String> = group.children_named(ns::C, "axId").filter_map(|a| a.attr("val")).map(str::to_string).collect();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    let ours = |e: &Element| {
        matches!(e.local.as_str(), "catAx" | "valAx" | "dateAx") && e.in_ns(ns::C) && names_values(e, kind, &ids) == Some(values)
    };
    let axis = plot.elements_mut().find(|e| ours(e))?;
    let upright = matches!(val(axis, "axPos"), Some("l" | "r"));
    set_title(axis, Some(text).filter(|t| !t.trim().is_empty()), AXIS_HEAD, "1000", upright);
    Some(())
}

/// Gives the series whose colors aren't as read their new ones: [`SeriesLook::recolor`] in the part.
fn set_colors(root: &mut Element, source: &ChartSource, look: &ChartLook, chart: &Chart) {
    let Some(plot) = root.child_mut(ns::C, "chart").and_then(|c| c.child_mut(ns::C, "plotArea")) else { return };
    let mut places = series_places(plot).into_iter();
    for g in plot.elements_mut().filter(|e| e.in_ns(ns::C) && e.local.ends_with("Chart")) {
        let lines = draws_lines(g);
        for (s, i) in g.elements_mut().filter(|e| e.is(ns::C, "ser")).zip(places.by_ref()) {
            let (Some(look), Some(was), Some(now)) = (look.series.get(i), source.read_as.series.get(i), chart.series.get(i)) else {
                continue;
            };
            if was.color != now.color {
                recolor(s, lines, look, was.color.as_deref(), now.color.as_deref());
            }
        }
    }
}

pub(super) fn recolor(s: &mut Element, lines: bool, look: &SeriesLook, was: Option<&str>, now: Option<&str>) {
    let had = |p: Option<&Element>| was.is_some() && p.and_then(solid_name).as_deref() == was;
    let fill = |p: Option<&Element>| p.and_then(Fill::in_children);
    for path in [SHAPE, LINE, MARKER, MARKER_LINE] {
        let part = place(s, path);
        // What gets a color when it had none of its own.
        let main = match path {
            _ if !lines => path == SHAPE && (was.is_none() || now.is_none()),
            _ if was.is_some() => false,
            LINE => look.line != Some(Ink::None) || !look.marker,
            MARKER | MARKER_LINE => look.marker && fill(part) != Some(Fill::None),
            _ => false,
        };
        if had(part) || main {
            paint(s, path, now);
        }
        // A point's own color goes, as in Excel, but not one that hides it.
        let main = if lines { path == LINE || path == MARKER } else { path == SHAPE };
        for p in s.elements_mut().filter(|e| e.is(ns::C, "dPt")) {
            let part = place(p, path);
            if had(part) || (main && fill(part).is_some_and(|f| f != Fill::None)) {
                paint(p, path, now);
            }
        }
    }
}

/// Paints one of the [`place`]s of a series with a color, or as the theme does.
pub(super) fn paint(s: &mut Element, path: &[&str], color: Option<&str>) {
    let mut el = s;
    for name in path {
        let ns = if *name == "ln" { ns::A } else { ns::C };
        if el.child(ns, name).is_none() {
            if color.is_none() {
                return;
            }
            let at = match *name {
                "ln" => past_fill(el),
                "marker" => insert_after(el, &["idx", "order", "tx", "spPr"]),
                _ => insert_after(el, &["idx", "order", "tx", "symbol", "size"]),
            };
            el.children.insert(at, Node::Element(Element::new(ns, name)));
        }
        el = el.child_mut(ns, name).unwrap();
    }
    let is_fill = |n: &Node| matches!(n, Node::Element(e) if Fill::parse(e).is_some());
    let old = el.children.iter().position(is_fill);
    el.children.retain(|n| !is_fill(n));
    if let Some(color) = color {
        let at = old.unwrap_or_else(|| past_fill(el));
        el.children.insert(at, Node::Element(solid(color)));
    }
}

/// The place among a shape's properties past its outline's path and its fill.
fn past_fill(el: &Element) -> usize {
    let is = |n: &Node| matches!(n, Node::Element(e) if matches!(e.local.as_str(), "xfrm" | "custGeom" | "prstGeom") || Fill::parse(e).is_some());
    el.children.iter().rposition(is).map_or(0, |i| i + 1)
}

/// The place among an element's children past the last of `before`.
#[inline(never)]
pub(super) fn insert_after(el: &Element, before: &[&str]) -> usize {
    let is = |n: &Node| matches!(n, Node::Element(e) if e.in_ns(ns::C) && before.contains(&e.local.as_str()));
    el.children.iter().rposition(is).map_or(0, |i| i + 1)
}

/// Gives a chart or axis a title in the font and place of the one it has, or takes it out. A new
/// one goes past the children in `before`.
pub(super) fn set_title(parent: &mut Element, text: Option<&str>, before: &[&str], size: &str, upright: bool) {
    let Some(text) = text else {
        parent.remove_children(ns::C, "title");
        return;
    };
    let mut fresh = rich_title(text, size, upright);
    let Some(title) = parent.child_mut(ns::C, "title") else {
        let at = insert_after(parent, before);
        return parent.children.insert(at, Node::Element(fresh));
    };
    let rich = title.child(ns::C, "tx").and_then(|t| t.child(ns::C, "rich")).or_else(|| title.child(ns::C, "txPr"));
    if let Some(mut rich) = rich.cloned() {
        rich.local = "rich".into();
        restate(&mut rich, text);
        fresh.children = vec![Node::Element(c("tx").with_child(rich))];
    }
    let Some(tx) = fresh.child(ns::C, "tx").cloned() else { return };
    title.remove_children(ns::C, "tx");
    title.remove_children(ns::C, "txPr");
    title.children.insert(0, Node::Element(tx));
}

/// Rich text saying `text` alone, as its first words look.
fn restate(rich: &mut Element, text: &str) {
    let old = rich.child(ns::A, "p").cloned().unwrap_or_else(|| Element::new(ns::A, "p"));
    let props = old.child(ns::A, "pPr").cloned();
    let font = match old.elements().find(|e| e.is(ns::A, "r") || e.is(ns::A, "fld")) {
        Some(run) => run.child(ns::A, "rPr").cloned(),
        None => props.as_ref().and_then(|p| p.child(ns::A, "defRPr")).cloned().map(|mut font| {
            font.local = "rPr".into();
            font
        }),
    };
    let mut run = Element::new(ns::A, "r");
    run.children.extend(font.map(Node::Element));
    let mut p = Element::new(ns::A, "p");
    p.children.extend(props.map(Node::Element));
    rich.remove_children(ns::A, "p");
    rich.push(p.with_child(run.with_child(Element::new(ns::A, "t").with_text(text))));
}

/// Moves, adds or takes out the legend. The entries its author deleted stay deleted.
fn set_legend(space: &mut Element, source: &ChartSource, look: &ChartLook, chart: &Chart) {
    let Some(at) = chart.legend else {
        space.remove_children(ns::C, "legend");
        return;
    };
    let Some(legend) = space.child_mut(ns::C, "legend") else {
        let after = insert_after(space, &["plotArea"]);
        return space.children.insert(after, Node::Element(new_legend(at)));
    };
    // A place of its own is where the old side was.
    legend.remove_children(ns::C, "layout");
    legend.remove_children(ns::C, "legendPos");
    legend.children.insert(0, Node::Element(cv("legendPos", legend_code(at))));
    let [was, now] = [source.read_as.legend, chart.legend].map(|l| look.legend_order(LegendPosition::beside(l)));
    for entry in legend.elements_mut().filter(|e| e.is(ns::C, "legendEntry")) {
        let series = val(entry, "idx").and_then(|i| was.get(i.parse::<usize>().ok()?));
        let place = series.and_then(|s| now.iter().position(|n| n == s));
        if let Some((place, idx)) = place.zip(entry.child_mut(ns::C, "idx")) {
            idx.set_attr("", "val", place.to_string());
        }
    }
}

fn legend_code(at: LegendPosition) -> &'static str {
    match at {
        LegendPosition::Right => "r",
        LegendPosition::Bottom => "b",
        LegendPosition::Top => "t",
        LegendPosition::Left => "l",
    }
}

fn new_legend(at: LegendPosition) -> Element {
    c("legend").with_child(cv("legendPos", legend_code(at))).with_child(cv("overlay", "0"))
}

fn put_chart(pkg: &mut Package, part: &str, chart: &Chart, sheets: &[Sheet]) -> Result<()> {
    let mut root = chart_space(chart, sheets);
    if chart.pivot.is_some() {
        set_pivot_source(&mut root, pivot_source(pkg, sheets, chart));
    }
    pkg.put_xml(part, &XmlDoc::new(root), CHART_TYPE);
    Ok(())
}

pub(super) fn xdr(local: &str) -> Element {
    Element::new(ns::XDR, local)
}

pub(super) fn point(local: &str, p: &AnchorPoint) -> Element {
    xdr(local)
        .with_child(xdr("col").with_text(p.col.to_string()))
        .with_child(xdr("colOff").with_text(p.col_off.to_string()))
        .with_child(xdr("row").with_text(p.row.to_string()))
        .with_child(xdr("rowOff").with_text(p.row_off.to_string()))
}

/// An anchor's position set to `at`, keeping the rest of it (and its kind, when it can).
pub(super) fn moved_anchor(mut anchor: Element, at: &ChartAnchor) -> Element {
    let Some(to) = at.to else {
        // A one-cell anchor that moved with its cell (rows or columns inserted above it) keeps
        // its size; an absolute one isn't tied to cells.
        if anchor.local == "oneCellAnchor" {
            anchor.remove_children(ns::XDR, "from");
            anchor.children.insert(0, Node::Element(point("from", &at.from)));
        }
        return anchor;
    };
    if anchor.local != "twoCellAnchor" {
        anchor.local = "twoCellAnchor".into();
        anchor.remove_children(ns::XDR, "pos");
        anchor.remove_children(ns::XDR, "ext");
        anchor.set_attr("", "editAs", "oneCell");
    }
    anchor.remove_children(ns::XDR, "from");
    anchor.remove_children(ns::XDR, "to");
    anchor.children.insert(0, Node::Element(point("to", &to)));
    anchor.children.insert(0, Node::Element(point("from", &at.from)));
    anchor
}

fn new_anchor(chart: &Chart, rid: &str, id: u32) -> Element {
    let from = chart.anchor.from;
    let to = chart.anchor.to.unwrap_or(AnchorPoint {
        col: from.col.saturating_add(8),
        col_off: 0,
        row: from.row.saturating_add(15),
        row_off: 0,
    });
    let c = Element::new(ns::C, "chart").with_attr(ns::R, "id", rid);
    let mut c = c;
    c.declare(Some("c"), ns::C);
    c.declare(Some("r"), ns::R);
    let name = format!("Chart {}", id.saturating_sub(1));
    let mut props = xdr("cNvPr").with_attr("", "id", id.to_string()).with_attr("", "name", name);
    if let Some(id) = &chart.id {
        let mut made = Element::new(CREATION, "creationId").with_attr("", "id", id);
        made.declare(Some("a16"), CREATION);
        let ext = Element::new(ns::A, "ext").with_attr("", "uri", CREATION_URI).with_child(made);
        props.push(Element::new(ns::A, "extLst").with_child(ext));
    }
    alt::patch(&mut props, chart.alt.description().as_deref(), chart.alt.decorative);
    let frame = xdr("graphicFrame")
        .with_attr("", "macro", "")
        .with_child(xdr("nvGraphicFramePr").with_child(props).with_child(xdr("cNvGraphicFramePr")))
        .with_child(
            xdr("xfrm")
                .with_child(Element::new(ns::A, "off").with_attr("", "x", "0").with_attr("", "y", "0"))
                .with_child(Element::new(ns::A, "ext").with_attr("", "cx", "0").with_attr("", "cy", "0")),
        )
        .with_child(
            Element::new(ns::A, "graphic").with_child(Element::new(ns::A, "graphicData").with_attr("", "uri", CHART_URI).with_child(c)),
        );
    xdr("twoCellAnchor")
        .with_attr("", "editAs", "oneCell")
        .with_child(point("from", &from))
        .with_child(point("to", &to))
        .with_child(frame)
        .with_child(xdr("clientData"))
}

// Used hundreds of times to write a part: kept as functions, since copies of each add up.
#[inline(never)]
pub(super) fn cv(local: &str, v: impl Into<String>) -> Element {
    Element::new(ns::C, local).with_attr("", "val", v)
}

#[inline(never)]
pub(super) fn c(local: &str) -> Element {
    Element::new(ns::C, local)
}

fn color_el(color: &str) -> Element {
    if color.len() == 6 && color.chars().all(|c| c.is_ascii_hexdigit()) {
        Element::new(ns::A, "srgbClr").with_attr("", "val", color.to_ascii_uppercase())
    } else {
        Element::new(ns::A, "schemeClr").with_attr("", "val", color)
    }
}

#[inline(never)]
pub(super) fn solid(color: &str) -> Element {
    Element::new(ns::A, "solidFill").with_child(color_el(color))
}

fn str_cache(points: &[String]) -> Element {
    let mut cache = c("strCache").with_child(cv("ptCount", points.len().to_string()));
    for (i, p) in points.iter().enumerate() {
        cache.push(c("pt").with_attr("", "idx", i.to_string()).with_child(c("v").with_text(p.clone())));
    }
    cache
}

fn num_cache(points: &[Option<f64>]) -> Element {
    let mut cache = c("numCache").with_child(c("formatCode").with_text("General")).with_child(cv("ptCount", points.len().to_string()));
    for (i, p) in points.iter().enumerate() {
        if let Some(n) = p {
            cache.push(c("pt").with_attr("", "idx", i.to_string()).with_child(c("v").with_text(format_number(*n))));
        }
    }
    cache
}

pub(super) fn num_data(local: &str, f: Option<&str>, values: &[Option<f64>]) -> Element {
    match f {
        Some(f) => c(local).with_child(c("numRef").with_child(c("f").with_text(f)).with_child(num_cache(values))),
        None => {
            let mut lit = num_cache(values);
            lit.local = "numLit".into();
            c(local).with_child(lit)
        }
    }
}

fn str_data(local: &str, f: Option<&str>, texts: &[String]) -> Element {
    match f {
        Some(f) => c(local).with_child(c("strRef").with_child(c("f").with_text(f)).with_child(str_cache(texts))),
        None => {
            let mut lit = str_cache(texts);
            lit.local = "strLit".into();
            c(local).with_child(lit)
        }
    }
}

/// What a series shows now: its name, categories (text, or numbers for a scatter chart's x), values and bubble sizes.
#[derive(Default)]
pub struct SeriesData {
    pub name: Option<String>,
    pub cat_text: Vec<String>,
    pub cat_numbers: Option<Vec<Option<f64>>>,
    pub values: Vec<Option<f64>>,
    pub sizes: Vec<Option<f64>>,
}

/// `x`: its points have x values. With names alone for those they're counted 1, 2, 3, as text says.
fn series_data(s: &ChartSeries, sheets: &[Sheet], x: bool) -> SeriesData {
    let name = s
        .name_ref
        .as_deref()
        .and_then(|f| ref_texts(sheets, f))
        .and_then(|t| t.into_iter().next())
        .or_else(|| s.name.clone())
        .or_else(|| s.cache.name.clone());
    let cat_text = s.categories.as_deref().and_then(|f| ref_texts(sheets, f)).unwrap_or_else(|| s.cache.categories.clone());
    let numeric = s.categories.as_deref().and_then(|f| ref_numbers(sheets, f));
    let numeric = if x { numeric.or_else(|| Some(numbers(&cat_text))) } else { numeric };
    let cat_numbers = numeric.filter(|n| if x { n.iter().any(Option::is_some) } else { !n.is_empty() && n.iter().all(Option::is_some) });
    let values = ref_numbers(sheets, &s.values).unwrap_or_else(|| s.cache.values.clone());
    let sizes = s.sizes.as_deref().and_then(|f| ref_numbers(sheets, f)).unwrap_or_else(|| s.cache.sizes.clone());
    SeriesData { name, cat_text, cat_numbers, values, sizes }
}

/// The numbers of the first pair of axes, the second, and a surface's depth.
const AXES: [[&str; 2]; 2] = [["500000001", "500000002"], ["500000003", "500000004"]];
const AX_DEPTH: &str = "500000005";

/// A `c:title` of rich text at `sz` hundredths of a point, turned for a vertical axis.
fn rich_title(text: &str, sz: &str, vertical: bool) -> Element {
    let size = |e: Element| e.with_attr("", "sz", sz).with_attr("", "b", "0");
    let body = Element::new(ns::A, "bodyPr");
    let body = if vertical { body.with_attr("", "rot", "-5400000").with_attr("", "vert", "horz") } else { body };
    let p = Element::new(ns::A, "p").with_child(Element::new(ns::A, "pPr").with_child(size(Element::new(ns::A, "defRPr")))).with_child(
        Element::new(ns::A, "r")
            .with_child(size(Element::new(ns::A, "rPr").with_attr("", "lang", "en-US")))
            .with_child(Element::new(ns::A, "t").with_text(text)),
    );
    let rich = c("rich").with_child(body).with_child(Element::new(ns::A, "lstStyle")).with_child(p);
    c("title").with_child(c("tx").with_child(rich)).with_child(cv("overlay", "0"))
}

/// An outline `width` EMUs wide, or none.
#[inline(never)]
fn outline(width: &str, color: Option<&str>) -> Element {
    let ln = Element::new(ns::A, "ln").with_attr("", "w", width);
    match color {
        Some(color) => ln.with_child(solid(color)),
        None => ln.with_child(Element::new(ns::A, "noFill")),
    }
}

/// A fresh `chartSpace` for a chart, with caches from the sheets' values.
pub fn chart_space(chart: &Chart, sheets: &[Sheet]) -> Element {
    new_space(chart, Some(sheets))
}

/// A fresh `chartSpace`. Without `sheets` it only says how the chart is drawn, not what its cells have.
pub(super) fn new_space(chart: &Chart, sheets: Option<&[Sheet]>) -> Element {
    let mut root = c("chartSpace");
    root.declare(Some("c"), ns::C);
    root.declare(Some("a"), ns::A);
    root.declare(Some("r"), ns::R);
    root.push(cv("roundedCorners", "0"));
    let mut ch = c("chart");
    if let Some(title) = chart.title.as_deref().filter(|t| !t.trim().is_empty()) {
        ch.push(rich_title(title, "1400", false));
        ch.push(cv("autoTitleDeleted", "0"));
    } else {
        ch.push(cv("autoTitleDeleted", "1"));
    }
    if chart.kind == ChartKind::Surface {
        // From above, or turned and tilted as Excel does.
        let flat = matches!(chart.variant, ChartVariant::Contour | ChartVariant::WireContour);
        let [tilt, turn, depth] = if flat { ["90", "0", "0"] } else { ["15", "20", "30"] };
        ch.push(
            c("view3D")
                .with_child(cv("rotX", tilt))
                .with_child(cv("rotY", turn))
                .with_child(cv("rAngAx", "0"))
                .with_child(cv("perspective", depth)),
        );
    }
    let mut plot = c("plotArea").with_child(c("layout"));
    let plots = chart.plots_in_order();
    for (how, members) in &plots {
        plot.push(new_plot(chart, *how, members, sheets));
    }
    for second in [false, true] {
        let kinds: Vec<&SeriesPlot> = plots.iter().map(|(p, _)| p).filter(|p| p.second == second).collect();
        if kinds.iter().any(|p| p.kind.has_axes()) {
            plot.children.extend(new_axes(chart, &kinds, second).into_iter().map(Node::Element));
        }
    }
    ch.push(plot);
    if let Some(pos) = chart.legend {
        ch.push(new_legend(pos));
    }
    ch.push(cv("plotVisOnly", "1"));
    ch.push(cv("dispBlanksAs", "gap"));
    root.push(ch);
    root.push(c("spPr").with_child(solid("FFFFFF")).with_child(outline("9525", Some("D9D9D9"))));
    root
}

/// One of a chart's plots, with the series that are its `members`.
fn new_plot(chart: &Chart, how: SeriesPlot, members: &[usize], sheets: Option<&[Sheet]>) -> Element {
    let kind = if how.kind == ChartKind::Other { ChartKind::Column } else { how.kind };
    let variant = chart.variant.of(kind);
    let flat = matches!(variant, ChartVariant::Contour | ChartVariant::WireContour);
    let split = matches!(variant, ChartVariant::PieOfPie | ChartVariant::BarOfPie);
    let mut group = c(match kind {
        ChartKind::Column | ChartKind::Bar | ChartKind::Other => "barChart",
        ChartKind::Line => "lineChart",
        ChartKind::Area => "areaChart",
        ChartKind::Pie if split => "ofPieChart",
        ChartKind::Pie => "pieChart",
        ChartKind::Doughnut => "doughnutChart",
        ChartKind::Scatter => "scatterChart",
        ChartKind::Radar => "radarChart",
        ChartKind::Stock => "stockChart",
        ChartKind::Bubble => "bubbleChart",
        ChartKind::Surface if flat => "surfaceChart",
        ChartKind::Surface => "surface3DChart",
    });
    match kind {
        ChartKind::Column | ChartKind::Bar => {
            group.push(cv("barDir", if kind == ChartKind::Bar { "bar" } else { "col" }));
            group.push(cv("grouping", grouping_code(kind, how.grouping)));
        }
        ChartKind::Line | ChartKind::Area => {
            group.push(cv("grouping", grouping_code(kind, how.grouping)));
        }
        ChartKind::Scatter => {
            group.push(cv("scatterStyle", "lineMarker"));
        }
        ChartKind::Radar => {
            group.push(cv("radarStyle", if variant == ChartVariant::Filled { "filled" } else { "marker" }));
        }
        ChartKind::Surface => {
            let lines = matches!(variant, ChartVariant::Wireframe | ChartVariant::WireContour);
            group.push(cv("wireframe", if lines { "1" } else { "0" }));
        }
        ChartKind::Pie if split => {
            group.push(cv("ofPieType", if variant == ChartVariant::BarOfPie { "bar" } else { "pie" }));
        }
        _ => {}
    }
    if !matches!(kind, ChartKind::Stock | ChartKind::Surface) {
        group.push(cv("varyColors", if kind.has_axes() { "0" } else { "1" }));
    }
    for (place, &i) in members.iter().enumerate() {
        group.push(new_series(&chart.series[i], i, (kind, variant), (place, members.len()), sheets));
    }
    match kind {
        ChartKind::Column | ChartKind::Bar => {
            group.push(cv("gapWidth", "150"));
            if how.grouping != ChartGrouping::Standard {
                group.push(cv("overlap", "100"));
            }
        }
        ChartKind::Line => {
            group.push(cv("marker", "1"));
        }
        ChartKind::Stock => {
            group.push(c("hiLowLines").with_child(c("spPr").with_child(outline("9525", Some("404040")))));
            if members.len() == 4 {
                let bar = |local: &str, color: &str| {
                    c(local).with_child(c("spPr").with_child(solid(color)).with_child(outline("9525", Some("404040"))))
                };
                let bars = c("upDownBars").with_child(cv("gapWidth", "150"));
                group.push(bars.with_child(bar("upBars", "FFFFFF")).with_child(bar("downBars", "404040")));
            }
        }
        ChartKind::Bubble => {
            group.push(cv("bubbleScale", "100"));
            group.push(cv("showNegBubbles", "0"));
        }
        ChartKind::Pie if split => {
            group.push(cv("gapWidth", "100"));
            group.push(cv("secondPieSize", "75"));
            group.push(c("serLines").with_child(c("spPr").with_child(outline("9525", Some("A6A6A6")))));
        }
        ChartKind::Pie => {
            group.push(cv("firstSliceAng", "0"));
        }
        ChartKind::Doughnut => {
            group.push(cv("firstSliceAng", "0"));
            group.push(cv("holeSize", "55"));
        }
        _ => {}
    }
    if kind.has_axes() {
        let ids = AXES[usize::from(how.second)].into_iter().chain((kind == ChartKind::Surface).then_some(AX_DEPTH));
        group.children.extend(ids.map(|id| Node::Element(cv("axId", id))));
    }
    group
}

/// The `i`-th series, `place` being its place in its plot and how many are there.
fn new_series(
    s: &ChartSeries,
    i: usize,
    (kind, variant): (ChartKind, ChartVariant),
    place: (usize, usize),
    sheets: Option<&[Sheet]>,
) -> Element {
    let x = kind.has_x();
    let d = sheets.map_or_else(SeriesData::default, |sheets| series_data(s, sheets, x));
    let mut ser = c("ser").with_child(cv("idx", i.to_string())).with_child(cv("order", i.to_string()));
    match (&s.name_ref, &d.name) {
        (Some(f), name) => {
            ser.push(c("tx").with_child(
                c("strRef").with_child(c("f").with_text(f.clone())).with_child(str_cache(&[name.clone().unwrap_or_default()])),
            ));
        }
        (None, Some(name)) => {
            ser.push(c("tx").with_child(c("v").with_text(name.clone())));
        }
        (None, None) => {}
    }
    let unmarked = || c("marker").with_child(cv("symbol", "none"));
    let line = |width: &str, color: &str| {
        c("spPr").with_child(outline(width, Some(color)).with_attr("", "cap", "rnd").with_child(Element::new(ns::A, "round")))
    };
    match (kind, &s.color) {
        (ChartKind::Scatter, _) => {
            ser.push(c("spPr").with_child(outline("19050", None)));
        }
        (ChartKind::Stock, _) => {
            ser.push(c("spPr").with_child(outline("28575", None)));
        }
        (ChartKind::Bubble, color) => {
            // See-through, since they can be over each other.
            let mut fill = color_el(color.as_deref().unwrap_or(&format!("accent{}", i % 6 + 1)));
            fill.push(Element::new(ns::A, "alpha").with_attr("", "val", "75000"));
            ser.push(c("spPr").with_child(Element::new(ns::A, "solidFill").with_child(fill)));
        }
        (ChartKind::Line, Some(color)) => {
            ser.push(line("28575", color));
        }
        (ChartKind::Radar, Some(color)) if variant != ChartVariant::Filled => {
            ser.push(line("28575", color));
        }
        (ChartKind::Surface, _) | (_, None) => {}
        (_, Some(color)) => {
            ser.push(c("spPr").with_child(solid(color)));
        }
    }
    let marked = |symbol: &str, size: &str| {
        let mut marker = c("marker").with_child(cv("symbol", symbol)).with_child(cv("size", size));
        if let Some(color) = &s.color {
            marker.push(c("spPr").with_child(solid(color)).with_child(Element::new(ns::A, "ln").with_child(solid(color))));
        }
        marker
    };
    match kind {
        ChartKind::Column | ChartKind::Bar | ChartKind::Bubble => {
            ser.push(cv("invertIfNegative", "0"));
        }
        ChartKind::Line => {
            ser.push(unmarked());
        }
        // Without an opening price, a tick shows where it closed.
        ChartKind::Stock if place == (2, 3) => {
            ser.push(marked("dot", "5"));
        }
        ChartKind::Stock => {
            ser.push(unmarked());
        }
        ChartKind::Radar if variant == ChartVariant::Markers => {
            ser.push(marked("circle", "5"));
        }
        ChartKind::Radar if variant == ChartVariant::Plain => {
            ser.push(unmarked());
        }
        ChartKind::Scatter => {
            ser.push(marked("circle", "5"));
        }
        _ => {}
    }
    chart_plots::new_trends(&mut ser, s, kind, sheets);
    let cat_local = if x { "xVal" } else { "cat" };
    if s.categories.is_some() || !d.cat_text.is_empty() {
        ser.push(match &d.cat_numbers {
            Some(n) => num_data(cat_local, s.categories.as_deref(), n),
            None => str_data(cat_local, s.categories.as_deref(), &d.cat_text),
        });
    }
    let values_ref = (!s.values.trim().is_empty()).then_some(s.values.as_str());
    ser.push(num_data(if x { "yVal" } else { "val" }, values_ref, &d.values));
    match kind {
        ChartKind::Line | ChartKind::Scatter => {
            ser.push(cv("smooth", "0"));
        }
        ChartKind::Bubble => {
            if s.sizes.is_some() || !d.sizes.is_empty() {
                ser.push(num_data("bubbleSize", s.sizes.as_deref(), &d.sizes));
            }
            ser.push(cv("bubble3D", if variant == ChartVariant::Shaded { "1" } else { "0" }));
        }
        _ => {}
    }
    ser
}

/// The axes of the plots on a chart's first pair, or its second, which only shows its values, on the other side.
fn new_axes(chart: &Chart, plots: &[&SeriesPlot], second: bool) -> Vec<Element> {
    let has = |kind: ChartKind| plots.iter().any(|p| p.kind == kind);
    let [cat_id, val_id] = AXES[usize::from(second)];
    let bar = has(ChartKind::Bar);
    let across = plots.iter().all(|p| p.kind.has_x());
    let round = has(ChartKind::Radar);
    let (cat_pos, val_pos) = match (bar, second) {
        (true, false) => ("l", "b"),
        (true, true) => ("l", "t"),
        (false, false) => ("b", "l"),
        (false, true) => ("b", "r"),
    };
    let gridlines = || c("majorGridlines").with_child(c("spPr").with_child(outline("9525", Some("D9D9D9"))));
    let axis_line = || c("spPr").with_child(outline("9525", Some("BFBFBF")));
    let num_fmt =
        |code: &str| c("numFmt").with_attr("", "formatCode", code).with_attr("", "sourceLinked", if code == "General" { "1" } else { "0" });
    let ticks = |e: Element| {
        e.with_child(cv("majorTickMark", "none")).with_child(cv("minorTickMark", "none")).with_child(cv("tickLblPos", "nextTo"))
    };
    let axis_head = |local: &str, id: &str, pos: &str, gone: bool| {
        c(local)
            .with_child(cv("axId", id))
            .with_child(c("scaling").with_child(cv("orientation", "minMax")))
            .with_child(cv("delete", if gone { "1" } else { "0" }))
            .with_child(cv("axPos", pos))
    };
    // An axis's title sits where the axis is: along the bottom, or turned beside it.
    let axis_title = |t: &Option<String>, pos: &str| {
        t.as_deref().filter(|t| !t.trim().is_empty() && !round).map(|t| rich_title(t, "1000", matches!(pos, "l" | "r")))
    };
    let mut first = axis_head(if across { "valAx" } else { "catAx" }, cat_id, cat_pos, second);
    if round {
        first.push(gridlines());
    }
    if let Some(t) = axis_title(&chart.cat_title, cat_pos).filter(|_| !second) {
        first.push(t);
    }
    let first = ticks(first.with_child(num_fmt("General")))
        .with_child(axis_line())
        .with_child(cv("crossAx", val_id))
        .with_child(cv("crosses", "autoZero"));
    let first = if across {
        first.with_child(cv("crossBetween", "midCat"))
    } else {
        first
            .with_child(cv("auto", "1"))
            .with_child(cv("lblAlgn", "ctr"))
            .with_child(cv("lblOffset", "100"))
            .with_child(cv("noMultiLvlLbl", "0"))
    };
    let percent = plots.iter().all(|p| p.grouping == ChartGrouping::PercentStacked);
    let mut values = axis_head("valAx", val_id, val_pos, false);
    if !second {
        values.push(gridlines());
    }
    if let Some(t) = axis_title(if second { &chart.second_title } else { &chart.val_title }, val_pos) {
        values.push(t);
    }
    // Only a point's own x, or a surface's edge, is on the other axis's ends.
    let edges = across || has(ChartKind::Surface);
    let values = ticks(values.with_child(num_fmt(if percent { "0%" } else { "General" })))
        .with_child(c("spPr").with_child(Element::new(ns::A, "ln").with_child(Element::new(ns::A, "noFill"))))
        .with_child(cv("crossAx", cat_id))
        .with_child(cv("crosses", if second { "max" } else { "autoZero" }))
        .with_child(cv("crossBetween", if edges { "midCat" } else { "between" }));
    let mut out = vec![first, values];
    if has(ChartKind::Surface) {
        let depth = ticks(axis_head("serAx", AX_DEPTH, "b", false)).with_child(axis_line());
        out.push(depth.with_child(cv("crossAx", cat_id)).with_child(cv("crosses", "autoZero")));
    }
    out
}

/// The series a chart would show, worked out from the sheets' values now (or the file's caches). `x` says its
/// points have x values.
pub fn series_values(s: &ChartSeries, sheets: &[Sheet], x: bool) -> SeriesData {
    series_data(s, sheets, x)
}
