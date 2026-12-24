//! What's about cells, and follows them when they're cut and pasted: names, rules and links.
//!
//! Each is changed on its own, from what it said to what it says, and one that says something else by
//! then stays as it is. So it never stands in the way of the cells: they're in the same change, and
//! while sharing someone may have changed a name or a rule meanwhile.

use office_core::model::{Origin, Range, Sheet};
use office_core::xml::{ns, Element, Node};
use serde::{Deserialize, Serialize};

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
    /// The 2010 extension's own list of each.
    ExtFormat,
    ExtValidation,
}

const PLACES: [Place; 5] = [Place::Format, Place::Validation, Place::Link, Place::ExtFormat, Place::ExtValidation];

/// Rules or links of a sheet that followed cells: the elements as they were and are. With none before,
/// they came from another sheet.
#[derive(Clone, Debug)]
pub struct RuleMove {
    pub(super) sheet: usize,
    pub(super) place: Place,
    /// How many of its kind came before it. At the end when that's not known, as for one from elsewhere.
    pub(super) at: Option<usize>,
    pub(super) from: Vec<Element>,
    pub(super) to: Vec<Element>,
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
    pub(super) fn inverse(&self) -> Whole {
        Whole {
            sheets: self.sheets.iter().map(|(i, before, after)| (*i, after.clone(), before.clone())).collect(),
            names: self.names.as_ref().map(|n| Box::new((n.1.clone(), n.0.clone()))),
        }
    }
}

