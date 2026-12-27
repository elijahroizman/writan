//! Groups of a pivot field's values: months, quarters and years of dates, spans of numbers, or values
//! someone picked. A group is what the field lists instead of its own values, or a field of its own
//! over them (`Quarters` beside a date).

use office_core::units::parse_bool;
use office_core::xml::{ns, Element};

use super::cache::{read_date, write_date, Item};
use crate::dates::{self, DateSystem};
use crate::numfmt;

/// What a span of dates is counted in, from the shortest, as the file calls them.
pub const UNITS: [&str; 7] = ["seconds", "minutes", "hours", "days", "months", "quarters", "years"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
/// Days before each month in a leap year.
const BEFORE: [u32; 12] = [0, 31, 60, 91, 121, 152, 182, 213, 244, 274, 305, 335];
/// The most groups a field can have.
const MAX_GROUPS: f64 = 65_000.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    /// One of [`UNITS`], or `None` for numbers.
    pub unit: Option<&'static str>,
    pub start: f64,
    /// For dates, the day after the last.
    pub end: f64,
    pub step: f64,
    /// Whether the ends follow what the source has.
    pub auto: (bool, bool),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// It only says which field its values are grouped in.
    Only,
    /// The group of each of the base field's values.
    Picked(Vec<u32>),
    Span(Span),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// The field whose values it groups.
    pub base: usize,
    /// The field with the next bigger groups.
    pub parent: Option<usize>,
    pub kind: Kind,
    pub items: Vec<Item>,
}

impl Group {
    pub fn read(e: &Element, system: DateSystem) -> Option<Group> {
        let number = |k: &str| e.attr(k).and_then(|v| v.parse::<usize>().ok());
        let items: Vec<Item> =
            e.child(ns::X, "groupItems").map(|l| l.elements().map(|i| Item::read(i, system)).collect()).unwrap_or_default();
        let kind = if let Some(picked) = e.child(ns::X, "discretePr") {
            Kind::Picked(picked.elements().map(|x| x.attr("v").and_then(|v| v.parse().ok()).unwrap_or(0)).collect())
        } else if let Some(span) = e.child(ns::X, "rangePr") {
            let on = |k: &str| span.attr(k).and_then(parse_bool) != Some(false);
            let unit = UNITS.into_iter().find(|u| span.attr("groupBy") == Some(u));
            let end = |n: &str, d: &str| match unit {
                Some(_) => span.attr(d).and_then(|v| read_date(v, system)),
                None => span.attr(n).and_then(|v| v.parse().ok()),
            };
            Kind::Span(Span {
                unit,
                start: end("startNum", "startDate").unwrap_or(0.0),
                end: end("endNum", "endDate").unwrap_or(0.0),
                step: span.attr("groupInterval").and_then(|v| v.parse().ok()).filter(|n| *n > 0.0).unwrap_or(1.0),
                auto: (on("autoStart"), on("autoEnd")),
            })
        } else {
            Kind::Only
        };
        Some(Group { base: number("base").unwrap_or(usize::MAX), parent: number("par"), kind, items })
    }

    pub fn write(&self, system: DateSystem) -> Element {
        let x = |local: &str| Element::new(ns::X, local);
        let mut e = x("fieldGroup");
        if let Some(parent) = self.parent {
            e.set_attr("", "par", parent.to_string());
        }
        if self.items.is_empty() {
            return e;
        }
        e.set_attr("", "base", self.base.to_string());
        match &self.kind {
            Kind::Only => {}
            Kind::Picked(map) => {
                let mut list = x("discretePr").with_attr("", "count", map.len().to_string());
                map.iter().for_each(|i| {
                    list.push(x("x").with_attr("", "v", i.to_string()));
                });
                e.push(list);
            }
            Kind::Span(s) => {
                let mut span = x("rangePr");
                for (auto, k) in [(s.auto.0, "autoStart"), (s.auto.1, "autoEnd")] {
                    if !auto {
                        span.set_attr("", k, "0");
                    }
                }
                match s.unit {
                    Some(unit) => {
                        span.set_attr("", "groupBy", unit);
                        span.set_attr("", "startDate", write_date(s.start, system));
                        span.set_attr("", "endDate", write_date(s.end, system));
                    }
                    None => {
                        span.set_attr("", "startNum", office_core::model::format_number(s.start));
                        span.set_attr("", "endNum", office_core::model::format_number(s.end));
                    }
                }
                if s.step != 1.0 {
                    span.set_attr("", "groupInterval", office_core::model::format_number(s.step));
                }
                e.push(span);
            }
        }
        let mut list = x("groupItems").with_attr("", "count", self.items.len().to_string());
        self.items.iter().for_each(|i| {
            list.push(i.write(system));
        });
        e.push(list);
        e
    }

