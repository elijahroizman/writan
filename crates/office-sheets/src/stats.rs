//! Statistics and date fractions worked out the way Excel does: PERCENTILE and QUARTILE in
//! their inclusive and exclusive forms, GEOMEAN, TREND with SLOPE, INTERCEPT and
//! FORECAST.LINEAR, and YEARFRAC.
//!
//! Each function takes plain numbers and gives Excel's answer or Excel's error. The caller
//! turns arguments into numbers first: it skips text and blanks in ranges, and returns an error
//! a range holds.

use crate::dates::{self, DateSystem};

type Res<T> = Result<T, &'static str>;

/// A rank within rounding error of a whole number, as that number, so `(n + 1) * k` for
/// k = 0.3 lands on rank 3 and not just below it. Excel and LibreOffice round ranks this way
/// before they pick the two values to interpolate between.
fn snap(rank: f64) -> f64 {
    let nearest = rank.round();
    if (rank - nearest).abs() <= 1e-13 * nearest.abs().max(1.0) {
        nearest
    } else {
        rank
    }
}

/// The value at zero-based `rank` in sorted order, interpolated linearly when the rank has a
/// fraction. `rank` is at least 0 and at most `values.len() - 1`.
fn at_rank(values: &[f64], rank: f64) -> f64 {
    let rank = snap(rank);
    let whole = rank.floor();
    let fraction = rank - whole;
    // Selecting the two order statistics takes linear time; sorting all values isn't needed.
    let mut sorted = values.to_vec();
    let (_, &mut low, upper) = sorted.select_nth_unstable_by(whole as usize, f64::total_cmp);
    if fraction == 0.0 || upper.is_empty() {
        return low;
    }
    let high = upper.iter().copied().fold(f64::INFINITY, f64::min);
    low + fraction * (high - low)
}

/// PERCENTILE and PERCENTILE.INC: the k-th percentile, with k from 0 to 1 inclusive. Rank
/// `(n - 1) * k` counts from the smallest value, and a fractional rank interpolates between
/// its neighbours.
pub fn percentile_inc(values: &[f64], k: f64) -> Res<f64> {
    if values.is_empty() || !(0.0..=1.0).contains(&k) {
        return Err("#NUM!");
    }
    Ok(at_rank(values, (values.len() - 1) as f64 * k))
}

/// PERCENTILE.EXC: the k-th percentile with k strictly between 0 and 1. Rank `(n + 1) * k`
/// counts from 1, so k below `1 / (n + 1)` or above `n / (n + 1)` has nothing to interpolate
/// between and is #NUM!.
pub fn percentile_exc(values: &[f64], k: f64) -> Res<f64> {
    let n = values.len();
    if n == 0 || k.is_nan() || k <= 0.0 || k >= 1.0 {
        return Err("#NUM!");
    }
    let rank = snap((n + 1) as f64 * k);
    if rank < 1.0 || rank > n as f64 {
        return Err("#NUM!");
    }
    Ok(at_rank(values, rank - 1.0))
}

/// QUARTILE and QUARTILE.INC: quart 0 is the smallest value, 2 the median and 4 the largest.
/// A fractional quart is truncated.
pub fn quartile_inc(values: &[f64], quart: f64) -> Res<f64> {
    let q = quart.trunc();
    if !(0.0..=4.0).contains(&q) {
        return Err("#NUM!");
    }
    percentile_inc(values, q / 4.0)
}

/// QUARTILE.EXC: quart 1, 2 or 3, after truncating, through PERCENTILE.EXC. Quart 0 and 4
/// are #NUM!, and so is a quartile a short list can't reach.
pub fn quartile_exc(values: &[f64], quart: f64) -> Res<f64> {
    let q = quart.trunc();
    if q.is_nan() || q <= 0.0 || q >= 4.0 {
        return Err("#NUM!");
    }
    percentile_exc(values, q / 4.0)
}

/// A positive finite number as a fraction in [0.5, 1) and a power of two.
fn frexp(x: f64) -> (f64, i64) {
    let bits = x.to_bits();
    let exponent = ((bits >> 52) & 0x7ff) as i64;
    if exponent == 0 {
        // A subnormal number: scale it into the normal range first.
        let (m, e) = frexp(x * 2f64.powi(54));
        return (m, e - 54);
    }
    (f64::from_bits((bits & !(0x7ff << 52)) | (1022 << 52)), exponent - 1022)
}

