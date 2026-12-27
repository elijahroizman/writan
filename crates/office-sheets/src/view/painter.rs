//! The format painter: how a range's cells look, and others made to look like them, as Excel has it.
//! All of a cell's format goes along, with merged cells and conditional formatting, and the size of
//! whole columns and rows. What's in the cells doesn't.

use std::collections::{BTreeMap, BTreeSet};

use office_core::formats::xlsx::comments::id_of;
use office_core::model::{CellRef, Kind, Range};
use office_core::xml::{ns, Element, Node};
use office_engine::painter::read;
use serde::{Deserialize, Serialize};

use super::commands::{all_cells, any_formula_node, overlaps, sheets_named, FormatPatch, MAX_TILED};
use super::follow::{apart, minus, shifted, within, Place, RuleMove};
use super::lines::style_at;
use super::{CStep, SheetSel, SheetsView};
use crate::styles::Dxf;
use crate::CellFormat;

const X14: &str = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";

/// A copied format, as the page keeps it.
#[derive(Serialize, Deserialize)]
struct Look {
    rows: u32,
    cols: u32,
    formats: Vec<CellFormat>,
    /// Each cell's place in `formats`, a row at a time.
    cells: Vec<usize>,
    /// Whole columns (`true`) or rows were copied: the format of each, where its cells in use end.
    lines: Option<(bool, Vec<usize>)>,
    /// How wide those columns are, or how high the rows, in pixels. `None` for one that's not set.
    #[serde(default)]
    sizes: Vec<Option<f64>>,
    /// The merged cells in the block, from its first cell. `None` leaves merged cells as they are.
    merges: Option<Vec<Range>>,
    rules: Vec<LookRule>,
}

/// Conditional formatting on the block.
#[derive(Serialize, Deserialize)]
struct LookRule {
    place: Place,
    /// Its markup, on the cells it was copied from.
    xml: String,
    /// Those cells, from the block's first.
    area: Vec<Range>,
    /// The formats its rules name, by the index they have where they're from.
    formats: Vec<(usize, Dxf)>,
    /// The other half of a data bar, from the 2010 extension.
    twin: Option<String>,
}

/// Rules that look at all the cells they're on, so cells painted later are on their own.
const TOGETHER: [&str; 7] = ["colorScale", "dataBar", "iconSet", "top10", "aboveAverage", "duplicateValues", "uniqueValues"];

fn moved(r: &Range, rows: i64, cols: i64) -> Range {
    let by = |c: CellRef| {
        let at = |v: u32, by: i64, max: u32| (i64::from(v) + by).clamp(0, i64::from(max) - 1) as u32;
        CellRef::new(at(c.row, rows, crate::MAX_ROWS), at(c.col, cols, crate::MAX_COLS))
    };
    Range { start: by(r.start), end: by(r.end) }
}

fn cf_rules(e: &mut Element) -> impl Iterator<Item = &mut Element> {
    e.elements_mut().filter(|r| r.local == "cfRule")
}

fn priority(r: &Element) -> i64 {
    r.attr("priority").and_then(|p| p.parse().ok()).unwrap_or(i64::MAX)
}

/// Where a block's part `r` comes when the block repeats all over `on`: one range where that has no gaps.
fn repeated(r: &Range, (rows, cols): (u32, u32), on: Range) -> Vec<Range> {
    let spans = |from: u32, to: u32, block: u32, start: u32, end: u32| -> Vec<(u32, u32)> {
        if from == 0 && to + 1 >= block {
            return vec![(start, end)];
        }
        (start..=end)
            .step_by(block as usize)
            .map(|at| (at.saturating_add(from), at.saturating_add(to).min(end)))
            .filter(|s| s.0 <= end)
            .collect()
    };
    let down = spans(r.start.row, r.end.row, rows, on.start.row, on.end.row);
    let across = spans(r.start.col, r.end.col, cols, on.start.col, on.end.col);
    let range = |(r0, r1): (u32, u32), (c0, c1): (u32, u32)| Range { start: CellRef::new(r0, c0), end: CellRef::new(r1, c1) };
    // A part of a small block, over and over in a big selection, stops somewhere.
    down.iter().flat_map(|d| across.iter().map(|a| range(*d, *a))).take(10_000).collect()
}

