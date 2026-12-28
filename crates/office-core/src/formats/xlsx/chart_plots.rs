//! What a chart part holds beyond one kind of series: the plots of a combination chart and their two
//! pairs of axes, the look a kind has, trendlines and error bars. Read into the model, and put back in
//! the part with the rest of it kept.

use super::chart::{
    c, chart_title, cv, insert_after, num_data, plot_kind, read_data, recolor, set_title, solid, solid_name, title_text, val, AXIS_HEAD,
    SERIES_HEAD,
};
use super::chart_look::{number, on, read_look};
use crate::model::{
    ref_numbers, Chart, ChartGrouping, ChartKind, ChartSeries, ChartSource, ChartVariant, ErrorAmount, ErrorBars, ErrorSides,
    LegendPosition, SeriesPlot, Sheet, TrendKind, Trendline,
};
use crate::xml::{ns, Element, Node};

pub(super) fn plots(plot: &Element) -> impl Iterator<Item = &Element> {
    plot.elements().filter(|e| is_plot(e))
}

fn is_plot(e: &Element) -> bool {
    e.in_ns(ns::C) && e.local.ends_with("Chart")
}

fn is_axis(e: &Element) -> bool {
    e.in_ns(ns::C) && matches!(e.local.as_str(), "catAx" | "valAx" | "dateAx" | "serAx")
}

/// Whether a plot's values are on the chart's second axis. Excel lists the first pair before the second, and other
/// apps have both share their categories.
fn is_second(plot: &Element, group: &Element) -> bool {
    let id = |g: &Element| axis_of(plot, g, true).and_then(|a| val(a, "axId"));
    let on = |g: &&Element, id: &str| g.children_named(ns::C, "axId").any(|a| a.attr("val") == Some(id));
    let first = plot.elements().find(|e| is_axis(e)).and_then(|a| val(a, "axId"));
    let first = first.and_then(|first| plots(plot).find(|g| on(g, first)));
    first.and_then(id).zip(id(group)).is_some_and(|(first, own)| first != own)
}

/// The look of a plot of a kind that has several.
pub(super) fn variant_of(group: &Element) -> ChartVariant {
    match (group.local.as_str(), val(group, "radarStyle")) {
        ("radarChart", Some("filled")) => ChartVariant::Filled,
        // Excel writes this style for both, and hides the markers of one without them.
        ("radarChart", Some("marker")) => {
            let hides = |s: &Element| s.child(ns::C, "marker").is_some_and(|m| val(m, "symbol") == Some("none"));
            if group.child(ns::C, "ser").is_some() && group.children_named(ns::C, "ser").all(hides) {
                ChartVariant::Plain
            } else {
                ChartVariant::Markers
            }
        }
        ("surfaceChart", _) if on(group, "wireframe") => ChartVariant::WireContour,
        ("surfaceChart", _) => ChartVariant::Contour,
        ("surface3DChart", _) if on(group, "wireframe") => ChartVariant::Wireframe,
        ("bubbleChart", _) if group.children_named(ns::C, "ser").any(|s| on(s, "bubble3D")) => ChartVariant::Shaded,
        _ => ChartVariant::Plain,
    }
}

/// The axis a plot's values are on (`values`), or its categories or x values.
fn axis_of<'a>(plot: &'a Element, group: &Element, values: bool) -> Option<&'a Element> {
    let ids: Vec<&str> = group.children_named(ns::C, "axId").filter_map(|a| a.attr("val")).collect();
    let place = |a: &Element| val(a, "axId").and_then(|id| ids.iter().position(|i| *i == id));
    let own: Vec<&Element> = plot.elements().filter(|e| is_axis(e) && e.local != "serAx" && place(e).is_some()).collect();
    let numbers = own.iter().all(|a| a.local == "valAx");
    own.into_iter().find(|a| if numbers { place(a) == Some(usize::from(values)) } else { (a.local == "valAx") == values })
}

