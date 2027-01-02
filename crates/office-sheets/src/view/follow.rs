//! What's about cells, and follows them when they're cut and pasted: names, rules, links and comments.
//!
//! Each is changed on its own, from what it said to what it says, and one that says something else by
//! then stays as it is. So it never stands in the way of the cells: they're in the same change, and
//! while sharing someone may have changed a name or a rule meanwhile.

use std::collections::{HashMap, HashSet};

use office_core::formats::xlsx::comments;
use office_core::model::{CellRef, Origin, Range, Sheet};
use office_core::xml::{ns, Element, Node};
use serde::{Deserialize, Serialize};

use super::carried::{joined, on_cells};
use super::carried_sparks::{all_sparks, first_in, past_theirs, sources};
use super::rules::new_worksheet;
use super::{CStep, SheetsView};
use crate::formula::MovedRange;
use crate::rules::{parse_ranges, prune_ext, sqref, subtract, WORKSHEET};

const X14: &str = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";
const XM: &str = "http://schemas.microsoft.com/office/excel/2006/main";

/// A name that followed its cells: what it said and says.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NameMove {
    pub(super) name: String,
    pub(super) from: String,
    pub(super) to: String,
}

/// Where a sheet's markup has something about cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Place {
    Format,
    Validation,
    Link,
    Comment,
    /// The 2010 extension's own list of each.
    ExtFormat,
    ExtValidation,
    /// A group of sparklines, in the same extension.
    Spark,
}

pub(super) const PLACES: [Place; 6] =
    [Place::Format, Place::Validation, Place::Link, Place::Comment, Place::ExtFormat, Place::ExtValidation];

/// Rules or links of a sheet that followed cells: the elements as they were and are. With none before,
/// they came from another sheet.
#[derive(Clone, Debug)]
pub struct RuleMove {
    pub(super) sheet: usize,
    pub(super) place: Place,
    /// Where it was. At the end when that's not known, as for one from elsewhere.
    pub(super) at: Option<At>,
    pub(super) from: Vec<Element>,
    pub(super) to: Vec<Element>,
    /// Someone linked these cells or took their link off, and no cells took it along.
    pub(super) set: bool,
}

/// Where rules or links are among the others of their kind: how many come before.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum At {
    One(usize),
    /// Each of several rules that one took the place of. They aren't always side by side, and taking that back has
    /// to leave them where they were: copies that never made the change have them there.
    From {
        from: Vec<usize>,
    },
    /// The same, for a change that puts them back.
    To {
        to: Vec<usize>,
    },
}

impl At {
    fn inverse(&self) -> At {
        match self.clone() {
            At::One(at) => At::One(at),
            At::From { from } => At::To { to: from },
            At::To { to } => At::From { from: to },
        }
    }
}

/// The markup and names a change to them was made on, and what it made of them. Taking it back while nothing else
/// has changed them has to leave them just as they were, to the order things are in: what's checked before
/// someone else's change is made is the markup itself.
#[derive(Clone, Debug, Default)]
pub struct Whole {
    sheets: Vec<(usize, Origin, Origin)>,
    names: Option<Box<(Names, Names)>>,
}

type Names = (Vec<crate::DefinedName>, Origin);

impl Whole {
    /// Every origin it keeps.
    pub(super) fn origins(&self) -> impl Iterator<Item = &Origin> {
        self.sheets.iter().flat_map(|(_, a, b)| [a, b]).chain(self.names.iter().flat_map(|n| [&n.0 .1, &n.1 .1]))
    }

    pub(super) fn inverse(&self) -> Whole {
        Whole {
            sheets: self.sheets.iter().map(|(i, before, after)| (*i, after.clone(), before.clone())).collect(),
            names: self.names.as_ref().map(|n| Box::new((n.1.clone(), n.0.clone()))),
        }
    }
}

/// The priority of each rule in one of a sheet's lists. The lowest goes first.
pub(super) fn ranks(list: &Element) -> impl Iterator<Item = Option<i64>> + '_ {
    list.elements().filter(|e| e.local == "cfRule").map(|e| e.attr("priority")?.parse().ok())
}

/// Whether rules that are joined in the first of `to` go past no other on their cells. Someone can have put one
/// there since.
pub(super) fn keeps_order(root: &Element, place: Place, from: &[Element], to: &[Element]) -> bool {
    let stay: HashSet<i64> = to.iter().flat_map(ranks).flatten().collect();
    let Some(now) = to.first().and_then(|one| ranks(one).next()?) else { return true };
    let mut gone: Vec<(i64, Vec<Range>)> = Vec::new();
    for e in from {
        gone.extend(ranks(e).flatten().filter(|r| !stay.contains(r)).map(|r| (r, place.area(e))));
    }
    if gone.is_empty() {
        return true;
    }
    let joined: HashSet<i64> = gone.iter().map(|g| g.0).chain([now]).collect();
    let lists = [Place::Format, Place::ExtFormat].into_iter().flat_map(|p| p.all(root).into_iter().map(move |e| (p, e)));
    lists.into_iter().all(|(p, e)| {
        let others: Vec<i64> = ranks(e).flatten().filter(|r| !joined.contains(r)).collect();
        let past = |was: i64| others.iter().any(|r| (was.min(now)..was.max(now)).contains(r));
        let mut area = None;
        gone.iter().filter(|g| past(g.0)).all(|(_, on)| {
            let area = area.get_or_insert_with(|| p.area(e));
            !area.iter().any(|a| on.iter().any(|b| super::commands::overlaps(a, b)))
        })
    })
}

