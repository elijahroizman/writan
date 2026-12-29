//! Statistics over lists of numbers, the distributions' functions, totals that leave cells out
//! (SUBTOTAL, AGGREGATE) and the database functions.

use super::args::{numbers_out, size, Args, Grid};
use super::{dist, ets, regress};
use crate::eval::{self, Book, CompiledCriterion, R, V};
use crate::formula::{Expr, Reference};
use crate::stats;

type Answer = Result<f64, &'static str>;

fn check(ok: bool) -> Result<(), &'static str> {
    if ok {
        Ok(())
    } else {
        Err("#NUM!")
    }
}

pub(super) fn common(name: &str, a: &mut Args<'_, '_, '_>) -> Option<R> {
    [lists, totals, database].into_iter().find_map(|f| f(name, a))
}

#[inline(never)]
pub(super) fn obscure(name: &str, a: &mut Args<'_, '_, '_>) -> Option<R> {
    distributions(name, a).or_else(|| tests(name, a)).or_else(|| forecasts(name, a))
}

const NOT_HERE: &str = "";

fn number(n: Answer) -> Option<R> {
    Some(n.and_then(eval::finite)).filter(|r| *r != Err(NOT_HERE))
}

fn distributions(name: &str, a: &mut Args<'_, '_, '_>) -> Option<R> {
    number((|| {
        Ok(match name {
            "BETA.DIST" => {
                let (x, alpha, beta) = (a.num(0)?, a.num(1)?, a.num(2)?);
                dist::beta(x, alpha, beta, a.truth_or(3, false)?, a.num_or(4, 0.0)?, a.num_or(5, 1.0)?)?
            }
            "BETADIST" => dist::beta(a.num(0)?, a.num(1)?, a.num(2)?, true, a.num_or(3, 0.0)?, a.num_or(4, 1.0)?)?,
            "BETA.INV" | "BETAINV" => dist::beta_inv(a.num(0)?, a.num(1)?, a.num(2)?, a.num_or(3, 0.0)?, a.num_or(4, 1.0)?)?,
            "BINOM.DIST" | "BINOMDIST" => dist::binom(a.num(0)?, a.num(1)?, a.num(2)?, a.truth_or(3, false)?)?,
            "BINOM.DIST.RANGE" => {
                let from = a.num(2)?;
                dist::binom_range(a.num(0)?, a.num(1)?, from, a.num_or(3, from)?)?
            }
            "BINOM.INV" | "CRITBINOM" => dist::binom_inv(a.num(0)?, a.num(1)?, a.num(2)?)?,
            "CHIDIST" | "CHISQ.DIST.RT" => dist::chisq_above(a.num(0)?, a.num(1)?)?,
            "CHISQ.DIST" => dist::chisq(a.num(0)?, a.num(1)?, a.truth_or(2, false)?)?,
            "CHIINV" | "CHISQ.INV.RT" => dist::chisq_inv(a.num(0)?, a.num(1)?, true)?,
            "CHISQ.INV" => dist::chisq_inv(a.num(0)?, a.num(1)?, false)?,
            "EXPON.DIST" | "EXPONDIST" => dist::expon(a.num(0)?, a.num(1)?, a.truth_or(2, false)?)?,
            "F.DIST" => dist::f_dist(a.num(0)?, a.num(1)?, a.num(2)?, a.truth_or(3, false)?)?,
            "F.DIST.RT" | "FDIST" => dist::f_above(a.num(0)?, a.num(1)?, a.num(2)?)?,
            "F.INV" => dist::f_inv(a.num(0)?, a.num(1)?, a.num(2)?, false)?,
            "F.INV.RT" | "FINV" => dist::f_inv(a.num(0)?, a.num(1)?, a.num(2)?, true)?,
            "FISHER" => {
                let x = a.num(0)?;
                check(x.abs() < 1.0)?;
                x.atanh()
            }
            "FISHERINV" => a.num(0)?.tanh(),
            "GAMMA.DIST" | "GAMMADIST" => dist::gamma(a.num(0)?, a.num(1)?, a.num(2)?, a.truth_or(3, false)?)?,
            "GAMMA.INV" | "GAMMAINV" => dist::gamma_inv(a.num(0)?, a.num(1)?, a.num(2)?)?,
            "GAUSS" => 0.5 * super::special::erf(a.num(0)? * std::f64::consts::FRAC_1_SQRT_2),
            "PHI" => dist::phi(a.num(0)?),
            "HYPGEOM.DIST" => dist::hypgeom(a.num(0)?, a.num(1)?, a.num(2)?, a.num(3)?, a.truth_or(4, false)?)?,
            "HYPGEOMDIST" => dist::hypgeom(a.num(0)?, a.num(1)?, a.num(2)?, a.num(3)?, false)?,
            "LOGNORM.DIST" => dist::lognorm(a.num(0)?, a.num(1)?, a.num(2)?, a.truth_or(3, false)?)?,
            "LOGNORMDIST" => dist::lognorm(a.num(0)?, a.num(1)?, a.num(2)?, true)?,
            "LOGNORM.INV" | "LOGINV" => dist::norm_inv(a.num(0)?, a.num(1)?, a.num(2)?)?.exp(),
            "NEGBINOM.DIST" => dist::negbinom(a.num(0)?, a.num(1)?, a.num(2)?, a.truth_or(3, false)?)?,
            "NEGBINOMDIST" => dist::negbinom(a.num(0)?, a.num(1)?, a.num(2)?, false)?,
            "NORM.DIST" | "NORMDIST" => dist::norm(a.num(0)?, a.num(1)?, a.num(2)?, a.truth_or(3, false)?)?,
            "NORM.INV" | "NORMINV" => dist::norm_inv(a.num(0)?, a.num(1)?, a.num(2)?)?,
            "NORM.S.DIST" => dist::norm(a.num(0)?, 0.0, 1.0, a.truth_or(1, false)?)?,
            "NORMSDIST" => dist::norm_below(a.num(0)?),
            "NORM.S.INV" | "NORMSINV" => dist::norm_s_inv(a.num(0)?)?,
            "POISSON" | "POISSON.DIST" => dist::poisson_dist(a.num(0)?, a.num(1)?, a.truth_or(2, false)?)?,
            "T.DIST" => dist::t_dist(a.num(0)?, a.num(1)?, a.truth_or(2, false)?)?,
            "T.DIST.RT" => dist::t_above(a.num(0)?, a.num(1)?)?,
            "T.DIST.2T" => dist::t_two(a.num(0)?, a.num(1)?)?,
            "TDIST" => {
                let (both, tails) = (dist::t_two(a.num(0)?, a.num(1)?)?, a.num(2)?.trunc());
                check(tails == 1.0 || tails == 2.0)?;
                both * tails / 2.0
            }
            "T.INV" => dist::t_inv(a.num(0)?, a.num(1)?)?,
            "T.INV.2T" | "TINV" => dist::t_inv_two(a.num(0)?, a.num(1)?)?,
            "WEIBULL" | "WEIBULL.DIST" => dist::weibull(a.num(0)?, a.num(1)?, a.num(2)?, a.truth_or(3, false)?)?,
            "STANDARDIZE" => {
                let sd = a.num(2)?;
                check(sd > 0.0)?;
                (a.num(0)? - a.num(1)?) / sd
            }
            "CONFIDENCE" | "CONFIDENCE.NORM" | "CONFIDENCE.T" => {
                let (alpha, sd, n) = (a.num(0)?, a.num(1)?, a.num(2)?.trunc());
                check(alpha > 0.0 && alpha < 1.0 && sd > 0.0 && n >= 1.0)?;
                if name == "CONFIDENCE.T" {
                    if n == 1.0 {
                        return Err("#DIV/0!");
                    }
                    dist::t_inv_two(alpha, n - 1.0)? * sd / n.sqrt()
                } else {
                    -dist::norm_s_inv(alpha / 2.0)? * sd / n.sqrt()
                }
            }
            _ => return Err(NOT_HERE),
        })
    })())
}

