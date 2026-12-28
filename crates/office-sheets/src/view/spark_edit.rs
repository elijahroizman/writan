//! Making and changing sparklines. Behind the on-demand module's door with the pivot tables (`pivot::ask`).
//!
//! As in Excel, sparklines made together are a group that looks the same, and changing one changes its group.
//! Each change is a step for the groups' own markup ([`Place::Spark`]), like a rule's, which merges with
//! someone else's (`carried_sparks::sparks_now`).

use office_core::formats::xlsx::read_color;
use office_core::model::{format_number, make_ref, parse_ref, CellRef, Range};
use office_core::units::parse_bool;
use office_core::xml::{Element, Node};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::carried_sparks::{all_sparks, bare, with_sparks};
use super::follow::{Place, RuleMove};
use super::{CStep, SheetsView};

const X14: &str = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";
const XM: &str = "http://schemas.microsoft.com/office/excel/2006/main";

/// Excel's own limit is the sheet's; this many are made at once.
const MAX: u32 = 5_000;

/// The parts of a sparkline with a color of their own, as the file orders them.
const COLORS: [&str; 8] = ["Series", "Negative", "Axis", "Markers", "First", "Last", "High", "Low"];

const NONE_THERE: &str = "There are no sparklines in these cells.";

/// The points that can be marked: the attributes that say so.
const MARKS: [&str; 6] = ["high", "low", "first", "last", "negative", "markers"];

/// The colors Excel gives a new one, but the axis's: a theme color's number and tint.
const NEW: [(&str, &str, &str); 7] = [
    ("Series", "4", "-0.499984740745262"),
    ("Negative", "5", ""),
    ("Markers", "4", "-0.499984740745262"),
    ("First", "4", "0.39997558519241921"),
    ("Last", "4", "0.39997558519241921"),
    ("High", "4", ""),
    ("Low", "4", ""),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SparkKind {
    Line,
    Column,
    WinLoss,
}

/// An end of the values' axis: each sparkline's own, the same for the group, or a number.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Limit {
    Set(f64),
    Shared(Shared),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Shared {
    Own,
    Group,
}

/// Cells, as the app says them.
#[derive(Clone, Copy, Deserialize)]
pub struct Cells {
    r0: u32,
    c0: u32,
    r1: u32,
    c1: u32,
}

impl From<Cells> for Range {
    fn from(c: Cells) -> Range {
        Range { start: CellRef::new(c.r0, c.c0), end: CellRef::new(c.r1, c.c1) }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "spark")]
pub enum Ask {
    /// The group with a sparkline in one of these cells: a `SparkView`, or null.
    At { sheet: usize, range: Cells },
    /// All of a sheet's groups.
    List { sheet: usize },
    /// Puts sparklines of `data` in the cells `to`, one for each of its rows or columns.
    Add {
        sheet: usize,
        data: String,
        to: String,
        kind: SparkKind,
        /// What else is to be different from a new one.
        #[serde(default)]
        patch: Box<Patch>,
    },
    /// Changes the groups with a sparkline in `range`.
    Set { sheet: usize, range: Cells, patch: Box<Patch> },
    /// Has the group with a sparkline in `range` show other cells, or be in others. What isn't said stays.
    Move { sheet: usize, range: Cells, data: Option<String>, to: Option<String> },
    /// Takes out the sparklines in `range`, or the whole of their groups.
    Clear {
        sheet: usize,
        range: Cells,
        #[serde(default)]
        groups: bool,
    },
    /// Makes one group of the sparklines in `range`, or gives each a group of its own.
    Group { sheet: usize, range: Cells, together: bool },
}

/// A change to how sparklines look. What isn't there stays.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Patch {
    kind: Option<SparkKind>,
    /// In points.
    weight: Option<f64>,
    /// What an empty cell is: `gap`, `zero` or `span`.
    blanks: Option<String>,
    /// Whether they show hidden rows and columns.
    hidden: Option<bool>,
    axis: Option<bool>,
    min: Option<Limit>,
    max: Option<Limit>,
    /// Which points are marked, by [`MARKS`].
    marks: std::collections::BTreeMap<String, bool>,
    /// `RRGGBB` for the parts of [`COLORS`], in lowercase.
    colors: std::collections::BTreeMap<String, String>,
}

/// A group of sparklines, as the inspector shows it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SparkView {
    kind: SparkKind,
    weight: f64,
    blanks: String,
    hidden: bool,
    axis: bool,
    min: Limit,
    max: Limit,
    marks: Vec<&'static str>,
    /// `RRGGBB` for each of [`COLORS`].
    colors: Vec<(String, String)>,
    /// The cells they show and the ones they're in, when each is one block.
    data: Option<String>,
    to: Option<String>,
    count: usize,
}

fn child<'a>(el: &'a Element, name: &str) -> Option<&'a Element> {
    el.elements().find(|e| e.local == *name)
}

fn flag(g: &Element, name: &str) -> bool {
    g.attr(name).and_then(parse_bool).unwrap_or(false)
}

fn sparkline(at: CellRef, f: &str) -> Element {
    let text = |name: &str, text: String| Element::new(XM, name).with_text(text);
    Element::new(X14, "sparkline").with_child(text("f", f.to_string())).with_child(text("sqref", at.to_string()))
}

