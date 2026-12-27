//! What goes with copied cells besides what they hold and their formats: their links, comments and notes.
//! As in Excel, those take the place of the ones where the cells go, also when the copied cells have none.

use std::collections::HashSet;

use office_core::formats::xlsx::{comments, links::TARGET};
use office_core::model::{CellRef, Range};
use office_core::xml::{ns, parse_element, Element};

use super::commands::overlaps;
use super::follow::{minus, within, Place, RuleMove};
use super::SheetsView;

/// How many comments or links one paste makes.
const MAX: usize = 5_000;

/// The links or comments of some cells, or whatever else they have there.
type Carried = Vec<(Place, Range, Element)>;

/// Reads what [`SheetsView::carried`] wrote, which came by way of the clipboard.
pub(super) fn read(carried: &[String]) -> Carried {
    let one = |xml: &String| {
        let e = parse_element(xml).ok()?;
        let place = if e.local == *"hyperlink" { Place::Link } else { Place::Comment };
        Some((place, *place.area(&e).first()?, e))
    };
    carried.iter().filter_map(one).collect()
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

impl SheetsView {
    /// The links and comments of the cells of `range`, but for the rows in `out`, where they are once those
    /// are closed up.
    pub(super) fn carried(&self, sheet: usize, range: Range, out: &HashSet<u32>, closed: &dyn Fn(u32) -> u32) -> Vec<String> {
        let Some(root) = self.sheets().get(sheet).and_then(|s| s.origin.get()) else { return Vec::new() };
        let mut carried = Vec::new();
        for place in [Place::Link, Place::Comment] {
            for e in place.all(root) {
                // One whose address the file doesn't have.
                if place == Place::Link && e.attr_ns(ns::R, "id").is_some() {
                    continue;
                }
                let Some(on) = place.area(e).first().and_then(|r| within(r, range)) else { continue };
                let mut rows = (on.start.row..=on.end.row).filter(|r| !out.contains(r));
                let Some(first) = rows.next() else { continue };
                let last = rows.next_back().unwrap_or(first);
                let at = Range { start: CellRef::new(closed(first), on.start.col), end: CellRef::new(closed(last), on.end.col) };
                let e = if place == Place::Link { &plain(e) } else { e };
                carried.push(place.covering(e, &[at], &str::to_string).to_xml_string());
            }
        }
        carried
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

    /// Takes the links, and with `all` the comments, off the cells of `parts`, and puts copies of others on
    /// cells there: each with where it goes. Gives whether all of those are there now.
    pub(super) fn carry(&mut self, sheet: usize, parts: &[Range], all: bool, put: &[(Place, Range, &Element)]) -> bool {
        let Some(s) = self.sheets().get(sheet) else { return false };
        let mut came = 0;
        let merges = s.merges.clone();
        let rule = |place: Place, from: Vec<Element>, to: Vec<Element>| RuleMove { sheet, place, at: None, from, to, set: false };
        let mut rules = Vec::new();
        for place in [Place::Link, Place::Comment].into_iter().take(if all { 2 } else { 1 }) {
            for e in s.origin.get().map_or(Vec::new(), |root| place.all(root)) {
                let area = place.area(e);
                if !area.iter().any(|r| parts.iter().any(|p| overlaps(r, p))) {
                    continue;
                }
                let left = minus(&area, parts);
                rules.push(rule(place, vec![e.clone()], left.chunks(1).map(|r| place.covering(e, r, &str::to_string)).collect()));
            }
        }
        if put.iter().any(|p| p.0 == Place::Comment) {
            let people = self.doc.package.as_ref().map(comments::people).unwrap_or_default();
            let lists = self.sheets().iter().filter_map(|s| s.origin.get()).flat_map(|root| Place::Comment.all(root));
            let mut ids: HashSet<String> =
                lists.flat_map(|c| std::iter::once(c).chain(comments::posts(c))).filter_map(|e| e.attr("id").map(str::to_string)).collect();
            for (_, on, e) in put.iter().filter(|p| p.0 == Place::Comment).take(MAX) {
                // Merged cells have one, on the first.
                let at = on.start;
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
            rules.push(rule(Place::Link, Vec::new(), vec![Place::Link.covering(&plain(e), &[*on], &str::to_string)]));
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
            self.carry(sheet, &[cut.source], true, &[]);
        }
    }
}

#[cfg(test)]
#[path = "carried_tests.rs"]
mod tests;
