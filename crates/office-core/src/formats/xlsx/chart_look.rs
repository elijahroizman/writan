//! How a chart part says to draw a chart, beyond what [`Chart`](crate::model::Chart) holds: the
//! kinds in a combination chart, axis limits, and fills and lines. Only drawn, never written:
//! saving keeps the part this was read from.

use super::chart::{group_kind, val};
use crate::drawing::{Color, Fill, Line};
use crate::model::{AxisLook, ChartGrouping, ChartKind, ChartLook, FrameLook, GroupLook, Ink, LabelLook, SeriesLook};
use crate::xml::{ns, Element};

pub(super) fn read_look(root: &Element) -> Option<ChartLook> {
    let chart = root.child(ns::C, "chart")?;
    let plot = chart.child(ns::C, "plotArea")?;
    let mut look = ChartLook { blanks: val(chart, "dispBlanksAs").map(str::to_string), ..Default::default() };
    let mut series: Vec<(u32, SeriesLook)> = Vec::new();
    for g in plot.elements().filter(|e| e.in_ns(ns::C) && e.local.ends_with("Chart")) {
        let (kind, grouping) = group_kind(g);
        let mut ids = g.children_named(ns::C, "axId").filter_map(|a| a.attr("val"));
        let mut axis = || {
            let id = ids.next()?;
            plot.elements().find(|e| e.in_ns(ns::C) && e.local.ends_with("Ax") && val(e, "axId") == Some(id))
        };
        let (x, y) = (axis(), axis());
        let scatter = kind == ChartKind::Scatter;
        // Scatter charts list x first; in others the value axis is the one of that kind.
        let (x, y) = if !scatter && x.is_some_and(|a| a.local == "valAx") { (y, x) } else { (x, y) };
        for s in g.children_named(ns::C, "ser") {
            // As `read_chart` orders them.
            let order = val(s, "order").and_then(|v| v.parse().ok()).unwrap_or(series.len() as u32);
            series.push((order, read_series_look(s, g, kind, look.groups.len())));
        }
        look.groups.push(GroupLook {
            kind,
            grouping,
            x: x.map(read_axis).unwrap_or_default(),
            y: y.map(read_axis).unwrap_or_default(),
            gap: number(g, "gapWidth").map(|v| v.clamp(0.0, 500.0)),
            overlap: number(g, "overlap").map(|v| v.clamp(-100.0, 100.0)).unwrap_or(if grouping == ChartGrouping::Standard {
                0.0
            } else {
                100.0
            }),
            between: !y.is_some_and(|a| val(a, "crossBetween") == Some("midCat")),
        });
    }
    series.sort_by_key(|(o, _)| *o);
    look.series = series.into_iter().map(|(_, s)| s).collect();
    if !matches!(look.groups.first()?.kind, ChartKind::Pie | ChartKind::Doughnut) {
        look.legend = Some(legend(chart, &look));
    }
    let paper = root.child(ns::C, "spPr");
    look.frame = FrameLook {
        fill: ink(paper.and_then(Fill::in_children)),
        line: ink(paper.and_then(|p| p.child(ns::A, "ln")).and_then(Fill::in_children)),
        plot: read_layout(plot),
        inner: plot.path(ns::C, &["layout", "manualLayout"]).is_some_and(|l| val(l, "layoutTarget") == Some("inner")),
        legend: chart.child(ns::C, "legend").and_then(read_layout),
    };
    Some(look)
}

/// Where the author dragged a part of the chart to: left, top, width and height.
fn read_layout(el: &Element) -> Option<[f64; 4]> {
    let l = el.path(ns::C, &["layout", "manualLayout"])?;
    if val(l, "xMode") != Some("edge") || val(l, "yMode") != Some("edge") {
        return None;
    }
    let at = [number(l, "x")?, number(l, "y")?, number(l, "w")?, number(l, "h")?];
    (at.iter().all(|v| (-0.5..=1.5).contains(v)) && at[2] > 0.02 && at[3] > 0.02).then_some(at)
}

