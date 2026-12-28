//! PowerPoint charts, drawn as display items for the editor, slideshow and export.
pub(super) mod data;
mod extended;
mod labels;
mod legend;
mod names;
mod plots;
mod text;

use data::{groups, radial, series_order};
use labels::{Labels, Place, Point as Labelled};
use names::Names;
use office_core::formats::{
    pptx,
    xlsx::chart::{group_kind, read_series},
};
use office_core::model::ChartEdit;
use std::f64::consts::{PI, TAU};
use std::fmt::Write;
use text::Texts;

use office_core::drawing::{Color, Rgba};
use office_core::formats::xlsx::{chart::read_chart, dates::DateSystem, numfmt};
use office_core::model::{Chart, ChartGrouping, ChartKind, ChartSeries, Document, LegendPosition, RunProps};
use office_core::xml::{ns, Element};
use office_engine::display::{r, Item};
use office_engine::para::{Ctx, StyleId};
use office_engine::style::TextStyle;

use super::draw::Boxed;
use super::text::Paint;
use crate::timing::Build;

const MAX_POINTS: usize = 100_000;
/// How far marks may reach past the plot.
const MARGIN: f64 = 40.0;

// Kept out of what every frame runs: browsers compile a function whole the first time it does.
#[inline(never)]
pub(super) fn draw(
    ctx: &mut Ctx,
    doc: &Document,
    paint: &Paint<'_>,
    (target, edits): (&str, &[ChartEdit]),
    has_picture: bool,
    b: Boxed,
    build: Option<Build>,
) -> Option<Item> {
    if b.w < 16.0 || b.h < 16.0 {
        return None;
    }
    let package = doc.package.as_ref()?;
    let xml = pptx::chart::edited(package, target, edits)?;
    let root = &xml.root;
    if !bounded_cache(root) {
        return None;
    }
    let cx = root.in_ns(ns::CX);
    let ns = if cx { ns::CX } else { ns::C };
    let plot = root.path(ns, &["chart", "plotArea"])?;
    let (mut chart, group) = if cx { data::extended(root)? } else { (read_chart(root)?, groups(plot).next()?) };
    // Office also stores maps with a proprietary binary geography cache. Prefer its
    // rendered picture while it still describes the chart.
    if cx
        && has_picture
        && edits.is_empty()
        && group.child(ns::CX, "series").is_some_and(|s| s.attr("layoutId") == Some("regionMap"))
        && root.descendant(ns::CX, "geoPolygon").is_none()
    {
        return None;
    }
    if chart.series.is_empty() {
        return None;
    }
    let theme = data::theme(package, target, paint);
    let own = theme.as_ref().map(|t| paint.on_theme(t));
    let paint = own.as_ref().unwrap_or(paint);
    if radial(group) && chart.kind == ChartKind::Other {
        chart.kind = ChartKind::Pie;
    }
    let map = root.child(ns, "clrMapOvr");
    let color = |c: &Color| paint.color_with_override(c, map);
    let series = SeriesColors::new(if cx { group } else { plot }, &color, paint.theme(), radial(group) || cx);
    let mut items = Vec::new();
    let texts = Texts::new(paint, root, map);
    if let Some(fill) = area(root.child(ns, "spPr")).map(|c| color(&c).css()) {
        items.push(Item::Rect { x: 0.0, y: 0.0, w: r(b.w), h: r(b.h), fill: Some(fill) });
    }
    let blip = root.child(ns, "spPr").and_then(|p| p.child(ns::A, "blipFill")?.child(ns::A, "blip")?.attr_ns(ns::R, "embed"));
    if let Some(media) = blip.and_then(|id| package.rels_shared(target).ok()?.get(id).and_then(|rel| package.target(target, rel))) {
        items.push(Item::Image { x: 0.0, y: 0.0, w: r(b.w), h: r(b.h), media, crop: None, id: None });
    }
    if let Some(Rule(color, w, dash)) = texts.outline(Some(root)) {
        // Half of the line would be outside the chart, which clips it.
        let d = format!("M0 0H{0}V{1}H0Z", r(b.w - w), r(b.h - w));
        items.push(Item::Path { x: r(w / 2.), y: r(w / 2.), d, fill: None, stroke: Some(color), sw: r(w), dash, ink: false });
    }
    let padding = padding(&b);
    let mut bounds = Boxed { x: padding, y: padding, w: b.w - 2.0 * padding, h: b.h - 2.0 * padding, ..Default::default() };
    let labels = texts.style(ctx, None);

    // A title that was added and never filled in says so.
    let unnamed = root.path(ns::C, &["chart", "title"]).filter(|_| chart.title.is_none()).map(|_| "Chart Title");
    if let Some(title) = chart.title.as_deref().or(unnamed) {
        let xml = root.path(ns, &["chart", "title"]);
        if let Some(block) = texts.title(ctx, xml, title, true, bounds.w).filter(|t| t.h < bounds.h * 0.5) {
            let place = saved_place(xml, &b);
            let (x, y) = place.map_or((bounds.x, bounds.y), |p| (p.x - (block.width - block.w) / 2., p.y));
            block.draw(ctx, x, y, &mut items);
            // Moved by hand, it can be anywhere. It takes room only at the top.
            if !xml.is_some_and(|t| yes(t, "overlay")) && y < b.h * 0.2 {
                let used = y + block.h + padding / 2. - bounds.y;
                bounds.y += used;
                bounds.h -= used;
            }
        }
    }
    if let Some(pos) = chart.legend {
        let xml = root.path(ns, &["chart", "legend"]);
        let place = saved_place(xml, &b);
        legend::draw(ctx, &texts, xml, plot, &chart, &series, pos, place, &mut bounds, &mut items);
    }
    let place = saved_place(Some(plot), &b).filter(|p| p.w >= 8. && p.h >= 8.);
    let has_axes = !cx && groups(plot).any(|g| !radial(g) && !matches!(g.local.as_str(), "radarChart" | "surfaceChart" | "surface3DChart"));
    if !has_axes {
        bounds = place.unwrap_or(bounds);
    }
    if let Some(fill) = area(plot.child(ns, "spPr")).filter(|_| !has_axes) {
        rect(&mut items, (bounds.x, bounds.y), (bounds.x + bounds.w, bounds.y + bounds.h), color(&fill).css());
    }
    if cx {
        extended::draw(ctx, labels, root, &chart, &series, bounds, &mut items);
    } else {
        let dates = if yes(root, "date1904") { DateSystem::From1904 } else { DateSystem::From1900 };
        let blanks = root.child(ns::C, "chart").and_then(|c| val(c, "dispBlanksAs"));
        let mut layers = Vec::new();
        for g in groups(plot) {
            let (mut kind, grouping) = group_kind(g);
            match g.local.as_str() {
                "ofPieChart" => kind = ChartKind::Pie,
                "bubbleChart" => kind = ChartKind::Scatter,
                "stockChart" => kind = ChartKind::Line,
                _ => {}
            }
            let mut xml: Vec<_> = g.children_named(ns::C, "ser").enumerate().collect();
            xml.sort_by_key(|(i, s)| series_order(s, *i));
            if xml.is_empty() {
                continue;
            }
            let colors = SeriesColors::new(g, &color, paint.theme(), radial(g));
            let model = Chart { kind, grouping, series: xml.iter().map(|(_, s)| read_series(s)).collect(), ..Default::default() };
            let layer = Layer { group: g, xml: xml.into_iter().map(|(_, s)| s).collect(), chart: model, colors };
            match g.local.as_str() {
                "radarChart" => plots::radar(ctx, &texts, &layer, plot, bounds, build.is_some(), &mut items),
                "surfaceChart" | "surface3DChart" => plots::surface(&layer, plot, bounds, &mut items),
                "ofPieChart" => {
                    plots::split_pie(&layer, bounds, &mut items, (ctx, &texts, dates, b), (place.is_some(), build.is_some()));
                }
                _ if radial(g) => {
                    rings(
                        &layer.chart,
                        g,
                        &layer.colors,
                        bounds,
                        &mut items,
                        Some((ctx, &texts, dates, b)),
                        (place.is_some(), build.is_some()),
                    );
                }
                _ => layers.push(layer),
            }
        }
        if !layers.is_empty() {
            let bar = chart.kind == ChartKind::Bar;
            let first = layers[0].group;
            let title_of = |x: bool| axis(plot, first, x).and_then(|a| a.child(ns::C, "title"));
            let (horizontal, vertical) = if bar { (&chart.val_title, &chart.cat_title) } else { (&chart.cat_title, &chart.val_title) };
            if let Some(t) = horizontal.as_ref().and_then(|t| texts.title(ctx, title_of(!bar), t, false, bounds.w)) {
                let place = saved_place(title_of(!bar), &b);
                let (x, y) = place.map_or((bounds.x, bounds.y + bounds.h - t.h), |p| (p.x - (t.width - t.w) / 2., p.y));
                t.draw(ctx, x, y, &mut items);
                bounds.h -= t.h;
            }
            if let Some(t) = vertical.as_ref().and_then(|t| texts.title(ctx, title_of(bar), t, false, bounds.h)) {
                let mut lines = Vec::new();
                t.draw(ctx, -(t.width - t.w) / 2., 0., &mut lines);
                let middle = saved_place(title_of(bar), &b)
                    .map_or((bounds.x + t.h / 2., bounds.y + bounds.h / 2.), |p| (p.x + t.h / 2., p.y + t.w / 2.));
                items.push(Item::Group {
                    x: r(middle.0 - t.w / 2.),
                    y: r(middle.1 - t.h / 2.),
                    w: r(t.w),
                    h: r(t.h),
                    rot: 270.,
                    fh: false,
                    fv: false,
                    clip: false,
                    id: None,
                    items: lines,
                });
                let size = t.h * 1.2;
                bounds.x += size;
                bounds.w -= size;
            }
            axes(
                ctx,
                &texts,
                &layers,
                plot,
                PlotOptions { blanks, dates, chart: b, place, parts: build.is_some(), cut_up: build.is_some_and(|by| by != Build::Series) },
                bounds,
                &mut items,
            )?;
        }
    }
    if let Some(build) = build {
        items = by_part(ctx, items, build, &b);
    }
    // Marked, so a dark page leaves the chart's colors as they are (src/engine/pageColors.ts).
    Some(Item::Group {
        x: 0.0,
        y: 0.0,
        w: r(b.w),
        h: r(b.h),
        rot: 0.0,
        fh: false,
        fv: false,
        clip: build.is_none(),
        id: Some("chart".into()),
        items,
    })
}

