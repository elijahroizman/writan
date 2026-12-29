//! Sparklines on copied and cut cells. Each is in a group of ones that look the same, with the cells it shows and
//! the cell it's in, so what goes along is the group with only the ones on those cells.

use std::collections::{HashMap, HashSet};

use office_core::model::{CellRef, Range};
use office_core::xml::{Element, Node};

use super::commands::quoted_sheet;
use super::follow::{shifted, Place, RuleMove};
use super::SheetsView;
use crate::formula::{self, MovedRange};

const X14: &str = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";
const XM: &str = "http://schemas.microsoft.com/office/excel/2006/main";

/// A group that looks like `look`, which has no sparklines ([`bare`]), with these, or `None` for none: Excel says an
/// empty one is damage.
pub(super) fn holding(mut look: Element, sparks: &[(CellRef, String)]) -> Option<Element> {
    let mut list = Element::new(X14, "sparklines");
    for (at, f) in sparks {
        let el = Element::new(X14, "sparkline")
            .with_child(Element::new(XM, "f").with_text(f.clone()))
            .with_child(Element::new(XM, "sqref").with_text(at.to_string()));
        list.push(el);
    }
    look.push(list);
    (!sparks.is_empty()).then_some(look)
}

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

/// All of a group's sparklines.
pub(super) fn all_sparks(g: &Element) -> Vec<Spark> {
    let list = g.elements().filter(|e| e.local == "sparklines").flat_map(Element::elements);
    let text = |e: &Element, name: &str| e.elements().find(|e| e.local == *name).map(Element::text);
    list.filter_map(|e| Some((Range::parse(text(e, "sqref")?.trim())?.start, text(e, "f").unwrap_or_default()))).collect()
}

/// A group's settings, without its sparklines.
pub(super) fn bare(g: &Element) -> Element {
    let mine = |n: &&Node| !matches!(n, Node::Element(e) if e.local == "sparklines");
    Element {
        prefix: g.prefix.clone(),
        local: g.local.clone(),
        ns: g.ns.clone(),
        attrs: g.attrs.clone(),
        children: g.children.iter().filter(mine).cloned().collect(),
    }
}

/// The first sparkline of each cell.
fn one_each(mut all: Vec<Spark>) -> Vec<Spark> {
    let mut seen = HashSet::new();
    all.retain(|s| seen.insert(s.0));
    all
}

/// Which sparkline of `from` each one of `to` is: the same one, one that shows something else, or one that's in another
/// cell. The others are new, and those of `from` that are nowhere here are gone.
pub(super) fn sources(from: &[Element], to: &[Element]) -> HashMap<Spark, Spark> {
    let list = |groups: &[Element]| groups.iter().flat_map(all_sparks).collect::<Vec<_>>();
    let (mut was, mut is) = (list(from), list(to));
    // Moved together, or given other data, they keep their order: a cell of one can be where another was.
    let in_order = |(a, b): (&Spark, &Spark)| a.0 == b.0 || a.1 == b.1;
    if from.len() == 1 && to.len() == 1 && was.len() == is.len() && was.iter().zip(&is).all(in_order) {
        return is.into_iter().zip(was).collect();
    }
    let mut out = HashMap::new();
    let mut pair = |same: &dyn Fn(&Spark, &Spark) -> bool, key: &dyn Fn(&Spark) -> String| {
        let mut left: HashMap<String, Vec<usize>> = HashMap::new();
        was.iter().enumerate().rev().for_each(|(i, s)| left.entry(key(s)).or_default().push(i));
        let mut used = HashSet::new();
        is.retain(|s| match left.get_mut(&key(s)).and_then(Vec::pop) {
            Some(i) if same(&was[i], s) => {
                out.insert(s.clone(), was[i].clone());
                used.insert(i);
                false
            }
            _ => true,
        });
        let mut i = 0;
        was.retain(|_| {
            i += 1;
            !used.contains(&(i - 1))
        });
    };
    pair(&|a, b| a == b, &|s| format!("{} {}", s.0, s.1));
    pair(&|a, b| a.1 == b.1, &|s| s.1.clone());
    pair(&|a, b| a.0 == b.0, &|s| s.0.to_string());
    out
}