/// The series the legend lists, in its order: kind by kind, and beside the chart a stack's from the
/// top down. Entries the author deleted count places in that order.
fn legend(chart: &Element, look: &ChartLook) -> Vec<usize> {
    let depth = |k: ChartKind| match k {
        ChartKind::Area => 0,
        ChartKind::Column | ChartKind::Bar => 1,
        ChartKind::Line => 2,
        _ => 3,
    };
    let legend = chart.child(ns::C, "legend");
    let beside = legend.is_some_and(|l| matches!(val(l, "legendPos"), None | Some("r" | "l" | "tr")));
    let mut groups: Vec<_> = look.groups.iter().enumerate().collect();
    groups.sort_by_key(|(_, g)| depth(g.kind));
    let mut order = Vec::new();
    for (i, g) in groups {
        let mut own: Vec<usize> = (0..look.series.len()).filter(|&s| look.series[s].group == i).collect();
        if beside && g.grouping != ChartGrouping::Standard && matches!(g.kind, ChartKind::Column | ChartKind::Area) {
            own.reverse();
        }
        order.extend(own);
    }
    let gone: Vec<usize> = legend
        .into_iter()
        .flat_map(|l| l.children_named(ns::C, "legendEntry"))
        .filter(|e| on(e, "delete"))
        .filter_map(|e| val(e, "idx")?.parse().ok())
        .collect();
    order.into_iter().enumerate().filter(|(i, _)| !gone.contains(i)).map(|(_, s)| s).collect()
}

