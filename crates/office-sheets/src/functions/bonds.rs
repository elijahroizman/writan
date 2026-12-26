//! Securities, coupons and depreciation: the financial functions `finance.rs` doesn't have.
//!
//! A coupon period is measured by the basis: 0 counts 30 days a month and 360 a year (US), 1 the
//! days there are, 2 those over a 360-day year, 3 over a 365-day year, and 4 is 0 as Europe has it.

use crate::dates::{from_serial, to_serial, DateSystem, DateTime};

type Answer = Result<f64, &'static str>;

fn finite(x: f64) -> Answer {
    if x.is_finite() {
        Ok(x)
    } else {
        Err("#NUM!")
    }
}

fn check(ok: bool) -> Result<(), &'static str> {
    if ok {
        Ok(())
    } else {
        Err("#NUM!")
    }
}

fn leap(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn month_days(year: i32, month: u32) -> u32 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if leap(year) => 29,
        2 => 28,
        _ => 31,
    }
}

/// A day, ordered by its serial number.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
pub(crate) struct Day {
    serial: f64,
    y: i32,
    m: u32,
    d: u32,
}

impl Day {
    pub fn new(serial: f64, system: DateSystem) -> Result<Day, &'static str> {
        let serial = serial.trunc();
        let t = from_serial(serial, system).filter(|t| t.year <= 9999).ok_or("#NUM!")?;
        Ok(Day { serial, y: t.year, m: t.month, d: t.day })
    }

    fn month_end(self) -> bool {
        self.d == month_days(self.y, self.m)
    }

    fn february_end(self) -> bool {
        self.m == 2 && self.month_end()
    }

    /// The same day `months` later, or the month's last when it has no such day or `end` asks.
    fn months(self, months: i32, end: bool, system: DateSystem) -> Day {
        let at = self.y * 12 + self.m as i32 - 1 + months;
        let (y, m) = (at.div_euclid(12), at.rem_euclid(12) as u32 + 1);
        let last = month_days(y, m);
        let d = if end { last } else { self.d.min(last) };
        Day { serial: to_serial(DateTime::date(y, m, d), system), y, m, d }
    }
}

/// The days between two dates by the US 30/360 rule. `both` counts the end of February as the
/// 30th at the later date too, and a 31st there whatever the first date is.
fn days_us(a: Day, b: Day, both: bool) -> f64 {
    let (mut d1, mut d2) = (a.d, b.d);
    if b.february_end() && (a.february_end() || both) {
        d2 = 30;
    }
    if d2 == 31 && (d1 >= 30 || both) {
        d2 = 30;
    }
    if d1 == 31 || a.february_end() {
        d1 = 30;
    }
    days_30(a, b, d1, d2)
}

fn days_30(a: Day, b: Day, d1: u32, d2: u32) -> f64 {
    f64::from((b.y - a.y) * 360 + (b.m as i32 - a.m as i32) * 30 + d2 as i32 - d1 as i32)
}

/// DAYS360, whose US rule leaves February's end as it is.
pub(crate) fn days_360(from: f64, to: f64, european: bool, system: DateSystem) -> Answer {
    let (a, b) = (Day::new(from, system)?, Day::new(to, system)?);
    if european {
        return Ok(days_30(a, b, a.d.min(30), b.d.min(30)));
    }
    let d1 = if a.month_end() { 30 } else { a.d };
    if b.d == 31 && d1 < 30 {
        // The first of the next month.
        return Ok(days_30(a, b, d1, 31));
    }
    Ok(days_30(a, b, d1, b.d.min(30)))
}

/// How a security counts days, and how often it pays.
#[derive(Clone, Copy)]
pub(crate) struct Terms {
    /// How many times a year it pays: 1, 2 or 4.
    frequency: f64,
    basis: i32,
    system: DateSystem,
}

