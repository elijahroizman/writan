//! Excel's financial functions on plain numbers: NPV, IRR, XNPV, XIRR and the annuity
//! functions PMT, PV, FV, NPER, RATE, IPMT and PPMT. The evaluator turns arguments into
//! numbers first; each function returns Excel's answer or Excel's error.
//!
//! The annuity functions all solve one equation for one of its terms:
//!
//! `pv * (1 + rate)^nper + pmt * (1 + rate * type) * ((1 + rate)^nper - 1) / rate + fv = 0`
//!
//! and, when `rate` is 0, `pv + pmt * nper + fv = 0`. A `type` of 0 means payments at the end
//! of each period; any other number means payments at the start.

type Answer = Result<f64, &'static str>;

/// The answer, or #NUM! when it overflowed or is not a number.
fn finite(x: f64) -> Answer {
    if x.is_finite() {
        Ok(x)
    } else {
        Err("#NUM!")
    }
}

/// 1 for payments at the start of each period, 0 for payments at the end.
fn due(typ: f64) -> f64 {
    if typ != 0.0 {
        1.0
    } else {
        0.0
    }
}

/// `(1 + rate)^nper`, and `((1 + rate)^nper - 1) / rate`, the value of paying 1 each period.
/// The second keeps its precision for rates near 0.
fn growth(rate: f64, nper: f64) -> (f64, f64) {
    let grown = (1.0 + rate).powf(nper);
    let annuity = if rate == 0.0 { nper } else { (nper * rate.ln_1p()).exp_m1() / rate };
    (grown, annuity)
}

/// NPV: the value today of `values`, one per period, the first one period from now.
pub fn npv(rate: f64, values: &[f64]) -> Answer {
    if rate == -1.0 {
        return Err("#DIV/0!");
    }
    let mut sum = 0.0;
    for (i, v) in values.iter().enumerate() {
        sum += v / (1.0 + rate).powi(i as i32 + 1);
    }
    finite(sum)
}

/// IRR: the rate at which `values`, one per period with the first now, are worth 0 today.
/// Excel starts Newton's method at `guess` (10% by default) and stops once a step is smaller
/// than 0.00001 percent, giving up after 20 steps. When Newton's method does not get there,
/// this looks for the root nearest the guess instead.
pub fn irr(values: &[f64], guess: Option<f64>) -> Answer {
    let guess = guess.unwrap_or(0.1);
    if !has_both_signs(values) || guess <= -1.0 {
        return Err("#NUM!");
    }
    let value = |rate: f64| {
        let discount = 1.0 / (1.0 + rate);
        let (mut sum, mut slope, mut factor) = (0.0, 0.0, 1.0);
        for (i, v) in values.iter().enumerate() {
            sum += v * factor;
            slope -= i as f64 * v * factor * discount;
            factor *= discount;
        }
        (sum, slope)
    };
    solve(value, guess, 20, 1e-7)
}

/// XNPV: the value today of `values` paid on `dates`, discounted from the first date in
/// 365-day years. Dates lose their time of day.
pub fn xnpv(rate: f64, values: &[f64], dates: &[f64]) -> Answer {
    let years = years(values, dates)?;
    if rate <= -1.0 {
        return Err("#NUM!");
    }
    let mut sum = 0.0;
    for (v, t) in values.iter().zip(&years) {
        sum += v / (1.0 + rate).powf(*t);
    }
    finite(sum)
}

/// XIRR: the rate at which XNPV of `values` on `dates` is 0. Excel starts Newton's method at
/// `guess` (10% by default), stops once a step is smaller than 0.000001 percent and gives up
/// after 100 steps. When Newton's method does not get there, this looks for the root nearest
/// the guess instead.
pub fn xirr(values: &[f64], dates: &[f64], guess: Option<f64>) -> Answer {
    let years = years(values, dates)?;
    let guess = guess.unwrap_or(0.1);
    if !has_both_signs(values) || guess <= -1.0 {
        return Err("#NUM!");
    }
    let value = |rate: f64| {
        let (mut sum, mut slope) = (0.0, 0.0);
        for (v, t) in values.iter().zip(&years) {
            let discounted = v / (1.0 + rate).powf(*t);
            sum += discounted;
            slope -= t * discounted / (1.0 + rate);
        }
        (sum, slope)
    };
    solve(value, guess, 100, 1e-8)
}