impl RuleMove {
    pub(super) fn inverse(&self) -> RuleMove {
        RuleMove { from: self.to.clone(), to: self.from.clone(), at: self.at.as_ref().map(At::inverse), ..*self }
    }

    pub(super) fn is_comment(&self) -> bool {
        self.place == Place::Comment
    }

    /// Whether it's someone changing a comment, not cells taking one along.
    pub(super) fn is_comment_change(&self) -> bool {
        let at = |els: &[Element]| els.first().and_then(|e| e.attr("ref").map(str::to_string));
        self.is_comment() && !self.to.is_empty() && (self.from.is_empty() || at(&self.from) == at(&self.to))
    }

    /// The cells a link is on that weren't linked before.
    fn newly_linked(&self, undo: bool) -> Vec<Range> {
        let on = |els: &[Element]| els.iter().flat_map(|e| self.place.area(e)).collect::<Vec<_>>();
        let (from, to) = if undo { (&self.to, &self.from) } else { (&self.from, &self.to) };
        minus(&on(to), &on(from))
    }

    /// What was written in it, if anything was.
    pub(super) fn comment_text(&self) -> Option<String> {
        let now = self.to.first()?;
        let own =
            |c: &Element| if comments::is_note(c) { vec![comments::said(c)] } else { comments::posts(c).map(comments::said).collect() };
        let was = self.from.first().map(own).unwrap_or_default();
        own(now).into_iter().find(|text| !was.contains(text))
    }

    /// Whether what it says now is about the sheet called `name`.
    pub(super) fn refers(&self, name: &str) -> bool {
        super::commands::sheet_origin_references_sheet(&self.place.alone(&self.to), name)
    }
}

impl Place {
    /// The list, what's in it, and the extension it's in.
    fn names(self) -> (Option<&'static str>, &'static str, Option<&'static str>) {
        match self {
            Place::Format => (None, "conditionalFormatting", None),
            Place::Validation => (Some("dataValidations"), "dataValidation", None),
            Place::Link => (Some("hyperlinks"), "hyperlink", None),
            Place::Comment => (Some(comments::LIST), comments::EACH, None),
            Place::ExtFormat => (Some("conditionalFormattings"), "conditionalFormatting", Some("{78C0D931-6437-407d-A8EE-F0AAD7539E65}")),
            Place::ExtValidation => (Some("dataValidations"), "dataValidation", Some("{CCE6A557-97BC-4b89-ADB6-D9C93CAAB3DF}")),
            Place::Spark => (Some("sparklineGroups"), "sparklineGroup", Some("{05C60535-1F16-4fd2-B633-F4F36F0B64E0}")),
        }
    }

    /// The elements of this kind in a sheet's markup.
    pub(super) fn all(self, root: &Element) -> Vec<&Element> {
        let (list, each, ext) = self.names();
        let lists: Vec<&Element> = match (list, ext) {
            (Some(list), Some(_)) => root
                .child(ns::X, "extLst")
                .into_iter()
                .flat_map(Element::elements)
                .flat_map(Element::elements)
                .filter(|e| e.local == *list)
                .collect(),
            (Some(list), None) => root.child(ns::X, list).into_iter().collect(),
            (None, _) => vec![root],
        };
        lists.into_iter().flat_map(Element::elements).filter(|e| e.local == *each).collect()
    }

    /// The element their list is in, made if there's none.
    fn list(self, root: &mut Element) -> &mut Element {
        let (Some(list), _, ext) = self.names() else { return root };
        let Some(uri) = ext else {
            if root.child(ns::X, list).is_none() {
                // Without a prefix, as it's read from a file.
                root.place(Element { prefix: None, ..Element::new(ns::X, list) }, WORKSHEET);
            }
            return root.child_mut(ns::X, list).expect("just made");
        };
        if root.child(ns::X, "extLst").is_none() {
            root.place(Element::new(ns::X, "extLst"), WORKSHEET);
        }
        let exts = root.child_mut(ns::X, "extLst").expect("just made");
        let has = |e: &Element| e.elements().any(|l| l.local == *list);
        if !exts.elements().any(has) {
            let mut ext = Element::new(ns::X, "ext").with_attr("", "uri", uri);
            ext.declare(Some("x14"), X14);
            // As Excel has them. Declared here, no rule has to when it's sent, and it stays as it was.
            let mut rules = Element::new(X14, list);
            rules.declare(Some("xm"), XM);
            ext.push(rules);
            exts.push(ext);
        }
        let ext = exts.elements_mut().find(|e| has(e)).expect("just made");
        ext.elements_mut().find(|l| l.local == *list).expect("just made")
    }

    /// The markup of a sheet with only `these`.
    pub(super) fn alone(self, these: &[Element]) -> Origin {
        let mut root = new_worksheet();
        let mut all = Pieces::of(self, &root);
        all.swap(None, &[], these);
        all.put(&mut root);
        Origin::new(root)
    }

    pub(super) fn area(self, e: &Element) -> Vec<Range> {
        let said = match self {
            Place::Link | Place::Comment => e.attr("ref").map(str::to_string),
            Place::Format | Place::Validation => e.attr("sqref").map(str::to_string),
            Place::ExtFormat | Place::ExtValidation => e.elements().find(|c| c.local == "sqref").map(Element::text),
            Place::Spark => None,
        };
        said.and_then(|s| parse_ranges(&s)).unwrap_or_default()
    }