    pub fn discrete(&self) -> Option<&[u32]> {
        match &self.kind {
            Kind::Picked(map) => Some(map),
            _ => None,
        }
    }

    /// Which of its items a value goes in: the first is for what's before the start, and the last for
    /// what's past the end.
    pub fn place(&self, v: &Item, system: DateSystem) -> u32 {
        let Kind::Span(s) = &self.kind else { return 0 };
        let last = self.items.len().saturating_sub(1) as u32;
        let blank = || self.items.iter().position(|i| *i == Item::Blank).unwrap_or(0) as u32;
        let Some(n) = v.number() else { return blank() };
        if n < s.start {
            return 0;
        }
        if if s.unit.is_none() { n > s.end } else { n.floor() >= s.until() } {
            return last;
        }
        let at = match s.unit {
            None => {
                let steps = ((n - s.start) / s.step + 1e-9).floor();
                // The end itself is in the last group.
                steps.min(s.steps() - 1.0)
            }
            Some("days") if s.step > 1.0 => ((n - s.start) / s.step).floor(),
            Some(unit) => {
                let Some(d) = dates::from_serial(n, system) else { return 0 };
                f64::from(match unit {
                    "seconds" => d.second,
                    "minutes" => d.minute,
                    "hours" => d.hour,
                    "days" => BEFORE[(d.month as usize - 1).min(11)] + d.day.max(1) - 1,
                    "months" => d.month - 1,
                    "quarters" => (d.month - 1) / 3,
                    _ => (d.year - s.first_year(system)).max(0) as u32,
                })
            }
        };
        (at as u32 + 1).min(last)
    }

    /// A span's group, with its items.
    pub fn span(base: usize, s: Span, blanks: bool, system: DateSystem) -> Result<Group, String> {
        if s.unit.is_none_or(|u| u == "days") && s.steps() > MAX_GROUPS {
            return Err("That would make too many groups. Pick bigger steps.".into());
        }
        if s.start.is_nan() || s.end.is_nan() || s.end < s.start || s.step <= 0.0 {
            return Err("The end has to come after the start, and the step has to be more than 0".into());
        }
        let items = s.items(blanks, system);
        Ok(Group { base, parent: None, kind: Kind::Span(s), items })
    }

    /// Moves the ends that follow the source to what it has now.
    pub fn fit(&mut self, values: &[Item], used: Vec<bool>, system: DateSystem) {
        let Kind::Span(s) = &mut self.kind else { return };
        let was = s.clone();
        let mut now = values.iter().zip(used).filter(|(_, used)| *used).filter_map(|(v, _)| v.number());
        let Some(first) = now.next() else { return };
        let (min, max) = now.fold((first, first), |(a, b), n| (a.min(n), b.max(n)));
        let dates = s.unit.is_some();
        if s.auto.0 {
            s.start = if dates { min.floor() } else { min };
        }
        if s.auto.1 {
            s.end = if dates { max.floor() + 1.0 } else { max };
        }
        if *s == was {
            return;
        }
        let blanks = matches!(self.items.first(), Some(Item::Text(t)) if t.contains("(blank)"));
        let items = s.items(blanks, system);
        if items.len() == self.items.len() && !matches!(s.unit, None | Some("years")) && s.step == 1.0 {
            // The months and quarters a file has can be in another language.
            let last = items.len() - 1;
            (self.items[0], self.items[last]) = (items[0].clone(), items[last].clone());
        } else {
            self.items = items;
        }
    }