/// Begins the id of what draws a point, or all of a series, until [`by_part`].
const POINT: char = '\u{1}';

/// Marks what was drawn from `from` on as a point of a series, or as all of it.
fn mark(out: &mut Vec<Item>, from: usize, on: bool, series: usize, point: Option<usize>) {
    if !on || out.len() <= from {
        return;
    }
    let items = out.split_off(from);
    let id = Some(format!("{POINT}{series} {}", point.unwrap_or(0)));
    out.push(Item::Group { x: 0., y: 0., w: 0., h: 0., rot: 0., fh: false, fv: false, clip: false, id, items });
}

/// `items` as one that's animated by itself, in the box they take, or cut off at `within`.
pub(super) fn part(ctx: &mut Ctx, id: String, mut items: Vec<Item>, within: Option<[f64; 4]>) -> Option<Item> {
    let size = |s: u32| ctx.styles.get(StyleId(s)).full_px;
    let [x0, y0, x1, y1] = within.or_else(|| super::effects::extent(&items, &size))?;
    let (x, y) = (r(x0), r(y0));
    items.iter_mut().for_each(|i| super::draw::shift(i, -x, -y));
    let clip = within.is_some();
    Some(Item::Group { x, y, w: r(x1 - x), h: r(y1 - y), rot: 0., fh: false, fv: false, clip, id: Some(id), items })
}

/// A chart's drawing with each part it builds by in a group of its own, over one with all the rest.
fn by_part(ctx: &mut Ctx, items: Vec<Item>, build: Build, b: &Boxed) -> Vec<Item> {
    let mut parts: Vec<(String, Option<[f64; 4]>, Vec<Item>)> = Vec::new();
    let mut rest = Vec::new();
    let mut sort = |item: Item, plot: Option<(f64, f64, Option<[f64; 4]>)>, rest: &mut Vec<Item>| match item {
        Item::Group { id: Some(id), x, y, items, .. } if id.starts_with(POINT) => {
            let (s, c) = id[POINT.len_utf8()..].split_once(' ').unwrap_or(("0", "0"));
            let id = match build {
                Build::Category => format!("c{c}"),
                Build::SeriesPoints | Build::CategoryPoints => format!("s{s}c{c}"),
                _ => format!("s{s}"),
            };
            let (dx, dy, within) = plot.unwrap_or_default();
            let moved = items.into_iter().map(|mut i| {
                super::draw::shift(&mut i, dx + x, dy + y);
                i
            });
            match parts.iter_mut().find(|p| p.0 == id) {
                Some(p) => {
                    p.1 = p.1.or(within);
                    p.2.extend(moved);
                }
                None => parts.push((id, within, moved.collect())),
            }
        }
        item => rest.push(item),
    };
    for item in items {
        match item {
            // The plot.
            Item::Group { x, y, w, h, rot, fh, fv, clip, id: None, items } if rot == 0. => {
                let mut left = Vec::new();
                let within = clip.then_some([x, y, x + w, y + h]);
                items.into_iter().for_each(|i| sort(i, Some((x, y, within)), &mut left));
                if !left.is_empty() {
                    rest.push(Item::Group { x, y, w, h, rot, fh, fv, clip, id: None, items: left });
                }
            }
            item => sort(item, None, &mut rest),
        }
    }
    let whole =
        Item::Group { x: 0., y: 0., w: r(b.w), h: r(b.h), rot: 0., fh: false, fv: false, clip: false, id: Some("bg".into()), items: rest };
    std::iter::once(whole).chain(parts.into_iter().filter_map(|(id, within, items)| part(ctx, id, items, within))).collect()
}

/// The space around a chart's parts.
fn padding(chart: &Boxed) -> f64 {
    (chart.w.min(chart.h) * 0.045).clamp(5.0, 18.0)
}

struct Layer<'a> {
    group: &'a Element,
    xml: Vec<&'a Element>,
    chart: Chart,
    colors: SeriesColors,
}

pub(super) fn has_series(root: &Element) -> bool {
    if !bounded_cache(root) {
        return false;
    }
    if root.in_ns(ns::CX) {
        let Some(region) = root.path(ns::CX, &["chart", "plotArea", "plotAreaRegion"]) else { return false };
        // Several series can refer to the same data, so count those levels
        // once per reference, as in data::extended.
        let mut budget = MAX_POINTS * 6;
        for s in region.children_named(ns::CX, "series") {
            for category in [true, false] {
                if let Some(level) = data::levels(root, s, category).and_then(|d| d.child(ns::CX, "lvl")) {
                    let count = level.attr("ptCount").and_then(|v| v.parse().ok()).unwrap_or(0);
                    let end =
                        level.children_named(ns::CX, "pt").filter_map(|p| p.attr("idx")?.parse::<usize>().ok()).max().map_or(0, |i| i + 1);
                    let Some(left) = budget.checked_sub(count.max(end)) else { return false };
                    budget = left;
                }
            }
        }
        region.child(ns::CX, "series").is_some()
    } else {
        root.path(ns::C, &["chart", "plotArea"]).is_some_and(|plot| groups(plot).any(|g| g.child(ns::C, "ser").is_some()))
    }
}

// Check sparse indexes before expanding any caches. Count declared points across all series.
fn bounded_cache(root: &Element) -> bool {
    fn visit(el: &Element, budget: &mut usize, series: &mut usize) -> bool {
        if el.is(ns::C, "ser") || el.is(ns::CX, "series") {
            *series += 1;
            if *series > 256 {
                return false;
            }
        }
        let count = if el.is(ns::CX, "lvl") { el.attr("ptCount") } else { val(el, "ptCount") };
        let mut n = count.map_or(0, |v| v.parse::<usize>().unwrap_or(usize::MAX));
        for p in el.elements().filter(|e| e.is(ns::C, "pt") || e.is(ns::CX, "pt")) {
            let Some(i) = p.attr("idx").and_then(|v| v.parse::<usize>().ok()) else { return false };
            n = n.max(i.saturating_add(1));
        }
        if n > MAX_POINTS || n > *budget {
            return false;
        }
        *budget -= n;
        el.elements().all(|e| visit(e, budget, series))
    }
    visit(root, &mut (MAX_POINTS * 6), &mut 0)
}