/// Which of a block's cells goes on `c`, where the block repeats from `start`.
fn look_at(c: CellRef, start: CellRef, rows: u32, cols: u32) -> usize {
    (((c.row - start.row) % rows) * cols + (c.col - start.col) % cols) as usize
}

impl SheetsView {
    /// [`SheetsView::copy_format`], once its code is here.
    pub(super) fn read_look(&mut self, sheet: usize, range: Range, exact: bool) -> Option<String> {
        if self.kind == Kind::Csv || self.sheets().get(sheet).is_none() {
            return None;
        }
        let whole = self.whole_lines(sheet, range).filter(|_| !exact);
        let range = if exact || whole.is_some() { range } else { self.over_merged(sheet, range) };
        let sizes = match whole {
            Some(true) => {
                let unit = crate::widths::CharWidth::of(&self.doc);
                let last = range.end.col.min(range.start.col + 999);
                (range.start.col..=last).map(|c| crate::column_width(&self.doc, sheet, c).map(|w| unit.px(w))).collect()
            }
            Some(false) => {
                let last = range.end.row.min(range.start.row + 999);
                (range.start.row..=last).map(|r| crate::row_height(&self.doc, sheet, r).map(|h| h * 96.0 / 72.0)).collect()
            }
            None => Vec::new(),
        };
        let mut used = if exact { range } else { self.in_use(sheet, range) };
        // A copy of more than this takes the first of them.
        used.end.col = used.end.col.min(used.start.col + 999);
        used.end.row = used.end.row.min(used.start.row + (MAX_TILED / u64::from(used.cols())) as u32 - 1);
        let s = self.sheets().get(sheet)?;
        let mut styles: Vec<u32> = Vec::new();
        let mut place = |style: u32| {
            styles.iter().position(|&s| s == style).unwrap_or_else(|| {
                styles.push(style);
                styles.len() - 1
            })
        };
        let cells = all_cells(used, MAX_TILED as usize).into_iter().map(|at| place(style_at(s, at))).collect();
        let lines = whole.map(|cols| {
            let past = |i: u32| if cols { CellRef::new(crate::MAX_ROWS - 1, i) } else { CellRef::new(i, crate::MAX_COLS - 1) };
            let of = if cols { used.start.col..=used.end.col } else { used.start.row..=used.end.row };
            (cols, of.map(|i| place(style_at(s, past(i)))).collect())
        });
        let book = crate::excel(&self.doc);
        let formats = styles.iter().map(|&s| book.map(|x| x.styles.format(s)).unwrap_or_default()).collect();
        // On whole columns and rows, what's said about them goes on past the cells in use.
        let mut block = used;
        match whole {
            Some(true) => block.end.row = crate::MAX_ROWS - 1,
            Some(false) => block.end.col = crate::MAX_COLS - 1,
            None => {}
        }
        let (rows, cols) = (-i64::from(block.start.row), -i64::from(block.start.col));
        let inside = |m: &&Range| within(m, block) == Some(**m);
        let merges = (!exact || block.start != block.end).then(|| s.merges.iter().filter(inside).map(|m| moved(m, rows, cols)).collect());
        let rules = self.copy_rules(sheet, block);
        serde_json::to_string(&Look { rows: used.rows(), cols: used.cols(), formats, cells, lines, sizes, merges, rules }).ok()
    }