/// Puts in `chart` what [`super::chart::read_chart`] leaves out of a workbook's: how each series is plotted, and
/// what's drawn with it.
pub(super) fn read_plots(root: &Element, chart: &mut Chart) {
    let Some(plot) = root.path(ns::C, &["chart", "plotArea"]) else { return };
    let mut series: Vec<(u32, SeriesPlot, ChartVariant, &Element)> = Vec::new();
    for g in plots(plot) {
        let (kind, grouping) = plot_kind(g);
        let own = SeriesPlot { kind, grouping, second: is_second(plot, g) };
        for s in g.children_named(ns::C, "ser") {
            // As `read_chart` orders them.
            let order = val(s, "order").and_then(|v| v.parse().ok()).unwrap_or(series.len() as u32);
            series.push((order, own, variant_of(g), s));
        }
    }
    series.sort_by_key(|s| s.0);
    let main = series.iter().find(|s| !s.1.second).or(series.first());
    let first = plots(plot).next().map(|g| (plot_kind(g), variant_of(g)));
    if let Some(((kind, grouping), variant)) = main.map(|s| ((s.1.kind, s.1.grouping), s.2)).or(first) {
        (chart.kind, chart.grouping, chart.variant) = (kind, grouping, variant.of(kind));
    }
    let main = SeriesPlot { kind: chart.kind, grouping: chart.grouping, second: false };
    for (own, (_, at, _, s)) in chart.series.iter_mut().zip(&series) {
        own.plot = Some(*at).filter(|p| *p != main);
        own.trends = s.children_named(ns::C, "trendline").map(read_trend).collect();
        own.errors = s.children_named(ns::C, "errBars").map(|e| read_errors(e, at.kind)).collect();
    }
    let title = |second: bool, values: bool| {
        let group = plots(plot).find(|g| is_second(plot, g) == second)?;
        axis_of(plot, group, values)?.child(ns::C, "title").and_then(title_text)
    };
    (chart.cat_title, chart.val_title, chart.second_title) = (title(false, false), title(false, true), title(true, true));
}

fn read_trend(t: &Element) -> Trendline {
    let kind = match val(t, "trendlineType") {
        Some("exp") => TrendKind::Exponential,
        Some("log") => TrendKind::Logarithmic,
        Some("poly") => TrendKind::Polynomial,
        Some("power") => TrendKind::Power,
        Some("movingAvg") => TrendKind::MovingAverage,
        _ => TrendKind::Linear,
    };
    let order = match kind {
        TrendKind::Polynomial => Some(number(t, "order").map_or(2, |v| v as u32).clamp(2, 6)),
        TrendKind::MovingAverage => Some(number(t, "period").map_or(2, |v| v as u32).max(2)),
        _ => None,
    };
    // A label with neither said to show has both.
    let both = t.child(ns::C, "trendlineLbl").is_some() && t.child(ns::C, "dispEq").is_none() && t.child(ns::C, "dispRSqr").is_none();
    Trendline {
        kind,
        order,
        name: t.child(ns::C, "name").map(Element::text).filter(|n| !n.trim().is_empty()),
        forward: number(t, "forward").filter(|v| *v > 0.0),
        backward: number(t, "backward").filter(|v| *v > 0.0),
        intercept: number(t, "intercept"),
        equation: both || on(t, "dispEq"),
        r_squared: both || on(t, "dispRSqr"),
        color: line_color(t),
    }
}

/// The color of the line of a trendline or error bars.
fn line_color(el: &Element) -> Option<String> {
    el.child(ns::C, "spPr")?.child(ns::A, "ln").and_then(solid_name)
}

fn read_errors(e: &Element, kind: ChartKind) -> ErrorBars {
    let cells = |local: &str| {
        let (f, cache) = e.child(ns::C, local).map(read_data).unwrap_or_default();
        (f, cache.iter().map(|v| v.trim().parse::<f64>().ok().filter(|n| n.is_finite())).collect::<Vec<_>>())
    };
    let ((plus, plus_cache), (minus, minus_cache)) = (cells("plus"), cells("minus"));
    ErrorBars {
        x: kind.has_x() && val(e, "errDir") == Some("x"),
        amount: match val(e, "errValType") {
            Some("percentage") => ErrorAmount::Percent,
            Some("stdDev") => ErrorAmount::Deviation,
            Some("stdErr") => ErrorAmount::StandardError,
            Some("cust") => ErrorAmount::Custom,
            _ => ErrorAmount::Fixed,
        },
        value: number(e, "val").unwrap_or(match val(e, "errValType") {
            Some("stdErr" | "cust") => 0.0,
            _ => 1.0,
        }),
        sides: match val(e, "errBarType") {
            Some("plus") => ErrorSides::Plus,
            Some("minus") => ErrorSides::Minus,
            _ => ErrorSides::Both,
        },
        caps: !on(e, "noEndCap"),
        plus,
        minus,
        plus_cache,
        minus_cache,
        color: line_color(e),
    }
}

// ---- writing ----

/// What comes before a series' trendlines and error bars.
pub(super) const BEFORE_TRENDS: &[&str] =
    &["idx", "order", "tx", "spPr", "invertIfNegative", "pictureOptions", "marker", "explosion", "dPt", "dLbls"];

/// A line `width` EMUs wide in a color, for something that isn't a series.
fn line_props(width: &str, color: &str, dash: Option<&str>) -> Element {
    let mut ln = Element::new(ns::A, "ln").with_attr("", "w", width).with_attr("", "cap", "rnd").with_child(solid(color));
    if let Some(dash) = dash {
        ln.push(Element::new(ns::A, "prstDash").with_attr("", "val", dash));
    }
    c("spPr").with_child(ln)
}

