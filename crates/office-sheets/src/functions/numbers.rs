//! Maths, engineering, dates and finance: functions of a few numbers.

use super::args::{numbers_out, size, Args, Grid};
use super::bonds::{self, Terms};
use super::complex::{self, Complex};
use super::{engineering, special};
use crate::eval::{self, Book, R, V};
use crate::{finance, stats};
use std::collections::HashSet;

type Answer = Result<f64, &'static str>;

fn check(ok: bool) -> Result<(), &'static str> {
    if ok {
        Ok(())
    } else {
        Err("#NUM!")
    }
}

fn flag(b: bool) -> f64 {
    f64::from(u8::from(b))
}

/// `n` over `k`, exact while it fits in a number.
fn combinations(n: f64, k: f64) -> f64 {
    let k = k.min(n - k);
    let mut out = 1.0;
    let mut i = 1.0;
    while i <= k && out < f64::INFINITY {
        out = out * (n - k + i) / i;
        if out < 9e15 {
            out = out.round();
        }
        i += 1.0;
    }
    out
}

pub(super) fn common(name: &str, a: &mut Args<'_, '_, '_>) -> Option<R> {
    let family = [maths, dates, matrices];
    family.into_iter().find_map(|f| f(name, a))
}

#[inline(never)]
pub(super) fn obscure(name: &str, a: &mut Args<'_, '_, '_>) -> Option<R> {
    maths_obscure(name, a).or_else(|| number_bases(name, a)).or_else(|| complex_numbers(name, a)).or_else(|| finance_functions(name, a))
}

fn number(n: Answer) -> Option<R> {
    Some(n.and_then(eval::finite))
}

fn maths(name: &str, a: &mut Args<'_, '_, '_>) -> Option<R> {
    let inverse = |x: f64| if x == 0.0 { Err("#DIV/0!") } else { Ok(1.0 / x) };
    let one: Option<fn(f64) -> f64> = match name {
        "ACOSH" => Some(f64::acosh),
        "ASINH" => Some(f64::asinh),
        "ATANH" => Some(f64::atanh),
        "COSH" => Some(f64::cosh),
        "SINH" => Some(f64::sinh),
        "TANH" => Some(f64::tanh),
        "SEC" => Some(|x| 1.0 / x.cos()),
        "SECH" => Some(|x| 1.0 / x.cosh()),
        "ACOT" => Some(|x| std::f64::consts::FRAC_PI_2 - x.atan()),
        _ => None,
    };
    if let Some(f) = one {
        return number(a.num(0).map(f));
    }
    number((|| {
        Ok(match name {
            "COT" => inverse(a.num(0)?.tan())?,
            "COTH" => inverse(a.num(0)?.tanh())?,
            "CSC" => inverse(a.num(0)?.sin())?,
            "CSCH" => inverse(a.num(0)?.sinh())?,
            "ACOTH" => {
                let x = a.num(0)?;
                check(x.abs() > 1.0)?;
                (1.0 / x).atanh()
            }
            "SQRTPI" => {
                let x = a.num(0)?;
                check(x >= 0.0)?;
                (x * std::f64::consts::PI).sqrt()
            }
            "CEILING.PRECISE" | "ISO.CEILING" | "FLOOR.PRECISE" => {
                let (x, s) = (a.num(0)?, a.num_or(1, 1.0)?.abs());
                if s == 0.0 {
                    return Ok(0.0);
                }
                let q = eval::to_15_digits(x / s);
                eval::to_15_digits(if name == "FLOOR.PRECISE" { q.floor() } else { q.ceil() } * s)
            }
            "COMBIN" | "COMBINA" | "PERMUT" | "PERMUTATIONA" => {
                let (n, k) = (a.num(0)?.trunc(), a.num(1)?.trunc());
                check(n >= 0.0 && k >= 0.0)?;
                match name {
                    "PERMUTATIONA" => n.powf(k),
                    "COMBINA" if n == 0.0 => flag(k == 0.0),
                    "COMBINA" => combinations(n + k - 1.0, k),
                    _ => {
                        check(k <= n)?;
                        if name == "COMBIN" {
                            return Ok(combinations(n, k));
                        }
                        let (mut out, mut i) = (1.0, 0.0);
                        while i < k && out < f64::INFINITY {
                            out *= n - i;
                            i += 1.0;
                        }
                        out
                    }
                }
            }
            "FACTDOUBLE" => {
                let mut n = a.num(0)?.trunc();
                check((-1.0..=300.0).contains(&n))?;
                let mut out = 1.0;
                while n > 1.0 {
                    out *= n;
                    n -= 2.0;
                }
                out
            }
            "MULTINOMIAL" => {
                let (mut sum, mut out) = (0.0, 1.0);
                for n in a.numbers(0)? {
                    let n = n.trunc();
                    check(n >= 0.0)?;
                    sum += n;
                    out *= combinations(sum, n);
                }
                out
            }
            "SERIESSUM" => {
                let (x, n, m) = (a.num(0)?, a.num(1)?, a.num(2)?);
                let mut sum = 0.0;
                for (i, c) in a.values(3)?.iter().enumerate() {
                    let c = match c {
                        V::Num(c) => *c,
                        V::Empty => 0.0,
                        V::Err(e) => return Err(*e),
                        _ => return Err("#VALUE!"),
                    };
                    sum += c * x.powf(n + i as f64 * m);
                }
                sum
            }
            "SUMX2MY2" | "SUMX2PY2" | "SUMXMY2" => {
                let (x, y) = a.pairs(0, 1)?;
                let term = |x: f64, y: f64| match name {
                    "SUMX2MY2" => x * x - y * y,
                    "SUMX2PY2" => x * x + y * y,
                    _ => (x - y) * (x - y),
                };
                x.iter().zip(&y).map(|(x, y)| term(*x, *y)).sum()
            }
            "PERCENTOF" => {
                let (part, all) = (a.numbers_at(0)?.iter().sum::<f64>(), a.numbers_at(1)?.iter().sum::<f64>());
                if all == 0.0 {
                    return Err("#DIV/0!");
                }
                part / all
            }
            "DELTA" => flag(a.num(0)? == a.num_or(1, 0.0)?),
            "GESTEP" => flag(a.num(0)? >= a.num_or(1, 0.0)?),
            "ARABIC" => arabic(&a.text(0)?)?,
            _ => return Err(NOT_HERE),
        })
    })())
    .filter(|r| *r != Err(NOT_HERE))
}

