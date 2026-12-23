//! Outlines as geometry: the engine's SVG paths (`geometry.rs` writes absolute `M L Q C A Z`) read
//! back so a fill can be placed in what they cover, and a line shortened to make room for its
//! arrowhead.

pub type Pt = [f64; 2];

/// A piece of an outline, after the point the piece before it ended on.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Seg {
    Line(Pt),
    Cubic(Pt, Pt, Pt),
}

impl Seg {
    pub fn end(&self) -> Pt {
        match *self {
            Seg::Line(p) | Seg::Cubic(_, _, p) => p,
        }
    }

    fn at(&self, from: Pt, t: f64) -> Pt {
        match *self {
            Seg::Line(p) => mix(from, p, t),
            Seg::Cubic(a, b, c) => {
                let (ab, bc) = (mix(from, a, t), mix(a, b, t));
                mix(mix(ab, bc, t), mix(bc, mix(b, c, t), t), t)
            }
        }
    }

    /// The pieces before and after `t`, and the point between them.
    fn split(&self, from: Pt, t: f64) -> (Seg, Pt, Seg) {
        match *self {
            Seg::Line(p) => {
                let m = mix(from, p, t);
                (Seg::Line(m), m, Seg::Line(p))
            }
            Seg::Cubic(a, b, c) => {
                let (p, q, s) = (mix(from, a, t), mix(a, b, t), mix(b, c, t));
                let (u, v) = (mix(p, q, t), mix(q, s, t));
                let m = mix(u, v, t);
                (Seg::Cubic(p, u, m), m, Seg::Cubic(v, s, c))
            }
        }
    }
}

/// One run of an outline.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub start: Pt,
    pub segs: Vec<Seg>,
    pub closed: bool,
}

