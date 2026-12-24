//! Changing a worksheet's conditional formatting and data validation, in its markup.
//!
//! [`crate::conditional`] and [`crate::validation`] read the rules where Excel keeps them. This
//! lists them for the inspector as a [`RuleSpec`] or [`ValidationSpec`], what a person fills in,
//! and writes one back as the markup Excel writes: a `<cfRule>` in a `<conditionalFormatting>`
//! of its own, a `<dataValidation>` in `<dataValidations>`. A rule's formatting is a
//! differential format in the style sheet, which the caller adds and passes in by index.
//!
//! Rules Writan can't make (icon sets, dates, the 2010 extension's rules) are listed so they can
//! be deleted, and are otherwise kept as they are.

use office_core::drawing::{Color, Rgb};
use office_core::model::{format_number, CellRef, Document, Range};
use office_core::xml::{ns, Element, Node};
use serde::{Deserialize, Serialize};

use crate::conditional::sheets;
use crate::dates::{self, DateSystem};
use crate::styles::Dxf;
use crate::{MAX_COLS, MAX_ROWS};

const X14: &str = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";

/// The children of `worksheet`, in schema order, for placing new ones.
pub(crate) const WORKSHEET: &[&[&str]] = &[
    &["sheetPr"],
    &["dimension"],
    &["sheetViews"],
    &["sheetFormatPr"],
    &["cols"],
    &["sheetData"],
    &["sheetCalcPr"],
    &["sheetProtection"],
    &["protectedRanges"],
    &["scenarios"],
    &["autoFilter"],
    &["sortState"],
    &["dataConsolidate"],
    &["customSheetViews"],
    &["mergeCells"],
    &["phoneticPr"],
    &["conditionalFormatting"],
    &["dataValidations"],
    &["hyperlinks"],
    &["printOptions"],
    &["pageMargins"],
    &["pageSetup"],
    &["headerFooter"],
    &["rowBreaks"],
    &["colBreaks"],
    &["customProperties"],
    &["cellWatches"],
    &["ignoredErrors"],
    &["smartTags"],
    &["drawing"],
    &["legacyDrawing"],
    &["legacyDrawingHF"],
    &["drawingHF"],
    &["picture"],
    &["oleObjects"],
    &["controls"],
    &["webPublishItems"],
    &["tableParts"],
    &["extLst"],
];

/// The rule kinds the inspector makes and changes. Others can only be deleted.
const EDITABLE: &[&str] = &[
    "cellIs",
    "containsText",
    "notContainsText",
    "beginsWith",
    "endsWith",
    "containsBlanks",
    "notContainsBlanks",
    "duplicateValues",
    "uniqueValues",
    "top10",
    "aboveAverage",
    "expression",
    "colorScale",
    "dataBar",
];

/// A conditional formatting rule as the inspector shows and sends it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RuleSpec {
    /// The cells it applies to: `A2:A20 C2:C20`.
    pub range: String,
    /// The `cfRule` type: `cellIs`, `containsText`, `top10`, `colorScale`…
    pub kind: String,
    /// For `cellIs`: `greaterThan`, `between`…
    pub operator: String,
    /// For `cellIs`, the values as typed: `10`, `Done`, `=B1`. For `expression`, the formula.
    pub value1: String,
    pub value2: String,
    /// For the text rules.
    pub text: String,
    /// For `top10`: how many (or what percent).
    pub rank: u32,
    pub percent: bool,
    pub bottom: bool,
    /// For `aboveAverage`: below it instead.
    pub below: bool,
    /// The format it applies, as `RRGGBB`.
    pub fill: Option<String>,
    pub color: Option<String>,
    pub bold: bool,
    /// A color scale's colors, lowest first, or a data bar's one color.
    pub colors: Vec<String>,
}

/// A rule on a sheet, in priority order: `id` finds it again.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleView {
    pub id: String,
    /// Whether the inspector can change it, rather than only delete it.
    pub editable: bool,
    #[serde(flatten)]
    pub spec: RuleSpec,
}

/// Cell ranges as typed: `A1:B5, D1` or `A1:B5 D1`. `None` if any part isn't a range.
pub fn parse_ranges(text: &str) -> Option<Vec<Range>> {
    let ranges: Option<Vec<Range>> =
        text.split([',', ' ', ';']).filter(|p| !p.trim().is_empty()).map(|p| Range::parse(&p.trim().replace('$', ""))).collect();
    ranges.filter(|r| !r.is_empty() && r.iter().all(|r| r.end.row < MAX_ROWS && r.end.col < MAX_COLS))
}

/// Ranges as `sqref` writes them: separated by spaces.
pub fn sqref(ranges: &[Range]) -> String {
    ranges.iter().map(Range::to_string).collect::<Vec<_>>().join(" ")
}