fn maths_obscure(name: &str, a: &mut Args<'_, '_, '_>) -> Option<R> {
    let system = a.cx.date_system();
    number((|| {
        Ok(match name {
            "ERF.PRECISE" => special::erf(a.num(0)?),
            "ERFC" | "ERFC.PRECISE" => special::erfc(a.num(0)?),
            "GAMMA" => {
                let x = a.num(0)?;
                check(x > 0.0 || x.fract() != 0.0)?;
                if x.fract() == 0.0 && x <= 171.0 {
                    return Ok((1..x as u32).map(f64::from).product());
                }
                special::tgamma(x)
            }
            "GAMMALN" | "GAMMALN.PRECISE" => {
                let x = a.num(0)?;
                check(x > 0.0)?;
                special::lgamma(x)
            }
            "ERF" => {
                let x = special::erf(a.num(0)?);
                match a.maybe(1)? {
                    Some(to) => special::erf(to) - x,
                    None => x,
                }
            }
            "BESSELI" => engineering::bessel_i(a.num(0)?, a.num(1)?)?,
            "BESSELJ" => engineering::bessel_j(a.num(0)?, a.num(1)?)?,
            "BESSELK" => engineering::bessel_k(a.num(0)?, a.num(1)?)?,
            "BESSELY" => engineering::bessel_y(a.num(0)?, a.num(1)?)?,
            "CONVERT" => engineering::convert(a.num(0)?, &a.text(1)?, &a.text(2)?)?,
            "EUROCONVERT" => engineering::euro(a.num(0)?, &a.text(1)?, &a.text(2)?, a.truth_or(3, false)?, a.maybe(4)?)?,
            "BITAND" => (engineering::bits(a.num(0)?)? & engineering::bits(a.num(1)?)?) as f64,
            "BITOR" => (engineering::bits(a.num(0)?)? | engineering::bits(a.num(1)?)?) as f64,
            "BITXOR" => (engineering::bits(a.num(0)?)? ^ engineering::bits(a.num(1)?)?) as f64,
            "BITLSHIFT" => engineering::shift_left(a.num(0)?, a.num(1)?)?,
            "BITRSHIFT" => engineering::shift_left(a.num(0)?, -a.num(1)?)?,
            "DAYS360" => {
                let (from, to) = (a.date(0)?, a.date(1)?);
                bonds::days_360(from, to, a.truth_or(2, false)?, system)?
            }
            _ => return Err(NOT_HERE),
        })
    })())
    .filter(|r| *r != Err(NOT_HERE))
}