/// Takes changes to sparklines past `others`, someone else's to the same sheet's: each goes on with the sparkline it was
/// about, where that is now and showing what it does. One they took out stays that.
pub(super) fn past_theirs(rules: &mut [RuleMove], others: &[RuleMove]) {
    for their in others.iter().filter(|r| r.place == Place::Spark && !r.from.is_empty()) {
        let had: HashSet<Spark> = their.from.iter().flat_map(all_sparks).collect();
        let went: HashMap<Spark, Spark> = sources(&their.from, &their.to).into_iter().map(|(to, from)| (from, to)).collect();
        if had.iter().all(|s| went.get(s) == Some(s)) {
            continue;
        }
        for r in rules.iter_mut().filter(|r| r.place == Place::Spark && r.sheet == their.sheet) {
            // What each side of the rule has in place of one that they changed: `None` for one that's gone.
            let mut now: [HashMap<Spark, Option<Spark>>; 2] = Default::default();
            let links = sources(&r.from, &r.to);
            let sides = [&r.from, &r.to].map(|side| side.iter().flat_map(all_sparks).collect::<HashSet<_>>());
            for (i, side) in sides.iter().enumerate() {
                now[i].extend(side.iter().filter(|s| had.contains(s)).map(|s| (s.clone(), went.get(s).cloned())));
            }
            for (is, was) in &links {
                // The other side of one that they changed is changed alike, but for what this changes itself.
                let (at, old, other) = if had.contains(was) { (1, was, is) } else { (0, is, was) };
                if !had.contains(old) || old == other {
                    continue;
                }
                let to = went.get(old).map(|new| {
                    let theirs = |same: bool, changed: bool| if at == 1 { same } else { changed };
                    let cell = if theirs(old.0 == other.0, old.0 != new.0) { new.0 } else { other.0 };
                    let shows = if theirs(old.1 == other.1, old.1 != new.1) { &new.1 } else { &other.1 };
                    (cell, shows.clone())
                });
                now[at].insert(other.clone(), to);
            }
            for (side, now) in [&mut r.from, &mut r.to].into_iter().zip(&now) {
                let change = |g: &Element| {
                    with_sparks(g, &mut |at, f| {
                        let own = (at, f.to_string());
                        now.get(&own).cloned().unwrap_or(Some(own)).into_iter().collect()
                    })
                };
                *side = side.iter().filter_map(change).collect();
            }
        }
    }
}

/// Of two people's sparklines in one cell the first counts: takes those out of `to` that come to a cell that's already
/// `taken`. One that was somewhere before (`source`) stays there. Those left take theirs.
pub(super) fn first_in(from: &[Element], to: &[Element], source: &HashMap<Spark, Spark>, taken: &mut HashSet<CellRef>) -> Vec<Element> {
    let had: HashSet<Spark> = from.iter().flat_map(all_sparks).collect();
    had.iter().for_each(|s| _ = taken.remove(&s.0));
    // Which one it is says whether it moved: another that shows the same can have been in its cell.
    let new: Vec<Spark> = to.iter().flat_map(all_sparks).filter(|s| source.get(s) != Some(s)).collect();
    let was = |s: &Spark| source.get(s).filter(|was| had.contains(was));
    let mut stay: HashSet<&Spark> = new.iter().filter(|s| taken.contains(&s.0)).collect();
    // One that stays has its cell, so another can't go there either.
    loop {
        let held: HashSet<CellRef> = stay.iter().filter_map(|s| was(s)).map(|s| s.0).collect();
        let more: Vec<&Spark> = new.iter().filter(|s| held.contains(&s.0) && !stay.contains(s)).collect();
        if more.is_empty() {
            break;
        }
        stay.extend(more);
    }
    let one = |g: &Element| {
        if !all_sparks(g).iter().any(|s| stay.contains(s)) {
            return Some(g.clone());
        }
        with_sparks(g, &mut |at, f| {
            let own = (at, f.to_string());
            if stay.contains(&own) {
                was(&own).cloned().into_iter().collect()
            } else {
                vec![own]
            }
        })
    };
    let out: Vec<Element> = to.iter().filter_map(one).collect();
    taken.extend(out.iter().flat_map(all_sparks).map(|s| s.0));
    out
}