/// `x * 2^e` without overflowing or underflowing on the way when the result itself fits.
fn ldexp(mut x: f64, mut e: i64) -> f64 {
    while e > 1000 {
        x *= 2f64.powi(1000);
        e -= 1000;
    }
    while e < -1000 {
        x *= 2f64.powi(-1000);
        e += 1000;
    }
    x * 2f64.powi(e as i32)
}

/// GEOMEAN: the n-th root of the product, as Excel works it out (bit for bit on the PBO budget
/// model). Every value must be positive. A product too big or small for a number keeps its
/// power of two apart from its fraction, so a thousand values of 1E+300 don't overflow.
pub fn geomean(values: &[f64]) -> Res<f64> {
    if values.is_empty() || values.iter().any(|&v| !v.is_finite() || v <= 0.0) {
        return Err("#NUM!");
    }
    let n = values.len() as i64;
    let product: f64 = values.iter().product();
    if product.is_normal() {
        return Ok(product.powf(1.0 / n as f64));
    }
    let (mut fraction, mut exponent) = (1.0, 0i64);
    for &v in values {
        let (m, e) = frexp(v);
        let (m, carry) = frexp(fraction * m);
        fraction = m;
        exponent += e + carry;
    }
    let (whole, rest) = (exponent.div_euclid(n), exponent.rem_euclid(n));
    let root = fraction.powf(1.0 / n as f64) * (rest as f64 / n as f64).exp2();
    Ok(ldexp(root, whole))
}

/// The sums a straight line through `(x, y)` points needs, taken about the means: Excel's
/// two-pass method, which keeps precision when the values are large and close together.
struct Sums {
    mean_x: f64,
    mean_y: f64,
    /// The sum of `(x - mean_x)^2`.
    xx: f64,
    /// The sum of `(x - mean_x) * (y - mean_y)`.
    xy: f64,
}

fn sums(known_y: &[f64], known_x: &[f64]) -> Sums {
    let n = known_y.len() as f64;
    let mean_x = known_x.iter().sum::<f64>() / n;
    let mean_y = known_y.iter().sum::<f64>() / n;
    let (mut xx, mut xy) = (0.0, 0.0);
    for (&y, &x) in known_y.iter().zip(known_x) {
        xx += (x - mean_x) * (x - mean_x);
        xy += (x - mean_x) * (y - mean_y);
    }
    Sums { mean_x, mean_y, xx, xy }
}

/// The least-squares line's slope and intercept, as SLOPE, INTERCEPT and FORECAST.LINEAR find
/// it: lists of different lengths or no points are #N/A, and x values that are all the same are
/// #DIV/0!.
fn line(known_y: &[f64], known_x: &[f64]) -> Res<(f64, f64)> {
    if known_y.len() != known_x.len() || known_y.is_empty() {
        return Err("#N/A");
    }
    let s = sums(known_y, known_x);
    if s.xx == 0.0 {
        return Err("#DIV/0!");
    }
    let slope = s.xy / s.xx;
    Ok((slope, s.mean_y - slope * s.mean_x))
}

/// SLOPE: the slope of the least-squares line through the points.
pub fn slope(known_y: &[f64], known_x: &[f64]) -> Res<f64> {
    line(known_y, known_x).map(|(m, _)| m)
}

/// INTERCEPT: where the least-squares line through the points crosses the y axis.
pub fn intercept(known_y: &[f64], known_x: &[f64]) -> Res<f64> {
    line(known_y, known_x).map(|(_, b)| b)
}

/// FORECAST and FORECAST.LINEAR: the y value the least-squares line gives at `x`.
pub fn forecast_linear(x: f64, known_y: &[f64], known_x: &[f64]) -> Res<f64> {
    line(known_y, known_x).map(|(m, b)| b + m * x)
}

