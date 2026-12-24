//! A chart's date axis: each point's place is its date, so gaps between dates show as gaps.

use office_core::formats::xlsx::dates::{date, from_serial, DateSystem};
use office_core::formats::xlsx::numfmt;
use office_core::model::{AxisLook, TimeUnit, Value};
use serde::Serialize;

/// Where the points and labels of a date axis are, counted in its base unit from its start.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DatePlaces {
    /// Each category's place. One without a date has none, and no value either.
    pub at: Vec<Option<f64>>,
    pub places: f64,
    pub labels: Vec<(f64, String)>,
}

/// More labels than any chart has room for.
const MOST: f64 = 400.0;

impl DatePlaces {
    /// `along` is the axis's length in pixels, and `code` its number format.
    pub fn new(axis: &AxisLook, dates: &[Option<f64>], code: &str, system: DateSystem, along: f64, bar: bool) -> Option<DatePlaces> {
        let base = base_unit(axis, dates)?;
        let known = || dates.iter().flatten().copied();
        let (lo, hi) = (axis.min.or(known().reduce(f64::min))?, axis.max.or(known().reduce(f64::max))?);
        let start = place(lo, base, system)?;
        let places = place(hi, base, system)? - start + 1.0;
        let mut at = Vec::with_capacity(dates.len());
        for d in dates {
            let p = match d {
                Some(d) => Some(place(*d, base, system)? - start),
                None => None,
            };
            // Limits that leave every point out aren't followed.
            if p.is_some_and(|p| p < 0.0 || p >= places) {
                return None;
            }
            at.push(p);
        }
        let show = |v: f64| numfmt::format(&Value::Number(v), code, system).text;
        let each = if bar { 14.0 } else { show(lo).chars().count() as f64 * 6.2 + 8.0 };
        let room = (along / each).clamp(2.0, MOST);
        let set = axis.unit.map(|n| (n.round().max(1.0), axis.dates.and_then(|s| s.major).unwrap_or(base).max(base)));
        let (every, unit) = set
            .filter(|(n, unit)| (hi - lo) / (n * days_in(*unit)) <= MOST)
            .unwrap_or_else(|| step(hi - lo, base, room, numfmt::is_date_format(code)));
        let labels = (0..=MOST as i64)
            .map_while(|k| {
                let on = add(lo, k * every as i64, unit, base, system)?;
                let p = place(on, base, system)? - start;
                (p < places).then(|| (p, show(on)))
            })
            .collect();
        Some(DatePlaces { at, places, labels })
    }
}

fn days_in(unit: TimeUnit) -> f64 {
    match unit {
        TimeUnit::Days => 1.0,
        TimeUnit::Months => 30.4375,
        TimeUnit::Years => 365.25,
    }
}

/// What a date axis counts in. Unless the file says, it's the largest unit that keeps the dates
/// apart, as Excel picks it: by the smallest gap between two.
pub(super) fn base_unit(axis: &AxisLook, dates: &[Option<f64>]) -> Option<TimeUnit> {
    if let Some(base) = axis.dates?.base {
        return Some(base);
    }
    let mut sorted: Vec<f64> = dates.iter().flatten().copied().collect();
    sorted.sort_by(f64::total_cmp);
    let gap = sorted.windows(2).map(|w| w[1].floor() - w[0].floor()).filter(|g| *g > 0.0).fold(f64::INFINITY, f64::min);
    Some(match gap {
        f64::INFINITY => TimeUnit::Days,
        365.0.. => TimeUnit::Years,
        28.0.. => TimeUnit::Months,
        _ => TimeUnit::Days,
    })
}

/// Which day, month or year a date is in, counted from any fixed one.
pub(super) fn place(serial: f64, unit: TimeUnit, system: DateSystem) -> Option<f64> {
    let d = from_serial(serial, system)?;
    Some(match unit {
        TimeUnit::Days => serial.floor(),
        TimeUnit::Months => d.year as f64 * 12.0 + d.month as f64,
        TimeUnit::Years => d.year as f64,
    })
}

/// The date `n` units after `from`. An axis in months or years names the first day of each.
fn add(from: f64, n: i64, unit: TimeUnit, base: TimeUnit, system: DateSystem) -> Option<f64> {
    if unit == TimeUnit::Days {
        return Some(from.floor() + n as f64);
    }
    let d = from_serial(from, system)?;
    let months = if unit == TimeUnit::Years { n * 12 } else { n };
    let month = if base == TimeUnit::Years { 1 } else { d.month as i64 } + months;
    let day = if base == TimeUnit::Days { d.day as i64 } else { 1 };
    // From the 31st, a shorter month's last day.
    let last = date(d.year as i64, month + 1, 0, system);
    Some(date(d.year as i64, month, day, system).min(last)).filter(|v| v.is_finite())
}