/// A group that looks like `look`, which has no sparklines ([`bare`]), with these, or `None` for none: Excel says an
/// empty one is damage.
pub(super) fn holding(mut look: Element, sparks: &[(CellRef, String)]) -> Option<Element> {
    let mut list = Element::new(X14, "sparklines");
    sparks.iter().for_each(|(at, f)| _ = list.push(sparkline(*at, f)));
    look.push(list);
    (!sparks.is_empty()).then_some(look)
}

/// A group that's not the one it was made from has no id of that one's.
fn anew(mut g: Element) -> Element {
    g.attrs.retain(|a| a.is_ns_decl() || a.local != "uid");
    g
}

fn rgb_element(name: &str, hex: &str) -> Element {
    Element::new(X14, &format!("color{name}")).with_attr("", "rgb", format!("FF{hex}"))
}

fn put_color(g: &mut Element, color: Element) {
    let rank = |name: &str| COLORS.iter().position(|c| name.strip_prefix("color") == Some(*c));
    let own = rank(&color.local);
    if let Some(there) = g.elements_mut().find(|e| e.local == color.local) {
        *there = color;
        return;
    }
    let before = |n: &Node| matches!(n, Node::Element(e) if rank(&e.local).is_some_and(|r| Some(r) < own));
    let at = g.children.iter().rposition(before).map_or(0, |i| i + 1);
    g.children.insert(at, Node::Element(color));
}

/// Sets an attribute, or takes it out when it says what a file without it does.
fn put_attr(g: &mut Element, name: &str, value: Option<String>) {
    match value {
        Some(v) => g.set_attr("", name, v),
        None => g.attrs.retain(|a| a.is_ns_decl() || a.local != *name),
    }
}

fn put_limit(g: &mut Element, (kind, value): (&str, &str), limit: Limit) {
    let (said, number) = match limit {
        Limit::Set(v) if v.is_finite() => (Some("custom"), Some(format_number(v))),
        Limit::Shared(Shared::Group) => (Some("group"), None),
        _ => (None, None),
    };
    put_attr(g, kind, said.map(Into::into));
    put_attr(g, value, number);
}

/// Cells as someone types them, on `sheet` unless they say another.
fn typed(text: &str, sheet: &str) -> Option<(String, Range)> {
    let text = text.trim().trim_start_matches('=');
    let (name, r) = match text.contains('!') {
        true => parse_ref(text)?,
        false => (sheet.to_string(), Range::parse(&text.replace('$', ""))?),
    };
    (r.end.row < crate::MAX_ROWS && r.end.col < crate::MAX_COLS).then_some((name, r))
}

/// The cells for sparklines, one by one.
fn places(to: Range) -> Result<Vec<CellRef>, &'static str> {
    if to.rows() > 1 && to.cols() > 1 {
        return Err("Sparklines go in one row or one column of cells.");
    }
    if to.rows().max(to.cols()) > MAX {
        return Err("That’s more sparklines than can be made at once.");
    }
    Ok((to.start.row..=to.end.row).flat_map(|r| (to.start.col..=to.end.col).map(move |c| CellRef::new(r, c))).collect())
}

/// What the sparkline in each of the cells `to` shows of the block `data`.
fn laid(data: (&str, Range), to: &[CellRef]) -> Result<Vec<(CellRef, String)>, &'static str> {
    let (sheet, cells) = data;
    let count = to.len() as u32;
    // A row for each cell when they're below each other, or whichever way there are as many.
    let by_rows = match (cells.rows() == count, cells.cols() == count) {
        (true, true) => count == 1 || to[0].col == to[1].col,
        (true, false) => true,
        (false, true) => false,
        _ => return Err("Pick as many cells for the sparklines as the data has rows or columns."),
    };
    let one = |(i, at): (u32, &CellRef)| {
        let (start, end) = (cells.start, cells.end);
        let shows = if by_rows {
            Range { start: CellRef::new(start.row + i, start.col), end: CellRef::new(start.row + i, end.col) }
        } else {
            Range { start: CellRef::new(start.row, start.col + i), end: CellRef::new(end.row, start.col + i) }
        };
        // As Excel writes them, without the `$`s.
        (*at, make_ref(sheet, shows).rsplit_once('!').map_or(String::new(), |(name, r)| format!("{name}!{}", r.replace('$', ""))))
    };
    Ok((0..count).zip(to).map(one).collect())
}

/// The one block these ranges make up, side by side.
fn block(ranges: &[Range]) -> Option<Range> {
    let first = *ranges.first()?;
    let all = ranges.iter().fold(first, |a, r| Range {
        start: CellRef::new(a.start.row.min(r.start.row), a.start.col.min(r.start.col)),
        end: CellRef::new(a.end.row.max(r.end.row), a.end.col.max(r.end.col)),
    });
    let area = |r: &Range| u64::from(r.rows()) * u64::from(r.cols());
    (ranges.iter().map(area).sum::<u64>() == area(&all)).then_some(all)
}

impl SheetsView {
    fn spark_groups(&self, sheet: usize) -> Vec<Element> {
        let root = self.sheets().get(sheet).and_then(|s| s.origin.get());
        root.map_or(Vec::new(), |root| Place::Spark.all(root).into_iter().cloned().collect())
    }

