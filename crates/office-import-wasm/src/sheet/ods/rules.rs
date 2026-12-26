//! What may be typed in cells, conditional formats, and filters.

use std::collections::{BTreeMap, HashMap};

use super::super::book::*;
use super::super::rule::{self, Stop, Wanted, COMPARISONS};
use super::super::write;
use super::formula::{Names, Translator};
use super::style::Looks;
use super::{area_of, split_list};
use crate::odf::{color, Element};

/// Where each rule for typing is used on a sheet.
pub struct Checks<'a> {
    list: HashMap<&'a str, &'a Element>,
    /// By rule and columns: the areas so far, the last of which can go on.
    used: BTreeMap<(&'a str, u32, u32), Vec<Area>>,
}

impl<'a> Checks<'a> {
    pub fn new(sheet: &'a Element) -> Checks<'a> {
        let all = sheet.child("table:content-validations").into_iter().flat_map(|l| l.all("table:content-validation"));
        Checks { list: all.filter_map(|c| Some((c.attr("table:name")?, c))).collect(), used: BTreeMap::new() }
    }

    pub fn add(&mut self, name: &'a str, area: Area) {
        let areas = self.used.entry((name, area.left, area.right)).or_default();
        match areas.last_mut().filter(|a| a.bottom + 1 == area.top) {
            Some(last) => last.bottom = area.bottom,
            None => areas.push(area),
        }
    }

    /// The rules used since the last time, for a sheet.
    pub fn take(&mut self, names: &Names) -> Vec<Validation> {
        let mut by_name: BTreeMap<&str, Vec<Area>> = BTreeMap::new();
        for ((name, ..), areas) in std::mem::take(&mut self.used) {
            by_name.entry(name).or_default().extend(areas);
        }
        by_name.into_iter().filter_map(|(name, areas)| check(self.list.get(name)?, areas, names)).collect()
    }
}

/// How far a formula's relative references move, from the cell it was written for to the one Excel counts from.
fn shift(base: Option<&str>, areas: &[Area], names: &Names) -> (i64, i64) {
    let Some((_, base)) = base.and_then(|b| area_of(b, names)) else { return (0, 0) };
    let top = areas.iter().map(|a| a.top).min().unwrap_or(0) as i64;
    let left = areas.iter().map(|a| a.left).min().unwrap_or(0) as i64;
    (top - base.top as i64, left - base.left as i64)
}

fn words(e: Option<&Element>) -> [String; 2] {
    let Some(e) = e else { return Default::default() };
    let lines: Vec<String> = e.all("text:p").map(|p| p.text()).collect();
    [e.attr("table:title").unwrap_or("").to_string(), lines.join("\n")]
}

fn check(e: &Element, areas: Vec<Area>, names: &Names) -> Option<Validation> {
    let shift = shift(e.attr("table:base-cell-address"), &areas, names);
    let translator = Translator { names, shift };
    let (help, error) = (e.child("table:help-message"), e.child("table:error-message"));
    let mut out = Validation {
        areas,
        blank: e.attr("table:allow-empty-cell") != Some("false"),
        no_arrow: e.attr("table:display-list") == Some("none"),
        prompts: help.is_some_and(|h| h.attr("table:display") == Some("true")),
        alerts: error.is_none_or(|m| m.attr("table:display") != Some("false")),
        severity: match error.and_then(|m| m.attr("table:message-type")) {
            Some("warning") => 1,
            Some("information") => 2,
            _ => 0,
        },
        prompt: words(help),
        error: words(error),
        ..Validation::default()
    };
    if let Some(condition) = e.attr("table:condition") {
        let condition = condition.strip_prefix("of:").or_else(|| condition.strip_prefix("oooc:")).unwrap_or(condition);
        // One that can't be said lets anything in, but still shows its message.
        if let Some((kind, operator, formulas)) = allowed(condition, &translator) {
            (out.kind, out.operator, out.formulas) = (kind, operator, formulas);
        } else if !out.prompts {
            return None;
        }
    }
    Some(out)
}

/// What follows a name's opening bracket up to the one that closes it, in parts, and what's after.
fn inside<'t>(text: &'t str, name: &str) -> Option<(Vec<&'t str>, &'t str)> {
    let rest = text.trim().strip_prefix(name)?.trim_start().strip_prefix('(')?;
    let (mut parts, mut from, mut depth, mut quote) = (Vec::new(), 0, 0i32, None);
    for (at, c) in rest.char_indices() {
        match (c, quote) {
            (c, Some(q)) if c == q => quote = None,
            (_, Some(_)) => {}
            ('"' | '\'', None) => quote = Some(c),
            ('(' | '[' | '{', None) => depth += 1,
            (')', None) if depth == 0 => {
                parts.push(rest[from..at].trim());
                return Some((parts, rest[at + 1..].trim()));
            }
            (')' | ']' | '}', None) => depth -= 1,
            (',' | ';', None) if depth == 0 => {
                parts.push(rest[from..at].trim());
                from = at + 1;
            }
            _ => {}
        }
    }
    None
}