/// Typed value as formula text: `=B1` is `B1`, a number stays one, anything else is quoted text.
pub fn value_formula(input: &str) -> Option<String> {
    let t = input.trim();
    if t.is_empty() {
        return None;
    }
    if let Some(f) = t.strip_prefix('=') {
        return Some(f.trim().to_string()).filter(|f| !f.is_empty());
    }
    if let Some(n) = crate::check::parse_number(t) {
        return Some(format_number(n));
    }
    Some(format!("\"{}\"", t.replace('"', "\"\"")))
}

/// What [`value_formula`] was typed from.
pub fn formula_value(f: &str) -> String {
    let t = f.trim();
    if let Some(inner) = t.strip_prefix('"').and_then(|s| s.strip_suffix('"')).filter(|s| !s.replace("\"\"", "").contains('"')) {
        return inner.replace("\"\"", "\"");
    }
    if t.parse::<f64>().is_ok() {
        return t.to_string();
    }
    format!("={t}")
}

fn hex(doc: &Document, c: &Color) -> String {
    let theme = doc.theme.as_ref();
    c.resolve(&|n| theme?.scheme_color(n)).rgb.hex()
}

fn color_of(hex: &str) -> Option<Color> {
    Rgb::parse(hex.trim_start_matches('#')).map(Color::rgb)
}

/// The rule in `el`, as the inspector shows it.
fn spec_of(doc: &Document, el: &Element, range: &str) -> RuleSpec {
    let attr = |k: &str| el.attr(k).unwrap_or_default().to_string();
    let on = |k: &str| el.attr(k).is_some_and(|v| v == "1" || v == "true");
    let formulas: Vec<String> = el.elements().filter(|e| e.local == "formula" || e.local == "f").map(Element::text).collect();
    let kind = attr("type");
    let dxf = match el.attr("dxfId").and_then(|v| v.parse::<usize>().ok()) {
        Some(i) => crate::excel(doc).and_then(|x| x.styles.dxf(i)).cloned(),
        None => el.elements().find(|e| e.local == "dxf").map(crate::styles::read_dxf),
    }
    .unwrap_or_default();
    let mut spec = RuleSpec {
        range: range.split_whitespace().collect::<Vec<_>>().join(" "),
        operator: attr("operator"),
        text: attr("text"),
        rank: el.attr("rank").and_then(|v| v.parse().ok()).unwrap_or(0),
        percent: on("percent"),
        bottom: on("bottom"),
        below: el.attr("aboveAverage").is_some_and(|v| v == "0" || v == "false"),
        fill: dxf.fill.as_ref().map(|c| hex(doc, c)),
        color: dxf.color.as_ref().map(|c| hex(doc, c)),
        bold: dxf.bold == Some(true),
        ..RuleSpec::default()
    };
    match kind.as_str() {
        "cellIs" => {
            spec.value1 = formulas.first().map(|f| formula_value(f)).unwrap_or_default();
            spec.value2 = formulas.get(1).map(|f| formula_value(f)).unwrap_or_default();
        }
        "expression" => spec.value1 = formulas.first().map(|f| format!("={f}")).unwrap_or_default(),
        "colorScale" | "dataBar" => {
            let body = el.elements().find(|e| e.local == kind);
            spec.colors = body
                .into_iter()
                .flat_map(|b| b.elements().filter(|e| e.local == "color"))
                .filter_map(office_core::formats::xlsx::read_color)
                .map(|c| hex(doc, &c))
                .collect();
        }
        _ => {}
    }
    spec.kind = kind;
    spec
}

/// The id of the 2010 extension's twin of a data bar rule.
fn ext_id(el: &Element) -> Option<String> {
    el.descendant(X14, "id").map(Element::text)
}

fn ext_lists(root: &Element) -> impl Iterator<Item = &Element> {
    root.child(ns::X, "extLst").into_iter().flat_map(Element::elements).flat_map(Element::elements)
}

