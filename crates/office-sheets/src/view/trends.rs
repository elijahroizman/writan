//! What a chart's trendlines and error bars come to: lines fitted to a series by least squares, as Excel
//! fits them, and how far each point's bars reach.

use office_core::formats::xlsx::dates::DateSystem;
use office_core::formats::xlsx::numfmt;
use office_core::model::{ErrorAmount, ErrorBars, ErrorSides, TrendKind, Trendline, Value};

/// How many points a curve is drawn through.
const STEPS: usize = 64;

/// A fitted line: where it goes, and how good it is.
struct Fit {
    /// The powers of (x - `from`) / `by` it adds up, lowest first.
    terms: Vec<f64>,
    from: f64,
    by: f64,
    r2: f64,
}

impl Fit {
    /// The sum of powers of x up to `degree` that's closest to the points, through `cross` at 0 if it's set.
    fn new(points: &[(f64, f64)], degree: usize, cross: Option<f64>) -> Option<Fit> {
        let n = points.len() as f64;
        let mean = points.iter().map(|p| p.0).sum::<f64>() / n;
        // Around the middle and at most 1, so high powers of dates still tell points apart.
        let from = if cross.is_some() { 0.0 } else { mean };
        let by = points.iter().map(|p| (p.0 - from).abs()).fold(0.0, f64::max);
        let first = usize::from(cross.is_some());
        if by == 0.0 || !by.is_finite() || points.len() < degree + 1 - first {
            return None;
        }
        let mut left: Vec<f64> = points.iter().map(|p| p.1 - cross.unwrap_or(0.0)).collect();
        let columns = (first..=degree).map(|k| points.iter().map(|p| ((p.0 - from) / by).powi(k as i32)).collect::<Vec<f64>>());
        let mut columns: Vec<Vec<f64>> = columns.collect();
        let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
        // Gram-Schmidt: each column without what the ones before it say, then the rest solved backwards.
        let size = columns.len();
        let (mut upper, mut along) = (vec![vec![0.0; size]; size], vec![0.0; size]);
        for k in 0..size {
            let whole = dot(&columns[k], &columns[k]);
            for j in 0..k {
                let (done, rest) = columns.split_at_mut(k);
                let share = dot(&done[j], &rest[0]);
                upper[j][k] = share;
                rest[0].iter_mut().zip(&done[j]).for_each(|(v, d)| *v -= share * d);
            }
            let own = dot(&columns[k], &columns[k]);
            if own <= whole * 1e-18 {
                return None;
            }
            upper[k][k] = own.sqrt();
            columns[k].iter_mut().for_each(|v| *v /= own.sqrt());
            along[k] = dot(&columns[k], &left);
            left.iter_mut().zip(&columns[k]).for_each(|(v, d)| *v -= along[k] * d);
        }
        let mut terms = vec![0.0; size];
        for k in (0..size).rev() {
            let later: f64 = (k + 1..size).map(|j| upper[k][j] * terms[j]).sum();
            terms[k] = (along[k] - later) / upper[k][k];
        }
        if let Some(cross) = cross {
            terms.insert(0, cross);
        }
        // Through a set point, it's measured from there and not from the mean, as LINEST does through 0.
        let middle = cross.unwrap_or_else(|| points.iter().map(|p| p.1).sum::<f64>() / n);
        let all: f64 = points.iter().map(|p| (p.1 - middle).powi(2)).sum();
        let r2 = if all > 0.0 { 1.0 - dot(&left, &left) / all } else { 1.0 };
        terms.iter().all(|t| t.is_finite()).then_some(Fit { terms, from, by, r2 })
    }

    fn at(&self, x: f64) -> f64 {
        let t = (x - self.from) / self.by;
        self.terms.iter().rev().fold(0.0, |sum, c| sum * t + c)
    }

    /// What it multiplies each power of x itself by.
    fn powers(&self) -> Vec<f64> {
        let mut out = vec![0.0; self.terms.len()];
        for c in self.terms.iter().rev() {
            // What's there times (x - from) / by, and the next term.
            for k in (0..out.len()).rev() {
                out[k] = ((if k > 0 { out[k - 1] } else { 0.0 }) - out[k] * self.from) / self.by;
            }
            out[0] += c;
        }
        out
    }
}

/// Where a trendline goes, in the points' own x, and what its label says.
pub(super) struct Drawn {
    pub points: Vec<(f64, f64)>,
    pub label: Vec<String>,
}

/// A number in a trendline's equation: by its format, or to five digits as Excel shows it.
fn number(v: f64, format: Option<&str>, dates: DateSystem) -> String {
    match format {
        Some(f) => numfmt::format(&Value::Number(v), f, dates).text,
        None => numfmt::general(format!("{v:.4e}").parse().unwrap_or(v)),
    }
}

