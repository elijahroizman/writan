//! What text means when it's typed into a cell, pasted, or read from a CSV field: a number
//! (`1,234.5`, `-3`, `12%`, `$9.99`, `(4)`), a date (`2026-01-31`, `1/31/2026`, `31.01.2026`),
//! or neither. Typing, pasting and opening a CSV file all read text with these rules, so they
//! agree.

use super::xlsx::dates::{self, DateSystem, DateTime};

/// A number as typed: `1,234.5`, `-3`, `+3`, `12%`, `$9.99`, `(4)`.
pub fn parse_number(s: &str) -> Option<f64> {
    let mut t = s.trim();
    let mut sign = 1.0;
    let mut parens = false;
    if t.starts_with('(') && t.ends_with(')') && t.len() >= 2 {
        sign = -1.0;
        parens = true;
        t = &t[1..t.len() - 1];
    }
    if let Some(rest) = t.strip_prefix('-') {
        if parens {
            return None;
        }
        sign = -sign;
        t = rest;
    } else if let Some(rest) = t.strip_prefix('+') {
        if parens {
            return None;
        }
        t = rest;
    }
    let t = t.trim_start_matches(['$', '€', '£']);
    let (t, pct) = match t.strip_suffix('%') {
        Some(x) => (x, true),
        None => (t, false),
    };
    if t.is_empty()
        || !t.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | 'e' | 'E' | '+' | '-'))
        || !t.chars().next()?.is_ascii_digit() && !t.starts_with('.')
    {
        return None;
    }
    // Thousands separators only between groups of three in the integer part (never after `.`).
    let n: f64 = if t.contains(',') {
        let (int, frac) = t.split_once('.').unwrap_or((t, ""));
        let mut groups = int.split(',');
        let first = groups.next()?;
        if frac.contains(',') || first.is_empty() || first.len() > 3 || groups.any(|g| g.len() != 3) || t.len() > 64 {
            return None;
        }
        let mut digits = [0u8; 64];
        let mut len = 0;
        for b in t.bytes().filter(|&b| b != b',') {
            digits[len] = b;
            len += 1;
        }
        std::str::from_utf8(&digits[..len]).ok()?.parse().ok()?
    } else {
        t.parse().ok()?
    };
    let out = sign * if pct { n / 100.0 } else { n };
    out.is_finite().then_some(out)
}

/// The number format typing `s` gives a cell, when [`parse_number`] reads it: a percentage or
/// an amount of money.
pub fn number_format(s: &str) -> Option<&'static str> {
    let s = s.trim();
    if s.ends_with('%') {
        return Some("0%");
    }
    match s.trim_start_matches(['-', '+', '(']).chars().next()? {
        '€' => Some("\"€\"#,##0.00"),
        '£' => Some("\"£\"#,##0.00"),
        '$' => Some("\"$\"#,##0.00"),
        _ => None,
    }
}

/// A date as typed, with the format to show it in: `2026-01-31`, `1/31/2026` (month first, as
/// in the US), or `31.01.2026` (day first, as across Europe).
pub fn parse_date(s: &str) -> Option<(DateTime, &'static str)> {
    parse_date_ordered(s, false)
}