/// `>=5` as one of Excel's comparisons, by number, and what's compared with.
fn compared(text: &str) -> Option<(u8, &str)> {
    let text = text.trim();
    let signs = [(">=", 6), ("<=", 7), ("!=", 3), ("<>", 3), ("==", 2), ("=", 2), (">", 4), ("<", 5)];
    signs.iter().find_map(|(sign, n)| Some((*n, text.strip_prefix(sign)?.trim())))
}

/// A condition for what's typed: its kind and comparison, and what's compared with.
fn allowed(text: &str, translator: &Translator) -> Option<(u8, u8, [String; 2])> {
    let value = |t: &str| translator.translate(t, false, false);
    let pair = |parts: &[&str]| Some([value(parts.first()?)?, value(parts.get(1)?)?]);
    if let Some((parts, _)) = inside(text, "is-true-formula") {
        return Some((7, 0, [value(parts.first()?)?, String::new()]));
    }
    if let Some((parts, _)) = inside(text, "cell-content-is-in-list") {
        let list = if parts.iter().all(|p| p.starts_with('"')) {
            let items: Vec<String> = parts.iter().map(|p| p.trim_matches('"').replace("\"\"", "\"")).collect();
            // Excel has the items in one text, which a comma would cut and can't be long.
            let joined = items.join(",");
            if items.iter().any(|i| i.contains(',')) || !write::fits(&joined, 255) {
                return None;
            }
            super::super::formula::quoted(&joined)
        } else {
            value(parts.first()?)?
        };
        return Some((3, 0, [list, String::new()]));
    }
    for (name, operator) in [("cell-content-text-length-is-between", 0), ("cell-content-text-length-is-not-between", 1)] {
        if let Some((parts, _)) = inside(text, name) {
            return Some((6, operator, pair(&parts)?));
        }
    }
    if let Some((_, rest)) = inside(text, "cell-content-text-length") {
        let (operator, with) = compared(rest)?;
        return Some((6, operator, [value(with)?, String::new()]));
    }
    // A kind, `and`, and a comparison.
    let kinds = [
        ("cell-content-is-whole-number", 1),
        ("cell-content-is-decimal-number", 2),
        ("cell-content-is-date", 4),
        ("cell-content-is-time", 5),
    ];
    let (kind, rest) =
        kinds.iter().find_map(|(name, kind)| Some((*kind, inside(text, name)?.1.trim_start_matches("and").trim()))).unwrap_or((2, text));
    for (name, operator) in [("cell-content-is-between", 0), ("cell-content-is-not-between", 1)] {
        if let Some((parts, _)) = inside(rest, name) {
            return Some((kind, operator, pair(&parts)?));
        }
    }
    let (operator, with) = compared(inside(rest, "cell-content")?.1)?;
    Some((kind, operator, [value(with)?, String::new()]))
}