impl Terms {
    pub fn new(frequency: f64, basis: f64, system: DateSystem) -> Result<Terms, &'static str> {
        let (frequency, basis) = (frequency.trunc(), basis.trunc());
        check(matches!(frequency, 1.0 | 2.0 | 4.0) && (0.0..=4.0).contains(&basis))?;
        Ok(Terms { frequency, basis: basis as i32, system })
    }

    pub fn day(&self, serial: f64) -> Result<Day, &'static str> {
        Day::new(serial, self.system)
    }

    fn between(&self, a: Day, b: Day) -> f64 {
        match self.basis {
            0 => days_us(a, b, false),
            4 => days_30(a, b, a.d.min(30), b.d.min(30)),
            _ => b.serial - a.serial,
        }
    }

    /// The days in the coupon period from `a` to `b`.
    fn period(&self, a: Day, b: Day) -> f64 {
        match self.basis {
            1 => b.serial - a.serial,
            3 => 365.0 / self.frequency,
            _ => 360.0 / self.frequency,
        }
    }

    /// The day `periods` coupon periods from `anchor`, which is on the last of its month whenever
    /// the anchor is.
    fn coupon(&self, anchor: Day, periods: i32) -> Day {
        anchor.months(periods * (12.0 / self.frequency) as i32, anchor.month_end(), self.system)
    }

    /// How many coupon periods before (or, when negative, after) `anchor` the last coupon day that
    /// isn't after `day` is.
    fn back(&self, anchor: Day, day: Day) -> i32 {
        let months = (anchor.y - day.y) * 12 + anchor.m as i32 - day.m as i32;
        let mut n = months.div_euclid((12.0 / self.frequency) as i32) - 1;
        while self.coupon(anchor, -n) > day {
            n += 1;
        }
        n
    }

    /// How many coupon periods, whole and in part, there are from `from` to `to`, on the coupon
    /// days `anchor` is one of: each part as a share of its own period.
    fn periods(&self, from: Day, to: Day, anchor: Day) -> f64 {
        if from >= to {
            return 0.0;
        }
        let (first, last) = (self.back(anchor, from), self.back(anchor, to));
        let mut sum = 0.0;
        for n in (last..=first).rev() {
            let (a, b) = (self.coupon(anchor, -n), self.coupon(anchor, 1 - n));
            let (lo, hi) = (if from > a { from } else { a }, if to < b { to } else { b });
            if lo < hi {
                sum += if lo == a && hi == b { 1.0 } else { self.between(lo, hi) / self.period(a, b) };
            }
        }
        sum
    }
}

/// Where a settlement date falls among a security's coupons.
pub(crate) struct Coupons {
    pub previous: f64,
    pub next: f64,
    pub count: f64,
    /// The days from the previous coupon to settlement, in the period, and from settlement to the next.
    pub before: f64,
    pub days: f64,
    pub after: f64,
}

pub(crate) fn coupons(settlement: f64, maturity: f64, t: &Terms) -> Result<Coupons, &'static str> {
    let (settlement, maturity) = (t.day(settlement)?, t.day(maturity)?);
    check(settlement < maturity)?;
    let n = t.back(maturity, settlement);
    let (previous, next) = (t.coupon(maturity, -n), t.coupon(maturity, 1 - n));
    let before = t.between(previous, settlement);
    let after = if t.basis == 0 { days_us(previous, next, true) - before } else { t.between(settlement, next) };
    Ok(Coupons { previous: previous.serial, next: next.serial, count: f64::from(n), before, days: t.period(previous, next), after })
}