/// [`parse_date`], reading `31/01/2026` day first when `day_first`.
pub fn parse_date_ordered(s: &str, day_first: bool) -> Option<(DateTime, &'static str)> {
    let s = s.trim();
    let sep = if s.contains('-') {
        '-'
    } else if s.contains('/') {
        '/'
    } else {
        '.'
    };
    let mut split = s.split(sep);
    let parts = [split.next()?, split.next()?, split.next()?];
    if split.next().is_some() || !parts.iter().all(|p| !p.is_empty() && p.len() <= 4 && p.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    let n = parts.map(|p| p.parse::<i32>().unwrap_or(0));
    let padded = parts[0].len() == 2 && parts[1].len() == 2;
    let (y, m, d, fmt) = match sep {
        '-' if parts[0].len() == 4 => (n[0], n[1], n[2], "yyyy-mm-dd"),
        '/' if parts[2].len() == 4 && day_first => (n[2], n[1], n[0], if padded { "dd/mm/yyyy" } else { "d/m/yyyy" }),
        '/' if parts[2].len() == 4 => (n[2], n[0], n[1], "m/d/yyyy"),
        '.' if parts[2].len() == 4 => (n[2], n[1], n[0], if padded { "dd.mm.yyyy" } else { "d.m.yyyy" }),
        _ => return None,
    };
    if !(1900..=9999).contains(&y) || !(1..=12).contains(&m) {
        return None;
    }
    // 1900 is not a leap year. A day the month doesn't have stays text, as Excel keeps it.
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if !(1..=days[m as usize - 1]).contains(&d) {
        return None;
    }
    Some((DateTime::date(y, m as u32, d as u32), fmt))
}

/// A number or a date as typed, and the number format typing it gives the cell. Dates are
/// serial numbers in `system`.
pub fn parse(s: &str, system: DateSystem) -> Option<(f64, Option<&'static str>)> {
    if let Some(n) = parse_number(s) {
        return Some((n, number_format(s)));
    }
    let (date, fmt) = parse_date(s)?;
    Some((dates::to_serial(date, system), Some(fmt)))
}

/// Whether text that [`parse_number`] reads is more likely an identifier than an amount: a
/// leading zero (a ZIP code, `007`), more digits than a number holds exactly (an account or
/// card number), or a phone number written with its country code (`+14155550123`).
pub fn looks_like_an_id(s: &str) -> bool {
    let t = s.trim();
    let digits = t.trim_start_matches(['(', '-', '+', '$', '€', '£']);
    let leading_zero = digits.starts_with('0') && digits.chars().nth(1).is_some_and(|c| c.is_ascii_digit() || c == ',');
    let mantissa = digits.split(['e', 'E']).next().unwrap_or("");
    let significant = mantissa.trim_start_matches(['0', '.', ',']).chars().filter(char::is_ascii_digit).count();
    let phone = t.starts_with('+') && !t.contains(['.', ',']) && significant >= 8;
    leading_zero || significant > 15 || phone
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!(parse_number("1,234.5"), Some(1234.5));
        assert_eq!(parse_number("12%"), Some(0.12));
        assert_eq!(parse_number("$9.99"), Some(9.99));
        assert_eq!(parse_number("€5"), Some(5.0));
        assert_eq!(parse_number("£2.5"), Some(2.5));
        assert_eq!(parse_number("(€4)"), Some(-4.0));
        assert_eq!(parse_number("(4)"), Some(-4.0));
        assert_eq!(parse_number("-62.30"), Some(-62.3));
        assert_eq!(parse_number("+3"), Some(3.0));
        assert_eq!(parse_number("+$1,250.00"), Some(1250.0));
        assert_eq!(parse_number("-$4.00"), Some(-4.0));
        assert_eq!(parse_number("12,34"), None);
        assert_eq!(parse_number("abc"), None);
        assert_eq!(parse_number("()"), None);
        assert_eq!(parse_number("(-4)"), None);
        assert_eq!(parse_number("+-4"), None);
        assert_eq!(parse_number("555-123-4567"), None);
        assert_eq!(number_format("-$4.00"), Some("\"$\"#,##0.00"));
        assert_eq!(number_format("+€4"), Some("\"€\"#,##0.00"));
        assert_eq!(number_format("4.00"), None);
    }

    #[test]
    fn dates() {
        assert!(parse_date("2026-01-31").is_some());
        assert!(parse_date("1/31/2026").is_some());
        assert!(parse_date("2024-02-29").is_some(), "a leap day");
        assert!(parse_date("2000-02-29").is_some(), "a century divisible by 400");
        assert!(parse_date("2026-02-29").is_none(), "2026 is not a leap year");
        assert!(parse_date("2026-02-31").is_none());
        assert!(parse_date("2/31/2026").is_none());
        assert!(parse_date("4/31/2026").is_none(), "April has 30 days");
        assert!(parse_date("1900-02-29").is_none(), "1900 is not a Gregorian leap year");
        assert!(parse_date("31/31/2026").is_none());
        assert_eq!(parse_date("01.07.2026"), Some((DateTime::date(2026, 7, 1), "dd.mm.yyyy")));
        assert_eq!(parse_date("1.7.2026"), Some((DateTime::date(2026, 7, 1), "d.m.yyyy")));
        assert_eq!(parse_date("13/01/2026"), None, "month first unless told otherwise");
        assert_eq!(parse_date_ordered("13/01/2026", true), Some((DateTime::date(2026, 1, 13), "dd/mm/yyyy")));
        assert_eq!(parse_date("1.5"), None);
        assert_eq!(parse_date("1.234.567"), None);
        assert_eq!(parse_date("2026-1-2-3"), None);
    }

    #[test]
    fn ids_stay_text() {
        for id in ["02134", "007", "0,123", "1234567890123456", "4111111111111111", "+14155550123", "+4930123456"] {
            assert!(looks_like_an_id(id), "{id}");
        }
        for n in ["0", "0.25", "0.5", "-0.75", "4250.00", "-1,850.00", "+3", "+1,250.00", "123456789012345", "1e5", "$0.99"] {
            assert!(!looks_like_an_id(n), "{n}");
        }
    }
}
