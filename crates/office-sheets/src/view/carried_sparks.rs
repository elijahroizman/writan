//! Sparklines on copied and cut cells. Each is in a group of ones that look the same, with the cells it shows and
//! the cell it's in, so what goes along is the group with only the ones on those cells.

use office_core::model::{CellRef, Range};
use office_core::xml::{Element, Node};

use super::commands::quoted_sheet;
use super::follow::{shifted, Place, RuleMove};
use super::SheetsView;
use crate::formula::{self, MovedRange};

/// How many sparklines one paste makes.
const MAX: usize = 5_000;

/// Where a sparkline is, and what it shows.
type Spark = (CellRef, String);

fn say(e: &mut Element, name: &str, text: String) {
    if let Some(e) = e.elements_mut().find(|e| e.local == *name) {
        e.children = vec![Node::Text(text)];
    }
}

/// A group with the sparklines `to` makes of each of its own, or `None` when that's none.
pub(super) fn with_sparks(group: &Element, to: &mut dyn FnMut(CellRef, &str) -> Vec<Spark>) -> Option<Element> {
    let mut group = group.clone();
    let mut any = false;
    for list in group.elements_mut().filter(|e| e.local == "sparklines") {
        for n in std::mem::take(&mut list.children) {
            let Node::Element(e) = &n else { continue };
            let text = |name: &str| e.elements().find(|e| e.local == *name).map(Element::text);
            let Some(at) = text("sqref").and_then(|t| Range::parse(t.trim())) else { continue };
            for (at, f) in to(at.start, &text("f").unwrap_or_default()) {
                let mut e = e.clone();
                say(&mut e, "f", f);
                say(&mut e, "sqref", at.to_string());
                list.children.push(Node::Element(e));
                any = true;
            }
        }
    }
    any.then_some(group)
}

/// What a sparkline shows, without its sheet's name when it's on that sheet itself.
fn own(f: &str, sheet: &str) -> String {
    match quoted_sheet(f, 0) {
        Some((name, end)) if name.eq_ignore_ascii_case(sheet) => f[end..].to_string(),
        _ => f.to_string(),
    }
}

impl SheetsView {
    pub fn has_sparks(&self, sheet: usize) -> bool {
        !self.sparks(sheet).is_empty()
    }

    fn sparks(&self, sheet: usize) -> Vec<&Element> {
        self.sheets().get(sheet).and_then(|s| s.origin.get()).map_or(Vec::new(), |root| Place::Spark.all(root))
    }

    /// The sparklines on copied cells, with `to` saying where a cell of those is in the copy.
    pub(super) fn copied_sparks(&self, sheet: usize, to: &dyn Fn(CellRef) -> Option<CellRef>) -> Vec<Element> {
        let Some(name) = self.sheets().get(sheet).map(|s| s.name.as_str()) else { return Vec::new() };
        let one = |at: CellRef, f: &str| {
            let to = to(at)?;
            Some((to, shifted(&own(f, name), (i64::from(to.row) - i64::from(at.row), i64::from(to.col) - i64::from(at.col)))))
        };
        self.sparks(sheet).into_iter().filter_map(|g| with_sparks(g, &mut |at, f| one(at, f).into_iter().collect())).collect()
    }