/// The yield at which `price` comes to `wanted`: it falls as the yield rises.
fn yield_of(wanted: f64, frequency: f64, price: impl Fn(f64) -> f64) -> Answer {
    let (mut lo, mut hi) = (-frequency + 1e-10, 1.0);
    while price(hi) > wanted {
        lo = hi;
        hi *= 2.0;
        check(hi < 1e12)?;
    }
    // Newton's method would be quicker, but this can't miss.
    for _ in 0..200 {
        let mid = lo + (hi - lo) / 2.0;
        if mid <= lo || mid >= hi {
            break;
        }
        if price(mid) > wanted {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    finite(lo + (hi - lo) / 2.0)
}

pub(crate) fn price(settlement: f64, maturity: f64, rate: f64, yld: f64, redemption: f64, t: &Terms) -> Answer {
    check(rate >= 0.0 && yld >= 0.0 && redemption > 0.0)?;
    let c = coupons(settlement, maturity, t)?;
    finite(price_of(&c, rate, yld, redemption, t.frequency))
}

fn price_of(c: &Coupons, rate: f64, yld: f64, redemption: f64, frequency: f64) -> f64 {
    let coupon = 100.0 * rate / frequency;
    let accrued = coupon * c.before / c.days;
    let left = (c.days - c.before) / c.days;
    if c.count == 1.0 {
        return (redemption + coupon) / (1.0 + left * yld / frequency) - accrued;
    }
    let grow = 1.0 + yld / frequency;
    let paid: f64 = (0..c.count as i32).map(|k| coupon / grow.powf(f64::from(k) + left)).sum();
    redemption / grow.powf(c.count - 1.0 + left) + paid - accrued
}

pub(crate) fn yield_(settlement: f64, maturity: f64, rate: f64, pr: f64, redemption: f64, t: &Terms) -> Answer {
    check(rate >= 0.0 && pr > 0.0 && redemption > 0.0)?;
    let c = coupons(settlement, maturity, t)?;
    if c.count == 1.0 {
        let coupon = 100.0 * rate / t.frequency;
        let paid = pr + c.before / c.days * coupon;
        return finite((redemption + coupon - paid) / paid * t.frequency * c.days / (c.days - c.before));
    }
    yield_of(pr, t.frequency, |y| price_of(&c, rate, y, redemption, t.frequency))
}

pub(crate) fn duration(settlement: f64, maturity: f64, coupon: f64, yld: f64, t: &Terms) -> Answer {
    check(coupon >= 0.0 && yld >= 0.0)?;
    let c = coupons(settlement, maturity, t)?;
    let left = (c.days - c.before) / c.days;
    let grow = 1.0 + yld / t.frequency;
    let end = left + c.count - 1.0;
    let (mut weighted, mut total) = (end * 100.0 / grow.powf(end), 100.0 / grow.powf(end));
    for k in 0..c.count as i32 {
        let at = f64::from(k) + left;
        let paid = 100.0 * coupon / t.frequency / grow.powf(at);
        weighted += paid * at;
        total += paid;
    }
    finite(weighted / total / t.frequency)
}

pub(crate) fn accrued(issue: f64, first: f64, settlement: f64, rate: f64, par: f64, t: &Terms, from_issue: bool) -> Answer {
    let (issue, first, settlement) = (t.day(issue)?, t.day(first)?, t.day(settlement)?);
    check(rate > 0.0 && par > 0.0 && issue < settlement)?;
    let from = if from_issue || settlement <= first { issue } else { first };
    finite(par * rate / t.frequency * t.periods(from, settlement, first))
}

/// A security whose first period is short or long.
pub(crate) struct OddFirst {
    /// Periods from settlement to the first coupon, from issue to it, and from issue to settlement.
    to_first: f64,
    first: f64,
    accrued: f64,
    /// Coupons after the first.
    more: i32,
}

pub(crate) fn odd_first(settlement: f64, maturity: f64, issue: f64, first: f64, t: &Terms) -> Result<OddFirst, &'static str> {
    let (settlement, maturity, issue, first) = (t.day(settlement)?, t.day(maturity)?, t.day(issue)?, t.day(first)?);
    check(maturity > first && first > settlement && settlement > issue)?;
    let more = t.back(maturity, first);
    // The first coupon has to be one of the days the maturity sets.
    check(t.coupon(maturity, -more) == first)?;
    let accrued = t.periods(issue, settlement, first);
    // What's left of the period settlement is in is the rest of it, whatever the basis.
    let n = t.back(first, settlement);
    let (a, b) = (t.coupon(first, -n), t.coupon(first, 1 - n));
    let to_first = f64::from(n - 1) + 1.0 - t.between(a, settlement) / t.period(a, b);
    Ok(OddFirst { to_first, first: t.periods(issue, first, first), accrued, more })
}

impl OddFirst {
    fn at(&self, rate: f64, yld: f64, redemption: f64, frequency: f64) -> f64 {
        let coupon = 100.0 * rate / frequency;
        let grow = 1.0 + yld / frequency;
        let later: f64 = (1..=self.more).map(|k| coupon / grow.powf(self.to_first + f64::from(k))).sum();
        redemption / grow.powf(self.to_first + f64::from(self.more)) + coupon * self.first / grow.powf(self.to_first) + later
            - coupon * self.accrued
    }

    pub fn price(&self, rate: f64, yld: f64, redemption: f64, t: &Terms) -> Answer {
        check(rate >= 0.0 && yld >= 0.0 && redemption > 0.0)?;
        finite(self.at(rate, yld, redemption, t.frequency))
    }

    pub fn yield_(&self, rate: f64, pr: f64, redemption: f64, t: &Terms) -> Answer {
        check(rate >= 0.0 && pr > 0.0 && redemption > 0.0)?;
        yield_of(pr, t.frequency, |y| self.at(rate, y, redemption, t.frequency))
    }
}

/// A security whose last period is short or long: the periods from the last coupon to maturity,
/// to settlement, and from there to maturity.
fn odd_last(settlement: f64, maturity: f64, last: f64, t: &Terms) -> Result<(f64, f64, f64), &'static str> {
    let (settlement, maturity, last) = (t.day(settlement)?, t.day(maturity)?, t.day(last)?);
    check(maturity > settlement && settlement > last)?;
    Ok((t.periods(last, maturity, last), t.periods(last, settlement, last), t.periods(settlement, maturity, last)))
}