/// A sheet's conditional formats: those of a style's own (`style:map`), and LibreOffice's.
pub fn formats<'a>(s: &mut Sheet, table: &'a Element, names: &Names, looks: &mut Looks<'a>, book: &mut Book) {
    let mut priority = 0;
    let list = table.child("calcext:conditional-formats").into_iter().flat_map(|l| l.all("calcext:conditional-format"));
    for f in list {
        let Some(target) = f.attr("calcext:target-range-address") else { continue };
        let areas: Vec<Area> = split_list(target).iter().filter_map(|t| area_of(t, names)).map(|a| a.1).collect();
        if areas.is_empty() {
            continue;
        }
        let mut rules = Vec::new();
        for e in f.elements() {
            priority += 1;
            let shift = shift(e.attr("calcext:base-cell-address"), &areas, names);
            let translator = Translator { names, shift };
            let made = match e.name.as_str() {
                "calcext:condition" => condition(e.attr("calcext:value").unwrap_or(""), &translator, &areas),
                "calcext:date-is" => when(e.attr("calcext:date").unwrap_or(""), &areas),
                "calcext:color-scale" => {
                    let entries: Vec<&Element> = e.all("calcext:color-scale-entry").collect();
                    let stops: Option<Vec<Stop>> = entries.iter().map(|e| stop(e, &translator)).collect();
                    let colors: Option<Vec<Color>> =
                        entries.iter().map(|e| e.attr("calcext:color").and_then(color).map(Color::Rgb)).collect();
                    stops.zip(colors).and_then(|(s, c)| rule::scale(&s, &c))
                }
                "calcext:data-bar" => {
                    let entries: Option<Vec<Stop>> = e.all("calcext:formatting-entry").map(|e| stop(e, &translator)).collect();
                    let length = |name: &str, other: u8| e.attr(name).and_then(|v| v.parse::<f64>().ok()).map_or(other, |v| v as u8);
                    let lengths = (length("calcext:min-length", 0), length("calcext:max-length", 100));
                    let paint = e.attr("calcext:positive-color").and_then(color).unwrap_or([0x63, 0x8E, 0xC6]);
                    let ends = entries.and_then(|v| v.try_into().ok());
                    ends.and_then(|ends| rule::bar(&ends, lengths, Color::Rgb(paint), e.attr("calcext:show-value") != Some("false")))
                }
                "calcext:icon-set" => {
                    let stops: Option<Vec<Stop>> = e.all("calcext:formatting-entry").map(|e| stop(e, &translator)).collect();
                    let set = e.attr("calcext:icon-set-type").and_then(rule::icon_set);
                    set.zip(stops).and_then(|(set, stops)| rule::icons(set, &stops, e.attr("calcext:show-value") == Some("false"), false))
                }
                _ => None,
            };
            let Some((attrs, inner)) = made else { continue };
            let style = e.attr("calcext:apply-style-name").or_else(|| e.attr("calcext:style"));
            let change = style.and_then(|s| looks.change(looks.by_shown_name(s), book));
            // Only the first that's true counts here.
            rules.push(Rule { attrs, change, stop: style.is_some(), priority, inner });
        }
        s.conditionals.push(Conditional { areas, rules });
    }
    if table.child("calcext:conditional-formats").is_none() {
        by_style(s, table, names, looks, book);
    }
}