fn val<'a>(el: &'a Element, name: &str) -> Option<&'a str> {
    el.child(ns::C, name)?.attr("val")
}

fn number(el: &Element, key: &str) -> Option<f64> {
    val(el, key)?.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn yes(el: &Element, key: &str) -> bool {
    el.child(ns::C, key).is_some_and(|e| e.attr("val").and_then(office_core::units::parse_bool).unwrap_or(true))
}

#[derive(Clone, Copy, Default)]
struct AxisScaling {
    min: Option<f64>,
    max: Option<f64>,
    reverse: bool,
    log: Option<f64>,
    unit: Option<f64>,
    /// The most steps there's room for, if fewer than ten.
    most: Option<f64>,
}

fn axis_range(low: f64, high: f64, symmetric: bool) -> Option<(f64, f64)> {
    if !low.is_finite() || !high.is_finite() || low > high {
        return None;
    }
    let (low, high) = if low == high {
        let pad = (low.abs() * 1e-6).max(if symmetric { 0.5 } else { 1.0 });
        if symmetric {
            (low - pad, high + pad)
        } else {
            (low, low + pad)
        }
    } else {
        (low, high)
    };
    let span = high - low;
    (low.is_finite() && high.is_finite() && span.is_finite() && span > 0.0).then_some((low, high))
}

impl AxisScaling {
    fn position(self, v: f64, low: f64, high: f64) -> f64 {
        let (v, low, high) = if self.log.is_some() { (v.max(low * 1e-6).ln(), low.ln(), high.ln()) } else { (v, low, high) };
        let span = high - low;
        if !v.is_finite() || !span.is_finite() || span <= 0.0 {
            return 0.0;
        }
        let delta = v - low;
        let at = if delta.is_finite() { delta / span } else { v / span - low / span };
        let at = if at.is_finite() { at.clamp(-1e6, 1e6) } else { 0.0 };
        if self.reverse {
            1.0 - at
        } else {
            at
        }
    }
}

fn axis<'a>(plot: &'a Element, g: &Element, x: bool) -> Option<&'a Element> {
    let scatter = matches!(g.local.as_str(), "bubbleChart" | "scatterChart");
    let ids: Vec<_> = g.children_named(ns::C, "axId").filter_map(|e| e.attr("val")).collect();
    let mut axes = plot
        .elements()
        .filter(|e| e.in_ns(ns::C) && if scatter || !x { e.local == "valAx" } else { matches!(e.local.as_str(), "catAx" | "dateAx") });
    if ids.is_empty() {
        return axes.nth(usize::from(scatter && !x));
    }
    axes.find(|e| val(e, "axId").is_some_and(|id| if scatter { ids.get(usize::from(!x)) == Some(&id) } else { ids.contains(&id) }))
}

fn scaling(axis: Option<&Element>) -> AxisScaling {
    let Some(ax) = axis else { return AxisScaling::default() };
    let s = ax.child(ns::C, "scaling").unwrap_or(ax);
    AxisScaling {
        min: number(s, "min"),
        max: number(s, "max"),
        reverse: val(s, "orientation") == Some("maxMin"),
        log: number(s, "logBase").filter(|v| *v >= 2.0),
        unit: number(ax, "majorUnit").filter(|v| *v > 0.),
        most: None,
    }
}

fn solid(props: Option<&Element>) -> Option<Color> {
    Color::in_drawingml(props?.child(ns::A, "solidFill")?)
}

/// Where the file puts a part that was moved by hand, as shares of the chart. A place with no size
/// (a title's) leaves it at zero.
fn saved_place(part: Option<&Element>, chart: &Boxed) -> Option<Boxed> {
    let layout = part?.path(ns::C, &["layout", "manualLayout"])?;
    if val(layout, "xMode") != Some("edge") || val(layout, "yMode") != Some("edge") {
        return None;
    }
    let share = |name: &str| number(layout, name).map(|v| v.clamp(0., 1.5));
    let (x, y) = (share("x")? * chart.w, share("y")? * chart.h);
    let size = |name: &str, mode: &str, start: f64, all: f64| {
        share(name).map_or(0., |v| if val(layout, mode) == Some("edge") { v * all - start } else { v * all })
    };
    Some(Boxed { x, y, w: size("w", "wMode", x, chart.w), h: size("h", "hMode", y, chart.h), ..Default::default() })
}

fn shows_marker(group: &Element, series: &Element) -> bool {
    match val(group, "scatterStyle") {
        Some(style) => matches!(style, "marker" | "lineMarker" | "smoothMarker"),
        None if group.local == "scatterChart" => true,
        None => series.child(ns::C, "marker").is_some() || yes(group, "marker") || val(group, "radarStyle") == Some("marker"),
    }
}

/// Whether a scatter chart joins its points.
fn connects(group: &Element) -> bool {
    matches!(val(group, "scatterStyle"), Some("line" | "lineMarker" | "smooth" | "smoothMarker"))
}

fn stroke_width(line: Option<&Element>) -> f64 {
    line.and_then(|l| l.attr("w")?.parse::<f64>().ok()).map_or(2.5, |w| (w / 9525.).clamp(0.1, 50.))
}

fn dash(line: Option<&Element>) -> &'static str {
    super::draw::dash_name(line.and_then(|l| l.child(ns::A, "prstDash")?.attr("val")))
}

/// The color behind a chart or its plot: a gradient's middle one, as [`super::draw::fill_css`] draws
/// it, so text picked to stand out from it still does.
fn area(props: Option<&Element>) -> Option<Color> {
    solid(props).or_else(|| {
        let stops: Vec<_> = props?.path(ns::A, &["gradFill", "gsLst"])?.children_named(ns::A, "gs").collect();
        Color::in_drawingml(stops.get(stops.len() / 2)?)
    })
}

struct SeriesColors {
    series: Vec<Option<String>>,
    points: Vec<std::collections::HashMap<usize, String>>,
    palette: [String; 6],
    /// Each series' place in the palette: its `idx`, which stays when series are reordered.
    slots: Vec<usize>,
    vary: bool,
}

impl SeriesColors {
    fn new(group: &Element, color: &impl Fn(&Color) -> Rgba, theme: Option<&office_core::drawing::Theme>, radial: bool) -> Self {
        let fallback = [0x4472C4, 0xED7D31, 0xA5A5A5, 0xFFC000, 0x5B9BD5, 0x70AD47];
        let palette = std::array::from_fn(|i| {
            let key = format!("accent{}", i + 1);
            if theme.is_some_and(|t| t.scheme_color(&key).is_some()) {
                color(&Color::scheme(&key)).css()
            } else {
                format!("#{:06X}", fallback[i])
            }
        });
        let ns = if group.in_ns(ns::CX) { ns::CX } else { ns::C };
        let tag = if ns == ns::CX { "series" } else { "ser" };
        let mut style: Vec<_> = if group.is(ns::C, "plotArea") {
            groups(group).flat_map(|g| g.children_named(ns, tag)).enumerate().collect()
        } else {
            group.children_named(ns, tag).enumerate().collect()
        };
        style.sort_by_key(|(i, s)| series_order(s, *i));
        let ink = |el: &Element| {
            let props = el.child(ns, "spPr");
            solid(props)
                .or_else(|| solid(props?.child(ns::A, "ln")))
                .or_else(|| solid(el.path(ns, &["marker", "spPr"])))
                .map(|c| color(&c).css())
        };
        let slots = style.iter().map(|(i, s)| val(s, "idx").and_then(|v| v.parse().ok()).unwrap_or(*i)).collect();
        let (series, points) = style
            .into_iter()
            .map(|(_, s)| {
                let series = ink(s);
                let points = s
                    .children_named(ns, if ns == ns::C { "dPt" } else { "dataPt" })
                    .filter_map(|p| Some((val(p, "idx").or_else(|| p.attr("idx"))?.parse().ok()?, ink(p)?)))
                    .collect();
                (series, points)
            })
            .unzip();
        let vary = val(group, "varyColors").and_then(office_core::units::parse_bool).unwrap_or(radial);
        Self { series, points, palette, slots, vary }
    }

    fn at(&self, series: usize, point: Option<usize>) -> String {
        point
            .and_then(|p| self.points[series].get(&p))
            .or(self.series[series].as_ref())
            .unwrap_or(&self.palette[if self.vary { point.unwrap_or(series) } else { self.slots[series] } % self.palette.len()])
            .clone()
    }
}

