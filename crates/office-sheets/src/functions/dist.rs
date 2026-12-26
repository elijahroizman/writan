//! The statistical distributions: densities, tails and inverses on plain numbers. Each checks its
//! arguments as Excel does and gives Excel's error.

use super::special::{beta_pq, binomial, erfc, first_past, gamma_pq, invert, lgamma, poisson};
use std::f64::consts::{FRAC_1_SQRT_2, PI};

type Answer = Result<f64, &'static str>;

fn check(ok: bool) -> Result<(), &'static str> {
    if ok {
        Ok(())
    } else {
        Err("#NUM!")
    }
}

/// A probability, 0 and 1 left out.
fn inside(p: f64) -> Result<(), &'static str> {
    check(p > 0.0 && p < 1.0)
}

/// Excel's largest number of degrees of freedom.
fn degrees(v: f64) -> Answer {
    let v = v.trunc();
    check((1.0..=1e10).contains(&v))?;
    Ok(v)
}

// ---- normal ----

pub(crate) fn phi(z: f64) -> f64 {
    (-z * z / 2.0).exp() / (2.0 * PI).sqrt()
}

pub(crate) fn norm_below(z: f64) -> f64 {
    0.5 * erfc(-z * FRAC_1_SQRT_2)
}

/// Acklam's approximation, made exact with Halley's method.
pub(crate) fn norm_s_inv(p: f64) -> Answer {
    inside(p)?;
    const A: [f64; 6] =
        [-3.969683028665376e1, 2.209460984245205e2, -2.759285104469687e2, 1.38357751867269e2, -3.066479806614716e1, 2.506628277459239];
    const B: [f64; 5] = [-5.447609879822406e1, 1.615858368580409e2, -1.556989798598866e2, 6.680131188771972e1, -1.328068155288572e1];
    const C: [f64; 6] =
        [-7.784894002430293e-3, -3.223964580411365e-1, -2.400758277161838, -2.549732539343734, 4.374664141464968, 2.938163982698783];
    const D: [f64; 4] = [7.784695709041462e-3, 3.224671290700398e-1, 2.445134137142996, 3.754408661907416];
    let poly = |c: &[f64], x: f64| c.iter().fold(0.0, |s, c| s * x + c);
    // The lower half, where the tail is precise.
    let tail = p.min(1.0 - p);
    if tail == 0.5 {
        return Ok(0.0);
    }
    let mut z = if tail < 0.02425 {
        let q = (-2.0 * tail.ln()).sqrt();
        poly(&C, q) / (poly(&D, q) * q + 1.0)
    } else {
        let q = tail - 0.5;
        let r = q * q;
        poly(&A, r) * q / (poly(&B, r) * r + 1.0)
    };
    for _ in 0..2 {
        let u = (norm_below(z) - tail) / phi(z);
        z -= u / (1.0 + z * u / 2.0);
    }
    Ok(if p < 0.5 { z } else { -z })
}

pub(crate) fn norm(x: f64, mean: f64, sd: f64, cumulative: bool) -> Answer {
    check(sd > 0.0)?;
    let z = (x - mean) / sd;
    Ok(if cumulative { norm_below(z) } else { phi(z) / sd })
}

pub(crate) fn norm_inv(p: f64, mean: f64, sd: f64) -> Answer {
    check(sd > 0.0)?;
    Ok(mean + sd * norm_s_inv(p)?)
}

pub(crate) fn lognorm(x: f64, mean: f64, sd: f64, cumulative: bool) -> Answer {
    check(x > 0.0 && sd > 0.0)?;
    let z = (x.ln() - mean) / sd;
    Ok(if cumulative { norm_below(z) } else { phi(z) / (sd * x) })
}

// ---- gamma family ----

pub(crate) fn gamma(x: f64, alpha: f64, beta: f64, cumulative: bool) -> Answer {
    check(x >= 0.0 && alpha > 0.0 && beta > 0.0)?;
    if cumulative {
        return Ok(gamma_pq(alpha, x / beta).0);
    }
    if x == 0.0 {
        return if alpha < 1.0 {
            Err("#NUM!")
        } else if alpha == 1.0 {
            Ok(1.0 / beta)
        } else {
            Ok(0.0)
        };
    }
    let y = x / beta;
    Ok(if alpha < 1.0 { poisson(alpha, y) * alpha / x } else { poisson(alpha - 1.0, y) / beta })
}