fn mix(a: Pt, b: Pt, t: f64) -> Pt {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

pub fn dist(a: Pt, b: Pt) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Reads an outline. Empty for one this can't read, which only a path not from the engine is.
pub fn parse(d: &str) -> Vec<Run> {
    read(d).unwrap_or_default()
}

fn read(d: &str) -> Option<Vec<Run>> {
    let mut runs: Vec<Run> = Vec::new();
    let mut rest = d.trim_start();
    let mut current = [0.0; 2];
    while let Some(letter) = rest.chars().next() {
        let tail = &rest[letter.len_utf8()..];
        let end = tail.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(tail.len());
        let mut n = Vec::with_capacity(7);
        for v in tail[..end].split([',', ' ']).filter(|v| !v.is_empty()) {
            n.push(v.parse::<f64>().ok().filter(|v| v.is_finite())?);
        }
        rest = &tail[end..];
        if letter == 'M' {
            current = [*n.first()?, *n.get(1)?];
            runs.push(Run { start: current, segs: Vec::new(), closed: false });
            continue;
        }
        // After a close, drawing goes on from where the run started.
        if letter != 'Z' && runs.last()?.closed {
            current = runs.last()?.start;
            runs.push(Run { start: current, segs: Vec::new(), closed: false });
        }
        let run = runs.last_mut()?;
        match (letter, n.as_slice()) {
            ('L', &[x, y]) => run.segs.push(Seg::Line([x, y])),
            ('H', &[x]) => run.segs.push(Seg::Line([x, current[1]])),
            ('V', &[y]) => run.segs.push(Seg::Line([current[0], y])),
            ('Q', &[a, b, x, y]) => run.segs.push(Seg::Cubic(mix(current, [a, b], 2.0 / 3.0), mix([x, y], [a, b], 2.0 / 3.0), [x, y])),
            ('C', &[a, b, c, d, x, y]) => run.segs.push(Seg::Cubic([a, b], [c, d], [x, y])),
            ('A', &[rx, ry, _, _, sweep, x, y]) => arc(&mut run.segs, current, [rx, ry], sweep != 0.0, [x, y]),
            ('Z', []) => {
                run.closed = true;
                current = run.start;
                continue;
            }
            _ => return None,
        }
        current = run.segs.last()?.end();
    }
    Some(runs)
}

/// An unrotated arc of at most half a turn, which is all the engine writes, as curves.
fn arc(out: &mut Vec<Seg>, from: Pt, [rx, ry]: Pt, sweep: bool, to: Pt) {
    let half = [(from[0] - to[0]) / 2.0 / rx, (from[1] - to[1]) / 2.0 / ry];
    let reach = half[0].hypot(half[1]);
    if !(reach > 1e-9 && reach.is_finite()) {
        out.push(Seg::Line(to));
        return;
    }
    // Ends a rounding error too far apart for the radii: the radii grow to meet them.
    let grow = reach.max(1.0);
    let (rx, ry) = (rx * grow, ry * grow);
    let half = half.map(|v| v / grow);
    let k = ((1.0 - half[0] * half[0] - half[1] * half[1]).max(0.0) / (half[0] * half[0] + half[1] * half[1])).sqrt();
    let k = if sweep { k } else { -k };
    let c = [k * half[1], -k * half[0]];
    let a0 = (half[1] - c[1]).atan2(half[0] - c[0]);
    let mut turn = (-half[1] - c[1]).atan2(-half[0] - c[0]) - a0;
    let whole = std::f64::consts::TAU;
    if sweep && turn <= 0.0 {
        turn += whole;
    } else if !sweep && turn >= 0.0 {
        turn -= whole;
    }
    let center = [(from[0] + to[0]) / 2.0 + c[0] * rx, (from[1] + to[1]) / 2.0 + c[1] * ry];
    let n = (turn.abs() / std::f64::consts::FRAC_PI_2 - 1e-6).ceil().max(1.0) as usize;
    let step = turn / n as f64;
    let reach = 4.0 / 3.0 * (step / 4.0).tan();
    for i in 0..n {
        let (s0, c0) = (a0 + step * i as f64).sin_cos();
        let (s1, c1) = (a0 + step * (i + 1) as f64).sin_cos();
        let at = |x: f64, y: f64| [center[0] + rx * x, center[1] + ry * y];
        let end = if i + 1 == n { to } else { at(c1, s1) };
        out.push(Seg::Cubic(at(c0 - reach * s0, s0 + reach * c0), at(c1 + reach * s1, s1 - reach * c1), end));
    }
}

/// The box around some outlines (left, top, right, bottom).
pub fn bounds(runs: &[Run]) -> Option<[f64; 4]> {
    let mut out: Option<[f64; 4]> = None;
    let mut add = |p: Pt| {
        let b = out.get_or_insert([p[0], p[1], p[0], p[1]]);
        *b = [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])];
    };
    for run in runs {
        add(run.start);
        let mut from = run.start;
        for seg in &run.segs {
            if let Seg::Cubic(a, b, c) = *seg {
                for i in 0..2 {
                    // Where the curve turns back: the roots of its derivative.
                    let (p, q, s, t) = (from[i], a[i], b[i], c[i]);
                    let (k2, k1, k0) = (t - 3.0 * s + 3.0 * q - p, 2.0 * (s - 2.0 * q + p), q - p);
                    let roots = if k2.abs() < 1e-9 {
                        [-k0 / k1, f64::NAN]
                    } else {
                        let root = (k1 * k1 - 4.0 * k2 * k0).sqrt();
                        [(-k1 + root) / (2.0 * k2), (-k1 - root) / (2.0 * k2)]
                    };
                    for t in roots.into_iter().filter(|t| *t > 0.0 && *t < 1.0) {
                        add(seg.at(from, t));
                    }
                }
            }
            from = seg.end();
            add(from);
        }
    }
    out
}

/// The area inside some outlines: more than 0 for ones that go around clockwise.
pub fn area(runs: &[Run]) -> f64 {
    let mut sum = 0.0;
    for run in runs {
        let mut points = vec![run.start];
        let mut from = run.start;
        for seg in &run.segs {
            let steps = if matches!(seg, Seg::Line(_)) { 1 } else { 8 };
            points.extend((1..=steps).map(|i| seg.at(from, i as f64 / steps as f64)));
            from = seg.end();
        }
        for (i, a) in points.iter().enumerate() {
            let b = points[(i + 1) % points.len()];
            sum += a[0] * b[1] - b[0] * a[1];
        }
    }
    sum / 2.0
}

impl Run {
    /// Takes `by` pixels off the start, measured straight, and gives the point it was at: the start
    /// itself when the run is shorter than that, which leaves nothing of it.
    pub fn trim_start(&mut self, by: f64) {
        let tip = self.start;
        let whole = self.segs.iter().take_while(|s| dist(tip, s.end()) <= by).count();
        if let Some(last) = self.segs.drain(..whole).next_back() {
            self.start = last.end();
        }
        let Some(seg) = self.segs.first().copied() else { return };
        // The first place along it that far away.
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..30 {
            let mid = (lo + hi) / 2.0;
            if dist(tip, seg.at(self.start, mid)) < by {
                lo = mid
            } else {
                hi = mid
            }
        }
        let (_, at, after) = seg.split(self.start, hi);
        self.start = at;
        self.segs[0] = after;
    }