/// What a family answers for another's function. No error of Excel's is empty.
const NOT_HERE: &str = "";

const ROMAN: [(char, f64); 7] = [('M', 1000.0), ('D', 500.0), ('C', 100.0), ('L', 50.0), ('X', 10.0), ('V', 5.0), ('I', 1.0)];

/// `form` goes from 0, the classic numerals, to 4, the shortest.
fn roman(n: f64, form: f64) -> Result<String, &'static str> {
    let (mut left, form) = (n.trunc(), form.trunc());
    if !(0.0..4000.0).contains(&left) || !(0.0..=4.0).contains(&form) {
        return Err("#VALUE!");
    }
    let mut out = String::new();
    for i in (0..ROMAN.len()).step_by(2) {
        let digit = (left / ROMAN[i].1).trunc();
        if digit % 5.0 != 4.0 {
            if digit > 4.0 {
                out.push(ROMAN[i - 1].0);
            }
            (0..(digit % 5.0) as usize).for_each(|_| out.push(ROMAN[i].0));
            left %= ROMAN[i].1;
            continue;
        }
        // One taken from the next up: the shorter forms take a smaller one from further up.
        let from = if digit == 4.0 { i - 1 } else { i - 2 };
        let mut take = i;
        for _ in 0..form as usize {
            if take + 1 >= ROMAN.len() || ROMAN[from].1 - ROMAN[take + 1].1 > left {
                break;
            }
            take += 1;
        }
        out.push(ROMAN[take].0);
        out.push(ROMAN[from].0);
        left += ROMAN[take].1 - ROMAN[from].1;
    }
    Ok(out)
}

fn arabic(text: &str) -> Answer {
    let text = text.trim().to_uppercase();
    let (sign, text) = text.strip_prefix('-').map_or((1.0, text.as_str()), |t| (-1.0, t));
    if text.len() > 255 || sign < 0.0 && text.is_empty() {
        return Err("#VALUE!");
    }
    let values: Vec<f64> = text.chars().map(|c| ROMAN.iter().find(|r| r.0 == c).map(|r| r.1)).collect::<Option<_>>().ok_or("#VALUE!")?;
    let sum: f64 = values.iter().enumerate().map(|(i, v)| if values.get(i + 1).is_some_and(|next| next > v) { -v } else { *v }).sum();
    Ok(sign * sum)
}

/// ROMAN, BASE, DECIMAL, and BIN2DEC and the like.
fn number_bases(name: &str, a: &mut Args<'_, '_, '_>) -> Option<R> {
    let base = |s: &str| match s {
        "BIN" => Some(2),
        "OCT" => Some(8),
        "DEC" => Some(10),
        "HEX" => Some(16),
        _ => None,
    };
    if let Some((from, to)) = name.split_once('2').and_then(|(f, t)| Some((base(f)?, base(t)?))) {
        return Some((|| {
            let n = if from == 10 { a.num(0)? } else { engineering::from_base(&a.text(0)?, from)? };
            if to == 10 {
                return Ok(V::Num(n));
            }
            Ok(V::Text(engineering::to_base(n, to, a.maybe(1)?)?.into()))
        })());
    }
    match name {
        "ROMAN" => Some((|| {
            // TRUE is the classic form and FALSE the shortest.
            let form = match a.value(1)? {
                V::Bool(classic) => 4.0 * flag(!classic),
                v => eval::num(&v)?,
            };
            Ok(V::Text(roman(a.num(0)?, form)?.into()))
        })()),
        "BASE" => Some((|| {
            let (n, radix, least) = (a.num(0)?.trunc(), a.num(1)?.trunc(), a.num_or(2, 0.0)?.trunc());
            check((0.0..9_007_199_254_740_992.0).contains(&n) && (2.0..=36.0).contains(&radix) && (0.0..256.0).contains(&least))?;
            let (mut n, radix) = (n as u64, radix as u32);
            let mut out = Vec::new();
            while n > 0 {
                out.extend(char::from_digit((n % u64::from(radix)) as u32, radix).map(|c| c.to_ascii_uppercase()));
                n /= u64::from(radix);
            }
            out.resize(out.len().max(least as usize).max(1), '0');
            Ok(V::Text(out.into_iter().rev().collect::<String>().into()))
        })()),
        "DECIMAL" => Some((|| {
            let (text, radix) = (a.text(0)?, a.num(1)?.trunc());
            check((2.0..=36.0).contains(&radix) && text.len() <= 255)?;
            let mut out = 0.0;
            for c in text.trim().chars() {
                out = out * radix + f64::from(c.to_digit(radix as u32).ok_or("#NUM!")?);
            }
            eval::finite(out)
        })()),
        _ => None,
    }
}