fn mean(ns: &[f64]) -> f64 {
    ns.iter().sum::<f64>() / ns.len() as f64
}

/// The sum of the `power`th powers of the distances from the mean.
fn spread(ns: &[f64], power: i32) -> f64 {
    let m = mean(ns);
    ns.iter().map(|n| (n - m).powi(power)).sum()
}

fn variance(ns: &[f64], population: bool) -> Answer {
    let less = if population { 0.0 } else { 1.0 };
    if ns.len() as f64 <= less {
        return Err("#DIV/0!");
    }
    Ok(spread(ns, 2) / (ns.len() as f64 - less))
}

/// The sums of squares and of products about the means of two lists.
fn products(x: &[f64], y: &[f64]) -> (f64, f64, f64) {
    let (mx, my) = (mean(x), mean(y));
    x.iter().zip(y).fold((0.0, 0.0, 0.0), |(xx, yy, xy), (x, y)| {
        let (dx, dy) = (x - mx, y - my);
        (xx + dx * dx, yy + dy * dy, xy + dx * dy)
    })
}

/// The numbers MAXA and the like take: in cells, TRUE is 1 and any text 0.
fn numbers_a(a: &mut Args<'_, '_, '_>) -> Result<Vec<f64>, &'static str> {
    let mut out = Vec::new();
    for (v, in_range) in eval::flatten(a.list, a.cx)? {
        match v {
            V::Empty if in_range => {}
            V::Text(_) if in_range => out.push(0.0),
            v => out.push(eval::num(&v)?),
        }
    }
    Ok(out)
}

fn lists(name: &str, a: &mut Args<'_, '_, '_>) -> Option<R> {
    if name == "MODE.MULT" {
        return Some((|| {
            let ns = a.numbers(0)?;
            let mut sorted = ns.clone();
            sorted.sort_by(f64::total_cmp);
            let runs: Vec<&[f64]> = sorted.chunk_by(|x, y| x == y).collect();
            let most = runs.iter().map(|r| r.len()).max().unwrap_or(0);
            if most < 2 {
                return Err("#N/A");
            }
            // In the order they come up in.
            let mut modes: Vec<f64> = runs.iter().filter(|r| r.len() == most).map(|r| r[0]).collect();
            modes.sort_by_key(|m| ns.iter().position(|n| n == m));
            Ok(numbers_out(modes.into_iter().map(|m| vec![m]).collect()))
        })());
    }
    if name == "FREQUENCY" {
        return Some((|| {
            let only = |v: Vec<V>| -> Result<Vec<f64>, &'static str> {
                v.into_iter()
                    .filter_map(|v| match v {
                        V::Num(n) => Some(Ok(n)),
                        V::Err(e) => Some(Err(e)),
                        _ => None,
                    })
                    .collect()
            };
            let (data, bins) = (only(a.values(0)?)?, only(a.values(1)?)?);
            // Counts go beside their bins, which needn't be in order.
            let mut order: Vec<usize> = (0..bins.len()).collect();
            order.sort_by(|&x, &y| bins[x].total_cmp(&bins[y]));
            let mut counts = vec![0.0; bins.len() + 1];
            for n in data {
                let i = order.partition_point(|&b| bins[b] < n);
                counts[order.get(i).copied().unwrap_or(bins.len())] += 1.0;
            }
            Ok(numbers_out(counts.into_iter().map(|c| vec![c]).collect()))
        })());
    }
    number((|| {
        Ok(match name {
            "AVEDEV" | "DEVSQ" | "HARMEAN" | "SKEW" | "SKEW.P" | "KURT" | "STDEVP" | "VARP" => {
                let ns = a.numbers(0)?;
                let n = ns.len() as f64;
                if ns.is_empty() {
                    return Err(if matches!(name, "STDEVP" | "VARP" | "SKEW" | "SKEW.P" | "KURT") { "#DIV/0!" } else { "#NUM!" });
                }
                match name {
                    "AVEDEV" => {
                        let m = mean(&ns);
                        ns.iter().map(|x| (x - m).abs()).sum::<f64>() / n
                    }
                    "DEVSQ" => spread(&ns, 2),
                    "HARMEAN" => {
                        check(ns.iter().all(|x| *x > 0.0))?;
                        n / ns.iter().map(|x| 1.0 / x).sum::<f64>()
                    }
                    "VARP" => variance(&ns, true)?,
                    "STDEVP" => variance(&ns, true)?.sqrt(),
                    _ => {
                        let population = name == "SKEW.P";
                        let sd = variance(&ns, population)?.sqrt();
                        let least = if name == "KURT" { 4.0 } else { 3.0 };
                        if n < least || sd == 0.0 {
                            return Err("#DIV/0!");
                        }
                        match name {
                            "SKEW.P" => spread(&ns, 3) / sd.powi(3) / n,
                            "SKEW" => n / ((n - 1.0) * (n - 2.0)) * spread(&ns, 3) / sd.powi(3),
                            _ => {
                                n * (n + 1.0) / ((n - 1.0) * (n - 2.0) * (n - 3.0)) * spread(&ns, 4) / sd.powi(4)
                                    - 3.0 * (n - 1.0).powi(2) / ((n - 2.0) * (n - 3.0))
                            }
                        }
                    }
                }
            }
            "MAXA" => numbers_a(a)?.into_iter().reduce(f64::max).unwrap_or(0.0),
            "MINA" => numbers_a(a)?.into_iter().reduce(f64::min).unwrap_or(0.0),
            "VARA" => variance(&numbers_a(a)?, false)?,
            "VARPA" => variance(&numbers_a(a)?, true)?,
            "STDEVA" => variance(&numbers_a(a)?, false)?.sqrt(),
            "STDEVPA" => variance(&numbers_a(a)?, true)?.sqrt(),
            "RANK.AVG" => {
                let (n, ns, up) = (a.num(0)?, a.numbers_at(1)?, a.num_or(2, 0.0)? != 0.0);
                let same = ns.iter().filter(|x| **x == n).count() as f64;
                if same == 0.0 {
                    return Err("#N/A");
                }
                let before = ns.iter().filter(|x| if up { **x < n } else { **x > n }).count() as f64;
                before + (same + 1.0) / 2.0
            }
            "PERCENTRANK" | "PERCENTRANK.INC" | "PERCENTRANK.EXC" => {
                let (mut ns, x, digits) = (a.numbers_at(0)?, a.num(1)?, a.num_or(2, 3.0)?.trunc());
                check(!ns.is_empty() && digits >= 1.0)?;
                ns.sort_by(f64::total_cmp);
                let below = ns.partition_point(|n| *n < x);
                if below == ns.len() || below == 0 && ns[0] != x {
                    return Err("#N/A");
                }
                // Between two of them, as far along as `x` is.
                let rank = if ns[below] == x { below as f64 } else { below as f64 - (ns[below] - x) / (ns[below] - ns[below - 1]) };
                let share = if name == "PERCENTRANK.EXC" {
                    (rank + 1.0) / (ns.len() as f64 + 1.0)
                } else if ns.len() == 1 {
                    1.0
                } else {
                    rank / (ns.len() as f64 - 1.0)
                };
                eval::round_to(share, digits.min(300.0) as i32, eval::Rounding::Down)
            }
            "TRIMMEAN" => {
                let (mut ns, share) = (a.numbers_at(0)?, a.num(1)?);
                check(!ns.is_empty() && (0.0..1.0).contains(&share))?;
                ns.sort_by(f64::total_cmp);
                let cut = (eval::to_15_digits(ns.len() as f64 * share) / 2.0).floor() as usize;
                mean(&ns[cut..ns.len() - cut])
            }
            "PROB" => {
                let (xs, ps) = a.pairs(0, 1)?;
                check(!xs.is_empty() && ps.iter().all(|p| *p > 0.0 && *p <= 1.0) && (ps.iter().sum::<f64>() - 1.0).abs() < 1e-7)?;
                let (lo, hi) = (a.maybe(2)?, a.maybe(3)?);
                let lo = lo.or(hi).unwrap_or(0.0);
                let hi = hi.unwrap_or(lo);
                xs.iter().zip(&ps).filter(|(x, _)| **x >= lo && **x <= hi).map(|(_, p)| p).sum()
            }
            "CORREL" | "PEARSON" | "RSQ" | "COVAR" | "COVARIANCE.P" | "COVARIANCE.S" | "STEYX" => {
                let (x, y) = a.pairs(0, 1)?;
                let n = x.len() as f64;
                if x.is_empty() {
                    return Err("#DIV/0!");
                }
                let (xx, yy, xy) = products(&x, &y);
                let over = |a: f64, b: f64| if b > 0.0 { Ok(a / b) } else { Err("#DIV/0!") };
                match name {
                    "COVAR" | "COVARIANCE.P" => xy / n,
                    "COVARIANCE.S" => over(xy, n - 1.0)?,
                    // The first of the two is y.
                    "STEYX" => {
                        over(1.0, yy)?;
                        over((xx - xy * xy / yy).max(0.0), n - 2.0)?.sqrt()
                    }
                    "RSQ" => over(xy * xy, xx * yy)?,
                    _ => over(xy, (xx * yy).sqrt())?.clamp(-1.0, 1.0),
                }
            }
            _ => return Err(NOT_HERE),
        })
    })())
}