    /// Takes the sparklines off the cells of `parts` and puts the copied ones on, with `to` saying where a copied
    /// cell goes, which can be many. Gives whether they're all there.
    pub(super) fn sparks_instead(
        &self,
        sheet: usize,
        parts: &[Range],
        copied: &[&Element],
        to: &dyn Fn(CellRef) -> Vec<CellRef>,
    ) -> (Vec<RuleMove>, bool) {
        let rule = |from: Vec<Element>, to: Vec<Element>| RuleMove { sheet, place: Place::Spark, at: None, from, to, set: false };
        let gone = |at: CellRef| parts.iter().any(|p| p.contains(at));
        let mut rules = Vec::new();
        for g in self.sparks(sheet) {
            let mut any = false;
            let left = with_sparks(g, &mut |at, f| {
                any |= gone(at);
                if gone(at) {
                    Vec::new()
                } else {
                    vec![(at, f.to_string())]
                }
            });
            if any {
                rules.push(rule(vec![g.clone()], left.into_iter().collect()));
            }
        }
        let Some(name) = self.sheets().get(sheet).map(|s| formula::write_sheet(&s.name)) else { return (rules, false) };
        let (mut made, mut all) = (0, true);
        for g in copied {
            let new = with_sparks(g, &mut |at, f| {
                let there = to(at);
                all &= !there.is_empty() && made + there.len() <= MAX;
                let new = there.into_iter().take(MAX - made).map(|to| {
                    let f = shifted(f, (i64::from(to.row) - i64::from(at.row), i64::from(to.col) - i64::from(at.col)));
                    // One that says no sheet is about the one it's on.
                    let local = !f.is_empty() && quoted_sheet(&f, 0).is_none() && matches!(formula::parse(&f), Ok(formula::Expr::Ref(_)));
                    (to, if local { format!("{name}{f}") } else { f })
                });
                let new: Vec<Spark> = new.collect();
                made += new.len();
                new
            });
            if let Some(mut new) = new {
                new.attrs.retain(|a| !a.is_ns_decl() && a.local != "uid");
                rules.push(rule(Vec::new(), vec![new]));
            }
        }
        (rules, all)
    }

    /// Has the sparklines of filled cells go on, each about the cells beside it and in the group of the one it's made
    /// of, in place of the ones there. `from` says which cell each is filled from.
    pub(super) fn sparks_filled(&self, sheet: usize, from: &[(CellRef, CellRef)]) -> Vec<RuleMove> {
        let mut rules = Vec::new();
        let by = |a: CellRef, b: CellRef| (i64::from(a.row) - i64::from(b.row), i64::from(a.col) - i64::from(b.col));
        for g in self.sparks(sheet) {
            let mut changed = false;
            let now = with_sparks(g, &mut |at, f| {
                let gone = from.iter().any(|(to, _)| *to == at);
                let own = if gone { None } else { Some((at, f.to_string())) };
                let made = from.iter().filter(|(_, source)| *source == at).map(|(to, _)| (*to, shifted(f, by(*to, at))));
                let all: Vec<Spark> = own.into_iter().chain(made).take(MAX).collect();
                changed |= gone || all.len() > 1;
                all
            });
            if changed {
                rules.push(RuleMove {
                    sheet,
                    place: Place::Spark,
                    at: None,
                    from: vec![g.clone()],
                    to: now.into_iter().collect(),
                    set: false,
                });
            }
        }
        rules
    }

    /// The sparklines on cut cells go along, the ones where those go are replaced, and what any shows of them is
    /// where they are now.
    pub(super) fn sparks_following(&self, m: &MovedRange, from: usize, to: usize) -> Vec<RuleMove> {
        let rule =
            |sheet: usize, from: Vec<Element>, to: Vec<Element>| RuleMove { sheet, place: Place::Spark, at: None, from, to, set: false };
        let there = |at: CellRef| CellRef::new(m.to.row + (at.row - m.source.start.row), m.to.col + (at.col - m.source.start.col));
        let size = there(m.source.end);
        let taken = Range { start: m.to, end: size };
        let mut out = Vec::new();
        for (i, sheet) in self.sheets().iter().enumerate() {
            for g in self.sparks(i) {
                let now = |f: &str| m.rewrite(f, &sheet.name, &sheet.name).unwrap_or_else(|| f.to_string());
                let mut changed = false;
                let left = with_sparks(g, &mut |at, f| {
                    let f_now = now(f);
                    changed |= f_now != f;
                    let moved = i == from && m.source.contains(at);
                    changed |= moved || i == to && taken.contains(at);
                    match (moved, from == to) {
                        (true, true) => vec![(there(at), f_now)],
                        (true, false) => Vec::new(),
                        _ if i == to && taken.contains(at) => Vec::new(),
                        _ => vec![(at, f_now)],
                    }
                });
                if !changed {
                    continue;
                }
                if i == from && from != to {
                    let gone = with_sparks(g, &mut |at, f| if m.source.contains(at) { vec![(there(at), now(f))] } else { Vec::new() });
                    out.extend(gone.map(|mut g| {
                        // The one left has its id.
                        g.attrs.retain(|a| a.is_ns_decl() || a.local != "uid");
                        rule(to, Vec::new(), vec![g])
                    }));
                }
                out.push(rule(i, vec![g.clone()], left.into_iter().collect()));
            }
        }
        out
    }
}