/// TREND with one x variable: the y values the least-squares line gives at each `new_x`.
///
/// An empty `known_x` means 1, 2, 3 and so on, and an empty `new_x` means `known_x`, as when
/// the arguments are left out. `known_x` of another length than `known_y` is #REF!. When
/// `konst` is false the line goes through the origin. When the x values can't fix a slope
/// (they are all equal, or all 0 without a constant), Excel's LINEST drops x as collinear,
/// so the line is flat at the mean of y, or at 0 without a constant.
pub fn trend(known_y: &[f64], known_x: &[f64], new_x: &[f64], konst: bool) -> Res<Vec<f64>> {
    if known_y.is_empty() {
        return Err("#VALUE!");
    }
    let counted: Vec<f64>;
    let known_x = if known_x.is_empty() {
        counted = (1..=known_y.len()).map(|i| i as f64).collect();
        &counted[..]
    } else {
        known_x
    };
    if known_x.len() != known_y.len() {
        return Err("#REF!");
    }
    let new_x = if new_x.is_empty() { known_x } else { new_x };
    let (m, b) = if konst {
        let s = sums(known_y, known_x);
        if s.xx == 0.0 {
            (0.0, s.mean_y)
        } else {
            let m = s.xy / s.xx;
            (m, s.mean_y - m * s.mean_x)
        }
    } else {
        let xx: f64 = known_x.iter().map(|x| x * x).sum();
        let xy: f64 = known_y.iter().zip(known_x).map(|(y, x)| x * y).sum();
        (if xx == 0.0 { 0.0 } else { xy / xx }, 0.0)
    };
    Ok(new_x.iter().map(|x| b + m * x).collect())
}

/// Days in a month of Excel's 1900 calendar, where 1900 is a leap year (serial 60 is 29
/// February 1900).
fn month_days(year: i32, month: u32) -> u32 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if leap(year) => 29,
        2 => 28,
        _ => 31,
    }
}

fn leap(year: i32) -> bool {
    year == 1900 || (year % 4 == 0 && (year % 100 != 0 || year % 400 == 0))
}

/// Days in the years `from` to `to`, both included, in Excel's 1900 calendar.
fn days_in_years(from: i32, to: i32) -> f64 {
    let leaps_through = |y: i64| y / 4 - y / 100 + y / 400;
    let (from, to) = (from as i64, to as i64);
    let mut days = 365 * (to - from + 1) + leaps_through(to) - leaps_through(from - 1);
    if (from..=to).contains(&1900) {
        days += 1;
    }
    days as f64
}

/// Day counts for 30/360 bases: every month has 30 days and every year 360.
fn days_360(d1: (i32, u32, u32), d2: (i32, u32, u32)) -> f64 {
    let serial = |(y, m, d): (i32, u32, u32)| y as f64 * 360.0 + m as f64 * 30.0 + d as f64;
    serial(d2) - serial(d1)
}