/// How far apart labels are when the file doesn't say: the closest there's room for.
fn step(span: f64, base: TimeUnit, room: f64, dated: bool) -> (f64, TimeUnit) {
    let fits = |n: f64, unit: TimeUnit| span / (n * days_in(unit)) < room;
    let calendar = [(TimeUnit::Days, [1.0, 2.0, 7.0, 14.0]), (TimeUnit::Months, [1.0, 2.0, 3.0, 6.0])];
    if dated {
        for (unit, counts) in calendar.into_iter().filter(|(unit, _)| *unit >= base) {
            if let Some(n) = counts.into_iter().find(|n| fits(*n, unit)) {
                return (n, unit);
            }
        }
    }
    // Years, or plain numbers on a date axis, such as 1990 to 2024.
    let unit = if dated { TimeUnit::Years } else { base };
    let round = (0..7).flat_map(|p| [1.0, 2.0, 5.0].map(|m| m * 10f64.powi(p)));
    (round.into_iter().find(|n| fits(*n, unit)).unwrap_or(1e7), unit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use office_core::model::DateSteps;
    use TimeUnit::{Days, Months, Years};

    fn on(y: i64, m: i64, d: i64) -> Option<f64> {
        Some(date(y, m, d, DateSystem::From1900))
    }

    fn axis(base: Option<TimeUnit>, unit: Option<(f64, TimeUnit)>) -> AxisLook {
        AxisLook { dates: Some(DateSteps { base, major: unit.map(|u| u.1) }), unit: unit.map(|u| u.0), ..Default::default() }
    }

    fn places(axis: &AxisLook, dates: &[Option<f64>], code: &str) -> DatePlaces {
        DatePlaces::new(axis, dates, code, DateSystem::From1900, 480.0, false).unwrap()
    }

    fn labels(p: &DatePlaces) -> Vec<(f64, &str)> {
        p.labels.iter().map(|(at, text)| (*at, text.as_str())).collect()
    }

    #[test]
    fn points_are_at_their_dates_in_any_order() {
        let p = places(&axis(Some(Days), None), &[on(2024, 3, 1), None, on(2024, 1, 1), on(2024, 1, 8)], "d mmm");
        assert_eq!((p.at.as_slice(), p.places), ([Some(60.0), None, Some(0.0), Some(7.0)].as_slice(), 61.0));
        assert_eq!(labels(&p)[..3], [(0.0, "1 Jan"), (7.0, "8 Jan"), (14.0, "15 Jan")]);
    }

    #[test]
    fn months_are_evenly_apart_and_named_by_their_first_day() {
        let p = places(&axis(None, None), &[on(2024, 1, 31), on(2024, 2, 29), on(2024, 5, 31)], "d mmm");
        assert_eq!((p.at.as_slice(), p.places), ([Some(0.0), Some(1.0), Some(4.0)].as_slice(), 5.0));
        assert_eq!(labels(&p), [(0.0, "1 Jan"), (1.0, "1 Feb"), (2.0, "1 Mar"), (3.0, "1 Apr"), (4.0, "1 May")]);
    }

    #[test]
    fn labels_are_as_far_apart_as_the_file_says() {
        let p = places(&axis(Some(Months), Some((2.0, Years))), &[on(2020, 3, 1), on(2025, 3, 1)], "yyyy");
        assert_eq!(labels(&p), [(0.0, "2020"), (24.0, "2022"), (48.0, "2024")]);
        // Years as plain numbers, every third one named.
        let years: Vec<_> = (2001..=2008).map(|y| Some(y as f64)).collect();
        assert_eq!(labels(&places(&axis(Some(Days), Some((3.0, Days))), &years, "")), [(0.0, "2001"), (3.0, "2004"), (6.0, "2007")]);
        // A month after 31 January is the end of February.
        let p = places(&axis(Some(Days), Some((1.0, Months))), &[on(2024, 1, 31), on(2024, 3, 31)], "d mmm");
        assert_eq!(labels(&p), [(0.0, "31 Jan"), (29.0, "29 Feb"), (60.0, "31 Mar")]);
    }

    #[test]
    fn limits_set_the_ends() {
        let far = AxisLook { min: on(2024, 1, 1), max: on(2024, 1, 31), ..axis(Some(Days), None) };
        let p = places(&far, &[on(2024, 1, 11), on(2024, 1, 21)], "d mmm");
        assert_eq!((p.at.as_slice(), p.places), ([Some(10.0), Some(20.0)].as_slice(), 31.0));
        // The whole calendar still has few labels.
        let all = places(&axis(Some(Days), Some((1.0, Days))), &[Some(0.0), Some(2_958_465.0)], "yyyy");
        assert!(all.labels.len() < 60, "{}", all.labels.len());
    }
}