/// The older way: a cell style that names others for some values.
fn by_style<'a>(s: &mut Sheet, table: &'a Element, names: &Names, looks: &mut Looks<'a>, book: &mut Book) {
    let mut used: BTreeMap<&str, BTreeMap<(u32, u32), Vec<Area>>> = BTreeMap::new();
    let mut row = 0u32;
    for (r, _) in super::lines(table, true) {
        let count = super::repeat(r, "table:number-rows-repeated").min(ROWS.saturating_sub(row));
        if count == 0 {
            break;
        }
        let mut col = 0u32;
        for c in r.elements().filter(|c| c.name == "table:table-cell" || c.name == "table:covered-table-cell") {
            let across = super::repeat(c, "table:number-columns-repeated").min(COLS.saturating_sub(col));
            if across == 0 {
                break;
            }
            let style =
                c.attr("table:style-name").filter(|n| looks.styles.style("table-cell", n).is_some_and(|s| s.child("style:map").is_some()));
            if let Some(name) = style {
                let area = Area { top: row, left: col, bottom: row + count - 1, right: col + across - 1 };
                let areas = used.entry(name).or_default().entry((area.left, area.right)).or_default();
                match areas.last_mut().filter(|a| a.bottom + 1 == area.top) {
                    Some(last) => last.bottom = area.bottom,
                    None => areas.push(area),
                }
            }
            col += across;
        }
        row += count;
    }
    let mut priority = 0;
    for (name, areas) in used {
        let areas: Vec<Area> = areas.into_values().flatten().collect();
        let mut rules = Vec::new();
        let Some(style) = looks.styles.style("table-cell", name) else { continue };
        for m in style.all("style:map") {
            priority += 1;
            let translator = Translator { names, shift: shift(m.attr("style:base-cell-address"), &areas, names) };
            let text = m.attr("style:condition").unwrap_or("");
            let text = text.strip_prefix("of:").unwrap_or(text);
            let text = if let Some((parts, _)) = inside(text, "is-true-formula") {
                parts.first().map(|p| format!("formula-is({p})"))
            } else if let Some((_, rest)) = inside(text, "cell-content") {
                Some(rest.to_string())
            } else {
                text.strip_prefix("cell-content-is-").map(str::to_string)
            };
            let made = text.and_then(|t| condition(&t, &translator, &areas));
            let (Some((attrs, inner)), Some(to)) = (made, m.attr("style:apply-style-name")) else { continue };
            let change = looks.change(to, book);
            rules.push(Rule { attrs, change, stop: true, priority, inner });
        }
        s.conditionals.push(Conditional { areas, rules });
    }
}

/// A condition as a rule's attributes and formulas.
fn condition(text: &str, translator: &Translator, areas: &[Area]) -> Option<(String, String)> {
    let value = |t: &str| translator.translate(t, false, false);
    let formulas = |list: &[String]| list.iter().map(|f| format!("<formula>{}</formula>", write::formula(f))).collect::<String>();
    let expression = |f: String| Some(("type=\"expression\"".to_string(), formulas(&[f])));
    let first = Area::cell(areas.iter().map(|a| a.top).min()?, areas.iter().map(|a| a.left).min()?);
    if let Some((operator, with)) = compared(text) {
        let name = COMPARISONS[operator as usize];
        return Some((format!("type=\"cellIs\" operator=\"{name}\""), formulas(&[value(with)?])));
    }
    for name in ["formula-is", "is-true-formula"] {
        if text.trim_start().starts_with(name) {
            // A formula's own commas and semicolons stay.
            let all = text.trim().strip_prefix(name)?.trim().strip_prefix('(')?.strip_suffix(')')?;
            return expression(value(all)?);
        }
    }
    for (name, operator) in [("not-between", "notBetween"), ("between", "between")] {
        if let Some((parts, _)) = inside(text, name) {
            return Some((format!("type=\"cellIs\" operator=\"{operator}\""), formulas(&[value(parts.first()?)?, value(parts.get(1)?)?])));
        }
    }
    let texts = [
        ("begins-with", "LEFT({c},LEN({t}))={t}"),
        ("ends-with", "RIGHT({c},LEN({t}))={t}"),
        ("contains-text", "NOT(ISERROR(SEARCH({t},{c})))"),
        ("not-contains-text", "ISERROR(SEARCH({t},{c}))"),
    ];
    for (name, formula) in texts {
        if let Some((parts, _)) = inside(text, name) {
            return expression(formula.replace("{c}", &first.to_string()).replace("{t}", &value(parts.first()?)?));
        }
    }
    for (name, flags) in [("top-elements", 1), ("bottom-elements", 0), ("top-percent", 3), ("bottom-percent", 2)] {
        if let Some((parts, _)) = inside(text, name) {
            let n = parts.first()?.parse::<f64>().ok()?;
            return Some((rule::template(5, flags, n as u16)?, String::new()));
        }
    }
    let kind = match text.trim() {
        "unique" => 7,
        "duplicate" => 0x1B,
        "above-average" => 0x19,
        "below-average" => 0x1A,
        "above-equal-average" => 0x1D,
        "below-equal-average" => 0x1E,
        "is-error" => return expression(format!("ISERROR({first})")),
        "is-no-error" => return expression(format!("NOT(ISERROR({first}))")),
        _ => return None,
    };
    Some((rule::template(kind, 0, 0)?, String::new()))
}

