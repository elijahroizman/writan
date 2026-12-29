//! Links on cells: to a web page or an email address, another file, or a place in the workbook.
//!
//! A link is in its sheet's markup, with its address (`office_core::formats::xlsx::links`). As in Excel, making
//! one makes its text blue and underlined, and a place it goes to doesn't move with rows or columns.

use office_core::formats::xlsx::links::TARGET;
use office_core::model::{CellRef, Kind, Range, Value};
use office_core::xml::{ns, Element};
use serde::Serialize;

use super::commands::{existing_cells, overlaps};
use super::follow::{minus, Place, RuleMove};
use super::{CStep, FormatPatch, SheetsView};
use crate::eval::{self, V};
use crate::formula::{self, Expr, Reference};
use crate::tables::Table;

/// The color of a link's text, as Office's theme has it.
const COLOR: &str = "0563C1";

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LinkView {
    /// A web, email or file address, or `#` and a place in the workbook.
    pub address: String,
    /// What it says when the pointer rests on it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tip: Option<String>,
    /// It's the cell's HYPERLINK formula, which is changed there.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub formula: bool,
}

/// Whether a link's place is in the workbook, not in what it opens.
pub(super) fn in_workbook(link: &Element) -> bool {
    link.attr(TARGET).is_none() && link.attr_ns(ns::R, "id").is_none()
}

fn address(link: &Element) -> Option<String> {
    let place = link.attr("location").filter(|l| !l.is_empty());
    match (link.attr(TARGET), place) {
        (Some(to), Some(place)) => Some(format!("{to}#{}", place.trim_start_matches('#'))),
        (Some(to), None) => Some(to.to_string()),
        (None, Some(place)) if in_workbook(link) => Some(format!("#{}", place.trim_start_matches('#'))),
        _ => None,
    }
}

fn point_to(link: &mut Element, address: &str) {
    link.attrs.retain(|a| !(a.local == "id" || a.ns.is_none() && matches!(a.local.as_str(), TARGET | "location" | "display")));
    // A relationship can't have a space in it.
    let (to, place) = address.split_once('#').unwrap_or((address, ""));
    if !to.is_empty() {
        link.set_attr("", TARGET, to.replace(' ', "%20"));
    }
    if !place.is_empty() {
        link.set_attr("", "location", place);
    }
}

/// The way `HYPERLINK` says a place in a workbook, `[Book.xlsx]Sheet1!A1` or `'[Book.xlsx]My sheet'!A1`, as
/// a link does: `Book.xlsx#'My sheet'!A1`.
fn in_book(to: &str) -> Option<String> {
    let (quote, rest) = match to.strip_prefix("'[") {
        Some(rest) => ("'", rest),
        None => ("", to.strip_prefix('[')?),
    };
    let (book, place) = rest.split_once(']')?;
    Some(format!("{book}#{quote}{place}"))
}

/// The address of a cell's text that's a web or email address and nothing more, as Excel tells them.
fn typed_address(text: &str) -> Option<String> {
    let text = text.trim();
    if text.len() > 2_083 || text.contains(|c: char| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let after = |start: &str| text.get(..start.len()).filter(|s| s.eq_ignore_ascii_case(start)).map(|_| &text[start.len()..]);
    let named = |host: &str| host.starts_with(char::is_alphanumeric);
    if ["https://", "http://", "mailto:"].iter().any(|s| after(s).is_some_and(named)) {
        return Some(text.to_string());
    }
    if after("www.").is_some_and(|rest| named(rest) && rest.contains('.')) {
        return Some(format!("https://{text}"));
    }
    let (who, host) = text.split_once('@')?;
    let plain = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || ".-_+'&".contains(c));
    let parts = || host.split('.');
    let mail = plain(who) && plain(host) && parts().count() > 1 && parts().all(|p| !p.is_empty()) && !host.contains(['_', '+', '\'', '&']);
    mail.then(|| format!("mailto:{text}"))
}

/// Whether a link names a file from where its workbook is, not a whole address.
fn is_beside(target: &str) -> bool {
    let scheme = target.split([':', '/', '\\']).next().is_some_and(|s| target[s.len()..].starts_with(':'));
    !scheme && !target.is_empty() && !target.starts_with(['/', '\\'])
}

/// Whether any of what goes with copied cells is such a link.
pub(super) fn any_beside(carried: &[(Place, String)]) -> bool {
    let links = super::carried::read(carried);
    links.iter().any(|(place, _, e)| *place == Place::Link && e.attr(TARGET).is_some_and(is_beside))
}

