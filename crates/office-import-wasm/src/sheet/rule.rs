//! Parts of conditional formats and filters that Excel's two binary formats number the same way.

use std::fmt::Write;

use office_legacy::xml::escape;

use super::book::Color;
use super::write::{self, number};

pub const COMPARISONS: [&str; 8] =
    ["between", "notBetween", "equal", "notEqual", "greaterThan", "lessThan", "greaterThanOrEqual", "lessThanOrEqual"];

const ICONS: [&str; 17] = [
    "3Arrows",
    "3ArrowsGray",
    "3Flags",
    "3TrafficLights1",
    "3TrafficLights2",
    "3Signs",
    "3Symbols",
    "3Symbols2",
    "4Arrows",
    "4ArrowsGray",
    "4RedToBlack",
    "4Rating",
    "4TrafficLights",
    "5Arrows",
    "5ArrowsGray",
    "5Rating",
    "5Quarters",
];

/// An icon set's number, by its name.
pub fn icon_set(name: &str) -> Option<usize> {
    ICONS.iter().position(|i| *i == name)
}

/// Where a scale, bar or icon starts: how it's worked out, its number or formula, and whether that
/// itself counts.
pub struct Stop {
    pub kind: u8,
    pub value: f64,
    pub formula: Option<String>,
    pub included: bool,
}

impl Stop {
    fn write(&self, out: &mut String) -> Option<()> {
        let kind = match self.kind {
            1 => "num",
            2 => "min",
            3 => "max",
            4 => "percent",
            5 => "percentile",
            7 => "formula",
            _ => return None,
        };
        let _ = write!(out, "<cfvo type=\"{kind}\"");
        match &self.formula {
            Some(f) => _ = write!(out, " val=\"{}\"", escape(f)),
            None if self.kind == 7 => return None,
            None if !matches!(self.kind, 2 | 3) => {
                out.push_str(" val=\"");
                number(out, if self.value.is_finite() { self.value } else { 0.0 });
                out.push('"');
            }
            None => {}
        }
        out.push_str(if self.included { "/>" } else { " gte=\"0\"/>" });
        Some(())
    }
}

fn stops(out: &mut String, list: &[Stop]) -> Option<()> {
    list.iter().try_for_each(|s| s.write(out))
}

/// A color scale's rule: its attributes and its inside.
pub fn scale(list: &[Stop], colors: &[Color]) -> Option<(String, String)> {
    if !(2..=3).contains(&list.len()) || list.len() != colors.len() {
        return None;
    }
    let mut out = String::from("<colorScale>");
    stops(&mut out, list)?;
    colors.iter().for_each(|c| write::color(&mut out, "color", *c));
    out.push_str("</colorScale>");
    Some(("type=\"colorScale\"".into(), out))
}

pub fn bar(ends: &[Stop; 2], lengths: (u8, u8), color: Color, shows_value: bool) -> Option<(String, String)> {
    let mut out = String::from("<dataBar");
    if lengths != (10, 90) && lengths.0 < lengths.1 && lengths.1 <= 100 {
        let _ = write!(out, " minLength=\"{}\" maxLength=\"{}\"", lengths.0, lengths.1);
    }
    out.push_str(if shows_value { ">" } else { " showValue=\"0\">" });
    stops(&mut out, ends)?;
    write::color(&mut out, "color", color);
    out.push_str("</dataBar>");
    Some(("type=\"dataBar\"".into(), out))
}

pub fn icons(set: usize, list: &[Stop], only: bool, reversed: bool) -> Option<(String, String)> {
    let name = ICONS.get(set)?;
    if !name.starts_with(&list.len().to_string()) {
        return None;
    }
    let mut out = format!("<iconSet iconSet=\"{name}\"");
    if only {
        out.push_str(" showValue=\"0\"");
    }
    if reversed {
        out.push_str(" reverse=\"1\"");
    }
    out.push('>');
    stops(&mut out, list)?;
    out.push_str("</iconSet>");
    Some(("type=\"iconSet\"".into(), out))
}

/// A rule that needs no formula, by the number of the menu item that made it. `flags` and `n` are its own.
pub fn template(kind: u16, flags: u16, n: u16) -> Option<String> {
    Some(match kind {
        5 => {
            let mut out = format!("type=\"top10\" rank=\"{}\"", n.clamp(1, 1000));
            if flags & 1 == 0 {
                out.push_str(" bottom=\"1\"");
            }
            if flags & 2 != 0 {
                out.push_str(" percent=\"1\"");
            }
            out
        }
        7 => "type=\"uniqueValues\"".into(),
        0x1B => "type=\"duplicateValues\"".into(),
        0x19 | 0x1A | 0x1D | 0x1E => {
            let mut out = String::from("type=\"aboveAverage\"");
            if matches!(kind, 0x1A | 0x1E) {
                out.push_str(" aboveAverage=\"0\"");
            }
            if matches!(kind, 0x1D | 0x1E) {
                out.push_str(" equalAverage=\"1\"");
            }
            if (1..=3).contains(&n) {
                let _ = write!(out, " stdDev=\"{n}\"");
            }
            out
        }
        _ => return None,
    })
}

/// What a filter compares a column with.
pub enum Wanted {
    Text(String),
    Blank,
    NotBlank,
}

/// A `filterColumn`'s inside for one or two comparisons, numbered less, equal, at most, greater, not
/// equal, at least.
pub fn custom_filter(list: &[(u8, Wanted)], both: bool) -> String {
    if let [(_, Wanted::Blank)] = list {
        return "<filters blank=\"1\"/>".into();
    }
    const SIGNS: [&str; 7] = ["", "lessThan", "", "lessThanOrEqual", "greaterThan", "notEqual", "greaterThanOrEqual"];
    let mut out = String::from(if both && list.len() > 1 { "<customFilters and=\"1\">" } else { "<customFilters>" });
    for (sign, wanted) in list {
        let (sign, text) = match wanted {
            Wanted::Text(text) => (SIGNS.get(*sign as usize).copied().unwrap_or(""), escape(text)),
            Wanted::Blank => ("", "".into()),
            Wanted::NotBlank => ("notEqual", " ".into()),
        };
        out.push_str("<customFilter");
        if !sign.is_empty() {
            let _ = write!(out, " operator=\"{sign}\"");
        }
        let _ = write!(out, " val=\"{text}\"/>");
    }
    out.push_str("</customFilters>");
    out
}

pub fn top_filter(top: bool, percent: bool, n: f64) -> String {
    let mut out = String::from("<top10");
    if !top {
        out.push_str(" top=\"0\"");
    }
    if percent {
        out.push_str(" percent=\"1\"");
    }
    out.push_str(" val=\"");
    number(&mut out, n);
    out.push_str("\"/>");
    out
}