fn complex_of(v: &V) -> Result<(Complex, Option<char>), &'static str> {
    match v {
        V::Text(t) => complex::read(t),
        V::Bool(_) => Err("#VALUE!"),
        v => Ok((complex::complex(eval::num(v)?, 0.0), None)),
    }
}

fn complex_numbers(name: &str, a: &mut Args<'_, '_, '_>) -> Option<R> {
    if name == "COMPLEX" {
        return Some((|| {
            let (re, im) = (a.num(0)?, a.num(1)?);
            let suffix = if a.has(2) { a.text(2)? } else { "i".into() };
            let (Some(c @ ('i' | 'j')), 1) = (suffix.chars().next(), suffix.len()) else { return Err("#VALUE!") };
            Ok(V::Text(complex::complex(re, im).write(c)?.into()))
        })());
    }
    if !name.starts_with("IM") || name == "IMAGE" {
        return None;
    }
    let write = |c: Complex, suffix: Option<char>| -> R { Ok(V::Text(c.write(suffix.unwrap_or('i'))?.into())) };
    // One can't have `i` and the other `j`.
    let agree = |x: Option<char>, y: Option<char>| match (x, y) {
        (Some(x), Some(y)) if x != y => Err("#VALUE!"),
        (x, y) => Ok(x.or(y)),
    };
    Some((|| match name {
        "IMSUM" | "IMPRODUCT" => {
            let sum = name == "IMSUM";
            let (mut out, mut suffix) = (complex::complex(flag(!sum), 0.0), None);
            for (v, in_range) in eval::flatten(a.list, a.cx)? {
                if in_range && matches!(v, V::Empty) {
                    continue;
                }
                let (c, s) = complex_of(&v)?;
                suffix = agree(suffix, s)?;
                out = if sum { out.add(c) } else { out.mul(c) };
            }
            write(out, suffix)
        }
        "IMSUB" | "IMDIV" => {
            let ((x, s), (y, t)) = (complex_of(&a.value(0)?)?, complex_of(&a.value(1)?)?);
            write(if name == "IMSUB" { x.sub(y) } else { x.div(y)? }, agree(s, t)?)
        }
        "IMPOWER" => {
            let (x, s) = complex_of(&a.value(0)?)?;
            write(x.power(a.num(1)?)?, s)
        }
        _ => {
            let (x, s) = complex_of(&a.value(0)?)?;
            match name {
                "IMABS" => eval::finite(x.abs()),
                "IMREAL" => Ok(V::Num(x.re)),
                "IMAGINARY" => Ok(V::Num(x.im)),
                "IMARGUMENT" => Ok(V::Num(x.angle()?)),
                _ => write(x.apply(name)?, s),
            }
        }
    })())
}

/// Which days of the week are off, Monday first, by Excel's number or its text of 0s and 1s.
fn weekend(v: &V) -> Result<[bool; 7], &'static str> {
    let mut out = [false; 7];
    if let V::Text(t) = v {
        if t.len() != 7 || !t.bytes().all(|b| matches!(b, b'0' | b'1')) {
            return Err("#VALUE!");
        }
        t.bytes().enumerate().for_each(|(i, b)| out[i] = b == b'1');
        return Ok(out);
    }
    let n = if matches!(v, V::Empty) { 1 } else { eval::num(v)?.trunc() as i64 };
    match n {
        // Saturday and Sunday, then Sunday and Monday, and so on.
        1..=7 => (0..2).for_each(|i| out[(n as usize + 4 + i) % 7] = true),
        // Sunday alone, then Monday alone.
        11..=17 => out[(n as usize + 2) % 7] = true,
        _ => return Err("#NUM!"),
    }
    Ok(out)
}

