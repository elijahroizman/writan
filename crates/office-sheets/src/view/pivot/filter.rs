//! The filters on a pivot field that aren't picked from its list: by its names or dates, or by what
//! its items come to.

use super::cache::Item;
use super::def::Filter;
use crate::dates::{self, DateSystem};
use crate::eval;

/// Whether a filter goes by what the items come to, rather than by what they're called.
pub fn is_by_total(kind: &str) -> bool {
    matches!(kind, "count" | "percent" | "sum") || kind.starts_with("value")
}

/// The dates that move on, as Excel calls them.
const MOVING: [&str; 16] = [
    "yesterday",
    "today",
    "tomorrow",
    "lastWeek",
    "thisWeek",
    "nextWeek",
    "lastMonth",
    "thisMonth",
    "nextMonth",
    "lastQuarter",
    "thisQuarter",
    "nextQuarter",
    "lastYear",
    "thisYear",
    "nextYear",
    "yearToDate",
];

/// The first day of a span that moves on with the date, and the day after its last, as of `now`.
pub fn moving(kind: &str, now: f64, system: DateSystem) -> Option<(f64, f64)> {
    let at = MOVING.iter().position(|k| *k == kind)?;
    let today = now.floor();
    let d = dates::from_serial(today, system)?;
    let (year, month) = (i64::from(d.year), i64::from(d.month));
    let by = |unit: usize| at as i64 - (unit as i64 * 3 + 1);
    let first = |month: i64| dates::date(year, month, 1, system);
    Some(match at / 3 {
        0 => (today + by(0) as f64, today + by(0) as f64 + 1.0),
        1 => {
            // Excel's weeks start on Sunday.
            let sunday = today - f64::from(d.weekday() % 7) + 7.0 * by(1) as f64;
            (sunday, sunday + 7.0)
        }
        2 => (first(month + by(2)), first(month + by(2) + 1)),
        3 => {
            let start = (month - 1) / 3 * 3 + 1 + 3 * by(3);
            (first(start), first(start + 3))
        }
        4 => (first(1 + 12 * by(4)), first(13 + 12 * by(4))),
        _ => (first(1), today + 1.0),
    })
}

fn number(s: &str) -> Option<f64> {
    s.trim().parse().ok().or_else(|| eval::text_number(s))
}

/// Whether an item passes a filter by name or date.
pub fn passes(f: &Filter, v: &Item, text: &str, system: DateSystem) -> bool {
    if let Some(how) = f.kind.strip_prefix("caption") {
        let (t, a, b) = (text.to_lowercase(), f.first.to_lowercase(), f.second.to_lowercase());
        let plain = |s: &str| s.trim_matches('*').to_string();
        let like = |s: &str| eval::wildcard(s, &t);
        // Numbers compare as numbers, and anything else as text.
        let order = |s: &str| match (v.number(), number(s)) {
            (Some(n), Some(m)) => n.total_cmp(&m),
            _ => t.as_str().cmp(s),
        };
        let within = || order(&a).is_ge() && order(&b).is_le();
        return match how {
            "Equal" => like(&a),
            "NotEqual" => !like(&a),
            "BeginsWith" => like(&format!("{}*", plain(&a))),
            "NotBeginsWith" => !like(&format!("{}*", plain(&a))),
            "EndsWith" => like(&format!("*{}", plain(&a))),
            "NotEndsWith" => !like(&format!("*{}", plain(&a))),
            "Contains" => like(&format!("*{}*", plain(&a))),
            "NotContains" => !like(&format!("*{}*", plain(&a))),
            "GreaterThan" => order(&a).is_gt(),
            "GreaterThanOrEqual" => order(&a).is_ge(),
            "LessThan" => order(&a).is_lt(),
            "LessThanOrEqual" => order(&a).is_le(),
            "Between" => within(),
            "NotBetween" => !within(),
            _ => true,
        };
    }
    let Some(day) = v.number().map(f64::floor) else { return false };
    let (a, b) = (number(&f.first).unwrap_or(0.0).floor(), number(&f.second).unwrap_or(0.0).floor());
    match f.kind.as_str() {
        "dateEqual" => day == a,
        "dateNotEqual" => day != a,
        "dateOlderThan" => day < a,
        "dateOlderThanOrEqual" => day <= a,
        "dateNewerThan" => day > a,
        "dateNewerThanOrEqual" => day >= a,
        "dateBetween" => day >= a && day <= b,
        "dateNotBetween" => day < a || day > b,
        kind => {
            let Some(d) = dates::from_serial(day, system) else { return false };
            let part = |prefix: char| kind.strip_prefix(prefix).and_then(|n| n.parse::<u32>().ok());
            match (part('M'), part('Q')) {
                (Some(m), _) => d.month == m,
                (_, Some(q)) => (d.month - 1) / 3 + 1 == q,
                // The dates that move on: Excel wrote which days those were when it last filtered.
                _ => f.second.is_empty() || day >= a && day < b,
            }
        }
    }
}

/// Which of the items, each with what it comes to, pass a filter by totals.
pub fn by_total(f: &Filter, mut list: Vec<(u32, f64)>) -> Vec<u32> {
    let (a, b) = (number(&f.first).unwrap_or(0.0), number(&f.second).unwrap_or(0.0));
    if let Some(how) = f.kind.strip_prefix("value") {
        list.retain(|(_, n)| match how {
            "Equal" => *n == a,
            "NotEqual" => *n != a,
            "GreaterThan" => *n > a,
            "GreaterThanOrEqual" => *n >= a,
            "LessThan" => *n < a,
            "LessThanOrEqual" => *n <= a,
            "Between" => *n >= a && *n <= b,
            "NotBetween" => *n < a || *n > b,
            _ => true,
        });
        return list.into_iter().map(|i| i.0).collect();
    }
    list.sort_by(|x, y| {
        let order = x.1.total_cmp(&y.1);
        if f.down { order.reverse() } else { order }.then(x.0.cmp(&y.0))
    });
    if f.kind == "count" {
        // The ones that tie with the last of them stay too.
        let last = list.get((a.max(1.0) as usize).min(list.len()).saturating_sub(1)).map(|l| l.1);
        list.retain(|(_, n)| last.is_some_and(|last| if f.down { *n >= last } else { *n <= last }));
        return list.into_iter().map(|i| i.0).collect();
    }
    // As many as it takes to come to that much, or that part of it all.
    let whole: f64 = list.iter().map(|l| l.1).sum();
    let goal = if f.kind == "percent" { whole * a / 100.0 } else { a };
    let mut sum = 0.0;
    let mut out = Vec::new();
    for (item, n) in list {
        if sum >= goal && !out.is_empty() {
            break;
        }
        sum += n;
        out.push(item);
    }
    out
}