    /// Puts values that are in no group yet in one each of their own.
    pub fn take_in(&mut self, under: &[Item]) {
        let Kind::Picked(map) = &mut self.kind else { return };
        for v in under.iter().skip(map.len()) {
            map.push(self.items.len() as u32);
            self.items.push(v.clone());
        }
    }
}

impl Span {
    fn steps(&self) -> f64 {
        ((self.until() - self.start) / self.step - 1e-9).ceil().max(1.0)
    }

    /// Where it ends: for dates, the day after the last. A day someone typed as the end is in it.
    fn until(&self) -> f64 {
        if self.unit.is_some() && !self.auto.1 {
            self.end + 1.0
        } else {
            self.end
        }
    }

    fn first_year(&self, system: DateSystem) -> i32 {
        dates::from_serial(self.start, system).map_or(1900, |d| d.year)
    }

    fn items(&self, blanks: bool, system: DateSystem) -> Vec<Item> {
        let text = |t: String| Item::Text(t.into());
        let day = |n: f64| numfmt::format(&office_core::model::Value::Number(n), "m/d/yyyy", system).text;
        let show = |n: f64| numfmt::general(n);
        let or_blank = if blanks { " or (blank)" } else { "" };
        let mut out = Vec::new();
        let Some(unit) = self.unit else {
            out.push(text(format!("<{}{or_blank}", show(self.start))));
            let whole = self.start.fract() == 0.0 && self.step.fract() == 0.0;
            let steps = self.steps();
            let exact = ((self.end - self.start) / self.step).round() == steps && self.start + steps * self.step <= self.end + 1e-9;
            for i in 0..steps as u64 {
                let from = self.start + i as f64 * self.step;
                let to = from + self.step;
                let last = i as f64 + 1.0 == steps && exact;
                out.push(text(match whole {
                    // Steps of 1 each hold one number.
                    true if self.step == 1.0 && !last => show(from),
                    true if !last => format!("{}-{}", show(from), show(to - 1.0)),
                    _ => format!("{}-{}", show(from), show(to)),
                }));
            }
            out.push(text(format!(">{}", show(self.start + steps * self.step))));
            return out;
        };
        out.push(text(format!("<{}{or_blank}", day(self.start))));
        match unit {
            "seconds" | "minutes" => out.extend((0..60).map(|n| text(format!(":{n:02}")))),
            "hours" => {
                out.extend((0..24).map(|h| text(format!("{} {}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "AM" } else { "PM" }))))
            }
            "days" if self.step > 1.0 => {
                for i in 0..self.steps() as u64 {
                    let from = self.start + i as f64 * self.step;
                    out.push(text(format!("{} - {}", day(from), day((from + self.step - 1.0).min(self.until() - 1.0).max(from)))));
                }
            }
            "days" => {
                for (m, name) in MONTHS.iter().enumerate() {
                    let days = BEFORE.get(m + 1).copied().unwrap_or(366) - BEFORE[m];
                    out.extend((1..=days).map(|d| text(format!("{d}-{name}"))));
                }
            }
            "months" => out.extend(MONTHS.iter().map(|m| text((*m).into()))),
            "quarters" => out.extend((1..=4).map(|q| text(format!("Qtr{q}")))),
            _ => {
                let last = dates::from_serial((self.until() - 1.0).max(self.start), system).map_or(1900, |d| d.year);
                out.extend((self.first_year(system)..=last).map(|y| text(y.to_string())));
            }
        }
        out.push(text(format!(">{}", day(self.end))));
        out
    }
}

/// What a field of these groups is called, as Excel names it.
pub fn unit_name(unit: &str) -> &'static str {
    match unit {
        "seconds" => "Seconds",
        "minutes" => "Minutes",
        "hours" => "Hours",
        "days" => "Days",
        "months" => "Months",
        "quarters" => "Quarters",
        _ => "Years",
    }
}