/// A sheet's conditional formatting rules, highest priority first.
pub fn conditional_rules(doc: &Document, sheet: usize) -> Vec<RuleView> {
    let Some(root) = sheets(doc).get(sheet).and_then(|s| s.origin.get()) else { return Vec::new() };
    let mut out: Vec<(i64, RuleView)> = Vec::new();
    let mut twins = Vec::new();
    let priority = |el: &Element| el.attr("priority").and_then(|v| v.parse().ok()).unwrap_or(i64::MAX);
    for (i, el) in root
        .children_named(ns::X, "conditionalFormatting")
        .flat_map(|cf| cf.children_named(ns::X, "cfRule").map(move |r| (cf, r)))
        .enumerate()
    {
        let (cf, el) = el;
        twins.extend(ext_id(el));
        let spec = spec_of(doc, el, cf.attr("sqref").unwrap_or_default());
        let editable = EDITABLE.contains(&spec.kind.as_str()) && !(spec.kind == "aboveAverage" && el.attr("stdDev").is_some());
        out.push((priority(el), RuleView { id: format!("m{i}"), editable, spec }));
    }
    let ext = ext_lists(root)
        .filter(|l| l.local == "conditionalFormattings")
        .flat_map(|l| l.elements().filter(|e| e.local == "conditionalFormatting"));
    for (i, (cf, el)) in ext.flat_map(|cf| cf.elements().filter(|e| e.local == "cfRule").map(move |r| (cf, r))).enumerate() {
        if el.attr("id").is_some_and(|id| twins.iter().any(|t| t == id)) {
            continue;
        }
        let sqref = cf.elements().find(|e| e.local == "sqref").map(Element::text).unwrap_or_default();
        out.push((priority(el), RuleView { id: format!("x{i}"), editable: false, spec: spec_of(doc, el, &sqref) }));
    }
    out.sort_by_key(|(p, _)| *p);
    out.into_iter().map(|(_, v)| v).collect()
}

/// The differential format a rule applies, or `None` for scales and bars, which have none.
pub fn rule_dxf(spec: &RuleSpec) -> Option<Dxf> {
    if matches!(spec.kind.as_str(), "colorScale" | "dataBar") {
        return None;
    }
    Some(Dxf {
        fill: spec.fill.as_deref().and_then(color_of),
        color: spec.color.as_deref().and_then(color_of),
        bold: spec.bold.then_some(true),
        ..Dxf::default()
    })
}

fn quote(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

fn x(local: &str) -> Element {
    Element::new(ns::X, local)
}

fn formula(text: &str) -> Element {
    x("formula").with_text(text)
}

fn scale_color(hex: &str) -> Option<Element> {
    color_of(hex).map(|c| office_core::formats::xlsx::write_color(&c))
}

/// The `cfRule` for `spec` with priority `priority`, or why it can't be made.
fn rule_element(spec: &RuleSpec, at: CellRef, dxf: Option<usize>, priority: i64) -> Result<Element, &'static str> {
    let mut el = x("cfRule").with_attr("", "type", &spec.kind);
    if let Some(d) = dxf {
        el.set_attr("", "dxfId", d.to_string());
    }
    el.set_attr("", "priority", priority.to_string());
    let cell = at.to_string();
    let text = spec.text.trim();
    let text_rule = |el: &mut Element, operator: &str, f: String| {
        el.set_attr("", "operator", operator);
        el.set_attr("", "text", text);
        el.push(formula(&f));
    };
    match spec.kind.as_str() {
        "cellIs" => {
            const OPERATORS: &[&str] =
                &["between", "notBetween", "equal", "notEqual", "greaterThan", "lessThan", "greaterThanOrEqual", "lessThanOrEqual"];
            if !OPERATORS.contains(&spec.operator.as_str()) {
                return Err("Pick a comparison");
            }
            el.set_attr("", "operator", &spec.operator);
            el.push(formula(&value_formula(&spec.value1).ok_or("Type a value")?));
            if spec.operator.ends_with("etween") {
                el.push(formula(&value_formula(&spec.value2).ok_or("Type a second value")?));
            }
        }
        "containsText" | "notContainsText" | "beginsWith" | "endsWith" if text.is_empty() => return Err("Type the text"),
        "containsText" => text_rule(&mut el, "containsText", format!("NOT(ISERROR(SEARCH({},{cell})))", quote(text))),
        "notContainsText" => text_rule(&mut el, "notContains", format!("ISERROR(SEARCH({},{cell}))", quote(text))),
        "beginsWith" => text_rule(&mut el, "beginsWith", format!("LEFT({cell},LEN({q}))={q}", q = quote(text))),
        "endsWith" => text_rule(&mut el, "endsWith", format!("RIGHT({cell},LEN({q}))={q}", q = quote(text))),
        "containsBlanks" => {
            el.push(formula(&format!("LEN(TRIM({cell}))=0")));
        }
        "notContainsBlanks" => {
            el.push(formula(&format!("LEN(TRIM({cell}))>0")));
        }
        "duplicateValues" | "uniqueValues" => {}
        "top10" => {
            el.set_attr("", "rank", spec.rank.clamp(1, 1000).to_string());
            if spec.percent {
                el.set_attr("", "percent", "1");
            }
            if spec.bottom {
                el.set_attr("", "bottom", "1");
            }
        }
        "aboveAverage" => {
            if spec.below {
                el.set_attr("", "aboveAverage", "0");
            }
        }
        "expression" => {
            let f = spec.value1.trim();
            let f = f.strip_prefix('=').unwrap_or(f).trim();
            if f.is_empty() {
                return Err("Type a formula");
            }
            crate::formula::parse(f).map_err(|_| "That formula can't be read")?;
            el.push(formula(f));
        }
        "colorScale" => {
            let colors: Vec<Element> = spec.colors.iter().filter_map(|c| scale_color(c)).collect();
            if !(2..=3).contains(&colors.len()) {
                return Err("Pick two or three colors");
            }
            let mut body = x("colorScale").with_child(x("cfvo").with_attr("", "type", "min"));
            if colors.len() == 3 {
                body.push(x("cfvo").with_attr("", "type", "percentile").with_attr("", "val", "50"));
            }
            body.push(x("cfvo").with_attr("", "type", "max"));
            for c in colors {
                body.push(c);
            }
            el.push(body);
        }
        "dataBar" => {
            let color = spec.colors.first().and_then(|c| scale_color(c)).ok_or("Pick a color")?;
            el.push(
                x("dataBar")
                    .with_child(x("cfvo").with_attr("", "type", "min"))
                    .with_child(x("cfvo").with_attr("", "type", "max"))
                    .with_child(color),
            );
        }
        _ => return Err("Writan can't make that kind of rule"),
    }
    Ok(el)
}