    /// The conditional formatting on `block`.
    fn copy_rules(&self, sheet: usize, block: Range) -> Vec<LookRule> {
        let Some(root) = self.sheets().get(sheet).and_then(|s| s.origin.get()) else { return Vec::new() };
        let ext = Place::ExtFormat.all(root);
        let twin_of = |e: &Element| {
            let id = e.descendant(X14, "id")?.text();
            ext.iter().find(|t| t.elements().any(|r| r.attr("id") == Some(id.as_str())))
        };
        let own = Place::Format.all(root);
        let twins: Vec<*const Element> = own.iter().filter_map(|e| twin_of(e)).map(|t| *t as *const Element).collect();
        let lone = ext.iter().filter(|e| !twins.contains(&(**e as *const Element)));
        let all = own.iter().map(|e| (Place::Format, *e)).chain(lone.map(|e| (Place::ExtFormat, *e)));
        all.filter_map(|(place, e)| {
            let area = place.area(e);
            let on: Vec<Range> = area.iter().filter_map(|r| within(r, block)).collect();
            if on.is_empty() {
                return None;
            }
            let by = apart(&area, &on);
            let xml = |place: Place, e: &Element| place.covering(e, &on, &|f| shifted(f, by)).to_xml_string();
            let ids = e.elements().filter_map(|r| r.attr("dxfId")?.parse::<usize>().ok());
            let formats = ids.filter_map(|i| Some((i, crate::excel(&self.doc)?.styles.dxf(i)?.clone()))).collect();
            let twin = (place == Place::Format).then(|| twin_of(e)).flatten().map(|t| xml(Place::ExtFormat, t));
            let area = on.iter().map(|r| moved(r, -i64::from(block.start.row), -i64::from(block.start.col))).collect();
            Some(LookRule { place, xml: xml(place, e), area, formats, twin })
        })
        .collect()
    }

    /// Puts what was copied beside the cells' formats on `on`, where the block goes over and over: its merged
    /// cells, its conditional formatting, and the size of its columns or rows.
    fn paint_rest(&mut self, sheet: usize, on: Range, block: (u32, u32), look: &Look) {
        let hidden = self.filtered_out(sheet, on.start.row..=on.end.row);
        let rows = super::filter::visible_runs(on, &hidden).into_iter();
        let shown: Vec<Range> =
            rows.map(|(a, b)| Range { start: CellRef::new(a, on.start.col), end: CellRef::new(b, on.end.col) }).collect();
        if let Some((cols, lines)) = &look.lines {
            let first = if *cols { on.start.col } else { on.start.row };
            let count = if *cols { on.cols() } else { on.rows() };
            for i in (0..count.min(10_000)).filter(|_| look.sizes.len() == lines.len()) {
                let size = look.sizes[i as usize % lines.len()];
                if *cols {
                    self.set_column_width(sheet, first + i, size);
                } else if !hidden.contains(&(first + i)) && (size.is_some() || self.has_height(sheet, first + i)) {
                    self.set_row_height(sheet, first + i, size);
                }
            }
        }
        if let Some(merges) = &look.merges {
            // A table can't have any.
            let tables: Vec<Range> = self.tables(sheet).iter().filter_map(|t| Range::parse(&t.range)).collect();
            let fits = |m: &Range| shown.iter().any(|s| within(m, *s) == Some(*m)) && !tables.iter().any(|t| overlaps(t, m));
            let one = |m: &Range| (m.end.row - m.start.row, m.end.col - m.start.col);
            let new = merges.iter().flat_map(|m| {
                let part =
                    |at: u32, block: u32, start: u32, end: u32| (start..=end).step_by(block as usize).map(move |s| s.saturating_add(at));
                let down = part(m.start.row, block.0, on.start.row, on.end.row);
                let size = one(m);
                down.flat_map(move |r| part(m.start.col, block.1, on.start.col, on.end.col).map(move |c| (r, c))).map(move |(r, c)| Range {
                    start: CellRef::new(r, c),
                    end: CellRef::new(r.saturating_add(size.0), c.saturating_add(size.1)),
                })
            });
            let new: Vec<Range> = new.filter(fits).collect();
            let before = self.sheets()[sheet].merges.clone();
            let key = |m: &Range| (m.start.row, m.start.col, m.end.row, m.end.col);
            let (was, is): (BTreeSet<_>, BTreeSet<_>) = (before.iter().map(key).collect(), new.iter().map(key).collect());
            let stays = |m: &&Range| is.contains(&key(m)) || !shown.iter().any(|s| overlaps(s, m));
            let mut after: Vec<Range> = before.iter().filter(stays).copied().collect();
            after.extend(new.into_iter().filter(|m| !was.contains(&key(m))));
            if after != before {
                let sel = self.sel;
                self.sheets_mut()[sheet].merges = after.clone();
                self.changed(Some(sheet));
                self.record_step(CStep::Merges { sheet, before, after }, sel);
            }
        }
        self.paint_rules(sheet, on, &shown, block, &look.rules);
    }

