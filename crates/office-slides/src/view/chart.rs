//! Read-only previews of chart parts kept opaque by the PowerPoint writer. The caches in the
//! chart part are what PowerPoint last displayed; we don't open the embedded workbook or links.

use std::f64::consts::{PI, TAU};
use std::fmt::Write;

use office_core::drawing::{Color, Rgba};
use office_core::formats::xlsx::chart::read_chart;
use office_core::model::{Chart, ChartGrouping, ChartKind, ChartSeries, Document, LegendPosition, RunProps, Slide};
use office_core::xml::{ns, Element};
use office_engine::display::{r, Item};
use office_engine::para::{Ctx, StyleId};
use office_engine::style::TextStyle;

use super::draw::Boxed;
use super::text::Paint;

const MAX_POINTS: usize = 4096;

pub(super) fn draw(ctx: &mut Ctx, doc: &Document, slide: &Slide, target: &str, b: Boxed) -> Option<Item> {
    if b.w < 16.0 || b.h < 16.0 {
        return None;
    }
    let package = doc.package.as_ref()?;
    let xml = package.xml(target).ok()?;
    let root = &xml.root;
    let plot = root.path(ns::C, &["chart", "plotArea"])?;
    let mut groups = plot.elements().filter(|e| e.in_ns(ns::C) && e.local.ends_with("Chart"));
    let group = groups.next()?;
    // Don't pass off a combination, 3D or a chart with unhandled grouping as a different chart.
    if groups.next().is_some()
        || !matches!(group.local.as_str(), "pieChart" | "doughnutChart" | "barChart" | "lineChart" | "areaChart" | "scatterChart")
        || group.children_named(ns::C, "ser").count() > 64
        || !bounded_cache(root)
    {
        return None;
    }
    let chart = read_chart(root)?;
    let radial = !chart.kind.has_axes();
    if chart.grouping != ChartGrouping::Standard
        || (!radial && !supports_axis_scaling(plot, group, chart.kind == ChartKind::Scatter))
        || chart.series.iter().map(|s| s.cache.values.len()).sum::<usize>() > MAX_POINTS
        || !chart.series.iter().flat_map(|s| &s.cache.values).flatten().any(|v| v.is_finite())
        || (chart.kind == ChartKind::Pie && chart.series.len() != 1)
    {
        return None;
    }

    let map = root.child(ns::C, "clrMapOvr");
    let color_map = crate::SlideColorMap::new(doc, slide);
    let color = |c: &Color| color_map.resolve_with_override(c, map);
    let series = SeriesColors::new(group, &color, slide_theme(doc, slide), radial);
    let mut items = Vec::new();
    if let Some(fill) = solid(root.child(ns::C, "spPr")).map(|c| color(&c).css()) {
        items.push(Item::Rect { x: 0.0, y: 0.0, w: r(b.w), h: r(b.h), fill: Some(fill) });
    }

    let font = Paint::new(doc, slide).body_font();
    let padding = (b.w.min(b.h) * 0.045).clamp(5.0, 18.0);
    let label_size = (b.w.min(b.h) * 0.045).clamp(8.0, 13.0);
    let title_size = label_size * 1.3;
    let text_color = Color::scheme("tx1");
    let mut bounds = Boxed { x: padding, y: padding, w: b.w - 2.0 * padding, h: b.h - 2.0 * padding, ..Default::default() };
    let props = RunProps { font: Some(font), color: Some(text_color.clone()), ..Default::default() };
    let labels = ctx.styles.add(ctx.measure, TextStyle::from_props(&props, label_size, &color));

    if let Some(title) = chart.title.as_deref().filter(|t| !t.is_empty()).filter(|_| bounds.h > title_size * 3.0) {
        let style = ctx.styles.add(ctx.measure, TextStyle::from_props(&props, title_size, &color));
        if let Some(item) = label(ctx, style, title, bounds.w) {
            items.push(place(item, b.w / 2.0, bounds.y + title_size, 0.5));
            bounds.y += title_size * 1.5;
            bounds.h -= title_size * 1.5;
        }
    }
    if let Some(pos) = chart.legend {
        legend(ctx, labels, &chart, &series, pos, &mut bounds, &mut items);
    }
    if radial {
        rings(&chart, group, &series, bounds, &mut items)?;
    } else {
        let blanks = root.child(ns::C, "chart").and_then(|c| val(c, "dispBlanksAs"));
        let scatter = chart.kind == ChartKind::Scatter;
        let x = axis_scaling(plot, group, scatter, true).unwrap_or_default();
        let y = axis_scaling(plot, group, scatter, false).unwrap_or_default();
        axes(ctx, labels, &chart, &series, AxisOptions { blanks, x, y }, bounds, &mut items)?;
    }

    Some(Item::Group { x: 0.0, y: 0.0, w: r(b.w), h: r(b.h), rot: 0.0, fh: false, fv: false, clip: true, id: None, items })
}