fn dates(name: &str, a: &mut Args<'_, '_, '_>) -> Option<R> {
    let system = a.cx.date_system();
    match name {
        "ISOWEEKNUM" => Some((|| {
            let day = a.date(0)?;
            eval::call("WEEKNUM", &[crate::formula::Expr::Number(day), crate::formula::Expr::Number(21.0)], a.cx)
        })()),
        "NETWORKDAYS.INTL" | "WORKDAY.INTL" => number((|| {
            let start = a.date(0)?;
            let off = weekend(&if a.has(2) { a.value(2)? } else { V::Empty })?;
            // No day ever comes up then, though none is what's between two.
            if name == "WORKDAY.INTL" && off == [true; 7] {
                return Err("#VALUE!");
            }
            let mut holidays = HashSet::new();
            if a.has(3) {
                for v in a.values(3)? {
                    if !matches!(v, V::Empty) {
                        holidays.insert(eval::date_arg(&v, system)?.floor() as i64);
                    }
                }
            }
            let first = crate::dates::from_serial(start, system).ok_or("#NUM!")?.weekday() as i64 - 1;
            let works = |day: i64| !off[(first + day - start as i64).rem_euclid(7) as usize] && !holidays.contains(&day);
            if name == "NETWORKDAYS.INTL" {
                let end = a.date(1)? as i64;
                let (lo, hi) = (end.min(start as i64), end.max(start as i64));
                let count = (lo..=hi).filter(|&d| works(d)).count() as f64;
                return Ok(if end < start as i64 { -count } else { count });
            }
            let days = a.num(1)?.trunc();
            check(days.abs() <= 3_000_000.0)?;
            let (mut left, mut day) = (days.abs() as u32, start as i64);
            while left > 0 {
                day += days.signum() as i64;
                check((0..=2_958_465).contains(&day))?;
                left -= u32::from(works(day));
            }
            Ok(day as f64)
        })()),
        _ => None,
    }
}