/// How many 365-day years after the first date each payment falls, for XNPV and XIRR.
fn years(values: &[f64], dates: &[f64]) -> Result<Vec<f64>, &'static str> {
    if values.is_empty() || values.len() != dates.len() {
        return Err("#NUM!");
    }
    // Excel's last date is 31 December 9999.
    if dates.iter().any(|d| !(0.0..2_958_466.0).contains(d)) {
        return Err("#VALUE!");
    }
    let first = dates[0].trunc();
    let mut years = Vec::with_capacity(dates.len());
    for d in dates {
        let days = d.trunc() - first;
        if days < 0.0 {
            return Err("#NUM!");
        }
        years.push(days / 365.0);
    }
    Ok(years)
}

/// Whether the cash flows have money both going out and coming in, which IRR and XIRR need.
fn has_both_signs(values: &[f64]) -> bool {
    values.iter().any(|&v| v > 0.0) && values.iter().any(|&v| v < 0.0)
}

/// The rate above -100% where `value` (which gives the value and its slope) is 0. Newton's
/// method from `guess` first, as Excel does; if it fails, the nearest root on either side of
/// the guess.
fn solve(value: impl Fn(f64) -> (f64, f64), guess: f64, steps: usize, tolerance: f64) -> Answer {
    if let Some(rate) = newton(&value, guess, steps, tolerance) {
        return Ok(rate);
    }
    nearest_root(|rate| value(rate).0, guess).ok_or("#NUM!")
}

/// Newton's method from `guess`, done once a step moves less than `tolerance`. `None` after
/// `steps` steps, or when a step lands at or below -100%, where the rate means nothing.
fn newton(value: impl Fn(f64) -> (f64, f64), guess: f64, steps: usize, tolerance: f64) -> Option<f64> {
    let mut rate = guess;
    for _ in 0..steps {
        let (y, slope) = value(rate);
        let next = rate - y / slope;
        if !next.is_finite() || next <= -1.0 {
            return None;
        }
        if (next - rate).abs() < tolerance {
            return Some(next);
        }
        rate = next;
    }
    None
}

/// The root of `value` nearest `guess`: walks out from the guess in both directions, in steps
/// of `ln(1 + rate)` that grow by a tenth each time, until the sign changes, then halves the
/// gap until it can't.
fn nearest_root(value: impl Fn(f64) -> f64, guess: f64) -> Option<f64> {
    let at = |t: f64| value(t.exp_m1());
    let start = guess.ln_1p();
    let y = at(start);
    if y == 0.0 {
        return Some(guess);
    }
    if !y.is_finite() {
        return None;
    }
    // Each side: the last point tried and its value, while it stays finite and in range.
    let mut up = Some((start, y));
    let mut down = Some((start, y));
    let mut step = 0.01;
    while up.is_some() || down.is_some() {
        for (side, sign) in [(&mut up, 1.0), (&mut down, -1.0)] {
            let Some((t0, y0)) = *side else { continue };
            let t1 = t0 + sign * step;
            let y1 = at(t1);
            if !y1.is_finite() || t1.abs() > 50.0 {
                *side = None;
            } else if y1 == 0.0 {
                return Some(t1.exp_m1());
            } else if (y1 < 0.0) != (y0 < 0.0) {
                return Some(bisect(at, t0, y0, t1).exp_m1());
            } else {
                *side = Some((t1, y1));
            }
        }
        step *= 1.1;
    }
    None
}

/// Halves `[a, b]`, where `f` changes sign and `f(a)` is `fa`, until no number lies between.
fn bisect(f: impl Fn(f64) -> f64, mut a: f64, mut fa: f64, mut b: f64) -> f64 {
    for _ in 0..200 {
        let mid = 0.5 * (a + b);
        if mid == a || mid == b {
            break;
        }
        let y = f(mid);
        if y == 0.0 {
            return mid;
        }
        if (y < 0.0) == (fa < 0.0) {
            (a, fa) = (mid, y);
        } else {
            b = mid;
        }
    }
    0.5 * (a + b)
}

/// PMT: the payment each period that pays off `pv` and leaves `fv` after `nper` periods.
pub fn pmt(rate: f64, nper: f64, pv: f64, fv: f64, typ: f64) -> Answer {
    if nper == 0.0 {
        return Err("#NUM!");
    }
    let (grown, annuity) = growth(rate, nper);
    let per_payment = (1.0 + rate * due(typ)) * annuity;
    if per_payment == 0.0 {
        return Err("#DIV/0!");
    }
    finite(-(pv * grown + fv) / per_payment)
}