pub(crate) fn odd_last_price(settlement: f64, maturity: f64, last: f64, rate: f64, yld: f64, redemption: f64, t: &Terms) -> Answer {
    check(rate >= 0.0 && yld >= 0.0 && redemption > 0.0)?;
    let (all, before, after) = odd_last(settlement, maturity, last, t)?;
    let coupon = 100.0 * rate / t.frequency;
    finite((redemption + all * coupon) / (after * yld / t.frequency + 1.0) - before * coupon)
}

pub(crate) fn odd_last_yield(settlement: f64, maturity: f64, last: f64, rate: f64, pr: f64, redemption: f64, t: &Terms) -> Answer {
    check(rate >= 0.0 && pr > 0.0 && redemption > 0.0)?;
    let (all, before, after) = odd_last(settlement, maturity, last, t)?;
    let coupon = 100.0 * rate / t.frequency;
    let paid = pr + before * coupon;
    finite((redemption + all * coupon - paid) / paid * t.frequency / after)
}

/// The days to a Treasury bill's maturity, at most a year.
pub(crate) fn bill_days(settlement: f64, maturity: f64, system: DateSystem) -> Answer {
    let (a, b) = (Day::new(settlement, system)?, Day::new(maturity, system)?);
    check(a < b && b <= a.months(12, false, system))?;
    Ok(b.serial - a.serial)
}

pub(crate) fn bill_equivalent(days: f64, discount: f64) -> Answer {
    check(discount > 0.0)?;
    if days <= 182.0 {
        return finite(365.0 * discount / (360.0 - discount * days));
    }
    let price = 1.0 - discount * days / 360.0;
    let part = days / if days == 366.0 { 366.0 } else { 365.0 };
    finite(2.0 * ((part * part - (2.0 * part - 1.0) * (1.0 - 1.0 / price)).sqrt() - part) / (2.0 * part - 1.0))
}

// ---- depreciation ----

pub(crate) fn db(cost: f64, salvage: f64, life: f64, period: f64, month: f64) -> Answer {
    let (life, period, month) = (life.trunc(), period.trunc(), month.trunc());
    check(cost >= 0.0 && salvage >= 0.0 && life > 0.0 && period >= 1.0 && (1.0..=12.0).contains(&month))?;
    check(period <= life + f64::from(u8::from(month < 12.0)) && life <= 1e6)?;
    if cost == 0.0 {
        return Ok(0.0);
    }
    let rate = crate::eval::round(1.0 - (salvage / cost).powf(1.0 / life), 3);
    let mut taken = cost * rate * month / 12.0;
    if period == 1.0 {
        return Ok(taken);
    }
    let mut now = taken;
    for _ in 2..=(period.min(life) as i64) {
        now = (cost - taken) * rate;
        taken += now;
    }
    if period > life {
        now = (cost - taken) * rate * (12.0 - month) / 12.0;
    }
    Ok(now)
}