impl Place {
    /// The list, what's in it, and the extension it's in.
    fn names(self) -> (Option<&'static str>, &'static str, Option<&'static str>) {
        match self {
            Place::Format => (None, "conditionalFormatting", None),
            Place::Validation => (Some("dataValidations"), "dataValidation", None),
            Place::Link => (Some("hyperlinks"), "hyperlink", None),
            Place::ExtFormat => (Some("conditionalFormattings"), "conditionalFormatting", Some("{78C0D931-6437-407d-A8EE-F0AAD7539E65}")),
            Place::ExtValidation => (Some("dataValidations"), "dataValidation", Some("{CCE6A557-97BC-4b89-ADB6-D9C93CAAB3DF}")),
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
                root.place(Element::new(ns::X, list), WORKSHEET);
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

    /// Puts `to` in place of `from`, if that's all there still, or after `at` of its kind when there's no `from`.
    /// Gives after how many it did.
    fn swap(self, root: &mut Element, at: Option<usize>, from: &[Element], to: &[Element]) -> Option<usize> {
        let there: Vec<String> = self.all(root).into_iter().map(Element::to_xml_string).collect();
        if !from.iter().all(|e| there.contains(&e.to_xml_string())) || from.is_empty() && to.is_empty() {
            return None;
        }
        let (name, each, _) = self.names();
        let from: Vec<String> = from.iter().map(Element::to_xml_string).collect();
        let list = self.list(root);
        let is = |n: &Node| matches!(n, Node::Element(e) if e.local == *each);
        let ours = |n: &Node| matches!(n, Node::Element(e) if e.local == *each && from.contains(&e.to_xml_string()));
        let nth = |n: usize| list.children.iter().enumerate().filter(|(_, c)| is(c)).nth(n).map(|(i, _)| i);
        let last = || Some(list.children.iter().rposition(is)? + 1);
        let at = list.children.iter().position(ours).or_else(|| nth(at.filter(|_| from.is_empty())?)).or_else(last);
        let before = list.children[..at.unwrap_or(0)].iter().filter(|n| is(n)).count();
        list.children.retain(|n| !ours(n));
        match at {
            Some(at) => drop(list.children.splice(at..at, to.iter().cloned().map(Node::Element))),
            None if name.is_none() => to.iter().rev().for_each(|e| list.place(e.clone(), WORKSHEET)),
            None => list.children.extend(to.iter().cloned().map(Node::Element)),
        }
        let left = list.elements().filter(|e| e.local == *each).count();
        if list.attr("count").is_some() || each == "dataValidation" {
            list.set_attr("", "count", left.to_string());
        }
        if let (0, Some(name)) = (left, name) {
            if !matches!(self, Place::ExtFormat | Place::ExtValidation) {
                root.remove_children(ns::X, name);
            }
        }
        prune_ext(root);
        Some(before)
    }

    /// The markup of a sheet with only `these`.
    pub(super) fn alone(self, these: &[Element]) -> Origin {
        let mut root = new_worksheet();
        self.swap(&mut root, None, &[], these);
        Origin::new(root)
    }

    fn area(self, e: &Element) -> Vec<Range> {
        let said = match self {
            Place::Link => e.attr("ref").map(str::to_string),
            Place::Format | Place::Validation => e.attr("sqref").map(str::to_string),
            Place::ExtFormat | Place::ExtValidation => e.elements().find(|c| c.local == "sqref").map(Element::text),
        };
        said.and_then(|s| parse_ranges(&s)).unwrap_or_default()
    }

    /// The element for `area`, with its formulas made anew by `formula`.
    fn covering(self, e: &Element, area: &[Range], formula: &dyn Fn(&str) -> String) -> Element {
        let mut e = e.clone();
        match self {
            Place::Link => e.set_attr("", "ref", sqref(area)),
            Place::Format | Place::Validation => e.set_attr("", "sqref", sqref(area)),
            Place::ExtFormat | Place::ExtValidation => {
                if let Some(at) = e.elements_mut().find(|c| c.local == "sqref") {
                    at.children = vec![Node::Text(sqref(area))];
                }
            }
        }
        each_formula(&mut e, formula);
        e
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
fn apart(from: &[Range], to: &[Range]) -> (i64, i64) {
    let (Some(a), Some(b)) = (from.first(), to.first()) else { return (0, 0) };
    (i64::from(b.start.row) - i64::from(a.start.row), i64::from(b.start.col) - i64::from(a.start.col))
}

fn shifted(f: &str, (rows, cols): (i64, i64)) -> String {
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

fn within(r: &Range, of: Range) -> Option<Range> {
    let mut out = *r;
    (out.start.row, out.start.col) = (r.start.row.max(of.start.row), r.start.col.max(of.start.col));
    (out.end.row, out.end.col) = (r.end.row.min(of.end.row), r.end.col.min(of.end.col));
    (out.start.row <= out.end.row && out.start.col <= out.end.col).then_some(out)
}

fn minus(area: &[Range], cut: &[Range]) -> Vec<Range> {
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
        let names = crate::names(&self.doc).iter().filter(|n| !own(&n.name));
        // One with a relative reference is about other cells wherever it's used.
        let fixed = names.filter(|n| shifted(&n.formula, (1, 1)) == n.formula);
        fixed.filter_map(|n| Some(NameMove { name: n.name.clone(), from: n.formula.clone(), to: m.rewrite(&n.formula, "", "")? })).collect()
    }

    /// The rules and links that follow the cells of `m`, from sheet `from` to `to`: those on the cells go
    /// along, and what other rules say about the cells says where they are now.
    pub(super) fn rules_following(&self, m: &MovedRange, from: usize, to: usize) -> Vec<RuleMove> {
        let mut out = Vec::new();
        // Where validation and links came to, instead of what was there.
        let mut taken: Vec<(bool, Range)> = Vec::new();
        let instead = |p: Place| (!matches!(p, Place::Format | Place::ExtFormat)).then_some(p == Place::Link);
        let there = |r: &Range| {
            let (rows, cols) = (r.start.row - m.source.start.row, r.start.col - m.source.start.col);
            let mut out = *r;
            (out.start.row, out.start.col) = (m.to.row + rows, m.to.col + cols);
            (out.end.row, out.end.col) = (out.start.row + (r.end.row - r.start.row), out.start.col + (r.end.col - r.start.col));
            out
        };
        // Those on the cells first, so what they take the place of is known.
        let inside = |place: Place, e: &Element, area: &[Range]| -> Vec<Range> {
            // A link's target is in a list of its sheet's own.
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
                        now.push(place.covering(&e, &left, &formula));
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
                        if from == to {
                            now.push(moved);
                        } else {
                            out.push(RuleMove { sheet: to, place, at: None, from: Vec::new(), to: vec![moved] });
                        }
                    }
                    let changed = !matches!(now.as_slice(), [one] if one.to_xml_string() == e.to_xml_string());
                    if changed && !area.is_empty() {
                        out.push(RuleMove { sheet: i, place, at: None, from: vec![e], to: now });
                    }
                }
            }
        }
        out
    }

    /// Changes the names and rules that still say what they did, as a step.
    pub(super) fn followed(&mut self, names: &[NameMove], rules: &[RuleMove]) -> CStep {
        let markup = |v: &SheetsView| v.sheets().iter().map(|s| s.origin.clone()).collect::<Vec<_>>();
        let said = |v: &SheetsView| (crate::names(&v.doc).to_vec(), v.doc.origin.clone());
        let before = (markup(self), said(self));
        let (names, rules) = self.follow(names, rules, false);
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
        let mut done = (Vec::new(), Vec::new());
        for n in names {
            let (from, to) = if undo { (&n.to, &n.from) } else { (&n.from, &n.to) };
            let is = |name: &str, f: &str| name == n.name && f == from;
            if crate::names(&self.doc).iter().any(|d| is(&d.name, &d.formula)) {
                self.rewrite_names(|name, f| if is(name, f) { to.clone() } else { f.to_string() });
                self.calc = None;
                done.0.push(n.clone());
            }
        }
        // Back from the last, so each is where it was among the others.
        let rules: Vec<&RuleMove> = if undo { rules.iter().rev().collect() } else { rules.iter().collect() };
        for r in rules {
            let (from, to) = if undo { (&r.to, &r.from) } else { (&r.from, &r.to) };
            let Some(s) = self.sheets_mut().get_mut(r.sheet) else { continue };
            let mut root = s.origin.get().cloned().unwrap_or_else(new_worksheet);
            if let Some(at) = r.place.swap(&mut root, r.at, from, to) {
                s.origin = Origin::new(root);
                done.1.push(RuleMove { at: Some(at), ..r.clone() });
            }
        }
        done
    }
}

/// Changes every rule of `moves` as `change` does a sheet with only that in it. One whose cells are all gone is
/// left out.
pub(super) fn through(moves: &mut Vec<RuleMove>, change: impl Fn(usize, Sheet) -> Sheet) {
    moves.retain_mut(|m| {
        let had = !m.from.is_empty();
        for side in [&mut m.from, &mut m.to] {
            if side.is_empty() {
                continue;
            }
            let now = change(m.sheet, Sheet { origin: m.place.alone(side), ..Default::default() });
            *side = now.origin.get().map_or(Vec::new(), |root| m.place.all(root).into_iter().cloned().collect());
        }
        !(had && m.from.is_empty() || m.from.is_empty() && m.to.is_empty())
    });
}