/// Where rule `id` is: its `conditionalFormatting`'s index among `root`'s children, and its own
/// among that one's.
fn find_main(root: &Element, id: &str) -> Option<(usize, usize)> {
    let n: usize = id.strip_prefix('m')?.parse().ok()?;
    let mut seen = 0;
    for (i, node) in root.children.iter().enumerate() {
        let Node::Element(cf) = node else { continue };
        if !cf.is(ns::X, "conditionalFormatting") {
            continue;
        }
        for (j, rule) in cf.children.iter().enumerate() {
            if matches!(rule, Node::Element(r) if r.is(ns::X, "cfRule")) {
                if seen == n {
                    return Some((i, j));
                }
                seen += 1;
            }
        }
    }
    None
}

/// Takes empty lists out of the extension list, and the extension list if nothing's left.
pub(crate) fn prune_ext(root: &mut Element) {
    let Some(ext_lst) = root.child_mut(ns::X, "extLst") else { return };
    for ext in ext_lst.elements_mut() {
        for list in ext.elements_mut() {
            list.children.retain(|n| match n {
                Node::Element(e) if e.local == "conditionalFormatting" => e.elements().any(|r| r.local == "cfRule"),
                Node::Element(e) if e.local == "dataValidation" => e.elements().any(|r| r.local == "sqref" && !r.text().trim().is_empty()),
                Node::Element(e) if e.local == "sparklineGroup" => e.descendant(X14, "sparkline").is_some(),
                _ => true,
            });
            if list.local == "dataValidations" {
                let n = list.elements().filter(|e| e.local == "dataValidation").count();
                list.set_attr("", "count", n.to_string());
            }
        }
        ext.children.retain(|n| match n {
            Node::Element(e) if e.local == "conditionalFormattings" => e.elements().next().is_some(),
            Node::Element(e) if e.local == "dataValidations" => e.elements().any(|r| r.local == "dataValidation"),
            Node::Element(e) if e.local == "sparklineGroups" => e.elements().next().is_some(),
            _ => true,
        });
    }
    ext_lst.children.retain(|n| !matches!(n, Node::Element(e) if e.local == "ext" && e.elements().next().is_none()));
    if ext_lst.elements().next().is_none() {
        root.remove_children(ns::X, "extLst");
    }
}

/// Removes the 2010 extension's twin of a data bar rule.
fn remove_twin(root: &mut Element, id: &str) {
    let Some(ext_lst) = root.child_mut(ns::X, "extLst") else { return };
    for list in ext_lst.elements_mut().flat_map(Element::elements_mut).filter(|l| l.local == "conditionalFormattings") {
        for cf in list.elements_mut().filter(|e| e.local == "conditionalFormatting") {
            cf.children.retain(|n| !matches!(n, Node::Element(e) if e.local == "cfRule" && e.attr("id") == Some(id)));
        }
    }
    prune_ext(root);
}