fn label(ctx: &mut Ctx, style: StyleId, text: &str, limit: f64) -> Option<Item> {
    let text = text.trim();
    if text.is_empty() || text.len() > 512 {
        return None;
    }
    let w = ctx.measure.width(ctx.host, ctx.styles.font(style), text);
    (w <= limit).then(|| Item::Text { x: 0.0, y: 0.0, w: r(w), s: style.0, text: text.into(), ws: 0.0, link: None, rtl: false })
}

fn place(mut item: Item, x0: f64, y0: f64, align: f64) -> Item {
    if let Item::Text { x, y, w, .. } = &mut item {
        *x = r(x0 - *w * align);
        *y = r(y0);
    }
    item
}

fn rings(
    chart: &Chart,
    group: &Element,
    colors: &SeriesColors,
    b: Boxed,
    out: &mut Vec<Item>,
    text: Option<(&mut Ctx, &Texts, DateSystem, Boxed)>,
    (placed, parts): (bool, bool),
) {
    // A legend or title can leave a small chart no room.
    if b.w <= 0. || b.h <= 0. {
        return;
    }
    let hole = if chart.kind == ChartKind::Doughnut {
        f64::from(val(group, "holeSize").and_then(|v| v.parse::<u32>().ok()).unwrap_or(50).clamp(10, 90)) / 100.0
    } else {
        0.0
    };
    let start = f64::from(val(group, "firstSliceAng").and_then(|v| v.parse::<i32>().ok()).unwrap_or(0) % 360).to_radians() - PI / 2.0;
    let mut series: Vec<_> = group.children_named(ns::C, "ser").enumerate().collect();
    series.sort_by_key(|(i, s)| series_order(s, *i));
    let depth = group.local == "pie3DChart";
    let flat = if depth { 0.7 } else { 1. };
    // A 3D pie is an ellipse, with its edge under it.
    let mut radius = if depth { b.w.min(b.h / (flat + 0.075)) } else { b.w.min(b.h) } / 2.0;
    // Each slice's label, laid out first: one that goes outside makes the pie smaller.
    let mut words: std::collections::HashMap<(usize, usize), labels::Label> = Default::default();
    let looks = text.as_ref().map(|t| t.1);
    let mut ctx = text.map(|(ctx, texts, dates, whole)| {
        for (i, s) in chart.series.iter().enumerate() {
            let Some(l) = Labels::new(ctx, texts, series[i].1, group, s, dates, whole) else { continue };
            let sum = s.cache.values.iter().flatten().map(|v| v.abs()).sum::<f64>();
            for (j, v) in s.cache.values.iter().enumerate().filter_map(|(j, v)| Some((j, v.filter(|v| *v != 0.)?))) {
                let category = s.cache.categories.get(j).map(String::as_str);
                let point = Labelled { i: j, value: v, category, share: (sum > 0.).then_some(v.abs() / sum) };
                words.extend(l.at(ctx, &point).map(|w| ((i, j), w)));
            }
        }
        ctx
    });
    if chart.kind != ChartKind::Doughnut {
        let outside: Vec<_> = words.values().filter(|w| w.place == Some(Place::OutsideEnd)).collect();
        let (w, h) = outside.iter().fold((0_f64, 0_f64), |(w, h), l| (w.max(l.w), h.max(l.h)));
        if !outside.is_empty() && !placed {
            radius = (b.w / 2. - w - 6.).min(b.h / 2. - h - 4.).clamp(radius * 0.4, radius);
        }
    }
    let thick = radius * (1.0 - hole) / chart.series.len() as f64;
    let mut labels = Vec::new();
    for (i, s) in chart.series.iter().enumerate() {
        let source = series[i].1;
        let styled = data::styled(source);
        let explosion = number(source, "explosion").unwrap_or(0.).clamp(0., 100.) * radius / 100.;
        let offsets: std::collections::HashMap<_, _> = source
            .children_named(ns::C, "dPt")
            .filter_map(|p| Some((val(p, "idx")?.parse::<usize>().ok()?, number(p, "explosion")?.clamp(0., 100.) * radius / 100.)))
            .collect();
        let max = s.cache.values.iter().flatten().filter(|v| v.is_finite()).map(|v| v.abs()).fold(0.0, f64::max);
        if max == 0.0 {
            continue;
        }
        let shares = s.cache.values.iter().map(|v| v.filter(|v| v.is_finite()).map_or(0.0, |v| v.abs() / max));
        let sum = shares.clone().sum::<f64>();
        let inner = radius * hole + thick * i as f64;
        let mut a = start;
        for (j, share) in shares.enumerate().filter(|(_, v)| *v > 0.0) {
            let end = a + share / sum * TAU;
            let (from, said) = (out.len(), labels.len());
            let mid = (a + end) * 0.5;
            let offset = offsets.get(&j).copied().unwrap_or(explosion);
            let cx = b.x + b.w / 2. + offset * mid.cos();
            let cy = b.y + b.h / 2. + offset * mid.sin();
            if let Some((word, ctx)) = words.remove(&(i, j)).zip(ctx.as_mut()) {
                let dist = if chart.kind == ChartKind::Doughnut {
                    inner + thick / 2.
                } else {
                    word.in_slice(a, end, radius, flat).unwrap_or_else(|| {
                        // Just past the rim, wherever the label's box meets it.
                        radius + (word.w / 2. * mid.cos()).abs() + (word.h / 2. * mid.sin()).abs() + 4.
                    })
                };
                word.draw(ctx, (cx + dist * mid.cos(), cy + dist * mid.sin() * flat), &mut labels);
                mark(&mut labels, said, parts, i, Some(j));
            }
            let mut d = String::new();
            if depth {
                let xy = |t: f64| (cx + radius * t.cos(), cy + radius * 0.7 * t.sin());
                let steps = ((end - a) * 40.).ceil() as usize;
                let mut top: Vec<_> = (0..=steps).map(|k| xy(a + (end - a) * k as f64 / steps.max(1) as f64)).collect();
                let fill = colors.at(i, Some(j));
                for edge in top.windows(2).filter(|pair| pair[0].1 > cy) {
                    let (u, v) = (edge[0], edge[1]);
                    let side = [u, v, (v.0, v.1 + radius * 0.15), (u.0, u.1 + radius * 0.15)];
                    polygon(out, &side, Some(fill.clone()), Some(fill.clone()), 0.8);
                    polygon(out, &side, Some("rgba(0,0,0,0.2)".into()), None, 0.);
                }
                top.push((cx, cy));
                polygon(out, &top, Some(fill), None, 0.);
                mark(out, from, parts, i, Some(j));
                a = end;
                continue;
            }
            let point = styled.get(&j).copied();
            let edge = looks.and_then(|t| t.outline(point.or(Some(source))));
            arc(&mut d, 'M', inner + thick, a, end);
            if inner == 0.0 {
                d.push_str("L0 0");
            } else {
                arc(&mut d, 'L', inner, end, a);
            }
            d.push('Z');
            out.push(Item::Path {
                x: r(cx),
                y: r(cy),
                d,
                fill: Some(colors.at(i, Some(j))),
                stroke: edge.as_ref().map(|e| e.0.clone()),
                sw: edge.as_ref().map_or(0., |e| r(e.1)),
                dash: "solid",
                ink: false,
            });
            mark(out, from, parts, i, Some(j));
            a = end;
        }
    }
    out.extend(labels);
}

fn arc(d: &mut String, command: char, radius: f64, start: f64, end: f64) {
    let xy = |a: f64| (r(radius * a.cos()), r(radius * a.sin()));
    let (x, y) = xy(start);
    let _ = write!(d, "{command}{x} {y}");
    // An SVG arc cannot start and end at the same point. Split a full circle at its midpoint.
    let delta = end - start;
    let sweep = u8::from(delta > 0.0);
    let radius = r(radius);
    if delta.abs() >= TAU - 1e-9 {
        let (x, y) = xy(start + delta / 2.0);
        let _ = write!(d, "A{radius} {radius} 0 0 {sweep} {x} {y}");
    }
    let (x, y) = xy(end);
    let large = u8::from(delta.abs() > PI && delta.abs() < TAU - 1e-9);
    let _ = write!(d, "A{radius} {radius} 0 {large} {sweep} {x} {y}");
}

