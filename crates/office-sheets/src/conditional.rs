//! Conditional formatting: a worksheet's rules, worked out against the values its cells hold.
//!
//! Rules come from `<conditionalFormatting>` and from the 2010 extension list
//! (`x14:conditionalFormatting`), which Excel uses for rules that refer to other sheets. All of
//! them are ordered by priority: where two rules set the same thing, the higher one wins, and a
//! rule with `stopIfTrue` ends the search when it applies. Nothing here changes the file; the
//! rules stay in the worksheet's markup, where [`crate::rules`] adds, changes and deletes them.

use std::cell::{Cell, OnceCell};
use std::collections::HashMap;

use office_core::drawing::{Color, Rgb};
use office_core::model::{format_number, Body, CellRef, Document, Range, Sheet, Value};
use office_core::xml::{ns, Element};
use office_engine::{FxBuildHasher, FxHashMap};

use crate::dates::DateSystem;
use crate::eval::{self, Book, V};
use crate::formula::{self, Expr, RefPart, Reference};
use crate::styles::{read_dxf, CellFormat, Dxf};
use crate::{DefinedName, FxHashSet, LookupKey};

/// What the rules that apply to a cell change about how it's drawn.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    /// Laid over the cell's own format.
    pub dxf: Dxf,
    pub bar: Option<Bar>,
    pub icon: Option<Icon>,
    /// A data bar or icon set that shows instead of the value.
    pub hide_value: bool,
}

/// A data bar: how far across the cell it reaches, from 0 to 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub len: f64,
    pub color: Color,
    pub gradient: bool,
}

/// An icon from one of Excel's icon sets: `index` counts up from the lowest band.
#[derive(Clone, Debug, PartialEq)]
pub struct Icon {
    pub set: String,
    pub index: usize,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum CfvoKind {
    Min,
    Max,
    AutoMin,
    AutoMax,
    Percent,
    Percentile,
    Num,
    Formula,
}

#[derive(Debug)]
enum CfvoVal {
    None,
    Num(f64),
    Formula(PreparsedFormula),
}

#[derive(Debug)]
struct Cfvo {
    kind: CfvoKind,
    val: CfvoVal,
    gte: bool,
    /// Cached threshold for non-relative CFVOs (`min`/`max`/`num`/`percent`/`percentile`/fixed formulas).
    cached: OnceCell<Option<f64>>,
}

impl Cfvo {
    fn is_relative(&self) -> bool {
        matches!(self.val, CfvoVal::Formula(PreparsedFormula::Relative(_) | PreparsedFormula::DeepRelative(_)))
    }

    fn has_fixed_formula(&self) -> bool {
        matches!(self.val, CfvoVal::Formula(PreparsedFormula::Fixed(_)))
    }

    fn has_cross_sheet_formula(&self) -> bool {
        matches!(&self.val, CfvoVal::Formula(PreparsedFormula::Fixed(e)) if expr_may_reference_other_sheet(e))
    }

    fn clear_cache(&mut self) {
        self.cached.take();
    }

    fn has_cache(&self) -> bool {
        self.cached.get().is_some()
    }
}

#[derive(Debug)]
enum Scale {
    Colors(Vec<Cfvo>, Vec<Color>),
    Bar {
        bounds: Box<(Cfvo, Cfvo)>,
        color: Option<Color>,
        min_len: f64,
        max_len: f64,
        show_value: bool,
        gradient: bool,
    },
    /// `custom` is each band's own icon, or none, when they aren't one set's.
    Icons {
        set: String,
        custom: Vec<Option<Icon>>,
        cfvos: Vec<Cfvo>,
        reverse: bool,
        show_value: bool,
    },
}

impl Scale {
    fn for_each_cfvo(&self, mut f: impl FnMut(&Cfvo)) {
        match self {
            Scale::Colors(cfvos, _) | Scale::Icons { cfvos, .. } => cfvos.iter().for_each(f),
            Scale::Bar { bounds, .. } => {
                f(&bounds.0);
                f(&bounds.1);
            }
        }
    }

    fn for_each_cfvo_mut(&mut self, mut f: impl FnMut(&mut Cfvo)) {
        match self {
            Scale::Colors(cfvos, _) | Scale::Icons { cfvos, .. } => cfvos.iter_mut().for_each(f),
            Scale::Bar { bounds, .. } => {
                f(&mut bounds.0);
                f(&mut bounds.1);
            }
        }
    }
}

fn expr_may_reference_other_sheet(expr: &Expr) -> bool {
    let mut stack = vec![expr];
    while let Some(node) = stack.pop() {
        match node {
            Expr::Ref(r) if r.sheet.is_some() => return true,
            Expr::Name(_) => return true,
            // A structured reference names a table, and the table can live on any sheet.
            Expr::Table(_) => return true,
            Expr::Call(name, args) => {
                if name.eq_ignore_ascii_case("INDIRECT") || name.eq_ignore_ascii_case("OFFSET") {
                    return true;
                }
                stack.extend(args.iter());
            }
            Expr::Neg(e) | Expr::Percent(e) => stack.push(e),
            Expr::Binary(_, a, b) => {
                stack.push(a);
                stack.push(b);
            }
            Expr::Array(rows) => {
                for row in rows {
                    stack.extend(row.iter());
                }
            }
            _ => {}
        }
    }
    false
}

#[derive(Debug)]
enum PreparsedFormula {
    /// Pure literal value (e.g. `0`, `2000`, `"foo"`, `TRUE`): O(1) without eval.
    Const(V),
    /// Parsed expression with no relative references: evaluate directly without shifting.
    Fixed(Expr),
    /// Parsed expression with relative references and bounded tree depth: shift AST in memory.
    Relative(Expr),
    /// Deep expression with relative references: use token-based `formula::shift` to avoid deep recursion.
    DeepRelative(String),
    /// Failed to parse at top-left (always evaluates to `#NAME?`).
    Invalid,
}

impl PreparsedFormula {
    fn from_src(src: &str) -> Self {
        let Ok(expr) = formula::parse(src) else {
            return Self::Invalid;
        };
        match &expr {
            Expr::Number(n) if n.is_finite() => Self::Const(V::Num(*n)),
            Expr::Text(t) => Self::Const(V::Text(t.as_str().into())),
            Expr::Bool(b) => Self::Const(V::Bool(*b)),
            _ if !expr_has_relative_ref(&expr) => Self::Fixed(expr),
            _ if expr_depth_exceeds(&expr, 64) => Self::DeepRelative(src.to_string()),
            _ => Self::Relative(expr),
        }
    }
}

fn expr_depth_exceeds(expr: &Expr, limit: usize) -> bool {
    let mut stack: Vec<(&Expr, usize)> = vec![(expr, 1)];
    while let Some((node, depth)) = stack.pop() {
        if depth > limit {
            return true;
        }
        match node {
            Expr::Neg(e) | Expr::Percent(e) => stack.push((e, depth + 1)),
            Expr::Binary(_, a, b) => {
                stack.push((a, depth + 1));
                stack.push((b, depth + 1));
            }
            Expr::Call(_, args) => {
                for a in args {
                    stack.push((a, depth + 1));
                }
            }
            Expr::Array(rows) => {
                for row in rows {
                    for e in row {
                        stack.push((e, depth + 1));
                    }
                }
            }
            _ => {}
        }
    }
    false
}

fn part_has_relative(p: &RefPart) -> bool {
    (p.row.is_some() && !p.row_abs) || (p.col.is_some() && !p.col_abs)
}

fn expr_has_relative_ref(expr: &Expr) -> bool {
    let mut stack = vec![expr];
    while let Some(node) = stack.pop() {
        match node {
            Expr::Ref(r) => {
                if part_has_relative(&r.start) || r.end.as_ref().is_some_and(part_has_relative) {
                    return true;
                }
            }
            Expr::Neg(e) | Expr::Percent(e) => stack.push(e),
            Expr::Binary(_, a, b) => {
                stack.push(a);
                stack.push(b);
            }
            Expr::Call(_, args) => stack.extend(args.iter()),
            Expr::Array(rows) => {
                for row in rows {
                    stack.extend(row.iter());
                }
            }
            _ => {}
        }
    }
    false
}

fn shift_ref_part(p: &RefPart, rows: i64, cols: i64) -> Option<RefPart> {
    let row = match p.row {
        Some(r) if !p.row_abs => Some(u32::try_from(r as i64 + rows).ok().filter(|&x| x <= 1_048_575)?),
        r => r,
    };
    let col = match p.col {
        Some(c) if !p.col_abs => Some(u32::try_from(c as i64 + cols).ok().filter(|&x| x <= 16_383)?),
        c => c,
    };
    Some(RefPart { row, col, ..*p })
}

fn shift_expr(expr: &Expr, rows: i64, cols: i64) -> Expr {
    match expr {
        Expr::Ref(r) => {
            let start = shift_ref_part(&r.start, rows, cols);
            let end = match &r.end {
                Some(e) => shift_ref_part(e, rows, cols).map(Some),
                None => Some(None),
            };
            match (start, end) {
                (Some(s), Some(e)) => Expr::Ref(Reference { sheet: r.sheet.clone(), start: s, end: e }),
                _ => Expr::Error("#REF!".into()),
            }
        }
        Expr::Neg(e) => Expr::Neg(Box::new(shift_expr(e, rows, cols))),
        Expr::Percent(e) => Expr::Percent(Box::new(shift_expr(e, rows, cols))),
        Expr::Binary(op, a, b) => Expr::Binary(*op, Box::new(shift_expr(a, rows, cols)), Box::new(shift_expr(b, rows, cols))),
        Expr::Call(name, args) => Expr::Call(name.clone(), args.iter().map(|a| shift_expr(a, rows, cols)).collect()),
        Expr::Array(rows_expr) => {
            Expr::Array(rows_expr.iter().map(|row| row.iter().map(|e| shift_expr(e, rows, cols)).collect()).collect())
        }
        other => other.clone(),
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum CellOp {
    Equal,
    NotEqual,
    GreaterThan,
    LessThan,
    GreaterThanOrEqual,
    LessThanOrEqual,
    Between,
    NotBetween,
    Other,
}

#[derive(Debug)]
enum RuleKind {
    Expression,
    CellIs(CellOp),
    ContainsText(String),
    NotContainsText(String),
    BeginsWith(String),
    EndsWith(String),
    ContainsBlanks,
    NotContainsBlanks,
    ContainsErrors,
    NotContainsErrors,
    TimePeriod,
    DuplicateValues,
    UniqueValues,
    Top10 { rank: f64, percent: bool, bottom: bool },
    AboveAverage { devs: f64, equal: bool, above: bool },
    Scale,
    Other,
}

#[derive(Debug)]
struct Rule {
    kind: RuleKind,
    formulas: Vec<PreparsedFormula>,
    ranges: Vec<Range>,
    /// Bounding box enclosing all `ranges`, for fast O(1) rejection.
    bounds: Range,
    top_left: CellRef,
    priority: i64,
    stop: bool,
    dxf: Option<Dxf>,
    scale: Option<Scale>,
    has_fixed_formula_cfvo: bool,
    has_cross_sheet_formula_cfvo: bool,
    /// The numbers in the rule's ranges, sorted, for rules that look at the whole range.
    numbers: OnceCell<Vec<f64>>,
    /// Cached `(mean, sd)` of `numbers`, for `aboveAverage` rules.
    stats: OnceCell<(f64, f64)>,
    /// How often each value appears in the rule's ranges, for duplicate and unique rules.
    counts: OnceCell<FxHashMap<String, usize>>,
}

impl Rule {
    fn contains(&self, at: CellRef) -> bool {
        self.bounds.contains(at) && (self.ranges.len() == 1 || self.ranges.iter().any(|g| g.contains(at)))
    }

    fn intersects_range(&self, r: &Range) -> bool {
        ranges_overlap(&self.bounds, r) && (self.ranges.len() == 1 || self.ranges.iter().any(|g| ranges_overlap(g, r)))
    }

    fn has_populated_value_cache(&self) -> bool {
        if self.numbers.get().is_some() || self.stats.get().is_some() || self.counts.get().is_some() {
            return true;
        }
        let mut any = false;
        if let Some(scale) = &self.scale {
            scale.for_each_cfvo(|c| any |= c.has_cache());
        }
        any
    }

    fn clear_value_caches(&mut self) {
        self.numbers.take();
        self.stats.take();
        self.counts.take();
        if let Some(scale) = &mut self.scale {
            scale.for_each_cfvo_mut(Cfvo::clear_cache);
        }
    }

    fn clear_formula_cfvo_caches(&mut self, cross_sheet_only: bool) {
        if let Some(scale) = &mut self.scale {
            scale.for_each_cfvo_mut(|c| {
                if if cross_sheet_only { c.has_cross_sheet_formula() } else { c.has_fixed_formula() } {
                    c.clear_cache();
                }
            });
        }
    }
}

fn ranges_overlap(a: &Range, b: &Range) -> bool {
    a.start.row <= b.end.row && b.start.row <= a.end.row && a.start.col <= b.end.col && b.start.col <= a.end.col
}

fn union_range(a: Range, b: Range) -> Range {
    Range {
        start: CellRef::new(a.start.row.min(b.start.row), a.start.col.min(b.start.col)),
        end: CellRef::new(a.end.row.max(b.end.row), a.end.col.max(b.end.col)),
    }
}

/// How many columns or rows a rule may span and still be indexed per column or per row.
const MAX_INDEX_SPAN: u32 = 8;

/// A worksheet's conditional formatting rules, ready to work out cell by cell.
pub struct Rules {
    rules: Vec<Rule>,
    sheet: usize,
    now: Option<f64>,
    /// Sheet-wide bounding box of all rule ranges, for O(1) rejection outside all CF rules.
    bounds: Option<Range>,
    /// True when spatial buckets (`by_col`, `by_row`, `wide`) are populated (`rules.len() > 4`).
    indexed: bool,
    by_col: FxHashMap<u32, Vec<u32>>,
    by_row: FxHashMap<u32, Vec<u32>>,
    wide: Vec<u32>,
    /// True when any rule has populated value-derived caches (`numbers`, `stats`, `counts`, CFVO).
    any_value_cache: Cell<bool>,
}

fn children<'a>(el: &'a Element, local: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
    el.elements().filter(move |e| e.local == local)
}

fn child<'a>(el: &'a Element, local: &str) -> Option<&'a Element> {
    el.elements().find(|e| e.local == local)
}