/// Fits a trendline to a series' points. `straight` says that both axes are even, so a straight line needs only its
/// ends. None when these points can't have such a line, such as an exponential one with values below 0.
pub(super) fn draw(t: &Trendline, points: &[(f64, f64)], straight: bool, format: Option<&str>, dates: DateSystem) -> Option<Drawn> {
    if t.kind == TrendKind::MovingAverage {
        let of = t.order.unwrap_or(2).max(2) as usize;
        let mean = |w: &[(f64, f64)]| (w[w.len() - 1].0, w.iter().map(|p| p.1).sum::<f64>() / w.len() as f64);
        let points: Vec<_> = points.windows(of).map(mean).collect();
        return (!points.is_empty()).then_some(Drawn { points, label: Vec::new() });
    }
    let (over_x, over_y) = match t.kind {
        TrendKind::Exponential => (false, true),
        TrendKind::Logarithmic => (true, false),
        TrendKind::Power => (true, true),
        _ => (false, false),
    };
    if points.iter().any(|p| over_x && p.0 <= 0.0 || over_y && p.1 <= 0.0) {
        return None;
    }
    let fitted: Vec<_> = points.iter().map(|p| (if over_x { p.0.ln() } else { p.0 }, if over_y { p.1.ln() } else { p.1 })).collect();
    let degree = if t.kind == TrendKind::Polynomial { t.order.unwrap_or(2).clamp(2, 6) as usize } else { 1 };
    let cross = t.intercept.filter(|v| !over_x && (!over_y || *v > 0.0)).map(|v| if over_y { v.ln() } else { v });
    let fit = Fit::new(&fitted, degree, cross)?;
    let at = |x: f64| {
        let y = fit.at(if over_x { x.ln() } else { x });
        if over_y {
            y.exp()
        } else {
            y
        }
    };
    let ends = points.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| (lo.min(p.0), hi.max(p.0)));
    let (mut lo, hi) = (ends.0 - t.backward.unwrap_or(0.0).max(0.0), ends.1 + t.forward.unwrap_or(0.0).max(0.0));
    if over_x && lo <= 0.0 {
        lo = ends.0.min((hi - ends.0) * 1e-3 + f64::MIN_POSITIVE);
    }
    let steps = if t.kind == TrendKind::Linear && straight { 1 } else { STEPS };
    let line = (0..=steps).map(|k| lo + (hi - lo) * k as f64 / steps as f64).map(|x| (x, at(x)));
    let line: Vec<_> = line.filter(|p| p.1.is_finite()).collect();
    let mut label = Vec::new();
    if t.equation {
        let say = |v: f64| number(v, format, dates);
        let c = fit.powers();
        // Added on, or taken away.
        let and = |v: f64| format!(" {} {}", if v < 0.0 { '-' } else { '+' }, say(v.abs()));
        label.push(match t.kind {
            TrendKind::Exponential => format!("y = {}e^({}x)", say(c[0].exp()), say(c[1])),
            TrendKind::Power => format!("y = {}x^{}", say(c[0].exp()), say(c[1])),
            TrendKind::Logarithmic => format!("y = {}ln(x){}", say(c[1]), and(c[0])),
            _ => {
                // Without the powers it has none of, and the 1 in front of the ones it has one of.
                let mut text = String::new();
                for (v, power) in c.iter().zip(["", "x", "x²", "x³", "x⁴", "x⁵", "x⁶"]).rev().filter(|(v, _)| say(**v) != "0") {
                    let sum = if text.is_empty() { say(*v) } else { and(*v) };
                    let one = !power.is_empty() && say(v.abs()) == "1";
                    text += if one { sum.trim_end_matches('1') } else { &sum };
                    text += power;
                }
                format!("y = {}", if text.is_empty() { "0" } else { &text })
            }
        });
    }
    if t.r_squared {
        let said = match format {
            Some(_) => number(fit.r2, format, dates),
            None => numfmt::general((fit.r2 * 1e4).round() / 1e4),
        };
        label.push(format!("R² = {said}"));
    }
    (!line.is_empty()).then_some(Drawn { points: line, label })
}