/// YEARFRAC: the fraction of a year between two serial dates in the 1900 date system, by
/// one of five day-count bases. The dates are truncated to whole days and may come in either
/// order. These are the rules David A. Wheeler derived from 32.9 million Excel 2007 results
/// ("YEARFRAC Incompatibilities between Excel 2007 and OOXML", 2008), which differ from both
/// DAYS360 and the OOXML specification.
///
/// - Basis 0, US (NASD) 30/360: a 31st on both dates makes both the 30th. Otherwise a 31st
///   start becomes the 30th, and a 31st end becomes the 30th only after a 30th start. Only
///   when no 31st rule applied: the last day of February on both dates makes both the 30th,
///   and otherwise a start on the last day of February becomes the 30th.
/// - Basis 1, actual/actual: dates in one year, or that look a year or less apart by their
///   year, month and day, divide by 366 when that one year is a leap year or the span takes
///   in a 29 February, and by 365 otherwise. Dates further apart divide by the average length
///   of every year from the start's to the end's.
/// - Basis 2 and 3: actual days over 360 and over 365.
/// - Basis 4, European 30/360: every 31st becomes the 30th, and February is left alone.
pub fn yearfrac(start: f64, end: f64, basis: i32) -> Res<f64> {
    if !(0..=4).contains(&basis) {
        return Err("#NUM!");
    }
    let day = |serial: f64| -> Res<(f64, (i32, u32, u32))> {
        if !serial.is_finite() || serial < 0.0 {
            return Err("#NUM!");
        }
        let serial = serial.trunc();
        let d = dates::from_serial(serial, DateSystem::From1900).ok_or("#NUM!")?;
        Ok((serial, (d.year, d.month, d.day)))
    };
    let (a, b) = (day(start)?, day(end)?);
    let ((s1, d1), (s2, d2)) = if a.0 <= b.0 { (a, b) } else { (b, a) };
    if s1 == s2 {
        return Ok(0.0);
    }
    let actual = s2 - s1;
    Ok(match basis {
        0 => {
            let ((y1, m1, mut day1), (y2, m2, mut day2)) = (d1, d2);
            let feb_end = |(y, m, d): (i32, u32, u32)| m == 2 && d == month_days(y, 2);
            if day1 == 31 && day2 == 31 {
                (day1, day2) = (30, 30);
            } else if day1 == 31 {
                day1 = 30;
            } else if day1 == 30 && day2 == 31 {
                day2 = 30;
            } else if feb_end(d1) && feb_end(d2) {
                (day1, day2) = (30, 30);
            } else if feb_end(d1) {
                day1 = 30;
            }
            days_360((y1, m1, day1), (y2, m2, day2)) / 360.0
        }
        1 => {
            let ((y1, m1, day1), (y2, m2, day2)) = (d1, d2);
            let within_year = y1 == y2 || (y1 + 1 == y2 && (m1, day1) >= (m2, day2));
            if within_year {
                // A 29 February from the start through the end, both included.
                let feb_29 = (leap(y1) && m1 < 3) || (leap(y2) && (m2 >= 3 || (m2, day2) == (2, 29)));
                let year = if (y1 == y2 && leap(y1)) || (y1 != y2 && feb_29) { 366.0 } else { 365.0 };
                actual / year
            } else {
                let average = days_in_years(y1, y2) / (y2 - y1 + 1) as f64;
                actual / average
            }
        }
        2 => actual / 360.0,
        3 => actual / 365.0,
        _ => {
            let ((y1, m1, day1), (y2, m2, day2)) = (d1, d2);
            days_360((y1, m1, day1.min(30)), (y2, m2, day2.min(30))) / 360.0
        }
    })
}

#[cfg(test)]
mod tests {

    /// The PBO budget model's Expenses!T88, `GEOMEAN(Z88:AT88)`, as Excel saved it.
    #[test]
    fn geomean_matches_excel_to_the_last_bit() {
        let values = [
            1.003047293603286,
            0.9572561217785108,
            1.038682971256908,
            1.0450494706657385,
            0.9128043512317384,
            1.07845864710643,
            1.0742275518115003,
        ];
        assert_eq!(super::geomean(&values).unwrap(), 1.0139937375958785);
    }

    use super::*;

    fn close(got: f64, want: f64, tolerance: f64) {
        assert!((got - want).abs() <= tolerance * want.abs(), "got {got}, want {want}");
    }

    fn serial(y: i64, m: i64, d: i64) -> f64 {
        dates::date(y, m, d, DateSystem::From1900)
    }

    fn yf(start: (i64, i64, i64), end: (i64, i64, i64), basis: i32) -> f64 {
        let f = yearfrac(serial(start.0, start.1, start.2), serial(end.0, end.1, end.2), basis).unwrap();
        // Swapping the dates gives the same answer in every basis.
        assert_eq!(yearfrac(serial(end.0, end.1, end.2), serial(start.0, start.1, start.2), basis), Ok(f));
        f
    }

    #[test]
    fn percentile_inc_documentation() {
        // Microsoft's PERCENTILE.INC page: 30th percentile of 1, 3, 2, 4 is 1.9.
        close(percentile_inc(&[1.0, 3.0, 2.0, 4.0], 0.3).unwrap(), 1.9, 1e-12);
    }

    #[test]
    fn percentile_inc_edges() {
        let data = [5.0, 1.0, 9.0, 3.0];
        assert_eq!(percentile_inc(&data, 0.0), Ok(1.0));
        assert_eq!(percentile_inc(&data, 1.0), Ok(9.0));
        assert_eq!(percentile_inc(&data, 0.5), Ok(4.0));
        assert_eq!(percentile_inc(&[7.0], 0.42), Ok(7.0));
        assert_eq!(percentile_inc(&data, -0.01), Err("#NUM!"));
        assert_eq!(percentile_inc(&data, 1.01), Err("#NUM!"));
        assert_eq!(percentile_inc(&data, f64::NAN), Err("#NUM!"));
        assert_eq!(percentile_inc(&[], 0.5), Err("#NUM!"));
    }