pub(crate) fn gamma_inv(p: f64, alpha: f64, beta: f64) -> Answer {
    check((0.0..1.0).contains(&p) && alpha > 0.0 && beta > 0.0)?;
    Ok(if p == 0.0 { 0.0 } else { beta * invert(f64::MAX, p, false, |x| gamma_pq(alpha, x)) })
}

pub(crate) fn chisq(x: f64, v: f64, cumulative: bool) -> Answer {
    let v = degrees(v)?;
    check(x >= 0.0)?;
    gamma(x, v / 2.0, 2.0, cumulative)
}

pub(crate) fn chisq_above(x: f64, v: f64) -> Answer {
    let v = degrees(v)?;
    check(x >= 0.0)?;
    Ok(gamma_pq(v / 2.0, x / 2.0).1)
}

pub(crate) fn chisq_inv(p: f64, v: f64, upper: bool) -> Answer {
    let v = degrees(v)?;
    check(if upper { p > 0.0 && p <= 1.0 } else { (0.0..1.0).contains(&p) })?;
    if p == if upper { 1.0 } else { 0.0 } {
        return Ok(0.0);
    }
    Ok(2.0 * invert(f64::MAX, p, upper, |x| gamma_pq(v / 2.0, x)))
}

pub(crate) fn expon(x: f64, lambda: f64, cumulative: bool) -> Answer {
    check(x >= 0.0 && lambda > 0.0)?;
    Ok(if cumulative { -(-lambda * x).exp_m1() } else { lambda * (-lambda * x).exp() })
}

pub(crate) fn weibull(x: f64, alpha: f64, beta: f64, cumulative: bool) -> Answer {
    check(x >= 0.0 && alpha > 0.0 && beta > 0.0)?;
    let y = (x / beta).powf(alpha);
    Ok(if cumulative { -(-y).exp_m1() } else { alpha / beta * (x / beta).powf(alpha - 1.0) * (-y).exp() })
}

pub(crate) fn poisson_dist(x: f64, mean: f64, cumulative: bool) -> Answer {
    let x = x.trunc();
    check(x >= 0.0 && mean >= 0.0)?;
    Ok(if cumulative { gamma_pq(x + 1.0, mean).1 } else { poisson(x, mean) })
}

// ---- beta family ----

pub(crate) fn beta(x: f64, a: f64, b: f64, cumulative: bool, lo: f64, hi: f64) -> Answer {
    check(a > 0.0 && b > 0.0 && x >= lo && x <= hi && lo != hi)?;
    let (u, w) = ((x - lo) / (hi - lo), (hi - x) / (hi - lo));
    if cumulative {
        return Ok(beta_pq(a, b, u, w).0);
    }
    check(!(u == 0.0 && a < 1.0 || w == 0.0 && b < 1.0))?;
    let density = match (a < 1.0, b < 1.0) {
        (true, true) => a * b / ((a + b) * u * w) * binomial(a, a + b, u, w),
        (true, false) => a / u * binomial(a, a + b - 1.0, u, w),
        (false, true) => b / w * binomial(a - 1.0, a + b - 1.0, u, w),
        (false, false) => (a + b - 1.0) * binomial(a - 1.0, a + b - 2.0, u, w),
    };
    Ok(density / (hi - lo))
}

pub(crate) fn beta_inv(p: f64, a: f64, b: f64, lo: f64, hi: f64) -> Answer {
    check(p > 0.0 && p <= 1.0 && a > 0.0 && b > 0.0 && lo < hi)?;
    if p == 1.0 {
        return Ok(hi);
    }
    let x = invert(1.0, p, false, |x| beta_pq(a, b, x, 1.0 - x));
    Ok(lo + x * (hi - lo))
}

fn f_pq(x: f64, d1: f64, d2: f64) -> (f64, f64) {
    if x.is_infinite() {
        return (1.0, 0.0);
    }
    let total = d1 * x + d2;
    if total.is_infinite() {
        return (1.0, 0.0);
    }
    beta_pq(d1 / 2.0, d2 / 2.0, d1 * x / total, d2 / total)
}