fn scatter_x(series: &ChartSeries, i: usize) -> Option<f64> {
    if series.categories.is_none() && series.cache.categories.is_empty() {
        return Some((i + 1) as f64);
    }
    let x = series.cache.categories.get(i)?.trim();
    // Names instead of numbers count 1, 2, 3.
    x.parse::<f64>().ok().filter(|v| v.is_finite()).or((!x.is_empty() && x.parse::<f64>().is_err()).then_some((i + 1) as f64))
}

fn tick_text(v: f64) -> String {
    if v != 0.0 && !(0.01..100_000.0).contains(&v.abs()) {
        format!("{v:.1e}")
    } else {
        format!("{v:.2}").trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

type Point = (f64, f64);

fn line(out: &mut Vec<Item>, a: Point, z: Point, ink: &str) {
    out.push(Item::Line { x1: r(a.0), y1: r(a.1), x2: r(z.0), y2: r(z.1), color: ink.into(), w: 0.9, dash: "solid" });
}

fn rect(out: &mut Vec<Item>, a: Point, z: Point, fill: String) {
    out.push(Item::Rect { x: r(a.0.min(z.0)), y: r(a.1.min(z.1)), w: r((a.0 - z.0).abs()), h: r((a.1 - z.1).abs()), fill: Some(fill) });
}

fn path(out: &mut Vec<Item>, d: String, fill: Option<String>, stroke: Option<String>, sw: f64) {
    out.push(Item::Path { x: 0., y: 0., d, fill, stroke, sw, dash: "solid", ink: false });
}

fn dot(out: &mut Vec<Item>, (x, y): Point, radius: f64, fill: String) {
    let mut d = String::new();
    arc(&mut d, 'M', radius, 0., TAU);
    out.push(Item::Path { x: r(x), y: r(y), d, fill: Some(fill), stroke: None, sw: 0., dash: "solid", ink: false });
}

fn polygon(out: &mut Vec<Item>, points: &[Point], fill: Option<String>, stroke: Option<String>, width: f64) {
    if points.is_empty() {
        return;
    }
    let mut d = String::new();
    for (i, &(x, y)) in points.iter().enumerate() {
        let _ = write!(d, "{}{} {}", if i == 0 { 'M' } else { 'L' }, r(x), r(y));
    }
    if fill.is_some() {
        d.push('Z');
    }
    path(out, d, fill, stroke, width);
}

impl AxisScaling {
    fn range(self, values: impl Iterator<Item = f64>, include_zero: bool) -> Option<(f64, f64)> {
        let (mut lo, mut hi) = values
            .filter(|v| v.is_finite() && (self.log.is_none() || *v > 0.))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
        if let Some(base) = self.log {
            if !lo.is_finite() {
                lo = 1.;
                hi = base;
            }
            lo = base.powf(lo.log(base).floor());
            hi = base.powf(hi.log(base).ceil());
            if hi == lo {
                hi *= base;
            }
        } else if include_zero && lo.is_finite() {
            // Office's rules: a twentieth of the values' spread past the furthest one, and from zero
            // unless they're all close together.
            let spread = hi - lo;
            let near = spread > 0. && spread.is_finite();
            (lo, hi) = if near && lo > 0. && spread <= hi / 6. {
                (lo - spread / 2., hi + spread * 0.05)
            } else if near && hi < 0. && spread <= -lo / 6. {
                (lo - spread * 0.05, hi + spread / 2.)
            } else {
                let past = if near { spread * 0.05 } else { 0. };
                (if lo < 0. { lo - past } else { 0. }, if hi > 0. { hi + past } else { 0. })
            };
            if hi > lo && (hi - lo).is_finite() {
                // Rounding out can take a step more than there's room for, so settle it twice.
                let (from, to) = (self.min.unwrap_or(lo), self.max.unwrap_or(hi));
                for _ in 0..2 {
                    let step = self.step(self.min.unwrap_or(lo), self.max.unwrap_or(hi));
                    lo = (from / step + 1e-9).floor() * step;
                    hi = (to / step - 1e-9).ceil() * step;
                }
            }
        }
        let valid = |v: &f64| self.log.is_none() || *v > 0.;
        axis_range(self.min.filter(valid).unwrap_or(lo), self.max.filter(valid).unwrap_or(hi), !include_zero && self.log.is_none())
    }
    fn step(self, lo: f64, hi: f64) -> f64 {
        self.unit
            .unwrap_or_else(|| {
                let raw = (hi - lo) / self.most.unwrap_or(10.).clamp(1., 10.) * (1. - 1e-9);
                let power = 10f64.powf(raw.log10().floor());
                [1., 2., 5., 10.].into_iter().map(|v| v * power).find(|&v| v >= raw).unwrap_or(raw)
            })
            .max(f64::MIN_POSITIVE)
    }
    fn ticks(self, (lo, hi): (f64, f64)) -> Vec<f64> {
        if let Some(base) = self.log {
            let mut ticks = vec![lo];
            let mut v = base.powf(lo.log(base).floor() + 1.);
            while v < hi && ticks.len() < 16 {
                if v > lo {
                    ticks.push(v);
                }
                v *= base;
            }
            ticks.push(hi);
            return ticks;
        }
        let step = self.step(lo, hi);
        if step <= 0. || (hi - lo) / step > 30. {
            return vec![lo, hi];
        }
        (0..=30).map(|i| lo + i as f64 * step).take_while(|&v| v <= hi + step * 1e-8).collect()
    }
}

impl Layer<'_> {
    fn count(&self) -> usize {
        self.chart.series.iter().map(|s| s.cache.values.len()).max().unwrap_or(0)
    }
    // A positive stack and a negative stack meet at zero in each category.
    fn stacked(&self, blanks: Option<&str>) -> Vec<Vec<Option<Point>>> {
        let stack = self.chart.grouping != ChartGrouping::Standard;
        let percent = self.chart.grouping == ChartGrouping::PercentStacked;
        let mut totals = vec![0.; self.count()];
        if percent {
            for s in &self.chart.series {
                for (j, v) in s.cache.values.iter().enumerate() {
                    totals[j] += v.unwrap_or_default().abs();
                }
            }
        }
        let mut bases = vec![[0., 0.]; self.count()];
        self.chart
            .series
            .iter()
            .map(|s| {
                s.cache
                    .values
                    .iter()
                    .enumerate()
                    .map(|(i, v)| {
                        let mut v = v.or((blanks == Some("zero")).then_some(0.))?;
                        if percent && totals[i] > 0. {
                            v /= totals[i];
                        }
                        let base = &mut bases[i][usize::from(v < 0.)];
                        let start = *base;
                        if stack {
                            *base += v;
                        }
                        Some((start, start + v))
                    })
                    .collect()
            })
            .collect()
    }
}

struct PlotOptions<'a> {
    blanks: Option<&'a str>,
    dates: DateSystem,
    chart: Boxed,
    /// Where the file puts the plot.
    place: Option<Boxed>,
    /// Whether each point is a part of its own ([`mark`]).
    parts: bool,
    /// And whether its lines and areas come in a piece to a point.
    cut_up: bool,
}

fn formatted(value: f64, code: Option<&str>, dates: DateSystem) -> String {
    match code.filter(|c| !c.eq_ignore_ascii_case("general") && !c.is_empty()) {
        Some(code) => numfmt::format(&office_core::model::Value::Number(value), code, dates).text,
        // Steps add up to values like 0.30000000000000004.
        None => numfmt::format(&office_core::model::Value::Number(format!("{value:.9e}").parse().unwrap_or(value)), "General", dates).text,
    }
}

/// One of a chart's straight lines: its color, width and dash.
struct Rule(String, f64, &'static str);

impl Rule {
    fn plain(ink: &str) -> Rule {
        Rule(ink.into(), 0.9, "solid")
    }

    fn draw(&self, out: &mut Vec<Item>, a: Point, z: Point) {
        out.push(Item::Line { x1: r(a.0), y1: r(a.1), x2: r(z.0), y2: r(z.1), color: self.0.clone(), w: r(self.1), dash: self.2 });
    }
}

fn val_of<'a>(axis: Option<&'a Element>, name: &str) -> Option<&'a str> {
    val(axis?, name)
}

fn width_of(item: &Item) -> f64 {
    match item {
        Item::Text { w, .. } => *w,
        _ => 0.,
    }
}

/// A value axis: its range, and where its ticks and their text go.
struct ValueAxis {
    scale: AxisScaling,
    lo: f64,
    hi: f64,
    px: f64,
    place: usize,
    /// The text is at the other axis's high end, or its low one, wherever this axis is.
    far: Option<bool>,
    ticks: Vec<(f64, Option<Item>)>,
}