/// The look of `had`'s line, or `fresh`, in the color someone gave it.
fn own_line(had: Option<&Element>, was: Option<&str>, now: Option<&str>, fresh: Element) -> Element {
    match had.and_then(|h| h.child(ns::C, "spPr")) {
        Some(props) if was == now => props.clone(),
        Some(props) => {
            let mut holder = c("holder").with_child(props.clone());
            super::chart::paint(&mut holder, &["spPr", "ln"], now);
            holder.child(ns::C, "spPr").cloned().unwrap_or(fresh)
        }
        // One from a file without a look of its own stays without.
        None if had.is_some() && now.is_none() => c("none"),
        None => fresh,
    }
}

fn trend_element(t: &Trendline, had: Option<(&Trendline, &Element)>, color: &str) -> Element {
    let mut out = c("trendline");
    if let Some(name) = &t.name {
        out.push(c("name").with_text(name.clone()));
    }
    let (was, old) = had.unzip();
    let fresh = line_props("19050", t.color.as_deref().unwrap_or(color), Some("sysDot"));
    let props = own_line(old, was.and_then(|w| w.color.as_deref()), t.color.as_deref(), fresh);
    if props.local == "spPr" {
        out.push(props);
    }
    let (kind, order) = match t.kind {
        TrendKind::Linear => ("linear", None),
        TrendKind::Exponential => ("exp", None),
        TrendKind::Logarithmic => ("log", None),
        TrendKind::Power => ("power", None),
        TrendKind::Polynomial => ("poly", Some(cv("order", t.order.unwrap_or(2).clamp(2, 6).to_string()))),
        TrendKind::MovingAverage => ("movingAvg", Some(cv("period", t.order.unwrap_or(2).max(2).to_string()))),
    };
    out.push(cv("trendlineType", kind));
    out.children.extend(order.map(Node::Element));
    let averages = t.kind == TrendKind::MovingAverage;
    let crosses = matches!(t.kind, TrendKind::Linear | TrendKind::Exponential | TrendKind::Polynomial);
    for (local, v) in [("forward", t.forward), ("backward", t.backward), ("intercept", t.intercept.filter(|_| crosses))] {
        if let Some(v) = v.filter(|v| v.is_finite() && !averages) {
            out.push(cv(local, crate::model::format_number(v)));
        }
    }
    out.push(cv("dispRSqr", if t.r_squared && !averages { "1" } else { "0" }));
    out.push(cv("dispEq", if t.equation && !averages { "1" } else { "0" }));
    if (t.r_squared || t.equation) && !averages {
        out.push(old.and_then(|o| o.child(ns::C, "trendlineLbl")).cloned().unwrap_or_else(|| {
            let format = c("numFmt").with_attr("", "formatCode", "General").with_attr("", "sourceLinked", "0");
            c("trendlineLbl").with_child(c("layout")).with_child(format)
        }));
    }
    out.children.extend(old.and_then(|o| o.child(ns::C, "extLst")).cloned().map(Node::Element));
    out
}

fn errors_element(e: &ErrorBars, had: Option<(&ErrorBars, &Element)>, kind: ChartKind, sheets: Option<&[Sheet]>) -> Element {
    let mut out = c("errBars");
    // A column's go one way only, and Excel doesn't say which.
    if !matches!(kind, ChartKind::Column | ChartKind::Bar) {
        out.push(cv("errDir", if e.x { "x" } else { "y" }));
    }
    out.push(cv(
        "errBarType",
        match e.sides {
            ErrorSides::Both => "both",
            ErrorSides::Plus => "plus",
            ErrorSides::Minus => "minus",
        },
    ));
    let (amount, value) = match e.amount {
        ErrorAmount::Fixed => ("fixedVal", true),
        ErrorAmount::Percent => ("percentage", true),
        ErrorAmount::Deviation => ("stdDev", true),
        ErrorAmount::StandardError => ("stdErr", false),
        ErrorAmount::Custom => ("cust", false),
    };
    out.push(cv("errValType", amount));
    out.push(cv("noEndCap", if e.caps { "0" } else { "1" }));
    if e.amount == ErrorAmount::Custom {
        for (local, f, cache) in [("plus", &e.plus, &e.plus_cache), ("minus", &e.minus, &e.minus_cache)] {
            if f.is_some() || !cache.is_empty() {
                let now = f.as_deref().zip(sheets).and_then(|(f, sheets)| ref_numbers(sheets, f));
                out.push(num_data(local, f.as_deref(), if sheets.is_some() { now.as_ref().unwrap_or(cache) } else { &[] }));
            }
        }
    }
    if value {
        out.push(cv("val", crate::model::format_number(e.value)));
    }
    let (was, old) = had.unzip();
    let fresh = line_props("9525", e.color.as_deref().unwrap_or("595959"), None);
    let props = own_line(old, was.and_then(|w| w.color.as_deref()), e.color.as_deref(), fresh);
    if props.local == "spPr" {
        out.push(props);
    }
    out.children.extend(old.and_then(|o| o.child(ns::C, "extLst")).cloned().map(Node::Element));
    out
}