/// Has copied links go on naming the same files in a workbook in another folder, or in none yet (`to`).
pub(super) fn bring_beside(carried: &mut [super::carried::Carried], from: &str, to: Option<&str>) {
    for (_, _, e) in carried.iter_mut().filter(|c| c.0 == Place::Link && Some(from) != to) {
        if let Some(now) = e.attr(TARGET).filter(|t| is_beside(t)).and_then(|t| from_folder(t, from, to)) {
            e.set_attr("", TARGET, now);
        }
    }
}

/// `target`, which counts from the folder `from`, as it's said from `to`, or in full where that can't be: from
/// nowhere, or another drive. `None` for a folder that's not on this computer's disks.
pub(super) fn from_folder(target: &str, from: &str, to: Option<&str>) -> Option<String> {
    // A drive has a letter. A server's folder has the server's name there.
    let drive = |part: &str| part.len() == 2 && part.ends_with(':') && part.starts_with(|c: char| c.is_ascii_alphabetic());
    let folder = |path: &str| -> Option<Vec<String>> {
        let mut parts = path.split(['/', '\\']);
        let first = parts.next()?;
        if !(first.is_empty() && !path.starts_with("\\\\") && !path.starts_with("//") || drive(first)) {
            return None;
        }
        let said = |p: &str| p.replace('%', "%25").replace(' ', "%20").replace('#', "%23").replace('?', "%3F");
        Some(std::iter::once(first.to_uppercase()).chain(parts.filter(|p| !p.is_empty()).map(said)).collect())
    };
    let mut file = folder(from)?;
    for part in target.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." if file.len() > 1 => _ = file.pop(),
            ".." => return None,
            part => file.push(part.to_string()),
        }
    }
    if let Some(to) = to {
        let to = folder(to)?;
        if to[0] == file[0] {
            // Windows takes either case.
            let same = |a: &str, b: &str| if to[0].is_empty() { a == b } else { a.eq_ignore_ascii_case(b) };
            let shared = file[..file.len() - 1].iter().zip(&to).take_while(|(a, b)| same(a, b)).count();
            let up = std::iter::repeat_n("..", to.len() - shared);
            return Some(up.chain(file[shared..].iter().map(String::as_str)).collect::<Vec<_>>().join("/"));
        }
    }
    Some(format!("file:///{}", file.join("/").trim_start_matches('/')))
}

/// The look of a cell with a link, or without one again.
fn look(linked: bool) -> FormatPatch {
    FormatPatch { color: Some(if linked { COLOR.into() } else { String::new() }), underline: Some(linked), ..Default::default() }
}

impl SheetsView {
    pub(super) fn link_els(&self, sheet: usize) -> impl Iterator<Item = (Range, &Element)> {
        let root = self.sheets().get(sheet).and_then(|s| s.origin.get());
        let list = root.and_then(|r| r.child(ns::X, "hyperlinks")).into_iter().flat_map(Element::elements);
        list.filter(|e| e.local == "hyperlink").filter_map(|e| Some((Range::parse(e.attr("ref")?)?, e)))
    }

    /// Whether the cells a change is about have just the links it gives them.
    pub(super) fn links_say(&self, change: &RuleMove) -> bool {
        let cells: Vec<Range> = change.from.iter().chain(&change.to).flat_map(|e| change.place.area(e)).collect();
        let there = self.link_els(change.sheet).filter(|(r, _)| cells.iter().any(|c| overlaps(r, c)));
        there.map(|(_, e)| e.to_xml_string()).eq(change.to.iter().map(Element::to_xml_string))
    }

    /// Where the cell at `at` links to.
    pub fn link_at(&self, sheet: usize, at: CellRef) -> Option<LinkView> {
        let own = |(_, e): (Range, &Element)| {
            Some(LinkView { address: address(e)?, tip: e.attr("tooltip").filter(|t| !t.is_empty()).map(str::to_string), formula: false })
        };
        let merged = self.sheets().get(sheet)?.merges.iter().find(|m| m.contains(at)).map_or(at, |m| m.start);
        self.link_els(sheet)
            .find(|(r, _)| r.contains(at) || r.contains(merged))
            .and_then(own)
            .or_else(|| self.linked_by_formula(sheet, merged))
    }

    /// A cell's HYPERLINK formula, with only its address: that's then what it comes to.
    fn hyperlink_formula(&self, sheet: usize, at: CellRef) -> Option<Expr> {
        let text = crate::formula(&self.doc, sheet, at)?;
        if !text.trim_start().get(..10).is_some_and(|t| t.eq_ignore_ascii_case("HYPERLINK(")) {
            return None;
        }
        let mut called = formula::parse(&text).ok()?;
        let Expr::Call(_, args) = &mut called else { return None };
        args.truncate(1);
        Some(called)
    }