pub(crate) fn f_dist(x: f64, d1: f64, d2: f64, cumulative: bool) -> Answer {
    let (d1, d2) = (degrees(d1)?, degrees(d2)?);
    check(x >= 0.0)?;
    if cumulative {
        return Ok(f_pq(x, d1, d2).0);
    }
    if x == 0.0 {
        return match d1 as u64 {
            1 => Err("#NUM!"),
            2 => Ok(1.0),
            _ => Ok(0.0),
        };
    }
    let f = 1.0 / (d2 + x * d1);
    let (q, p) = (d2 * f, x * d1 * f);
    Ok(if d1 >= 2.0 {
        d1 * q / 2.0 * binomial((d1 - 2.0) / 2.0, (d1 + d2 - 2.0) / 2.0, p, q)
    } else {
        d1 * d1 * q / (2.0 * p * (d1 + d2)) * binomial(d1 / 2.0, (d1 + d2) / 2.0, p, q)
    })
}

pub(crate) fn f_above(x: f64, d1: f64, d2: f64) -> Answer {
    let (d1, d2) = (degrees(d1)?, degrees(d2)?);
    check(x >= 0.0)?;
    Ok(f_pq(x, d1, d2).1)
}

pub(crate) fn f_inv(p: f64, d1: f64, d2: f64, upper: bool) -> Answer {
    let (d1, d2) = (degrees(d1)?, degrees(d2)?);
    check(if upper { p > 0.0 && p <= 1.0 } else { (0.0..1.0).contains(&p) })?;
    if p == if upper { 1.0 } else { 0.0 } {
        return Ok(0.0);
    }
    Ok(invert(f64::MAX, p, upper, |x| f_pq(x, d1, d2)))
}

/// Both tails of Student's t beyond `t`, and what's between them.
fn t_pq(t: f64, v: f64) -> (f64, f64) {
    let square = t * t;
    if square.is_infinite() {
        return (0.0, 1.0);
    }
    beta_pq(v / 2.0, 0.5, v / (v + square), square / (v + square))
}

pub(crate) fn t_dist(t: f64, v: f64, cumulative: bool) -> Answer {
    let v = if cumulative { degrees(v)? } else { degrees(v).map_err(|_| if v.trunc() == 0.0 { "#DIV/0!" } else { "#NUM!" })? };
    if cumulative {
        let half = t_pq(t, v).0 / 2.0;
        return Ok(if t > 0.0 { 1.0 - half } else { half });
    }
    let front = if v > 1e6 {
        // The two are too close to tell apart, and this is their difference's series.
        (-1.0 / (4.0 * v)).exp() / (2.0 * PI).sqrt()
    } else {
        (lgamma((v + 1.0) / 2.0) - lgamma(v / 2.0)).exp() / (v * PI).sqrt()
    };
    Ok(front * (-(v + 1.0) / 2.0 * (t * t / v).ln_1p()).exp())
}

pub(crate) fn t_above(t: f64, v: f64) -> Answer {
    let half = t_pq(t, degrees(v)?).0 / 2.0;
    Ok(if t >= 0.0 { half } else { 1.0 - half })
}

pub(crate) fn t_two(t: f64, v: f64) -> Answer {
    let v = degrees(v)?;
    check(t >= 0.0)?;
    Ok(t_pq(t, v).0)
}

/// Both tails beyond `t`, for degrees of freedom that needn't be whole.
pub(crate) fn t_both(t: f64, v: f64) -> f64 {
    t_pq(t, v).0
}

pub(crate) fn t_inv_two(p: f64, v: f64) -> Answer {
    let v = degrees(v)?;
    check(p > 0.0 && p <= 1.0)?;
    if p == 1.0 {
        return Ok(0.0);
    }
    Ok(if p > 0.5 { first_past(f64::MAX, |t| t_pq(t, v).1 >= 1.0 - p) } else { first_past(f64::MAX, |t| t_pq(t, v).0 <= p) })
}

pub(crate) fn t_inv(p: f64, v: f64) -> Answer {
    inside(p)?;
    Ok(if p < 0.5 { -t_inv_two(2.0 * p, v)? } else { t_inv_two(2.0 * (1.0 - p), v)? })
}

// ---- counting ----