    #[test]
    fn percentile_exc_documentation() {
        // Microsoft's PERCENTILE.EXC page, data 1, 2, 3, 6, 6, 6, 7, 8, 9.
        let data = [1.0, 2.0, 3.0, 6.0, 6.0, 6.0, 7.0, 8.0, 9.0];
        close(percentile_exc(&data, 0.25).unwrap(), 2.5, 1e-12);
        assert_eq!(percentile_exc(&data, 0.0), Err("#NUM!"));
        assert_eq!(percentile_exc(&data, 0.01), Err("#NUM!"));
        assert_eq!(percentile_exc(&data, 2.0), Err("#NUM!"));
    }

    #[test]
    fn percentile_exc_edges() {
        let data = [1.0, 2.0, 3.0, 6.0, 6.0, 6.0, 7.0, 8.0, 9.0];
        // k = 1/(n+1) and n/(n+1) reach the smallest and largest values; just past them is #NUM!.
        assert_eq!(percentile_exc(&data, 0.1), Ok(1.0));
        assert_eq!(percentile_exc(&data, 0.9), Ok(9.0));
        assert_eq!(percentile_exc(&data, 0.0999), Err("#NUM!"));
        assert_eq!(percentile_exc(&data, 0.9001), Err("#NUM!"));
        // 0.3 * 10 lands exactly on rank 3.
        assert_eq!(percentile_exc(&data, 0.3), Ok(3.0));
        close(percentile_exc(&data, 0.75).unwrap(), 7.5, 1e-12);
        assert_eq!(percentile_exc(&data, 1.0), Err("#NUM!"));
        assert_eq!(percentile_exc(&[], 0.5), Err("#NUM!"));
        assert_eq!(percentile_exc(&[4.0], 0.5), Ok(4.0));
        assert_eq!(percentile_exc(&[4.0], 0.4), Err("#NUM!"));
    }

    #[test]
    fn quartile_inc_documentation() {
        // Microsoft's QUARTILE.INC page: first quartile of 1, 2, 4, 7, 8, 9, 10, 12 is 3.5.
        let data = [1.0, 2.0, 4.0, 7.0, 8.0, 9.0, 10.0, 12.0];
        close(quartile_inc(&data, 1.0).unwrap(), 3.5, 1e-12);
    }

    #[test]
    fn quartile_inc_edges() {
        let data = [1.0, 2.0, 4.0, 7.0, 8.0, 9.0, 10.0, 12.0];
        assert_eq!(quartile_inc(&data, 0.0), Ok(1.0));
        assert_eq!(quartile_inc(&data, 2.0), Ok(7.5));
        assert_eq!(quartile_inc(&data, 4.0), Ok(12.0));
        // A fractional quart is truncated.
        assert_eq!(quartile_inc(&data, 1.9), quartile_inc(&data, 1.0));
        assert_eq!(quartile_inc(&data, 4.5), Ok(12.0));
        assert_eq!(quartile_inc(&data, -1.0), Err("#NUM!"));
        assert_eq!(quartile_inc(&data, 5.0), Err("#NUM!"));
        assert_eq!(quartile_inc(&[], 1.0), Err("#NUM!"));
    }

    #[test]
    fn quartile_exc_documentation() {
        // Microsoft's QUARTILE.EXC page: data 6, 7, 15, 36, 39, 40, 41, 42, 43, 47, 49.
        let data = [6.0, 7.0, 15.0, 36.0, 39.0, 40.0, 41.0, 42.0, 43.0, 47.0, 49.0];
        assert_eq!(quartile_exc(&data, 1.0), Ok(15.0));
        assert_eq!(quartile_exc(&data, 3.0), Ok(43.0));
    }

