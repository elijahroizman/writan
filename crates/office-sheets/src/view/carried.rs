//! What goes with copied cells besides what they hold and their formats: links, comments and notes,
//! conditional formatting and data validation. As in Excel, those take the place of the ones where the cells
//! go, also when the copied cells have none.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use office_core::formats::xlsx::{comments, links::TARGET};
use office_core::model::{CellRef, Range};
use office_core::xml::{ns, parse_element, Element, Node};

use super::commands::overlaps;
use super::follow::{apart, minus, shifted, within, Place, RuleMove, PLACES};
use super::SheetsView;

/// How many comments, links or rules one paste makes.
const MAX: usize = 5_000;
const X14: &str = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";

/// Something about some of the copied cells, and which.
pub(super) type Carried = (Place, Vec<Range>, Element);

/// Reads what [`SheetsView::carried`] wrote, which came by way of the clipboard.
pub(super) fn read(carried: &[(Place, String)]) -> Vec<Carried> {
    let mut out = Vec::new();
    for (place, xml) in carried {
        let Ok(root) = parse_element(xml) else { continue };
        out.extend(place.all(&root).into_iter().map(|e| (*place, place.area(e), e.clone())).filter(|c| !c.1.is_empty()));
    }
    out
}

/// Whether it's a rule, which can be on many ranges at once and has formulas about them.
fn is_rule(place: Place) -> bool {
    !matches!(place, Place::Link | Place::Comment)
}

/// A link with only what it says, not what the file it's from knew it by.
fn plain(link: &Element) -> Element {
    let mut out = Element { prefix: None, ..Element::new(ns::X, "hyperlink") };
    for name in ["ref", TARGET, "location", "tooltip", "display"] {
        if let Some(value) = link.attr(name) {
            out.set_attr("", name, value);
        }
    }
    out
}

/// It on other cells, with its formulas about those.
pub(super) fn on_cells(place: Place, e: &Element, area: &[Range]) -> Element {
    let by = apart(&place.area(e), area);
    place.covering(e, area, &|f| shifted(f, by))
}

/// Ranges that touch, as one. The leftmost is first: other apps take a rule's formulas to be about that one, and
/// Excel about the first.
pub(super) fn joined(mut area: Vec<Range>) -> Vec<Range> {
    area.sort_by_key(|r| (r.start.col, r.end.col, r.start.row));
    area.dedup_by(|b, a| {
        let below = (a.start.col, a.end.col) == (b.start.col, b.end.col) && b.start.row <= a.end.row + 1;
        a.end.row = if below { a.end.row.max(b.end.row) } else { a.end.row };
        below
    });
    area.sort_by_key(|r| (r.start.row, r.end.row, r.start.col));
    area.dedup_by(|b, a| {
        let beside = (a.start.row, a.end.row) == (b.start.row, b.end.row) && b.start.col <= a.end.col + 1;
        a.end.col = if beside { a.end.col.max(b.end.col) } else { a.end.col };
        beside
    });
    area.sort_by_key(|r| (r.start.col, r.start.row));
    area
}

fn each_rule(e: &mut Element, f: &mut dyn FnMut(&mut Element)) {
    e.elements_mut().filter(|r| r.local == "cfRule").for_each(f);
}

/// The ids that tie a rule to its other half in the 2010 extension.
fn each_id(e: &mut Element, f: &dyn Fn(&str) -> String) {
    if e.is(X14, "id") {
        let id = f(&e.text());
        e.children = vec![Node::Text(id)];
    } else if let Some(id) = e.attr("id").filter(|_| e.is(X14, "cfRule")).map(f) {
        e.set_attr("", "id", id);
    }
    e.elements_mut().for_each(|c| each_id(c, f));
}

impl SheetsView {
    /// What's about the cells of `range`, but for the rows in `out`, where they are once those are closed up.
    pub(super) fn carried(&self, sheet: usize, range: Range, out: &HashSet<u32>, closed: &dyn Fn(u32) -> u32) -> Vec<(Place, String)> {
        let Some(root) = self.sheets().get(sheet).and_then(|s| s.origin.get()) else { return Vec::new() };
        let on = |r: &Range| {
            let on = within(r, range)?;
            let mut rows = (on.start.row..=on.end.row).filter(|r| !out.contains(r));
            let first = rows.next()?;
            let last = rows.next_back().unwrap_or(first);
            Some(Range { start: CellRef::new(closed(first), on.start.col), end: CellRef::new(closed(last), on.end.col) })
        };
        let mut carried = Vec::new();
        for place in PLACES {
            let mut all = Vec::new();
            for e in place.all(root) {
                // A link whose address the file doesn't have, and a pivot table's own rule.
                if place == Place::Link && e.attr_ns(ns::R, "id").is_some() || is_rule(place) && e.attr("pivot").is_some() {
                    continue;
                }
                let area: Vec<Range> = place.area(e).iter().filter_map(on).collect();
                if area.is_empty() {
                    continue;
                }
                all.push(match place {
                    Place::Link => on_cells(place, &plain(e), &area),
                    Place::Format => on_cells(place, &self.with_looks(e), &area),
                    _ => on_cells(place, e, &area),
                });
            }
            if !all.is_empty() {
                carried.extend(place.alone(&all).get().map(|root| (place, root.to_xml_string())));
            }
        }
        carried
    }