fn read_cfvo(el: &Element) -> Cfvo {
    let kind = match el.attr("type").unwrap_or("num") {
        "min" => CfvoKind::Min,
        "max" => CfvoKind::Max,
        "autoMin" => CfvoKind::AutoMin,
        "autoMax" => CfvoKind::AutoMax,
        "percent" => CfvoKind::Percent,
        "percentile" => CfvoKind::Percentile,
        "formula" => CfvoKind::Formula,
        _ => CfvoKind::Num,
    };
    let raw_val = el.attr("val").map(str::to_string).or_else(|| child(el, "f").map(Element::text));
    let val = match raw_val.as_deref() {
        None => CfvoVal::None,
        Some(src) => match src.trim().parse::<f64>() {
            Ok(n) => CfvoVal::Num(n),
            Err(_) => CfvoVal::Formula(PreparsedFormula::from_src(src)),
        },
    };
    Cfvo { kind, val, gte: el.attr("gte").is_none_or(|v| v != "0" && v != "false"), cached: OnceCell::new() }
}

fn read_scale(el: &Element, kind: &str) -> Option<Scale> {
    let body = child(el, kind)?;
    let cfvos: Vec<Cfvo> = children(body, "cfvo").map(read_cfvo).collect();
    let on = |k: &str, default: bool| body.attr(k).map_or(default, |v| v == "1" || v == "true");
    let num = |k: &str, default: f64| body.attr(k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(default);
    match kind {
        "colorScale" => {
            let colors: Vec<Color> = children(body, "color").filter_map(office_core::formats::xlsx::read_color).collect();
            (cfvos.len() >= 2 && colors.len() == cfvos.len()).then_some(Scale::Colors(cfvos, colors))
        }
        "dataBar" => {
            let color = children(body, "color").find_map(office_core::formats::xlsx::read_color);
            let mut it = cfvos.into_iter();
            let lo = it.next().unwrap_or(Cfvo { kind: CfvoKind::Min, val: CfvoVal::None, gte: true, cached: OnceCell::new() });
            let hi = it.next().unwrap_or(Cfvo { kind: CfvoKind::Max, val: CfvoVal::None, gte: true, cached: OnceCell::new() });
            Some(Scale::Bar {
                bounds: Box::new((lo, hi)),
                color,
                min_len: num("minLength", 10.0),
                max_len: num("maxLength", 90.0),
                show_value: on("showValue", true),
                gradient: on("gradient", true),
            })
        }
        "iconSet" => Some(Scale::Icons {
            set: body.attr("iconSet").unwrap_or("3TrafficLights1").to_string(),
            custom: children(body, "cfIcon")
                .map(|el| {
                    let set = el.attr("iconSet").filter(|set| *set != "NoIcons")?.to_string();
                    Some(Icon { set, index: el.attr("iconId")?.parse().ok()? })
                })
                .collect(),
            cfvos,
            reverse: on("reverse", false),
            show_value: on("showValue", true),
        }),
        _ => None,
    }
}

fn read_rule(el: &Element, sqref: &str, doc: &Document) -> Option<Rule> {
    let raw_kind = el.attr("type")?;
    let flag = |k: &str, default: bool| el.attr(k).map_or(default, |v| v == "1" || v == "true");
    let dxf = match el.attr("dxfId").and_then(|v| v.parse::<usize>().ok()) {
        Some(i) => crate::excel(doc).and_then(|x| x.styles.dxf(i)).cloned(),
        None => child(el, "dxf").map(read_dxf),
    };
    let formulas =
        el.elements().filter(|e| e.local == "formula" || e.local == "f").map(|e| PreparsedFormula::from_src(&e.text())).collect();
    let ranges: Vec<Range> = sqref.split_whitespace().filter_map(|r| Range::parse(r.trim_start_matches('$'))).collect();
    if ranges.is_empty() {
        return None;
    }
    let bounds = ranges.iter().copied().reduce(union_range).unwrap();
    let top_left = ranges[0].start;
    let scale = read_scale(el, raw_kind);
    let mut has_fixed_formula_cfvo = false;
    let mut has_cross_sheet_formula_cfvo = false;
    if let Some(sc) = &scale {
        sc.for_each_cfvo(|c| {
            has_fixed_formula_cfvo |= c.has_fixed_formula();
            has_cross_sheet_formula_cfvo |= c.has_cross_sheet_formula();
        });
    }
    let kind = match raw_kind {
        "expression" => RuleKind::Expression,
        "cellIs" => RuleKind::CellIs(match el.attr("operator").unwrap_or("equal") {
            "equal" => CellOp::Equal,
            "notEqual" => CellOp::NotEqual,
            "greaterThan" => CellOp::GreaterThan,
            "lessThan" => CellOp::LessThan,
            "greaterThanOrEqual" => CellOp::GreaterThanOrEqual,
            "lessThanOrEqual" => CellOp::LessThanOrEqual,
            "between" => CellOp::Between,
            "notBetween" => CellOp::NotBetween,
            _ => CellOp::Other,
        }),
        "containsText" => RuleKind::ContainsText(el.attr("text").unwrap_or_default().to_lowercase()),
        "notContainsText" => RuleKind::NotContainsText(el.attr("text").unwrap_or_default().to_lowercase()),
        "beginsWith" => RuleKind::BeginsWith(el.attr("text").unwrap_or_default().to_lowercase()),
        "endsWith" => RuleKind::EndsWith(el.attr("text").unwrap_or_default().to_lowercase()),
        "containsBlanks" => RuleKind::ContainsBlanks,
        "notContainsBlanks" => RuleKind::NotContainsBlanks,
        "containsErrors" => RuleKind::ContainsErrors,
        "notContainsErrors" => RuleKind::NotContainsErrors,
        "timePeriod" => RuleKind::TimePeriod,
        "duplicateValues" => RuleKind::DuplicateValues,
        "uniqueValues" => RuleKind::UniqueValues,
        "top10" => RuleKind::Top10 {
            rank: el.attr("rank").and_then(|r| r.parse::<f64>().ok()).unwrap_or(10.0),
            percent: flag("percent", false),
            bottom: flag("bottom", false),
        },
        "aboveAverage" => RuleKind::AboveAverage {
            devs: el.attr("stdDev").and_then(|d| d.parse::<f64>().ok()).unwrap_or(0.0),
            equal: flag("equalAverage", false),
            above: flag("aboveAverage", true),
        },
        "colorScale" | "dataBar" | "iconSet" => RuleKind::Scale,
        _ => RuleKind::Other,
    };
    Some(Rule {
        kind,
        formulas,
        ranges,
        bounds,
        top_left,
        priority: el.attr("priority").and_then(|v| v.parse().ok()).unwrap_or(i64::MAX),
        stop: flag("stopIfTrue", false),
        dxf,
        scale,
        has_fixed_formula_cfvo,
        has_cross_sheet_formula_cfvo,
        numbers: OnceCell::new(),
        stats: OnceCell::new(),
        counts: OnceCell::new(),
    })
}

pub(crate) fn sheets(doc: &Document) -> &[Sheet] {
    match &doc.body {
        Body::Workbook { sheets } => sheets,
        _ => &[],
    }
}

impl Rules {
    pub fn read(doc: &Document, sheet: usize, now: Option<f64>) -> Rules {
        let mut rules = Vec::new();
        let root = sheets(doc).get(sheet).and_then(|s| s.origin.get());
        if let Some(root) = root {
            // The 2010 extension can say more about a data bar the main rule already draws.
            let mut bars: HashMap<String, &Element> = HashMap::new();
            let mut ext_rules = Vec::new();
            for ext in root.child(ns::X, "extLst").into_iter().flat_map(Element::elements) {
                for list in children(ext, "conditionalFormattings") {
                    for cf in children(list, "conditionalFormatting") {
                        let sqref = child(cf, "sqref").map(Element::text).unwrap_or_default();
                        for el in children(cf, "cfRule") {
                            if let (Some("dataBar"), Some(id)) = (el.attr("type"), el.attr("id")) {
                                bars.insert(id.to_string(), el);
                            } else {
                                ext_rules.push((el, sqref.clone()));
                            }
                        }
                    }
                }
            }
            for cf in root.children_named(ns::X, "conditionalFormatting") {
                let sqref = cf.attr("sqref").unwrap_or_default();
                for el in cf.children_named(ns::X, "cfRule") {
                    let Some(mut rule) = read_rule(el, sqref, doc) else { continue };
                    let ext_id = el.descendant("http://schemas.microsoft.com/office/spreadsheetml/2009/9/main", "id").map(Element::text);
                    if let (Some(Scale::Bar { min_len, max_len, gradient, .. }), Some(ext)) =
                        (&mut rule.scale, ext_id.and_then(|id| bars.get(&id)).and_then(|e| child(e, "dataBar")))
                    {
                        let num = |k: &str, d: f64| ext.attr(k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(d);
                        *min_len = num("minLength", 0.0);
                        *max_len = num("maxLength", 100.0);
                        *gradient = ext.attr("gradient").is_none_or(|v| v != "0" && v != "false");
                    }
                    rules.push(rule);
                }
            }
            rules.extend(ext_rules.into_iter().filter_map(|(el, sqref)| read_rule(el, &sqref, doc)));
        }
        rules.sort_by_key(|r| r.priority);
        let bounds = rules.iter().map(|r| r.bounds).reduce(union_range);
        let indexed = rules.len() > 4;
        let mut by_col: FxHashMap<u32, Vec<u32>> = FxHashMap::default();
        let mut by_row: FxHashMap<u32, Vec<u32>> = FxHashMap::default();
        let mut wide: Vec<u32> = Vec::new();
        if indexed {
            for (idx, rule) in rules.iter().enumerate() {
                let id = idx as u32;
                let row_span = rule.bounds.end.row.saturating_sub(rule.bounds.start.row).saturating_add(1);
                let col_span = rule.bounds.end.col.saturating_sub(rule.bounds.start.col).saturating_add(1);
                if row_span <= MAX_INDEX_SPAN {
                    for range in &rule.ranges {
                        for r in range.start.row..=range.end.row {
                            let list = by_row.entry(r).or_default();
                            if list.last().copied() != Some(id) {
                                list.push(id);
                            }
                        }
                    }
                } else if col_span <= MAX_INDEX_SPAN {
                    for range in &rule.ranges {
                        for c in range.start.col..=range.end.col {
                            let list = by_col.entry(c).or_default();
                            if list.last().copied() != Some(id) {
                                list.push(id);
                            }
                        }
                    }
                } else {
                    wide.push(id);
                }
            }
        }
        Rules { rules, sheet, now, bounds, indexed, by_col, by_row, wide, any_value_cache: Cell::new(false) }
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// True if any rule overlaps the half-open viewport rectangle `r0..r1, c0..c1`.
    pub(crate) fn intersects_rect(&self, r0: u32, r1: u32, c0: u32, c1: u32) -> bool {
        if self.rules.is_empty() || r0 >= r1 || c0 >= c1 {
            return false;
        }
        let rect = Range { start: CellRef::new(r0, c0), end: CellRef::new(r1 - 1, c1 - 1) };
        let Some(bounds) = self.bounds else { return false };
        if !ranges_overlap(&bounds, &rect) {
            return false;
        }
        self.rules.iter().any(|r| r.intersects_range(&rect))
    }

    /// True when any rule currently holds value-derived caches (`numbers`, `stats`, `counts`, or
    /// cached CFVO thresholds). Pure formula/cellIs/text rules never populate these caches.
    pub(crate) fn has_populated_value_caches(&self) -> bool {
        self.any_value_cache.get()
    }

    /// Invalidates value-derived caches only for rules affected by edits to `cells` (or `ranges`)
    /// on this sheet, keeping parsed rules, formulas, CFVOs, and spatial indexes intact.
    pub(crate) fn invalidate_cells_and_ranges(&mut self, cells: &[CellRef], ranges: &[Range]) {
        if !self.any_value_cache.get() {
            return;
        }
        let mut any_left = false;
        for rule in &mut self.rules {
            if !rule.has_populated_value_cache() {
                continue;
            }
            let touched = cells.iter().any(|&at| rule.contains(at)) || ranges.iter().any(|r| rule.intersects_range(r));
            if touched {
                rule.clear_value_caches();
            } else if rule.has_fixed_formula_cfvo {
                rule.clear_formula_cfvo_caches(false);
            }
            any_left |= rule.has_populated_value_cache();
        }
        self.any_value_cache.set(any_left);
    }

    /// Conservatively invalidates only cross-sheet formula CFVO thresholds when another sheet's
    /// cell values change, leaving all other rules and caches untouched.
    pub(crate) fn invalidate_cross_sheet_values(&mut self) {
        if !self.any_value_cache.get() {
            return;
        }
        let mut any_left = false;
        for rule in &mut self.rules {
            if !rule.has_populated_value_cache() {
                continue;
            }
            if rule.has_cross_sheet_formula_cfvo {
                rule.clear_formula_cfvo_caches(true);
            }
            any_left |= rule.has_populated_value_cache();
        }
        self.any_value_cache.set(any_left);
    }

    /// Clears all value-derived caches on this sheet while keeping parsed rules and indexes intact.
    pub(crate) fn invalidate_all_values(&mut self) {
        if !self.any_value_cache.get() {
            return;
        }
        for rule in &mut self.rules {
            rule.clear_value_caches();
        }
        self.any_value_cache.set(false);
    }

    /// The ranges of rules that can apply to a cell with nothing in it.
    pub fn blank_ranges(&self) -> impl Iterator<Item = &Range> {
        self.rules
            .iter()
            .filter(|r| {
                matches!(
                    r.kind,
                    RuleKind::ContainsBlanks
                        | RuleKind::Expression
                        | RuleKind::CellIs(_)
                        | RuleKind::NotContainsText(_)
                        | RuleKind::NotContainsErrors
                )
            })
            .flat_map(|r| r.ranges.iter())
    }

    /// What the rules do to the cell at `at`, if any apply.
    pub fn look(&self, doc: &Document, at: CellRef) -> Option<Look> {
        let mut book = self.book(doc);
        self.look_with_book(doc, &mut book, at)
    }

    fn apply_rule(&self, doc: &Document, book: &mut Stored<'_>, rule: &Rule, at: CellRef, out: &mut Option<Look>) -> bool {
        let applied = match &rule.scale {
            Some(scale) => self.scaled(doc, book, rule, scale, at, out),
            None => {
                let hit = self.applies(doc, book, rule, at);
                if hit {
                    if let Some(d) = &rule.dxf {
                        layer(&mut out.get_or_insert_with(Look::default).dxf, d);
                    }
                }
                hit
            }
        };
        applied && rule.stop
    }

    /// Evaluates conditional formatting for `at` reusing a shared [`Stored`] evaluation context
    /// across a whole viewport paint (sharing sheet extents, lookup indexes, and equality-aggregates).
    pub(crate) fn look_with_book(&self, doc: &Document, book: &mut Stored<'_>, at: CellRef) -> Option<Look> {
        let bounds = self.bounds?;
        if !bounds.contains(at) {
            return None;
        }
        let mut out: Option<Look> = None;
        if !self.indexed {
            for rule in &self.rules {
                if rule.contains(at) && self.apply_rule(doc, book, rule, at, &mut out) {
                    break;
                }
            }
            return out;
        }
        let c_slice = self.by_col.get(&at.col).map(Vec::as_slice).unwrap_or(&[]);
        let r_slice = self.by_row.get(&at.row).map(Vec::as_slice).unwrap_or(&[]);
        let w_slice = self.wide.as_slice();
        let non_empty = usize::from(!c_slice.is_empty()) + usize::from(!r_slice.is_empty()) + usize::from(!w_slice.is_empty());
        if non_empty == 0 {
            return None;
        }
        if non_empty == 1 {
            let only = if !c_slice.is_empty() {
                c_slice
            } else if !r_slice.is_empty() {
                r_slice
            } else {
                w_slice
            };
            for &idx in only {
                let rule = &self.rules[idx as usize];
                if rule.contains(at) && self.apply_rule(doc, book, rule, at, &mut out) {
                    break;
                }
            }
            return out;
        }
        let (mut ic, mut ir, mut iw) = (0usize, 0usize, 0usize);
        let mut last = u32::MAX;
        loop {
            let nc = c_slice.get(ic).copied().unwrap_or(u32::MAX);
            let nr = r_slice.get(ir).copied().unwrap_or(u32::MAX);
            let nw = w_slice.get(iw).copied().unwrap_or(u32::MAX);
            let next = nc.min(nr).min(nw);
            if next == u32::MAX {
                break;
            }
            if nc == next {
                ic += 1;
            }
            if nr == next {
                ir += 1;
            }
            if nw == next {
                iw += 1;
            }
            if next == last {
                continue;
            }
            last = next;
            let rule = &self.rules[next as usize];
            if rule.contains(at) && self.apply_rule(doc, book, rule, at, &mut out) {
                break;
            }
        }
        out
    }

    pub(crate) fn book<'a>(&self, doc: &'a Document) -> Stored<'a> {
        Stored::new(doc, self.sheet, self.now)
    }

    fn formula(&self, book: &mut Stored, rule: &Rule, i: usize, at: CellRef) -> V {
        match rule.formulas.get(i) {
            None => V::Err("#N/A"),
            Some(f) => eval_preparsed(f, book, rule.top_left, at),
        }
    }

    fn applies(&self, doc: &Document, book: &mut Stored, rule: &Rule, at: CellRef) -> bool {
        let Some(sheet) = sheets(doc).get(self.sheet) else { return false };
        let value = V::from_value(sheet.value(at));
        let text = || text_of(&value).to_lowercase();
        match &rule.kind {
            RuleKind::Expression | RuleKind::TimePeriod => truthy(&self.formula(book, rule, 0, at)),
            RuleKind::CellIs(op) => {
                let a = self.formula(book, rule, 0, at);
                let cmp = |b: &V| compare(&value, b);
                use std::cmp::Ordering::*;
                match op {
                    CellOp::Equal => cmp(&a) == Some(Equal),
                    CellOp::NotEqual => matches!(cmp(&a), Some(Less | Greater)),
                    CellOp::GreaterThan => cmp(&a) == Some(Greater),
                    CellOp::LessThan => cmp(&a) == Some(Less),
                    CellOp::GreaterThanOrEqual => matches!(cmp(&a), Some(Greater | Equal)),
                    CellOp::LessThanOrEqual => matches!(cmp(&a), Some(Less | Equal)),
                    CellOp::Between | CellOp::NotBetween => {
                        let b = self.formula(book, rule, 1, at);
                        let (lo, hi) = if compare(&a, &b) == Some(Greater) { (b, a) } else { (a, b) };
                        let (Some(from), Some(to)) = (cmp(&lo), cmp(&hi)) else { return false };
                        let inside = from != Less && to != Greater;
                        inside == (*op == CellOp::Between)
                    }
                    CellOp::Other => false,
                }
            }
            RuleKind::ContainsText(needle) => !matches!(value, V::Err(_)) && text().contains(needle.as_str()),
            RuleKind::NotContainsText(needle) => !text().contains(needle.as_str()),
            RuleKind::BeginsWith(needle) => !matches!(value, V::Err(_)) && text().starts_with(needle.as_str()),
            RuleKind::EndsWith(needle) => !matches!(value, V::Err(_)) && text().ends_with(needle.as_str()),
            RuleKind::ContainsBlanks => text_of(&value).trim().is_empty(),
            RuleKind::NotContainsBlanks => !text_of(&value).trim().is_empty(),
            RuleKind::ContainsErrors => matches!(value, V::Err(_)),
            RuleKind::NotContainsErrors => !matches!(value, V::Err(_)),
            RuleKind::DuplicateValues | RuleKind::UniqueValues => {
                let Some(key) = key_of(sheet.value(at)) else { return false };
                let counts = rule.counts.get_or_init(|| {
                    self.any_value_cache.set(true);
                    let mut m = FxHashMap::default();
                    each_value(sheet, rule, |v| {
                        if let Some(k) = key_of(v) {
                            *m.entry(k).or_insert(0) += 1;
                        }
                    });
                    m
                });
                let n = counts.get(&key).copied().unwrap_or(0);
                (n > 1) == matches!(rule.kind, RuleKind::DuplicateValues)
            }
            RuleKind::Top10 { rank, percent, bottom } => {
                let V::Num(v) = value else { return false };
                let nums = self.numbers(sheet, rule);
                if nums.is_empty() {
                    return false;
                }
                let n = if *percent { (nums.len() as f64 * rank / 100.0).floor().max(1.0) } else { rank.max(1.0) };
                let n = (n as usize).min(nums.len());
                if *bottom {
                    v <= nums[n - 1]
                } else {
                    v >= nums[nums.len() - n]
                }
            }
            RuleKind::AboveAverage { devs, equal, above } => {
                let V::Num(v) = value else { return false };
                let nums = self.numbers(sheet, rule);
                if nums.is_empty() {
                    return false;
                }
                let &(mean, sd) = rule.stats.get_or_init(|| {
                    self.any_value_cache.set(true);
                    let mean = nums.iter().sum::<f64>() / nums.len() as f64;
                    let sd = (nums.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / nums.len() as f64).sqrt();
                    (mean, sd)
                });
                if *above {
                    let edge = mean + devs * sd;
                    v > edge || (*equal && v == edge)
                } else {
                    let edge = mean - devs * sd;
                    v < edge || (*equal && v == edge)
                }
            }
            RuleKind::Scale | RuleKind::Other => false,
        }
    }

    fn numbers<'a>(&self, sheet: &Sheet, rule: &'a Rule) -> &'a [f64] {
        rule.numbers.get_or_init(|| {
            self.any_value_cache.set(true);
            let mut out = Vec::new();
            each_value(sheet, rule, |v| {
                if let Value::Number(n) = v {
                    out.push(*n);
                }
            });
            out.sort_by(f64::total_cmp);
            out
        })
    }

    /// Color scales, data bars and icon sets: placed by where the cell's number falls in its range.
    fn scaled(&self, doc: &Document, book: &mut Stored, rule: &Rule, scale: &Scale, at: CellRef, out: &mut Option<Look>) -> bool {
        let Some(sheet) = sheets(doc).get(self.sheet) else { return false };
        let Value::Number(v) = *sheet.value(at) else { return false };
        let nums = self.numbers(sheet, rule);
        let paint = |c: &Color| c.resolve(&|n| doc.theme.as_ref()?.scheme_color(n)).rgb;
        match scale {
            Scale::Colors(cfvos, colors) => {
                let mut stack_ts = [0.0f64; 4];
                let mut heap_ts = Vec::new();
                let ts: &[f64] = if cfvos.len() <= stack_ts.len() {
                    for (slot, c) in stack_ts.iter_mut().zip(cfvos.iter()) {
                        let Some(t) = self.threshold(book, rule, c, nums, at) else { return false };
                        *slot = t;
                    }
                    &stack_ts[..cfvos.len()]
                } else {
                    heap_ts.reserve(cfvos.len());
                    for c in cfvos {
                        let Some(t) = self.threshold(book, rule, c, nums, at) else { return false };
                        heap_ts.push(t);
                    }
                    &heap_ts
                };
                let look = out.get_or_insert_with(Look::default);
                if look.dxf.fill.is_none() {
                    let mut rgb = paint(&colors[0]);
                    if v >= ts[ts.len() - 1] {
                        rgb = paint(&colors[colors.len() - 1]);
                    } else {
                        for i in 1..ts.len() {
                            if v < ts[i] {
                                let span = ts[i] - ts[i - 1];
                                let t = if span > 0.0 { ((v - ts[i - 1]) / span).clamp(0.0, 1.0) } else { 0.0 };
                                rgb = mix(paint(&colors[i - 1]), paint(&colors[i]), t);
                                break;
                            }
                        }
                    }
                    look.dxf.fill = Some(Color::rgb(rgb));
                }
                true
            }
            Scale::Bar { bounds, color, min_len, max_len, show_value, gradient } => {
                let lo_t = self.threshold(book, rule, &bounds.0, nums, at);
                let hi_t = self.threshold(book, rule, &bounds.1, nums, at);
                let (Some(a), Some(b)) = (lo_t, hi_t) else { return false };
                let t = if b > a { ((v - a) / (b - a)).clamp(0.0, 1.0) } else { 1.0 };
                let look = out.get_or_insert_with(Look::default);
                if look.bar.is_none() {
                    let len = (min_len + t * (max_len - min_len)) / 100.0;
                    let len = if len.is_finite() { len.clamp(0.0, 1.0) } else { 0.0 };
                    let color = color.clone().unwrap_or_else(|| Color::rgb(Rgb(0x63, 0x8e, 0xc6)));
                    look.bar = Some(Bar { len, color, gradient: *gradient });
                    look.hide_value |= !show_value;
                }
                true
            }
            Scale::Icons { set, custom, cfvos, reverse, show_value } => {
                if cfvos.len() < 2 {
                    return false;
                }
                let mut index = 0;
                for (i, c) in cfvos.iter().enumerate().skip(1) {
                    let Some(t) = self.threshold(book, rule, c, nums, at) else { return false };
                    if v > t || (c.gte && v == t) {
                        index = i;
                    }
                }
                let own = custom.get(index);
                if *reverse {
                    index = cfvos.len() - 1 - index;
                }
                let look = out.get_or_insert_with(Look::default);
                if look.icon.is_none() {
                    look.icon = own.cloned().unwrap_or_else(|| Some(Icon { set: set.clone(), index }));
                    look.hide_value |= !show_value;
                }
                true
            }
        }
    }

    fn threshold(&self, book: &mut Stored, rule: &Rule, c: &Cfvo, nums: &[f64], at: CellRef) -> Option<f64> {
        if !c.is_relative() && book.instead.is_none() {
            if let Some(&cached) = c.cached.get() {
                return cached;
            }
            let computed = compute_threshold(book, rule, c, nums, at);
            let _ = c.cached.set(computed);
            self.any_value_cache.set(true);
            return computed;
        }
        compute_threshold(book, rule, c, nums, at)
    }
}