pub(crate) fn ddb(cost: f64, salvage: f64, life: f64, period: f64, factor: f64) -> f64 {
    let rate = factor / life;
    let (old, new) = if rate >= 1.0 {
        (if period == 1.0 { cost } else { 0.0 }, if period == 0.0 { cost } else { 0.0 })
    } else {
        (cost * (1.0 - rate).powf(period - 1.0), cost * (1.0 - rate).powf(period))
    };
    (if new < salvage { old - salvage } else { old - new }).max(0.0)
}

/// Declining balance from the start for `period` periods, going over to a straight line over
/// `left` periods once that takes more.
fn switching(cost: f64, salvage: f64, life: f64, left: f64, period: f64, factor: f64) -> f64 {
    let end = period.ceil();
    let (mut rest, mut line, mut sum) = (cost - salvage, None, 0.0);
    for i in 1..=end as i64 {
        let i = i as f64;
        let term = line.unwrap_or_else(|| {
            let declining = ddb(cost, salvage, life, i, factor);
            let straight = rest / (left - (i - 1.0));
            if straight > declining {
                line = Some(straight);
                straight
            } else {
                rest -= declining;
                declining
            }
        });
        sum += if i == end { term * (period + 1.0 - end) } else { term };
    }
    sum
}

pub(crate) fn vdb(cost: f64, salvage: f64, life: f64, start: f64, end: f64, factor: f64, no_switch: bool) -> Answer {
    check(start >= 0.0 && end >= start && end <= life && cost >= 0.0 && salvage >= 0.0 && factor > 0.0 && life > 0.0 && end <= 1e6)?;
    if salvage > cost {
        return Ok(0.0);
    }
    let (from, to) = (start.floor(), end.ceil());
    if no_switch {
        return Ok((from as i64 + 1..=to as i64)
            .map(|i| {
                let i = i as f64;
                ddb(cost, salvage, life, i, factor) * (end.min(i) - start.max(i - 1.0))
            })
            .sum());
    }
    let mut outside = 0.0;
    if start > from {
        let value = cost - switching(cost, salvage, life, life, from, factor);
        outside += (start - from) * switching(value, salvage, life, life - from, 1.0, factor);
    }
    if end < to {
        let value = cost - switching(cost, salvage, life, life, to - 1.0, factor);
        outside += (to - end) * switching(value, salvage, life, life - (to - 1.0), 1.0, factor);
    }
    let value = cost - switching(cost, salvage, life, life, from, factor);
    finite(switching(value, salvage, life, life - from, to - from, factor) - outside)
}

/// The share of a year from purchase to the end of the first period.
pub(crate) fn amor_linear(cost: f64, first_year: f64, salvage: f64, period: f64, rate: f64) -> Answer {
    let period = period.trunc();
    check(cost > 0.0 && salvage >= 0.0 && salvage <= cost && period >= 0.0 && rate > 0.0)?;
    let each = cost * rate;
    let first = first_year * each;
    let whole = ((cost - salvage - first) / each).trunc();
    Ok(if period == 0.0 {
        first
    } else if period <= whole {
        each
    } else if period == whole + 1.0 {
        cost - salvage - each * whole - first
    } else {
        0.0
    })
}

pub(crate) fn amor_declining(cost: f64, first_year: f64, salvage: f64, period: f64, rate: f64) -> Answer {
    let period = period.trunc();
    check(cost > 0.0 && salvage >= 0.0 && salvage <= cost && period >= 0.0 && rate > 0.0)?;
    let life = 1.0 / rate;
    let rate = rate
        * match life {
            l if (3.0..=4.0).contains(&l) => 1.5,
            l if (5.0..=6.0).contains(&l) => 2.0,
            l if l > 6.0 => 2.5,
            _ => return Err("#NUM!"),
        };
    let whole = |n: f64| crate::eval::round(n, 0);
    let mut now = whole(first_year * rate * cost);
    let mut left = cost - now;
    let mut rest = left - salvage;
    for n in 0..period.min(1e5) as i64 {
        now = whole(rate * left);
        rest -= now;
        if rest < 0.0 {
            return Ok(if period as i64 - n <= 2 { whole(left * 0.5) } else { 0.0 });
        }
        left -= now;
    }
    Ok(now)
}