/// A rule for a cell's date, `last-7-days`.
fn when(name: &str, areas: &[Area]) -> Option<(String, String)> {
    let c = Area::cell(areas.iter().map(|a| a.top).min()?, areas.iter().map(|a| a.left).min()?);
    let week = |by: i32| {
        format!("AND(TODAY()-ROUNDDOWN({c},0)>=WEEKDAY(TODAY())-7*({by})-7,TODAY()-ROUNDDOWN({c},0)<=WEEKDAY(TODAY())-7*({by})-1)")
    };
    let month = |by: i32| format!("AND(MONTH({c})=MONTH(EDATE(TODAY(),{by})),YEAR({c})=YEAR(EDATE(TODAY(),{by})))");
    let (period, formula) = match name {
        "today" => ("today", format!("FLOOR({c},1)=TODAY()")),
        "yesterday" => ("yesterday", format!("FLOOR({c},1)=TODAY()-1")),
        "tomorrow" => ("tomorrow", format!("FLOOR({c},1)=TODAY()+1")),
        "last-7-days" => ("last7Days", format!("AND(TODAY()-FLOOR({c},1)<=6,FLOOR({c},1)<=TODAY())")),
        "this-week" => ("thisWeek", week(0)),
        "last-week" => ("lastWeek", week(-1)),
        "next-week" => ("nextWeek", week(1)),
        "this-month" => ("thisMonth", month(0)),
        "last-month" => ("lastMonth", month(-1)),
        "next-month" => ("nextMonth", month(1)),
        "this-year" => return Some(("type=\"expression\"".into(), format!("<formula>YEAR({c})=YEAR(TODAY())</formula>"))),
        "last-year" => return Some(("type=\"expression\"".into(), format!("<formula>YEAR({c})=YEAR(TODAY())-1</formula>"))),
        "next-year" => return Some(("type=\"expression\"".into(), format!("<formula>YEAR({c})=YEAR(TODAY())+1</formula>"))),
        _ => return None,
    };
    Some((format!("type=\"timePeriod\" timePeriod=\"{period}\""), format!("<formula>{}</formula>", write::formula(&formula))))
}

fn stop(e: &Element, translator: &Translator) -> Option<Stop> {
    let value = e.attr("calcext:value").unwrap_or("0");
    let kind = match e.attr("calcext:type")? {
        "number" => 1,
        "minimum" | "auto-minimum" => 2,
        "maximum" | "auto-maximum" => 3,
        "percent" => 4,
        "percentile" => 5,
        "formula" => 7,
        _ => return None,
    };
    let formula = if kind == 7 { Some(translator.translate(value.trim_start_matches('='), false, false)?) } else { None };
    Some(Stop { kind, value: value.parse().unwrap_or(0.0), formula, included: true })
}