/// Takes rule `id` out of `root`, with its data bar twin. Returns the element it was.
pub fn remove_rule(root: &mut Element, id: &str) -> Option<Element> {
    if let Some(n) = id.strip_prefix('x').and_then(|n| n.parse::<usize>().ok()) {
        let ext_lst = root.child_mut(ns::X, "extLst")?;
        let mut seen = 0;
        let mut taken = None;
        for list in ext_lst.elements_mut().flat_map(Element::elements_mut).filter(|l| l.local == "conditionalFormattings") {
            for cf in list.elements_mut().filter(|e| e.local == "conditionalFormatting") {
                let mut keep = Vec::with_capacity(cf.children.len());
                for node in std::mem::take(&mut cf.children) {
                    if let Node::Element(e) = &node {
                        if e.local == "cfRule" {
                            if seen == n && taken.is_none() {
                                seen += 1;
                                taken = Some(e.clone());
                                continue;
                            }
                            seen += 1;
                        }
                    }
                    keep.push(node);
                }
                cf.children = keep;
            }
        }
        prune_ext(root);
        return taken;
    }
    let (i, j) = find_main(root, id)?;
    let Node::Element(cf) = &mut root.children[i] else { return None };
    let Node::Element(rule) = cf.children.remove(j) else { return None };
    if !cf.elements().any(|e| e.is(ns::X, "cfRule")) {
        root.children.remove(i);
    }
    if let Some(twin) = ext_id(&rule) {
        remove_twin(root, &twin);
    }
    Some(rule)
}

/// Inserts `child` after the last child of its name, or where the schema puts it.
fn insert_after_own(root: &mut Element, child: Element) {
    let last = root.children.iter().rposition(|n| matches!(n, Node::Element(e) if e.is(ns::X, &child.local)));
    match last {
        Some(i) => root.children.insert(i + 1, Node::Element(child)),
        None => root.place(child, WORKSHEET),
    }
}

/// Adds rule `spec` to `root` (`id: None`) or puts it in place of rule `id`. A new rule comes
/// first, as in Excel; a changed one keeps its priority.
pub fn set_rule(root: &mut Element, id: Option<&str>, spec: &RuleSpec, dxf: Option<usize>) -> Result<(), &'static str> {
    let ranges = parse_ranges(&spec.range).ok_or("Type the cells it applies to, like A1:A10")?;
    let sq = sqref(&ranges);
    let at = ranges[0].start;
    let rule = match id {
        Some(id) => {
            if !id.starts_with('m') {
                return Err("Writan can't change that rule");
            }
            let old = find_main(root, id).and_then(|(i, j)| match &root.children[i] {
                Node::Element(cf) => match &cf.children[j] {
                    Node::Element(r) => Some((cf.attr("sqref").map(str::to_string), r.clone())),
                    _ => None,
                },
                _ => None,
            });
            let (old_sqref, old) = old.ok_or("That rule is gone")?;
            let priority = old.attr("priority").and_then(|v| v.parse().ok()).unwrap_or(1);
            let el = rule_element(spec, at, dxf, priority)?;
            let el = match old.attr("stopIfTrue") {
                Some(v) => el.with_attr("", "stopIfTrue", v),
                None => el,
            };
            let kept = recolored(&old, &el, &spec.kind);
            // Same cells: the rule stays where it is among its neighbors.
            if old_sqref.as_deref().and_then(parse_ranges).is_some_and(|r| r == ranges) {
                if let Some(twin) = ext_id(&old) {
                    match &kept {
                        Some(_) => recolor_twin(root, &twin, spec.colors.first().map(String::as_str)),
                        None => remove_twin(root, &twin),
                    }
                }
                let (i, j) = find_main(root, id).ok_or("That rule is gone")?;
                if let Node::Element(cf) = &mut root.children[i] {
                    cf.children[j] = Node::Element(kept.unwrap_or(el));
                }
                return Ok(());
            }
            // Other cells: a data bar's twin goes, since it names the old ones.
            remove_rule(root, id);
            kept.filter(|k| ext_id(k).is_none()).unwrap_or(el)
        }
        None => {
            let el = rule_element(spec, at, dxf, 1)?;
            bump_priorities(root);
            el
        }
    };
    insert_after_own(root, x("conditionalFormatting").with_attr("", "sqref", sq).with_child(rule));
    Ok(())
}

/// `old` with `fresh`'s colors, when both are the same kind of scale or bar with as many
/// colors: the thresholds and settings the inspector doesn't show stay as they were.
fn recolored(old: &Element, fresh: &Element, kind: &str) -> Option<Element> {
    if !matches!(kind, "colorScale" | "dataBar") || old.attr("type") != Some(kind) {
        return None;
    }
    let colors = |e: &Element| -> Option<Vec<Element>> {
        Some(e.elements().find(|b| b.local == kind)?.elements().filter(|c| c.local == "color").cloned().collect())
    };
    let (new, before) = (colors(fresh)?, colors(old)?);
    if new.len() != before.len() {
        return None;
    }
    let mut el = old.clone();
    let body = el.elements_mut().find(|b| b.local == kind)?;
    for (slot, color) in body.elements_mut().filter(|c| c.local == "color").zip(new) {
        *slot = color;
    }
    Some(el)
}