    /// A rule with its format as markup, as another workbook has a list of its own of those.
    fn with_looks(&self, e: &Element) -> Element {
        let mut e = e.clone();
        let styles = crate::excel(&self.doc).map(|x| &x.styles);
        each_rule(&mut e, &mut |rule| {
            let Some(i) = rule.attr("dxfId").and_then(|i| i.parse().ok()) else { return };
            match styles.and_then(|s| s.dxf_markup(i)) {
                Some(look) => rule.set_attr("", "dxfId", format!("#{}", look.to_xml_string())),
                None => _ = rule.remove_attr("", "dxfId"),
            }
        });
        e
    }

    /// What a rule says, whatever cells it's on and whichever goes first, to tell whether two are the same.
    fn rule_says(&self, place: Place, e: &Element) -> String {
        // About a cell with room around it for what its formulas are about.
        let at = CellRef::new(crate::MAX_ROWS / 2, crate::MAX_COLS / 2);
        let mut e = on_cells(place, &if place == Place::Format { self.with_looks(e) } else { e.clone() }, &[Range { start: at, end: at }]);
        e.attrs.retain(|a| !a.is_ns_decl() && a.local != "uid");
        each_rule(&mut e, &mut |rule| _ = rule.remove_attr("", "priority"));
        e.to_xml_string()
    }

    /// The parts of a range with no rows a filter hides.
    pub(super) fn visible_parts(&self, sheet: usize, range: Range) -> Vec<Range> {
        let mut out: Vec<u32> = self.filtered_out(sheet, range.start.row..=range.end.row).into_iter().collect();
        out.sort_unstable();
        let rows = |from: u32, to: u32| Range { start: CellRef::new(from, range.start.col), end: CellRef::new(to, range.end.col) };
        let (mut parts, mut from) = (Vec::new(), range.start.row);
        for row in out {
            if row > from {
                parts.push(rows(from, row - 1));
            }
            from = row + 1;
        }
        if from <= range.end.row {
            parts.push(rows(from, range.end.row));
        }
        parts
    }