/// A change to which sparklines a group has, as it is for the group there now when someone else has changed that
/// since: `live` are the ones there.
pub(super) fn sparks_now(was: &Element, now: &[Element], live: &[&Element]) -> Option<(Vec<Element>, Vec<Element>)> {
    // The group without its sparklines, to tell it by.
    let bare = |g: &Element| {
        let mut g = g.clone();
        g.children.retain(|n| !matches!(n, Node::Element(e) if e.local == "sparklines"));
        g.to_xml_string()
    };
    let all = |g: &Element| {
        let mut all: Vec<Spark> = Vec::new();
        with_sparks(g, &mut |at, f| {
            all.push((at, f.to_string()));
            Vec::new()
        });
        all
    };
    let (before, after) = (all(was), now.iter().flat_map(all).collect::<Vec<_>>());
    let same = bare(was);
    let shares = |g: &&&Element| all(g).iter().any(|s| before.contains(s));
    // One that looks the same, or that someone has changed the look of since.
    let there = live.iter().filter(shares).find(|g| bare(g) == same).or_else(|| live.iter().find(shares))?;
    let mut new: Vec<Spark> = after.iter().filter(|s| !before.contains(s)).cloned().collect();
    let kept: Vec<Spark> = all(there).into_iter().filter(|s| !before.contains(s) || after.contains(s)).collect();
    new.retain(|n| !kept.iter().any(|k| k.0 == n.0));
    // In the place of the first of them.
    let mut list = Some(kept.into_iter().chain(new).collect::<Vec<_>>());
    let look = match now {
        [now] if bare(now) != same => restyled(was, now, there),
        _ => (*there).clone(),
    };
    let to = with_sparks(&look, &mut |_, _| list.take().unwrap_or_default());
    Some((vec![(*there).clone()], to.into_iter().collect()))
}

/// The group `there`, with what differs in how `now` looks from `was`.
fn restyled(was: &Element, now: &Element, there: &Element) -> Element {
    let mut out = there.clone();
    let own = |g: &Element| -> Vec<(String, String)> {
        g.attrs.iter().filter(|a| !a.is_ns_decl() && a.local != "uid").map(|a| (a.local.to_string(), a.value.clone())).collect()
    };
    let (before, after) = (own(was), own(now));
    for (name, _) in before.iter().filter(|(name, _)| !after.iter().any(|a| a.0 == *name)) {
        out.attrs.retain(|a| a.is_ns_decl() || a.local != *name.as_str());
    }
    for (name, value) in after.iter().filter(|a| !before.contains(a)) {
        out.set_attr("", name, value.clone());
    }
    // Its colors, and the cells with its dates.
    let parts = |g: &Element| g.elements().filter(|e| e.local != "sparklines").map(|e| e.local.to_string()).collect::<Vec<_>>();
    let part = |g: &Element, name: &str| g.elements().find(|e| e.local == *name).cloned();
    for name in parts(now).iter().chain(parts(was).iter().filter(|n| !parts(now).contains(n))) {
        let (old, new) = (part(was, name), part(now, name));
        if old.as_ref().map(Element::to_xml_string) == new.as_ref().map(Element::to_xml_string) {
            continue;
        }
        let at = out.children.iter().position(|n| matches!(n, Node::Element(e) if e.local == *name.as_str()));
        out.children.retain(|n| !matches!(n, Node::Element(e) if e.local == *name.as_str()));
        if let Some(new) = new {
            // A part it hadn't goes after the ones that come before it in `now`.
            let first: Vec<String> = parts(now).into_iter().take_while(|p| p != name).collect();
            let after = |n: &Node| matches!(n, Node::Element(e) if first.contains(&e.local.to_string()));
            let at = at.unwrap_or_else(|| out.children.iter().rposition(after).map_or(0, |i| i + 1));
            out.children.insert(at, Node::Element(new));
        }
    }
    out
}
