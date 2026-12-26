//! FORECAST.ETS and the rest: exponential smoothing with an additive trend and season (AAA).
//!
//! Excel doesn't say how it finds the season's length or the smoothing parameters. This looks for
//! the ones that would have predicted the series best, so results come close to Excel's rather
//! than the same.

use crate::dates::{from_serial, DateSystem};

/// A series at even steps, and the model that fits it.
pub(crate) struct Model {
    ys: Vec<f64>,
    start: f64,
    step: f64,
    /// Steps are this many months rather than `step` days.
    months: Option<i32>,
    system: DateSystem,
    pub season: usize,
    /// The level, trend and season parameters.
    pub alpha: f64,
    pub beta: f64,
    pub gamma: f64,
    level: f64,
    trend: f64,
    seasons: Vec<f64>,
    errors: Vec<f64>,
}

/// How values at the same time become one, by Excel's numbers from 1: AVERAGE, COUNT, COUNTA,
/// MAX, MEDIAN, MIN and SUM.
fn combined(mut v: Vec<f64>, how: i32) -> f64 {
    let sum: f64 = v.iter().sum();
    let n = v.len();
    match how {
        2 | 3 => n as f64,
        4 => v.iter().copied().fold(f64::MIN, f64::max),
        5 => {
            v.sort_by(f64::total_cmp);
            (v[n / 2] + v[(n - 1) / 2]) / 2.0
        }
        6 => v.iter().copied().fold(f64::MAX, f64::min),
        7 => sum,
        _ => sum / n as f64,
    }
}

/// A date's month, counting from year 0, and its day, for a timeline of months.
fn month_of(x: f64, system: DateSystem) -> Option<(i32, u32)> {
    let t = from_serial(x, system).filter(|_| x.fract() == 0.0)?;
    Some((t.year * 12 + t.month as i32 - 1, t.day))
}