fn bounded_cache(el: &Element) -> bool {
    let index = if el.is(ns::C, "pt") {
        el.attr("idx").map(|v| (v, MAX_POINTS - 1))
    } else if el.is(ns::C, "ptCount") {
        el.attr("val").map(|v| (v, MAX_POINTS))
    } else {
        None
    };
    index.is_none_or(|(v, max)| v.parse::<usize>().is_ok_and(|i| i <= max)) && el.elements().all(bounded_cache)
}

fn val<'a>(el: &'a Element, name: &str) -> Option<&'a str> {
    el.child(ns::C, name)?.attr("val")
}

/// An axis's own linear bounds and direction. Logarithmic axes stay placeholders: their scale
/// changes the plot's shape, not only its endpoints.
#[derive(Clone, Copy, Default)]
struct AxisScaling {
    min: Option<f64>,
    max: Option<f64>,
    reverse: bool,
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

struct AxisOptions<'a> {
    blanks: Option<&'a str>,
    x: AxisScaling,
    y: AxisScaling,
}

/// The scaling of the value axis `x_axis` selects (for a scatter plot; otherwise its y axis).
/// `None` means the preview can't follow the axis's scale and the chart should stay a placeholder.
fn axis_scaling(plot: &Element, group: &Element, scatter: bool, x_axis: bool) -> Option<AxisScaling> {
    let ids: Vec<&str> = group.children_named(ns::C, "axId").filter_map(|a| a.attr("val")).collect();
    let axes: Vec<&Element> = plot.elements().filter(|e| e.in_ns(ns::C) && e.local.ends_with("Ax")).collect();
    let axis = if scatter {
        let index = usize::from(!x_axis);
        let id = ids.get(index);
        axes.iter().filter(|a| a.local == "valAx").find(|a| {
            let ax_id = a.child(ns::C, "axId").and_then(|i| i.attr("val"));
            id.is_some_and(|want| ax_id == Some(*want)) || (id.is_none() && ax_id.is_none())
        })
    } else {
        axes.iter().filter(|a| a.local == "valAx").find(|a| {
            let ax_id = a.child(ns::C, "axId").and_then(|i| i.attr("val"));
            ids.is_empty() || ax_id.is_some_and(|id| ids.contains(&id))
        })
    };
    let Some(axis) = axis else { return Some(AxisScaling::default()) };
    let Some(scaling) = axis.child(ns::C, "scaling") else { return Some(AxisScaling::default()) };
    if scaling.child(ns::C, "logBase").is_some() {
        return None;
    }
    let number = |name: &str| val(scaling, name).map(|v| v.parse::<f64>().ok().filter(|v| v.is_finite()));
    let (min, max) = (number("min"), number("max"));
    if matches!(min, Some(None)) || matches!(max, Some(None)) {
        return None;
    }
    Some(AxisScaling { min: min.flatten(), max: max.flatten(), reverse: val(scaling, "orientation") == Some("maxMin") })
}