/// The one of `was` that `now[i]` is: the same, or the one in its place.
fn same_one<T: PartialEq>(was: &[T], now: &[T], i: usize) -> Option<usize> {
    let kept = |k: usize| now.iter().any(|n| *n == was[k]);
    was.iter().position(|w| *w == now[i]).or_else(|| Some(i).filter(|k| *k < was.len() && !kept(*k)))
}

/// Gives a series in a part the trendlines and error bars it has now. `had` is the series and its element as read.
fn put_trends(ser: &mut Element, had: Option<(&ChartSeries, &Element)>, now: &ChartSeries, kind: ChartKind, sheets: Option<&[Sheet]>) {
    let place = val(ser, "idx").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
    let color = now.color.clone().unwrap_or_else(|| format!("accent{}", place % 6 + 1));
    let mut made = Vec::new();
    let old = |local: &'static str, i: Option<usize>| had.and_then(|(_, el)| el.children_named(ns::C, local).nth(i?));
    let was = had.map(|(s, _)| s);
    for (i, t) in now.trends.iter().enumerate() {
        let at = was.and_then(|w| same_one(&w.trends, &now.trends, i));
        made.push(trend_element(t, was.zip(at).map(|(w, k)| &w.trends[k]).zip(old("trendline", at)), &color));
    }
    for (i, e) in now.errors.iter().enumerate() {
        let at = was.and_then(|w| same_one(&w.errors, &now.errors, i));
        made.push(errors_element(e, was.zip(at).map(|(w, k)| &w.errors[k]).zip(old("errBars", at)), kind, sheets));
    }
    ser.remove_children(ns::C, "trendline");
    ser.remove_children(ns::C, "errBars");
    let at = insert_after(ser, BEFORE_TRENDS);
    ser.children.splice(at..at, made.into_iter().map(Node::Element));
}

/// A new series' trendlines and error bars.
pub(super) fn new_trends(ser: &mut Element, now: &ChartSeries, kind: ChartKind, sheets: Option<&[Sheet]>) {
    if !now.trends.is_empty() || !now.errors.is_empty() {
        put_trends(ser, None, now, kind, sheets);
    }
}

/// A part's series in the order the model has them, each with its plot's place among the plots.
fn series_in(plot: &Element) -> Vec<(usize, &Element)> {
    let mut out: Vec<(u32, usize, &Element)> = Vec::new();
    for (g, group) in plots(plot).enumerate() {
        for s in group.children_named(ns::C, "ser") {
            out.push((val(s, "order").and_then(|v| v.parse().ok()).unwrap_or(out.len() as u32), g, s));
        }
    }
    out.sort_by_key(|s| s.0);
    out.into_iter().map(|(_, g, s)| (g, s)).collect()
}

/// Changes the trendlines and error bars in a part that has its series as read.
pub(super) fn set_trends(root: &mut Element, read: &Chart, chart: &Chart, sheets: Option<&[Sheet]>) {
    let changed = |i: usize| match (read.series.get(i), chart.series.get(i)) {
        (Some(was), Some(now)) => was.trends != now.trends || was.errors != now.errors,
        _ => false,
    };
    let Some(plot) = root.child_mut(ns::C, "chart").and_then(|c| c.child_mut(ns::C, "plotArea")) else { return };
    let mut series: Vec<(u32, &mut Element)> = Vec::new();
    for g in plot.elements_mut().filter(|e| is_plot(e)) {
        for s in g.elements_mut().filter(|e| e.is(ns::C, "ser")) {
            series.push((val(s, "order").and_then(|v| v.parse().ok()).unwrap_or(series.len() as u32), s));
        }
    }
    series.sort_by_key(|s| s.0);
    for (i, (_, s)) in series.into_iter().enumerate().filter(|(i, _)| changed(*i)) {
        let old = s.clone();
        put_trends(s, Some((&read.series[i], &old)), &chart.series[i], chart.plot_of(i).kind, sheets);
    }
}

/// Gives the axes the titles that aren't as read, where they are among a part's axes.
pub(super) fn set_axis_titles(plot: &mut Element, read: &Chart, chart: &Chart) {
    for (second, values, was, now) in [
        (false, false, &read.cat_title, &chart.cat_title),
        (false, true, &read.val_title, &chart.val_title),
        (true, true, &read.second_title, &chart.second_title),
    ] {
        let id = plots(plot)
            .find(|g| is_second(plot, g) == second)
            .and_then(|g| axis_of(plot, g, values))
            .and_then(|a| val(a, "axId"))
            .map(str::to_string);
        let Some(id) = id.filter(|_| was != now) else { continue };
        if let Some(axis) = plot.elements_mut().find(|e| is_axis(e) && val(e, "axId") == Some(&id)) {
            let upright = matches!(val(axis, "axPos"), Some("l" | "r"));
            set_title(axis, now.as_deref(), AXIS_HEAD, "1000", upright);
        }
    }
}