    /// Whether a row says how high it is. One that doesn't needn't be made to say so.
    fn has_height(&self, sheet: usize, row: u32) -> bool {
        let rows = self.sheets().get(sheet).map_or(&[][..], |s| &s.rows);
        let own = rows.binary_search_by_key(&row, |r| r.index).ok().and_then(|i| rows[i].origin.get());
        own.is_some_and(|o| o.attr("ht").is_some())
    }

    /// Takes the conditional formatting there off `shown`, and puts the copied on. A rule about each cell by
    /// itself that's on the sheet already goes on those cells too, rather than being there twice.
    fn paint_rules(&mut self, sheet: usize, on: Range, shown: &[Range], block: (u32, u32), rules: &[LookRule]) {
        struct There {
            place: Place,
            was: Element,
            area: Vec<Range>,
            now: Vec<Range>,
        }
        let empty = Element::new(ns::X, "worksheet");
        let root = self.sheets().get(sheet).and_then(|s| s.origin.get()).unwrap_or(&empty);
        let mut there: Vec<There> = Vec::new();
        for place in [Place::Format, Place::ExtFormat] {
            there.extend(place.all(root).into_iter().map(|e| {
                let area = place.area(e);
                There { place, was: e.clone(), now: minus(&area, shown), area }
            }));
        }
        let mut last =
            there.iter().flat_map(|t| t.was.elements().filter(|r| r.local == "cfRule")).map(priority).filter(|p| *p < i64::MAX).max();
        // In the order they count.
        let mut fresh: BTreeMap<(i64, usize), (Place, Element, Option<Element>)> = BTreeMap::new();
        for (i, rule) in rules.iter().enumerate() {
            let Some(mut e) = read(&rule.xml) else { continue };
            let area: Vec<Range> = rule
                .area
                .iter()
                .flat_map(|r| repeated(r, block, on))
                .flat_map(|r| shown.iter().filter_map(move |s| within(&r, *s)))
                .collect();
            // The rules about a sheet that isn't here stay behind, and their other halves with them.
            let mut left: Vec<String> = Vec::new();
            e.children.retain(|n| match n {
                Node::Element(r) if r.local == "cfRule" && self.names_no_sheet(r) => {
                    left.extend(r.descendant(X14, "id").map(Element::text));
                    false
                }
                _ => true,
            });
            if area.is_empty() || cf_rules(&mut e).next().is_none() {
                continue;
            }
            for r in cf_rules(&mut e) {
                let Some(id) = r.attr("dxfId").and_then(|v| v.parse::<usize>().ok()) else { continue };
                let Some((_, format)) = rule.formats.iter().find(|f| f.0 == id) else { continue };
                let styles = &mut crate::excel_mut(&mut self.doc).styles;
                if styles.dxf(id) != Some(format) {
                    r.set_attr("", "dxfId", styles.add_dxf(format).to_string());
                }
            }
            // From the block's first cell on the sheet it was copied from, to where that is now.
            let from = rule.place.area(&e);
            let put = |place: Place, e: &Element, area: &[Range]| {
                let by = apart(&from, area);
                place.covering(e, area, &|f| shifted(f, by))
            };
            let plain = |e: &Element| {
                let mut e = e.clone();
                cf_rules(&mut e).for_each(|r| _ = r.remove_attr("", "priority"));
                e
            };
            let alone = rule.twin.is_none() && !e.elements().any(|r| r.attr("type").is_some_and(|t| TOGETHER.contains(&t)));
            if alone {
                let first = &area[..1];
                let new = plain(&put(rule.place, &e, first));
                // Its first cell, which references count from, stays the top left of all of them.
                let after = |t: &There| {
                    let at = t.now.first().map(|r| r.start);
                    at.is_none_or(|at| t.now.iter().chain(&area).all(|r| r.start.row >= at.row && r.start.col >= at.col))
                };
                let same = there.iter_mut().filter(|t| after(t)).find(|t| {
                    let by = apart(&t.area, first);
                    t.place == rule.place && plain(&t.place.covering(&t.was, first, &|f| shifted(f, by))).same_content(&new)
                });
                if let Some(t) = same {
                    t.now.extend(area);
                    continue;
                }
            }
            let mut new = put(rule.place, &e, &area);
            let mut twin = rule.twin.as_deref().and_then(read).map(|t| put(Place::ExtFormat, &t, &area));
            // The two halves of a data bar go by an id of their own.
            let mut ids: Vec<String> = Vec::new();
            for r in cf_rules(&mut new) {
                let Some(id) = r.elements_mut().flat_map(Element::elements_mut).flat_map(Element::elements_mut).find(|e| e.is(X14, "id"))
                else {
                    continue;
                };
                let (was, now) = (id.text(), id_of(&format!("{}{:?}{}", id.text(), area, last.unwrap_or(0) + i as i64)));
                id.children = vec![Node::Text(now.clone())];
                for t in twin.iter_mut().flat_map(cf_rules).filter(|t| t.attr("id") == Some(was.as_str())) {
                    t.set_attr("", "id", &now);
                }
                ids.push(now);
            }
            twin = twin.and_then(|mut t| {
                t.children.retain(|n| !matches!(n, Node::Element(r) if left.iter().any(|id| r.attr("id") == Some(id))));
                // One with no other half, which was beside it.
                for (k, r) in cf_rules(&mut t).enumerate().filter(|(_, r)| !ids.iter().any(|id| r.attr("id") == Some(id))) {
                    r.set_attr("", "id", id_of(&format!("{:?}{:?}{}", r.attr("id"), area, k)));
                }
                let any = cf_rules(&mut t).next().is_some();
                any.then_some(t)
            });
            for r in cf_rules(&mut new).filter(|_| rule.place == Place::ExtFormat) {
                r.set_attr("", "id", id_of(&format!("{:?}{:?}{}", r.attr("id"), area, last.unwrap_or(0) + i as i64)));
            }
            let counts = new.elements().map(priority).min().unwrap_or(i64::MAX);
            fresh.insert((counts, i), (rule.place, new, twin));
        }
        let mut moves: Vec<RuleMove> = Vec::new();
        let mut change =
            |place, from: Vec<Element>, to: Vec<Element>| moves.push(RuleMove { sheet, place, at: None, from, to, set: false });
        for t in there.into_iter().filter(|t| t.now != t.area) {
            let by = apart(&t.area, &t.now);
            let now = (!t.now.is_empty()).then(|| t.place.covering(&t.was, &t.now, &|f| shifted(f, by)));
            change(t.place, vec![t.was], now.into_iter().collect());
        }
        for (place, mut new, twin) in fresh.into_values() {
            for r in cf_rules(&mut new).filter(|r| r.attr("priority").is_some()) {
                last = Some(last.unwrap_or(0) + 1);
                r.set_attr("", "priority", last.unwrap_or(1).to_string());
            }
            change(place, Vec::new(), vec![new]);
            if let Some(twin) = twin {
                change(Place::ExtFormat, Vec::new(), vec![twin]);
            }
        }
        if !moves.is_empty() {
            let sel = self.sel;
            let step = self.followed(&[], &moves);
            self.changed(Some(sheet));
            self.record_step(step, sel);
        }
    }