/// Gives a data bar's 2010 twin the bar's new color, where it has one of its own.
fn recolor_twin(root: &mut Element, id: &str, hex: Option<&str>) {
    let Some(rgb) = hex.and_then(|h| Rgb::parse(h.trim_start_matches('#'))) else { return };
    let Some(ext_lst) = root.child_mut(ns::X, "extLst") else { return };
    for list in ext_lst.elements_mut().flat_map(Element::elements_mut).filter(|l| l.local == "conditionalFormattings") {
        for rule in list.elements_mut().flat_map(Element::elements_mut).filter(|e| e.local == "cfRule" && e.attr("id") == Some(id)) {
            for fill in rule.elements_mut().flat_map(Element::elements_mut).filter(|e| e.local == "fillColor") {
                fill.attrs.retain(|a| a.is_ns_decl());
                fill.set_attr("", "rgb", format!("FF{}", rgb.hex()));
            }
        }
    }
}

/// Moves every rule one priority down, to make room for a new first one.
fn bump_priorities(root: &mut Element) {
    fn walk(el: &mut Element) {
        for child in el.elements_mut() {
            if child.local == "cfRule" {
                if let Some(p) = child.attr("priority").and_then(|v| v.parse::<i64>().ok()) {
                    child.set_attr("", "priority", (p.saturating_add(1)).to_string());
                }
            } else if matches!(child.local.as_str(), "conditionalFormatting" | "conditionalFormattings" | "ext") {
                walk(child);
            }
        }
    }
    walk(root);
    if let Some(ext) = root.child_mut(ns::X, "extLst") {
        walk(ext);
    }
}

/// `r` without the cells of `cut`, as up to four ranges.
pub(crate) fn subtract(r: Range, cut: Range) -> Vec<Range> {
    let overlaps = r.start.row <= cut.end.row && cut.start.row <= r.end.row && r.start.col <= cut.end.col && cut.start.col <= r.end.col;
    if !overlaps {
        return vec![r];
    }
    let mut out = Vec::new();
    let span = |r0: u32, c0: u32, r1: u32, c1: u32| Range { start: CellRef::new(r0, c0), end: CellRef::new(r1, c1) };
    if r.start.row < cut.start.row {
        out.push(span(r.start.row, r.start.col, cut.start.row - 1, r.end.col));
    }
    if r.end.row > cut.end.row {
        out.push(span(cut.end.row + 1, r.start.col, r.end.row, r.end.col));
    }
    let (top, bottom) = (r.start.row.max(cut.start.row), r.end.row.min(cut.end.row));
    if r.start.col < cut.start.col {
        out.push(span(top, r.start.col, bottom, cut.start.col - 1));
    }
    if r.end.col > cut.end.col {
        out.push(span(top, cut.end.col + 1, bottom, r.end.col));
    }
    out
}

/// `sqref` without the cells of `cut`, and how far its first cell moved, which relative
/// references in its formulas count from. `None` if it didn't change.
fn without(sqref: &str, cut: Range) -> Option<(String, (i64, i64))> {
    let ranges: Vec<Range> = sqref.split_whitespace().filter_map(|r| Range::parse(r.trim_start_matches('$'))).collect();
    let left: Vec<Range> = ranges
        .iter()
        .flat_map(|r| {
            let mut pieces = subtract(*r, cut);
            pieces.sort_by_key(|p| (p.start.row, p.start.col));
            pieces
        })
        .collect();
    if left == ranges {
        return None;
    }
    let moved = match (ranges.first(), left.first()) {
        (Some(a), Some(b)) => (i64::from(b.start.row) - i64::from(a.start.row), i64::from(b.start.col) - i64::from(a.start.col)),
        _ => (0, 0),
    };
    Some((self::sqref(&left), moved))
}

/// Moves a validation's relative references to count from its new first cell.
fn rebase(dv: &mut Element, (rows, cols): (i64, i64)) {
    if (rows, cols) == (0, 0) {
        return;
    }
    for f in dv.elements_mut().filter(|e| matches!(e.local.as_str(), "formula1" | "formula2")) {
        // In the 2010 extension the formula is in an `xm:f` inside.
        let nested = f.elements().any(|e| e.local == "f");
        let target = match nested {
            true => f.elements_mut().find(|e| e.local == "f").unwrap(),
            false => f,
        };
        if let Ok(next) = crate::formula::shift(&target.text(), rows, cols) {
            target.children = vec![Node::Text(next)];
        }
    }
}