fn number(el: &Element, local: &str) -> Option<f64> {
    val(el, local)?.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// A yes-or-no element, which says yes when it has no `val`.
fn on(el: &Element, local: &str) -> bool {
    el.child(ns::C, local).is_some_and(|e| e.attr("val").and_then(crate::units::parse_bool).unwrap_or(true))
}

fn read_axis(ax: &Element) -> AxisLook {
    let scaling = ax.child(ns::C, "scaling");
    let limit = |k: &str| scaling.and_then(|s| number(s, k));
    let log = limit("logBase").filter(|v| *v > 1.0);
    let ok = |v: &f64| log.is_none() || *v > 0.0;
    let (min, max) = (limit("min").filter(ok), limit("max").filter(ok));
    // Limits the wrong way round are none at all.
    let (min, max) = if min.zip(max).is_some_and(|(a, b)| a >= b) { (None, None) } else { (min, max) };
    AxisLook {
        id: val(ax, "axId").unwrap_or_default().to_string(),
        categories: ax.local != "valAx",
        min,
        max,
        unit: number(ax, "majorUnit").filter(|v| *v > 0.0),
        log,
        reversed: scaling.is_some_and(|s| val(s, "orientation") == Some("maxMin")),
        hidden: on(ax, "delete") || val(ax, "tickLblPos") == Some("none"),
        far: matches!(val(ax, "axPos"), Some("r" | "t")),
        format: format_code(ax),
    }
}

/// A `numFmt` that says more than General. One linked to the cells holds a copy of their format.
fn format_code(el: &Element) -> Option<String> {
    el.child(ns::C, "numFmt")?.attr("formatCode").filter(|f| !f.is_empty() && !f.eq_ignore_ascii_case("general")).map(str::to_string)
}

fn visit<'a>(el: &'a Element, f: &mut impl FnMut(&'a Element)) {
    el.elements().for_each(|e| {
        f(e);
        visit(e, f);
    });
}

fn read_label(el: &Element) -> Option<LabelLook> {
    if on(el, "delete") {
        return None;
    }
    let linked = el.child(ns::C, "numFmt").and_then(|f| f.attr("sourceLinked")).and_then(crate::units::parse_bool) == Some(true);
    let rich = el.path(ns::C, &["tx", "rich"]);
    let mut fields = Vec::new();
    rich.into_iter().for_each(|r| visit(r, &mut |e| fields.extend(e.attr("type").filter(|_| e.is(ns::A, "fld")))));
    let shows = |flag: &str, field: &str| if rich.is_some() { fields.contains(&field) } else { on(el, flag) };
    let mut cells = fields.contains(&"CELLRANGE");
    el.children_named(ns::C, "extLst").for_each(|l| {
        visit(l, &mut |e| cells |= e.local == "showDataLabelsRange" && e.attr("val").and_then(crate::units::parse_bool) == Some(true))
    });
    let label = LabelLook {
        series: shows("showSerName", "SERIESNAME"),
        category: shows("showCatName", "CATEGORYNAME"),
        value: shows("showVal", "VALUE"),
        percent: shows("showPercent", "PERCENTAGE"),
        cells,
        text: rich.filter(|_| fields.is_empty()).map(Element::text).map(|t| t.trim().to_string()).filter(|t| !t.is_empty()),
        format: format_code(el).filter(|_| !linked),
        place: val(el, "dLblPos").map(str::to_string),
    };
    label.says_something().then_some(label)
}

fn read_series_look(s: &Element, g: &Element, kind: ChartKind, group: usize) -> SeriesLook {
    let props = s.child(ns::C, "spPr");
    let line = props.and_then(|p| p.child(ns::A, "ln")).map(Line::parse).unwrap_or_default();
    let marker = s.child(ns::C, "marker");
    let symbol = marker.and_then(|m| val(m, "symbol"));
    let styled = |on: &[&str]| val(g, "scatterStyle").is_none_or(|v| on.contains(&v));
    let scatter = kind == ChartKind::Scatter;
    let mut cell_labels = Vec::new();
    s.children_named(ns::C, "extLst").for_each(|l| {
        visit(l, &mut |e| {
            if e.local == "dlblRangeCache" {
                cell_labels.extend(
                    e.children_named(ns::C, "pt").filter_map(|p| Some((p.attr("idx")?.parse().ok()?, p.child(ns::C, "v")?.text()))),
                );
            }
        })
    });
    let labels = s.child(ns::C, "dLbls").or_else(|| g.child(ns::C, "dLbls"));
    SeriesLook {
        group,
        index: val(s, "idx").and_then(|v| v.parse().ok()).unwrap_or(0),
        fill: ink(props.and_then(Fill::in_children)),
        line: match ink(line.fill) {
            // A scatter chart of the "markers only" style has lines where a series asks for one.
            None if scatter && !styled(&["line", "lineMarker", "smooth", "smoothMarker"]) => Some(Ink::None),
            l => l,
        },
        width: line.width.map(|w| w.0 as f64 / 9525.0).filter(|w| *w > 0.0),
        dash: line.dash.filter(|d| d != "solid"),
        marker: match symbol {
            Some(m) => m != "none",
            None if scatter => styled(&["marker", "lineMarker", "smoothMarker"]),
            None => on(g, "marker"),
        },
        // A dash or a cross is all line.
        symbol: symbol.filter(|s| !matches!(*s, "none" | "auto" | "circle")).map(str::to_string),
        marker_fill: marker.and_then(|m| m.child(ns::C, "spPr")).and_then(|p| {
            let line = p.child(ns::A, "ln").and_then(Fill::in_children);
            let fill = Fill::in_children(p).filter(|_| !matches!(symbol, Some("dash" | "dot" | "x" | "plus" | "star")));
            ink(fill.or(line))
        }),
        points: s
            .children_named(ns::C, "dPt")
            .filter_map(|p| {
                let i = val(p, "idx")?.parse().ok()?;
                Some((i, ink(p.child(ns::C, "spPr").and_then(Fill::in_children))?))
            })
            .collect(),
        label: labels.and_then(read_label),
        own_labels: labels
            .into_iter()
            .flat_map(|l| l.children_named(ns::C, "dLbl"))
            .filter_map(|l| Some((val(l, "idx")?.parse().ok()?, read_label(l))))
            .collect(),
        cell_labels,
    }
}

/// What a fill paints with. A gradient, pattern or picture is drawn in its first color.
fn ink(fill: Option<Fill>) -> Option<Ink> {
    fn first(el: &Element) -> Option<Color> {
        Color::in_drawingml(el).or_else(|| el.elements().find_map(first))
    }
    match fill? {
        // A pattern lets the paper through.
        Fill::Other { xml } if xml.local == "pattFill" => first(&xml).map(|c| Ink::Color(c.with("alpha", 50_000))),
        Fill::None => Some(Ink::None),
        Fill::Solid { color } => Some(Ink::Color(color)),
        Fill::Other { xml } => first(&xml).map(Ink::Color),
    }
}
