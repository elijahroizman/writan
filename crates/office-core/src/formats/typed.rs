//! What text means when it's typed into a cell, pasted, or read from a CSV field: a number
//! (`1,234.5`, `-3`, `12%`, `$9.99`, `(4)`), a date (`2026-01-31`, `1/31/2026`, `31.01.2026`),
//! or neither. Typing, pasting and opening a CSV file all read text with these rules, so they
//! agree.

use super::xlsx::dates::{self, DateSystem, DateTime};

/// Characters that group thousands besides a comma: a space, a no-break space, a narrow
/// no-break space (as French writes `1 240,00`) and a thin space.
pub const SPACES: [char; 4] = [' ', '\u{a0}', '\u{202f}', '\u{2009}'];

/// The currency signs an amount can have before or after it.
pub const CURRENCIES: [char; 3] = ['$', '€', '£'];

/// `t` without a currency sign after it (`12,50 €`, `12.50$`), and the sign.
pub fn currency_after(t: &str) -> (&str, Option<char>) {
    match t.chars().next_back().filter(|c| CURRENCIES.contains(c)) {
        Some(c) => {
            let rest = &t[..t.len() - c.len_utf8()];
            (rest.strip_suffix(SPACES).unwrap_or(rest), Some(c))
        }
        None => (t, None),
    }
}

/// A number as typed: `1,234.5`, `1 234.5`, `-3`, `+3`, `12%`, `$9.99`, `9.99 $`, `(4)`.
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
    let before = t.starts_with(CURRENCIES);
    let (t, after) = currency_after(t.trim_start_matches(CURRENCIES));
    if before && after.is_some() {
        return None;
    }
    let (t, pct) = match t.strip_suffix('%') {
        Some(x) => (x, true),
        None => (t, false),
    };
    // Every CSV field that could be a number comes through here, so this reads bytes, and decodes only
    // what isn't a digit, a sign, a point or an exponent.
    let bytes = t.as_bytes();
    if !bytes.first().is_some_and(|&b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let (mut sep, mut point, mut at) = (None, None, 0);
    while let Some(&b) = bytes.get(at) {
        match b {
            b'0'..=b'9' | b'e' | b'E' | b'+' | b'-' => at += 1,
            b'.' => {
                point.get_or_insert(at);
                at += 1;
            }
            // Thousands separators, one kind, only in the integer part.
            _ => {
                let c = t[at..].chars().next()?;
                if (c != ',' && !SPACES.contains(&c)) || point.is_some() || sep.is_some_and(|s| s != c) {
                    return None;
                }
                sep = Some(c);
                at += c.len_utf8();
            }
        }
    }
    let n: f64 = match sep {
        Some(sep) => {
            let (int, frac) = t.split_at(point.unwrap_or(t.len()));
            if t.len() > 64 {
                return None;
            }
            let mut digits = [0u8; 64];
            let mut len = 0;
            // Up to three digits, then groups of three. The first has a digit, checked above.
            for (i, group) in int.split(sep).enumerate() {
                if group.len() > 3 || (i > 0 && group.len() != 3) || !group.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                digits[len..len + group.len()].copy_from_slice(group.as_bytes());
                len += group.len();
            }
            digits[len..len + frac.len()].copy_from_slice(frac.as_bytes());
            std::str::from_utf8(&digits[..len + frac.len()]).ok()?.parse().ok()?
        }
        None => t.parse().ok()?,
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
    let amount = s.trim_start_matches(['-', '+', '(']).trim_end_matches(')');
    match (amount.chars().next()?, currency_after(amount).1) {
        ('€', _) => Some("\"€\"#,##0.00"),
        ('£', _) => Some("\"£\"#,##0.00"),
        ('$', _) => Some("\"$\"#,##0.00"),
        (_, Some('€')) => Some("#,##0.00\" €\""),
        (_, Some('£')) => Some("#,##0.00\" £\""),
        (_, Some('$')) => Some("#,##0.00\" $\""),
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
    let after_zero = digits.strip_prefix('0').and_then(|rest| rest.chars().next());
    let leading_zero = after_zero.is_some_and(|c| c.is_ascii_digit() || c == ',' || SPACES.contains(&c));
    let mantissa = digits.bytes().take_while(|b| !matches!(b, b'e' | b'E'));
    let significant = mantissa.skip_while(|b| matches!(b, b'0' | b'.' | b',')).filter(u8::is_ascii_digit).count();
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
        assert_eq!(parse_number("12.50 $"), Some(12.5));
        assert_eq!(parse_number("-62.30€"), Some(-62.3));
        assert_eq!(parse_number("(4 €)"), Some(-4.0));
        assert_eq!(parse_number("1 240.00"), Some(1240.0));
        assert_eq!(parse_number("1\u{a0}240\u{a0}000.5"), Some(1240000.5));
        assert_eq!(parse_number("-1\u{202f}240.00 €"), Some(-1240.0));
        assert_eq!(parse_number("1\u{2009}240"), Some(1240.0));
        assert_eq!(parse_number("$12 €"), None, "two signs");
        assert_eq!(parse_number("1 2"), None);
        assert_eq!(parse_number("1 240,000.5"), None, "two kinds of separator");
        assert_eq!(parse_number("1,240 000"), None);
        assert_eq!(parse_number("1240. 5"), None);
        assert_eq!(parse_number("12 apples"), None);
        assert_eq!(number_format("-62.30 €"), Some("#,##0.00\" €\""));
        assert_eq!(number_format("(4$)"), Some("#,##0.00\" $\""));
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
        for id in ["02134", "007", "0,123", "0 000", "0\u{a0}123", "1234567890123456", "4111111111111111", "+14155550123", "+4930123456"] {
            assert!(looks_like_an_id(id), "{id}");
        }
        for n in ["0", "0.25", "0.5", "-0.75", "4250.00", "-1,850.00", "+3", "+1,250.00", "123456789012345", "1e5", "$0.99"] {
            assert!(!looks_like_an_id(n), "{n}");
        }
    }
}