/// Takes data validation off the cells of `cut`, in both places Excel keeps it.
pub fn clear_validation(root: &mut Element, cut: Range) {
    if let Some(list) = root.child_mut(ns::X, "dataValidations") {
        for dv in list.elements_mut().filter(|e| e.is(ns::X, "dataValidation")) {
            if let Some((next, moved)) = dv.attr("sqref").and_then(|s| without(s, cut)) {
                dv.set_attr("", "sqref", next);
                rebase(dv, moved);
            }
        }
        list.children.retain(
            |n| !matches!(n, Node::Element(e) if e.is(ns::X, "dataValidation") && e.attr("sqref").is_none_or(|s| s.trim().is_empty())),
        );
        let n = list.children_named(ns::X, "dataValidation").count();
        if n == 0 {
            root.remove_children(ns::X, "dataValidations");
        } else {
            list.set_attr("", "count", n.to_string());
        }
    }
    if let Some(ext_lst) = root.child_mut(ns::X, "extLst") {
        for list in ext_lst.elements_mut().flat_map(Element::elements_mut).filter(|l| l.local == "dataValidations") {
            for dv in list.elements_mut().filter(|e| e.local == "dataValidation") {
                let Some(moved) = dv.elements_mut().find(|e| e.local == "sqref").and_then(|s| {
                    let (next, moved) = without(&s.text(), cut)?;
                    s.children = vec![Node::Text(next)];
                    Some(moved)
                }) else {
                    continue;
                };
                rebase(dv, moved);
            }
        }
        prune_ext(root);
    }
}

/// Data validation as the inspector shows and sends it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ValidationSpec {
    /// The cells it covers (shown, not sent).
    pub range: String,
    /// `any`, `list`, `whole`, `decimal`, `date`, `textLength` or `custom`.
    pub kind: String,
    pub operator: String,
    /// As typed: a list's items (`Yes, No`) or `=` and its cells; a number, date or formula.
    pub value1: String,
    pub value2: String,
    pub allow_blank: bool,
    /// Whether a list shows its arrow.
    pub dropdown: bool,
    pub prompt_title: String,
    pub prompt: String,
    /// Whether a value that doesn't fit is refused or warned about. A rule read with its alert
    /// off keeps it off; the inspector turns it on for a new one.
    pub show_error: bool,
    /// `stop`, `warning` or `information`.
    pub error_style: String,
    pub error_title: String,
    pub error: String,
}

impl crate::validation::Validation {
    /// The rule as the inspector shows it.
    pub fn spec(&self, system: DateSystem) -> ValidationSpec {
        let value = |f: &Option<String>| {
            let Some(f) = f.as_deref() else { return String::new() };
            match self.kind.as_str() {
                "list" => match f.trim().strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
                    Some(items) => items.split(',').map(str::trim).collect::<Vec<_>>().join(", "),
                    None => format!("={}", f.trim()),
                },
                "custom" => format!("={}", f.trim()),
                "date" => match f.trim().parse::<f64>().ok().and_then(|n| dates::from_serial(n, system)) {
                    Some(d) => format!("{:04}-{:02}-{:02}", d.year, d.month, d.day),
                    None => format!("={}", f.trim()),
                },
                _ => formula_value(f),
            }
        };
        ValidationSpec {
            range: sqref(self.ranges()),
            kind: if self.kind == "none" { "any".into() } else { self.kind.clone() },
            operator: self.operator.clone(),
            value1: value(&self.formula1),
            value2: value(&self.formula2),
            allow_blank: self.allow_blank,
            dropdown: self.dropdown,
            prompt_title: self.prompt_title.clone().unwrap_or_default(),
            prompt: self.prompt.clone().unwrap_or_default(),
            show_error: self.show_error,
            error_style: self.error_style.clone(),
            error_title: self.error_title.clone().unwrap_or_default(),
            error: self.error.clone().unwrap_or_default(),
        }
    }
}

/// A value typed for a date rule: a date, a number or `=` and a formula.
fn date_formula(input: &str, system: DateSystem) -> Option<String> {
    let t = input.trim();
    if let Some((d, _)) = crate::view::parse_typed_date(t) {
        return Some(format_number(dates::to_serial(d, system)));
    }
    value_formula(t).filter(|f| !f.starts_with('"'))
}