/// PV: what `nper` payments of `pmt`, and `fv` at the end, are worth today.
pub fn pv(rate: f64, nper: f64, pmt: f64, fv: f64, typ: f64) -> Answer {
    let (grown, annuity) = growth(rate, nper);
    if grown == 0.0 {
        return Err("#DIV/0!");
    }
    finite(-(fv + pmt * (1.0 + rate * due(typ)) * annuity) / grown)
}

/// FV: what `pv` and `nper` payments of `pmt` come to after `nper` periods.
pub fn fv(rate: f64, nper: f64, pmt: f64, pv: f64, typ: f64) -> Answer {
    let (grown, annuity) = growth(rate, nper);
    finite(-(pv * grown + pmt * (1.0 + rate * due(typ)) * annuity))
}

/// NPER: how many payments of `pmt` turn `pv` into `fv`. #NUM! when no number of periods
/// does, such as when the payment doesn't cover the interest.
pub fn nper(rate: f64, pmt: f64, pv: f64, fv: f64, typ: f64) -> Answer {
    if rate == 0.0 {
        if pmt == 0.0 {
            return Err("#NUM!");
        }
        return finite(-(pv + fv) / pmt);
    }
    if rate <= -1.0 {
        return Err("#NUM!");
    }
    // From the equation in the module comment: (1 + rate)^nper = (payment - fv * rate) /
    // (payment + pv * rate), where payment is what one period's payment is worth at its end.
    let payment = pmt * (1.0 + rate * due(typ));
    let ratio = (payment - fv * rate) / (payment + pv * rate);
    if ratio <= 0.0 || !ratio.is_finite() {
        return Err("#NUM!");
    }
    finite(ratio.ln() / rate.ln_1p())
}

/// RATE: the rate per period at which `nper` payments of `pmt` turn `pv` into `fv`. Excel uses
/// Newton's method from `guess` (10% by default) and gives #NUM! unless successive rates come
/// within 0.0000001 of each other in 20 steps.
pub fn rate(nper: f64, pmt: f64, pv: f64, fv: f64, typ: f64, guess: Option<f64>) -> Answer {
    if nper <= 0.0 {
        return Err("#NUM!");
    }
    let t = due(typ);
    let mut rate = guess.unwrap_or(0.1);
    for _ in 0..20 {
        let (y, slope) = if rate == 0.0 {
            (pv + pmt * nper + fv, pv * nper + pmt * (t * nper + nper * (nper - 1.0) / 2.0))
        } else {
            let (grown, annuity) = growth(rate, nper);
            let y = pv * grown + pmt * (1.0 + rate * t) * annuity + fv;
            // The derivative of each term of the equation in the module comment.
            let grown_slope = nper * grown / (1.0 + rate);
            let annuity_slope = (grown_slope - annuity) / rate;
            let slope = pv * grown_slope + pmt * (t * annuity + (1.0 + rate * t) * annuity_slope);
            (y, slope)
        };
        let next = rate - y / slope;
        if !next.is_finite() {
            return Err("#NUM!");
        }
        if (next - rate).abs() < 1e-7 {
            return Ok(next);
        }
        rate = next;
    }
    Err("#NUM!")
}

/// IPMT: the interest part of payment `per` of PMT's payments. The first payment made at the
/// start of a period has no interest in it.
pub fn ipmt(rate: f64, per: f64, nper: f64, pv: f64, fv: f64, typ: f64) -> Answer {
    interest(rate, per, nper, pv, fv, typ).map(|(interest, _)| interest)
}

/// PPMT: the part of payment `per` of PMT's payments that pays off the loan.
pub fn ppmt(rate: f64, per: f64, nper: f64, pv: f64, fv: f64, typ: f64) -> Answer {
    interest(rate, per, nper, pv, fv, typ).and_then(|(interest, payment)| finite(payment - interest))
}