    fn change_sparks(&mut self, sheet: usize, rules: Vec<(Vec<Element>, Vec<Element>)>) {
        let same = |(from, to): &(Vec<Element>, Vec<Element>)| {
            from.len() == to.len() && from.iter().zip(to).all(|(a, b)| a.to_xml_string() == b.to_xml_string())
        };
        let rules = rules.into_iter().filter(|r| !same(r));
        let rules: Vec<RuleMove> =
            rules.map(|(from, to)| RuleMove { sheet, place: Place::Spark, at: None, from, to, set: false }).collect();
        if rules.is_empty() {
            return;
        }
        let before = self.sel;
        let step = self.followed(&[], &rules);
        if !matches!(&step, CStep::Follow { rules, .. } if rules.is_empty()) {
            self.changed(Some(sheet));
            self.record_step(step, before);
        }
    }

    /// What takes the sparklines out of these cells.
    fn without_sparks(&self, sheet: usize, gone: &dyn Fn(CellRef) -> bool) -> Vec<(Vec<Element>, Vec<Element>)> {
        let mut out = Vec::new();
        for g in self.spark_groups(sheet) {
            if all_sparks(&g).iter().any(|(at, _)| gone(*at)) {
                let now = with_sparks(&g, &mut |at, f| if gone(at) { Vec::new() } else { vec![(at, f.to_string())] });
                out.push((vec![g], now.into_iter().collect()));
            }
        }
        out
    }

    fn spark_at(&self, sheet: usize, range: Range) -> Option<SparkView> {
        let there = |g: &Element| all_sparks(g).iter().any(|(at, _)| range.contains(*at));
        self.spark_groups(sheet).into_iter().find(there).map(|g| self.spark_view(sheet, &g))
    }

    fn spark_view(&self, sheet: usize, g: &Element) -> SparkView {
        let theme = self.doc.theme.as_ref();
        let color = |name: &&str| {
            let el = child(g, &format!("color{name}"));
            let hex = el.and_then(read_color).map(|c| c.resolve(&|n| theme?.scheme_color(n)).rgb.hex());
            // What's drawn when the file doesn't say.
            let plain = if *name == "Axis" { "000000" } else { "376092" };
            (name.to_lowercase(), hex.unwrap_or_else(|| plain.into()))
        };
        let number = |k: &str| g.attr(k).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite());
        let limit = |kind: &str, value: &str| match g.attr(kind) {
            Some("group") => Limit::Shared(Shared::Group),
            Some("custom") => number(value).map_or(Limit::Shared(Shared::Own), Limit::Set),
            _ => Limit::Shared(Shared::Own),
        };
        let sparks = all_sparks(g);
        let here = &self.sheets()[sheet].name;
        let shown: Option<Vec<(String, Range)>> = sparks.iter().map(|(_, f)| typed(f, here)).collect();
        let shown = shown.filter(|s| s.windows(2).all(|w| w[0].0.eq_ignore_ascii_case(&w[1].0)));
        let data = shown.and_then(|s| Some((s.first()?.0.clone(), block(&s.iter().map(|r| r.1).collect::<Vec<_>>())?)));
        let cells: Vec<Range> = sparks.iter().map(|(at, _)| Range { start: *at, end: *at }).collect();
        SparkView {
            kind: match g.attr("type") {
                Some("column") => SparkKind::Column,
                Some("stacked") => SparkKind::WinLoss,
                _ => SparkKind::Line,
            },
            weight: number("lineWeight").unwrap_or(0.75),
            blanks: g.attr("displayEmptyCellsAs").unwrap_or("zero").to_string(),
            hidden: flag(g, "displayHidden"),
            axis: flag(g, "displayXAxis"),
            min: limit("minAxisType", "manualMin"),
            max: limit("maxAxisType", "manualMax"),
            marks: MARKS.into_iter().filter(|m| flag(g, m)).collect(),
            colors: COLORS.iter().map(color).collect(),
            data: data.map(|(name, r)| {
                if name.eq_ignore_ascii_case(here) {
                    r.to_string()
                } else {
                    format!("{}!{r}", office_core::model::quote_sheet(&name))
                }
            }),
            to: block(&cells).map(|r| if r.start == r.end { r.start.to_string() } else { r.to_string() }),
            count: sparks.len(),
        }
    }

    fn sheet_named(&self, sheet: usize) -> Result<String, String> {
        Ok(self.sheets().get(sheet).map(|s| s.name.clone()).ok_or("There’s no such sheet.")?)
    }

    /// Each of the cells typed for sparklines on `sheet`.
    fn spark_places(&self, sheet: usize, to: &str) -> Result<Vec<CellRef>, String> {
        let here = self.sheet_named(sheet)?;
        let (on, to) = typed(to, &here).ok_or("Say which cells they go in, like G2:G6.")?;
        if !on.eq_ignore_ascii_case(&here) {
            return Err("Sparklines go on the sheet that’s open. Their data can be on another.".into());
        }
        Ok(places(to)?)
    }

    /// What the sparklines in the cells `to` show of the cells typed for their data.
    fn spark_cells(&self, sheet: usize, data: &str, to: &[CellRef]) -> Result<Vec<(CellRef, String)>, String> {
        let (name, shows) = typed(data, &self.sheet_named(sheet)?).ok_or("The data is cells like B2:F6.")?;
        let named = self.sheets().iter().find(|s| s.name.eq_ignore_ascii_case(&name)).map(|s| s.name.clone());
        Ok(laid((&named.ok_or("There’s no such sheet.")?, shows), to)?)
    }
}