fn finance_functions(name: &str, a: &mut Args<'_, '_, '_>) -> Option<R> {
    let system = a.cx.date_system();
    // A year fraction by the basis at `i`, between the dates at `from` and `to`.
    let years = |a: &mut Args<'_, '_, '_>, from: usize, to: usize, i: usize| -> Answer {
        let (from, to, basis) = (a.date(from)?, a.date(to)?, a.num_or(i, 0.0)?.trunc());
        check(from < to && (0.0..=4.0).contains(&basis))?;
        stats::yearfrac(from, to, basis as i32)
    };
    let terms = |a: &mut Args<'_, '_, '_>, frequency: usize| Terms::new(a.num(frequency)?, a.num_or(frequency + 1, 0.0)?, system);
    let positive = |ns: &[f64]| check(ns.iter().all(|n| *n > 0.0));
    number((|| {
        Ok(match name {
            "COUPDAYBS" | "COUPDAYS" | "COUPDAYSNC" | "COUPNCD" | "COUPNUM" | "COUPPCD" => {
                let t = terms(a, 2)?;
                let c = bonds::coupons(a.date(0)?, a.date(1)?, &t)?;
                match name {
                    "COUPDAYBS" => c.before,
                    "COUPDAYS" => c.days,
                    "COUPDAYSNC" => c.after,
                    "COUPNCD" => c.next,
                    "COUPNUM" => c.count,
                    _ => c.previous,
                }
            }
            "PRICE" | "YIELD" => {
                let t = terms(a, 5)?;
                if name == "PRICE" {
                    bonds::price(a.date(0)?, a.date(1)?, a.num(2)?, a.num(3)?, a.num(4)?, &t)?
                } else {
                    bonds::yield_(a.date(0)?, a.date(1)?, a.num(2)?, a.num(3)?, a.num(4)?, &t)?
                }
            }
            "DURATION" | "MDURATION" => {
                let t = terms(a, 4)?;
                let (coupon, yld) = (a.num(2)?, a.num(3)?);
                let d = bonds::duration(a.date(0)?, a.date(1)?, coupon, yld, &t)?;
                if name == "DURATION" {
                    d
                } else {
                    d / (1.0 + yld / a.num(4)?.trunc())
                }
            }
            "ODDFPRICE" | "ODDFYIELD" => {
                let t = terms(a, 7)?;
                let s = bonds::odd_first(a.date(0)?, a.date(1)?, a.date(2)?, a.date(3)?, &t)?;
                let (rate, x, redemption) = (a.num(4)?, a.num(5)?, a.num(6)?);
                if name == "ODDFPRICE" {
                    s.price(rate, x, redemption, &t)?
                } else {
                    s.yield_(rate, x, redemption, &t)?
                }
            }
            "ODDLPRICE" | "ODDLYIELD" => {
                let t = terms(a, 6)?;
                if name == "ODDLPRICE" {
                    bonds::odd_last_price(a.date(0)?, a.date(1)?, a.date(2)?, a.num(3)?, a.num(4)?, a.num(5)?, &t)?
                } else {
                    bonds::odd_last_yield(a.date(0)?, a.date(1)?, a.date(2)?, a.num(3)?, a.num(4)?, a.num(5)?, &t)?
                }
            }
            "ACCRINT" => {
                let t = terms(a, 5)?;
                let par = a.num_or(4, 1000.0)?;
                bonds::accrued(a.date(0)?, a.date(1)?, a.date(2)?, a.num(3)?, par, &t, a.truth_or(7, true)?)?
            }
            "ACCRINTM" => {
                let (rate, par) = (a.num(2)?, a.num_or(3, 1000.0)?);
                positive(&[rate, par])?;
                par * rate * years(a, 0, 1, 4)?
            }
            "DISC" | "INTRATE" | "YIELDDISC" => {
                let (x, redemption) = (a.num(2)?, a.num(3)?);
                positive(&[x, redemption])?;
                (redemption - x) / if name == "DISC" { redemption } else { x } / years(a, 0, 1, 4)?
            }
            "RECEIVED" | "PRICEDISC" => {
                let (x, y) = (a.num(2)?, a.num(3)?);
                positive(&[x, y])?;
                let t = years(a, 0, 1, 4)?;
                if name == "RECEIVED" {
                    let left = 1.0 - y * t;
                    check(left > 0.0)?;
                    x / left
                } else {
                    y - x * y * t
                }
            }
            "PRICEMAT" | "YIELDMAT" => {
                let (rate, x) = (a.num(3)?, a.num(4)?);
                check(rate >= 0.0 && if name == "PRICEMAT" { x >= 0.0 } else { x > 0.0 })?;
                let (all, held) = (years(a, 2, 1, 5)?, if a.date(2)? == a.date(0)? { 0.0 } else { years(a, 2, 0, 5)? });
                let left = years(a, 0, 1, 5)?;
                if name == "PRICEMAT" {
                    100.0 * ((1.0 + all * rate) / (1.0 + left * x) - held * rate)
                } else {
                    ((1.0 + all * rate) / (x / 100.0 + held * rate) - 1.0) / left
                }
            }
            "TBILLEQ" | "TBILLPRICE" | "TBILLYIELD" => {
                let days = bonds::bill_days(a.date(0)?, a.date(1)?, system)?;
                let x = a.num(2)?;
                positive(&[x])?;
                match name {
                    "TBILLEQ" => bonds::bill_equivalent(days, x)?,
                    "TBILLPRICE" => {
                        let price = 100.0 * (1.0 - x * days / 360.0);
                        positive(&[price])?;
                        price
                    }
                    _ => (100.0 - x) / x * 360.0 / days,
                }
            }
            "AMORLINC" | "AMORDEGRC" => {
                let basis = a.num_or(6, 0.0)?.trunc();
                check(matches!(basis, 0.0 | 1.0 | 3.0 | 4.0))?;
                let (bought, first) = (a.date(1)?, a.date(2)?);
                check(bought <= first)?;
                let share = stats::yearfrac(bought, first, basis as i32)?;
                if name == "AMORLINC" {
                    bonds::amor_linear(a.num(0)?, share, a.num(3)?, a.num(4)?, a.num(5)?)?
                } else {
                    bonds::amor_declining(a.num(0)?, share, a.num(3)?, a.num(4)?, a.num(5)?)?
                }
            }
            "CUMIPMT" | "CUMPRINC" => {
                let (rate, nper, pv) = (a.num(0)?, a.num(1)?.trunc(), a.num(2)?);
                let (from, to, typ) = (a.num(3)?.trunc(), a.num(4)?.trunc(), a.num(5)?);
                check(rate > 0.0 && nper > 0.0 && pv > 0.0 && from >= 1.0 && to >= from && to <= nper && (typ == 0.0 || typ == 1.0))?;
                let interest = name == "CUMIPMT";
                if to - from > 100_000.0 {
                    // What's paid off is the difference in what's owed, and the rest is interest.
                    let payment = finance::pmt(rate, nper, pv, 0.0, typ)?;
                    let owed = |after: f64| if after == 0.0 { Ok(-pv) } else { finance::fv(rate, after, payment, pv, typ) };
                    // Paid at the start of a period, it's owed a period less.
                    let at = |after: f64| if typ == 0.0 || after == 0.0 { owed(after) } else { owed(after).map(|n| n / (1.0 + rate)) };
                    let principal = at(from - 1.0)? - at(to)?;
                    return Ok(if interest { payment * (to - from + 1.0) - principal } else { principal });
                }
                let f = if interest { finance::ipmt } else { finance::ppmt };
                let mut sum = 0.0;
                for per in from as u64..=to as u64 {
                    sum += f(rate, per as f64, nper, pv, 0.0, typ)?;
                }
                sum
            }
            "DB" => bonds::db(a.num(0)?, a.num(1)?, a.num(2)?, a.num(3)?, a.num_or(4, 12.0)?)?,
            "DDB" => {
                let (cost, salvage, life, period, factor) = (a.num(0)?, a.num(1)?, a.num(2)?, a.num(3)?, a.num_or(4, 2.0)?);
                check(cost >= 0.0 && salvage >= 0.0 && life > 0.0 && period > 0.0 && period <= life && factor > 0.0)?;
                bonds::ddb(cost, salvage, life, period, factor)
            }
            "VDB" => {
                let (from, to) = (a.num(3)?, a.num(4)?);
                bonds::vdb(a.num(0)?, a.num(1)?, a.num(2)?, from, to, a.num_or(5, 2.0)?, a.truth_or(6, false)?)?
            }
            "SLN" => {
                let life = a.num(2)?;
                if life == 0.0 {
                    return Err("#DIV/0!");
                }
                (a.num(0)? - a.num(1)?) / life
            }
            "SYD" => {
                let (life, per) = (a.num(2)?, a.num(3)?);
                check(life > 0.0 && per >= 1.0 && per <= life && a.num(1)? >= 0.0)?;
                (a.num(0)? - a.num(1)?) * (life - per + 1.0) * 2.0 / (life * (life + 1.0))
            }
            "DOLLARDE" | "DOLLARFR" => {
                let (x, fraction) = (a.num(0)?, a.num(1)?.trunc());
                check(fraction >= 0.0)?;
                if fraction == 0.0 {
                    return Err("#DIV/0!");
                }
                let scale = 10f64.powf(fraction.log10().ceil());
                let (whole, part) = (x.trunc(), x.fract());
                if name == "DOLLARDE" {
                    whole + part * scale / fraction
                } else {
                    whole + part * fraction / scale
                }
            }
            "EFFECT" | "NOMINAL" => {
                let (rate, n) = (a.num(0)?, a.num(1)?.trunc());
                check(rate > 0.0 && n >= 1.0)?;
                if name == "EFFECT" {
                    (n * (rate / n).ln_1p()).exp_m1()
                } else {
                    n * (rate.ln_1p() / n).exp_m1()
                }
            }
            "FVSCHEDULE" => {
                let mut out = a.num(0)?;
                for v in a.values(1)? {
                    out *= match v {
                        V::Num(rate) => 1.0 + rate,
                        V::Empty => 1.0,
                        V::Err(e) => return Err(e),
                        _ => return Err("#VALUE!"),
                    };
                }
                out
            }
            "ISPMT" => {
                let nper = a.num(2)?;
                if nper == 0.0 {
                    return Err("#DIV/0!");
                }
                a.num(3)? * a.num(0)? * (a.num(1)? / nper - 1.0)
            }
            "MIRR" => {
                let (values, pay, earn) = (a.numbers_at(0)?, a.num(1)?, a.num(2)?);
                let earned: f64 = values.iter().enumerate().map(|(i, v)| v.max(0.0) / (1.0 + earn).powi(i as i32)).sum();
                let paid: f64 = values.iter().enumerate().map(|(i, v)| v.min(0.0) / (1.0 + pay).powi(i as i32)).sum();
                if earned == 0.0 || paid == 0.0 || pay == -1.0 || earn == -1.0 {
                    return Err("#DIV/0!");
                }
                let n = values.len() as f64 - 1.0;
                (-earned * (1.0 + earn).powf(n) / paid).powf(1.0 / n) - 1.0
            }
            "PDURATION" => {
                let (rate, pv, fv) = (a.num(0)?, a.num(1)?, a.num(2)?);
                positive(&[rate, pv, fv])?;
                (fv / pv).ln() / rate.ln_1p()
            }
            "RRI" => {
                let (nper, pv, fv) = (a.num(0)?, a.num(1)?, a.num(2)?);
                check(nper > 0.0 && pv != 0.0)?;
                (fv / pv).powf(1.0 / nper) - 1.0
            }
            _ => return Err(NOT_HERE),
        })
    })())
    .filter(|r| *r != Err(NOT_HERE))
}