/// Sheets' filters, from the ranges that show buttons for them. A sheet has one.
pub fn filters(sheet: &Element, names: &Names) -> Vec<(String, Filter)> {
    let mut out: Vec<(String, Filter)> = Vec::new();
    for range in sheet.child("table:database-ranges").into_iter().flat_map(|l| l.all("table:database-range")) {
        if range.attr("table:display-filter-buttons") != Some("true") {
            continue;
        }
        let Some((name, area)) = range.attr("table:target-range-address").and_then(|a| area_of(a, names)) else { continue };
        if out.iter().any(|o| o.0 == name) {
            continue;
        }
        let mut columns: BTreeMap<u32, Vec<&Element>> = BTreeMap::new();
        let mut any = false;
        collect(range.child("table:filter"), &mut columns, &mut any, 0);
        // Excel's filters are of one column each, and all of them count.
        let columns = if any && columns.len() > 1 { BTreeMap::new() } else { columns };
        let columns = columns.into_iter().filter_map(|(n, list)| Some((n, column(&list, any)?))).collect();
        out.push((name, Filter { area: Some(area), columns }));
    }
    out
}

fn collect<'a>(e: Option<&'a Element>, out: &mut BTreeMap<u32, Vec<&'a Element>>, any: &mut bool, depth: usize) {
    for c in e.into_iter().flat_map(|e| e.elements()).filter(|_| depth < 16) {
        match c.name.as_str() {
            "table:filter-condition" => {
                if let Some(n) = c.attr("table:field-number").and_then(|n| n.parse::<u32>().ok()).filter(|n| *n < COLS) {
                    out.entry(n).or_default().push(c);
                }
            }
            "table:filter-or" => {
                *any |= c.elements().count() > 1;
                collect(Some(c), out, any, depth + 1);
            }
            _ => collect(Some(c), out, any, depth + 1),
        }
    }
}

fn column(list: &[&Element], any: bool) -> Option<String> {
    let mut wanted = Vec::new();
    for c in list {
        let items: Vec<&str> = c.all("table:filter-set-item").filter_map(|i| i.attr("table:value")).collect();
        let value = c.attr("table:value").unwrap_or("");
        let sign = match c.attr("table:operator")? {
            "=" if items.len() > 1 => {
                let filters: String = items
                    .iter()
                    .filter(|i| !i.is_empty())
                    .map(|i| format!("<filter val=\"{}\"/>", office_legacy::xml::escape(i)))
                    .collect();
                let blank = if items.contains(&"") { " blank=\"1\"" } else { "" };
                return Some(format!("<filters{blank}>{filters}</filters>"));
            }
            "=" => 2,
            "!=" => 5,
            "<" => 1,
            "<=" => 3,
            ">" => 4,
            ">=" => 6,
            "empty" => {
                wanted.push((2, Wanted::Blank));
                continue;
            }
            "!empty" => {
                wanted.push((5, Wanted::NotBlank));
                continue;
            }
            kind @ ("top values" | "bottom values" | "top percent" | "bottom percent") => {
                return Some(rule::top_filter(kind.starts_with("top"), kind.ends_with("percent"), value.parse().ok()?));
            }
            "contains" => {
                wanted.push((2, Wanted::Text(format!("*{value}*"))));
                continue;
            }
            "!contains" => {
                wanted.push((5, Wanted::Text(format!("*{value}*"))));
                continue;
            }
            "begins" => {
                wanted.push((2, Wanted::Text(format!("{value}*"))));
                continue;
            }
            "ends" => {
                wanted.push((2, Wanted::Text(format!("*{value}"))));
                continue;
            }
            _ => return None,
        };
        let value = items.first().copied().unwrap_or(value);
        wanted.push((sign, if value.is_empty() { Wanted::Blank } else { Wanted::Text(value.to_string()) }));
    }
    // Excel has room for two.
    (1..=2).contains(&wanted.len()).then(|| rule::custom_filter(&wanted, !any))
}