    /// Where a cell's HYPERLINK formula goes.
    fn linked_by_formula(&self, sheet: usize, at: CellRef) -> Option<LinkView> {
        let called = self.hyperlink_formula(sheet, at)?;
        let mut book = crate::conditional::Stored::new(&self.doc, sheet, self.now);
        let tables = self.doc.package.as_ref().map(|pkg| Table::read(pkg, self.sheets()));
        book.formula = Some((at, tables.unwrap_or_default()));
        let to = match eval::eval(&called, &mut book) {
            V::Text(to) => to.trim().to_string(),
            _ => return None,
        };
        let to = in_book(&to).unwrap_or(to);
        (!to.is_empty() && !to.starts_with('[')).then_some(LinkView { address: to, tip: None, formula: true })
    }

    /// Where a place in the workbook is: cells, on `sheet` when it doesn't say, or what a name stands for.
    pub fn find_place(&self, sheet: usize, place: &str) -> Option<(usize, Range)> {
        super::on_demand::find_place(self, sheet, place)
    }

    pub(super) fn find_place_inner(&self, sheet: usize, place: &str) -> Option<(usize, Range)> {
        let named = |name: &str| self.sheets().iter().position(|s| s.name.eq_ignore_ascii_case(name));
        let cells = |r: &Reference, home: usize| {
            let on = r.sheet.as_deref().map_or(Some(home), named)?;
            let end = r.end.unwrap_or(r.start);
            // Whole columns don't say which rows, nor rows which columns.
            let rows = (r.start.row.unwrap_or(0), end.row.unwrap_or(crate::MAX_ROWS - 1));
            let cols = (r.start.col.unwrap_or(0), end.col.unwrap_or(crate::MAX_COLS - 1));
            let at = |row, col| CellRef::new(row, col);
            let range = Range { start: at(rows.0.min(rows.1), cols.0.min(cols.1)), end: at(rows.0.max(rows.1), cols.0.max(cols.1)) };
            (range.end.row < crate::MAX_ROWS && range.end.col < crate::MAX_COLS).then_some((on, range))
        };
        match &formula::parse(place.trim().trim_start_matches(['#', '='])).ok()? {
            Expr::Ref(r) => cells(r, sheet),
            Expr::Name(on, name) => {
                let home = on.as_deref().map_or(Some(sheet), named)?;
                let names = crate::names(&self.doc);
                match &formula::parse(&names[crate::name_on(&self.doc, home, name)?].formula).ok()? {
                    Expr::Ref(r) => cells(r, home),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Links those of `cells` that say a web or email address to it. A change of its own, so that undo
    /// takes only the links off. Kept synchronous in the primary module so plain-text pastes link on
    /// the first try without racing on-demand loading.
    pub fn link_typed(&mut self, sheet: usize, cells: &[CellRef]) {
        self.link_typed_inner(sheet, cells);
    }

    pub(super) fn link_typed_inner(&mut self, sheet: usize, cells: &[CellRef]) {
        const MOST: usize = 5_000;
        let Some(s) = self.sheets().get(sheet).filter(|_| self.kind != Kind::Csv) else { return };
        let mut new: std::collections::BTreeMap<CellRef, String> = Default::default();
        for &at in cells {
            if let (Value::Text(text), false) = (s.value(at), s.cell(at).is_some_and(crate::cell_has_formula)) {
                new.extend(typed_address(text).map(|to| (at, to)));
            }
        }
        // Nobody follows each link of a list that long, and they'd make the workbook slow.
        if new.is_empty() || new.len() > MOST {
            return;
        }
        let one = |at: CellRef| Range { start: at, end: at };
        let mut from = Vec::new();
        let mut to = Vec::new();
        for (r, e) in self.link_els(sheet) {
            let on: Vec<Range> = match r.start == r.end {
                true => new.get_key_value(&r.start).map(|(&at, _)| one(at)).into_iter().collect(),
                false => new.keys().filter(|&&at| r.contains(at)).map(|&at| one(at)).collect(),
            };
            if let [only] = on.as_slice() {
                if r == *only && address(e) == new.get(&r.start).cloned() {
                    new.remove(&r.start);
                    continue;
                }
            }
            if !on.is_empty() {
                to.extend(minus(&[r], &on).iter().map(|left| e.clone().with_attr("", "ref", left.to_string())));
                from.push(e.clone());
            }
        }
        if new.is_empty() {
            return;
        }
        for (at, address) in &new {
            let mut link = Element { prefix: None, ..Element::new(ns::X, "hyperlink") }.with_attr("", "ref", at.to_string());
            point_to(&mut link, address);
            to.push(link);
        }
        let before = self.sel;
        let cells: Vec<CellRef> = new.into_keys().collect();
        let mut steps: Vec<CStep> = self.format_steps(sheet, one(cells[0]), &cells, &look(true)).into_iter().collect();
        steps.push(self.followed(&[], &[RuleMove { sheet, place: Place::Link, at: None, from, to, set: true }]));
        self.changed(Some(sheet));
        self.record(steps, before);
    }

    /// What the link of a cell says when the pointer rests on it, or nothing of its own.
    pub fn set_link_tip(&mut self, sheet: usize, at: CellRef, tip: &str) {
        super::on_demand::set_link_tip(self, sheet, at, tip);
    }

    pub(super) fn set_link_tip_inner(&mut self, sheet: usize, at: CellRef, tip: &str) {
        let Some(was) = self.link_els(sheet).find(|(r, _)| r.contains(at)).map(|(_, e)| e.clone()) else { return };
        let mut now = was.clone();
        now.remove_attr("", "tooltip");
        // As long as Excel lets it be.
        let tip: String = tip.trim().chars().take(255).collect();
        if !tip.is_empty() {
            now.set_attr("", "tooltip", tip);
        }
        let before = self.sel;
        let step = self.followed(&[], &[RuleMove { sheet, place: Place::Link, at: None, from: vec![was], to: vec![now], set: true }]);
        self.changed(Some(sheet));
        self.record(vec![step], before);
    }

    /// Links the cells of `range` to `address`, as [`LinkView`] has it, or takes their links off.
    pub fn set_link(&mut self, sheet: usize, range: Range, address: Option<&str>) -> Result<(), String> {
        super::on_demand::set_link(self, sheet, range, address)
    }

    pub(super) fn set_link_inner(&mut self, sheet: usize, range: Range, address: Option<&str>) -> Result<(), String> {
        if self.kind == Kind::Csv {
            return Err("CSV files hold only cells. Save as an Excel workbook to add links.".into());
        }
        let Some(s) = self.sheets().get(sheet) else { return Err("That sheet is gone".into()) };
        let address = address.map(str::trim).filter(|a| !a.is_empty());
        if address == Some("#") {
            return Err("Say where in the workbook, like Sheet2!A1".into());
        }
        let whole = |r: Range| r.rows() == crate::MAX_ROWS || r.cols() == crate::MAX_COLS;
        if address.is_some() && (whole(range) || u64::from(range.rows()) * u64::from(range.cols()) > 20_000) {
            return Err("That’s too many cells to link at once".into());
        }
        // A merged cell's is on all of it.
        let range = s.merges.iter().find(|m| m.contains(range.start) && range.start == range.end).copied().unwrap_or(range);
        let there: Vec<(Range, Element)> = self.link_els(sheet).filter(|(r, _)| overlaps(r, &range)).map(|(r, e)| (r, e.clone())).collect();
        if address.is_some() || there.is_empty() {
            let own = |at: &CellRef| !there.iter().any(|(r, _)| r.contains(*at)) && self.hyperlink_formula(sheet, *at).is_some();
            if let Some(at) = existing_cells(Some(s), range).into_iter().find(own) {
                return Err(format!("{at}’s link is its HYPERLINK formula. Change it there."));
            }
        }
        let before = self.sel;
        let empty = s.value(range.start).is_empty() && !s.cell(range.start).is_some_and(crate::cell_has_formula);
        self.begin_group();
        let mut to: Vec<Element> = Vec::new();
        if let Some(address) = address {
            // Changing one keeps what else it says.
            let mut link = match there.as_slice() {
                [(r, e)] if *r == range => e.clone(),
                _ => Element { prefix: None, ..Element::new(ns::X, "hyperlink") }.with_attr("", "ref", range.to_string()),
            };
            point_to(&mut link, address);
            to.push(link);
            if empty {
                self.set_input(sheet, range.start, address.trim_start_matches('#').trim_start_matches("mailto:"));
            }
        }
        for (r, e) in &there {
            to.extend(minus(&[*r], &[range]).iter().map(|left| e.clone().with_attr("", "ref", left.to_string())));
        }
        let cells: Vec<CellRef> = if address.is_some() {
            super::commands::all_cells(range, 20_000)
        } else {
            // Only what looks like a link goes back to plain.
            let blue = |at: &CellRef| {
                let font = crate::format_of(&self.doc, sheet, *at).font;
                font.underline.is_some() && there.iter().any(|(r, _)| r.contains(*at))
            };
            existing_cells(self.sheets().get(sheet), range).into_iter().filter(blue).collect()
        };
        let mut steps: Vec<CStep> = self.format_steps(sheet, range, &cells, &look(address.is_some())).into_iter().collect();
        if !there.is_empty() || !to.is_empty() {
            let rule = RuleMove { sheet, place: Place::Link, at: None, from: there.into_iter().map(|t| t.1).collect(), to, set: true };
            steps.push(self.followed(&[], &[rule]));
        }
        if !steps.is_empty() {
            self.changed(Some(sheet));
            self.record(steps, before);
        }
        self.end_group();
        Ok(())
    }
}

#[cfg(test)]
#[path = "links_tests.rs"]
mod tests;