/// Payment `per`'s interest, and the whole payment. The interest is the rate on what is still
/// owed when the period's interest is due: the balance after `per - 1` payments, or after
/// `per - 2` payments and before payment `per - 1` when payments come at the start.
fn interest(rate: f64, per: f64, nper: f64, pv: f64, fv: f64, typ: f64) -> Result<(f64, f64), &'static str> {
    if per < 1.0 || per > nper {
        return Err("#NUM!");
    }
    let payment = pmt(rate, nper, pv, fv, typ)?;
    // FV of the payments so far is what is still owed, as a negative number.
    let owed = if due(typ) == 1.0 {
        if per == 1.0 {
            return Ok((0.0, payment));
        }
        self::fv(rate, per - 2.0, payment, pv, 1.0)? - payment
    } else {
        self::fv(rate, per - 1.0, payment, pv, 0.0)?
    };
    Ok((finite(owed * rate)?, payment))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `got` is `want` to within `within`.
    fn near(got: Answer, want: f64, within: f64) {
        let got = got.unwrap_or_else(|e| panic!("wanted {want}, got {e}"));
        assert!((got - want).abs() <= within, "wanted {want}, got {got}");
    }

    /// `got` shows as `want` with two decimal places, as Microsoft's examples show money.
    fn cents(got: Answer, want: f64) {
        near(got, want, 0.005);
    }

    // From Microsoft's "NPV function" article.
    #[test]
    fn npv_examples() {
        cents(npv(0.1, &[-10000.0, 3000.0, 4200.0, 6800.0]), 1188.44);
        let returns = [8000.0, 9200.0, 10000.0, 12000.0, 14500.0];
        cents(npv(0.08, &returns).map(|v| v - 40000.0), 1922.06);
        let with_loss = [8000.0, 9200.0, 10000.0, 12000.0, 14500.0, -9000.0];
        cents(npv(0.08, &with_loss).map(|v| v - 40000.0), -3749.47);
    }

    #[test]
    fn npv_errors_and_zero_rate() {
        assert_eq!(npv(-1.0, &[100.0]), Err("#DIV/0!"));
        near(npv(0.0, &[100.0, 200.0, -50.0]), 250.0, 1e-12);
    }

    // From Microsoft's "IRR function" article.
    #[test]
    fn irr_examples() {
        let flows = [-70000.0, 12000.0, 15000.0, 18000.0, 21000.0, 26000.0];
        near(irr(&flows[..5], None), -0.021, 0.0005);
        near(irr(&flows, None), 0.087, 0.0005);
        near(irr(&flows[..3], Some(-0.1)), -0.444, 0.0005);
        // The article's NPV(IRR(A2:A7), A2:A7) is 0 to within the precision of IRR.
        let rate = irr(&flows, None).unwrap();
        let npv_at_irr = flows[0] + npv(rate, &flows[1..]).unwrap();
        assert!(npv_at_irr.abs() < 1e-6, "{npv_at_irr}");
    }

    #[test]
    fn irr_finds_the_root_when_newton_from_the_guess_falls_below_minus_100_percent() {
        // From 10%, Newton's first step lands at -134%; the only rate above -100% is -44.35%.
        near(irr(&[-70000.0, 12000.0, 15000.0], None), -0.443506941, 1e-9);
    }

    #[test]
    fn irr_errors() {
        assert_eq!(irr(&[100.0, 200.0], None), Err("#NUM!"));
        assert_eq!(irr(&[-100.0, -200.0], None), Err("#NUM!"));
        assert_eq!(irr(&[], None), Err("#NUM!"));
        assert_eq!(irr(&[-100.0, 110.0], Some(-1.0)), Err("#NUM!"));
        near(irr(&[-100.0, 110.0], None), 0.1, 1e-12);
        near(irr(&[-100.0, 100.0], None), 0.0, 1e-12);
    }

    // Excel's serial numbers for the dates in the XNPV and XIRR articles: 1 January 2008,
    // 1 March 2008, 30 October 2008, 15 February 2009 and 1 April 2009.
    const DATES: [f64; 5] = [39448.0, 39508.0, 39751.0, 39859.0, 39904.0];
    const FLOWS: [f64; 5] = [-10000.0, 2750.0, 4250.0, 3250.0, 2750.0];

    // From Microsoft's "XNPV function" article.
    #[test]
    fn xnpv_example() {
        cents(xnpv(0.09, &FLOWS, &DATES), 2086.65);
        // A time of day doesn't count.
        let timed = DATES.map(|d| d + 0.75);
        assert_eq!(xnpv(0.09, &FLOWS, &timed), xnpv(0.09, &FLOWS, &DATES));
    }

    #[test]
    fn xnpv_errors() {
        assert_eq!(xnpv(0.09, &FLOWS, &DATES[..4]), Err("#NUM!"));
        assert_eq!(xnpv(0.09, &[], &[]), Err("#NUM!"));
        assert_eq!(xnpv(0.09, &[-1.0, 2.0], &[39448.0, 39447.0]), Err("#NUM!"));
        assert_eq!(xnpv(-1.0, &FLOWS, &DATES), Err("#NUM!"));
        assert_eq!(xnpv(0.09, &[-1.0, 2.0], &[39448.0, -1.0]), Err("#VALUE!"));
        near(xnpv(0.0, &FLOWS, &DATES), 3000.0, 1e-9);
    }

    // From Microsoft's "XIRR function" article, which gives the rate as 0.373362535. The exact
    // root is 0.3733625335; the article's last digit is within XIRR's stated accuracy of
    // 0.000001 percent.
    #[test]
    fn xirr_example() {
        near(xirr(&FLOWS, &DATES, Some(0.1)), 0.373362535, 1e-8);
        near(xirr(&FLOWS, &DATES, None), 0.3733625335, 1e-10);
        let rate = xirr(&FLOWS, &DATES, None).unwrap();
        assert!(xnpv(rate, &FLOWS, &DATES).unwrap().abs() < 1e-6);
    }

    #[test]
    fn xirr_errors() {
        assert_eq!(xirr(&[1.0, 2.0], &[39448.0, 39508.0], None), Err("#NUM!"));
        assert_eq!(xirr(&FLOWS, &DATES[..3], None), Err("#NUM!"));
        assert_eq!(xirr(&[-1.0, 2.0], &[39448.0, 39447.0], None), Err("#NUM!"));
        assert_eq!(xirr(&FLOWS, &DATES, Some(-1.0)), Err("#NUM!"));
    }

    // From Microsoft's "PMT function" article.
    #[test]
    fn pmt_examples() {
        cents(pmt(0.08 / 12.0, 10.0, 10000.0, 0.0, 0.0), -1037.03);
        cents(pmt(0.08 / 12.0, 10.0, 10000.0, 0.0, 1.0), -1030.16);
        cents(pmt(0.06 / 12.0, 18.0 * 12.0, 0.0, 50000.0, 0.0), -129.08);
    }

    #[test]
    fn pmt_zero_rate_and_errors() {
        near(pmt(0.0, 10.0, 1000.0, 0.0, 0.0), -100.0, 1e-12);
        near(pmt(0.0, 10.0, 1000.0, 500.0, 1.0), -150.0, 1e-12);
        assert_eq!(pmt(0.1, 0.0, 1000.0, 0.0, 0.0), Err("#NUM!"));
        // Any type other than 0 means payments at the start.
        assert_eq!(pmt(0.01, 12.0, 1000.0, 0.0, 2.0), pmt(0.01, 12.0, 1000.0, 0.0, 1.0));
    }

    // From Microsoft's "PV function" article.
    #[test]
    fn pv_example() {
        cents(pv(0.08 / 12.0, 12.0 * 20.0, 500.0, 0.0, 0.0), -59777.15);
    }

    #[test]
    fn pv_zero_rate() {
        near(pv(0.0, 12.0, -100.0, -1000.0, 0.0), 2200.0, 1e-12);
    }

    // From Microsoft's "FV function" article.
    #[test]
    fn fv_examples() {
        cents(fv(0.06 / 12.0, 10.0, -200.0, -500.0, 1.0), 2581.40);
        cents(fv(0.12 / 12.0, 12.0, -1000.0, 0.0, 0.0), 12682.50);
        cents(fv(0.11 / 12.0, 35.0, -2000.0, 0.0, 1.0), 82846.25);
        cents(fv(0.06 / 12.0, 12.0, -100.0, -1000.0, 1.0), 2301.40);
    }

    #[test]
    fn fv_zero_rate() {
        near(fv(0.0, 12.0, -100.0, -1000.0, 1.0), 2200.0, 1e-12);
    }

    // From Microsoft's "NPER function" article.
    #[test]
    fn nper_examples() {
        near(nper(0.12 / 12.0, -100.0, -1000.0, 10000.0, 1.0), 59.6738657, 1e-7);
        near(nper(0.12 / 12.0, -100.0, -1000.0, 10000.0, 0.0), 60.0821229, 1e-7);
        near(nper(0.12 / 12.0, -100.0, -1000.0, 0.0, 0.0), -9.57859404, 1e-8);
    }

    #[test]
    fn nper_zero_rate_and_errors() {
        near(nper(0.0, -100.0, 1000.0, 0.0, 0.0), 10.0, 1e-12);
        assert_eq!(nper(0.0, 0.0, 1000.0, 0.0, 0.0), Err("#NUM!"));
        // 50 a period never pays off 1000 at 10%: the interest alone is 100.
        assert_eq!(nper(0.1, -50.0, 1000.0, 0.0, 0.0), Err("#NUM!"));
        assert_eq!(nper(0.1, 0.0, 1000.0, 0.0, 0.0), Err("#NUM!"));
    }

    // From Microsoft's "RATE function" article: 1% a month (0.77% to two places) and 9.24% a
    // year.
    #[test]
    fn rate_example() {
        let monthly = rate(4.0 * 12.0, -200.0, 8000.0, 0.0, 0.0, None).unwrap();
        near(Ok(monthly), 0.0077, 0.00005);
        near(Ok(monthly * 12.0), 0.0924, 0.00005);
        // The rate it finds makes PMT give the payment back.
        near(pmt(monthly, 48.0, 8000.0, 0.0, 0.0), -200.0, 1e-9);
    }

    #[test]
    fn rate_zero_and_errors() {
        near(rate(10.0, -100.0, 1000.0, 0.0, 0.0, None), 0.0, 1e-9);
        let at_start = rate(12.0, -100.0, 1000.0, 0.0, 1.0, None).unwrap();
        near(pmt(at_start, 12.0, 1000.0, 0.0, 1.0), -100.0, 1e-9);
        // Payments and the loan both coming in: no rate makes them balance.
        assert_eq!(rate(10.0, 100.0, 1000.0, 0.0, 0.0, None), Err("#NUM!"));
        assert_eq!(rate(0.0, -100.0, 1000.0, 0.0, 0.0, None), Err("#NUM!"));
    }

    // From Microsoft's "IPMT function" article.
    #[test]
    fn ipmt_examples() {
        cents(ipmt(0.1 / 12.0, 1.0, 3.0 * 12.0, 8000.0, 0.0, 0.0), -66.67);
        cents(ipmt(0.1, 3.0, 3.0, 8000.0, 0.0, 0.0), -292.45);
    }

    #[test]
    fn ipmt_at_the_start_zero_rate_and_errors() {
        assert_eq!(ipmt(0.1, 1.0, 3.0, 8000.0, 0.0, 1.0), Ok(0.0));
        // Paying at the start, the second payment's interest is on the loan less the first.
        let payment = pmt(0.1, 3.0, 8000.0, 0.0, 1.0).unwrap();
        near(ipmt(0.1, 2.0, 3.0, 8000.0, 0.0, 1.0), -(8000.0 + payment) * 0.1, 1e-9);
        assert_eq!(ipmt(0.0, 2.0, 3.0, 8000.0, 0.0, 0.0), Ok(0.0));
        assert_eq!(ipmt(0.1, 0.0, 3.0, 8000.0, 0.0, 0.0), Err("#NUM!"));
        assert_eq!(ipmt(0.1, 4.0, 3.0, 8000.0, 0.0, 0.0), Err("#NUM!"));
    }

    // From Microsoft's "PPMT function" article.
    #[test]
    fn ppmt_examples() {
        cents(ppmt(0.1 / 12.0, 1.0, 2.0 * 12.0, 2000.0, 0.0, 0.0), -75.62);
        cents(ppmt(0.08, 10.0, 10.0, 200000.0, 0.0, 0.0), -27598.05);
    }

    #[test]
    fn ppmt_zero_rate_and_errors() {
        near(ppmt(0.0, 3.0, 10.0, 1000.0, 0.0, 0.0), -100.0, 1e-12);
        // Principal parts add up to the loan.
        let paid: f64 = (1..=10).map(|p| ppmt(0.05, p as f64, 10.0, 1000.0, 0.0, 1.0).unwrap()).sum();
        near(Ok(paid), -1000.0, 1e-9);
        assert_eq!(ppmt(0.1, 11.0, 10.0, 1000.0, 0.0, 0.0), Err("#NUM!"));
    }
}