    /// The element for `area`, with its formulas made anew by `formula`.
    pub(super) fn covering(self, e: &Element, area: &[Range], formula: &dyn Fn(&str) -> String) -> Element {
        let mut e = e.clone();
        match self {
            Place::Link | Place::Comment => e.set_attr("", "ref", sqref(area)),
            Place::Format | Place::Validation => e.set_attr("", "sqref", sqref(area)),
            Place::ExtFormat | Place::ExtValidation => {
                if let Some(at) = e.elements_mut().find(|c| c.local == "sqref") {
                    at.children = vec![Node::Text(sqref(area))];
                }
            }
            // Each sparkline has its own (`carried_sparks`).
            Place::Spark => return e,
        }
        each_formula(&mut e, formula);
        e
    }
}

/// The elements of one kind in a sheet's markup, taken out to change many of them.
struct Pieces {
    place: Place,
    /// What's where each of them was, in order, with its text, or a comment's id.
    slots: Vec<Vec<(String, Element)>>,
    /// Which slots may have an element with a text.
    texts: HashMap<String, Vec<usize>>,
}

impl Pieces {
    fn of(place: Place, root: &Element) -> Pieces {
        let mut out = Pieces { place, slots: Vec::new(), texts: HashMap::new() };
        for e in place.all(root) {
            out.slots.push(Vec::new());
            out.fill(out.slots.len() - 1, 0, std::slice::from_ref(e));
        }
        out
    }

    fn key(&self, e: &Element) -> String {
        match e.attr("id").filter(|_| self.place == Place::Comment) {
            Some(id) => id.to_string(),
            None => e.to_xml_string(),
        }
    }

    fn fill(&mut self, slot: usize, at: usize, these: &[Element]) {
        let these: Vec<(String, Element)> = these.iter().map(|e| (self.key(e), e.clone())).collect();
        these.iter().for_each(|(text, _)| self.texts.entry(text.clone()).or_default().push(slot));
        self.slots[slot].splice(at..at, these);
    }

    /// The first that has `text`: its slot, and where in it.
    fn find(&self, text: &str) -> Option<(usize, usize)> {
        let slots = self.texts.get(text)?;
        slots.iter().filter_map(|&s| Some((s, self.slots[s].iter().position(|(t, _)| t == text)?))).min()
    }

    /// Puts `to` in place of `from`, if that's all there still, or after `at` of its kind when there's no
    /// `from`. Gives where it did.
    fn swap(&mut self, at: Option<&At>, from: &[Element], to: &[Element]) -> Option<At> {
        let from: Vec<String> = from.iter().map(|e| self.key(e)).collect();
        if from.is_empty() && to.is_empty() {
            return None;
        }
        let before: Vec<usize> = self
            .slots
            .iter()
            .scan(0, |n, s| {
                let before = *n;
                *n += s.len();
                Some(before)
            })
            .collect();
        let mut taken = Vec::new();
        for text in &from {
            let Some((slot, i)) = self.find(text) else {
                // Two alike, of which one is left: neither goes.
                taken.into_iter().rev().for_each(|(slot, i, e): (usize, usize, _)| self.slots[slot].insert(i, e));
                return None;
            };
            taken.push((slot, i, self.slots[slot].remove(i)));
        }
        if let Some(At::To { to: each }) = at.filter(|at| matches!(at, At::To { to: each } if each.len() == to.len())) {
            self.put_back(each, to);
            return Some(At::To { to: each.clone() });
        }
        let place = taken.iter().map(|(slot, i, _)| (*slot, *i)).min();
        // Only a rule takes the place of several that are apart.
        let several = matches!(self.place, Place::Format | Place::ExtFormat) && taken.len() > 1;
        let each = several.then(|| {
            let mut gone: HashMap<usize, Vec<usize>> = HashMap::new();
            let was = |(slot, i, _): &(usize, usize, _)| {
                let gone = gone.entry(*slot).or_default();
                let i = gone.iter().fold(*i, |i, was| i + usize::from(*was <= i));
                gone.insert(gone.partition_point(|was| *was < i), i);
                before[*slot] + i
            };
            At::From { from: taken.iter().map(was).collect() }
        });
        let (slot, i) = place.unwrap_or_else(|| {
            let mut left = match at {
                Some(At::One(at)) => *at,
                _ => usize::MAX,
            };
            let there = self.slots.iter().position(|s| {
                let here = left < s.len();
                left -= if here { 0 } else { s.len() };
                here
            });
            there.map(|slot| (slot, left)).unwrap_or_else(|| {
                self.slots.push(Vec::new());
                (self.slots.len() - 1, 0)
            })
        });
        self.fill(slot, i, to);
        Some(each.unwrap_or_else(|| At::One(self.slots[..slot].iter().map(Vec::len).sum::<usize>() + i)))
    }

    /// Puts each of `these` after as many others as `each` says, from the first.
    fn put_back(&mut self, each: &[usize], these: &[Element]) {
        let mut all: Vec<(usize, &Element)> = each.iter().copied().zip(these).collect();
        all.sort_by_key(|(at, _)| *at);
        let (mut slot, mut before) = (0, 0);
        for (at, e) in all {
            while self.slots.get(slot).is_some_and(|s| before + s.len() <= at) {
                before += self.slots[slot].len();
                slot += 1;
            }
            if slot == self.slots.len() {
                self.slots.push(Vec::new());
            }
            let here = self.slots[slot].len().min(at.saturating_sub(before));
            self.fill(slot, here, std::slice::from_ref(e));
        }
    }