    #[test]
    fn quartile_exc_edges() {
        let data = [6.0, 7.0, 15.0, 36.0, 39.0, 40.0, 41.0, 42.0, 43.0, 47.0, 49.0];
        assert_eq!(quartile_exc(&data, 2.0), Ok(40.0));
        assert_eq!(quartile_exc(&data, 3.7), Ok(43.0));
        assert_eq!(quartile_exc(&data, 0.0), Err("#NUM!"));
        assert_eq!(quartile_exc(&data, 0.5), Err("#NUM!"));
        assert_eq!(quartile_exc(&data, 4.0), Err("#NUM!"));
        // Two values: rank 0.75 for the first quartile is below the first value.
        assert_eq!(quartile_exc(&[1.0, 2.0], 1.0), Err("#NUM!"));
        assert_eq!(quartile_exc(&[1.0, 2.0], 2.0), Ok(1.5));
        assert_eq!(quartile_exc(&[], 2.0), Err("#NUM!"));
    }

    #[test]
    fn geomean_documentation() {
        // Microsoft's GEOMEAN page: 4, 5, 8, 7, 11, 4, 3 gives 5.476987.
        let got = geomean(&[4.0, 5.0, 8.0, 7.0, 11.0, 4.0, 3.0]).unwrap();
        close(got, 5.476_986_969_656_962, 1e-14);
        assert!((got - 5.476_987).abs() < 5e-7);
    }

    #[test]
    fn geomean_edges() {
        assert_eq!(geomean(&[]), Err("#NUM!"));
        assert_eq!(geomean(&[1.0, 0.0]), Err("#NUM!"));
        assert_eq!(geomean(&[1.0, -2.0]), Err("#NUM!"));
        assert_eq!(geomean(&[9.0]), Ok(9.0));
        close(geomean(&[2.0, 8.0]).unwrap(), 4.0, 1e-15);
        close(geomean(&[1e300; 1000]).unwrap(), 1e300, 1e-13);
        close(geomean(&[1e-300; 1000]).unwrap(), 1e-300, 1e-13);
        close(geomean(&[1e300, 1e-300]).unwrap(), 1.0, 1e-14);
        close(geomean(&[1e308, 1e308, 1e308]).unwrap(), 1e308, 1e-14);
        let tiny = f64::MIN_POSITIVE / 4.0;
        close(geomean(&[tiny, tiny]).unwrap(), tiny, 1e-14);
        // The same answer as the log sum where both are exact enough to compare.
        let data: Vec<f64> = (1..=200).map(|i| i as f64 * 1.37).collect();
        let by_logs = (data.iter().map(|v| v.ln()).sum::<f64>() / data.len() as f64).exp();
        close(geomean(&data).unwrap(), by_logs, 1e-13);
    }

    #[test]
    fn trend_documentation() {
        // Microsoft's TREND page: costs for months 1 to 12, the fitted costs, and predicted
        // costs for months 13 to 17, shown rounded to whole dollars.
        let cost = [
            133_890.0, 135_000.0, 135_790.0, 137_300.0, 138_130.0, 139_100.0, 139_900.0, 141_120.0, 141_890.0, 143_230.0, 144_000.0,
            145_290.0,
        ];
        let months: Vec<f64> = (1..=12).map(f64::from).collect();
        let fitted = trend(&cost, &months, &[], true).unwrap();
        let rounded: Vec<f64> = fitted.iter().map(|v| v.round()).collect();
        assert_eq!(
            rounded,
            [
                133_953.0, 134_972.0, 135_990.0, 137_008.0, 138_026.0, 139_044.0, 140_062.0, 141_081.0, 142_099.0, 143_117.0, 144_135.0,
                145_153.0
            ]
        );
        let ahead = trend(&cost, &months, &[13.0, 14.0, 15.0, 16.0, 17.0], true).unwrap();
        let rounded: Vec<f64> = ahead.iter().map(|v| v.round()).collect();
        assert_eq!(rounded, [146_172.0, 147_190.0, 148_208.0, 149_226.0, 150_244.0]);
        // Left-out x values count 1, 2, 3, which are the months here.
        assert_eq!(trend(&cost, &[], &[13.0], true).unwrap(), trend(&cost, &months, &[13.0], true).unwrap());
    }