/// A group with a change to how it looks.
fn set_spark(g: &Element, patch: &Patch) -> Result<Element, String> {
    let mut g = g.clone();
    if let Some(kind) = patch.kind {
        let said = match kind {
            SparkKind::Line => None,
            SparkKind::Column => Some("column"),
            SparkKind::WinLoss => Some("stacked"),
        };
        put_attr(&mut g, "type", said.map(Into::into));
    }
    if let Some(w) = patch.weight.filter(|w| w.is_finite()) {
        put_attr(&mut g, "lineWeight", Some(format_number(w.clamp(0.25, 1584.0))));
    }
    if let Some(b) = patch.blanks.as_deref().filter(|b| ["gap", "zero", "span"].contains(b)) {
        put_attr(&mut g, "displayEmptyCellsAs", Some(b.into()));
    }
    let mut switch = |name: &str, on: Option<bool>| {
        if let Some(on) = on {
            put_attr(&mut g, name, on.then(|| "1".into()));
        }
    };
    switch("displayHidden", patch.hidden);
    switch("displayXAxis", patch.axis);
    for mark in MARKS {
        switch(mark, patch.marks.get(mark).copied());
    }
    if let Some(min) = patch.min {
        put_limit(&mut g, ("minAxisType", "manualMin"), min);
    }
    if let Some(max) = patch.max {
        put_limit(&mut g, ("maxAxisType", "manualMax"), max);
    }
    for (name, said) in &patch.colors {
        let hex = said.trim_start_matches('#').to_ascii_uppercase();
        let part = COLORS.iter().find(|c| c.eq_ignore_ascii_case(name)).ok_or("There’s no such color in a sparkline.")?;
        if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err("A color is like #4472C4.".into());
        }
        put_color(&mut g, rgb_element(part, &hex));
    }
    Ok(g)
}

/// A new group, in the colors Excel gives one.
fn new_group(kind: SparkKind) -> Element {
    let mut g = Element::new(X14, "sparklineGroup");
    match kind {
        SparkKind::Line => {}
        SparkKind::Column => g.set_attr("", "type", "column"),
        SparkKind::WinLoss => g.set_attr("", "type", "stacked"),
    }
    g.set_attr("", "displayEmptyCellsAs", "gap");
    if kind == SparkKind::WinLoss {
        // Losses are in a color of their own.
        g.set_attr("", "negative", "1");
    }
    for (name, theme, tint) in NEW {
        let color = Element::new(X14, &format!("color{name}")).with_attr("", "theme", theme);
        put_color(&mut g, if tint.is_empty() { color } else { color.with_attr("", "tint", tint) });
    }
    put_color(&mut g, rgb_element("Axis", "000000"));
    g
}

/// Answers one of the above. A refusal is an error that says why.
pub fn answer(v: &mut SheetsView, ask: Ask) -> Result<Value, String> {
    let to_value = |v: &dyn Fn() -> serde_json::Result<Value>| v().map_err(|e| e.to_string());
    Ok(match ask {
        Ask::At { sheet, range } => {
            let range = Range::from(range);
            let view = v.spark_at(sheet, range);
            to_value(&|| serde_json::to_value(&view))?
        }
        Ask::List { sheet } => {
            let views: Vec<SparkView> = v.spark_groups(sheet).iter().map(|g| v.spark_view(sheet, g)).collect();
            to_value(&|| serde_json::to_value(&views))?
        }
        Ask::Add { sheet, data, to, kind, patch } => {
            let sparks = v.spark_cells(sheet, &data, &v.spark_places(sheet, &to)?)?;
            let mut rules = v.without_sparks(sheet, &|at| sparks.iter().any(|s| s.0 == at));
            rules.push((Vec::new(), holding(set_spark(&new_group(kind), &patch)?, &sparks).into_iter().collect()));
            v.change_sparks(sheet, rules);
            Value::Null
        }
        Ask::Set { sheet, range, patch } => {
            let range = Range::from(range);
            let mut rules = Vec::new();
            for g in v.spark_groups(sheet) {
                if all_sparks(&g).iter().any(|(at, _)| range.contains(*at)) {
                    let now = set_spark(&g, &patch)?;
                    rules.push((vec![g], vec![now]));
                }
            }
            if rules.is_empty() {
                return Err(NONE_THERE.into());
            }
            v.change_sparks(sheet, rules);
            Value::Null
        }
        Ask::Move { sheet, range, data, to } => {
            let range = Range::from(range);
            let groups = v.spark_groups(sheet);
            let there = |g: &&Element| all_sparks(g).iter().any(|(at, _)| range.contains(*at));
            let own = groups.iter().find(there).ok_or(NONE_THERE)?;
            // From the first cell to the last. Each goes on showing what it does, unless their data is another.
            let mut sparks = all_sparks(own);
            let mut order: Vec<usize> = (0..sparks.len()).collect();
            order.sort_by_key(|&i| (sparks[i].0.row, sparks[i].0.col));
            let to = to.map(|to| v.spark_places(sheet, &to)).transpose()?;
            if let Some(data) = data {
                let to = to.unwrap_or_else(|| order.iter().map(|&i| sparks[i].0).collect());
                let laid = v.spark_cells(sheet, &data, &to)?;
                if laid.len() == sparks.len() {
                    order.into_iter().zip(laid).for_each(|(i, s)| sparks[i] = s);
                } else {
                    sparks = laid;
                }
            } else if let Some(to) = to {
                if to.len() != sparks.len() {
                    return Err(format!("Pick {} cells, one for each of the sparklines.", sparks.len()));
                }
                order.into_iter().zip(to).for_each(|(i, at)| sparks[i].0 = at);
            }
            // The cells it comes to lose the ones that were in them.
            let gone = v.without_sparks(sheet, &|at| sparks.iter().any(|s| s.0 == at));
            let text = own.to_xml_string();
            let mut rules: Vec<_> = gone.into_iter().filter(|(from, _)| from[0].to_xml_string() != text).collect();
            rules.push((vec![own.clone()], holding(bare(own), &sparks).into_iter().collect()));
            v.change_sparks(sheet, rules);
            Value::Null
        }
        Ask::Clear { sheet, range, groups } => {
            let range = Range::from(range);
            let rules: Vec<_> = if groups {
                let all = v.spark_groups(sheet).into_iter();
                all.filter(|g| all_sparks(g).iter().any(|(at, _)| range.contains(*at))).map(|g| (vec![g], Vec::new())).collect()
            } else {
                v.without_sparks(sheet, &|at| range.contains(at))
            };
            if rules.is_empty() {
                return Err(NONE_THERE.into());
            }
            v.change_sparks(sheet, rules);
            Value::Null
        }
        Ask::Group { sheet, range, together } => {
            let range = Range::from(range);
            // Each with the look of its group, which can be of thousands.
            let mut looks: Vec<Element> = Vec::new();
            let mut picked: Vec<(CellRef, String, usize)> = Vec::new();
            for g in v.spark_groups(sheet) {
                picked.extend(all_sparks(&g).into_iter().filter(|(at, _)| range.contains(*at)).map(|(at, f)| (at, f, looks.len())));
                looks.push(anew(bare(&g)));
            }
            let mut rules = v.without_sparks(sheet, &|at| range.contains(at));
            picked.sort_by_key(|p| (p.0.row, p.0.col));
            let Some(&(_, _, look)) = picked.first() else { return Err(NONE_THERE.into()) };
            let new: Vec<Element> = if together {
                let sparks: Vec<_> = picked.into_iter().map(|p| (p.0, p.1)).collect();
                holding(looks.swap_remove(look), &sparks).into_iter().collect()
            } else {
                picked.into_iter().filter_map(|(at, f, look)| holding(looks[look].clone(), &[(at, f)])).collect()
            };
            // One rule for it all, so that it's all done or none of it.
            let from: Vec<Element> = rules.iter().flat_map(|r| r.0.clone()).collect();
            let mut to: Vec<Element> = rules.drain(..).flat_map(|r| r.1).collect();
            to.extend(new);
            v.change_sparks(sheet, vec![(from, to)]);
            Value::Null
        }
    })
}