impl ValueAxis {
    fn new(
        ctx: &mut Ctx,
        texts: &Texts,
        axis: Option<&Element>,
        percent: bool,
        values: impl Iterator<Item = f64>,
        (dates, flat, room): (DateSystem, bool, f64),
    ) -> Option<ValueAxis> {
        let style = texts.style(ctx, axis);
        let px = ctx.styles.get(style).full_px;
        let mut scale = scaling(axis);
        scale.most = Some(room / px / if flat { 3.5 } else { 1.6 });
        let values: Vec<f64> = values.collect();
        if percent {
            // Parts of a whole end at the whole, below zero too.
            scale.max = scale.max.or(Some(1.));
            scale.min = scale.min.or(values.iter().any(|v| *v < 0.).then_some(-1.));
        }
        let (lo, hi) = scale.range(values.into_iter(), true)?;
        let shown = !axis.is_some_and(|a| yes(a, "delete")) && val_of(axis, "tickLblPos") != Some("none");
        let code = axis.and_then(|a| a.child(ns::C, "numFmt")?.attr("formatCode"));
        let ticks = scale.ticks((lo, hi)).into_iter();
        let ticks = ticks
            .map(|t| {
                let text = if percent && !code.is_some_and(|c| c.contains('%')) {
                    format!("{}%", tick_text(t * 100.))
                } else {
                    formatted(t, code, dates)
                };
                (t, if shown { label(ctx, style, &text, room) } else { None })
            })
            .collect();
        let place = match (flat, val_of(axis, "axPos")) {
            (true, Some("t")) => 1,
            (true, _) => 3,
            (false, Some("r")) => 2,
            (false, _) => 0,
        };
        Some(ValueAxis {
            scale,
            lo,
            hi,
            px,
            place,
            far: val_of(axis, "tickLblPos").and_then(|p| Some(p == "high").filter(|h| *h || p == "low")),
            ticks,
        })
    }

    /// Which side of the plot its text goes: 0 left, 1 top, 2 right, 3 bottom. "Low" and "high" are
    /// the ends of the other axis, whichever way that runs.
    fn side(&self, flat: bool, turned: bool) -> usize {
        match self.far {
            Some(far) => match (flat, far != turned) {
                (true, true) => 1,
                (true, false) => 3,
                (false, true) => 2,
                (false, false) => 0,
            },
            None => self.place,
        }
    }
}