    #[test]
    fn trend_edges() {
        // y = 2x + 1 exactly.
        let ys = [3.0, 5.0, 7.0, 9.0];
        let xs = [1.0, 2.0, 3.0, 4.0];
        assert_eq!(trend(&ys, &xs, &[10.0], true), Ok(vec![21.0]));
        // Through the origin: slope is sum(xy) / sum(x^2) = 70 / 30.
        close(trend(&ys, &xs, &[3.0], false).unwrap()[0], 7.0, 1e-12);
        assert_eq!(trend(&ys, &xs[..3], &[], true), Err("#REF!"));
        assert_eq!(trend(&[], &[], &[], true), Err("#VALUE!"));
        // x values that are all equal fix no slope, so the line is flat at the mean of y.
        assert_eq!(trend(&[1.0, 2.0, 6.0], &[4.0, 4.0, 4.0], &[0.0, 9.0], true), Ok(vec![3.0, 3.0]));
        assert_eq!(trend(&[1.0, 2.0], &[0.0, 0.0], &[5.0], false), Ok(vec![0.0]));
    }

    #[test]
    fn slope_intercept_forecast_documentation() {
        // Microsoft's SLOPE page.
        close(slope(&[2.0, 3.0, 9.0, 1.0, 8.0, 7.0, 5.0], &[6.0, 5.0, 11.0, 7.0, 5.0, 4.0, 4.0]).unwrap(), 0.305_555_555_555_555_6, 1e-12);
        // Microsoft's INTERCEPT page: 0.0483871.
        let b = intercept(&[2.0, 3.0, 9.0, 1.0, 8.0], &[6.0, 5.0, 11.0, 7.0, 5.0]).unwrap();
        assert!((b - 0.048_387_1).abs() < 5e-8);
        // Microsoft's FORECAST page: 10.607253.
        let f = forecast_linear(30.0, &[6.0, 7.0, 9.0, 15.0, 21.0], &[20.0, 28.0, 31.0, 38.0, 40.0]).unwrap();
        assert!((f - 10.607_253).abs() < 5e-7);
    }

    #[test]
    fn slope_intercept_forecast_errors() {
        assert_eq!(slope(&[1.0, 2.0], &[1.0]), Err("#N/A"));
        assert_eq!(intercept(&[], &[]), Err("#N/A"));
        assert_eq!(forecast_linear(1.0, &[1.0, 2.0], &[3.0, 3.0]), Err("#DIV/0!"));
        assert_eq!(slope(&[5.0], &[2.0]), Err("#DIV/0!"));
    }

    #[test]
    fn yearfrac_documentation() {
        // Microsoft's YEARFRAC page: 1 January 2012 to 30 July 2012 in each basis.
        let want = [0.580_555_56, 0.576_502_73, 0.586_111_11, 0.578_082_19, 0.580_555_56];
        for (basis, want) in want.into_iter().enumerate() {
            let got = yf((2012, 1, 1), (2012, 7, 30), basis as i32);
            assert!((got - want).abs() < 5e-9, "basis {basis}: got {got}, want {want}");
        }
        close(yf((2012, 1, 1), (2012, 7, 30), 0), 209.0 / 360.0, 1e-15);
        close(yf((2012, 1, 1), (2012, 7, 30), 1), 211.0 / 366.0, 1e-15);
        // Excel gives 0.4472 to four places: 161 days in 30/360.
        assert_eq!((yf((2026, 7, 1), (2026, 12, 12), 0) * 1e4).round(), 4472.0);
    }

    /// Results of Excel 2007 that David A. Wheeler quotes, to nine decimals, in "YEARFRAC
    /// Incompatibilities between Excel 2007 and OOXML" (2008), as counterexamples to the
    /// OOXML specification.
    #[test]
    fn yearfrac_excel_results_from_wheeler() {
        let nine = |got: f64, want: f64| assert!((got - want).abs() < 5e-10, "got {got}, want {want}");
        // Basis 0: a 31st end after a 1st start stays the 31st, and 28 February 2000 is not
        // the last day of its month.
        nine(yf((2000, 1, 1), (2000, 1, 31), 0), 0.083_333_333);
        nine(yf((2000, 1, 1), (2000, 2, 28), 0), 0.158_333_333);
        // Basis 1.
        nine(yf((2000, 1, 1), (2001, 1, 1), 1), 1.0);
        nine(yf((2000, 1, 1), (2002, 1, 1), 1), 2.000_912_409);
        nine(yf((2000, 1, 1), (2000, 1, 2), 1), 0.002_732_240);
        nine(yf((2000, 1, 1), (2004, 1, 31), 1), 4.080_459_770);
        // Basis 4 never moves February dates.
        nine(yf((1999, 1, 5), (2000, 2, 28), 4), 1.147_222_222);
        nine(yf((1999, 1, 5), (2000, 2, 29), 4), 1.15);
    }