/// Gives the cells of `range` the validation `spec` says, in place of what they had.
pub fn set_validation(root: &mut Element, range: Range, spec: &ValidationSpec, system: DateSystem) -> Result<(), &'static str> {
    let kind = spec.kind.as_str();
    let has_prompt = !spec.prompt.trim().is_empty() || !spec.prompt_title.trim().is_empty();
    let mut el = x("dataValidation");
    let between = matches!(spec.operator.as_str(), "between" | "notBetween" | "");
    let (f1, f2) = match kind {
        "any" => (None, None),
        "list" => {
            let source = spec.value1.trim();
            let f = match source.strip_prefix('=') {
                Some(f) if !f.trim().is_empty() => f.trim().to_string(),
                Some(_) => return Err("Type the list's cells"),
                None => {
                    let items: Vec<String> = source.split(',').map(|s| s.trim().replace('"', "")).filter(|s| !s.is_empty()).collect();
                    if items.is_empty() {
                        return Err("Type the choices, separated by commas");
                    }
                    let list = items.join(",");
                    // Excel refuses a written-out list longer than this.
                    if list.chars().count() > 255 {
                        return Err("A typed list can have at most 255 characters");
                    }
                    format!("\"{list}\"")
                }
            };
            (Some(f), None)
        }
        "custom" => {
            let f = spec.value1.trim();
            let f = f.strip_prefix('=').unwrap_or(f).trim();
            if f.is_empty() {
                return Err("Type a formula");
            }
            (Some(f.to_string()), None)
        }
        "whole" | "decimal" | "textLength" | "date" => {
            let read = |v: &str| if kind == "date" { date_formula(v, system) } else { value_formula(v).filter(|f| !f.starts_with('"')) };
            let a = read(&spec.value1).ok_or(if kind == "date" { "Type a date, like 2026-01-31" } else { "Type a number" })?;
            let b = if between {
                Some(read(&spec.value2).ok_or(if kind == "date" { "Type a second date" } else { "Type a second number" })?)
            } else {
                None
            };
            (Some(a), b)
        }
        _ => return Err("Writan can't make that kind of rule"),
    };
    if kind != "any" {
        el.set_attr("", "type", kind);
        if matches!(kind, "whole" | "decimal" | "textLength" | "date") && !spec.operator.is_empty() && spec.operator != "between" {
            el.set_attr("", "operator", &spec.operator);
        }
    } else if !has_prompt {
        clear_validation(root, range);
        return Ok(());
    }
    if spec.allow_blank {
        el.set_attr("", "allowBlank", "1");
    }
    if kind == "list" && !spec.dropdown {
        el.set_attr("", "showDropDown", "1");
    }
    if has_prompt {
        el.set_attr("", "showInputMessage", "1");
    }
    if kind != "any" && spec.show_error {
        el.set_attr("", "showErrorMessage", "1");
        if matches!(spec.error_style.as_str(), "warning" | "information") {
            el.set_attr("", "errorStyle", &spec.error_style);
        }
    }
    for (k, v) in [("errorTitle", &spec.error_title), ("error", &spec.error), ("promptTitle", &spec.prompt_title), ("prompt", &spec.prompt)]
    {
        // Excel's own limits on a validation's messages.
        let limit = if k.ends_with("itle") { 32 } else { 255 };
        let v: String = v.trim().chars().take(limit).collect();
        if !v.is_empty() {
            el.set_attr("", k, v);
        }
    }
    el.set_attr("", "sqref", range.to_string());
    if let Some(f) = f1 {
        el.push(x("formula1").with_text(f));
    }
    if let Some(f) = f2 {
        el.push(x("formula2").with_text(f));
    }
    clear_validation(root, range);
    match root.child_mut(ns::X, "dataValidations") {
        Some(list) => {
            list.push(el);
            let n = list.children_named(ns::X, "dataValidation").count();
            list.set_attr("", "count", n.to_string());
        }
        None => root.place(x("dataValidations").with_attr("", "count", "1").with_child(el), WORKSHEET),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(s: &str) -> Range {
        Range::parse(s).unwrap()
    }

    #[test]
    fn subtracting_a_range_leaves_the_rest() {
        assert_eq!(subtract(r("A1:C3"), r("B2")), vec![r("A1:C1"), r("A3:C3"), r("A2"), r("C2")]);
        assert_eq!(subtract(r("A1:A5"), r("A1:A5")), Vec::<Range>::new());
        assert_eq!(subtract(r("A1:A5"), r("C1")), vec![r("A1:A5")]);
        assert_eq!(without("A1:A10 C1", r("A6:A20")), Some(("A1:A5 C1".to_string(), (0, 0))));
        assert_eq!(without("B1:B3", r("B1")), Some(("B2:B3".to_string(), (1, 0))));
        assert_eq!(without("C1", r("A1")), None);
    }

    #[test]
    fn typed_values_and_formulas() {
        assert_eq!(value_formula("10").as_deref(), Some("10"));
        assert_eq!(value_formula("Done").as_deref(), Some("\"Done\""));
        assert_eq!(value_formula("=$B$1").as_deref(), Some("$B$1"));
        assert_eq!(value_formula("  "), None);
        for typed in ["10", "Done", "=$B$1", "say \"hi\""] {
            assert_eq!(formula_value(&value_formula(typed).unwrap()), typed);
        }
        assert_eq!(parse_ranges("a1:b2, $D$4").unwrap(), vec![r("A1:B2"), r("D4")]);
        assert_eq!(parse_ranges("A1:B2 nope"), None);
    }
}