    /// A change to which cells a rule is on, as it is for the rule there now, when someone else has changed that
    /// since. `None` when it's another change, or nobody has. A rule someone deleted stays that.
    /// `back` takes one back.
    fn rule_now(&self, from: &[Element], to: &[Element], back: bool) -> Option<(Vec<Element>, Vec<Element>)> {
        if self.place == Place::Spark {
            let gone = from.iter().any(|e| self.find(&self.key(e)).is_none());
            return gone.then(|| super::carried_sparks::sparks_now(from, to, &self.all(), back)).flatten();
        }
        let [was] = from else { return None };
        if matches!(self.place, Place::Link | Place::Comment) || self.find(&self.key(was)).is_some() {
            return None;
        }
        // The same rule, whatever cells it's on: about a cell with room around it for what its formulas are about.
        let cell = CellRef::new(crate::MAX_ROWS / 2, crate::MAX_COLS / 2);
        let says = |e: &Element| on_cells(self.place, e, &[Range { start: cell, end: cell }]).to_xml_string();
        let same = says(was);
        if !to.iter().all(|e| says(e) == same) {
            return None;
        }
        let (before, after) = (self.place.area(was), to.iter().flat_map(|e| self.place.area(e)).collect::<Vec<_>>());
        let (gone, mut new) = (minus(&before, &after), minus(&after, &before));
        let live: Vec<&Element> = self.slots.iter().flatten().map(|(_, e)| e).filter(|e| says(e) == same).collect();
        for e in &live {
            new = minus(&new, &self.place.area(e));
        }
        let mut now = (Vec::new(), Vec::new());
        for e in live {
            let area = self.place.area(e);
            let mut left = minus(&area, &gone);
            left.append(&mut new);
            if left != area {
                now.0.push(e.clone());
                now.1.extend((!left.is_empty()).then(|| on_cells(self.place, e, &joined(left))));
            }
        }
        Some(now)
    }

    /// The cells its elements are on.
    fn cells(&self) -> Vec<Range> {
        self.slots.iter().flatten().flat_map(|(_, e)| self.place.area(e)).collect()
    }

    fn all(&self) -> Vec<&Element> {
        self.slots.iter().flatten().map(|(_, e)| e).collect()
    }

    fn any_on(&self, cells: &[Range]) -> bool {
        let there = |e: &Element| self.place.area(e).iter().any(|r| cells.iter().any(|c| super::commands::overlaps(r, c)));
        !cells.is_empty() && self.slots.iter().flatten().any(|(_, e)| there(e))
    }

    fn with_id(&self, id: &str) -> Option<&Element> {
        self.find(id).map(|(slot, i)| &self.slots[slot][i].1)
    }

    /// A change to a comment, as it is for the one that's there now: someone may have replied to it, resolved
    /// it or moved it since. `None` when there's nothing left to do.
    fn comment(&self, from: &[Element], to: &[Element]) -> Option<(Vec<Element>, Vec<Element>)> {
        let (was, now) = (from.first(), to.first());
        let id = was.or(now)?.attr("id")?;
        let all = || self.slots.iter().flatten().map(|(_, e)| e);
        // One cell has one comment, so what two people wrote in it at once goes in one.
        let put_in = |now: &Element| match all().find(|e| e.attr("ref") == now.attr("ref")) {
            Some(there) => {
                let mut both = there.clone();
                comments::fold(&mut both, now);
                (vec![there.clone()], vec![both])
            }
            None => (Vec::new(), vec![now.clone()]),
        };
        let live = self.with_id(id);
        if let (Some(was), None) = (was, live) {
            if let Some((live, merged)) = all().find_map(|e| Some((e, comments::merge_folded(was, now, e)?))) {
                return (merged.to_xml_string() != live.to_xml_string()).then(|| (vec![live.clone()], vec![merged]));
            }
        }
        match (was, now, live) {
            // One that someone has replied to since stays.
            (Some(was), None, Some(live)) => (!comments::says_more(live, was)).then(|| (vec![live.clone()], Vec::new())),
            (None, Some(now), None) => Some(put_in(now)),
            // Someone deleted it, not knowing of the reply, so it comes back with it.
            (Some(was), Some(now), None) => comments::says_more(now, was).then(|| put_in(now)),
            (Some(was), Some(now), Some(live)) => {
                let merged = comments::merge(was, now, live);
                (merged.to_xml_string() != live.to_xml_string()).then(|| (vec![live.clone()], vec![merged]))
            }
            _ => None,
        }
    }

    /// Writes them back where they were.
    fn put(self, root: &mut Element) {
        let place = self.place;
        let (name, each, _) = place.names();
        let all: Vec<Node> = self.slots.into_iter().flatten().map(|(_, e)| Node::Element(e)).collect();
        let n = all.len();
        let is = |c: &Node| matches!(c, Node::Element(e) if e.local == *each);
        if n > 0 || place.all(root).into_iter().next().is_some() {
            let list = place.list(root);
            let at = list.children.iter().position(is);
            list.children.retain(|c| !is(c));
            let mut all = all.into_iter();
            let at = match (at, name) {
                (Some(at), _) => at,
                (None, Some(_)) => list.children.len(),
                (None, None) => {
                    // The first goes where the format has them, and the others after it.
                    let Some(Node::Element(first)) = all.next() else { return };
                    list.place(first, WORKSHEET);
                    list.children.iter().position(is).map_or(0, |i| i + 1)
                }
            };
            list.children.splice(at..at, all);
            if list.attr("count").is_some() || each == "dataValidation" {
                list.set_attr("", "count", n.to_string());
            }
        }
        if let (0, Some(name), Place::Validation | Place::Link | Place::Comment) = (n, name, place) {
            root.remove_children(ns::X, name);
        }
        prune_ext(root);
    }
}