/// What a series of a kind can have besides its cells.
fn allowed(kind: ChartKind) -> &'static [&'static str] {
    match kind {
        ChartKind::Column | ChartKind::Bar => &["spPr", "invertIfNegative", "pictureOptions", "dPt", "dLbls", "shape"],
        ChartKind::Line | ChartKind::Stock | ChartKind::Scatter => &["spPr", "marker", "dPt", "dLbls", "smooth"],
        ChartKind::Radar => &["spPr", "marker", "dPt", "dLbls"],
        ChartKind::Area => &["spPr", "pictureOptions", "dPt", "dLbls"],
        ChartKind::Pie | ChartKind::Doughnut => &["spPr", "explosion", "dPt", "dLbls"],
        ChartKind::Bubble => &["spPr", "invertIfNegative", "dPt", "dLbls"],
        ChartKind::Surface | ChartKind::Other => &["spPr"],
    }
}

/// The order of a series' children, whatever its kind.
const SERIES_ORDER: &[&str] = &[
    "idx",
    "order",
    "tx",
    "spPr",
    "invertIfNegative",
    "pictureOptions",
    "marker",
    "explosion",
    "dPt",
    "dLbls",
    "trendline",
    "errBars",
    "cat",
    "xVal",
    "val",
    "yVal",
    "bubbleSize",
    "smooth",
    "shape",
    "bubble3D",
    "extLst",
];

/// A label's place can be one another kind of chart doesn't have, which Excel won't open.
fn drop_label_places(el: &mut Element) {
    el.remove_children(ns::C, "dLblPos");
    el.elements_mut().filter(|e| e.is(ns::C, "dLbl")).for_each(drop_label_places);
}