    /// Cases across leap years and month ends that follow from Wheeler's rules, which he
    /// checked against 32.9 million Excel 2007 results. These were not each run in Excel.
    #[test]
    fn yearfrac_rules_across_leap_years_and_month_ends() {
        // Basis 0: the last day of February on both dates makes both the 30th.
        close(yf((2011, 2, 28), (2012, 2, 29), 0), 1.0, 1e-15);
        close(yf((2012, 2, 29), (2013, 2, 28), 0), 1.0, 1e-15);
        // A start on the last day of February becomes the 30th, but a 31st end stays.
        close(yf((2011, 2, 28), (2011, 3, 31), 0), 31.0 / 360.0, 1e-15);
        close(yf((2011, 2, 28), (2011, 3, 30), 0), 30.0 / 360.0, 1e-15);
        // 28 February in a leap year is not the month's last day.
        close(yf((2012, 2, 28), (2012, 3, 28), 0), 30.0 / 360.0, 1e-15);
        // A 31st start and a 31st end.
        close(yf((2011, 1, 31), (2011, 3, 31), 0), 60.0 / 360.0, 1e-15);
        close(yf((2011, 1, 30), (2011, 3, 31), 0), 60.0 / 360.0, 1e-15);
        // Basis 1, a year or less apart: 366 when the span takes in 29 February.
        close(yf((2011, 6, 1), (2012, 3, 1), 1), 274.0 / 366.0, 1e-15);
        close(yf((2011, 6, 1), (2012, 2, 29), 1), 273.0 / 366.0, 1e-15);
        close(yf((2011, 6, 1), (2012, 2, 28), 1), 272.0 / 365.0, 1e-15);
        close(yf((2012, 2, 29), (2013, 2, 28), 1), 365.0 / 366.0, 1e-15);
        close(yf((2012, 3, 1), (2013, 3, 1), 1), 1.0, 1e-15);
        // Same leap year: always 366, even without crossing 29 February.
        close(yf((2012, 3, 1), (2012, 12, 31), 1), 305.0 / 366.0, 1e-15);
        // A year and a day apart: the average of 2011 and 2012.
        close(yf((2011, 3, 1), (2012, 3, 2), 1), 367.0 / 365.5, 1e-15);
        // Basis 2 and 3 count actual days.
        close(yf((2011, 6, 1), (2012, 3, 1), 2), 274.0 / 360.0, 1e-15);
        close(yf((2011, 6, 1), (2012, 3, 1), 3), 274.0 / 365.0, 1e-15);
        // Basis 4: both 31sts become the 30th.
        close(yf((2011, 1, 30), (2011, 3, 31), 4), 60.0 / 360.0, 1e-15);
        close(yf((2011, 2, 28), (2011, 3, 31), 4), 32.0 / 360.0, 1e-15);
    }

    #[test]
    fn yearfrac_errors_and_truncation() {
        let a = serial(2012, 1, 1);
        let b = serial(2012, 7, 30);
        assert_eq!(yearfrac(a, b, -1), Err("#NUM!"));
        assert_eq!(yearfrac(a, b, 5), Err("#NUM!"));
        assert_eq!(yearfrac(-1.0, b, 0), Err("#NUM!"));
        assert_eq!(yearfrac(a, 3_000_000.0, 0), Err("#NUM!"));
        assert_eq!(yearfrac(a, a, 1), Ok(0.0));
        // Times of day are dropped.
        assert_eq!(yearfrac(a + 0.9, b + 0.2, 3), yearfrac(a, b, 3));
    }
}