/// Changes each formula of a rule. In the 2010 extension it's in an `xm:f` inside.
fn each_formula(e: &mut Element, f: &dyn Fn(&str) -> String) {
    if e.elements().next().is_none() && matches!(e.local.as_str(), "formula" | "formula1" | "formula2" | "f") {
        let (was, now) = (e.text(), f(&e.text()));
        if was != now {
            e.children = vec![Node::Text(now)];
        }
        return;
    }
    e.elements_mut().for_each(|e| each_formula(e, f));
}

/// How far the first of `to` is from the first of `from`, which a rule's relative references count from.
pub(super) fn apart(from: &[Range], to: &[Range]) -> (i64, i64) {
    let (Some(a), Some(b)) = (from.first(), to.first()) else { return (0, 0) };
    (i64::from(b.start.row) - i64::from(a.start.row), i64::from(b.start.col) - i64::from(a.start.col))
}

pub(super) fn shifted(f: &str, (rows, cols): (i64, i64)) -> String {
    if (rows, cols) == (0, 0) {
        return f.to_string();
    }
    crate::formula::shift(f, rows, cols).unwrap_or_else(|_| f.to_string())
}

/// A rule's formula, written for the first cell of `area`, once the cells moved. `None` when it says nothing
/// about them, or it does for only some of the cells it covers.
fn follows(m: &MovedRange, f: &str, area: &[Range], home: &str, to: &str) -> Option<String> {
    let now = m.rewrite(f, home, to)?;
    let first = area.first()?.start;
    let ends = [
        (area.iter().map(|r| r.start.row).min()?, area.iter().map(|r| r.start.col).min()?),
        (area.iter().map(|r| r.end.row).max()?, area.iter().map(|r| r.end.col).max()?),
    ];
    let same = ends.into_iter().all(|(row, col)| {
        let by = (i64::from(row) - i64::from(first.row), i64::from(col) - i64::from(first.col));
        by == (0, 0) || m.rewrite(&shifted(f, by), home, to).is_some_and(|there| there == shifted(&now, by))
    });
    same.then_some(now)
}

pub(super) fn within(r: &Range, of: Range) -> Option<Range> {
    let mut out = *r;
    (out.start.row, out.start.col) = (r.start.row.max(of.start.row), r.start.col.max(of.start.col));
    (out.end.row, out.end.col) = (r.end.row.min(of.end.row), r.end.col.min(of.end.col));
    (out.start.row <= out.end.row && out.start.col <= out.end.col).then_some(out)
}

pub(super) fn minus(area: &[Range], cut: &[Range]) -> Vec<Range> {
    cut.iter().fold(area.to_vec(), |left, cut| {
        let pieces = |r: Range| {
            let mut out = subtract(r, *cut);
            out.sort_by_key(|p| (p.start.row, p.start.col));
            out
        };
        left.into_iter().flat_map(pieces).collect()
    })
}

