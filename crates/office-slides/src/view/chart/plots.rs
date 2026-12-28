//! DrawingML plots with their own coordinate systems.
use office_core::drawing::split_pie::Split;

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

/// A pie with some of its slices in a second pie or bar ([`Split`]). `whole` is the chart, and `placed` and `parts` are as
/// for [`rings`].
pub(super) fn split_pie(
    l: &Layer,
    b: Boxed,
    out: &mut Vec<Item>,
    (ctx, texts, dates, whole): (&mut Ctx, &Texts, DateSystem, Boxed),
    (placed, parts): (bool, bool),
) {
    let (s, source) = (&l.chart.series[0], l.xml[0]);
    let Some(pie) = Split::read(l.group).and_then(|split| split.of(&s.cache.values)) else {
        return rings(&l.chart, l.group, &l.colors, b, out, Some((ctx, texts, dates, whole)), (placed, parts));
    };
    if b.w <= 0. || b.h <= 0. {
        return;
    }
    let values: Vec<f64> = s.cache.values.iter().map(|v| v.filter(|v| v.is_finite()).map_or(0., f64::abs)).collect();
    let (n, sum) = (values.len(), values.iter().sum::<f64>());
    let other: f64 = pie.second.iter().map(|&i| values[i]).sum();
    // What stands for the second plot in the first looks as the point after the last says.
    let value = |i: usize| values.get(i).copied().unwrap_or(other);
    let mut words: std::collections::HashMap<usize, labels::Label> = Default::default();
    if let Some(labels) = Labels::new(ctx, texts, source, l.group, s, dates, whole) {
        for i in (0..=n).filter(|&i| value(i) > 0.) {
            let category = if i == n { Some("Other") } else { s.cache.categories.get(i).map(String::as_str) };
            words.extend(labels.at(ctx, &Labelled { i, value: value(i), category, share: Some(value(i) / sum) }).map(|w| (i, w)));
        }
    }
    let outside = words.values().filter(|w| w.place == Some(Place::OutsideEnd) && !placed);
    let (w, h) = outside.fold((0_f64, 0_f64), |(w, h), l| (w.max(l.w + 6.), h.max(l.h + 4.)));
    let (right, up) = pie.reach();
    let room = |of: f64, less: f64| (of - 2. * less).max(of * 0.4);
    let radius = (room(b.w, w) / (1. + right)).min(room(b.h, h) / 2. / up);
    let (cx, cy) = (b.x + (b.w - radius * (1. + right)) / 2. + radius, b.y + b.h / 2.);

    let styled = data::styled(source);
    let edge = |i: usize| texts.outline(styled.get(&i).copied().or(Some(source)));
    let mut labels = Vec::new();
    let mut slices = |ctx: &mut Ctx, all: &[usize], start: f64, (x, y): Point, radius: f64, out: &mut Vec<Item>| {
        let sum: f64 = all.iter().map(|&i| value(i)).sum();
        let mut a = start;
        for &i in all.iter().filter(|&&i| value(i) > 0.) {
            let end = a + value(i) / sum * TAU;
            let (from, said, mid) = (out.len(), labels.len(), (a + end) / 2.);
            let mut d = String::new();
            arc(&mut d, 'M', radius, a, end);
            d.push_str("L0 0Z");
            let line = edge(i);
            out.push(Item::Path {
                x: r(x),
                y: r(y),
                d,
                fill: Some(l.colors.at(0, Some(i))),
                stroke: line.as_ref().map(|e| e.0.clone()),
                sw: line.as_ref().map_or(0., |e| r(e.1)),
                dash: "solid",
                ink: false,
            });
            mark(out, from, parts, 0, Some(i));
            if let Some(word) = words.remove(&i) {
                let past = || radius + (word.w / 2. * mid.cos()).abs() + (word.h / 2. * mid.sin()).abs() + 4.;
                let far = word.in_slice(a, end, radius, 1.).unwrap_or_else(past);
                word.draw(ctx, (x + far * mid.cos(), y + far * mid.sin()), &mut labels);
                mark(&mut labels, said, parts, 0, Some(i));
            }
            a = end;
        }
    };
    let ends = out.len();
    if let Some(upper) = pie.line {
        let ink = l.group.child(ns::C, "serLines").and_then(|s| texts.outline(Some(s))).map_or_else(|| "#595959".into(), |e| e.0);
        for side in [1., -1.] {
            let [from, to] = upper.map(|(x, y)| (cx + radius * x, cy + radius * y * side));
            line(out, from, to, &ink);
        }
        mark(out, ends, parts, 0, Some(n));
    }
    let first: Vec<usize> = (0..n).filter(|i| !pie.second.contains(i)).chain([n]).collect();
    slices(ctx, &first, other / sum * PI, (cx, cy), radius, out);
    let (x, half) = (cx + radius * pie.x, (radius * pie.half.0, radius * pie.half.1));
    if !pie.bar {
        slices(ctx, &pie.second, -PI / 2., (x, cy), half.1, out);
        out.extend(labels);
        return;
    }
    let mut y = cy + half.1;
    for &i in pie.second.iter().filter(|&&i| value(i) > 0.) {
        let (from, said) = (out.len(), labels.len());
        let next = y - 2. * half.1 * value(i) / other;
        let line = edge(i);
        out.push(Item::Path {
            x: r(x - half.0),
            y: r(next),
            d: format!("M0 0H{0}V{1}H0Z", r(2. * half.0), r(y - next)),
            fill: Some(l.colors.at(0, Some(i))),
            stroke: line.as_ref().map(|e| e.0.clone()),
            sw: line.as_ref().map_or(0., |e| r(e.1)),
            dash: "solid",
            ink: false,
        });
        mark(out, from, parts, 0, Some(i));
        if let Some(word) = words.remove(&i) {
            let past = word.place == Some(Place::OutsideEnd);
            let at = if past { x + half.0 + word.w / 2. + 4. } else { x };
            word.draw(ctx, (at, (y + next) / 2.), &mut labels);
            mark(&mut labels, said, parts, 0, Some(i));
        }
        y = next;
    }
    out.extend(labels);
}