    /// The same run from its other end.
    pub fn reversed(&self) -> Run {
        let mut points = vec![self.start];
        points.extend(self.segs.iter().map(Seg::end));
        let segs = self
            .segs
            .iter()
            .enumerate()
            .rev()
            .map(|(i, seg)| match *seg {
                Seg::Line(_) => Seg::Line(points[i]),
                Seg::Cubic(a, b, _) => Seg::Cubic(b, a, points[i]),
            })
            .collect();
        Run { start: *points.last().unwrap(), segs, closed: self.closed }
    }

    pub fn end(&self) -> Pt {
        self.segs.last().map_or(self.start, Seg::end)
    }
}

/// `text` with numbers for its `~`s and strings for its `^`s (see [`office_engine::html::put`]).
pub fn text(text: &str, numbers: &[f64], strings: &[&str]) -> String {
    let mut out = String::new();
    office_engine::html::put(&mut out, text, numbers, strings);
    out
}

/// Outlines as SVG, moved by (`dx`, `dy`).
pub fn write(runs: &[Run], dx: f64, dy: f64) -> String {
    let mut out = String::new();
    let at = |out: &mut String, letter: &str, v: Pt| office_engine::html::put(out, "^~ ~", &[v[0] + dx, v[1] + dy], &[letter]);
    for run in runs {
        at(&mut out, "M", run.start);
        for seg in &run.segs {
            match *seg {
                Seg::Line(a) => at(&mut out, "L", a),
                Seg::Cubic(a, b, c) => [("C", a), (" ", b), (" ", c)].into_iter().for_each(|(l, v)| at(&mut out, l, v)),
            }
        }
        if run.closed {
            out.push('Z');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_the_engine_writes() {
        for name in office_engine::geometry::preset_names() {
            let g = office_engine::geometry::preset(name, 200.0, 100.0, &[]).unwrap();
            for path in &g.paths {
                let runs = parse(&path.d);
                assert!(!runs.is_empty(), "{name}: {}", path.d);
            }
        }
        let g = office_engine::geometry::preset("ellipse", 200.0, 100.0, &[]).unwrap();
        let b = bounds(&parse(&g.paths[0].d)).unwrap();
        for (got, want) in b.into_iter().zip([0.0, 0.0, 200.0, 100.0]) {
            assert!((got - want).abs() < 0.1, "{b:?}");
        }
    }

    #[test]
    fn arcs_bend_the_way_they_say() {
        // A quarter turn about (10, 10), and the same ends about (20, 0).
        let at = |d: &str| parse(d)[0].segs[0].at([10.0, 0.0], 0.5);
        let k = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
        assert!(dist(at("M10,0A10,10,0,0,1,20,10"), [10.0 + k, 10.0 - k]) < 0.01);
        assert!(dist(at("M10,0A10,10,0,0,0,20,10"), [20.0 - k, k]) < 0.01);
    }

    #[test]
    fn a_clockwise_outline_has_more_than_no_area() {
        assert_eq!(area(&parse("M0 0L10 0L10 10L0 10Z")), 100.0);
        assert_eq!(area(&parse("M0 0L0 10L10 10L10 0Z")), -100.0);
    }

    #[test]
    fn shortens_a_line_or_a_curve_by_a_straight_distance() {
        let mut line = parse("M0 0L10 0L10 10").remove(0);
        line.trim_start(4.0);
        assert!((line.start[0] - 4.0).abs() < 1e-6 && line.end() == [10.0, 10.0]);
        let mut curve = parse("M0 0C0 50 50 100 100 100").remove(0).reversed();
        assert_eq!(curve.start, [100.0, 100.0]);
        curve.trim_start(20.0);
        assert!((dist([100.0, 100.0], curve.start) - 20.0).abs() < 1e-3);
        assert_eq!(curve.end(), [0.0, 0.0]);
        let mut short = parse("M0 0L3 0").remove(0);
        short.trim_start(9.0);
        assert!(short.segs.is_empty());
    }
}