/// A part whose chart plots something else now, or another way, with what it can keep of the rest: titles, axes, the
/// legend, and how each series looks. `sheets` gives the values to note in it; without them it's only for drawing.
pub(super) fn replot(root: &mut Element, source: &ChartSource, chart: &Chart, sheets: Option<&[Sheet]>) {
    let made = super::chart::new_space(chart, sheets);
    let read = &source.read_as;
    let look = source.look.as_deref();
    let Some(space) = root.child_mut(ns::C, "chart") else { return };
    let Some(new_plot) = made.path(ns::C, &["chart", "plotArea"]) else { return };
    let Some(old_plot) = space.child(ns::C, "plotArea").cloned() else { return };
    let olds: Vec<&Element> = plots(&old_plot).collect();
    let old_series = series_in(&old_plot);
    let several = plots(new_plot).count() > 1;
    let solid_shape = |g: &Element| matches!(g.local.as_str(), "bar3DChart" | "line3DChart" | "area3DChart" | "pie3DChart");
    let mut next = old_series.iter().filter_map(|(_, s)| val(s, "idx")?.parse::<usize>().ok()).max().map_or(0, |n| n + 1);
    let mut taken = vec![false; olds.len()];
    // Each new axis's number, the old one's, and whether its plot's kind and whether it's of percents changed.
    let mut kept_axes: Vec<(String, String, bool, bool)> = Vec::new();
    let (mut groups, mut deep) = (Vec::new(), false);
    for (new, (plot, members)) in plots(new_plot).zip(chart.plots_in_order()) {
        let like = |g: &Element| plot_kind(g).0 == plot.kind && !(several && solid_shape(g));
        let same = |k: &usize| !taken[*k] && like(olds[*k]);
        let from = (0..olds.len()).filter(same).find(|k| is_second(&old_plot, olds[*k]) == plot.second).or((0..olds.len()).find(same));
        let mut group = c(&new.local);
        let old = from.map(|k| {
            taken[k] = true;
            olds[k]
        });
        // Another kind of surface is another element, and a chart in 3-D stays so.
        let old = old.filter(|g| g.local == new.local || solid_shape(g));
        if let Some(old) = old {
            group = old.clone();
            deep |= solid_shape(old);
            let own = |n: &Node| matches!(n, Node::Element(e) if e.is(ns::C, "ser") || e.is(ns::C, "axId"));
            group.children.retain(|n| !own(n));
            for (name, before) in [
                ("barDir", &[][..]),
                ("grouping", &["barDir"]),
                ("radarStyle", &[]),
                ("scatterStyle", &[]),
                ("wireframe", &[]),
                ("overlap", &["barDir", "grouping", "varyColors", "ser", "dLbls", "gapWidth"]),
            ] {
                let (is, will) = (val(&group, name).map(str::to_string), new.child(ns::C, name));
                let settled = match name {
                    "scatterStyle" => true,
                    // How far they overlap is the author's while they're beside each other as before.
                    "overlap" => plot_kind(old).1 == plot.grouping,
                    _ => is.as_deref() == will.and_then(|w| w.attr("val")),
                };
                if !settled {
                    group.remove_children(ns::C, name);
                    if let Some(will) = will {
                        let at = insert_after(&group, before);
                        group.children.insert(at, Node::Element(will.clone()));
                    }
                }
            }
            // A stock chart with an opening price has bars from it to the close, and one without has none.
            if plot.kind == ChartKind::Stock && old.children_named(ns::C, "ser").count() != members.len() {
                group.remove_children(ns::C, "upDownBars");
                if let Some(bars) = new.child(ns::C, "upDownBars") {
                    let at = insert_after(&group, &["dLbls", "dropLines", "hiLowLines"]);
                    group.children.insert(at, Node::Element(bars.clone()));
                }
            }
        } else {
            group.children = new.children.iter().filter(|n| !matches!(n, Node::Element(e) if e.is(ns::C, "ser"))).cloned().collect();
            group.remove_children(ns::C, "axId");
        }
        let at = insert_after(&group, SERIES_HEAD);
        let new_count = members.len();
        let mut series = Vec::new();
        for (new, i) in new.children_named(ns::C, "ser").zip(members) {
            let mut ser = new.clone();
            let idx = match old_series.get(i) {
                Some((_, s)) => val(s, "idx").and_then(|v| v.parse().ok()).unwrap_or(i),
                None => {
                    next += 1;
                    next - 1
                }
            };
            if let Some(e) = ser.child_mut(ns::C, "idx") {
                e.set_attr("", "val", idx.to_string());
            }
            if let (Some((g, had)), Some(was)) = (old_series.get(i), read.series.get(i)) {
                let marks = match plot.kind {
                    ChartKind::Radar => plot_kind(olds[*g]).0 == plot.kind && read.variant == chart.variant,
                    ChartKind::Stock => olds[*g].children_named(ns::C, "ser").count() == new_count,
                    _ => true,
                };
                keep_look(&mut ser, had, olds[*g], (was, &chart.series[i]), (plot, marks), look.and_then(|l| l.series.get(i)));
                put_trends(&mut ser, Some((was, had)), &chart.series[i], plot.kind, sheets);
            }
            series.push(Node::Element(ser));
        }
        group.children.splice(at..at, series);
        // A plot in 3-D has a third axis, for its depth.
        let depth = old.filter(|g| solid_shape(g)).and_then(|g| g.children_named(ns::C, "axId").nth(2)).cloned();
        let ids = new.children_named(ns::C, "axId").cloned().chain(depth);
        let end =
            group.children.iter().position(|n| matches!(n, Node::Element(e) if e.is(ns::C, "extLst"))).unwrap_or(group.children.len());
        group.children.splice(end..end, ids.map(Node::Element));
        // Each of its axes goes on from the one the old plot in its place had.
        let old_group = olds.iter().find(|g| is_second(&old_plot, g) == plot.second);
        for values in [false, true] {
            let pair = axis_of(new_plot, new, values).zip(old_group.and_then(|g| axis_of(&old_plot, g, values)));
            let was = old_group.map(|g| plot_kind(g)).unwrap_or_default();
            let percent = |g: ChartGrouping| g == ChartGrouping::PercentStacked;
            let changed = (was.0 != plot.kind, percent(was.1) != percent(plot.grouping));
            let ids = pair.and_then(|(n, o)| Some((val(n, "axId")?.to_string(), val(o, "axId")?.to_string(), changed.0, changed.1)));
            kept_axes.extend(ids.filter(|k| !kept_axes.iter().any(|o| o.0 == k.0)));
        }
        groups.push(group);
    }
    let find = |plot: &Element, id: &str| plot.elements().find(|e| is_axis(e) && val(e, "axId") == Some(id)).cloned();
    let mut axes: Vec<Element> = new_plot
        .elements()
        .filter(|e| is_axis(e))
        .map(|new| {
            let id = val(new, "axId").unwrap_or_default();
            let old = kept_axes.iter().find(|k| k.0 == id).and_then(|k| Some((find(&old_plot, &k.1)?, (k.2, k.3))));
            old.map_or_else(|| new.clone(), |(old, changed)| keep_axis(new, old, changed))
        })
        .collect();
    if deep {
        // Its depth's axis, by its old number, crosses the values' at its new one.
        let used = |a: &&Element| {
            let id = val(a, "axId");
            a.is(ns::C, "serAx") && groups.iter().any(|g| g.children_named(ns::C, "axId").any(|i| i.attr("val") == id))
        };
        for mut a in old_plot.elements().filter(used).cloned().collect::<Vec<_>>() {
            let crosses = val(&a, "crossAx").and_then(|id| kept_axes.iter().find(|k| k.1 == id)).map(|k| k.0.clone());
            if let Some((id, e)) = crosses.zip(a.child_mut(ns::C, "crossAx")) {
                e.set_attr("", "val", id);
            }
            axes.push(a);
        }
    }
    let Some(plot) = space.child_mut(ns::C, "plotArea") else { return };
    let at = plot.children.iter().position(|n| matches!(n, Node::Element(e) if is_plot(e))).unwrap_or(plot.children.len());
    plot.children.retain(|n| !matches!(n, Node::Element(e) if is_plot(e) || is_axis(e)));
    let at = at.min(plot.children.len());
    plot.children.splice(at..at, groups.into_iter().chain(axes).map(Node::Element));
    let plain = |k: ChartKind| k.stacks() || k == ChartKind::Stock;
    if !(0..chart.series.len()).all(|i| plain(chart.plot_of(i).kind)) {
        plot.remove_children(ns::C, "dTable");
    }
    set_axis_titles_all(plot, chart);
    // What stands around a chart in 3-D, which a surface is too.
    let surface = chart.kind == ChartKind::Surface;
    if !deep && !(surface && read.kind == ChartKind::Surface && read.variant == chart.variant) {
        for name in ["view3D", "floor", "sideWall", "backWall"] {
            space.remove_children(ns::C, name);
        }
        if let Some(view) = made.child(ns::C, "chart").and_then(|c| c.child(ns::C, "view3D")) {
            let at = insert_after(space, &["title", "autoTitleDeleted", "pivotFmts"]);
            space.children.insert(at, Node::Element(view.clone()));
        }
    }
    settle_legend(root, source);
    // A title that names the only series says another now, or nothing.
    let name = match chart.series.as_slice() {
        [one] => one.cache.name.clone().or_else(|| one.name.clone()).or_else(|| Some("?".into())),
        _ => None,
    };
    let Some(space) = root.child_mut(ns::C, "chart") else { return };
    if chart_title(space, name.as_deref()) != chart.title {
        super::chart::put_title(space, chart.title.as_deref());
    }
}

