//! ChartEx layouts. The frequency and cumulative series of a Pareto chart share bins.
use super::*;
use ns::CX;

pub(super) fn draw(ctx: &mut Ctx, style: StyleId, root: &Element, chart: &Chart, colors: &SeriesColors, mut b: Boxed, out: &mut Vec<Item>) {
    let Some(region) = root.path(CX, &["chart", "plotArea", "plotAreaRegion"]) else { return };
    let Some(xml) = region.child(CX, "series") else { return };
    let layout = xml.attr("layoutId").unwrap_or_default();
    let cache = &chart.series[0].cache;
    let values = &cache.values;
    let n = values.len();
    let cats = &cache.categories;
    let px = ctx.styles.get(style).full_px;
    let ink = ctx.styles.get(style).color.css();
    let color = |i| colors.at(0, Some(i));
    let max = values.iter().flatten().copied().fold(0., f64::max);
    if layout == "regionMap" {
        if map(root, cats, values, colors, b, out) {
            return;
        }
        // With neither polygons nor an up-to-date picture we can still show the map key.
        let row = (b.h / n.max(1) as f64).min(px * 2.);
        for (i, v) in values.iter().enumerate() {
            let y = b.y + i as f64 * row;
            let size = px.min(row * 0.9);
            rect(out, (b.x, y), (b.x + size, y + size), region_color(colors, i, v.unwrap_or(0.), max));
            let text = format!("{}  {}", cats.get(i).map_or("", String::as_str), v.map(tick_text).unwrap_or_default());
            if let Some(item) = label(ctx, style, &text, b.w - size * 2.).filter(|_| row >= px) {
                out.push(place(item, b.x + size * 1.5, y + px * 0.9, 0.));
            }
        }
        return;
    }
    if matches!(layout, "treemap" | "sunburst") {
        let levels: Vec<_> =
            data::levels(root, xml, true).into_iter().flat_map(|d| d.children_named(CX, "lvl")).take(16).map(data::points).collect();
        let weights: Vec<_> = values.iter().map(|v| v.unwrap_or(0.).max(0.)).collect();
        let sum = weights.iter().sum::<f64>();
        if sum <= 0. {
            return;
        }
        let radius = b.w.min(b.h) / 2.;
        let mut boxes = vec![(0, n, b)];
        for depth in 0..levels.len().max(1) {
            let level = levels.iter().rev().nth(depth);
            let mut next = Vec::new();
            let mut angle = -PI / 2.;
            for (start, end, mut parent) in boxes {
                let mut total = weights[start..end].iter().sum::<f64>();
                let mut i = start;
                while i < end && total > 0. {
                    let name = level.and_then(|l| l.get(i)).map(String::as_str).unwrap_or("");
                    let mut j = i + 1;
                    if depth + 1 < levels.len() {
                        while j < end && level.and_then(|l| l.get(j)).is_none_or(|s| s.is_empty() || s == name) {
                            j += 1;
                        }
                    }
                    let weight = weights[i..j].iter().sum::<f64>();
                    let share = (weight / total).clamp(0., 1.);
                    total -= weight;
                    if weight > 0. && layout == "sunburst" {
                        let stop = angle + TAU * weight / sum;
                        let step = radius / (levels.len().max(1) as f64 + 0.5);
                        let inner = step * (depth as f64 + 0.5);
                        let mut d = String::new();
                        arc(&mut d, 'M', inner + step, angle, stop);
                        arc(&mut d, 'L', inner, stop, angle);
                        d.push('Z');
                        out.push(Item::Path {
                            x: b.x + b.w / 2.,
                            y: b.y + b.h / 2.,
                            d,
                            fill: Some(color(i)),
                            stroke: Some("#ffffff".into()),
                            sw: 1.,
                            dash: "solid",
                            ink: false,
                        });
                        let a = (angle + stop) / 2.;
                        let mid = inner + step / 2.;
                        if let Some(item) = label(ctx, style, name, step.min(mid * (stop - angle))) {
                            out.push(place(item, b.x + b.w / 2. + mid * a.cos(), b.y + b.h / 2. + mid * a.sin() + px * 0.3, 0.5));
                        }
                        angle = stop;
                        next.push((i, j, parent));
                    } else if weight > 0. {
                        let mut cell = parent;
                        if parent.w > parent.h {
                            cell.w *= share;
                            parent.w -= cell.w;
                            parent.x += cell.w;
                        } else {
                            cell.h *= share;
                            parent.h -= cell.h;
                            parent.y += cell.h;
                        }
                        if cell.w > 1. && cell.h > 1. {
                            rect(out, (cell.x, cell.y), (cell.x + cell.w - 1., cell.y + cell.h - 1.), color(i));
                            if let Some(item) = label(ctx, style, name, cell.w - 8.).filter(|_| cell.h > px * 1.4) {
                                out.push(place(item, cell.x + 4., cell.y + px, 0.));
                                cell.y += px * 1.4;
                                cell.h -= px * 1.4;
                            }
                        }
                        next.push((i, j, cell));
                    }
                    i = j;
                }
            }
            boxes = next;
        }
        return;
    }
    if layout == "funnel" {
        let row = b.h / n.max(1) as f64;
        for (i, v) in values.iter().enumerate() {
            let width = b.w * 0.72 * (v.unwrap_or(0.) / max.max(f64::EPSILON)).clamp(0., 1.);
            let center = b.x + b.w * 0.62;
            let y = b.y + i as f64 * row;
            rect(out, (center - width / 2., y), (center + width / 2., y + row * 0.94), color(i));
            if let Some(item) = cats.get(i).and_then(|s| label(ctx, style, s, b.w * 0.23)) {
                out.push(place(item, b.x, y + row / 2. + px * 0.3, 0.));
            }
            if let Some(item) = v.and_then(|v| label(ctx, style, &tick_text(v), width)) {
                out.push(place(item, center, y + row / 2. + px * 0.3, 0.5));
            }
        }
        return;
    }
    let mut scale = AxisScaling::default();
    if let Some(ax) = root.descendant(CX, "valScaling") {
        let attr = |name| ax.attr(name)?.parse::<f64>().ok().filter(|n| n.is_finite());
        scale.min = attr("min");
        scale.max = attr("max");
        scale.unit = attr("majorUnit").filter(|v| *v > 0.);
    }
    b.h -= px * 1.5;
    b.x += px * 3.;
    b.w -= px * 3.;
    let waterfall = layout == "waterfall";
    let boxes = layout == "boxWhisker";
    let pareto = region.children_named(CX, "series").any(|s| s.attr("layoutId") == Some("paretoLine"));
    let mut bars = Vec::new();
    let mut names = Vec::new();
    if waterfall {
        bars = steps(xml, values);
        names = cats.clone();
    } else if !boxes {
        let samples: Vec<_> = values.iter().flatten().copied().collect();
        if samples.is_empty() {
            return;
        }
        if xml.descendant(CX, "aggregation").is_some() && !cats.is_empty() {
            let mut sums = std::collections::BTreeMap::new();
            for (cat, v) in cats.iter().zip(values) {
                *sums.entry(cat).or_insert(0.) += v.unwrap_or(0.);
            }
            for (name, v) in sums {
                names.push(name.clone());
                bars.push((0., v, 0));
            }
        } else {
            let min = samples.iter().copied().fold(f64::INFINITY, f64::min);
            let bin =
                |name| xml.descendant(CX, "binning")?.child(CX, name)?.text().parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.);
            let count = bin("binCount").unwrap_or((samples.len() as f64).sqrt().ceil()).clamp(1., 512.);
            let width = bin("binSize").unwrap_or((max - min) / count).max(f64::EPSILON);
            let count = (((max - min) / width).ceil() as usize).clamp(1, 512);
            bars.resize(count, (0., 0., 0));
            for v in samples {
                let i = (((v - min) / width).ceil() as usize).saturating_sub(1).min(count - 1);
                bars[i].1 += 1.;
            }
            names = (1..=count).map(|i| tick_text(min + width * i as f64)).collect();
        }
        if pareto {
            let mut pairs: Vec<_> = bars.into_iter().zip(names).collect();
            pairs.sort_by(|a, b| b.0 .1.total_cmp(&a.0 .1));
            (bars, names) = pairs.into_iter().unzip();
        }
    }
    let range = if boxes {
        scale.range(chart.series.iter().flat_map(|s| s.cache.values.iter().flatten().copied()), false)
    } else {
        scale.range(bars.iter().flat_map(|&(a, z, _)| [a, z]), true)
    };
    let Some((lo, hi)) = range else { return };
    let y = |v| b.y + b.h * (1. - scale.position(v, lo, hi).clamp(0., 1.));
    for t in scale.ticks((lo, hi)) {
        line(out, (b.x, y(t)), (b.x + b.w, y(t)), "#dddddd");
        if let Some(item) = label(ctx, style, &tick_text(t), px * 3.) {
            out.push(place(item, b.x - 4., y(t) + px * 0.3, 1.));
        }
    }
    let band = b.w / if boxes { chart.series.len() } else { bars.len().max(1) } as f64;
    if boxes {
        for (i, s) in chart.series.iter().enumerate() {
            let mut vs: Vec<_> = s.cache.values.iter().flatten().copied().collect();
            if vs.is_empty() {
                continue;
            }
            vs.sort_by(f64::total_cmp);
            let q = |p: f64| {
                let index = (vs.len() - 1) as f64 * p;
                y(vs[index.floor() as usize] * (1. - index.fract()) + vs[index.ceil() as usize] * index.fract())
            };
            let x = b.x + band * (i as f64 + 0.5);
            line(out, (x, q(0.)), (x, q(1.)), &ink);
            rect(out, (x - band * 0.25, q(0.25)), (x + band * 0.25, q(0.75)), colors.at(i, None));
            for p in [0., 0.5, 1.] {
                let w = band * if p == 0.5 { 0.25 } else { 0.14 };
                line(out, (x - w, q(p)), (x + w, q(p)), &ink);
            }
            names.push(s.cache.name.clone().unwrap_or_default());
        }
    } else {
        let sum = bars.iter().map(|v| v.1).sum::<f64>();
        let mut cumulative = 0.;
        let mut points = Vec::new();
        for (i, &(a, z, idx)) in bars.iter().enumerate() {
            let x = b.x + i as f64 * band;
            let gap = if waterfall { band * 0.12 } else { 0.5_f64.min(band * 0.1) };
            let fill = step_color(colors, i, idx);
            rect(out, (x + gap, y(a)), (x + band - gap, y(z)), fill);
            if waterfall && i + 1 < bars.len() {
                line(out, (x + band - gap, y(z)), (x + band + gap, y(z)), &ink);
            }
            if pareto && sum > 0. {
                cumulative += z;
                points.push((x + band / 2., b.y + b.h * (1. - cumulative / sum)));
            }
        }
        polygon(out, &points, None, Some(colors.palette[1].clone()), 2.5);
    }
    for (i, text) in names.iter().enumerate() {
        if let Some(item) = label(ctx, style, text, band - 2.) {
            out.push(place(item, b.x + band * (i as f64 + 0.5), b.y + b.h + px, 0.5));
        }
    }
}