fn category_scaling_is_plain(plot: &Element, group: &Element, scatter: bool) -> bool {
    if scatter {
        return true;
    }
    let ids: Vec<&str> = group.children_named(ns::C, "axId").filter_map(|a| a.attr("val")).collect();
    let axis = plot.elements().filter(|e| e.in_ns(ns::C) && matches!(e.local.as_str(), "catAx" | "dateAx")).find(|axis| {
        let ax_id = axis.child(ns::C, "axId").and_then(|i| i.attr("val"));
        ids.is_empty() || ax_id.is_some_and(|id| ids.contains(&id))
    });
    let Some(axis) = axis else { return true };
    let Some(scaling) = axis.child(ns::C, "scaling") else { return true };
    scaling.child(ns::C, "logBase").is_none()
        && scaling.child(ns::C, "min").is_none()
        && scaling.child(ns::C, "max").is_none()
        && val(scaling, "orientation").is_none_or(|orientation| orientation == "minMax")
}

fn supports_axis_scaling(plot: &Element, group: &Element, scatter: bool) -> bool {
    category_scaling_is_plain(plot, group, scatter)
        && axis_scaling(plot, group, scatter, false).is_some()
        && (!scatter || axis_scaling(plot, group, scatter, true).is_some())
}

fn solid(props: Option<&Element>) -> Option<Color> {
    Color::in_drawingml(props?.child(ns::A, "solidFill")?)
}

fn slide_theme<'a>(doc: &'a Document, slide: &Slide) -> Option<&'a office_core::drawing::Theme> {
    let layout = crate::template(doc, slide.layout.as_deref());
    crate::template(doc, layout.and_then(|l| l.master.as_deref())).and_then(|m| m.theme.as_ref()).or(doc.theme.as_ref())
}