/// Gives each axis the title the chart has for it, and takes out others.
fn set_axis_titles_all(plot: &mut Element, chart: &Chart) {
    let now = |second: bool, values: bool| {
        let group = plots(plot).find(|g| is_second(plot, g) == second)?;
        axis_of(plot, group, values)?.child(ns::C, "title").and_then(title_text)
    };
    let read = Chart { cat_title: now(false, false), val_title: now(false, true), second_title: now(true, true), ..Default::default() };
    set_axis_titles(plot, &read, chart);
}

/// The axis in a new plot's place that was there before, as its author has it, with the new one's number and place.
/// `other` says that its plot is of another kind, and that one of the two is of percents.
fn keep_axis(new: &Element, mut old: Element, other: (bool, bool)) -> Element {
    let names = |a: &Element| a.local != "valAx";
    let upright = |a: &Element| matches!(val(a, "axPos"), Some("l" | "r"));
    if upright(new) != upright(&old) {
        // Its title is turned the other way.
        old.remove_children(ns::C, "title");
    }
    if names(new) != names(&old) {
        // One of numbers can't be one of names, but the title and the look of its line and text can stay.
        let mut out = new.clone();
        for (part, before) in [
            ("title", AXIS_HEAD),
            ("spPr", &["title", "numFmt", "majorTickMark", "minorTickMark", "tickLblPos"][..]),
            ("txPr", &["title", "numFmt", "majorTickMark", "minorTickMark", "tickLblPos", "spPr"]),
        ] {
            if let Some(e) = old.child(ns::C, part) {
                out.remove_children(ns::C, part);
                let at = insert_after(&out, AXIS_HEAD).max(insert_after(&out, before));
                out.children.insert(at, Node::Element(e.clone()));
            }
        }
        return out;
    }
    let was_shown = !on(&old, "delete");
    for name in ["axId", "axPos", "crossAx"] {
        if let Some((v, e)) = val(new, name).map(str::to_string).zip(old.child_mut(ns::C, name)) {
            e.set_attr("", "val", v);
        }
    }
    let tail = &["axId", "scaling", "delete", "axPos", "majorGridlines", "minorGridlines", "title"][..];
    for (part, before, changed) in [
        ("numFmt", tail, other.1),
        (
            "crossBetween",
            &["numFmt", "majorTickMark", "minorTickMark", "tickLblPos", "spPr", "txPr", "crossAx", "crosses", "crossesAt"][..],
            other.0,
        ),
    ] {
        if let Some(e) = new.child(ns::C, part).filter(|_| changed) {
            old.remove_children(ns::C, part);
            let at = insert_after(&old, before);
            old.children.insert(at, Node::Element(e.clone()));
        }
    }
    // An axis its author took out stays out.
    if was_shown && on(new, "delete") {
        old.remove_children(ns::C, "delete");
        let at = insert_after(&old, &["axId", "scaling"]);
        old.children.insert(at, Node::Element(cv("delete", "1")));
    }
    old
}