    /// Takes what `places` says off the cells of `parts`, and puts copies of others on cells there. Gives whether
    /// all of those are there now.
    pub(super) fn carry(&mut self, sheet: usize, parts: &[Range], places: &[Place], put: &[(Place, Vec<Range>, &Element)]) -> bool {
        let Some(s) = self.sheets().get(sheet) else { return false };
        let mut came = 0;
        let merges = s.merges.clone();
        let origin = s.origin.clone();
        let root = origin.get();
        let rule = |place: Place, from: Vec<Element>, to: Vec<Element>| RuleMove { sheet, place, at: None, from, to, set: false };
        let mut rules = Vec::new();
        let mut arriving: Vec<(Place, Element)> = Vec::new();
        // The last of the rules on the sheet, as copied ones go after those.
        let ranks = |e: &Element| e.elements().filter_map(|r| r.attr("priority")?.parse::<u32>().ok()).max();
        let mut last =
            root.map_or(0, |r| [Place::Format, Place::ExtFormat].iter().flat_map(|p| p.all(r)).filter_map(ranks).max().unwrap_or(0));
        for &place in places {
            let new = put.iter().filter(|p| p.0 == place && is_rule(place)).take(MAX);
            let mut new: Vec<_> = new.map(|p| (self.rule_says(place, p.2), &p.1, p.2)).collect();
            for e in root.map_or(Vec::new(), |root| place.all(root)) {
                let area = place.area(e);
                let gone = area.iter().any(|r| parts.iter().any(|p| overlaps(r, p)));
                let mut left = if gone { minus(&area, parts) } else { area };
                // The same rule goes on more cells, instead of one beside it.
                let mut grows = false;
                if !new.is_empty() {
                    let says = self.rule_says(place, e);
                    new.retain(|(other, on, _)| {
                        if *other == says {
                            left.extend(on.iter());
                            (grows, came) = (true, came + 1);
                        }
                        *other != says
                    });
                }
                if !gone && !grows {
                    continue;
                }
                let to = match is_rule(place) {
                    _ if left.is_empty() => Vec::new(),
                    true => vec![on_cells(place, e, &joined(left))],
                    false => left.chunks(1).map(|r| on_cells(place, e, r)).collect(),
                };
                rules.push(rule(place, vec![e.clone()], to));
            }
            came += new.len();
            arriving.extend(new.into_iter().map(|(_, on, e)| {
                let mut copy = on_cells(place, e, &joined(on.clone()));
                copy.attrs.retain(|a| !a.is_ns_decl() && a.local != "uid");
                (place, copy)
            }));
        }
        // Copied rules go after the sheet's own, in the order they had among themselves.
        let mut order: Vec<(u32, usize, usize)> = Vec::new();
        for (i, (_, e)) in arriving.iter().enumerate() {
            let rank = |(n, r): (usize, &Element)| Some((r.attr("priority")?.parse().ok()?, i, n));
            order.extend(e.elements().filter(|r| r.local == "cfRule").enumerate().filter_map(rank));
        }
        order.sort_unstable();
        for (_, i, n) in order {
            if let Some(rule) = arriving[i].1.elements_mut().filter(|r| r.local == "cfRule").nth(n) {
                last += 1;
                rule.set_attr("", "priority", last.to_string());
            }
        }
        // Both halves of one get the same new id, which no other rule on the sheet has, nor one someone else is
        // putting there now.
        let who = self.replica.as_ref().map_or(String::new(), |r| r.client().to_string());
        let ids = RefCell::new((HashSet::new(), HashMap::<String, String>::new()));
        if let (false, Some(root)) = (arriving.is_empty(), root) {
            for e in [Place::Format, Place::ExtFormat].iter().flat_map(|p| p.all(root)) {
                each_id(&mut e.clone(), &|id| {
                    ids.borrow_mut().0.insert(id.to_string());
                    id.to_string()
                });
            }
        }
        for (place, mut copy) in arriving {
            let first = place.area(&copy).first().map_or(String::new(), |r| r.start.to_string());
            each_id(&mut copy, &|was| {
                let (taken, new) = &mut *ids.borrow_mut();
                let made = |n: usize| comments::id_from(&format!("{was} {who} {sheet} {first} {n}"));
                new.entry(was.to_string())
                    .or_insert_with(|| {
                        let id = (0..).map(made).find(|id| !taken.contains(id)).unwrap_or_default();
                        taken.insert(id.clone());
                        id
                    })
                    .clone()
            });
            let real = self.real_origin(place.alone(&[copy]));
            rules.push(rule(place, Vec::new(), real.get().map_or(Vec::new(), |r| place.all(r).into_iter().cloned().collect())));
        }
        if put.iter().any(|p| p.0 == Place::Comment) {
            let people = self.doc.package.as_ref().map(comments::people).unwrap_or_default();
            let lists = self.sheets().iter().filter_map(|s| s.origin.get()).flat_map(|root| Place::Comment.all(root));
            let mut ids: HashSet<String> =
                lists.flat_map(|c| std::iter::once(c).chain(comments::posts(c))).filter_map(|e| e.attr("id").map(str::to_string)).collect();
            for (_, on, e) in put.iter().filter(|p| p.0 == Place::Comment).take(MAX) {
                // Merged cells have one, on the first.
                let at = on[0].start;
                if merges.iter().any(|m| m.contains(at) && m.start != at) {
                    continue;
                }
                // The same for everyone, so that two people pasting the same there at once make one.
                let mut new_id = |was: &str| {
                    let made = |n: usize| comments::id_from(&format!("{was} {sheet} {at} {n}"));
                    let id = (0..).map(made).find(|id| !ids.contains(id)).unwrap_or_default();
                    ids.insert(id.clone());
                    id
                };
                let copy = comments::copied(e, at, &|id| people.contains_key(id), &mut new_id);
                rules.push(rule(Place::Comment, Vec::new(), vec![copy]));
                came += 1;
            }
        }
        for (_, on, e) in put.iter().filter(|p| p.0 == Place::Link).take(MAX) {
            rules.push(rule(Place::Link, Vec::new(), vec![on_cells(Place::Link, &plain(e), on)]));
            came += 1;
        }
        if rules.is_empty() {
            return came == put.len();
        }
        let before = self.sel;
        let step = self.followed(&[], &rules);
        self.changed(Some(sheet));
        self.record(vec![step], before);
        came == put.len()
    }

    /// Takes away what cut cells left where they were, once they were pasted in another workbook.
    pub fn cut_went(&mut self, id: &str) {
        let Some(cut) = self.pending_cut.take_if(|cut| cut.id == id) else { return };
        if let Some(sheet) = self.sheets().iter().position(|s| s.name == cut.sheet) {
            self.carry(sheet, &[cut.source], &PLACES, &[]);
        }
    }
}

#[cfg(test)]
#[path = "carried_tests.rs"]
mod tests;