impl Model {
    /// `season` is 0 for none, 1 to find it, or its length.
    pub fn new(
        ys: &[f64],
        times: &[f64],
        season: f64,
        fill: bool,
        combine: f64,
        system: DateSystem,
        fitted: bool,
    ) -> Result<Model, &'static str> {
        if ys.len() != times.len() {
            return Err("#N/A");
        }
        if !(0.0..=8760.0).contains(&season) || season.fract() != 0.0 || !(1.0..8.0).contains(&combine) {
            return Err("#NUM!");
        }
        let mut points: Vec<(f64, f64)> = times.iter().copied().zip(ys.iter().copied()).collect();
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut at: Vec<(f64, Vec<f64>)> = Vec::new();
        for (t, y) in points {
            match at.last_mut() {
                Some(last) if last.0 == t => last.1.push(y),
                _ => at.push((t, vec![y])),
            }
        }
        let known: Vec<(f64, f64)> = at.into_iter().map(|(t, v)| (t, combined(v, combine as i32))).collect();
        if known.len() < 2 {
            return Err("#NUM!");
        }
        // The first of every month, say, is an even step though months aren't.
        let dates: Option<Vec<(i32, u32)>> = known.iter().map(|k| month_of(k.0, system)).collect();
        let monthly = dates.filter(|d| d.iter().all(|x| x.1 == d[0].1) && d.windows(2).all(|w| w[0].0 < w[1].0));
        let place: Vec<f64> = match &monthly {
            Some(d) => d.iter().map(|x| f64::from(x.0)).collect(),
            None => known.iter().map(|k| k.0).collect(),
        };
        let step = place.windows(2).map(|w| w[1] - w[0]).fold(f64::MAX, f64::min);
        let slot = |x: f64| (x - place[0]) / step;
        // Excel fills in up to 30% missing.
        let wanted = slot(place[place.len() - 1]).round() + 1.0;
        if wanted.is_nan() || wanted * 0.7 > known.len() as f64 + 1e-9 {
            return Err("#NUM!");
        }
        let slots = wanted as usize;
        if place.iter().any(|&x| (slot(x) - slot(x).round()).abs() > 1e-6) {
            return Err("#NUM!");
        }
        let mut series = vec![None; slots];
        for (x, k) in place.iter().zip(&known) {
            series[slot(*x).round() as usize] = Some(k.1);
        }
        let mut full = Vec::with_capacity(slots);
        for i in 0..slots {
            full.push(series[i].unwrap_or_else(|| {
                if !fill {
                    return 0.0;
                }
                let next = (i..slots).find(|&j| series[j].is_some()).unwrap_or(i);
                let (a, b) = (full[i - 1], series[next].unwrap_or(0.0));
                a + (b - a) / (next - i + 1) as f64
            }));
        }
        let mut m = Model {
            start: known[0].0,
            step,
            months: monthly.map(|_| step as i32),
            system,
            season: match season as usize {
                0 => 1,
                1 => season_of(&full),
                n if n * 2 > full.len() => return Err("#NUM!"),
                n => n,
            },
            ys: full,
            alpha: 0.0,
            beta: 0.0,
            gamma: 0.0,
            level: 0.0,
            trend: 0.0,
            seasons: Vec::new(),
            errors: Vec::new(),
        };
        if fitted {
            m.fit();
        }
        Ok(m)
    }

    /// The step between times, in days or months.
    pub fn step(&self) -> f64 {
        self.step
    }

    fn fit(&mut self) {
        let free = if self.season > 1 { 3 } else { 2 };
        let mut best = ([0.5, 0.1, 0.1], f64::MAX);
        let grid = [0.05, 0.2, 0.4, 0.6, 0.8, 0.95];
        for a in grid {
            for b in [0.0, 0.05, 0.2, 0.5] {
                for g in if free == 3 { &[0.0, 0.1, 0.4][..] } else { &[0.0][..] } {
                    let sse = self.run([a, b, *g]);
                    if sse < best.1 {
                        best = ([a, b, *g], sse);
                    }
                }
            }
        }
        // Then ever smaller steps from the best of those.
        let mut step = 0.1;
        while step > 1e-5 {
            let mut moved = false;
            for i in 0..free {
                for sign in [-1.0, 1.0] {
                    let mut p = best.0;
                    p[i] = f64::clamp(p[i] + sign * step, 0.0, 1.0);
                    let sse = self.run(p);
                    if sse < best.1 {
                        best = (p, sse);
                        moved = true;
                    }
                }
            }
            if !moved {
                step /= 2.0;
            }
        }
        self.run(best.0);
        [self.alpha, self.beta, self.gamma] = best.0;
    }

    /// Goes through the series with these parameters and gives the sum of the squared errors.
    fn run(&mut self, [alpha, beta, gamma]: [f64; 3]) -> f64 {
        let (ys, m) = (&self.ys, self.season);
        let mean = |k: usize| ys[k * m..(k + 1) * m].iter().sum::<f64>() / m as f64;
        let cycles = ys.len() / m;
        let mut trend = if m > 1 { (mean(cycles - 1) - mean(0)) / ((cycles - 1) * m) as f64 } else { ys[1] - ys[0] };
        // The level just before the first value.
        let mut level = if m > 1 { mean(0) - trend * (m as f64 + 1.0) / 2.0 } else { ys[0] - trend };
        let mut seasons = vec![0.0; m];
        if m > 1 {
            for (i, s) in seasons.iter_mut().enumerate() {
                *s = (0..cycles).map(|k| ys[k * m + i] - level - trend * (k * m + i + 1) as f64).sum::<f64>() / cycles as f64;
            }
            let middle = seasons.iter().sum::<f64>() / m as f64;
            seasons.iter_mut().for_each(|s| *s -= middle);
        }
        self.errors.clear();
        let mut sse = 0.0;
        for (i, y) in ys.iter().enumerate() {
            let s = seasons[i % m];
            let e = y - (level + trend + s);
            level += trend + alpha * e;
            trend += alpha * beta * e;
            seasons[i % m] = s + gamma * (1.0 - alpha) * e;
            sse += e * e;
            self.errors.push(e);
        }
        (self.level, self.trend, self.seasons) = (level, trend, seasons);
        sse
    }

    /// How many steps after the last value `time` is.
    fn ahead(&self, time: f64) -> Result<f64, &'static str> {
        let n = match (self.months, month_of(self.start, self.system), month_of(time, self.system)) {
            (Some(step), Some(a), Some(b)) if a.1 == b.1 => f64::from(b.0 - a.0) / f64::from(step),
            (Some(step), ..) => (time - self.start) / (f64::from(step) * 365.25 / 12.0),
            _ => (time - self.start) / self.step,
        };
        let ahead = n - (self.ys.len() - 1) as f64;
        // Further than any use, and past where steps can be counted.
        if ahead.abs() < 1e6 {
            Ok(ahead)
        } else {
            Err("#NUM!")
        }
    }

    pub fn forecast(&self, time: f64) -> Result<f64, &'static str> {
        let h = self.ahead(time)?;
        let at = |h: f64| {
            let i = (self.ys.len() as i64 - 1 + h as i64).rem_euclid(self.season as i64) as usize;
            // Within the series, what the model said of it then.
            let known = self.ys.len() as i64 - 1 + h as i64;
            if h < 1.0 && known >= 0 {
                return self.ys[known as usize] - self.errors[known as usize];
            }
            self.level + self.trend * h + self.seasons[i]
        };
        if h < 1.0 - self.ys.len() as f64 {
            return Err("#NUM!");
        }
        let (lo, part) = (h.floor(), h - h.floor());
        Ok(if part < 1e-9 { at(lo) } else { at(lo) * (1.0 - part) + at(lo + 1.0) * part })
    }

    /// Half the width of the interval the value at `time` is in with this confidence.
    pub fn confidence(&self, time: f64, confidence: f64) -> Result<f64, &'static str> {
        if !(confidence > 0.0 && confidence < 1.0) {
            return Err("#NUM!");
        }
        let h = self.ahead(time)?.ceil().max(1.0) as usize;
        let gamma = self.gamma * (1.0 - self.alpha);
        let spread: f64 = (1..h)
            .map(|j| {
                let season = if self.season > 1 && j % self.season == 0 { gamma } else { 0.0 };
                (self.alpha * (1.0 + self.beta * j as f64) + season).powi(2)
            })
            .sum();
        Ok(super::dist::norm_s_inv(0.5 + confidence / 2.0)? * self.rmse() * (1.0 + spread).sqrt())
    }

    pub fn rmse(&self) -> f64 {
        (self.errors.iter().map(|e| e * e).sum::<f64>() / self.errors.len() as f64).sqrt()
    }

    pub fn mae(&self) -> f64 {
        self.errors.iter().map(|e| e.abs()).sum::<f64>() / self.errors.len() as f64
    }

    pub fn smape(&self) -> f64 {
        let each = self.ys.iter().zip(&self.errors).map(|(y, e)| {
            let size = y.abs() + (y - e).abs();
            if size == 0.0 {
                0.0
            } else {
                2.0 * e.abs() / size
            }
        });
        each.sum::<f64>() / self.ys.len() as f64
    }

    /// The error over that of repeating the last season.
    pub fn mase(&self) -> f64 {
        let m = self.season;
        let naive = self.ys.iter().skip(m).zip(&self.ys).map(|(b, a)| (b - a).abs()).sum::<f64>() / (self.ys.len() - m) as f64;
        self.mae() / naive
    }
}

/// How long the pattern in a series is, or 1 if it has none: the length at which the changes from
/// one value to the next repeat the best.
fn season_of(ys: &[f64]) -> usize {
    let changes: Vec<f64> = ys.windows(2).map(|w| w[1] - w[0]).collect();
    let n = changes.len();
    if n < 4 {
        return 1;
    }
    let mean = changes.iter().sum::<f64>() / n as f64;
    let spread: f64 = changes.iter().map(|c| (c - mean).powi(2)).sum::<f64>() / n as f64;
    if spread <= f64::EPSILON * mean.abs() {
        return 1;
    }
    // Twice the variance is what unrelated changes differ by.
    let differ = |m: usize| changes.iter().skip(m).zip(&changes).map(|(b, a)| (b - a).powi(2)).sum::<f64>() / (n - m) as f64;
    let mut best = (1, spread);
    for m in 2..=(ys.len() / 2).min(8760) {
        let d = differ(m);
        // A multiple of a length repeats as well as it does, so it has to do clearly better.
        if d < best.1 * 0.9 {
            best = (m, d);
        }
    }
    best.0
}
