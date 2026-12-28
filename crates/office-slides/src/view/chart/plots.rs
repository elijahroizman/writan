//! DrawingML plots with their own coordinate systems.
use super::*;

pub(super) fn depth(out: &mut Vec<Item>, a: Point, z: Point, fill: String, bar: bool) {
    let d = if bar { (a.1 - z.1).abs() } else { (a.0 - z.0).abs() }.min(32.) * 0.3;
    let corner = (a.0.max(z.0), a.1.min(z.1));
    let opposite = (corner.0 + d, corner.1 - d);
    for (end, shade) in [((a.0.min(z.0), corner.1), "rgba(255,255,255,0.32)"), ((corner.0, z.1.max(a.1)), "rgba(0,0,0,0.20)")] {
        let face = [corner, opposite, (end.0 + d, end.1 - d), end];
        polygon(out, &face, Some(fill.clone()), None, 0.);
        polygon(out, &face, Some(shade.into()), None, 0.);
    }
}

pub(super) fn radar(ctx: &mut Ctx, texts: &Texts, l: &Layer, plot: &Element, b: Boxed, parts: bool, out: &mut Vec<Item>) {
    let n = l.count();
    if n == 0 {
        return;
    }
    let style = texts.style(ctx, axis(plot, l.group, true));
    let px = ctx.styles.get(style).full_px;
    let radius = (b.w * 0.39).min(b.h * 0.5 - px * 1.6).max(1.);
    let mut scale = scaling(axis(plot, l.group, false));
    scale.most = Some(radius / px / 1.6);
    let Some((lo, hi)) = scale.range(l.chart.series.iter().flat_map(|s| s.cache.values.iter().flatten().copied()), true) else { return };
    let xy = |i: usize, t: f64| {
        let a = TAU * i as f64 / n as f64;
        (b.x + b.w / 2. + radius * t * a.sin(), b.y + b.h / 2. - radius * t * a.cos())
    };
    for t in scale.ticks((lo, hi)) {
        let points: Vec<_> = (0..=n).map(|i| xy(i, scale.position(t, lo, hi))).collect();
        polygon(out, &points, None, Some("#cccccc".into()), 0.8);
    }
    let cats = &l.chart.series[0].cache.categories;
    for i in 0..n {
        line(out, xy(i, 0.), xy(i, 1.), "#cccccc");
        let (x, y) = xy(i, 1. + px / radius);
        if let Some(item) = cats.get(i).and_then(|cat| label(ctx, style, cat, b.w * 0.22)) {
            out.push(place(item, x, y + px * 0.35, 0.5));
        }
    }
    for (i, s) in l.chart.series.iter().enumerate() {
        let mut points: Vec<_> =
            s.cache.values.iter().enumerate().filter_map(|(j, v)| Some(xy(j, scale.position((*v)?, lo, hi).clamp(0., 1.)))).collect();
        let color = l.colors.at(i, None);
        let from = out.len();
        if let Some(first) = points.first().copied() {
            if val(l.group, "radarStyle") == Some("marker") {
                for &p in &points {
                    dot(out, p, 3., color.clone());
                }
            }
            points.push(first);
            polygon(out, &points, (val(l.group, "radarStyle") == Some("filled")).then(|| color.clone()), Some(color), 2.);
        }
        mark(out, from, parts, i, None);
    }
}

pub(super) fn surface(l: &Layer, plot: &Element, b: Boxed, out: &mut Vec<Item>) {
    let rows = l.chart.series.len();
    let cols = l.count();
    let scale = scaling(axis(plot, l.group, false));
    let Some((lo, hi)) = scale.range(l.chart.series.iter().flat_map(|s| s.cache.values.iter().flatten().copied()), false) else { return };
    let flat = l.group.local == "surfaceChart";
    let point = |i: usize, j: usize| {
        let v = l.chart.series[i.min(rows - 1)].cache.values.get(j).copied().flatten().unwrap_or(lo);
        let h = scale.position(v, lo, hi).clamp(0., 1.);
        let x = j as f64 / (cols.max(2) - 1) as f64;
        let z = i as f64 / (rows.max(2) - 1) as f64;
        let (x, y) = if flat { (x, z) } else { (0.8 * x + 0.2 * (1. - z), 0.7 * (1. - h) + 0.3 * z) };
        ((b.x + b.w * x, b.y + b.h * y), h)
    };
    for i in 0..rows.max(2) - 1 {
        for j in 0..l.chart.series[i].cache.values.len().saturating_sub(1) {
            let face = [point(i, j), point(i, j + 1), point(i + 1, j + 1), point(i + 1, j)];
            let band = (face.iter().map(|(_, h)| h).sum::<f64>() * 1.49) as usize;
            let fill = (!yes(l.group, "wireframe")).then(|| l.colors.palette[band].clone());
            polygon(out, &face.map(|v| v.0), fill, Some("#777777".into()), 0.7);
        }
    }
}

pub(super) fn split_pie(l: &Layer, b: Boxed, out: &mut Vec<Item>) {
    let mut chart = l.chart.clone();
    let cache = &mut chart.series[0].cache;
    let n = cache.values.len();
    if n < 2 {
        rings(&chart, l.group, &l.colors, b, out, None, (false, false));
        return;
    }
    let k = number(l.group, "splitPos").unwrap_or((n as f64 / 3.).ceil()).clamp(1., (n - 1) as f64) as usize;
    let small = cache.values.split_off(n - k);
    let sum = small.iter().flatten().map(|v| v.abs()).sum::<f64>();
    cache.values.push(Some(sum));
    rings(&chart, l.group, &l.colors, Boxed { w: b.w * 0.6, ..b }, out, None, (false, false));
    if sum == 0. {
        return;
    }
    let right = Boxed { x: b.x + b.w * 0.65, w: b.w * 0.35, ..b };
    if val(l.group, "ofPieType") == Some("bar") {
        let mut y = b.y + b.h * 0.8;
        for (i, v) in small.iter().enumerate() {
            let next = y - b.h * 0.6 * v.unwrap_or(0.).abs() / sum;
            rect(out, (right.x + right.w * 0.2, y), (right.x + right.w * 0.8, next), l.colors.at(0, Some(n - k + i)));
            y = next;
        }
    } else {
        chart.series[0].cache.values = vec![None; n - k];
        chart.series[0].cache.values.extend(small);
        rings(&chart, l.group, &l.colors, right, out, None, (false, false));
    }
}