impl SheetsView {
    /// The names that follow the cells of `m`.
    pub(super) fn names_following(&self, m: &MovedRange) -> Vec<NameMove> {
        // A filter's name says where the filter is, which stays.
        let own = |n: &str| n.eq_ignore_ascii_case(crate::SIZE_NAME) || n.eq_ignore_ascii_case("_xlnm._FilterDatabase");
        // Nor can one of Excel's own for a sheet, such as its print area, be about another.
        let builtin = |n: &str| n.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("_xlnm."));
        let away = !m.from_sheet.eq_ignore_ascii_case(m.to_sheet);
        let names = crate::names(&self.doc).iter().filter(|n| !own(&n.name) && !(away && builtin(&n.name)));
        // One with a relative reference is about other cells wherever it's used.
        let fixed = names.filter(|n| shifted(&n.formula, (1, 1)) == n.formula);
        fixed.filter_map(|n| Some(NameMove { name: n.name.clone(), from: n.formula.clone(), to: m.rewrite(&n.formula, "", "")? })).collect()
    }

    /// The rules and links that follow the cells of `m`, from sheet `from` to `to`: those on the cells go
    /// along, and what other rules say about the cells says where they are now.
    pub(super) fn rules_following(&self, m: &MovedRange, from: usize, to: usize) -> Vec<RuleMove> {
        let mut out = Vec::new();
        // Where validation, links and comments came to, instead of what was there.
        let mut taken: Vec<(Place, Range)> = Vec::new();
        let instead = |p: Place| match p {
            Place::Format | Place::ExtFormat => None,
            Place::Validation | Place::ExtValidation => Some(Place::Validation),
            Place::Link | Place::Comment => Some(p),
            Place::Spark => None,
        };
        let there = |r: &Range| {
            let (rows, cols) = (r.start.row - m.source.start.row, r.start.col - m.source.start.col);
            let mut out = *r;
            (out.start.row, out.start.col) = (m.to.row + rows, m.to.col + cols);
            (out.end.row, out.end.col) = (out.start.row + (r.end.row - r.start.row), out.start.col + (r.end.col - r.start.col));
            out
        };
        // Those on the cells first, so what they take the place of is known.
        let inside = |place: Place, e: &Element, area: &[Range]| -> Vec<Range> {
            // One whose address the file doesn't have only has an id, from a list of its sheet's own.
            if place == Place::Link && from != to && e.attr_ns(ns::R, "id").is_some() {
                return Vec::new();
            }
            area.iter().filter_map(|r| within(r, m.source)).collect()
        };
        let pieces = |i: usize, place: Place| -> Vec<Element> {
            let root = self.sheets().get(i).and_then(|s| s.origin.get());
            root.map_or(Vec::new(), |r| place.all(r).into_iter().cloned().collect())
        };
        for place in PLACES {
            for e in pieces(from, place) {
                if let Some(kind) = instead(place) {
                    taken.extend(inside(place, &e, &place.area(&e)).iter().map(|r| (kind, there(r))));
                }
            }
        }
        // The cells there go, and what was said about them.
        taken.extend([Place::Comment, Place::Link].map(|p| (p, there(&m.source))));
        for (i, sheet) in self.sheets().iter().enumerate() {
            for place in PLACES {
                for e in pieces(i, place) {
                    let area = place.area(&e);
                    let on = if i == from { inside(place, &e, &area) } else { Vec::new() };
                    let mut left = minus(&area, &on);
                    if let (true, Some(kind)) = (i == to, instead(place)) {
                        left = minus(&left, &taken.iter().filter(|t| t.0 == kind).map(|t| t.1).collect::<Vec<_>>());
                    }
                    let mut now = Vec::new();
                    if !left.is_empty() {
                        let formula = |f: &str| {
                            let f = shifted(f, apart(&area, &left));
                            follows(m, &f, &left, &sheet.name, &sheet.name).unwrap_or(f)
                        };
                        // A link can only be on one range.
                        let areas = if matches!(place, Place::Link | Place::Comment) { left.chunks(1) } else { left.chunks(left.len()) };
                        now.extend(areas.map(|area| place.covering(&e, area, &formula)));
                    }
                    // The extension's half of a rule goes by an id only one can have.
                    if !on.is_empty() && !(place == Place::ExtFormat && !left.is_empty()) {
                        let formula = |f: &str| {
                            let f = shifted(f, apart(&area, &on));
                            let cut = || (from != to).then(|| m.rewrite(&f, m.from_sheet, m.to_sheet)).flatten();
                            follows(m, &f, &on, m.from_sheet, m.to_sheet).or_else(cut).unwrap_or_else(|| f.clone())
                        };
                        let mut moved = place.covering(&e, &on.iter().map(there).collect::<Vec<_>>(), &formula);
                        if !left.is_empty() && place == Place::Format {
                            moved.elements_mut().for_each(|rule| _ = rule.remove_children(ns::X, "extLst"));
                        }
                        if from != to && place == Place::Comment {
                            comments::drop_lost_picture(&mut moved);
                        }
                        if from == to {
                            now.push(moved);
                        } else {
                            out.push(RuleMove { sheet: to, place, at: None, from: Vec::new(), to: vec![moved], set: false });
                        }
                    }
                    let changed = !matches!(now.as_slice(), [one] if one.to_xml_string() == e.to_xml_string());
                    if changed && !area.is_empty() {
                        out.push(RuleMove { sheet: i, place, at: None, from: vec![e], to: now, set: false });
                    }
                }
            }
        }
        out.extend(self.sparks_following(m, from, to));
        // A comment or link that's replaced goes before the one that comes, or they'd be taken for two people's.
        out.sort_by_key(|r| match r.place {
            Place::Comment => !r.to.is_empty(),
            Place::Link => r.from.is_empty(),
            _ => true,
        });
        out
    }

    /// Changes the names and rules that still say what they did, as a step.
    pub(super) fn followed(&mut self, names: &[NameMove], rules: &[RuleMove]) -> CStep {
        self.followed_as(names, rules, false)
    }

    /// [`Self::followed`], where `back` takes back a change, or makes it again.
    pub(super) fn followed_as(&mut self, names: &[NameMove], rules: &[RuleMove], back: bool) -> CStep {
        let markup = |v: &SheetsView| v.sheets().iter().map(|s| s.origin.clone()).collect::<Vec<_>>();
        let said = |v: &SheetsView| (crate::names(&v.doc).to_vec(), v.doc.origin.clone());
        let before = (markup(self), said(self));
        let (names, rules) = self.follow_as(names, rules, false, back);
        // A comment goes back to just what it was on its own, and its sheet's markup can be long.
        if names.is_empty() && rules.iter().all(RuleMove::is_comment) {
            return CStep::Follow { names, rules, whole: Whole::default() };
        }
        let sheets = before.0.into_iter().zip(markup(self)).enumerate();
        let whole = Whole {
            sheets: sheets.filter(|(_, (a, b))| a.id() != b.id()).map(|(i, (a, b))| (i, a, b)).collect(),
            names: (!names.is_empty()).then(|| Box::new((before.1, said(self)))),
        };
        CStep::Follow { names, rules, whole }
    }

    /// Does a step again or takes it back: as a whole, when nothing else has changed the same since.
    pub(super) fn follow_step(&mut self, names: &[NameMove], rules: &[RuleMove], whole: &Whole, undo: bool) {
        let whole = if undo { whole.inverse() } else { whole.clone() };
        let live = |(i, before, _): &(usize, Origin, Origin)| self.sheets().get(*i).is_some_and(|s| s.origin.id() == before.id());
        let known = rules.is_empty() || !whole.sheets.is_empty();
        if known && whole.sheets.iter().all(live) {
            for (i, _, after) in whole.sheets {
                self.sheets_mut()[i].origin = after;
            }
        } else {
            self.follow(&[], rules, undo);
        }
        match whole.names {
            Some(n) if self.doc.origin.id() == n.0 .1.id() && crate::names(&self.doc) == n.0 .0 => {
                self.calc = None;
                (crate::excel_mut(&mut self.doc).names, self.doc.origin) = n.1;
            }
            _ => _ = self.follow(names, &[], undo),
        }
    }

    /// Changes the names and rules that still say what they did, and gives those.
    pub(super) fn follow(&mut self, names: &[NameMove], rules: &[RuleMove], undo: bool) -> (Vec<NameMove>, Vec<RuleMove>) {
        self.follow_as(names, rules, undo, undo)
    }

    /// [`Self::follow`], with `back` for a change that takes one back, or makes it again: what someone changed since stays.
    fn follow_as(&mut self, names: &[NameMove], rules: &[RuleMove], undo: bool, back: bool) -> (Vec<NameMove>, Vec<RuleMove>) {
        let mut done = (Vec::new(), Vec::new());
        for n in names {
            let (from, to) = if undo { (&n.to, &n.from) } else { (&n.from, &n.to) };
            let is = |name: &str, f: &str| name == n.name && f == from;
            if crate::names(&self.doc).iter().any(|d| is(&d.name, &d.formula)) {
                self.rewrite_names(|of, f| if is(&of.name, f) { to.clone() } else { f.to_string() });
                self.calc = None;
                done.0.push(n.clone());
            }
        }
        // Back from the last, so each is where it was among the others.
        let rules: Vec<&RuleMove> = if undo { rules.iter().rev().collect() } else { rules.iter().collect() };
        // Comments on their way from one sheet to another, as they are where they were: someone may have
        // answered or changed one since. `None` for one that's not there any more.
        let mut on_the_way: HashMap<String, Option<Element>> = HashMap::new();
        let id = |els: &[Element]| els.first()?.attr("id").map(str::to_string);
        let arrives = |r: &RuleMove| {
            let (from, to) = if undo { (&r.to, &r.from) } else { (&r.from, &r.to) };
            (r.is_comment() && from.is_empty()).then(|| Some((id(to)?, to[0].clone()))).flatten()
        };
        let mut arriving: HashMap<String, Element> = rules.iter().filter_map(|r| arrives(r)).collect();
        // Each sheet's markup is read and written once, however much of it follows.
        let mut lists: Vec<(usize, Pieces, bool)> = Vec::new();
        // The cells that have links in the last of those one was put in.
        let mut linked: Option<(usize, Vec<Range>)> = None;
        // The cells of each sheet with a sparkline that these leave there.
        let mut taken: HashMap<usize, HashSet<CellRef>> = HashMap::new();
        let leaving = |sheet: usize| -> HashSet<_> {
            let own = rules.iter().filter(|r| r.place == Place::Spark && r.sheet == sheet);
            own.flat_map(|r| if undo { &r.to } else { &r.from }).flat_map(all_sparks).collect()
        };
        for &r in &rules {
            let (from, to) = if undo { (&r.to, &r.from) } else { (&r.from, &r.to) };
            let known = lists.iter().position(|(sheet, p, _)| (*sheet, p.place) == (r.sheet, r.place));
            let i = match (known, self.sheets().get(r.sheet)) {
                (Some(i), _) => i,
                (None, Some(s)) => {
                    let none = new_worksheet();
                    lists.push((r.sheet, Pieces::of(r.place, s.origin.get().unwrap_or(&none)), false));
                    lists.len() - 1
                }
                (None, None) => continue,
            };
            if r.place == Place::Link && !from.is_empty() {
                linked = None;
            }
            let merged;
            let (from, to) = match r.place {
                Place::Comment => {
                    let now = if let Some(to) = id(from).filter(|_| to.is_empty()).and_then(|id| arriving.remove(&id)) {
                        let live = id(from).and_then(|id| lists[i].1.with_id(&id)).cloned();
                        on_the_way.extend(id(from).map(|id| (id, live.as_ref().map(|live| comments::merge(&from[0], &to, live)))));
                        live.map(|live| (vec![live], Vec::new()))
                    } else if let Some(now) = id(to).filter(|_| from.is_empty()).and_then(|id| on_the_way.remove(&id)) {
                        now.and_then(|now| lists[i].1.comment(&[], &[now]))
                    } else {
                        lists[i].1.comment(from, to)
                    };
                    let Some(now) = now else { continue };
                    merged = now;
                    (merged.0.as_slice(), merged.1.as_slice())
                }
                // Two people's on one cell: the first counts.
                Place::Link if r.set && lists[i].1.any_on(&r.newly_linked(undo)) => continue,
                Place::Link if from.is_empty() => {
                    let linked = linked.get_or_insert_with(|| (i, lists[i].1.cells()));
                    if linked.0 != i {
                        *linked = (i, lists[i].1.cells());
                    }
                    let mut free = Vec::new();
                    for e in to {
                        let area = r.place.area(e);
                        let on = linked.1.iter().filter(|l| area.iter().any(|a| super::commands::overlaps(l, a))).copied();
                        let left = minus(&area, &on.collect::<Vec<_>>());
                        free.extend(left.chunks(1).map(|area| r.place.covering(e, area, &str::to_string)));
                        linked.1.extend(left);
                    }
                    merged = (Vec::new(), free);
                    (&[][..], merged.1.as_slice())
                }
                Place::Spark => {
                    let (from, to) = lists[i].1.rule_now(from, to, back).unwrap_or_else(|| (from.clone(), to.clone()));
                    let taken = taken.entry(r.sheet).or_insert_with(|| {
                        let leaving = leaving(r.sheet);
                        lists[i].1.all().into_iter().flat_map(all_sparks).filter(|s| !leaving.contains(s)).map(|s| s.0).collect()
                    });
                    merged = (first_in(&from, &to, &sources(&from, &to), taken), from);
                    (merged.1.as_slice(), merged.0.as_slice())
                }
                _ => match lists[i].1.rule_now(from, to, back) {
                    Some(now) => {
                        merged = now;
                        (merged.0.as_slice(), merged.1.as_slice())
                    }
                    None => (from.as_slice(), to.as_slice()),
                },
            };
            let rules = matches!(r.place, Place::Format | Place::ExtFormat);
            let root = self.sheets().get(r.sheet).and_then(|s| s.origin.get()).filter(|_| rules && !from.is_empty());
            if root.is_some_and(|root| !keeps_order(root, r.place, from, to)) {
                continue;
            }
            let at = r.at.as_ref().map(|at| if undo { at.inverse() } else { at.clone() });
            if let Some(at) = lists[i].1.swap(at.as_ref(), from, to) {
                lists[i].2 = true;
                let (from, to, at) = if undo { (to, from, at.inverse()) } else { (from, to, at) };
                done.1.push(RuleMove { at: Some(at), from: from.to_vec(), to: to.to_vec(), ..*r });
            }
        }
        let mut roots: Vec<(usize, Element)> = Vec::new();
        for (sheet, pieces, _) in lists.into_iter().filter(|l| l.2) {
            let i = roots.iter().position(|r| r.0 == sheet).unwrap_or_else(|| {
                roots.push((sheet, self.sheets()[sheet].origin.get().cloned().unwrap_or_else(new_worksheet)));
                roots.len() - 1
            });
            pieces.put(&mut roots[i].1);
        }
        for (sheet, root) in roots {
            self.sheets_mut()[sheet].origin = Origin::new(root);
        }
        done
    }
}