fn tests(name: &str, a: &mut Args<'_, '_, '_>) -> Option<R> {
    number((|| {
        Ok(match name {
            "CHISQ.TEST" | "CHITEST" => {
                let (rows, cols) = size(&a.grid(0)?);
                if (rows, cols) != size(&a.grid(1)?) || rows * cols < 2 {
                    return Err("#N/A");
                }
                let (actual, expected) = a.pairs(0, 1)?;
                if expected.contains(&0.0) {
                    return Err("#DIV/0!");
                }
                let sum: f64 = actual.iter().zip(&expected).map(|(a, e)| (a - e) * (a - e) / e).sum();
                let freedom = if rows > 1 && cols > 1 { (rows - 1) * (cols - 1) } else { rows * cols - 1 };
                dist::chisq_above(sum, freedom as f64)?
            }
            "F.TEST" | "FTEST" => {
                let (x, y) = (a.whole_numbers(0)?, a.whole_numbers(1)?);
                let (vx, vy) = (variance(&x, false)?, variance(&y, false)?);
                if vx == 0.0 || vy == 0.0 {
                    return Err("#DIV/0!");
                }
                let above = dist::f_above(vx / vy, x.len() as f64 - 1.0, y.len() as f64 - 1.0)?;
                2.0 * above.min(1.0 - above)
            }
            "Z.TEST" | "ZTEST" => {
                let (ns, x) = (a.numbers_at(0)?, a.num(1)?);
                if ns.is_empty() {
                    return Err("#N/A");
                }
                let sd = match a.maybe(2)? {
                    Some(sd) => {
                        check(sd > 0.0)?;
                        sd
                    }
                    None => variance(&ns, false)?.sqrt(),
                };
                if sd == 0.0 {
                    return Err("#DIV/0!");
                }
                dist::norm_below((x - mean(&ns)) * (ns.len() as f64).sqrt() / sd)
            }
            "T.TEST" | "TTEST" => {
                let (tails, kind) = (a.num(2)?.trunc(), a.num(3)?.trunc());
                check(matches!(tails, 1.0 | 2.0) && matches!(kind, 1.0..=3.0))?;
                let (t, freedom) = if kind == 1.0 {
                    let (x, y) = a.pairs(0, 1)?;
                    let apart: Vec<f64> = x.iter().zip(&y).map(|(x, y)| x - y).collect();
                    let v = variance(&apart, false)?;
                    (mean(&apart) / (v / apart.len() as f64).sqrt(), apart.len() as f64 - 1.0)
                } else {
                    let (x, y) = (a.whole_numbers(0)?, a.whole_numbers(1)?);
                    let (nx, ny) = (x.len() as f64, y.len() as f64);
                    let (vx, vy) = (variance(&x, false)?, variance(&y, false)?);
                    let apart = mean(&x) - mean(&y);
                    if kind == 2.0 {
                        let pooled = ((nx - 1.0) * vx + (ny - 1.0) * vy) / (nx + ny - 2.0);
                        (apart / (pooled * (1.0 / nx + 1.0 / ny)).sqrt(), nx + ny - 2.0)
                    } else {
                        let (ex, ey) = (vx / nx, vy / ny);
                        (apart / (ex + ey).sqrt(), (ex + ey).powi(2) / (ex * ex / (nx - 1.0) + ey * ey / (ny - 1.0)))
                    }
                };
                if !t.is_finite() {
                    return Err("#DIV/0!");
                }
                // Welch's degrees of freedom aren't whole.
                dist::t_both(t.abs(), freedom) * tails / 2.0
            }
            _ => return Err(NOT_HERE),
        })
    })())
}