/// Where each bar of a waterfall starts and ends, and its color's place: going up, going down or a total.
pub(super) fn steps(series: &Element, values: &[Option<f64>]) -> Vec<(f64, f64, usize)> {
    let totals: std::collections::HashSet<_> = series
        .descendant(CX, "subtotals")
        .into_iter()
        .flat_map(|t| t.children_named(CX, "idx"))
        .filter_map(|e| e.attr("val")?.parse::<usize>().ok())
        .collect();
    let mut sum = 0.;
    let step = |(i, v): (usize, &Option<f64>)| {
        let total = totals.contains(&i);
        let start = if total { 0. } else { sum };
        sum = start + v.unwrap_or(0.);
        (start, sum, if total { 2 } else { usize::from(sum < start) })
    };
    values.iter().enumerate().map(step).collect()
}

/// The color of a waterfall's bar.
pub(super) fn step_color(colors: &SeriesColors, i: usize, place: usize) -> String {
    colors.points[0].get(&i).or(colors.series[0].as_ref()).unwrap_or(&colors.palette[place]).clone()
}

// Bing Maps point compression stores signed deltas as a paired integer in five-bit chunks.
fn ring(encoded: &str) -> Option<Vec<Point>> {
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut points = Vec::new();
    let (mut x, mut y) = (0i64, 0i64);
    let (mut value, mut shift) = (0u64, 0);
    for byte in encoded.bytes() {
        let c = alphabet.iter().position(|&c| c == byte)? as u64;
        if shift > 50 {
            return None;
        }
        value |= (c & 31) << shift;
        shift += 5;
        if c < 32 {
            let sum = ((8 * value + 1).isqrt() - 1) / 2;
            let lat = value - sum * (sum + 1) / 2;
            let signed = |v: u64| (v >> 1) as i64 ^ -((v & 1) as i64);
            x += signed(sum - lat);
            y += signed(lat);
            points.push((x as f64 / 100000., -y as f64 / 100000.));
            value = 0;
            shift = 0;
        }
    }
    (points.len() >= 3).then_some(points)
}