/// Takes changes to comments and sparklines to the sheets and cells those went to with `others`, someone's changes.
pub(super) fn to_their_sheets(rules: &mut [RuleMove], others: &[RuleMove]) {
    past_theirs(rules, others);
    let of = |els: &[Element], name: &str| els.first().and_then(|e| e.attr(name)).map(str::to_string);
    let one = |r: &&RuleMove| r.is_comment();
    for went in others.iter().filter(one).filter(|r| r.to.is_empty()) {
        let id = of(&went.from, "id");
        let Some(came) = others.iter().filter(one).find(|r| r.from.is_empty() && of(&r.to, "id") == id) else { continue };
        let (was, now) = (of(&went.from, "ref"), of(&came.to, "ref").unwrap_or_default());
        for r in rules.iter_mut().filter(|r| r.is_comment() && r.sheet == went.sheet && of(&r.from, "id") == id) {
            r.sheet = came.sheet;
            for e in r.from.iter_mut().chain(&mut r.to).filter(|e| e.attr("ref") == was.as_deref()) {
                e.set_attr("", "ref", now.clone());
            }
        }
    }
}

/// Changes every rule of `moves` as `change` does a sheet with only that in it. One whose cells are all gone is
/// left out.
pub(super) fn through(moves: &mut Vec<RuleMove>, change: impl Fn(usize, Sheet) -> Sheet) {
    moves.retain_mut(|m| {
        let had = !m.from.is_empty();
        let changed = |these: &[Element]| -> Vec<Element> {
            let now = change(m.sheet, Sheet { origin: m.place.alone(these), ..Default::default() });
            now.origin.get().map_or(Vec::new(), |root| m.place.all(root).into_iter().cloned().collect())
        };
        let now = [&m.from, &m.to].map(|side| if side.is_empty() { Vec::new() } else { changed(side) });
        // The places of those that are left, without the ones that went with their cells.
        let (side, left, places) = match &mut m.at {
            Some(At::From { from }) => (&m.from, &now[0], Some(from)),
            Some(At::To { to }) => (&m.to, &now[1], Some(to)),
            _ => (&m.to, &now[1], None),
        };
        if let Some(places) = places.filter(|p| p.len() == side.len() && left.len() < side.len()) {
            let went: Vec<bool> = side.iter().map(|e| changed(std::slice::from_ref(e)).is_empty()).collect();
            let gone: Vec<usize> = places.iter().zip(&went).filter(|(_, went)| **went).map(|(at, _)| *at).collect();
            let here = places.iter().zip(&went).filter(|(_, went)| !**went).map(|(at, _)| *at);
            *places = here.map(|at| at - gone.iter().filter(|g| **g < at).count()).collect();
        }
        [m.from, m.to] = now;
        !(had && m.from.is_empty() || m.from.is_empty() && m.to.is_empty())
    });
}
