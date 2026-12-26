//! Least squares over any number of columns: LINEST, LOGEST, TREND and GROWTH.

/// A fitted plane, and how well it fits.
pub(crate) struct Fit {
    /// One for each column of x, and the constant.
    pub slopes: Vec<f64>,
    pub constant: f64,
    pub slope_errors: Vec<f64>,
    pub constant_error: f64,
    pub r2: f64,
    /// The standard error of y.
    pub error: f64,
    pub f: f64,
    pub freedom: f64,
    pub explained: f64,
    pub left: f64,
}

/// Fits `ys` to `columns`, each as long as `ys`. A column the ones before it make up has a slope
/// of 0, as Excel gives it.
pub(crate) fn fit(ys: &[f64], columns: &[Vec<f64>], constant: bool) -> Result<Fit, &'static str> {
    let n = ys.len();
    if n == 0 || columns.iter().any(|c| c.len() != n) {
        return Err("#REF!");
    }
    let mean = |v: &[f64]| if constant { v.iter().sum::<f64>() / n as f64 } else { 0.0 };
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
    let y_mean = mean(ys);
    let y: Vec<f64> = ys.iter().map(|v| v - y_mean).collect();
    let means: Vec<f64> = columns.iter().map(|c| mean(c)).collect();
    // Gram-Schmidt, twice over for precision: `q` is orthonormal and `r` takes it back to x.
    let k = columns.len();
    let mut q: Vec<Vec<f64>> = Vec::with_capacity(k);
    let mut r = vec![vec![0.0; k]; k];
    let mut used = Vec::with_capacity(k);
    for (j, (column, m)) in columns.iter().zip(&means).enumerate() {
        let mut v: Vec<f64> = column.iter().map(|x| x - m).collect();
        let size = dot(&v, &v).sqrt();
        for _ in 0..2 {
            for (i, e) in q.iter().enumerate() {
                let along = dot(e, &v);
                r[i][j] += along;
                v.iter_mut().zip(e).for_each(|(x, e)| *x -= along * e);
            }
        }
        let left = dot(&v, &v).sqrt();
        let new = left > size * 1e-7 && left > 0.0;
        if new {
            r[j][j] = left;
            v.iter_mut().for_each(|x| *x /= left);
        } else {
            v.iter_mut().for_each(|x| *x = 0.0);
        }
        used.push(new);
        q.push(v);
    }
    let solve = |b: &[f64]| {
        let mut out = vec![0.0; k];
        for j in (0..k).rev().filter(|&j| used[j]) {
            let known: f64 = (j + 1..k).map(|i| r[j][i] * out[i]).sum();
            out[j] = (b[j] - known) / r[j][j];
        }
        out
    };
    let along: Vec<f64> = q.iter().map(|e| dot(e, &y)).collect();
    let slopes = solve(&along);
    let at_zero = y_mean - dot(&slopes, &means);
    let mut left = 0.0;
    for i in 0..n {
        let fitted: f64 = slopes.iter().zip(columns).zip(&means).map(|((s, c), m)| s * (c[i] - m)).sum();
        left += (y[i] - fitted).powi(2);
    }
    let total = dot(&y, &y);
    // A perfect fit leaves only what rounding does.
    if left < total * 1e-30 {
        left = 0.0;
    }
    let explained = (total - left).max(0.0);
    let count = used.iter().filter(|u| **u).count() as f64;
    let freedom = n as f64 - count - f64::from(u8::from(constant));
    let variance = if freedom > 0.0 { left / freedom } else { 0.0 };
    // The rows of the inverse of `r`, whose squares add up to each slope's variance.
    let mut squares = vec![0.0; k];
    let mut shift = 0.0;
    for i in (0..k).filter(|&i| used[i]) {
        let mut unit = vec![0.0; k];
        unit[i] = 1.0;
        let column = solve(&unit);
        squares.iter_mut().zip(&column).for_each(|(s, c)| *s += c * c);
        shift += dot(&column, &means).powi(2);
    }
    Ok(Fit {
        slopes,
        constant: if constant { at_zero } else { 0.0 },
        slope_errors: squares.iter().map(|s| (s * variance).sqrt()).collect(),
        constant_error: (variance * (1.0 / n as f64 + shift)).sqrt(),
        r2: if total == 0.0 { 1.0 } else { explained / total },
        error: variance.sqrt(),
        f: if left == 0.0 { f64::NAN } else { explained / count / variance },
        freedom,
        explained,
        left,
    })
}

impl Fit {
    pub fn at(&self, xs: impl Iterator<Item = f64>) -> f64 {
        self.constant + self.slopes.iter().zip(xs).map(|(s, x)| s * x).sum::<f64>()
    }
}