/// Gives a series' new element the look of its old one: all of it for a kind drawn the same way, or else what fits.
/// `marks` says that its markers aren't what the chart's look goes by.
fn keep_look(
    ser: &mut Element,
    had: &Element,
    group: &Element,
    (was, now): (&ChartSeries, &ChartSeries),
    (plot, marks): (SeriesPlot, bool),
    look: Option<&crate::model::SeriesLook>,
) {
    let kind = plot_kind(group).0;
    let lines = |k: ChartKind| matches!(k, ChartKind::Line | ChartKind::Scatter | ChartKind::Radar);
    let alike = kind == plot.kind || lines(kind) && lines(plot.kind) && super::chart::draws_lines(group);
    let filled = |k: ChartKind| matches!(k, ChartKind::Column | ChartKind::Bar | ChartKind::Area | ChartKind::Pie | ChartKind::Doughnut);
    let alike = alike || filled(kind) && filled(plot.kind);
    if alike {
        let mut look_of = had.clone();
        if let Some(look) = look.filter(|_| was.color != now.color) {
            recolor(&mut look_of, super::chart::draws_lines(group), look, was.color.as_deref(), now.color.as_deref());
        }
        for name in allowed(plot.kind).iter().filter(|n| **n != "dLbls" && (marks || **n != "marker")) {
            // What only this kind has, such as dots without a line between them, isn't for another.
            let unlined = look.is_some_and(|l| l.line == Some(crate::model::Ink::None));
            if kind != plot.kind && (matches!(*name, "smooth" | "shape") || lines(plot.kind) && unlined) {
                continue;
            }
            let own: Vec<Element> = look_of.children_named(ns::C, name).cloned().collect();
            if !own.is_empty() || kind == plot.kind {
                ser.remove_children(ns::C, name);
                ser.children.extend(own.into_iter().map(Node::Element));
            }
        }
        if kind == plot.kind {
            ser.children.extend(had.child(ns::C, "extLst").cloned().map(Node::Element));
        }
    }
    if allowed(plot.kind).contains(&"dLbls") {
        if let Some(mut labels) = had.child(ns::C, "dLbls").cloned() {
            if kind != plot.kind {
                drop_label_places(&mut labels);
            }
            ser.push(labels);
        }
    }
    let place = |n: &Node| match n {
        Node::Element(e) => SERIES_ORDER.iter().position(|o| *o == e.local).unwrap_or(SERIES_ORDER.len()),
        _ => 0,
    };
    ser.children.sort_by_key(place);
}

/// The entries its author took out of the legend stay out, by where their series are listed now.
fn settle_legend(root: &mut Element, source: &ChartSource) {
    // They're numbered for where the legend is now already.
    let beside = LegendPosition::beside(root.child(ns::C, "chart").and_then(super::chart::legend_position));
    let was = source.look.as_deref().map(|l| (l.legend_order(beside), l.series.len()));
    let now = read_look(root).map(|l| (l.legend_order(beside), l.series.len()));
    let Some(legend) = root.child_mut(ns::C, "chart").and_then(|c| c.child_mut(ns::C, "legend")) else { return };
    let (Some((was, count)), Some((now, still))) = (was, now) else { return };
    legend.children.retain_mut(|n| {
        let Node::Element(e) = n else { return true };
        if !e.is(ns::C, "legendEntry") {
            return true;
        }
        let series = val(e, "idx").and_then(|i| was.get(i.parse::<usize>().ok()?)).filter(|_| count == still);
        let place = series.and_then(|s| now.iter().position(|n| n == s));
        if let Some((place, idx)) = place.zip(e.child_mut(ns::C, "idx")) {
            idx.set_attr("", "val", place.to_string());
        }
        place.is_some()
    });
}

impl Chart {
    /// [`Chart::plots`] as a file lists them: what's on the first axes, then on the second.
    pub(super) fn plots_in_order(&self) -> Vec<(SeriesPlot, Vec<usize>)> {
        let mut plots = self.plots();
        plots.sort_by_key(|(p, _)| p.second);
        plots
    }

    /// Whether drawing it takes more than [`Chart`] says: how the file that it'd be saved as draws it.
    pub(super) fn needs_look(&self) -> bool {
        let plain = self.kind.stacks() || !self.kind.has_axes() || self.kind == ChartKind::Scatter;
        self.source.is_some() || !plain || self.combined() || self.series.iter().any(|s| !s.trends.is_empty() || !s.errors.is_empty())
    }
}

/// How a group's series share the space, as a file says it.
pub(super) fn grouping_code(kind: ChartKind, grouping: ChartGrouping) -> &'static str {
    match grouping {
        ChartGrouping::Standard if matches!(kind, ChartKind::Column | ChartKind::Bar) => "clustered",
        ChartGrouping::Standard => "standard",
        ChartGrouping::Stacked => "stacked",
        ChartGrouping::PercentStacked => "percentStacked",
    }
}