    /// Whether a copied rule is about a sheet this workbook doesn't have.
    fn names_no_sheet(&self, rule: &Element) -> bool {
        let gone = |f: &str| sheets_named(f).iter().any(|name| !self.sheets().iter().any(|s| s.name.eq_ignore_ascii_case(name)));
        any_formula_node(rule, &gone, |e| matches!(e.local.as_str(), "formula" | "f"))
    }

    /// [`SheetsView::paint_format`], once its code is here.
    pub(super) fn give_look(&mut self, sheet: usize, at: Range, look: &str, exact: bool) -> bool {
        let Ok(look) = serde_json::from_str::<Look>(look) else { return false };
        let size = u64::from(look.rows) * u64::from(look.cols);
        let known = |i: &usize| *i < look.formats.len();
        let lines = look.lines.as_ref().map_or(&[][..], |(_, l)| &l[..]);
        if self.kind == Kind::Csv
            || self.sheets().get(sheet).is_none()
            || look.cells.is_empty()
            || look.cells.len() as u64 != size
            || !look.cells.iter().chain(lines).all(known)
        {
            return false;
        }
        let mut on_lines = self.whole_lines(sheet, at).filter(|_| !exact);
        if let (Some((cols, _)), Some(there)) = (&look.lines, on_lines) {
            // Rows don't go on columns, or the other way round. All of the sheet is both.
            let g = self.grid(sheet);
            let all = at.start == CellRef::new(0, 0) && at.end.row + 1 >= g.rows && at.end.col + 1 >= g.cols;
            if *cols != there && !all {
                return false;
            }
            on_lines = Some(*cols);
        }
        let at = if exact || on_lines.is_some() { at } else { self.over_merged(sheet, at) };
        let whole = |i: usize| FormatPatch { whole: Some(Box::new(look.formats[i].clone())), ..Default::default() };
        let first = look.cells[0];
        let block = (look.rows, look.cols);
        let has_merges = look.merges.as_ref().is_some_and(|m| !m.is_empty());
        if !has_merges && look.cells.iter().chain(lines).all(|&i| i == first) && (look.lines.is_none() || on_lines.is_some()) {
            // A block that looks the same all over goes on as much as a block does.
            let at = if look.lines.is_none() && at.start == at.end { self.reaching(at, look.rows, look.cols) } else { at };
            let block = match &look.lines {
                Some((true, lines)) => (crate::MAX_ROWS, lines.len() as u32),
                Some((false, lines)) => (lines.len() as u32, crate::MAX_COLS),
                None => block,
            };
            // The grid ends before the sheet does.
            let mut on = at;
            match on_lines {
                Some(true) => on.end.row = crate::MAX_ROWS - 1,
                Some(false) => on.end.col = crate::MAX_COLS - 1,
                None => {}
            }
            self.begin_group();
            self.paint_all(sheet, at, &whole(first), exact);
            self.paint_rest(sheet, on, block, &look);
            if !exact && on_lines.is_none() {
                self.select_painted(sheet, on);
            }
            self.end_group();
            return true;
        }
        let mut at = at;
        self.begin_group();
        if let Some((cols, lines)) = &look.lines {
            // Whole columns go on whole columns, from the one picked.
            let g = self.grid(sheet);
            let n = lines.len() as u32;
            if *cols {
                at = Range { start: CellRef::new(0, at.start.col), end: CellRef::new(g.rows - 1, at.end.col.min(g.cols - 1)) };
            } else {
                at = Range { start: CellRef::new(at.start.row, 0), end: CellRef::new(at.end.row.min(g.rows - 1), g.cols - 1) };
            }
            let picked = if *cols { at.cols() } else { at.rows() };
            let count = if picked.is_multiple_of(n) { picked } else { n };
            let mut all = at;
            if *cols {
                (all.end.row, all.end.col) = (crate::MAX_ROWS - 1, (at.start.col + count - 1).min(crate::MAX_COLS - 1));
            } else {
                (all.end.row, all.end.col) = ((at.start.row + count - 1).min(crate::MAX_ROWS - 1), crate::MAX_COLS - 1);
            }
            self.paint_rest(sheet, all, if *cols { (crate::MAX_ROWS, n) } else { (n, crate::MAX_COLS) }, &look);
            for i in 0..count {
                let mut line = at;
                if *cols {
                    (line.start.col, line.end.col) = (at.start.col + i, at.start.col + i);
                } else {
                    (line.start.row, line.end.row) = (at.start.row + i, at.start.row + i);
                }
                if line.end.row < crate::MAX_ROWS && line.end.col < crate::MAX_COLS {
                    self.paint_all(sheet, line, &whole(lines[(i % n) as usize]), exact);
                }
            }
            // What was copied of their cells goes on once down (or across).
            if *cols {
                at.end.row = look.rows - 1;
                at.end.col = at.start.col + count - 1;
            } else {
                at.end.col = look.cols - 1;
                at.end.row = at.start.row + count - 1;
            }
        } else if !exact {
            at = self.in_use(sheet, at);
        }
        let times = |cells: u32, block: u32| if cells.is_multiple_of(block) { cells / block } else { 1 };
        let (down, across) = (times(at.rows(), look.rows), times(at.cols(), look.cols));
        let (down, across) = if u64::from(down) * u64::from(across) * size <= MAX_TILED { (down, across) } else { (1, 1) };
        let on = self.reaching(at, down * look.rows, across * look.cols);
        let mut cells = self.visible(sheet, on, all_cells(on, MAX_TILED as usize));
        let index = |c: &CellRef| look_at(*c, on.start, look.rows, look.cols);
        // A plain cell stays out of the file where there's none.
        let plain: Vec<bool> = {
            let own = crate::excel(&self.doc).map(|x| x.styles.format(0)).unwrap_or_default();
            look.formats.iter().map(|f| *f == own).collect()
        };
        if let Some(s) = self.sheets().get(sheet) {
            cells.retain(|c| !plain[look.cells[index(c)]] || s.cell(*c).is_some() || style_at(s, *c) != 0);
        }
        let patches: Vec<FormatPatch> = (0..look.formats.len()).map(whole).collect();
        let mut by_format: Vec<Vec<CellRef>> = vec![Vec::new(); patches.len()];
        for c in cells {
            by_format[look.cells[index(&c)]].push(c);
        }
        for (cells, patch) in by_format.into_iter().zip(&patches) {
            if !cells.is_empty() {
                self.format_cells(sheet, on, cells, patch);
            }
        }
        if look.lines.is_none() {
            self.paint_rest(sheet, on, block, &look);
        }
        if !exact && look.lines.is_none() {
            self.select_painted(sheet, on);
        }
        self.end_group();
        true
    }

