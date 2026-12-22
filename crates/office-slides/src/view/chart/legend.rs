//! A chart's legend: every entry, wrapped if it's long, in the place the file saved.
use super::*;
use office_engine::para::Align;
use text::{block, Block};

/// What stands beside an entry's name.
enum Sample {
    Box,
    Line { width: f64, dash: &'static str, marker: bool },
    Marker,
}

struct Entry {
    name: String,
    color: String,
    sample: Sample,
}

/// How a series is drawn, for its sample.
fn sample(group: &Element, series: &Element) -> Sample {
    let scatter = group.local == "scatterChart";
    if !scatter && !matches!(group.local.as_str(), "lineChart" | "line3DChart" | "radarChart") {
        return Sample::Box;
    }
    let line = series.path(ns::C, &["spPr"]).and_then(|p| p.child(ns::A, "ln"));
    let style = val(group, if scatter { "scatterStyle" } else { "radarStyle" });
    if style == Some("filled") {
        return Sample::Box;
    }
    let marker = shows_marker(group, series) && series.child(ns::C, "marker").and_then(|m| val(m, "symbol")) != Some("none");
    if line.is_some_and(|l| l.child(ns::A, "noFill").is_some()) || (scatter && !connects(group)) {
        return Sample::Marker;
    }
    Sample::Line { width: stroke_width(line), dash: dash(line), marker }
}

/// The entries, top to bottom.
fn entries(legend: Option<&Element>, plot: &Element, chart: &Chart, colors: &SeriesColors) -> Vec<Entry> {
    let name = |i: usize, s: &ChartSeries| s.cache.name.clone().or_else(|| s.name.clone()).unwrap_or_else(|| format!("Series {}", i + 1));
    let mut all: Vec<Entry> = if chart.kind.has_axes() {
        let mut xml: Vec<_> = groups(plot).flat_map(|g| g.children_named(ns::C, "ser").map(move |s| (g, s))).enumerate().collect();
        xml.sort_by_key(|(i, (_, s))| series_order(s, *i));
        let samples = |i: usize| xml.get(i).map_or(Sample::Box, |(_, (g, s))| sample(g, s));
        chart.series.iter().enumerate().map(|(i, s)| Entry { name: name(i, s), color: colors.at(i, None), sample: samples(i) }).collect()
    } else {
        let categories = chart.series.first().map(|s| s.cache.categories.as_slice()).unwrap_or_default();
        categories.iter().enumerate().map(|(i, s)| Entry { name: s.clone(), color: colors.at(0, Some(i)), sample: Sample::Box }).collect()
    };
    let deleted: Vec<usize> = legend
        .into_iter()
        .flat_map(|l| l.children_named(ns::C, "legendEntry"))
        .filter(|e| yes(e, "delete"))
        .filter_map(|e| val(e, "idx")?.parse().ok())
        .collect();
    let mut i = 0;
    all.retain(|e| {
        i += 1;
        !deleted.contains(&(i - 1)) && !e.name.trim().is_empty()
    });
    all
}

/// Whether a column of entries runs against the series' order, to match what's on the plot: a stack
/// grows upward, and so do the bars of a group when the axis isn't turned over.
fn upward(plot: &Element, chart: &Chart) -> bool {
    let Some(group) = groups(plot).next() else { return false };
    let stacked = chart.grouping != ChartGrouping::Standard;
    match chart.kind {
        ChartKind::Column | ChartKind::Area | ChartKind::Line => stacked,
        ChartKind::Bar => !stacked && !scaling(axis(plot, group, true)).reverse,
        _ => false,
    }
}

/// `place` is where the file puts the legend, if it says. What the legend takes comes off `b`.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw(
    ctx: &mut Ctx,
    texts: &Texts,
    xml: Option<&Element>,
    plot: &Element,
    chart: &Chart,
    colors: &SeriesColors,
    pos: LegendPosition,
    place: Option<Boxed>,
    b: &mut Boxed,
    out: &mut Vec<Item>,
) {
    let style = texts.style(ctx, xml);
    let px = ctx.styles.get(style).full_px;
    let swatch = px * 0.55;
    let mut all = entries(xml, plot, chart, colors);
    if all.is_empty() {
        return;
    }
    let lines = all.iter().any(|e| !matches!(e.sample, Sample::Box));
    let lead = if lines { px * 2.6 } else { swatch * 1.6 };
    let gap = px * 0.9;
    let side = matches!(pos, LegendPosition::Left | LegendPosition::Right);
    let room = place.map_or(if side { b.w * 0.35 } else { b.w }, |p| p.w - px * 0.6).max(px * 3.);
    let tall = place.map_or(if side { b.h } else { b.h * 0.35 }, |p| p.h.max(px * 1.2));
    // No legend can show more rows than this, whatever the file holds.
    all.truncate(((tall / px).ceil() as usize).saturating_mul((room / px).ceil() as usize).max(1));

    let font = ctx.styles.font(style);
    let widths: Vec<f64> = all.iter().map(|e| ctx.measure.width(ctx.host, font, e.name.trim()) + lead).collect();
    let widest = widths.iter().copied().fold(0., f64::max);
    let total = widths.iter().sum::<f64>() + gap * (all.len() - 1) as f64;
    let one_row = total <= room && (!side || place.is_some_and(|p| p.w > p.h * 1.5));
    let columns = if one_row {
        all.len()
    } else if side && place.is_none() {
        1
    } else {
        (((room + gap) / (widest + gap)) as usize).clamp(1, all.len())
    };
    if columns == 1 && upward(plot, chart) {
        all.reverse();
    }
    let cell = if columns == 1 { room } else { (room / columns as f64).min(if place.is_some() { f64::MAX } else { widest + gap }) };
    let blocks: Vec<(Entry, Option<Block>)> = all
        .into_iter()
        .map(|e| {
            let name =
                block(ctx, &[(e.name.trim().to_string(), style)], Align::Left, if one_row { f64::MAX.min(1e6) } else { cell - lead });
            (e, name)
        })
        .collect();
    let row_heights: Vec<f64> =
        blocks.chunks(columns).map(|row| row.iter().filter_map(|(_, b)| b.as_ref()).map(|b| b.h).fold(px * 1.2, f64::max)).collect();
    let natural = row_heights.iter().sum::<f64>();
    let w = match (one_row, columns) {
        (true, _) => total,
        (_, 1) => blocks.iter().filter_map(|(_, b)| b.as_ref()).map(|b| b.w + lead).fold(0., f64::max),
        _ => cell * columns as f64,
    };
    // Saved places spread their rows. Otherwise rows sit close, and any past the room aren't drawn.
    let spread = place.map_or(0., |p| ((p.h - natural) / row_heights.len() as f64).max(0.));
    let h = place.map_or(natural.min(tall), |p| p.h.max(natural.min(tall)));
    let at = place.map(|p| Boxed { w: p.w.max(px), h, ..p }).unwrap_or_else(|| {
        let (x, y) = match pos {
            LegendPosition::Left => (b.x, b.y + (b.h - h) / 2.),
            LegendPosition::Right => (b.x + b.w - w, b.y + (b.h - h) / 2.),
            LegendPosition::Top => (b.x + (b.w - w) / 2., b.y),
            LegendPosition::Bottom => (b.x + (b.w - w) / 2., b.y + b.h - h),
        };
        Boxed { x, y, w, h, ..Default::default() }
    });
    let mut items = Vec::new();
    texts.frame(xml, Boxed { x: 0., y: 0., ..at }, &mut items);
    let inset = match place {
        Some(_) if one_row => ((at.w - total) / 2.).max(0.),
        Some(_) => px * 0.3,
        None => 0.,
    };
    let mut y = 0.;
    for (row, height) in blocks.chunks(columns).zip(&row_heights) {
        if y + height > h + 1. {
            break;
        }
        let mut x = inset;
        for (i, (entry, name)) in row.iter().enumerate() {
            let middle = y + (height + spread) / 2.;
            if let Some(name) = name {
                // The sample sits by the first line.
                let top = middle - name.h / 2.;
                key(entry, x, top + name.h / name.lines() as f64 / 2., swatch, lead, &mut items);
                name.draw(ctx, x + lead, top, &mut items);
                x = if one_row { x + lead + name.w + gap } else { inset + cell * (i + 1) as f64 };
            }
        }
        y += height + spread;
    }
    out.push(Item::Group { x: r(at.x), y: r(at.y), w: r(at.w), h: r(at.h), rot: 0., fh: false, fv: false, clip: false, id: None, items });
    if xml.is_some_and(|l| yes(l, "overlay")) {
        return;
    }
    let margin = px * 0.6;
    match (pos, place) {
        (LegendPosition::Left, None) => {
            b.x += w + margin;
            b.w -= w + margin;
        }
        (LegendPosition::Right, None) => b.w -= w + margin,
        (LegendPosition::Top, None) => {
            b.y += h + margin;
            b.h -= h + margin;
        }
        (LegendPosition::Bottom, None) => b.h -= h + margin,
        // Moved by hand, it can be anywhere. It takes room only along the side it's on.
        (_, Some(p)) if p.y > b.y + b.h * 0.7 && p.w > p.h => b.h = p.y - b.y,
        (_, Some(p)) if p.x > b.x + b.w * 0.6 && p.h > p.w * 0.8 => b.w = p.x - b.x,
        _ => {}
    }
}

fn key(entry: &Entry, x: f64, y: f64, swatch: f64, lead: f64, out: &mut Vec<Item>) {
    let color = entry.color.clone();
    let middle = x + (lead - swatch * 0.6) / 2.;
    match entry.sample {
        Sample::Box => {
            out.push(Item::Rect { x: r(middle - swatch / 2.), y: r(y - swatch / 2.), w: r(swatch), h: r(swatch), fill: Some(color) })
        }
        Sample::Marker => dot(out, (middle, y), swatch / 2., color),
        Sample::Line { width, dash, marker } => {
            if marker {
                dot(out, (middle, y), swatch / 2., color.clone());
            }
            out.push(Item::Line { x1: r(x), y1: r(y), x2: r(x + lead - swatch * 0.6), y2: r(y), color, w: r(width.min(swatch)), dash });
        }
    }
}
