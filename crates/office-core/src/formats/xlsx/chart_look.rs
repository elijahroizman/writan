//! How a chart part says to draw a chart, beyond what [`Chart`](crate::model::Chart) holds: the
//! kinds in a combination chart, axis limits, and fills and lines. Only drawn, never written:
//! saving keeps the part this was read from, in its series' new colors, or writes a plain one.

use super::chart::{legend_position, plot_kind, val};
use super::chart_plots::variant_of;
use crate::drawing::{Color, Fill, Line};
use crate::model::{
    AxisLook, ChartGrouping, ChartKind, ChartLook, DateSteps, GroupExtra, GroupLook, Ink, LabelLook, LegendPosition, SeriesLook, Stroke,
    TimeUnit, TrendLook, UpDown,
};
use crate::xml::{ns, Element};

pub(super) fn read_look(root: &Element) -> Option<ChartLook> {
    let chart = root.child(ns::C, "chart")?;
    let plot = chart.child(ns::C, "plotArea")?;
    let mut look = ChartLook {
        blanks: val(chart, "dispBlanksAs").map(str::to_string),
        plots_hidden: chart.child(ns::C, "plotVisOnly").is_some() && !on(chart, "plotVisOnly"),
        ..Default::default()
    };
    let mut series: Vec<(u32, SeriesLook)> = Vec::new();
    for g in plot.elements().filter(|e| e.in_ns(ns::C) && e.local.ends_with("Chart")) {
        let (kind, grouping) = plot_kind(g);
        let mut ids = g.children_named(ns::C, "axId").filter_map(|a| a.attr("val"));
        let mut axis = || {
            let id = ids.next()?;
            plot.elements().find(|e| e.in_ns(ns::C) && e.local.ends_with("Ax") && val(e, "axId") == Some(id))
        };
        let (x, y) = (axis(), axis());
        // Scatter charts list x first; in others the value axis is the one of that kind.
        let (x, y) = if !kind.has_x() && x.is_some_and(|a| a.local == "valAx") { (y, x) } else { (x, y) };
        for s in g.children_named(ns::C, "ser") {
            // As `read_chart` orders them.
            let order = val(s, "order").and_then(|v| v.parse().ok()).unwrap_or(series.len() as u32);
            series.push((order, read_series_look(s, g, look.groups.len())));
        }
        let (across, mut up) = (x.map(read_axis).unwrap_or_default(), y.map(read_axis).unwrap_or_default());
        // Numbers can be at an end of the other axis, whichever way that runs, and not beside their own.
        match y.and_then(|a| val(a, "tickLblPos")) {
            Some("high") => up.far = !across.reversed,
            Some("low") => up.far = across.reversed,
            _ => {}
        }
        look.groups.push(GroupLook {
            kind,
            grouping,
            variant: variant_of(g),
            extra: Some(read_extra(chart, g)).filter(|e| *e != GroupExtra::default()).map(Box::new),
            x: across,
            y: up,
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
        look.legend = Some(legend(chart, &mut look));
    }
    Some(look)
}

/// What a group has that only some kinds do.
fn read_extra(chart: &Element, g: &Element) -> GroupExtra {
    let lines = |local: &str| g.child(ns::C, local).map(read_stroke);
    let up_down = g.child(ns::C, "upDownBars").map(|b| {
        let bar = |local: &str| {
            let bar = b.child(ns::C, local);
            let props = bar.and_then(|b| b.child(ns::C, "spPr"));
            (ink(props.and_then(Fill::in_children)), bar.map(read_stroke).unwrap_or_default())
        };
        let ((up, up_line), (down, down_line)) = (bar("upBars"), bar("downBars"));
        UpDown { gap: number(b, "gapWidth").map_or(150.0, |v| v.clamp(0.0, 500.0)), up, down, up_line, down_line }
    });
    let surface = matches!(g.local.as_str(), "surfaceChart" | "surface3DChart");
    let bands = g.child(ns::C, "bandFmts").into_iter().flat_map(|b| b.children_named(ns::C, "bandFmt"));
    let view = chart.child(ns::C, "view3D").filter(|_| surface);
    GroupExtra {
        high_low: lines("hiLowLines"),
        drop: lines("dropLines"),
        up_down,
        scale: number(g, "bubbleScale").filter(|v| *v != 100.0).map(|v| v.clamp(0.0, 300.0)),
        widths: val(g, "sizeRepresents") == Some("w"),
        negative: on(g, "showNegBubbles"),
        bands: bands
            .filter_map(|b| Some((val(b, "idx")?.parse().ok()?, ink(b.child(ns::C, "spPr").and_then(Fill::in_children))?)))
            .collect(),
        view: view.map(|v| (number(v, "rotY").unwrap_or(20.0), number(v, "rotX").unwrap_or(15.0))),
    }
}

/// The line something's `spPr` gives it.
fn read_stroke(el: &Element) -> Stroke {
    let ln = el.child(ns::C, "spPr").and_then(|p| p.child(ns::A, "ln"));
    let line = ln.map(Line::parse).unwrap_or_default();
    Stroke {
        ink: ink(ln.and_then(Fill::in_children)),
        width: line.width.map(|w| w.0 as f64 / 9525.0).filter(|w| *w > 0.0),
        dash: line.dash.filter(|d| d != "solid"),
    }
}

/// The series the legend lists, in its order. Entries the author deleted count places in that order,
/// and trendlines come after all the series.
fn legend(chart: &Element, look: &mut ChartLook) -> Vec<usize> {
    let gone: Vec<usize> = chart
        .child(ns::C, "legend")
        .into_iter()
        .flat_map(|l| l.children_named(ns::C, "legendEntry"))
        .filter(|e| on(e, "delete"))
        .filter_map(|e| val(e, "idx")?.parse().ok())
        .collect();
    let order = look.legend_order(LegendPosition::beside(legend_position(chart)));
    let trends = look.series.iter_mut().flat_map(|s| &mut s.trends);
    trends.enumerate().filter(|(i, _)| gone.contains(&(order.len() + i))).for_each(|(_, t)| t.unlisted = true);
    order.into_iter().enumerate().filter(|(i, _)| !gone.contains(i)).map(|(_, s)| s).collect()
}

pub(super) fn number(el: &Element, local: &str) -> Option<f64> {
    val(el, local)?.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// A yes-or-no element, which says yes when it has no `val`.
pub(super) fn on(el: &Element, local: &str) -> bool {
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
        deleted: on(ax, "delete"),
        far: matches!(val(ax, "axPos"), Some("r" | "t")),
        format: format_code(ax),
        dates: (ax.local == "dateAx").then(|| DateSteps { base: time_unit(ax, "baseTimeUnit"), major: time_unit(ax, "majorTimeUnit") }),
    }
}

fn time_unit(ax: &Element, local: &str) -> Option<TimeUnit> {
    match val(ax, local)? {
        "days" => Some(TimeUnit::Days),
        "months" => Some(TimeUnit::Months),
        "years" => Some(TimeUnit::Years),
        _ => None,
    }
}

/// A `numFmt` that says more than General. One linked to the cells holds a copy of their format.
fn format_code(el: &Element) -> Option<String> {
    el.child(ns::C, "numFmt")?.attr("formatCode").filter(|f| !f.is_empty() && !f.eq_ignore_ascii_case("general")).map(str::to_string)
}

fn read_label(el: &Element) -> Option<LabelLook> {
    if on(el, "delete") {
        return None;
    }
    let linked = el.child(ns::C, "numFmt").and_then(|f| f.attr("sourceLinked")).and_then(crate::units::parse_bool) == Some(true);
    let label = LabelLook {
        series: on(el, "showSerName"),
        category: on(el, "showCatName"),
        value: on(el, "showVal"),
        percent: on(el, "showPercent"),
        text: el.path(ns::C, &["tx", "rich"]).map(Element::text).map(|t| t.trim().to_string()).filter(|t| !t.is_empty()),
        format: format_code(el).filter(|_| !linked),
        place: val(el, "dLblPos").map(str::to_string),
    };
    label.says_something().then_some(label)
}

/// What a series' line is drawn with, and whether its points have markers.
pub(super) fn strokes(s: &Element, g: &Element) -> (Option<Ink>, bool) {
    let line = s.child(ns::C, "spPr").and_then(|p| p.child(ns::A, "ln")).and_then(Fill::in_children);
    let symbol = s.child(ns::C, "marker").and_then(|m| val(m, "symbol"));
    let styled = |on: &[&str]| val(g, "scatterStyle").is_none_or(|v| on.contains(&v));
    let scatter = g.local == "scatterChart";
    let line = match ink(line) {
        // A scatter chart of the "markers only" style has lines where a series asks for one.
        None if scatter && !styled(&["line", "lineMarker", "smooth", "smoothMarker"]) => Some(Ink::None),
        l => l,
    };
    let marker = match symbol {
        Some(m) => m != "none",
        None if scatter => styled(&["marker", "lineMarker", "smoothMarker"]),
        None if g.local == "radarChart" => val(g, "radarStyle") == Some("marker"),
        None => on(g, "marker"),
    };
    (line, marker)
}

fn read_series_look(s: &Element, g: &Element, group: usize) -> SeriesLook {
    let props = s.child(ns::C, "spPr");
    let line = props.and_then(|p| p.child(ns::A, "ln")).map(Line::parse).unwrap_or_default();
    let (stroke, marked) = strokes(s, g);
    let marker = s.child(ns::C, "marker");
    let symbol = marker.and_then(|m| val(m, "symbol"));
    let labels = s.child(ns::C, "dLbls").or_else(|| g.child(ns::C, "dLbls"));
    SeriesLook {
        group,
        index: val(s, "idx").and_then(|v| v.parse().ok()).unwrap_or(0),
        fill: ink(props.and_then(Fill::in_children)),
        line: stroke,
        width: line.width.map(|w| w.0 as f64 / 9525.0).filter(|w| *w > 0.0),
        dash: line.dash.filter(|d| d != "solid"),
        marker: marked,
        symbol: symbol.filter(|s| marked && !matches!(*s, "none" | "circle" | "auto")).map(str::to_string),
        size: marker.and_then(|m| number(m, "size")).filter(|_| marked).map(|v| v.clamp(2.0, 72.0)),
        smooth: on(s, "smooth"),
        trends: s
            .children_named(ns::C, "trendline")
            .map(|t| {
                let format = t.child(ns::C, "trendlineLbl").and_then(format_code);
                TrendLook { line: read_stroke(t), format, unlisted: false }
            })
            .collect(),
        errors: s.children_named(ns::C, "errBars").map(read_stroke).collect(),
        marker_fill: marker.and_then(|m| m.child(ns::C, "spPr")).and_then(|p| {
            // A dash or a cross is all line.
            let line = matches!(symbol, Some("dash" | "x" | "plus" | "star"));
            ink(if line { p.child(ns::A, "ln").and_then(Fill::in_children) } else { Fill::in_children(p) })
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
