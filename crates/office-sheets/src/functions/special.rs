//! The special functions the distributions are made of: the incomplete gamma and beta functions
//! and their inverses, in forms that keep their precision in the tails.

pub(crate) use libm::{erf, erfc, lgamma, tgamma};

/// ln(2π).
const LN_2PI: f64 = 1.837_877_066_409_345_5;

/// The error of Stirling's formula for ln(n!) (Loader, "Fast and Accurate Computation of
/// Binomial Probabilities", 2000).
fn stirling_error(n: f64) -> f64 {
    if n <= 15.0 {
        return lgamma(n + 1.0) - (n + 0.5) * n.ln() + n - LN_2PI / 2.0;
    }
    let nn = n * n;
    (1.0 / 12.0 - (1.0 / 360.0 - (1.0 / 1260.0 - (1.0 / 1680.0 - 1.0 / 1188.0 / nn) / nn) / nn) / nn) / n
}

/// `x ln(x / m) + m - x`, without losing digits when they're close.
fn deviance(x: f64, m: f64) -> f64 {
    if (x - m).abs() < 0.1 * (x + m) {
        let v = (x - m) / (x + m);
        let mut s = (x - m) * v;
        let mut term = 2.0 * x * v;
        for j in 1..1000 {
            term *= v * v;
            let next = s + term / f64::from(2 * j + 1);
            if next == s {
                break;
            }
            s = next;
        }
        return s;
    }
    x * (x / m).ln() + m - x
}

/// The chance of `x` successes in `n` tries of chance `p` (`q` is `1 - p`), for any real `x`.
pub(crate) fn binomial(x: f64, n: f64, p: f64, q: f64) -> f64 {
    if x < 0.0 || x > n {
        return 0.0;
    }
    if p == 0.0 {
        return f64::from(u8::from(x == 0.0));
    }
    if q == 0.0 {
        return f64::from(u8::from(x == n));
    }
    if x == 0.0 {
        return if n == 0.0 { 1.0 } else { (n * libm::log1p(-p)).exp() };
    }
    if x == n {
        return (n * libm::log1p(-q)).exp();
    }
    let c = stirling_error(n) - stirling_error(x) - stirling_error(n - x) - deviance(x, n * p) - deviance(n - x, n * q);
    (c - 0.5 * (LN_2PI + x.ln() + libm::log1p(-x / n))).exp()
}

/// The chance of `x` events where `mean` are expected, for any real `x`.
pub(crate) fn poisson(x: f64, mean: f64) -> f64 {
    if x < 0.0 {
        return 0.0;
    }
    if mean == 0.0 {
        return f64::from(u8::from(x == 0.0));
    }
    if x == 0.0 {
        return (-mean).exp();
    }
    if mean < x * f64::MIN_POSITIVE {
        return (-mean + x * mean.ln() - lgamma(x + 1.0)).exp();
    }
    (-stirling_error(x) - deviance(x, mean)).exp() / (LN_2PI.exp() * x).sqrt()
}

const STEPS: usize = 200_000;
const TINY: f64 = 1e-300;

/// The regularized incomplete gamma functions P(a, x) and Q(a, x) = 1 - P(a, x).
pub(crate) fn gamma_pq(a: f64, x: f64) -> (f64, f64) {
    if x <= 0.0 {
        return (0.0, 1.0);
    }
    if x.is_infinite() {
        return (1.0, 0.0);
    }
    let front = poisson(a, x);
    if x < a + 1.0 {
        let (mut sum, mut term) = (1.0, 1.0);
        for n in 1..STEPS {
            term *= x / (a + n as f64);
            sum += term;
            if term < sum * 1e-17 {
                break;
            }
        }
        let p = (front * sum).min(1.0);
        return (p, 1.0 - p);
    }
    // Lentz's method for the continued fraction.
    let mut b = x + 1.0 - a;
    let mut c = 1.0 / TINY;
    let mut d = 1.0 / if b == 0.0 { TINY } else { b };
    let mut h = d;
    for i in 1..STEPS {
        let i = i as f64;
        let an = -i * (i - a);
        b += 2.0;
        d = an * d + b;
        d = 1.0 / if d.abs() < TINY { TINY } else { d };
        c = b + an / c;
        if c.abs() < TINY {
            c = TINY;
        }
        let step = d * c;
        h *= step;
        if (step - 1.0).abs() < 1e-16 {
            break;
        }
    }
    let q = (front * a * h).clamp(0.0, 1.0);
    (1.0 - q, q)
}

/// The regularized incomplete beta function I_x(a, b) and what's left of it, 1 - I_x(a, b).
/// `y` is `1 - x`, given apart since it can be too small to work out from `x`.
pub(crate) fn beta_pq(a: f64, b: f64, x: f64, y: f64) -> (f64, f64) {
    if x <= 0.0 {
        return (0.0, 1.0);
    }
    if y <= 0.0 {
        return (1.0, 0.0);
    }
    // It comes to rest quickest from the nearer end. With an `a` or `b` past what a number holds, both
    // can look like the further one, so it's turned around only once.
    if x > (a + 1.0) / (a + b + 2.0) {
        let p = beta_from(b, a, y, x);
        return (1.0 - p, p);
    }
    let p = beta_from(a, b, x, y);
    (p, 1.0 - p)
}

fn beta_from(a: f64, b: f64, x: f64, y: f64) -> f64 {
    let front = binomial(a, a + b, x, y) * b / (a + b);
    let mut c = 1.0;
    let mut d = 1.0 - (a + b) * x / (a + 1.0);
    d = 1.0 / if d.abs() < TINY { TINY } else { d };
    let mut h = d;
    for m in 1..STEPS {
        let m = m as f64;
        let m2 = 2.0 * m;
        let mut turn = |coefficient: f64| {
            d = 1.0 + coefficient * d;
            d = 1.0 / if d.abs() < TINY { TINY } else { d };
            c = 1.0 + coefficient / c;
            if c.abs() < TINY {
                c = TINY;
            }
            d * c
        };
        h *= turn(m * (b - m) * x / ((a + m2 - 1.0) * (a + m2)));
        let step = turn(-(a + m) * (a + b + m) * x / ((a + m2) * (a + m2 + 1.0)));
        h *= step;
        if (step - 1.0).abs() < 1e-16 {
            break;
        }
    }
    (front * h).clamp(0.0, 1.0)
}

/// The smallest number from 0 to `top` where `past` is true, which has to stay true from there
/// on. Halves the numbers there are between, not the distance, so it takes 64 steps at most
/// however small the answer is.
pub(crate) fn first_past(top: f64, past: impl Fn(f64) -> bool) -> f64 {
    let (mut lo, mut hi) = (0u64, top.to_bits());
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if past(f64::from_bits(mid)) {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    f64::from_bits(hi)
}

/// Where a distribution over positive numbers reaches `p` from below, or, for `upper`, leaves `p`
/// above. `tails` gives both, and the smaller is compared, as it's the precise one.
pub(crate) fn invert(top: f64, p: f64, upper: bool, tails: impl Fn(f64) -> (f64, f64)) -> f64 {
    first_past(top, |x| {
        let (below, above) = tails(x);
        if upper {
            above <= p
        } else if p > 0.5 {
            above <= 1.0 - p
        } else {
            below >= p
        }
    })
}