struct SeriesColors {
    series: Vec<Option<String>>,
    points: Vec<std::collections::HashMap<usize, String>>,
    palette: [String; 6],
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
        let mut style: Vec<_> = group.children_named(ns::C, "ser").enumerate().collect();
        style.sort_by_key(|&(i, s)| val(s, "order").and_then(|v| v.parse::<u32>().ok()).unwrap_or(i as u32));
        let (series, points) = style
            .into_iter()
            .map(|(_, s)| {
                let props = s.child(ns::C, "spPr");
                let series = solid(props).or_else(|| solid(props?.child(ns::A, "ln"))).map(|c| color(&c).css());
                let points = s
                    .children_named(ns::C, "dPt")
                    .filter_map(|p| Some((val(p, "idx")?.parse().ok()?, color(&solid(p.child(ns::C, "spPr"))?).css())))
                    .collect();
                (series, points)
            })
            .unzip();
        let vary = val(group, "varyColors").and_then(office_core::units::parse_bool).unwrap_or(radial);
        Self { series, points, palette, vary }
    }

    fn at(&self, series: usize, point: Option<usize>) -> String {
        point
            .and_then(|p| self.points[series].get(&p))
            .or(self.series[series].as_ref())
            .unwrap_or(&self.palette[if self.vary { point.unwrap_or(series) } else { series } % self.palette.len()])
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

fn legend(ctx: &mut Ctx, style: StyleId, chart: &Chart, colors: &SeriesColors, pos: LegendPosition, b: &mut Boxed, out: &mut Vec<Item>) {
    let swatch = ctx.styles.get(style).full_px * 0.77;
    let step = swatch * 2.0;
    let vertical = matches!(pos, LegendPosition::Left | LegendPosition::Right);
    let max_w = if vertical { b.w * 0.35 } else { b.w };
    let entries: Vec<(String, String)> = if chart.kind.has_axes() {
        chart
            .series
            .iter()
            .enumerate()
            .map(|(i, s)| {
                (s.cache.name.clone().or_else(|| s.name.clone()).unwrap_or_else(|| format!("Series {}", i + 1)), colors.at(i, None))
            })
            .collect()
    } else {
        chart.series[0].cache.categories.iter().enumerate().map(|(i, s)| (s.clone(), colors.at(0, Some(i)))).collect()
    };
    let mut x = 0.0;
    let mut y = swatch;
    let mut max = 0.0_f64;
    let mut items = Vec::new();
    for (name, fill) in entries {
        let Some(item @ Item::Text { w, .. }) = label(ctx, style, &name, max_w - step) else { continue };
        if x + w + step > max_w || y + swatch > b.h * if vertical { 1.0 } else { 0.25 } {
            break;
        }
        items.push(Item::Rect { x: r(x), y: r(y - swatch), w: r(swatch), h: r(swatch), fill: Some(fill) });
        items.push(place(item, x + step, y, 0.0));
        max = max.max(x + w + step);
        if vertical {
            y += step;
        } else {
            x += w + step + swatch;
        }
    }
    if items.is_empty() {
        return;
    }
    let w = max + swatch;
    let h = if vertical { y } else { step };
    let (x, y) = match pos {
        LegendPosition::Left => (b.x, b.y + (b.h - h) / 2.0),
        LegendPosition::Right => (b.x + b.w - w, b.y + (b.h - h) / 2.0),
        LegendPosition::Top => (b.x + (b.w - w) / 2.0, b.y),
        LegendPosition::Bottom => (b.x + (b.w - w) / 2.0, b.y + b.h - h),
    };
    out.push(Item::Group { x: r(x), y: r(y), w: r(w), h: r(h), rot: 0.0, fh: false, fv: false, clip: false, id: None, items });
    if vertical {
        b.w -= w;
        if pos == LegendPosition::Left {
            b.x += w;
        }
    } else {
        b.h -= h;
        if pos == LegendPosition::Top {
            b.y += h;
        }
    }
}

fn rings(chart: &Chart, group: &Element, colors: &SeriesColors, b: Boxed, out: &mut Vec<Item>) -> Option<()> {
    let radius = b.w.min(b.h) / 2.0;
    let hole = if chart.kind == ChartKind::Doughnut {
        f64::from(val(group, "holeSize").and_then(|v| v.parse::<u32>().ok()).unwrap_or(50).clamp(10, 90)) / 100.0
    } else {
        0.0
    };
    let thick = radius * (1.0 - hole) / chart.series.len() as f64;
    let start = f64::from(val(group, "firstSliceAng").and_then(|v| v.parse::<i32>().ok()).unwrap_or(0) % 360).to_radians() - PI / 2.0;
    let previous = out.len();
    for (i, s) in chart.series.iter().enumerate() {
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
            let mut d = String::new();
            arc(&mut d, 'M', inner + thick, a, end);
            if inner == 0.0 {
                d.push_str("L0 0");
            } else {
                arc(&mut d, 'L', inner, end, a);
            }
            d.push('Z');
            out.push(Item::Path {
                x: r(b.x + b.w / 2.0),
                y: r(b.y + b.h / 2.0),
                d,
                fill: Some(colors.at(i, Some(j))),
                stroke: None,
                sw: 0.0,
                dash: "solid",
            });
            a = end;
        }
    }
    (out.len() > previous).then_some(())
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
    series.cache.categories.get(i)?.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

fn axes(
    ctx: &mut Ctx,
    style: StyleId,
    chart: &Chart,
    colors: &SeriesColors,
    options: AxisOptions<'_>,
    mut b: Boxed,
    out: &mut Vec<Item>,
) -> Option<()> {
    let AxisOptions { blanks, x: x_scaling, y: y_scaling } = options;
    let values = chart.series.iter().flat_map(|s| &s.cache.values).flatten().copied().filter(|v| v.is_finite());
    let (auto_low, auto_high) = values.fold((0.0_f64, 0.0_f64), |(lo, hi), v| (lo.min(v), hi.max(v)));
    let (low, high) = axis_range(y_scaling.min.unwrap_or(auto_low), y_scaling.max.unwrap_or(auto_high), false)?;
    let px = ctx.styles.get(style).full_px;
    let bar = chart.kind == ChartKind::Bar;
    let scatter = chart.kind == ChartKind::Scatter;
    let zero_blanks = matches!(chart.kind, ChartKind::Line | ChartKind::Area | ChartKind::Scatter) && blanks == Some("zero");
    let preview_value = |v: Option<f64>| v.filter(|v| v.is_finite()).or(zero_blanks.then_some(0.0));
    let n = chart.series.iter().map(|s| s.cache.values.len()).max()?;
    let categories = &chart.series.iter().max_by_key(|s| s.cache.categories.len())?.cache.categories;
    let ticks: Vec<f64> = (0..=4).map(|i| low + (high - low) * (f64::from(i) / 4.0)).collect();
    let tick_labels: Vec<_> = ticks.iter().map(|t| label(ctx, style, &tick_text(*t), b.w / 4.0)).collect();
    let margin = if bar {
        px * 4.0
    } else {
        tick_labels
            .iter()
            .filter_map(|item| match item {
                Some(Item::Text { w, .. }) => Some(*w),
                _ => None,
            })
            .fold(0.0, f64::max)
            + px / 2.0
    }
    .min(b.w / 4.0);
    b.x += margin;
    b.w -= margin;
    b.h -= px * 1.4;
    if b.w <= 0.0 || b.h <= 0.0 {
        return None;
    }
    let scaled = |v: f64| y_scaling.position(v, low, high);
    let xy_at = |at: &Boxed, category: f64, value: f64| {
        if bar {
            (at.x + at.w * scaled(value), at.y + at.h * category)
        } else {
            (at.x + at.w * category, at.y + at.h * (1.0 - scaled(value)))
        }
    };
    let xy = |category: f64, value: f64| xy_at(&b, category, value);
    let plot_box = Boxed { x: 0.0, y: 0.0, ..b };
    let plot_xy = |category: f64, value: f64| xy_at(&plot_box, category, value);
    let mut plot = Vec::new();
    let xs = chart.series.iter().flat_map(|s| {
        s.cache.values.iter().enumerate().filter_map(|(i, &y)| if scatter && preview_value(y).is_some() { scatter_x(s, i) } else { None })
    });
    let x_bounds = xs.fold(None, |a: Option<(f64, f64)>, v| Some(a.map_or((v, v), |(lo, hi)| (lo.min(v), hi.max(v)))));
    let x_bounds =
        x_bounds.and_then(|(auto_low, auto_high)| axis_range(x_scaling.min.unwrap_or(auto_low), x_scaling.max.unwrap_or(auto_high), true));
    let scatter_position = |s: &ChartSeries, i: usize| {
        let (lo, hi) = x_bounds?;
        let x = scatter_x(s, i)?;
        Some(x_scaling.position(x, lo, hi))
    };
    let columns = matches!(chart.kind, ChartKind::Column | ChartKind::Bar);
    let bands = (if columns { 0.76 } else { 0.0 }) / n as f64 / chart.series.len() as f64;
    for (i, s) in chart.series.iter().enumerate() {
        let mut run = Vec::new();
        let c = colors.at(i, None);
        for (j, value) in s.cache.values.iter().enumerate() {
            let category = if scatter { scatter_position(s, j) } else { Some((j as f64 + 0.5) / n as f64) };
            let value = preview_value(*value);
            let Some((cat, v)) = category.zip(value) else {
                if !run.is_empty() && blanks != Some("span") {
                    plot_run(chart.kind, &c, plot_xy(0.0, 0.0).1, &run, &mut plot);
                    run.clear();
                }
                continue;
            };
            let (x, y) = plot_xy(cat, v);
            if columns {
                let offset = (i as f64 - chart.series.len() as f64 / 2.0) * bands;
                let a = plot_xy(cat + offset, v);
                let z = plot_xy(cat + offset + bands, 0.0);
                plot.push(Item::Rect {
                    x: r(a.0.min(z.0)),
                    y: r(a.1.min(z.1)),
                    w: r((a.0 - z.0).abs()),
                    h: r((a.1 - z.1).abs()),
                    fill: Some(colors.at(i, Some(j))),
                });
            } else if scatter {
                dot(x, y, colors.at(i, Some(j)), &mut plot);
            } else {
                run.push((x, y));
            }
        }
        if !run.is_empty() {
            plot_run(chart.kind, &c, plot_xy(0.0, 0.0).1, &run, &mut plot);
        }
    }
    if plot.is_empty() {
        return None;
    }
    out.push(Item::Group { x: r(b.x), y: r(b.y), w: r(b.w), h: r(b.h), rot: 0.0, fh: false, fv: false, clip: true, id: None, items: plot });
    for (t, text) in ticks.into_iter().zip(tick_labels) {
        if let Some(item) = text {
            let (x, y) = xy(0.0, t);
            out.push(if bar { place(item, x, b.y + b.h + px, 0.5) } else { place(item, x - px / 3.0, y + px * 0.3, 1.0) });
        }
    }
    let ink = ctx.styles.get(style).color.css();
    let crossing = 0.0_f64.clamp(low, high);
    for (a, z) in [(xy(0.0, low), xy(0.0, high)), (xy(0.0, crossing), xy(1.0, crossing))] {
        out.push(Item::Line { x1: r(a.0), y1: r(a.1), x2: r(z.0), y2: r(z.1), color: ink.clone(), w: 0.65, dash: "solid" });
    }
    if scatter {
        if let Some((lo, hi)) = x_bounds {
            let endpoints = if x_scaling.reverse { [(b.x, hi), (b.x + b.w, lo)] } else { [(b.x, lo), (b.x + b.w, hi)] };
            for (x, t) in endpoints {
                if let Some(item) = label(ctx, style, &tick_text(t), b.w / 4.0) {
                    out.push(place(item, x, b.y + b.h + px, if x == b.x { 0.0 } else { 1.0 }));
                }
            }
        }
    } else {
        let space = (if bar { b.h } else { b.w }) / n as f64;
        if space >= px * 1.2 {
            for (i, cat) in categories.iter().take(n).enumerate() {
                if let Some(item) = label(ctx, style, cat, if bar { margin - px / 3.0 } else { space - 2.0 }) {
                    let (x, y) = xy((i as f64 + 0.5) / n as f64, low);
                    out.push(if bar { place(item, x - px / 3.0, y + px * 0.3, 1.0) } else { place(item, x, y + px, 0.5) });
                }
            }
        }
    }
    Some(())
}

fn tick_text(v: f64) -> String {
    if v != 0.0 && !(0.01..100_000.0).contains(&v.abs()) {
        format!("{v:.1e}")
    } else {
        format!("{v:.2}").trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn dot(x: f64, y: f64, color: String, out: &mut Vec<Item>) {
    out.push(Item::Path {
        x: r(x),
        y: r(y),
        d: "M-2.5 0a2.5 2.5 0 1 0 5 0a2.5 2.5 0 1 0 -5 0Z".into(),
        fill: Some(color),
        stroke: None,
        sw: 0.0,
        dash: "solid",
    });
}

fn plot_run(kind: ChartKind, color: &str, baseline: f64, points: &[(f64, f64)], out: &mut Vec<Item>) {
    let (first_x, first_y) = points[0];
    if points.len() == 1 {
        dot(first_x, first_y, color.into(), out);
        return;
    }
    let mut d = format!("M{} {}", r(first_x), r(first_y));
    for &(x, y) in &points[1..] {
        let _ = write!(d, "L{} {}", r(x), r(y));
    }
    let area = kind == ChartKind::Area;
    if area {
        let _ = write!(d, "V{}H{}Z", r(baseline), r(first_x));
    }
    out.push(Item::Path {
        x: 0.0,
        y: 0.0,
        d,
        fill: area.then(|| color.into()),
        stroke: (!area).then(|| color.into()),
        sw: 1.5,
        dash: "solid",
    });
}