#[cfg(test)]
mod tests {
    use office_core::model::{Kind, Origin};
    use office_core::opc::Package;
    use office_engine::collab::TestRoom;
    use office_engine::measure::FixedMeasurer;

    use super::*;
    use serde_json::json;

    fn book() -> SheetsView {
        let mut v = SheetsView::blank(Kind::Sheets);
        for r in 0..4 {
            for c in 0..5 {
                v.set_input(0, CellRef::new(r, c), &format!("{}", i64::from(r * 3 + c * c) - 4));
            }
        }
        v
    }

    fn ask(v: &mut SheetsView, ask: Value) -> Value {
        let mut ask = ask;
        ask["ask"] = "sparks".into();
        if ask["sheet"].is_null() {
            ask["sheet"] = 0.into();
        }
        if let Some(r) = ask["range"].as_str().and_then(Range::parse) {
            ask["range"] = json!({ "r0": r.start.row, "c0": r.start.col, "r1": r.end.row, "c1": r.end.col });
        }
        serde_json::from_str(&crate::view::pivot::ask::answer(v, &mut FixedMeasurer::default(), &ask.to_string())).unwrap()
    }

    fn done(v: &mut SheetsView, op: Value) {
        assert_eq!(ask(v, op.clone()), Value::Null, "{op}");
    }

    /// Each group as `type: where its sparklines are and what they show`.
    fn groups(v: &SheetsView) -> Vec<String> {
        let one = |g: &Element| {
            let sparks: Vec<String> = all_sparks(g).iter().map(|(at, f)| format!("{at}={}", f.replace("Sheet1!", ""))).collect();
            format!("{}: {}", g.attr("type").unwrap_or("line"), sparks.join(" "))
        };
        v.spark_groups(0).iter().map(one).collect()
    }

    fn sheet_xml(v: &mut SheetsView) -> String {
        let pkg = Package::read(&v.save().unwrap()).unwrap();
        String::from_utf8(pkg.part("xl/worksheets/sheet1.xml").unwrap().to_vec()).unwrap()
    }