pub(crate) fn binom(k: f64, n: f64, p: f64, cumulative: bool) -> Answer {
    let (k, n) = (k.trunc(), n.trunc());
    check(k >= 0.0 && k <= n && (0.0..=1.0).contains(&p))?;
    Ok(if cumulative { binom_below(k, n, p) } else { binomial(k, n, p, 1.0 - p) })
}

fn binom_below(k: f64, n: f64, p: f64) -> f64 {
    if k < 0.0 {
        0.0
    } else if k >= n {
        1.0
    } else {
        beta_pq(n - k, k + 1.0, 1.0 - p, p).0
    }
}

pub(crate) fn binom_range(n: f64, p: f64, from: f64, to: f64) -> Answer {
    let (n, from, to) = (n.trunc(), from.trunc(), to.trunc());
    check(n >= 0.0 && (0.0..=1.0).contains(&p) && from >= 0.0 && from <= n && to >= from && to <= n)?;
    if from == to {
        return Ok(binomial(from, n, p, 1.0 - p));
    }
    if to - from <= 1000.0 {
        return Ok((from as u64..=to as u64).map(|k| binomial(k as f64, n, p, 1.0 - p)).sum());
    }
    Ok(binom_below(to, n, p) - binom_below(from - 1.0, n, p))
}

pub(crate) fn binom_inv(n: f64, p: f64, alpha: f64) -> Answer {
    let n = n.trunc();
    check((0.0..9e15).contains(&n))?;
    inside(p)?;
    inside(alpha)?;
    let (mut lo, mut hi) = (0u64, n as u64);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        // A hair under counts as there: 0.5 in five tries at a half is two.
        if binom_below(mid as f64, n, p) >= alpha * (1.0 - 1e-15) {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    Ok(lo as f64)
}

pub(crate) fn negbinom(failures: f64, successes: f64, p: f64, cumulative: bool) -> Answer {
    let (f, s) = (failures.trunc(), successes.trunc());
    check(f >= 0.0 && s >= 1.0 && (0.0..=1.0).contains(&p))?;
    Ok(if cumulative { beta_pq(s, f + 1.0, p, 1.0 - p).0 } else { s / (s + f) * binomial(s, s + f, p, 1.0 - p) })
}

pub(crate) fn hypgeom(x: f64, sample: f64, successes: f64, population: f64, cumulative: bool) -> Answer {
    let (x, n, r, all) = (x.trunc(), sample.trunc(), successes.trunc(), population.trunc());
    check(x >= 0.0 && n >= 0.0 && r >= 0.0 && all > 0.0 && n <= all && r <= all && x <= n.min(r) && x >= n - (all - r))?;
    let chance = |x: f64| {
        let (p, q) = (n / all, (all - n) / all);
        if n == 0.0 || n == all {
            return 1.0;
        }
        binomial(x, r, p, q) * binomial(n - x, all - r, p, q) / binomial(n, all, p, q)
    };
    if !cumulative {
        return Ok(chance(x));
    }
    if x == n.min(r) {
        return Ok(1.0);
    }
    let mean = n / all * r;
    let spread = (mean * (1.0 - r / all) * ((all - n) / (all - 1.0))).sqrt();
    if spread == 0.0 {
        return Ok(f64::from(u8::from(x >= mean)));
    }
    if spread > 1e5 || x >= 9e15 {
        // Too many to add up, or to count one by one, and so many that it's the normal
        // distribution but for its skew.
        let z = (x + 0.5 - mean) / spread;
        let skew = (1.0 - 2.0 * r / all) * (1.0 - 2.0 * n / all) / spread;
        return Ok((norm_below(z) - phi(z) * (z * z - 1.0) * skew / 6.0).clamp(0.0, 1.0));
    }
    // Away from the likeliest, each from the one before: those up to `x`, or those past it.
    let below = x <= mean;
    let mut k = if below { x } else { x + 1.0 };
    let (mut sum, mut term) = (0.0, chance(k));
    while term > sum * 1e-17 {
        sum += term;
        term *= if below {
            k * (all - r - n + k) / ((r - k + 1.0) * (n - k + 1.0))
        } else {
            (r - k) * (n - k) / ((k + 1.0) * (all - r - n + k + 1.0))
        };
        k += if below { -1.0 } else { 1.0 };
    }
    Ok(if below { sum.min(1.0) } else { (1.0 - sum).max(0.0) })
}