fn eval_preparsed(f: &PreparsedFormula, book: &mut Stored, tl: CellRef, at: CellRef) -> V {
    match f {
        PreparsedFormula::Const(v) => v.clone(),
        PreparsedFormula::Fixed(e) => scalar(eval::eval(e, book)),
        PreparsedFormula::Relative(e) => {
            let dr = i64::from(at.row) - i64::from(tl.row);
            let dc = i64::from(at.col) - i64::from(tl.col);
            if dr == 0 && dc == 0 {
                scalar(eval::eval(e, book))
            } else {
                let shifted = shift_expr(e, dr, dc);
                scalar(eval::eval(&shifted, book))
            }
        }
        PreparsedFormula::DeepRelative(src) => {
            let Ok(text) = formula::shift(src, i64::from(at.row) - i64::from(tl.row), i64::from(at.col) - i64::from(tl.col)) else {
                return V::Err("#REF!");
            };
            match formula::parse(&text) {
                Ok(e) => scalar(eval::eval(&e, book)),
                Err(_) => V::Err("#NAME?"),
            }
        }
        PreparsedFormula::Invalid => V::Err("#NAME?"),
    }
}

fn compute_threshold(book: &mut Stored, rule: &Rule, c: &Cfvo, nums: &[f64], at: CellRef) -> Option<f64> {
    let (min, max) = (nums.first().copied()?, nums.last().copied()?);
    let mut val = || -> Option<f64> {
        match &c.val {
            CfvoVal::None => None,
            CfvoVal::Num(n) => Some(*n),
            CfvoVal::Formula(f) => match eval_preparsed(f, book, rule.top_left, at) {
                V::Num(n) => Some(n),
                _ => None,
            },
        }
    };
    Some(match c.kind {
        CfvoKind::Min => min,
        CfvoKind::Max => max,
        CfvoKind::AutoMin => min.min(0.0),
        CfvoKind::AutoMax => max.max(0.0),
        CfvoKind::Percent => min + (max - min) * val()? / 100.0,
        CfvoKind::Percentile => percentile(nums, val()?),
        CfvoKind::Num | CfvoKind::Formula => val()?,
    })
}