/// A change to some groups, as it is for the ones there now (`live`) when someone else has changed those since: which
/// sparklines they have, how they look or how they're divided. `back` only takes back what's still as this left it.
pub(super) fn sparks_now(from: &[Element], to: &[Element], live: &[&Element], back: bool) -> Option<(Vec<Element>, Vec<Element>)> {
    let was: Vec<Vec<Spark>> = from.iter().map(all_sparks).collect();
    let origin: HashMap<&Spark, usize> = was.iter().enumerate().flat_map(|(i, all)| all.iter().map(move |s| (s, i))).collect();
    let there: Vec<(&Element, Vec<Spark>)> =
        live.iter().map(|g| (*g, all_sparks(g))).filter(|(_, all)| all.iter().any(|s| origin.contains_key(s))).collect();
    if there.is_empty() {
        return None;
    }
    let in_there: HashMap<&Spark, usize> = there.iter().enumerate().flat_map(|(k, (_, all))| all.iter().map(move |s| (s, k))).collect();
    let source = sources(from, to);
    let mut out: Vec<(Element, Vec<Spark>)> = Vec::new();
    // What others added goes on with the group they added it to.
    let mut added: Vec<Vec<Spark>> =
        there.iter().map(|(_, all)| all.iter().filter(|s| !origin.contains_key(s)).cloned().collect()).collect();
    for to in to {
        let sparks = all_sparks(to);
        // The groups its sparklines are in now, each with those, and how many they came from.
        let mut parts: Vec<(usize, Vec<Spark>)> = Vec::new();
        let (mut came, mut new) = (HashSet::new(), Vec::new());
        for s in sparks {
            let Some(was) = source.get(&s) else {
                new.push(s);
                continue;
            };
            came.insert(origin[was]);
            let Some(&k) = in_there.get(was) else { continue };
            match parts.iter_mut().find(|p| p.0 == k) {
                Some(part) => part.1.push(s),
                None => parts.push((k, vec![s])),
            }
        }
        // Groups made one stay that. Someone else may have divided one: each part changes alike.
        if came.len() > 1 && parts.len() > 1 {
            let mut all = Vec::new();
            for (k, own) in &mut parts {
                all.append(own);
                all.append(&mut added[*k]);
            }
            parts = vec![(parts[0].0, all)];
        }
        let mut new = Some(new);
        for (k, mut all) in parts {
            all.append(&mut added[k]);
            all.append(&mut new.take().unwrap_or_default());
            let k_from = there[k].1.iter().find_map(|s| origin.get(s)).copied().unwrap_or(0);
            let mut look = restyled(&bare(&from[k_from]), &bare(to), &bare(there[k].0), back);
            // One that's not the one it was made from has no id of that one's.
            if to.attr("uid").is_none() {
                look.attrs.retain(|a| a.is_ns_decl() || a.local != "uid");
            }
            out.push((look, one_each(all)));
        }
    }
    // What nobody took along stays as it is.
    for ((g, _), left) in there.iter().zip(added) {
        if !left.is_empty() {
            out.push((bare(g), left));
        }
    }
    let to = out.into_iter().filter_map(|(look, sparks)| holding(look, &sparks)).collect();
    Some((there.into_iter().map(|(g, _)| g.clone()).collect(), to))
}

/// The group `there`, with what differs in how `now` looks from `was`. With `back`, only where it's still as in `was`.
fn restyled(was: &Element, now: &Element, there: &Element, back: bool) -> Element {
    let mut out = there.clone();
    let own = |g: &Element| -> Vec<(String, String)> {
        g.attrs.iter().filter(|a| !a.is_ns_decl() && a.local != "uid").map(|a| (a.local.to_string(), a.value.clone())).collect()
    };
    let (before, after, live) = (own(was), own(now), own(there));
    let said = |list: &[(String, String)], name: &str| list.iter().find(|a| a.0 == name).map(|a| a.1.clone());
    let free = |name: &str| !back || said(&live, name) == said(&before, name);
    for (name, _) in before.iter().filter(|(name, _)| !after.iter().any(|a| a.0 == *name) && free(name)) {
        out.attrs.retain(|a| a.is_ns_decl() || a.local != *name.as_str());
    }
    for (name, value) in after.iter().filter(|a| !before.contains(a) && free(&a.0)) {
        out.set_attr("", name, value.clone());
    }
    // Its colors, and the cells with its dates.
    let parts = |g: &Element| g.elements().filter(|e| e.local != "sparklines").map(|e| e.local.to_string()).collect::<Vec<_>>();
    let part = |g: &Element, name: &str| g.elements().find(|e| e.local == *name).cloned();
    for name in parts(now).iter().chain(parts(was).iter().filter(|n| !parts(now).contains(n))) {
        let (old, new) = (part(was, name), part(now, name));
        let text = |e: &Option<Element>| e.as_ref().map(Element::to_xml_string);
        if text(&old) == text(&new) || back && text(&part(there, name)) != text(&old) {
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