/// y values, and x values in columns, as LINEST and TREND take them: known ones, and new ones if
/// those are given. The second is whether each value of y is in a row of its own.
struct Data {
    ys: Vec<f64>,
    columns: Vec<Vec<f64>>,
    down: bool,
}

fn strict(g: Grid) -> Result<Vec<Vec<f64>>, &'static str> {
    if g.first().is_none_or(Vec::is_empty) {
        return Err("#VALUE!");
    }
    g.into_iter().map(|r| r.iter().map(eval::num_strict).collect()).collect()
}

fn turned(m: Vec<Vec<f64>>) -> Vec<Vec<f64>> {
    (0..m.first().map_or(0, Vec::len)).map(|c| m.iter().map(|r| r[c]).collect()).collect()
}

fn data(a: &mut Args<'_, '_, '_>) -> Result<Data, &'static str> {
    let y = strict(a.grid(0)?)?;
    let (rows, cols) = (y.len(), y[0].len());
    let ys: Vec<f64> = y.into_iter().flatten().collect();
    if !a.has(1) {
        return Ok(Data { columns: vec![(1..=ys.len()).map(|i| i as f64).collect()], ys, down: cols == 1 || rows > 1 });
    }
    let x = strict(a.grid(1)?)?;
    let shape = (x.len(), x[0].len());
    let (columns, down) = if shape == (rows, cols) {
        (vec![x.into_iter().flatten().collect()], cols == 1 || rows > 1)
    } else if cols == 1 && shape.0 == rows {
        (turned(x), true)
    } else if rows == 1 && shape.1 == cols {
        (x, false)
    } else {
        return Err("#REF!");
    };
    Ok(Data { ys, columns, down })
}

fn forecasts(name: &str, a: &mut Args<'_, '_, '_>) -> Option<R> {
    if name.starts_with("FORECAST.ETS") {
        return number(smoothing(name, a));
    }
    if !matches!(name, "LINEST" | "LOGEST" | "TREND" | "GROWTH") {
        return None;
    }
    Some((|| {
        let mut d = data(a)?;
        let curve = matches!(name, "LOGEST" | "GROWTH");
        if curve {
            check(d.ys.iter().all(|y| *y > 0.0))?;
            d.ys.iter_mut().for_each(|y| *y = y.ln());
        }
        let back = |n: f64| if curve { n.exp() } else { n };
        if matches!(name, "TREND" | "GROWTH") {
            let fit = regress::fit(&d.ys, &d.columns, a.truth_or(3, true)?)?;
            let many = d.columns.len() > 1;
            // Each row (or column) of the new x values is one of y, or each value is.
            let new = match (a.has(2), a.has(1)) {
                (true, _) => strict(a.grid(2)?)?,
                (_, true) => strict(a.grid(1)?)?,
                _ => {
                    let (rows, cols) = size(&a.grid(0)?);
                    (0..rows).map(|r| (0..cols).map(|c| (r * cols + c + 1) as f64).collect()).collect()
                }
            };
            if !many {
                let each = |x: f64| back(fit.at(std::iter::once(x)));
                return Ok(numbers_out(new.into_iter().map(|r| r.into_iter().map(each).collect()).collect()));
            }
            let points = if d.down { new } else { turned(new) };
            if points.iter().any(|p| p.len() != d.columns.len()) {
                return Err("#REF!");
            }
            let out: Vec<f64> = points.into_iter().map(|p| back(fit.at(p.into_iter()))).collect();
            return Ok(numbers_out(if d.down { out.into_iter().map(|n| vec![n]).collect() } else { vec![out] }));
        }
        let fit = regress::fit(&d.ys, &d.columns, a.truth_or(2, true)?)?;
        // The last column's slope comes first, and the constant last.
        let line = |slopes: &[f64], constant: f64| slopes.iter().rev().copied().chain([constant]).collect::<Vec<f64>>();
        let mut first = line(&fit.slopes, fit.constant);
        first.iter_mut().for_each(|n| *n = back(*n));
        let mut rows: Vec<Vec<V>> = vec![first.into_iter().map(V::Num).collect()];
        if a.truth_or(3, false)? {
            let constant = a.truth_or(2, true)?;
            let mut errors: Vec<V> = line(&fit.slope_errors, fit.constant_error).into_iter().map(V::Num).collect();
            if !constant {
                *errors.last_mut().unwrap() = V::Err("#N/A");
            }
            rows.push(errors);
            let width = d.columns.len() + 1;
            let f = if fit.f.is_finite() { V::Num(fit.f) } else { V::Err("#NUM!") };
            for pair in [[V::Num(fit.r2), V::Num(fit.error)], [f, V::Num(fit.freedom)], [V::Num(fit.explained), V::Num(fit.left)]] {
                let mut row = pair.to_vec();
                row.resize(width, V::Err("#N/A"));
                rows.push(row);
            }
        }
        Ok(V::Range(rows))
    })())
}

fn smoothing(name: &str, a: &mut Args<'_, '_, '_>) -> Answer {
    // Where the values are, then the season, how to fill gaps and how to combine doubles.
    let (values, options) = match name {
        "FORECAST.ETS" => (1, 3),
        "FORECAST.ETS.CONFINT" => (1, 4),
        "FORECAST.ETS.STAT" => (0, 3),
        _ => (0, 2),
    };
    let only = |v: Vec<V>| -> Result<Vec<f64>, &'static str> { v.iter().map(eval::num_strict).collect() };
    let (ys, times) = (only(a.values(values)?)?, only(a.values(values + 1)?)?);
    let system = a.cx.date_system();
    let finds_season = name == "FORECAST.ETS.SEASONALITY";
    let (season, rest) = if finds_season { (1.0, options) } else { (a.num_or(options, 1.0)?, options + 1) };
    let (fill, combine) = (a.num_or(rest, 1.0)? != 0.0, a.num_or(rest + 1, 1.0)?.trunc());
    let model = ets::Model::new(&ys, &times, season, fill, combine, system, !finds_season)?;
    match name {
        "FORECAST.ETS" => model.forecast(a.num(0)?),
        "FORECAST.ETS.CONFINT" => model.confidence(a.num(0)?, a.num_or(3, 0.95)?),
        "FORECAST.ETS.SEASONALITY" => Ok(model.season as f64),
        _ => match a.num(2)?.trunc() {
            1.0 => Ok(model.alpha),
            2.0 => Ok(model.beta),
            3.0 => Ok(model.gamma),
            4.0 => Ok(model.mase()),
            5.0 => Ok(model.smape()),
            6.0 => Ok(model.mae()),
            7.0 => Ok(model.rmse()),
            8.0 => Ok(model.step()),
            _ => Err("#NUM!"),
        },
    }
}

/// SUBTOTAL's functions by number, over values from cells: numbers count and nothing else does,
/// but for COUNTA. The database functions are the same ones.
fn total(kind: u32, values: &[V]) -> Answer {
    let mut ns = Vec::new();
    for v in values {
        match v {
            V::Num(n) => ns.push(*n),
            V::Err(e) if kind != 2 && kind != 3 => return Err(e),
            _ => {}
        }
    }
    Ok(match kind {
        1 if ns.is_empty() => return Err("#DIV/0!"),
        1 => mean(&ns),
        2 => ns.len() as f64,
        3 => values.iter().filter(|v| !matches!(v, V::Empty)).count() as f64,
        4 => ns.into_iter().reduce(f64::max).unwrap_or(0.0),
        5 => ns.into_iter().reduce(f64::min).unwrap_or(0.0),
        6 if ns.is_empty() => 0.0,
        6 => ns.iter().product(),
        7 => variance(&ns, false)?.sqrt(),
        8 => variance(&ns, true)?.sqrt(),
        9 => ns.iter().sum(),
        10 => variance(&ns, false)?,
        _ => variance(&ns, true)?,
    })
}

/// What a total leaves out besides.
#[derive(Clone, Copy)]
struct Without {
    /// Rows someone hid, not only those a filter did.
    hidden: bool,
    filtered: bool,
    /// Cells with a SUBTOTAL or AGGREGATE of their own.
    totals: bool,
    errors: bool,
}

/// The values of a reference's cells, less those left out.
fn kept(r: &Reference, without: Without, a: &mut Args<'_, '_, '_>) -> Result<Vec<V>, &'static str> {
    let whole = Reference { end: Some(r.end.unwrap_or(r.start)), ..r.clone() };
    let (sheet, r0, r1, c0, c1) = eval::ref_bounds(&whole, a.cx)?;
    let out = if without.filtered { a.cx.hidden_rows(sheet, r0, r1, without.hidden) } else { Default::default() };
    let mut values = Vec::new();
    for row in (r0..=r1).filter(|row| !out.contains(row)) {
        for col in c0..=c1 {
            if without.totals && a.cx.is_total(sheet, row, col) {
                continue;
            }
            match a.cx.cell(sheet, row, col) {
                V::Empty => {}
                V::Err(_) if without.errors => {}
                v => values.push(v),
            }
        }
    }
    Ok(values)
}

fn totals(name: &str, a: &mut Args<'_, '_, '_>) -> Option<R> {
    match name {
        "SUBTOTAL" => number((|| {
            let kind = a.num(0)?.trunc();
            let (kind, hidden) = if kind > 100.0 { (kind - 100.0, true) } else { (kind, false) };
            if !(1.0..=11.0).contains(&kind) {
                return Err("#VALUE!");
            }
            let mut values = Vec::new();
            for i in 1..a.len() {
                for r in a.references(i)? {
                    values.extend(kept(&r, Without { hidden, filtered: true, totals: true, errors: false }, a)?);
                }
            }
            total(kind as u32, &values)
        })()),
        "AGGREGATE" => number((|| {
            let (kind, leave) = (a.num(0)?.trunc(), a.num_or(1, 0.0)?.trunc());
            if !(1.0..=19.0).contains(&kind) || !(0.0..=7.0).contains(&leave) {
                return Err("#VALUE!");
            }
            let (kind, leave) = (kind as u32, leave as u32);
            let hidden = leave % 2 == 1;
            let without = Without { hidden, filtered: hidden, totals: leave < 4, errors: matches!(leave, 2 | 3 | 6 | 7) };
            let mut values = Vec::new();
            // From LARGE on, one array and which to take of it.
            let last = if kind >= 14 { 3 } else { a.len() };
            for i in 2..last {
                if a.is_reference(i) {
                    for r in a.references(i)? {
                        values.extend(kept(&r, without, a)?);
                    }
                } else if kind >= 14 {
                    values.extend(a.values(i)?.into_iter().filter(|v| !(without.errors && matches!(v, V::Err(_)))));
                } else {
                    return Err("#VALUE!");
                }
            }
            if kind <= 11 {
                return total(kind, &values);
            }
            let mut ns = Vec::new();
            for v in &values {
                match v {
                    V::Num(n) => ns.push(*n),
                    V::Err(e) => return Err(e),
                    _ => {}
                }
            }
            if kind == 13 {
                return first_mode(&ns);
            }
            check(!ns.is_empty())?;
            if kind == 12 {
                return stats::percentile_inc(&ns, 0.5);
            }
            let k = a.num(3)?;
            match kind {
                14 | 15 => {
                    let k = k.ceil();
                    check(k >= 1.0 && k <= ns.len() as f64)?;
                    ns.sort_by(f64::total_cmp);
                    Ok(ns[if kind == 15 { k as usize - 1 } else { ns.len() - k as usize }])
                }
                16 => stats::percentile_inc(&ns, k),
                17 => stats::quartile_inc(&ns, k),
                18 => stats::percentile_exc(&ns, k),
                _ => stats::quartile_exc(&ns, k),
            }
        })()),
        _ => None,
    }
}

fn first_mode(ns: &[f64]) -> Answer {
    let count = |n: f64| ns.iter().filter(|x| **x == n).count();
    let most = ns.iter().map(|n| count(*n)).max().filter(|m| *m > 1).ok_or("#N/A")?;
    ns.iter().copied().find(|n| count(*n) == most).ok_or("#N/A")
}

/// DSUM and the like: a list with its field names on top, a field, and conditions laid out under
/// field names, those in a row all having to hold and any row doing.
fn database(name: &str, a: &mut Args<'_, '_, '_>) -> Option<R> {
    let kind = match name {
        "DAVERAGE" => 1,
        "DCOUNT" => 2,
        "DCOUNTA" => 3,
        "DMAX" => 4,
        "DMIN" => 5,
        "DPRODUCT" => 6,
        "DSTDEV" => 7,
        "DSTDEVP" => 8,
        "DSUM" => 9,
        "DVAR" => 10,
        "DVARP" => 11,
        "DGET" => 0,
        _ => return None,
    };
    Some((|| {
        let list = a.grid(0)?;
        let (names, records) = list.split_first().ok_or("#VALUE!")?;
        let named = |v: &V| names.iter().position(|n| !matches!(n, V::Empty) && eval::compare(n, v).is_ok_and(|o| o.is_eq()));
        let field = if a.has(1) {
            Some(match a.value(1)? {
                V::Num(n) if n >= 1.0 && n < names.len() as f64 + 1.0 => n as usize - 1,
                V::Err(e) => return Err(e),
                v @ V::Text(_) => named(&v).ok_or("#VALUE!")?,
                _ => return Err("#VALUE!"),
            })
        } else if matches!(kind, 2 | 3) {
            None
        } else {
            return Err("#VALUE!");
        };
        let conditions = a.grid(2)?;
        let (heads, rows) = conditions.split_first().ok_or("#VALUE!")?;
        // A condition under no field's name is a formula about the first record.
        let formulas = a.references(2).ok().and_then(|r| r.into_iter().next());
        let mut any: Vec<Vec<Condition>> = Vec::new();
        for (i, row) in rows.iter().enumerate() {
            let mut all = Vec::new();
            for (j, v) in row.iter().enumerate().filter(|(_, v)| !matches!(v, V::Empty)) {
                if let Some(at) = named(&heads[j]) {
                    all.push(Condition::Field(at, CompiledCriterion::parse(&starts_with(v))));
                } else if let Some(r) = &formulas {
                    let (row, col) = (r.start.row.unwrap_or(0) + 1 + i as u32, r.start.col.unwrap_or(0) + j as u32);
                    let text = a.cx.formula(r.sheet.as_deref(), row, col).ok_or("#VALUE!")?;
                    all.push(Condition::Formula(crate::parse_formula(&text)));
                }
            }
            any.push(all);
        }
        let mut values = Vec::new();
        for (i, record) in records.iter().enumerate() {
            let mut fits = false;
            for all in &any {
                let mut holds = true;
                for c in all {
                    holds = match c {
                        Condition::Field(at, c) => c.matches(&record[*at]),
                        Condition::Formula(e) => {
                            let moved = e.shifted(i as i64, 0);
                            let v = eval::eval_inner(moved.as_ref().unwrap_or(e), a.cx);
                            v.is_ok_and(|v| eval::truthy(&v).unwrap_or(false))
                        }
                    };
                    if !holds {
                        break;
                    }
                }
                if holds {
                    fits = true;
                    break;
                }
            }
            if fits {
                values.push(field.map_or(V::Num(1.0), |f| record[f].clone()));
            }
        }
        if kind == 0 {
            return match values.len() {
                0 => Err("#VALUE!"),
                1 => Ok(values.swap_remove(0)),
                _ => Err("#NUM!"),
            };
        }
        eval::finite(total(kind, &values)?)
    })())
}

enum Condition {
    Field(usize, CompiledCriterion),
    Formula(Expr),
}

/// Text on its own is what the field starts with here, where `="=text"` is all of it.
fn starts_with(v: &V) -> V {
    match v {
        V::Text(t) if !t.starts_with(['=', '<', '>']) && t.parse::<f64>().is_err() => V::Text(format!("{t}*").into()),
        v => v.clone(),
    }
}