fn region_color(colors: &SeriesColors, i: usize, v: f64, max: f64) -> String {
    let base = office_core::drawing::Rgb::parse(&colors.at(0, None)).unwrap_or(office_core::drawing::Rgb(68, 114, 196));
    colors.points[0]
        .get(&i)
        .cloned()
        .unwrap_or_else(|| Rgba { rgb: base, alpha: 0.2 + 0.8 * (v / max.max(f64::EPSILON)).clamp(0., 1.) }.css())
}

fn map(xml: &Element, cats: &[String], values: &[Option<f64>], colors: &SeriesColors, b: Boxed, out: &mut Vec<Item>) -> bool {
    let Some(results) = xml.descendant(CX, "geoDataEntityQueryResults") else { return false };
    let mut regions = Vec::new();
    let (mut west, mut north, mut east, mut south) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for data in results.elements().filter_map(|r| r.child(CX, "geoData")) {
        let index = cats.iter().position(|name| Some(name.as_str()) == data.attr("entityName"));
        for p in data.elements().flat_map(|g| g.children_named(CX, "geoPolygon")) {
            for points in p.attr("pcaRings").unwrap_or("").split([' ', ',', ';']).filter_map(ring) {
                for &(x, y) in &points {
                    west = west.min(x);
                    north = north.min(y);
                    east = east.max(x);
                    south = south.max(y);
                }
                regions.push((index, points));
            }
        }
    }
    if east <= west || south <= north {
        return false;
    }
    let k = (b.w / (east - west)).min(b.h / (south - north));
    let max = values.iter().flatten().copied().fold(0., f64::max).max(f64::EPSILON);
    for (i, mut points) in regions {
        for (x, y) in &mut points {
            *x = b.x + b.w / 2. + (*x - (east + west) / 2.) * k;
            *y = b.y + b.h / 2. + (*y - (north + south) / 2.) * k;
        }
        let fill = i.and_then(|i| values.get(i)?.map(|v| region_color(colors, i, v, max)));
        polygon(out, &points, Some(fill.unwrap_or_else(|| "#dddddd".into())), Some("#ffffff".into()), 0.6);
    }
    true
}