/// How far down and up from each value its error bars go. `cells` are the amounts of ones from cells.
pub(super) fn reach(e: &ErrorBars, values: &[Option<f64>], cells: [&[Option<f64>]; 2]) -> Vec<Option<(f64, f64)>> {
    let known: Vec<f64> = values.iter().flatten().copied().collect();
    let n = known.len() as f64;
    let mean = known.iter().sum::<f64>() / n.max(1.0);
    let deviation = if n > 1.0 { (known.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (n - 1.0)).sqrt() } else { 0.0 };
    let (minus, plus) = (e.sides != ErrorSides::Plus, e.sides != ErrorSides::Minus);
    let one = |(i, v): (usize, &Option<f64>)| {
        let v = (*v)?;
        // One amount is for every point.
        let cell = |side: &[Option<f64>]| if side.len() == 1 { side[0] } else { side.get(i).copied().flatten() }.unwrap_or(0.0);
        let (middle, down, up) = match e.amount {
            ErrorAmount::Fixed => (0.0, e.value, e.value),
            ErrorAmount::Percent => (0.0, v.abs() * e.value / 100.0, v.abs() * e.value / 100.0),
            // Excel draws these around the series' mean, not around each point.
            ErrorAmount::Deviation => (mean - v, deviation * e.value, deviation * e.value),
            ErrorAmount::StandardError => (0.0, deviation / n.sqrt(), deviation / n.sqrt()),
            ErrorAmount::Custom => (0.0, cell(cells[1]), cell(cells[0])),
        };
        Some((if minus { middle - down } else { middle }, if plus { middle + up } else { middle }))
    };
    values.iter().enumerate().map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trend(kind: TrendKind, order: Option<u32>) -> Trendline {
        Trendline { kind, order, equation: true, r_squared: true, ..Default::default() }
    }

    fn label(t: &Trendline, points: &[(f64, f64)]) -> String {
        draw(t, points, true, None, DateSystem::From1900).map(|d| d.label.join("; ")).unwrap_or_default()
    }

    /// The numbers are Excel's own functions': SLOPE, INTERCEPT, RSQ, LOGEST and LINEST.
    #[test]
    fn trendlines_say_their_equations() {
        let points = [(1.0, 2.0), (2.0, 4.0), (3.0, 5.0), (4.0, 4.0), (5.0, 5.0)];
        assert_eq!(label(&trend(TrendKind::Linear, None), &points), "y = 0.6x + 2.2; R² = 0.6");
        let through = Trendline { intercept: Some(0.0), ..trend(TrendKind::Linear, None) };
        assert_eq!(label(&through, &points), "y = 1.2x; R² = 0.9209");
        let bent = Trendline { intercept: Some(1.5), ..trend(TrendKind::Polynomial, Some(2)) };
        let even: Vec<_> = (1..6).map(|x| (x as f64, 2.0 * x as f64)).collect();
        assert_eq!(label(&bent, &even), "y = 0.16304x² + 0.92391x + 1.5; R² = 0.9965");
        let square: Vec<_> = (0..6).map(|x| (45000.0 + x as f64, (x * x) as f64)).collect();
        let d = draw(&trend(TrendKind::Polynomial, Some(2)), &square, true, None, DateSystem::From1900).unwrap();
        assert!(d.points.iter().all(|(x, y)| ((x - 45000.0).powi(2) - y).abs() < 1e-6), "dates keep their shape");
        assert_eq!(label(&trend(TrendKind::Polynomial, Some(2)), &[(1.0, 0.0), (2.0, 1.0), (3.0, 4.0)]), "y = x² - 2x + 1; R² = 1");
        let doubled = [(1.0, 6.0), (2.0, 12.0), (3.0, 24.0)];
        assert_eq!(label(&trend(TrendKind::Exponential, None), &doubled), "y = 3e^(0.69315x); R² = 1");
        assert_eq!(label(&trend(TrendKind::Power, None), &[(1.0, 2.0), (2.0, 8.0), (3.0, 18.0)]), "y = 2x^2; R² = 1");
        assert_eq!(label(&trend(TrendKind::Exponential, None), &[(1.0, -1.0), (2.0, 3.0)]), "", "no line through values below 0");
    }

    #[test]
    fn error_bars_reach_as_far_as_they_say() {
        let values = [Some(2.0), None, Some(4.0), Some(6.0)];
        let bars = |amount, value, sides| reach(&ErrorBars { amount, value, sides, ..Default::default() }, &values, [&[Some(1.0)], &[]]);
        assert_eq!(bars(ErrorAmount::Percent, 50.0, ErrorSides::Both), [Some((-1.0, 1.0)), None, Some((-2.0, 2.0)), Some((-3.0, 3.0))]);
        // One deviation each way from the mean, 4.
        assert_eq!(bars(ErrorAmount::Deviation, 1.0, ErrorSides::Both)[0], Some((0.0, 4.0)));
        assert_eq!(bars(ErrorAmount::Custom, 0.0, ErrorSides::Both)[3], Some((0.0, 1.0)));
        assert_eq!(bars(ErrorAmount::Fixed, 3.0, ErrorSides::Minus)[0], Some((-3.0, 0.0)));
    }
}