    /// Selects what was painted, from its first cell, as Excel does.
    fn select_painted(&mut self, sheet: usize, on: Range) {
        if self.sel.range() != on {
            self.sel = SheetSel { sheet, anchor: (on.end.row, on.end.col), focus: (on.start.row, on.start.col) };
        }
    }

    /// Gives every cell of `at` one format, and whole columns or rows one of their own. `exact`: only the cells.
    fn paint_all(&mut self, sheet: usize, at: Range, patch: &FormatPatch, exact: bool) {
        if !exact && self.whole_lines(sheet, at).is_some() && self.filtered_out(sheet, at.start.row..=at.end.row).is_empty() {
            return self.format(sheet, at, patch);
        }
        let at = if exact { at } else { self.in_use(sheet, at) };
        let cells = self.visible(sheet, at, all_cells(at, MAX_TILED as usize));
        self.format_cells(sheet, at, cells, patch);
    }

    /// `range` with all of the merged cells it touches: a click on some selects only the first.
    fn over_merged(&self, sheet: usize, mut range: Range) -> Range {
        let Some(s) = self.sheets().get(sheet) else { return range };
        loop {
            let was = range;
            for m in s.merges.iter().filter(|m| overlaps(m, &was)) {
                range.start = CellRef::new(range.start.row.min(m.start.row), range.start.col.min(m.start.col));
                range.end = CellRef::new(range.end.row.max(m.end.row), range.end.col.max(m.end.col));
            }
            if range == was {
                return range;
            }
        }
    }

    /// `rows` by `cols` cells from the first of `at`, as far as the sheet can go.
    fn reaching(&self, at: Range, rows: u32, cols: u32) -> Range {
        let end = CellRef::new(
            at.start.row.saturating_add(rows - 1).min(crate::MAX_ROWS - 1),
            at.start.col.saturating_add(cols - 1).min(crate::MAX_COLS - 1),
        );
        Range { start: at.start, end }
    }
}