/// A cell's format with its conditional formatting laid over it.
pub fn format_at(doc: &Document, sheet: usize, at: CellRef, now: Option<f64>) -> CellFormat {
    let mut f = crate::format_of(doc, sheet, at);
    if let Some(look) = Rules::read(doc, sheet, now).look(doc, at) {
        look.dxf.apply(&mut f);
    }
    f
}

/// Sets what `d` sets and `to` doesn't yet: a higher-priority rule has already had its say.
fn layer(to: &mut Dxf, d: &Dxf) {
    macro_rules! keep {
        ($($f:ident),*) => {$( if to.$f.is_none() { to.$f = d.$f.clone(); } )*};
    }
    keep!(number_format, bold, italic, strike, underline, color, fill);
    for (to, from) in [
        (&mut to.border.left, &d.border.left),
        (&mut to.border.right, &d.border.right),
        (&mut to.border.top, &d.border.top),
        (&mut to.border.bottom, &d.border.bottom),
    ] {
        if to.style.is_none() {
            *to = from.clone();
        }
    }
}

fn each_value(sheet: &Sheet, rule: &Rule, mut f: impl FnMut(&Value)) {
    for range in &rule.ranges {
        let start = sheet.rows.partition_point(|r| r.index < range.start.row);
        for row in sheet.rows[start..].iter().take_while(|r| r.index <= range.end.row) {
            let lo = row.cells.partition_point(|c| c.col < range.start.col);
            for c in row.cells[lo..].iter().take_while(|c| c.col <= range.end.col) {
                f(&c.value);
            }
        }
    }
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    let rank = (p / 100.0).clamp(0.0, 1.0) * (sorted.len() - 1) as f64;
    let (i, frac) = (rank.floor() as usize, rank.fract());
    match sorted.get(i + 1) {
        Some(next) => sorted[i] + (next - sorted[i]) * frac,
        None => sorted[i],
    }
}

fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let m = |x: u8, y: u8| (f64::from(x) + (f64::from(y) - f64::from(x)) * t).round() as u8;
    Rgb(m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

fn key_of(v: &Value) -> Option<String> {
    match v {
        Value::Empty => None,
        Value::Number(n) => Some(format!("n{n}")),
        Value::Bool(b) => Some(format!("b{b}")),
        Value::Error(e) => Some(format!("e{e}")),
        _ => Some(format!("t{}", text_of(&V::from_value(v)).to_lowercase())),
    }
}

pub(crate) fn scalar(v: V) -> V {
    match v {
        V::Range(rows) => rows.into_iter().next().and_then(|r| r.into_iter().next()).unwrap_or(V::Empty),
        v => v,
    }
}

pub(crate) fn truthy(v: &V) -> bool {
    match v {
        V::Num(n) => *n != 0.0,
        V::Bool(b) => *b,
        _ => false,
    }
}

pub(crate) fn text_of(v: &V) -> String {
    match v {
        V::Num(n) => format_number(*n),
        V::Text(s) => s.to_string(),
        V::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
        V::Err(e) => (*e).into(),
        _ => String::new(),
    }
}

/// Excel's comparison for cell rules: an empty cell is 0 next to a number and "" next to text,
/// text compares without case, and numbers come before text.
pub(crate) fn compare(a: &V, b: &V) -> Option<std::cmp::Ordering> {
    use std::cmp::Ordering::*;
    match (a, b) {
        (V::Err(_), _) | (_, V::Err(_)) => None,
        (V::Empty, V::Empty) => Some(Equal),
        (V::Empty, V::Num(n)) => 0.0f64.partial_cmp(n),
        (V::Num(n), V::Empty) => n.partial_cmp(&0.0),
        (V::Empty, V::Text(s)) => Some("".cmp(s.as_ref())),
        (V::Text(s), V::Empty) => Some(s.as_ref().cmp("")),
        (V::Empty, V::Bool(b)) => false.cmp(b).into(),
        (V::Bool(b), V::Empty) => b.cmp(&false).into(),
        (V::Num(x), V::Num(y)) => x.partial_cmp(y),
        (V::Text(x), V::Text(y)) => Some(if x.is_ascii() && y.is_ascii() {
            x.bytes().map(|b| b.to_ascii_lowercase()).cmp(y.bytes().map(|b| b.to_ascii_lowercase()))
        } else {
            x.to_lowercase().cmp(&y.to_lowercase())
        }),
        (V::Bool(x), V::Bool(y)) => x.cmp(y).into(),
        (V::Num(_), _) => Some(Less),
        (_, V::Num(_)) => Some(Greater),
        (V::Text(_), V::Bool(_)) => Some(Less),
        (V::Bool(_), V::Text(_)) => Some(Greater),
        _ => None,
    }
}

const MAX_STORED_CACHE_ENTRIES: usize = 250_000;

type StoredLookupKey = (usize, u32, u32, u32, bool);
type StoredLookupEntry = (FxHashMap<LookupKey, usize>, Option<(usize, &'static str)>);
type StoredLookupCache = FxHashMap<StoredLookupKey, StoredLookupEntry>;
type StoredEqAggCache = FxHashMap<crate::EqAggKey, FxHashMap<LookupKey, (u64, f64, usize)>>;

/// The workbook as last calculated: rules read stored results rather than working formulas out again.
pub(crate) struct Stored<'a> {
    sheets: &'a [Sheet],
    sheet_names: FxHashMap<String, usize>,
    names: &'a [DefinedName],
    parsed_names: Vec<OnceCell<Option<Expr>>>,
    extents: Vec<OnceCell<Option<(u32, u32)>>>,
    lookup_caches: StoredLookupCache,
    lookup_seen: FxHashSet<StoredLookupKey>,
    eq_agg_caches: StoredEqAggCache,
    criteria: FxHashMap<crate::CritRangeKey, crate::CritIndex>,
    eq_agg_seen: FxHashSet<crate::EqAggKey>,
    cache_entries: usize,
    here: usize,
    dates: DateSystem,
    now: Option<f64>,
    /// A value to read in place of what a cell on the formula's own sheet holds.
    pub(crate) instead: Option<(CellRef, Value)>,
}

impl<'a> Stored<'a> {
    pub(crate) fn new(doc: &'a Document, sheet: usize, now: Option<f64>) -> Stored<'a> {
        let x = crate::excel(doc);
        let sheet_list = sheets(doc);
        let mut sheet_names = FxHashMap::with_capacity_and_hasher(sheet_list.len(), FxBuildHasher);
        for (i, s) in sheet_list.iter().enumerate() {
            sheet_names.entry(s.name.to_ascii_lowercase()).or_insert(i);
        }
        let names = x.map(|x| x.names.as_slice()).unwrap_or(&[]);
        Stored {
            sheets: sheet_list,
            sheet_names,
            names,
            parsed_names: vec![OnceCell::new(); names.len()],
            extents: vec![OnceCell::new(); sheet_list.len()],
            lookup_caches: FxHashMap::default(),
            lookup_seen: FxHashSet::default(),
            eq_agg_caches: FxHashMap::default(),
            criteria: FxHashMap::default(),
            eq_agg_seen: FxHashSet::default(),
            cache_entries: 0,
            here: sheet,
            dates: x.map(|x| x.date_system).unwrap_or_default(),
            now,
            instead: None,
        }
    }

    fn index(&self, sheet: Option<&str>) -> Option<usize> {
        match sheet {
            None => Some(self.here),
            Some(n) => self.sheet_names.get(&n.to_ascii_lowercase()).copied(),
        }
    }
}

impl Book for Stored<'_> {
    fn cell(&mut self, sheet: Option<&str>, row: u32, col: u32) -> V {
        if let Some((at, v)) = &self.instead {
            if self.index(sheet) == Some(self.here) && *at == CellRef::new(row, col) {
                return V::from_value(v);
            }
        }
        match self.index(sheet).and_then(|i| self.sheets.get(i)) {
            Some(s) => V::from_value(s.value(CellRef::new(row, col))),
            None => V::Err("#REF!"),
        }
    }
    fn extent(&self, sheet: Option<&str>) -> Option<(u32, u32)> {
        let idx = self.index(sheet)?;
        *self.extents.get(idx)?.get_or_init(|| self.sheets[idx].used_range().map(|u| (u.end.row, u.end.col)))
    }
    fn name(&self, name: &str) -> Option<formula::Expr> {
        let idx = self
            .names
            .iter()
            .position(|n| n.name.eq_ignore_ascii_case(name) && n.sheet == Some(self.here))
            .or_else(|| self.names.iter().position(|n| n.name.eq_ignore_ascii_case(name) && n.sheet.is_none()))?;
        self.parsed_names.get(idx)?.get_or_init(|| formula::parse(&self.names[idx].formula).ok()).clone()
    }
    fn date_system(&self) -> DateSystem {
        self.dates
    }
    fn now(&self) -> Option<f64> {
        self.now
    }
    fn visit_range(
        &mut self,
        sheet: Option<&str>,
        r0: u32,
        r1: u32,
        c0: u32,
        c1: u32,
        visit: &mut dyn FnMut(u32, u32, V) -> Result<(), &'static str>,
    ) -> Option<Result<u64, &'static str>> {
        if self.instead.is_some() {
            return None;
        }
        let si = match self.index(sheet) {
            Some(s) => s,
            None => return Some(Err("#REF!")),
        };
        let rows = &self.sheets[si].rows;
        let mut ri = rows.partition_point(|row| row.index < r0);
        let mut visited = 0u64;
        while ri < rows.len() {
            let r_idx = rows[ri].index;
            if r_idx > r1 {
                break;
            }
            let cells = &rows[ri].cells;
            let mut ci = cells.partition_point(|c| c.col < c0);
            while ci < cells.len() {
                let col = cells[ci].col;
                if col > c1 {
                    break;
                }
                visited += 1;
                if let Err(e) = visit(r_idx, col, V::from_value(&cells[ci].value)) {
                    return Some(Err(e));
                }
                ci += 1;
            }
            ri += 1;
        }
        Some(Ok(visited))
    }
    fn exact_lookup(
        &mut self,
        sheet: Option<&str>,
        r0: u32,
        r1: u32,
        c0: u32,
        c1: u32,
        horizontal: bool,
        key: &V,
        allow_wildcards: bool,
        propagate_err: bool,
    ) -> Option<Result<Option<usize>, &'static str>> {
        if self.instead.is_some() {
            return None;
        }
        if allow_wildcards {
            if let V::Text(k) = key {
                if k.contains(['*', '?', '~']) {
                    return None;
                }
            }
        }
        let Some(lk) = LookupKey::from_v(key) else {
            return Some(Ok(None));
        };
        let si = match self.index(sheet) {
            Some(s) => s,
            None => return Some(Err("#REF!")),
        };
        let (cache_key, len) =
            if horizontal { ((si, c0, c1, r0, true), (c1 - c0 + 1) as usize) } else { ((si, r0, r1, c0, false), (r1 - r0 + 1) as usize) };
        if !self.lookup_caches.contains_key(&cache_key) {
            if self.cache_entries >= MAX_STORED_CACHE_ENTRIES {
                return None;
            }
            const MAX_SEEN_RANGES: usize = 16_384;
            let repeated = if self.lookup_seen.contains(&cache_key) {
                true
            } else {
                if self.lookup_seen.len() >= MAX_SEEN_RANGES {
                    return None;
                }
                self.lookup_seen.insert(cache_key);
                false
            };
            if !repeated && len > 4096 {
                return None;
            }
            let mut map = FxHashMap::default();
            let mut first_err: Option<(usize, &'static str)> = None;
            let mut first_empty = None;
            let mut next_position = 0usize;
            let mut note_position = |position: usize, filled: bool| {
                if first_empty.is_none() && position > next_position {
                    first_empty = Some(next_position);
                }
                if filled {
                    next_position = position + 1;
                } else if first_empty.is_none() && position == next_position {
                    first_empty = Some(position);
                }
            };
            if horizontal {
                if let Ok(ri) = self.sheets[si].rows.binary_search_by_key(&r0, |row| row.index) {
                    let cells = &self.sheets[si].rows[ri].cells;
                    let mut ci = cells.partition_point(|cell| cell.col < c0);
                    while ci < cells.len() && cells[ci].col <= c1 {
                        let i = (cells[ci].col - c0) as usize;
                        note_position(i, true);
                        let v = V::from_value(&cells[ci].value);
                        if let V::Err(e) = v {
                            if first_err.is_none() {
                                first_err = Some((i, e));
                            }
                        } else if let Some(item_key) = LookupKey::from_v(&v) {
                            map.entry(item_key).or_insert(i);
                        }
                        ci += 1;
                    }
                }
            } else {
                let rows = &self.sheets[si].rows;
                let mut ri = rows.partition_point(|row| row.index < r0);
                while ri < rows.len() && rows[ri].index <= r1 {
                    let i = (rows[ri].index - r0) as usize;
                    if let Ok(ci) = rows[ri].cells.binary_search_by_key(&c0, |cell| cell.col) {
                        note_position(i, true);
                        let v = V::from_value(&rows[ri].cells[ci].value);
                        if let V::Err(e) = v {
                            if first_err.is_none() {
                                first_err = Some((i, e));
                            }
                        } else if let Some(item_key) = LookupKey::from_v(&v) {
                            map.entry(item_key).or_insert(i);
                        }
                    } else {
                        note_position(i, false);
                    }
                    ri += 1;
                }
            }
            if first_empty.is_none() && next_position < len {
                first_empty = Some(next_position);
            }
            if let Some(i) = first_empty {
                map.entry(LookupKey::Empty).and_modify(|at| *at = (*at).min(i)).or_insert(i);
            }
            let entries = map.len().max(1);
            let found = map.get(&lk).copied();
            if entries <= MAX_STORED_CACHE_ENTRIES.saturating_sub(self.cache_entries) {
                self.cache_entries += entries;
                self.lookup_caches.insert(cache_key, (map, first_err));
            } else {
                if propagate_err {
                    if let Some((ei, err)) = first_err {
                        if found.is_none_or(|fi| ei < fi) {
                            return Some(Err(err));
                        }
                    }
                }
                return Some(Ok(found));
            }
        }
        let (map, first_err) = &self.lookup_caches[&cache_key];
        let found = map.get(&lk).copied();
        if propagate_err {
            if let Some((ei, err)) = *first_err {
                if found.is_none_or(|fi| ei < fi) {
                    return Some(Err(err));
                }
            }
        }
        Some(Ok(found))
    }
    fn eq_offsets(&mut self, (sheet, r0, r1, c0, c1): eval::Bounds<'_>, key: &V, _earlier: &[eval::Bounds<'_>]) -> Option<Vec<(u32, u32)>> {
        if self.instead.is_some() {
            return None;
        }
        let key = LookupKey::from_v(key)?;
        let si = self.index(sheet)?;
        let range = (si, r0, r1, c0, c1);
        if !self.criteria.contains_key(&range) {
            let budget = MAX_STORED_CACHE_ENTRIES.saturating_sub(self.cache_entries);
            if budget == 0 || (r1 - r0 > 4096 && !crate::repeated_range(&mut self.eq_agg_seen, (si, r0, r1, c0, c1, None))) {
                return None;
            }
            let mut index = crate::CritIndex::default();
            let mut entries = 1;
            self.visit_range(sheet, r0, r1, c0, c1, &mut |row, col, v| {
                index.push(row - r0, col - c0, &v);
                entries += 1;
                if entries + index.positions.len() > budget {
                    return Err("#NUM!");
                }
                Ok(())
            })?
            .ok()?;
            self.cache_entries += entries + index.positions.len();
            self.criteria.insert(range, index);
        }
        Some(self.criteria[&range].offsets(&key))
    }
    fn eq_aggregate(
        &mut self,
        crit_sheet: Option<&str>,
        cr0: u32,
        cr1: u32,
        cc0: u32,
        cc1: u32,
        sum_range: Option<(Option<&str>, u32, u32, u32, u32)>,
        key: &V,
    ) -> Option<Result<(u64, f64, usize), &'static str>> {
        if self.instead.is_some() {
            return None;
        }
        let Some(lk) = LookupKey::from_v(key) else {
            return Some(Ok((0, 0.0, 0)));
        };
        let csi = self.index(crit_sheet)?;
        let resolved_sum = match sum_range {
            None => None,
            Some((ss, vr0, vr1, vc0, vc1)) => Some((self.index(ss)?, vr0, vr1, vc0, vc1)),
        };
        let cache_key: crate::EqAggKey = (csi, cr0, cr1, cc0, cc1, resolved_sum);
        if !self.eq_agg_caches.contains_key(&cache_key) {
            if self.cache_entries >= MAX_STORED_CACHE_ENTRIES {
                return None;
            }
            const MAX_SEEN_RANGES: usize = 16_384;
            let repeated = if self.eq_agg_seen.contains(&cache_key) {
                true
            } else {
                if self.eq_agg_seen.len() >= MAX_SEEN_RANGES {
                    return None;
                }
                self.eq_agg_seen.insert(cache_key);
                false
            };
            if !repeated && (cr1 - cr0) > 4096 {
                return None;
            }
            let mut map: FxHashMap<LookupKey, (u64, f64, usize)> = FxHashMap::default();
            let rows = &self.sheets[csi].rows;
            let mut ri = rows.partition_point(|row| row.index < cr0);
            while ri < rows.len() && rows[ri].index <= cr1 {
                let rr = rows[ri].index;
                let cells = &rows[ri].cells;
                let mut ci = cells.partition_point(|c| c.col < cc0);
                while ci < cells.len() && cells[ci].col <= cc1 {
                    let cc = cells[ci].col;
                    let cv = V::from_value(&cells[ci].value);
                    if let Some(item_key) = LookupKey::from_v(&cv) {
                        if item_key != LookupKey::Empty {
                            let entry = map.entry(item_key).or_insert((0, 0.0, 0));
                            entry.0 += 1;
                            match resolved_sum {
                                None => {
                                    if let V::Num(n) = cv {
                                        entry.1 += n;
                                        entry.2 += 1;
                                    }
                                }
                                Some((vsi, vr0, vr1, vc0, vc1)) => {
                                    let tr = vr0 + (rr - cr0);
                                    let tc = vc0 + (cc - cc0);
                                    if tr <= vr1 && tc <= vc1 {
                                        if let Value::Number(n) = self.sheets[vsi].value(CellRef::new(tr, tc)) {
                                            entry.1 += *n;
                                            entry.2 += 1;
                                        }
                                    }
                                }
                            }
                        }
                    }
                    ci += 1;
                }
                ri += 1;
            }
            let entries = map.len().max(1);
            let ans = map.get(&lk).copied().unwrap_or((0, 0.0, 0));
            if entries <= MAX_STORED_CACHE_ENTRIES.saturating_sub(self.cache_entries) {
                self.cache_entries += entries;
                self.eq_agg_caches.insert(cache_key, map);
            } else {
                return Some(Ok(ans));
            }
        }
        let map = &self.eq_agg_caches[&cache_key];
        Some(Ok(map.get(&lk).copied().unwrap_or((0, 0.0, 0))))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use office_core::model::{CellRef, Document, Kind};
    use office_core::opc::Package;
    use office_core::Compiler;

    use super::*;

    const X14: &str = r#"xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main" xmlns:xm="http://schemas.microsoft.com/office/excel/2006/main""#;

    /// A two-sheet workbook with `cells` and `rules` in the first sheet, `other` in the second
    /// and `dxfs` in the style sheet.
    pub(crate) fn book(cells: &str, rules: &str, other: &str, dxfs: &str) -> Document {
        let mut doc = Document::new(Kind::Sheets);
        let Body::Workbook { sheets } = &mut doc.body else { unreachable!() };
        sheets[0].name = "Data".into();
        sheets.push(office_core::model::Sheet::new("Other"));
        let bytes = office_core::write(&doc, Kind::Sheets).unwrap();
        let mut pkg = Package::read(&bytes).unwrap();
        let edit = |pkg: &mut Package, part: &str, f: &dyn Fn(String) -> String| {
            let text = String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap();
            pkg.replace(part, f(text).into_bytes()).unwrap();
        };
        let data = |cells: &str| {
            let cells = cells.to_string();
            move |t: String| {
                t.replace("<sheetData/>", "<sheetData></sheetData>")
                    .replace("<sheetData></sheetData>", &format!("<sheetData>{cells}</sheetData>"))
            }
        };
        let first = data(cells);
        edit(&mut pkg, "xl/worksheets/sheet1.xml", &|t| {
            let t = first(t);
            let at = t.find("</sheetData>").unwrap() + "</sheetData>".len();
            format!("{}{}{}", &t[..at], rules, &t[at..])
        });
        edit(&mut pkg, "xl/worksheets/sheet2.xml", &data(other));
        edit(&mut pkg, "xl/styles.xml", &|t| t.replace("</styleSheet>", &format!("<dxfs count=\"9\">{dxfs}</dxfs></styleSheet>")));
        Compiler::new().with_layer(crate::Sheets).read(&pkg.to_bytes().unwrap(), Some("book.xlsx")).unwrap()
    }

    pub(crate) fn s(at: &str, text: &str) -> String {
        format!(r#"<c r="{at}" t="inlineStr"><is><t>{text}</t></is></c>"#)
    }

    pub(crate) fn n(at: &str, v: f64) -> String {
        format!(r#"<c r="{at}"><v>{v}</v></c>"#)
    }

    pub(crate) fn row(i: u32, cells: &[String]) -> String {
        format!(r#"<row r="{i}">{}</row>"#, cells.concat())
    }

    fn fill(doc: &Document, at: &str) -> Option<String> {
        let f = format_at(doc, 0, CellRef::parse(at).unwrap(), None);
        f.fill.fg.map(|c| c.resolve(&|_| None).css())
    }

    const GREEN: &str = r#"<dxf><fill><patternFill><bgColor rgb="FF00B050"/></patternFill></fill></dxf>"#;
    const RED: &str = r#"<dxf><fill><patternFill><bgColor rgb="FFFF0000"/></patternFill></fill></dxf>"#;

    #[test]
    fn table_references_in_formula_thresholds_count_as_cross_sheet() {
        let parsed = |text: &str| formula::parse(text).unwrap();
        assert!(expr_may_reference_other_sheet(&parsed("SUM(Table1[Amount])")));
        assert!(expr_may_reference_other_sheet(&parsed("1+MAX(Table1[[#Data],[Qty]])")));
        assert!(!expr_may_reference_other_sheet(&parsed("SUM($A$1:$A$3)")));

        // A table can live on any sheet, so editing another sheet must clear this rule's threshold.
        let rules = r#"<conditionalFormatting sqref="A1:A2"><cfRule type="colorScale" priority="1"><colorScale><cfvo type="num" val="0"/><cfvo type="formula" val="SUM(Table1[Amount])"/><color rgb="FF000000"/><color rgb="FFFFFFFF"/></colorScale></cfRule></conditionalFormatting>"#;
        let doc = book(&row(1, &[n("A1", 25.0)]), rules, "", "");
        let read = Rules::read(&doc, 0, None);
        assert_eq!(read.rules.len(), 1);
        assert!(read.rules[0].has_cross_sheet_formula_cfvo);
    }

    #[test]
    fn stored_criteria_respect_validation_overrides_and_cache_limits() {
        let cells = row(1, &[s("A1", "x"), n("B1", 4.0)]) + &row(2, &[s("A2", "y"), n("B2", 6.0)]);
        let doc = book(&cells, "", "", "");
        let mut stored = Stored::new(&doc, 0, None);
        let sum = formula::parse(r#"SUMIFS(B1:B2,A1:A2,"x")"#).unwrap();
        assert_eq!(eval::eval(&sum, &mut stored), V::Num(4.0));
        assert_eq!(stored.criteria.len(), 1);
        stored.instead = Some((CellRef::new(1, 0), Value::Text("x".into())));
        assert_eq!(eval::eval(&sum, &mut stored), V::Num(10.0));

        let mut full = Stored::new(&doc, 0, None);
        full.cache_entries = MAX_STORED_CACHE_ENTRIES - 1;
        assert_eq!(eval::eval(&sum, &mut full), V::Num(4.0));
        assert!(full.criteria.is_empty());
    }

    /// CORPUS-010, LibreOffice's conditional_fmt_checkpriority.xlsx: the rules of the main list
    /// and the 2010 extension list are ordered together by priority.
    #[test]
    fn rules_from_both_lists_apply_by_priority() {
        let rules = format!(
            r#"<conditionalFormatting sqref="A1"><cfRule type="containsText" dxfId="5" priority="4" operator="containsText" text="ABC"><formula>NOT(ISERROR(SEARCH("ABC",A1)))</formula></cfRule></conditionalFormatting><conditionalFormatting sqref="A3"><cfRule type="containsText" dxfId="2" priority="1" operator="containsText" text="BAC"><formula>NOT(ISERROR(SEARCH("BAC",A3)))</formula></cfRule></conditionalFormatting><extLst><ext uri="{{78C0D931-6437-407d-A8EE-F0AAD7539E65}}" {X14}><x14:conditionalFormattings><x14:conditionalFormatting><x14:cfRule type="cellIs" priority="3" operator="equal" id="{{A}}"><xm:f>Other!$A$1</xm:f><x14:dxf><fill><patternFill><bgColor rgb="FF00B050"/></patternFill></fill></x14:dxf></x14:cfRule><xm:sqref>A1</xm:sqref></x14:conditionalFormatting><x14:conditionalFormatting><x14:cfRule type="cellIs" priority="2" operator="equal" id="{{B}}"><xm:f>Other!$A$2</xm:f><x14:dxf><fill><patternFill><bgColor rgb="FF00B050"/></patternFill></fill></x14:dxf></x14:cfRule><xm:sqref>A3</xm:sqref></x14:conditionalFormatting></x14:conditionalFormattings></ext></extLst>"#
        );
        let cells = row(1, &[s("A1", "ABC")]) + &row(3, &[s("A3", "BAC")]);
        let other = row(1, &[s("A1", "ABC")]) + &row(2, &[s("A2", "BAC")]);
        let dxfs = [GREEN, RED, RED, GREEN, GREEN, RED].concat();
        let doc = book(&cells, &rules, &other, &dxfs);
        assert_eq!(fill(&doc, "A1").as_deref(), Some("#00b050"));
        assert_eq!(fill(&doc, "A3").as_deref(), Some("#ff0000"));
        assert_eq!(fill(&doc, "A2"), None);
    }

    #[test]
    fn cell_and_expression_rules_follow_relative_references() {
        let rules = r#"<conditionalFormatting sqref="A1:A4"><cfRule type="cellIs" dxfId="0" priority="2" operator="between"><formula>2</formula><formula>3</formula></cfRule><cfRule type="expression" dxfId="1" priority="1" stopIfTrue="1"><formula>B1="x"</formula></cfRule></conditionalFormatting>"#;
        let cells = row(1, &[n("A1", 1.0)]) + &row(2, &[n("A2", 2.0)]) + &row(3, &[n("A3", 3.0), s("B3", "x")]) + &row(4, &[n("A4", 4.0)]);
        let bold = r#"<dxf><font><b/><color rgb="FF9C0006"/></font></dxf>"#;
        let doc = book(&cells, rules, "", &[GREEN, bold].concat());
        assert_eq!(fill(&doc, "A1"), None);
        assert_eq!(fill(&doc, "A2").as_deref(), Some("#00b050"));
        // The expression rule wins on A3 and stops the search, so the fill doesn't apply.
        let a3 = format_at(&doc, 0, CellRef::parse("A3").unwrap(), None);
        assert!(a3.font.bold);
        assert_eq!(fill(&doc, "A3"), None);
        assert_eq!(fill(&doc, "A4"), None);
    }

    #[test]
    fn scales_bars_and_icons_place_values_in_their_range() {
        let rules = r#"<conditionalFormatting sqref="A1:A3"><cfRule type="colorScale" priority="1"><colorScale><cfvo type="min"/><cfvo type="max"/><color rgb="FF000000"/><color rgb="FFFFFFFF"/></colorScale></cfRule></conditionalFormatting><conditionalFormatting sqref="B1:B3"><cfRule type="dataBar" priority="2"><dataBar showValue="0"><cfvo type="min"/><cfvo type="max"/><color rgb="FF638EC6"/></dataBar></cfRule></conditionalFormatting><conditionalFormatting sqref="C1:C3"><cfRule type="iconSet" priority="3"><iconSet iconSet="3Arrows"><cfvo type="percent" val="0"/><cfvo type="percent" val="33"/><cfvo type="percent" val="67"/></iconSet></cfRule></conditionalFormatting><conditionalFormatting sqref="D1:D4"><cfRule type="duplicateValues" dxfId="0" priority="4"/><cfRule type="top10" dxfId="1" priority="5" rank="1"/></conditionalFormatting>"#;
        let cells = (1..=3)
            .map(|i| {
                row(
                    i,
                    &[
                        n(&format!("A{i}"), i as f64),
                        n(&format!("B{i}"), i as f64),
                        n(&format!("C{i}"), i as f64),
                        n(&format!("D{i}"), if i == 3 { 1.0 } else { i as f64 }),
                    ],
                )
            })
            .collect::<String>()
            + &row(4, &[n("D4", 9.0)]);
        let doc = book(&cells, rules, "", &[GREEN, RED].concat());
        assert_eq!(fill(&doc, "A1").as_deref(), Some("#000000"));
        assert_eq!(fill(&doc, "A2").as_deref(), Some("#808080"));
        assert_eq!(fill(&doc, "A3").as_deref(), Some("#ffffff"));
        let rules_of = Rules::read(&doc, 0, None);
        let look = |at: &str| rules_of.look(&doc, CellRef::parse(at).unwrap()).unwrap();
        let b1 = look("B1");
        assert_eq!(b1.bar.as_ref().map(|b| (b.len * 100.0).round()), Some(10.0));
        assert_eq!(look("B3").bar.map(|b| (b.len * 100.0).round()), Some(90.0));
        assert!(b1.hide_value);
        assert_eq!(look("C1").icon.map(|i| i.index), Some(0));
        assert_eq!(look("C2").icon.map(|i| i.index), Some(1));
        assert_eq!(look("C3").icon.map(|i| i.index), Some(2));
        assert_eq!(fill(&doc, "D1").as_deref(), Some("#00b050"));
        assert_eq!(fill(&doc, "D2"), None);
        assert_eq!(fill(&doc, "D4").as_deref(), Some("#ff0000"));
    }

    #[test]
    fn preparsed_cfvo_handles_num_percent_percentile_and_formulas() {
        // Color scale with fixed formula CFVO ($E$1), relative formula CFVO (F1), and percentile icon set.
        let rules = concat!(
            r#"<conditionalFormatting sqref="A1:A3"><cfRule type="colorScale" priority="1"><colorScale><cfvo type="num" val="0"/><cfvo type="formula" val="$E$1"/><color rgb="FF000000"/><color rgb="FFFFFFFF"/></colorScale></cfRule></conditionalFormatting>"#,
            r#"<conditionalFormatting sqref="B1:B3"><cfRule type="dataBar" priority="2"><dataBar minLength="0" maxLength="100"><cfvo type="num" val="0"/><cfvo type="formula" val="F1"/><color rgb="FF638EC6"/></dataBar></cfRule></conditionalFormatting>"#,
            r#"<conditionalFormatting sqref="C1:C4"><cfRule type="iconSet" priority="3"><iconSet iconSet="3Arrows" reverse="1"><cfvo type="percentile" val="0"/><cfvo type="percentile" val="50" gte="0"/><cfvo type="percentile" val="75"/></iconSet></cfRule></conditionalFormatting>"#,
        );
        let cells = row(1, &[n("A1", 0.0), n("B1", 5.0), n("C1", 10.0), n("E1", 20.0), n("F1", 10.0)])
            + &row(2, &[n("A2", 10.0), n("B2", 5.0), n("C2", 20.0), n("F2", 20.0)])
            + &row(3, &[n("A3", 20.0), n("B3", 5.0), n("C3", 30.0), n("F3", 5.0)])
            + &row(4, &[n("C4", 40.0)]);
        let doc = book(&cells, rules, "", "");
        let parsed = Rules::read(&doc, 0, None);
        let look = |at: &str| parsed.look(&doc, CellRef::parse(at).unwrap()).unwrap();
        // A1..A3 against [0, $E$1=20]: black, 50% gray, white.
        assert_eq!(fill(&doc, "A1").as_deref(), Some("#000000"));
        assert_eq!(fill(&doc, "A2").as_deref(), Some("#808080"));
        assert_eq!(fill(&doc, "A3").as_deref(), Some("#ffffff"));
        // Relative formula CFVO F1 shifts per row: B1=5/10=0.5, B2=5/20=0.25, B3=5/5=1.0.
        assert!((look("B1").bar.unwrap().len - 0.5).abs() < 1e-6);
        assert!((look("B2").bar.unwrap().len - 0.25).abs() < 1e-6);
        assert!((look("B3").bar.unwrap().len - 1.0).abs() < 1e-6);
        // Reversed 3Arrows percentile icon set with gte="0" at 50th percentile (25.0): C1=10 -> idx 0 rev 2, C4=40 -> idx 2 rev 0.
        assert_eq!(look("C1").icon.unwrap().index, 2);
        assert_eq!(look("C3").icon.unwrap().index, 1);
        assert_eq!(look("C4").icon.unwrap().index, 0);
    }

    /// A custom set's `cfIcon`s are each band's own icon, and `NoIcons` is none.
    #[test]
    fn custom_icon_sets_show_the_icon_picked_for_each_band() {
        let rules = format!(
            r#"<extLst><ext uri="{{78C0D931-6437-407d-A8EE-F0AAD7539E65}}" {X14}><x14:conditionalFormattings><x14:conditionalFormatting><x14:cfRule type="iconSet" priority="1" id="{{A}}"><x14:iconSet iconSet="3Arrows" custom="1"><x14:cfvo type="num"><xm:f>0</xm:f></x14:cfvo><x14:cfvo type="num"><xm:f>1</xm:f></x14:cfvo><x14:cfvo type="num"><xm:f>2</xm:f></x14:cfvo><x14:cfIcon iconSet="3Flags" iconId="0"/><x14:cfIcon iconSet="NoIcons" iconId="0"/><x14:cfIcon iconSet="5Quarters" iconId="3"/></x14:iconSet></x14:cfRule><xm:sqref>A1:C1</xm:sqref></x14:conditionalFormatting></x14:conditionalFormattings></ext></extLst>"#
        );
        let doc = book(&row(1, &[n("A1", 0.0), n("B1", 1.0), n("C1", 2.0)]), &rules, "", "");
        let read = Rules::read(&doc, 0, None);
        let icons = ["A1", "B1", "C1"].map(|at| read.look(&doc, CellRef::parse(at).unwrap()).unwrap().icon);
        let icon = |set: &str, index| Some(Icon { set: set.into(), index });
        assert_eq!(icons, [icon("3Flags", 0), None, icon("5Quarters", 3)]);
    }

    #[test]
    fn spatial_rule_index_matches_linear_priority_and_stop_if_true() {
        // 18 rules mixing narrow-row, narrow-col, and wide blocks with interleaved priorities and stopIfTrue.
        let mut cf_xml = String::new();
        // 6 narrow column rules (A1:A30 .. F1:F30)
        for c in 0..6u32 {
            let col = CellRef::column_name(c);
            let prio = 20 - c * 2;
            cf_xml.push_str(&format!(
                r#"<conditionalFormatting sqref="{col}1:{col}30"><cfRule type="cellIs" dxfId="0" priority="{prio}" operator="greaterThan"><formula>5</formula></cfRule></conditionalFormatting>"#
            ));
        }
        // 6 narrow row rules (A1:Z1 .. A6:Z6)
        for r in 1..=6u32 {
            let prio = r * 3;
            let stop = if r == 2 { r#" stopIfTrue="1""# } else { "" };
            cf_xml.push_str(&format!(
                r#"<conditionalFormatting sqref="A{r}:Z{r}"><cfRule type="cellIs" dxfId="1" priority="{prio}"{stop} operator="equal"><formula>10</formula></cfRule></conditionalFormatting>"#
            ));
        }
        // 6 wide rules (A1:L25) including text, blanks, aboveAverage, top10, uniqueValues, expression
        cf_xml.push_str(
            r#"<conditionalFormatting sqref="A1:L25"><cfRule type="aboveAverage" dxfId="2" priority="1"/><cfRule type="top10" dxfId="0" priority="25" rank="2" bottom="1"/><cfRule type="uniqueValues" dxfId="1" priority="30"/><cfRule type="containsText" dxfId="0" priority="35" text="HI"/><cfRule type="containsBlanks" dxfId="1" priority="40"/><cfRule type="expression" dxfId="2" priority="2" stopIfTrue="1"><formula>A1=99</formula></cfRule></conditionalFormatting>"#,
        );
        let bold = r#"<dxf><font><b/></font></dxf>"#;
        let dxfs = [GREEN, RED, bold].concat();
        let mut cell_rows = String::new();
        for r in 1..=10u32 {
            let mut cs = Vec::new();
            for c in 0..8u32 {
                let addr = format!("{}{}", CellRef::column_name(c), r);
                if (r + c) % 7 == 0 {
                    cs.push(s(&addr, "say hi"));
                } else if r == 4 && c == 4 {
                    cs.push(n(&addr, 99.0));
                } else if (r + c) % 5 != 0 {
                    cs.push(n(&addr, if r == 2 && c == 1 { 10.0 } else { (r * 3 + c) as f64 }));
                }
            }
            cell_rows.push_str(&row(r, &cs));
        }
        let doc = book(&cell_rows, &cf_xml, "", &dxfs);
        let indexed_rules = Rules::read(&doc, 0, None);
        assert!(indexed_rules.indexed, "18 rules must activate spatial index");

        // Compare every cell in 12x10 (plus outside bounds at Z99) against a forced non-indexed copy.
        let mut linear_rules = Rules::read(&doc, 0, None);
        linear_rules.indexed = false;
        let mut b_idx = indexed_rules.book(&doc);
        let mut b_lin = linear_rules.book(&doc);
        for r in 0..12u32 {
            for c in 0..10u32 {
                let at = CellRef::new(r, c);
                assert_eq!(
                    indexed_rules.look_with_book(&doc, &mut b_idx, at),
                    linear_rules.look_with_book(&doc, &mut b_lin, at),
                    "indexed vs linear mismatch at {at}"
                );
            }
        }
        assert_eq!(indexed_rules.look_with_book(&doc, &mut b_idx, CellRef::new(98, 25)), None);
        assert!(!indexed_rules.intersects_rect(100, 120, 0, 10));
        assert!(indexed_rules.intersects_rect(0, 5, 0, 5));
    }
}