fn axes(
    ctx: &mut Ctx,
    texts: &Texts,
    layers: &[Layer],
    plot: &Element,
    options: PlotOptions<'_>,
    mut b: Boxed,
    out: &mut Vec<Item>,
) -> Option<()> {
    let first = layers[0].group;
    let PlotOptions { blanks, dates, chart, place: saved, parts, cut_up } = options;
    let bar = layers[0].chart.kind == ChartKind::Bar;
    let n = layers.iter().map(Layer::count).max()?.max(1);
    let stacks: Vec<_> = layers.iter().map(|l| l.stacked(blanks)).collect();
    // The plot's saved place is the plot alone, or with the axes' text around it.
    let inner = saved.filter(|_| plot.path(ns::C, &["layout", "manualLayout"]).is_some_and(|l| val(l, "layoutTarget") == Some("inner")));
    if let Some(place) = saved.filter(|_| inner.is_none()) {
        b = place;
    }
    let full = inner.unwrap_or(b);
    let id = |g: &Element| axis(plot, g, false).and_then(|a| val(a, "axId"));
    let values: Vec<_> = layers
        .iter()
        .map(|l| {
            let ys = layers.iter().zip(&stacks).filter(|(o, _)| id(o.group) == id(l.group));
            let ys = ys.flat_map(|(_, s)| s.iter().flatten().flatten().map(|p| p.1));
            let percent = l.chart.grouping == ChartGrouping::PercentStacked;
            ValueAxis::new(ctx, texts, axis(plot, l.group, false), percent, ys, (dates, bar, if bar { full.w } else { full.h }))
        })
        .collect();

    // What the axes' text takes of each side of the plot: left, top, right, bottom.
    let mut room = [0_f64; 4];
    let x_axis = axis(plot, first, true);
    let x_shown = !x_axis.is_some_and(|a| yes(a, "delete"));
    let cat_style = texts.style(ctx, x_axis);
    let cat_px = ctx.styles.get(cat_style).full_px;
    let ink = ctx.styles.get(cat_style).color.css();
    let turned = scaling(x_axis).reverse;
    for v in values.iter().flatten() {
        let (w, last) = v.ticks.iter().filter_map(|t| t.1.as_ref()).fold((0., 0.), |(m, _), t| (width_of(t).max(m), width_of(t)));
        if w > 0. {
            let side = v.side(bar, turned);
            room[side] = room[side].max(if bar { v.px * 1.5 } else { w + v.px * 0.6 });
            if bar {
                room[2] = room[2].max(last / 2. - v.px * 0.5);
            }
        }
    }
    let scatter = layers[0].chart.kind == ChartKind::Scatter;
    // A scatter chart's x axis has values too.
    let across = if scatter {
        let xs = layers.iter().zip(&stacks).flat_map(|(l, stack)| l.chart.series.iter().zip(stack));
        let xs = xs.flat_map(|(s, values)| values.iter().enumerate().filter_map(move |(i, p)| p.and_then(|_| scatter_x(s, i))));
        ValueAxis::new(ctx, texts, x_axis, false, xs, (dates, true, full.w))
    } else {
        None
    };
    if let Some(last) = across.as_ref().and_then(|x| x.ticks.last()?.1.as_ref()) {
        room[2] = room[2].max(width_of(last) / 2. - cat_px * 0.5);
    }
    let place_of = if val_of(x_axis, "tickLblPos") == Some("high") { Some(if bar { "r" } else { "t" }) } else { val_of(x_axis, "axPos") };
    let cat_side = match (bar, place_of) {
        (true, Some("r")) => 2,
        (true, _) => 0,
        (false, Some("t")) => 1,
        (false, _) => 3,
    };
    let categories = layers[0].chart.series.iter().max_by_key(|s| s.cache.categories.len())?;
    let date = x_axis.is_some_and(|a| a.local == "dateAx");
    let code = x_axis.and_then(|a| a.child(ns::C, "numFmt")?.attr("formatCode")).or(date.then_some("m/d/yy"));
    let name = |j: usize| {
        let text = categories.cache.categories.get(j).cloned().unwrap_or_else(|| (j + 1).to_string());
        match text.parse::<f64>() {
            Ok(v) if code.is_some() => formatted(v, code, dates),
            _ => text,
        }
    };
    // Beside a plot with a place of its own, names have the room left there.
    let beside = match (inner, cat_side) {
        (Some(p), 0) => p.x - (b.x - padding(&chart)),
        (Some(p), 1) => p.y - (b.y - padding(&chart)),
        (Some(p), 2) => (chart.w - p.x - p.w).max(names::SHARE * chart.w),
        (Some(p), _) => chart.h - p.y - p.h,
        (None, _) => names::SHARE * if bar { b.w } else { b.h },
    };
    let beside = (beside - cat_px * 0.5).max(cat_px * if bar { 3. } else { 1.2 });
    let groups = office_core::formats::pptx::chart_table::groups(plot);
    let names = if scatter || !x_shown || val_of(x_axis, "tickLblPos") == Some("none") {
        None
    } else if bar {
        let skip = x_axis.and_then(|a| number(a, "tickLblSkip")).map_or(1, |v| v as usize);
        let height = inner.map_or(b.h - room[1] - room[3], |p| p.h);
        let slot = height.max(1.) / n as f64;
        Some(Names::beside(ctx, cat_style, n, name, skip, slot, beside).grouped(ctx, cat_style, &groups, n, slot))
    } else {
        let width = inner.map_or(b.w - room[0] - room[2], |p| p.w);
        let slot = width.max(1.) / n as f64;
        Some(Names::along(ctx, cat_style, x_axis, n, name, slot, beside).grouped(ctx, cat_style, &groups, n, slot))
    };
    if let Some(names) = &names {
        room[cat_side] = room[cat_side].max(names.room);
    } else if across.as_ref().is_some_and(|x| x.ticks.iter().any(|t| t.1.is_some())) {
        room[cat_side] = cat_px * 1.5;
    }
    // PowerPoint moves a saved plot back when it, or the text beside it, would leave the chart.
    let inner = inner.map(|p| Boxed { x: p.x.min(chart.w - p.w - room[2]).max(0.), ..p });
    b = inner.unwrap_or(Boxed { x: b.x + room[0], y: b.y + room[1], w: b.w - room[0] - room[2], h: b.h - room[1] - room[3], ..b });
    if b.w <= 0. || b.h <= 0. {
        return None;
    }
    texts.frame(Some(plot), b, out);
    let mut drawn = std::collections::HashSet::new();
    let mut marks = Vec::new();
    let mut labels = Vec::new();
    let mut cut = false;
    let columns = layers.iter().any(|l| matches!(l.chart.kind, ChartKind::Bar | ChartKind::Column));
    let mut before = 0;
    for (index, (layer, stack)) in layers.iter().zip(&stacks).enumerate() {
        let g = layer.group;
        let kind = layer.chart.kind;
        // The number of its first series among all.
        let nth = before;
        before += stack.len();
        let scatter = kind == ChartKind::Scatter;
        let y_axis = axis(plot, g, false);
        let x_axis = axis(plot, g, true);
        let Some(ValueAxis { scale: y_scale, lo, hi, .. }) = values[index] else { continue };
        let x_scale = across.as_ref().map_or_else(|| scaling(x_axis), |x| x.scale);
        let categories = layer.chart.series.iter().max_by_key(|s| s.cache.categories.len())?;
        let date = x_axis.is_some_and(|a| a.local == "dateAx");
        let xs = layer
            .chart
            .series
            .iter()
            .zip(stack)
            .flat_map(|(s, values)| values.iter().enumerate().filter_map(move |(i, p)| p.and_then(|_| scatter_x(s, i))));
        let x_range = match &across {
            Some(x) => Some((x.lo, x.hi)),
            None if scatter || date => x_scale.range(xs, false),
            None => None,
        };
        let between = columns || n == 1 || y_axis.is_none_or(|a| val(a, "crossBetween") != Some("midCat"));
        let left = if between { 0.5 } else { 1. };
        let (mut xlo, mut xhi) = x_range.unwrap_or((x_scale.min.unwrap_or(left), x_scale.max.unwrap_or(n as f64 + 1. - left)));
        if date && columns && n > 1 {
            let pad = (xhi - xlo) / (n - 1) as f64 / 2.;
            if x_scale.min.is_none() {
                xlo -= pad;
            }
            if x_scale.max.is_none() {
                xhi += pad;
            }
        }
        let category = |s: &ChartSeries, i: usize| {
            let x = if x_range.is_some() { scatter_x(s, i)? } else { i as f64 + 1. };
            if x_scale.log.is_some() && x <= 0. {
                return None;
            }
            Some(x_scale.position(x, xlo, xhi))
        };
        let xy = |cat: f64, v: f64| {
            let t = y_scale.position(v, lo, hi);
            if bar {
                (b.w * t, b.h * (1. - cat))
            } else {
                (b.w * cat, b.h * (1. - t))
            }
        };
        let global = |(x, y): Point| (x + b.x, y + b.y);
        if drawn.insert(id(g)) && !y_axis.is_some_and(|a| yes(a, "delete")) {
            let grid = y_axis.and_then(|a| texts.rule(a.child(ns::C, "majorGridlines")?));
            for (t, px, item) in values[index].iter().flat_map(|v| v.ticks.iter().map(|t| (t.0, v.px, &t.1))) {
                let a = global(xy(0., t));
                let z = global(xy(1., t));
                if let Some(rule) = &grid {
                    rule.draw(out, a, z);
                }
                let Some(item) = item.clone() else { continue };
                labels.push(match values[index].as_ref().map_or(0, |v| v.side(bar, turned)) {
                    1 => place(item, a.0, b.y - px * 0.5, 0.5),
                    2 => place(item, b.x + b.w + px / 3., a.1 + px * 0.3, 0.),
                    3 => place(item, a.0, b.y + b.h + px, 0.5),
                    _ => place(item, b.x - px / 3., a.1 + px * 0.3, 1.),
                });
            }
            let crossing = x_axis.and_then(|a| number(a, "crossesAt")).unwrap_or(0.).clamp(lo, hi);
            if let Some(rule) = x_axis.filter(|_| x_shown).map_or(Some(Rule::plain(&ink)), |a| texts.rule(a)).filter(|_| x_shown) {
                rule.draw(out, global(xy(0., crossing)), global(xy(1., crossing)));
            }
            // Only an axis whose line has a color of its own is drawn beside the values.
            if let Some(rule) =
                y_axis.filter(|a| solid(a.path(ns::C, &["spPr"]).and_then(|p| p.child(ns::A, "ln"))).is_some()).and_then(|a| texts.rule(a))
            {
                let cat =
                    if (values[index].as_ref().map_or(0, |v| v.side(bar, turned)) == if bar { 1 } else { 2 }) != turned { 1. } else { 0. };
                rule.draw(out, global(xy(cat, lo)), global(xy(cat, hi)));
            }
        }
        if let Some(x) = across.as_ref().filter(|_| index == 0 && x_shown) {
            let grid = x_axis.and_then(|a| texts.rule(a.child(ns::C, "majorGridlines")?));
            for (t, item) in &x.ticks {
                let at = b.x + b.w * x_scale.position(*t, xlo, xhi);
                if let Some(rule) = &grid {
                    rule.draw(out, (at, b.y), (at, b.y + b.h));
                }
                let y = if cat_side == 1 { b.y - cat_px * 0.5 } else { b.y + b.h + cat_px };
                labels.extend(item.clone().map(|item| place(item, at, y, 0.5)));
            }
        } else if let Some(names) = names.as_ref().filter(|_| index == 0) {
            let at = |j: usize| {
                let t = category(categories, j).filter(|t| (0.0..=1.0).contains(t))?;
                Some(if bar { b.y + b.h * (1. - t) } else { b.x + b.w * t })
            };
            let edge = [b.x, b.y, b.x + b.w, b.y + b.h][cat_side];
            names.draw(ctx, bar, edge, cat_side >= 2, at, &mut labels);
            let rule = x_axis.and_then(|a| texts.rule(a)).unwrap_or_else(|| Rule::plain(&ink));
            names.draw_groups(ctx, (bar, edge, cat_side >= 2), at, &rule, &mut labels);
        }
        let band = if !date && columns && xhi > xlo { 1. / (xhi - xlo) } else { 1. / n as f64 };
        if g.local == "stockChart" && stack.len() >= 3 {
            cut |= y_scale.min.is_some() || y_scale.max.is_some();
            let last = stack.len() - 1;
            for j in 0..n {
                let value = |i: usize| stack[i].get(j).copied().flatten().map(|p| p.1);
                let Some(t) = category(categories, j) else { continue };
                let from = marks.len();
                if let Some((high, low)) = value(last - 2).zip(value(last - 1)) {
                    line(&mut marks, xy(t, low), xy(t, high), &ink);
                }
                if let Some(close) = value(last) {
                    if let Some(open) = value(0).filter(|_| last >= 3) {
                        rect(
                            &mut marks,
                            xy(t - band * 0.22, open),
                            xy(t + band * 0.22, close),
                            if close < open { "#c0504d" } else { "#70ad47" }.into(),
                        );
                    } else {
                        line(&mut marks, xy(t, close), xy(t + band * 0.25, close), &ink);
                    }
                }
                mark(&mut marks, from, parts, nth, Some(j));
            }
            continue;
        }
        let clustered = layer.chart.grouping == ChartGrouping::Standard;
        // Both are shares of one bar. Bars of a group overlap, or stand apart if it's negative.
        let gap = number(g, "gapWidth").unwrap_or(150.).clamp(0., 500.) / 100.;
        let count = if clustered { stack.len() } else { 1 } as f64;
        let step = 1. - if clustered { number(g, "overlap").unwrap_or(0.).clamp(-100., 100.) / 100. } else { 0. };
        let group = 1. + (count - 1.) * step;
        let width = band / (group + gap);
        let bubble = g.local == "bubbleChart";
        let sizes: Vec<_> = layer.xml.iter().map(|s| data::sizes(s)).collect();
        let largest = sizes.iter().flatten().filter_map(|v| v.parse::<f64>().ok()).fold(0., f64::max);
        for (i, (s, values)) in layer.chart.series.iter().zip(stack).enumerate() {
            let xml = layer.xml[i];
            let color = layer.colors.at(i, None);
            let marker = xml.child(ns::C, "marker");
            let symbol = marker.and_then(|m| val(m, "symbol"));
            let scatter_style = val(g, "scatterStyle").unwrap_or("marker");
            let show_marker = shows_marker(g, xml);
            let connect = (!scatter || connects(g)) && !bubble;
            let smooth = yes(xml, "smooth") || yes(g, "smooth") || scatter_style.starts_with("smooth");
            let data_labels = Labels::new(ctx, texts, xml, g, s, dates, chart);
            let styled = data::styled(xml);
            let mut run = Vec::new();
            // The categories of its points, when each is a part of its own.
            let mut run_at: Vec<usize> = Vec::new();
            let mut bottom = Vec::new();
            let mut dots = Vec::new();
            let stroke = xml.path(ns::C, &["spPr"]).and_then(|p| p.child(ns::A, "ln"));
            let sw = stroke_width(stroke);
            let flush = |points: &mut Vec<Point>, bottom: &mut Vec<Point>, at: &mut Vec<usize>, marks: &mut Vec<Item>| {
                let drawn = connect && !stroke.is_some_and(|l| l.child(ns::A, "noFill").is_some());
                if cut_up && points.len() > 1 && (drawn || kind == ChartKind::Area) {
                    // From each point to the next, which it comes in with.
                    for k in 1..points.len() {
                        let from = marks.len();
                        let (a, z) = (points[k - 1], points[k]);
                        if kind == ChartKind::Area {
                            polygon(marks, &[a, z, bottom[k], bottom[k - 1]], Some(color.clone()), None, 0.);
                        } else {
                            polygon(marks, &[a, z], None, Some(color.clone()), sw);
                            if let Some(Item::Path { dash: drawn, .. }) = marks.last_mut() {
                                *drawn = dash(stroke);
                            }
                        }
                        mark(marks, from, true, nth + i, Some(at[k]));
                    }
                    points.clear();
                    bottom.clear();
                    at.clear();
                    return;
                }
                let from = marks.len();
                if g.local == "area3DChart" || g.local == "line3DChart" {
                    let mut top = points.clone();
                    top.extend(points.iter().rev().map(|&(x, y)| (x + 7., y - 6.)));
                    polygon(marks, &top, Some(color.clone()), Some("#ffffff".into()), 0.7);
                }
                if kind == ChartKind::Area {
                    points.extend(bottom.drain(..).rev());
                    polygon(marks, points, Some(color.clone()), None, 0.);
                } else if connect && !stroke.is_some_and(|l| l.child(ns::A, "noFill").is_some()) {
                    if points.len() == 1 && !show_marker {
                        dot(marks, points[0], 2.5, color.clone());
                    } else if smooth && points.len() > 2 {
                        let mut d = format!("M{} {}", r(points[0].0), r(points[0].1));
                        for (j, pair) in points.windows(2).enumerate() {
                            let (a, z) = (pair[0], pair[1]);
                            let before = points[j.saturating_sub(1)];
                            let after = points[(j + 2).min(points.len() - 1)];
                            let _ = write!(
                                d,
                                "C{} {} {} {} {} {}",
                                r(a.0 + (z.0 - before.0) / 6.),
                                r(a.1 + (z.1 - before.1) / 6.),
                                r(z.0 - (after.0 - a.0) / 6.),
                                r(z.1 - (after.1 - a.1) / 6.),
                                r(z.0),
                                r(z.1)
                            );
                        }
                        path(marks, d, None, Some(color.clone()), sw);
                    } else {
                        polygon(marks, points, None, Some(color.clone()), sw);
                    }
                    if let Some(Item::Path { dash: drawn, stroke: Some(_), .. }) = marks.last_mut() {
                        *drawn = dash(stroke);
                    }
                }
                mark(marks, from, parts, nth + i, at.first().copied());
                points.clear();
                at.clear();
            };
            for (j, &p) in values.iter().enumerate() {
                let Some((t, (base, v))) = category(s, j).zip(p).filter(|(_, p)| y_scale.log.is_none() || p.1 > 0.) else {
                    if blanks != Some("span") {
                        flush(&mut run, &mut bottom, &mut run_at, &mut marks);
                    }
                    continue;
                };
                cut |= !(0.0..=1.0).contains(&t) || v.max(base) > hi || v.min(base) < lo;
                let at = xy(t, v);
                let mut ends = None;
                let fill = layer.colors.at(i, Some(j));
                let (from, dotted) = (marks.len(), dots.len());
                if matches!(kind, ChartKind::Bar | ChartKind::Column) {
                    // On an axis turned over, the first series still comes first along it.
                    let turned = if x_scale.reverse { count - 1. - i as f64 } else { i as f64 };
                    let start = t - width * group / 2. + if clustered { turned * step * width } else { 0. };
                    let a = xy(start, v);
                    let z = xy(start + width, base);
                    ends = Some((z, a));
                    let point = styled.get(&j).copied();
                    rect(&mut marks, a, z, fill.clone());
                    if let Some(Rule(color, w, dash)) = texts.outline(point.or(Some(xml))) {
                        let (x, y) = (a.0.min(z.0), a.1.min(z.1));
                        let d = format!("M0 0H{0}V{1}H0Z", r((a.0 - z.0).abs()), r((a.1 - z.1).abs()));
                        marks.push(Item::Path { x: r(x), y: r(y), d, fill: None, stroke: Some(color), sw: r(w), dash, ink: false });
                    }
                    if g.local == "bar3DChart" {
                        plots::depth(&mut marks, a, z, fill, bar);
                    }
                } else if bubble {
                    let size = sizes[i].get(j).and_then(|v| v.parse::<f64>().ok()).unwrap_or(1.);
                    if size > 0. {
                        dot(&mut marks, at, b.w.min(b.h) * 0.11 * (size / largest.max(size)).sqrt(), fill);
                    }
                } else {
                    run.push(at);
                    run_at.push(j);
                    if kind == ChartKind::Area {
                        bottom.push(xy(t, base));
                    }
                    if show_marker && symbol != Some("none") {
                        let radius = marker.and_then(|m| number(m, "size")).unwrap_or(5.).clamp(2., 72.) * 2. / 3.;
                        dot(&mut dots, at, radius, fill);
                    }
                }
                mark(&mut marks, from, parts, nth + i, Some(j));
                mark(&mut dots, dotted, parts, nth + i, Some(j));
                // A point past the axis's ends, or a bar with no part between them, has no label. Nor has a blank.
                let value = s.cache.values.get(j).copied().flatten();
                if let Some((l, value)) = data_labels
                    .as_ref()
                    .filter(|_| (lo..=hi).contains(&v) || (ends.is_some() && v.min(base) < hi && v.max(base) > lo))
                    .zip(value)
                {
                    let point = Labelled { i: j, value, category: s.cache.categories.get(j).map(String::as_str), share: None };
                    if let Some(label) = l.at(ctx, &point) {
                        let inside = |(x, y): Point| (x.clamp(0., b.w), y.clamp(0., b.h));
                        let (x, y) = match ends {
                            Some(((zx, zy), (ax, ay))) => {
                                // `z` is the base's corner and `a` the value's, on either side of the bar.
                                let (from, to) = if bar { ((zx, zy), (ax, ay)) } else { ((ax, zy), (zx, ay)) };
                                label.by_bar(inside(from), inside(to), bar, !clustered)
                            }
                            None if kind == ChartKind::Area => (at.0, (at.1 + xy(t, base).1) / 2.),
                            None => label.by_point(at),
                        };
                        let from = labels.len();
                        label.draw(ctx, (x + b.x, y + b.y), &mut labels);
                        mark(&mut labels, from, parts, nth + i, Some(j));
                    }
                }
            }
            flush(&mut run, &mut bottom, &mut run_at, &mut marks);
            marks.extend(dots);
        }
    }
    // An axis cuts off what's past its ends. With nothing to cut, markers and bubbles on the plot's
    // edge stay whole.
    let margin = if cut { 0. } else { MARGIN };
    for item in &mut marks {
        super::draw::shift(item, margin, margin);
    }
    out.push(Item::Group {
        x: r(b.x - margin),
        y: r(b.y - margin),
        w: r(b.w + 2. * margin),
        h: r(b.h + 2. * margin),
        rot: 0.,
        fh: false,
        fv: false,
        // Parts can come from anywhere.
        clip: cut || !parts,
        id: None,
        items: marks,
    });
    out.extend(labels);
    Some(())
}