/// A square or other matrix, whose every cell has to be a number.
fn matrix(g: Grid) -> Result<Vec<Vec<f64>>, &'static str> {
    let cell = |v: V| match v {
        V::Num(n) => Ok(n),
        V::Err(e) => Err(e),
        _ => Err("#VALUE!"),
    };
    g.into_iter().map(|r| r.into_iter().map(cell).collect()).collect()
}

/// Elimination down `m`, whose rows may go on past its columns: its determinant.
fn eliminate(m: &mut [Vec<f64>]) -> f64 {
    let n = m.len();
    let mut det = 1.0;
    for i in 0..n {
        let best = (i..n).max_by(|&a, &b| m[a][i].abs().total_cmp(&m[b][i].abs())).unwrap_or(i);
        if m[best][i] == 0.0 {
            return 0.0;
        }
        if best != i {
            m.swap(best, i);
            det = -det;
        }
        det *= m[i][i];
        let (above, below) = m.split_at_mut(i + 1);
        let pivot = &above[i];
        for row in below {
            let times = row[i] / pivot[i];
            if times != 0.0 {
                row.iter_mut().zip(pivot).skip(i).for_each(|(x, p)| *x -= times * p);
            }
        }
    }
    det
}

fn matrices(name: &str, a: &mut Args<'_, '_, '_>) -> Option<R> {
    if !matches!(name, "MDETERM" | "MINVERSE" | "MMULT" | "MUNIT") {
        return None;
    }
    Some((|| {
        if name == "MUNIT" {
            let n = a.num(0)?.trunc();
            if n < 1.0 || n > 1000.0 {
                return Err("#VALUE!");
            }
            let n = n as usize;
            return Ok(numbers_out((0..n).map(|r| (0..n).map(|c| flag(r == c)).collect()).collect()));
        }
        let g = a.grid(0)?;
        let (rows, cols) = size(&g);
        let mut m = matrix(g)?;
        if name == "MMULT" {
            let g = a.grid(1)?;
            let (rows2, cols2) = size(&g);
            let other = matrix(g)?;
            if cols != rows2 || !crate::array_fits(rows, cols2) {
                return Err("#VALUE!");
            }
            let cell = |r: usize, c: usize| (0..cols).map(|i| m[r][i] * other[i][c]).sum();
            return Ok(numbers_out((0..rows).map(|r| (0..cols2).map(|c| cell(r, c)).collect()).collect()));
        }
        if rows != cols {
            return Err("#VALUE!");
        }
        if name == "MDETERM" {
            return eval::finite(eliminate(&mut m));
        }
        m.iter_mut().enumerate().for_each(|(i, row)| row.extend((0..rows).map(|c| flag(i == c))));
        if eliminate(&mut m) == 0.0 {
            return Err("#NUM!");
        }
        // Back up from the last row.
        for i in (0..rows).rev() {
            let pivot = m[i][i];
            m[i].iter_mut().for_each(|x| *x /= pivot);
            let (above, below) = m.split_at_mut(i);
            for row in above {
                let times = row[i];
                row.iter_mut().zip(&below[0]).for_each(|(x, p)| *x -= times * p);
            }
        }
        Ok(numbers_out(m.into_iter().map(|mut r| r.split_off(rows)).collect()))
    })())
}