    #[test]
    fn sparklines_are_made_changed_and_taken_out() {
        let mut v = book();
        done(&mut v, json!({ "spark": "add", "data": "A1:E4", "to": "G1:G4", "kind": "column" }));
        assert_eq!(groups(&v), ["column: G1=A1:E1 G2=A2:E2 G3=A3:E3 G4=A4:E4"]);
        // As Excel writes one (its own files say the same of a new group).
        let xml = sheet_xml(&mut v);
        let colors = r#"<x14:colorSeries theme="4" tint="-0.499984740745262"/><x14:colorNegative theme="5"/><x14:colorAxis rgb="FF000000"/><x14:colorMarkers theme="4" tint="-0.499984740745262"/><x14:colorFirst theme="4" tint="0.39997558519241921"/><x14:colorLast theme="4" tint="0.39997558519241921"/><x14:colorHigh theme="4"/><x14:colorLow theme="4"/>"#;
        let first = "<x14:sparklines><x14:sparkline><xm:f>Sheet1!A1:E1</xm:f><xm:sqref>G1</xm:sqref></x14:sparkline>";
        let group = r#"<x14:sparklineGroup type="column" displayEmptyCellsAs="gap">"#;
        assert!(xml.contains(&format!("{group}{colors}{first}")), "{xml}");
        assert!(xml.contains(r#"<ext uri="{05C60535-1F16-4fd2-B633-F4F36F0B64E0}""#) && v.cell_info(0, CellRef::new(1, 6)).spark);

        let patch = json!({ "kind": "line", "weight": 1.5, "axis": true, "hidden": true, "blanks": "span", "min": "group", "max": 20,
            "marks": { "high": true, "markers": true }, "colors": { "high": "#ff0000" } });
        done(&mut v, json!({ "spark": "set", "range": "G2:G2", "patch": patch }));
        let view = ask(&mut v, json!({ "spark": "at", "range": "G3:G3" }));
        for (key, is) in
            [("kind", json!("line")), ("weight", json!(1.5)), ("min", json!("group")), ("max", json!(20.0)), ("blanks", json!("span"))]
        {
            assert_eq!(view[key], is, "{key}");
        }
        assert_eq!((&view["marks"], &view["data"], &view["to"]), (&json!(["high", "markers"]), &json!("A1:E4"), &json!("G1:G4")));
        assert_eq!(view["colors"][6], json!(["high", "FF0000"]));
        let shown = view.to_string();
        let bytes = v.save().unwrap();
        let mut back = SheetsView::open(&bytes, "book.xlsx").unwrap();
        assert_eq!(ask(&mut back, json!({ "spark": "at", "range": "G3:G3" })).to_string(), shown);

        // In rows instead, on other cells, in place of the ones there.
        done(&mut v, json!({ "spark": "add", "data": "A1:A4", "to": "A7", "kind": "winLoss" }));
        done(&mut v, json!({ "spark": "move", "range": "G1:G1", "data": "A1:E4", "to": "A7:E7" }));
        assert_eq!(groups(&v), ["line: A7=A1:A4 B7=B1:B4 C7=C1:C4 D7=D1:D4 E7=E1:E4"]);
        v.undo();
        v.undo();
        assert_eq!(groups(&v).len(), 1);

        done(&mut v, json!({ "spark": "group", "range": "G1:G2", "together": false }));
        assert_eq!(groups(&v), ["line: G3=A3:E3 G4=A4:E4", "line: G1=A1:E1", "line: G2=A2:E2"]);
        done(&mut v, json!({ "spark": "set", "range": "G1:G1", "patch": { "kind": "winLoss" } }));
        done(&mut v, json!({ "spark": "group", "range": "G1:G3", "together": true }));
        assert_eq!(groups(&v), ["line: G4=A4:E4", "stacked: G1=A1:E1 G2=A2:E2 G3=A3:E3"]);
        done(&mut v, json!({ "spark": "clear", "range": "G4:G4" }));
        done(&mut v, json!({ "spark": "clear", "range": "G1:G1", "groups": true }));
        assert!(groups(&v).is_empty() && !sheet_xml(&mut v).contains("sparkline"));

        for (data, to) in [("A1:E4", "G1:G3"), ("A1:E4", "G1:H4"), ("nothing", "G1"), ("A1:E4", "Sheet9!G1:G4")] {
            assert!(ask(&mut v, json!({ "spark": "add", "data": data, "to": to, "kind": "line" }))["error"].is_string(), "{data} {to}");
        }
    }

    #[test]
    fn filling_a_sparkline_makes_more_of_its_group() {
        let mut v = book();
        done(&mut v, json!({ "spark": "add", "data": "A1:E1", "to": "G1", "kind": "line" }));
        assert!(v.autofill(0, Range::parse("G1").unwrap(), Range::parse("G1:G3").unwrap()));
        assert_eq!(groups(&v), ["line: G1=A1:E1 G2=A2:E2 G3=A3:E3"]);
        v.undo();
        assert_eq!(groups(&v), ["line: G1=A1:E1"]);
    }

    /// Two people change a group's look and its sparklines at once, and it all holds.
    #[test]
    fn a_group_two_people_change_has_both_changes() {
        let mut v = book();
        done(&mut v, json!({ "spark": "add", "data": "A1:E4", "to": "G1:G4", "kind": "line" }));
        let bytes = v.save().unwrap();
        for first in [0, 1] {
            let mut room = TestRoom::from_views((0..2).map(|_| SheetsView::open(&bytes, "book.xlsx").unwrap()).collect());
            done(
                &mut room.views[0],
                json!({ "spark": "set", "range": "G1:G1", "patch": { "kind": "column", "colors": { "series": "112233" } } }),
            );
            done(&mut room.views[1], json!({ "spark": "set", "range": "G1:G1", "patch": { "axis": true, "colors": { "low": "445566" } } }));
            done(&mut room.views[1], json!({ "spark": "clear", "range": "G4:G4" }));
            room.send(first);
            room.send(1 - first);
            room.sync();
            for v in room.views.iter_mut() {
                assert_eq!(groups(v), ["column: G1=A1:E1 G2=A2:E2 G3=A3:E3"], "{first} first");
                let view = ask(v, json!({ "spark": "at", "range": "G1:G1" }));
                assert_eq!(
                    (&view["axis"], &view["colors"][0][1], &view["colors"][7][1]),
                    (&json!(true), &json!("112233"), &json!("445566"))
                );
            }
            assert!(room.views[0].undo());
            room.sync();
            assert_eq!(groups(&room.views[1]), ["line: G1=A1:E1 G2=A2:E2 G3=A3:E3"], "{first} first");
        }
    }

    /// A room of two with a group of columns in G1:G4.
    fn shared() -> TestRoom<SheetsView> {
        let mut v = book();
        done(&mut v, json!({ "spark": "add", "data": "A1:E4", "to": "G1:G4", "kind": "line" }));
        let bytes = v.save().unwrap();
        TestRoom::from_views((0..2).map(|_| SheetsView::open(&bytes, "book.xlsx").unwrap()).collect())
    }

    fn color(v: &mut SheetsView, cell: &str) -> String {
        ask(v, json!({ "spark": "at", "range": format!("{cell}:{cell}") }))["colors"][0][1].as_str().unwrap().to_string()
    }

    /// One divides a group, or puts one in the same cell, while the other changes how it looks or does the same.
    #[test]
    fn groups_divided_and_restyled_at_once_keep_both() {
        for first in 0..2 {
            let send = |room: &mut TestRoom<SheetsView>| {
                room.send(first);
                room.send(1 - first);
                room.sync();
            };
            let red = json!({ "spark": "set", "range": "G1:G1", "patch": { "colors": { "series": "FF0000" } } });
            let mut room = shared();
            done(&mut room.views[0], red.clone());
            done(&mut room.views[1], json!({ "spark": "group", "range": "G1:G2", "together": false }));
            send(&mut room);
            for v in room.views.iter_mut() {
                assert_eq!(groups(v).len(), 3, "{first} first: {:?}", groups(v));
                assert_eq!(["G1", "G2", "G3"].map(|c| color(v, c)), ["FF0000"; 3], "{first} first");
            }

            // Two in one empty cell: the first counts, and the rest of the other's stay.
            let mut room = shared();
            done(&mut room.views[0], json!({ "spark": "add", "data": "A1:E1", "to": "J1", "kind": "column" }));
            done(&mut room.views[1], json!({ "spark": "add", "data": "A2:E3", "to": "J1:J2", "kind": "line" }));
            send(&mut room);
            let now = [vec!["column: J1=A1:E1", "line: J2=A3:E3"], vec!["line: J1=A2:E2 J2=A3:E3"]];
            for v in room.views.iter_mut() {
                let mut there = groups(v).split_off(1);
                there.sort();
                assert_eq!(there, now[first], "{first} first");
            }

            // The data of one that someone colors meanwhile.
            let mut room = shared();
            done(&mut room.views[0], red);
            done(&mut room.views[1], json!({ "spark": "move", "range": "G1:G1", "data": "B1:E4", "to": "G1:G4" }));
            send(&mut room);
            for v in room.views.iter_mut() {
                assert_eq!(groups(v), ["line: G1=B1:E1 G2=B2:E2 G3=B3:E3 G4=B4:E4"], "{first} first");
                assert_eq!(color(v, "G4"), "FF0000", "{first} first");
            }
            // One moves it as the other takes one out.
            done(&mut room.views[0], json!({ "spark": "move", "range": "G1:G1", "to": "H1:H4" }));
            done(&mut room.views[1], json!({ "spark": "clear", "range": "G2:G2" }));
            send(&mut room);
            for v in room.views.iter_mut() {
                assert_eq!(groups(v), ["line: H1=B1:E1 H3=B3:E3 H4=B4:E4"], "{first} first");
            }
            // One moves what's left a cell down, over itself, and the other gives it other data.
            done(&mut room.views[0], json!({ "spark": "move", "range": "H1:H1", "to": "H2:H4" }));
            done(&mut room.views[1], json!({ "spark": "move", "range": "H1:H1", "data": "B2:D4" }));
            send(&mut room);
            for v in room.views.iter_mut() {
                assert_eq!(groups(v), ["line: H2=B2:D2 H3=B3:D3 H4=B4:D4"], "{first} first");
            }
            done(&mut room.views[0], json!({ "spark": "move", "range": "H2:H2", "to": "H1:H3" }));
            done(&mut room.views[1], json!({ "spark": "clear", "range": "H3:H3" }));
            send(&mut room);
            for v in room.views.iter_mut() {
                assert_eq!(groups(v), ["line: H1=B2:D2 H3=B4:D4"], "{first} first");
            }
            // The same where they show cells that aren't one block.
            done(&mut room.views[0], json!({ "spark": "move", "range": "H1:H1", "to": "J1:J2" }));
            done(&mut room.views[1], json!({ "spark": "move", "range": "H1:H1", "data": "A1:C2" }));
            send(&mut room);
            for v in room.views.iter_mut() {
                assert_eq!(groups(v), ["line: J1=A1:C1 J2=A2:C2"], "{first} first");
            }
        }
    }

    /// Each moves another one to the same empty cell, and both delete one of two that show the same.
    #[test]
    fn sparklines_arent_lost_or_taken_for_another() {
        for first in 0..2 {
            let mut room = shared();
            done(&mut room.views[0], json!({ "spark": "add", "data": "A1:E1", "to": "J1", "kind": "column" }));
            done(&mut room.views[0], json!({ "spark": "add", "data": "A2:E2", "to": "K1", "kind": "column" }));
            room.sync();
            done(&mut room.views[0], json!({ "spark": "move", "range": "J1:J1", "to": "M1" }));
            done(&mut room.views[1], json!({ "spark": "move", "range": "K1:K1", "to": "M1" }));
            room.send(first);
            room.send(1 - first);
            room.sync();
            let now = [["column: K1=A2:E2", "column: M1=A1:E1"], ["column: J1=A1:E1", "column: M1=A2:E2"]][first];
            for v in room.views.iter_mut() {
                let mut there = groups(v).split_off(1);
                there.sort();
                assert_eq!(there, now, "{first} first");
            }

            // Someone takes the last of the cells a group moves to, over itself. None of it is lost.
            let mut room = shared();
            done(&mut room.views[0], json!({ "spark": "add", "data": "A2:E2", "to": "G5", "kind": "column" }));
            done(&mut room.views[1], json!({ "spark": "move", "range": "G1:G1", "to": "G2:G5" }));
            room.send(first);
            room.send(1 - first);
            room.sync();
            for v in room.views.iter_mut() {
                let all = |from: u32| (0..4).map(|i| format!(" G{}=A{1}:E{1}", from + i, i + 1)).collect::<String>();
                let now = [vec![format!("line:{}", all(1)), "column: G5=A2:E2".into()], vec![format!("line:{}", all(2))]];
                assert_eq!(groups(v), now[first], "{first} first");
            }
            // The same with two that show the same cells.
            let mut v = book();
            for to in ["G1", "G2"] {
                done(&mut v, json!({ "spark": "add", "data": "A1:E1", "to": to, "kind": "line" }));
            }
            done(&mut v, json!({ "spark": "group", "range": "G1:G2", "together": true }));
            let bytes = v.save().unwrap();
            let mut room = TestRoom::from_views((0..2).map(|_| SheetsView::open(&bytes, "book.xlsx").unwrap()).collect());
            done(&mut room.views[0], json!({ "spark": "add", "data": "A2:E2", "to": "G3", "kind": "column" }));
            done(&mut room.views[1], json!({ "spark": "move", "range": "G1:G1", "to": "G2:G3" }));
            room.send(first);
            room.send(1 - first);
            room.sync();
            let now = [vec!["line: G1=A1:E1 G2=A1:E1", "column: G3=A2:E2"], vec!["line: G2=A1:E1 G3=A1:E1"]];
            for v in room.views.iter_mut() {
                assert_eq!(groups(v), now[first], "{first} first");
            }

            let mut room = shared();
            done(&mut room.views[0], json!({ "spark": "add", "data": "A1:E1", "to": "J1", "kind": "column" }));
            room.sync();
            for v in &mut room.views {
                done(v, json!({ "spark": "clear", "range": "G1:G1" }));
            }
            room.send(first);
            room.send(1 - first);
            room.sync();
            for v in room.views.iter_mut() {
                assert_eq!(groups(v), ["line: G2=A2:E2 G3=A3:E3 G4=A4:E4", "column: J1=A1:E1"], "{first} first");
            }
        }
    }

    /// Undo takes back one's own change, not what someone made of it since.
    #[test]
    fn undo_leaves_a_look_someone_changed_since() {
        let mut room = shared();
        let paint =
            |hex: &str| json!({ "spark": "set", "range": "G1:G1", "patch": { "colors": { "series": hex }, "axis": hex == "FF0000" } });
        done(&mut room.views[0], paint("FF0000"));
        room.sync();
        done(&mut room.views[1], json!({ "spark": "set", "range": "G1:G1", "patch": { "colors": { "series": "00FF00" } } }));
        room.sync();
        room.views[0].undo();
        room.sync();
        for v in room.views.iter_mut() {
            assert_eq!(color(v, "G1"), "00FF00");
            assert_eq!(ask(v, json!({ "spark": "at", "range": "G1:G1" }))["axis"], false);
        }
    }

    #[test]
    fn moved_sparklines_go_on_showing_the_same() {
        let mut v = book();
        done(&mut v, json!({ "spark": "add", "data": "A1:E2", "to": "G1:G2", "kind": "line", "patch": { "axis": true } }));
        let origin = v.sheets()[0].origin.get().unwrap().to_xml_string();
        let swapped = origin.replace("Sheet1!A1:E1", "one").replace("Sheet1!A2:E2", "Sheet1!$A$1:$E$1").replace("one", "Sheet1!$A$2:$E$2");
        v.sheets_mut()[0].origin = Origin::new(office_core::xml::parse_element(&swapped).unwrap());
        let view = ask(&mut v, json!({ "spark": "at", "range": "G1:G1" }));
        assert_eq!((&view["axis"], &view["data"]), (&json!(true), &json!("A1:E2")));
        done(&mut v, json!({ "spark": "move", "range": "G1:G1", "to": "H1:H2" }));
        assert_eq!(groups(&v), ["line: H1=$A$2:$E$2 H2=$A$1:$E$1"]);
        for (data, to) in [("A1:E1", "XFE1"), ("A1:E1", "G1048577"), ("A1048570:A1048577", "G1")] {
            let out = ask(&mut v, json!({ "spark": "add", "data": data, "to": to, "kind": "line" }));
            assert!(out["error"].is_string(), "{data} {to}");
        }
        assert!(ask(&mut v, json!({ "spark": "clear", "range": "A1:B2" }))["error"].is_string());
    }
}
