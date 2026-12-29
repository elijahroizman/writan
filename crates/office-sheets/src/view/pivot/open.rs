//! A pivot table open for changing: its cache, and every table made from that, since they share its
//! fields. Committing writes what changed as one step to undo.

use std::collections::{HashMap, HashSet};

use office_core::formats::common::rel_attr;
use office_core::model::{make_ref, parse_ref, CellRef, Chart, ChartKind, ChartSeries, Origin, Range, Value};
use office_core::opc::names::rels_part;
use office_core::xml::{ns, Element, XmlDoc};

use super::arrange::{self, by_name, Layout, Words};
use super::cache::{Cache, Item, Same};
use super::def::{Def, Entry};
use super::write::{self, Looks};
use crate::view::charts::{plotted, replace_series, ChartPatch, RefMove};
use crate::view::rules::put_part;
use crate::view::{CStep, SheetsView};
use crate::{MAX_COLS, MAX_ROWS};

/// One of the tables made from a cache.
pub struct Table {
    pub sheet: usize,
    pub part: String,
    pub def: Def,
    /// How it was: where, and what its cells looked like.
    was: Range,
    was_pages: Vec<CellRef>,
    was_merged: Vec<Range>,
    looks: Looks,
    pub words: Words,
    /// Whether it has to be written again.
    pub touched: bool,
    /// Where someone moved it.
    pub to: Option<(usize, CellRef)>,
}

impl Table {
    /// The cells its page fields have.
    pub fn pages(&self) -> Vec<CellRef> {
        self.was_pages.clone()
    }
}

pub struct Open {
    pub cache: Cache,
    pub cache_part: String,
    pub tables: Vec<Table>,
    /// The one someone is changing.
    pub at: usize,
    pub cache_changed: bool,
    pub records_changed: bool,
    /// Steps already made, for parts besides these.
    pub steps: Vec<CStep>,
}

impl Open {
    pub fn table(&mut self) -> &mut Table {
        let at = self.at;
        &mut self.tables[at]
    }

    pub fn def(&mut self) -> &mut Def {
        &mut self.table().def
    }
}

/// The message for a change that would write over cells: the page asks, and tries again.
pub const OVER: &str = "There’s something in the cells the PivotTable needs.";

/// Where a table's values are, without its grand totals, and where the table starts.
#[derive(Debug, PartialEq)]
struct Body {
    start: CellRef,
    values: Range,
    /// Its columns of values, without subtotals.
    columns: Vec<u32>,
}

impl Body {
    fn of(def: &Def) -> Body {
        let number = |k: &str| {
            let l = def.root.child(ns::X, "location");
            l.and_then(|l| l.attr(k)).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0)
        };
        let start = def.range.start;
        let first = CellRef::new(start.row + number("firstDataRow"), start.col + number("firstDataCol"));
        let grand = |items: &str, axis: &[i64]| {
            write::read_side(def, items, axis).lines.iter().rev().take_while(|l| l.kind == arrange::Kind::Grand).count() as u32
        };
        let last = CellRef::new(
            def.range.end.row.saturating_sub(grand("rowItems", &def.rows)),
            def.range.end.col.saturating_sub(grand("colItems", &def.cols)),
        );
        let side = write::read_side(def, "colItems", &def.cols);
        let columns = side.lines.iter().zip(first.col..).filter(|(l, _)| l.kind == arrange::Kind::Item).map(|(_, col)| col).collect();
        Body { start, values: Range { start: first, end: CellRef::new(last.row.max(first.row), last.col.max(first.col)) }, columns }
    }

    /// What a chart of the table plots: a series for each column of values, by the labels of its rows.
    fn series(&self, sheet: &str) -> Vec<ChartSeries> {
        let cells = |a: (u32, u32), b: (u32, u32)| make_ref(sheet, Range { start: CellRef::new(a.0, a.1), end: CellRef::new(b.0, b.1) });
        let (first, last) = (self.values.start.row, self.values.end.row);
        let head = first.checked_sub(1).filter(|r| *r >= self.start.row);
        let one = |col: &u32| ChartSeries {
            name_ref: head.map(|r| cells((r, *col), (r, *col))),
            categories: (self.values.start.col > self.start.col).then(|| cells((first, self.start.col), (last, self.values.start.col - 1))),
            values: cells((first, *col), (last, *col)),
            ..Default::default()
        };
        self.columns.iter().map(one).collect()
    }

    /// Cells a chart plots, all of the table's rows of values or its labels, where those are in `now`.
    fn moved(&self, r: &Range, now: &Body) -> Option<Range> {
        let (was, is) = (&self.values, &now.values);
        let rows = if r.start.row == was.start.row && r.end.row == was.end.row {
            (is.start.row, is.end.row)
        } else if r.start.row >= self.start.row && r.end.row + 1 == was.start.row {
            let last = is.start.row.checked_sub(1).filter(|r| *r >= now.start.row)?;
            ((now.start.row + (r.start.row - self.start.row)).min(last), last)
        } else {
            return None;
        };
        let cols = if r.start.col >= was.start.col && r.end.col <= was.end.col {
            let to = |col: u32| Some(is.start.col + (col - was.start.col)).filter(|c| *c <= is.end.col);
            (to(r.start.col)?, to(r.end.col)?)
        } else if r.start.col == self.start.col && r.end.col + 1 == was.start.col {
            (now.start.col, is.start.col.checked_sub(1)?)
        } else {
            return None;
        };
        Some(Range { start: CellRef::new(rows.0, cols.0), end: CellRef::new(rows.1, cols.1) })
    }
}

impl SheetsView {
    /// A sheet's pivot tables: the part each is in.
    pub(in crate::view) fn pivot_parts(&self, sheet: usize) -> Vec<String> {
        let parts = || {
            let part = self.sheets().get(sheet)?.part.as_deref()?;
            self.doc.package.as_ref()?.related(part, "pivotTable").ok()
        };
        parts().unwrap_or_default().into_iter().map(|(_, p)| p).collect()
    }

    /// Opens the table called `name` on `sheet`, with all that share its cache.
    pub(super) fn open_pivot(&mut self, sheet: usize, name: &str) -> Result<Open, String> {
        let gone = "That PivotTable is gone";
        let pkg = self.doc.package.as_ref().ok_or(gone)?;
        let named = |part: &String| {
            let xml = pkg.xml_shared(part).ok()?;
            let own = office_core::formats::xlsx::unescape(xml.root.attr("name")?);
            (own.to_lowercase() == name.to_lowercase()).then(|| part.clone())
        };
        let part = self.pivot_parts(sheet).iter().find_map(named).ok_or(gone)?;
        let cache_of = |part: &str| pkg.related(part, "pivotCacheDefinition").ok()?.into_iter().next().map(|(_, p)| p);
        let cache_part = cache_of(&part).ok_or("That PivotTable has no data")?;
        let cache = Cache::read(pkg, &cache_part, crate::excel(&self.doc))?;
        if cache.is_olap() {
            return Err("This PivotTable comes from a data model or an OLAP cube, which only Excel can work out".into());
        }
        let mut found = Vec::new();
        for i in 0..self.sheets().len() {
            for p in self.pivot_parts(i) {
                if cache_of(&p).as_deref() == Some(&cache_part) {
                    let def = pkg.xml(&p).ok().and_then(|x| Def::read(x.root));
                    found.extend(def.map(|def| (i, p, def)));
                }
            }
        }
        let at = found.iter().position(|(_, p, _)| *p == part).ok_or(gone)?;
        let mut tables = Vec::new();
        for (sheet, part, def) in found {
            let OfficeParts { styles, sheets } = self.pivot_office();
            let s = &sheets[sheet];
            let words = Words::found(&cache, &def, s);
            let is = arrange::as_it_is(&cache, &def, &words);
            let looks = Looks::read(styles, s, &cache, &def, &is);
            let was_merged = if def.on("mergeItem", false) {
                s.merges.iter().filter(|m| def.range.contains(m.start) && def.range.contains(m.end)).copied().collect()
            } else {
                Vec::new()
            };
            tables.push(Table {
                sheet,
                part,
                was: def.range,
                was_pages: write::page_cells(&is, def.range.start),
                was_merged,
                looks,
                words,
                def,
                touched: false,
                to: None,
            });
        }
        Ok(Open { cache, cache_part, tables, at, cache_changed: false, records_changed: false, steps: Vec::new() })
    }

    fn pivot_office(&mut self) -> OfficeParts<'_> {
        crate::excel_mut(&mut self.doc);
        let doc = &mut self.doc;
        let office_core::model::Body::Workbook { sheets } = &doc.body else { panic!("a sheets view holds a workbook") };
        let excel = doc.extensions.get_mut::<crate::Excel>().expect("just made");
        OfficeParts { styles: &mut excel.styles, sheets }
    }

    /// Writes an open table, and the others the change touched, as one step to undo. `over` writes over
    /// cells that have something in them.
    pub(super) fn commit_pivot(&mut self, mut open: Open, over: bool) -> Result<(), String> {
        let mut done = Vec::new();
        for i in 0..open.tables.len() {
            if !open.tables[i].touched {
                continue;
            }
            let sliced = self.sliced_fields(&open.tables[i], &open.cache);
            let t = &mut open.tables[i];
            let l = arrange::arrange(&open.cache, &t.def, &sliced, &t.words)?;
            let (sheet, mut at) = t.to.unwrap_or((t.sheet, t.def.range.start));
            // Its page fields need room above it, with an empty row between.
            at.row = at.row.max(if l.page_size.0 > 0 { l.page_size.0 + 1 } else { 0 });
            if u64::from(at.row) + u64::from(l.height) > u64::from(MAX_ROWS) || u64::from(at.col) + u64::from(l.width) > u64::from(MAX_COLS)
            {
                return Err(arrange::TOO_BIG.into());
            }
            done.push((i, sheet, at, l));
        }
        for (i, sheet, at, l) in &done {
            self.has_room(&open, *i, *sheet, *at, l, &done, over)?;
        }
        let sel = self.sel;
        let mut steps = std::mem::take(&mut open.steps);
        let part_step = |v: &mut SheetsView, name: &str, after: Vec<u8>| -> Option<CStep> {
            let pkg = v.doc.package.as_mut()?;
            let before = if pkg.has(name) { pkg.part(name).ok()?.to_vec() } else { Vec::new() };
            if before == after {
                return None;
            }
            put_part(pkg, name, &after);
            Some(CStep::Part { name: name.to_string(), before, after })
        };
        if open.records_changed {
            let records = self.records_part(&mut open, &mut steps)?;
            steps.extend(part_step(self, &records, open.cache.write_records()));
        }
        if open.cache_changed || open.records_changed {
            open.cache.write_definition();
            let bytes = XmlDoc::new(open.cache.root.clone()).to_bytes();
            steps.extend(part_step(self, &open.cache_part, bytes));
        }
        // The cells that go come first, as a table can move over where another was.
        let mut cells: HashMap<usize, HashMap<CellRef, Option<(Value, u32)>>> = HashMap::new();
        for (i, ..) in &done {
            let t = &open.tables[*i];
            let own = cells.entry(t.sheet).or_default();
            own.extend(
                crate::view::commands::all_cells(t.was, usize::MAX).into_iter().chain(t.was_pages.iter().copied()).map(|at| (at, None)),
            );
        }
        let mut merges: HashMap<usize, (Vec<Range>, Vec<Range>)> = HashMap::new();
        let mut plotted = Vec::new();
        for (i, sheet, at, l) in &done {
            let t = &mut open.tables[*i];
            let put = write::cells(self.pivot_office().styles, &open.cache, &t.def, l, *at, &t.looks);
            // One that only has formatting that's the usual needs no cell.
            cells
                .entry(*sheet)
                .or_default()
                .extend(put.into_iter().map(|(at, v, style)| (at, (!v.is_empty() || style != 0).then_some((v, style)))));
            merges.entry(t.sheet).or_default().0.append(&mut t.was_merged.clone());
            merges.entry(*sheet).or_default().1.extend(
                l.merges
                    .iter()
                    .map(|m| Range { start: CellRef::new(at.row + m.0, at.col + m.1), end: CellRef::new(at.row + m.2, at.col + m.3) }),
            );
            let was = Body::of(&t.def);
            write::write_layout(&mut t.def, l, *at);
            t.def.reread();
            plotted.push((t.sheet, was, *sheet, Body::of(&t.def)));
            let bytes = XmlDoc::new(t.def.root.clone()).to_bytes();
            steps.extend(part_step(self, &t.part, bytes));
            steps.extend(self.sync_slicers(t, &open.cache));
            if *sheet != t.sheet {
                steps.extend(self.move_pivot_part(&t.part, t.sheet, *sheet)?);
            }
        }
        let mut sheets: Vec<usize> = cells.keys().copied().collect();
        sheets.sort_unstable();
        for sheet in sheets {
            let mut own = cells.remove(&sheet).unwrap_or_default();
            let mut at: Vec<CellRef> = own.keys().copied().collect();
            at.sort_unstable();
            let step = self.cell_changes(sheet, &at, |v, at| {
                let s = &mut v.sheets_mut()[sheet];
                match own.remove(&at).flatten() {
                    None => crate::view::commands::put_cell(s, at, None),
                    Some((value, style)) => {
                        let cell = s.cell_mut(at);
                        (cell.value, cell.formula, cell.style) = (value, None, (style != 0).then_some(style));
                        cell.origin = Origin::default();
                    }
                }
            });
            steps.extend(step);
        }
        for (sheet, (gone, new)) in merges {
            let before = self.sheets()[sheet].merges.clone();
            let mut after: Vec<Range> = before.iter().filter(|m| !gone.contains(m)).copied().collect();
            after.extend(new);
            if after != before {
                self.sheets_mut()[sheet].merges = after.clone();
                steps.push(CStep::Merges { sheet, before, after });
            }
        }
        for (from, was, to, now) in plotted.into_iter().filter(|(from, was, to, now)| (from, was) != (to, now)) {
            steps.extend(self.charts_follow(from, &was, to, &now));
        }
        if steps.is_empty() {
            return Ok(());
        }
        self.changed(None);
        self.record(steps, sel);
        Ok(())
    }

    /// Has the charts of a table (PivotCharts) go on plotting it: its rows, and a series for each of its columns.
    fn charts_follow(&mut self, from: usize, was: &Body, to: usize, now: &Body) -> Vec<CStep> {
        let (old, new) = (self.sheets()[from].name.clone(), self.sheets()[to].name.clone());
        let cell = |sheet: &str, at: CellRef| make_ref(sheet, Range { start: at, end: at });
        let (own, own_now) = (cell(&old, was.start), cell(&new, now.start));
        let moved = |f: &str| {
            let (sheet, r) = parse_ref(f)?;
            let r = was.moved(&r, now).filter(|_| sheet.eq_ignore_ascii_case(&old))?;
            Some(make_ref(&new, r)).filter(|to| to != f)
        };
        let plots = |c: &Chart| c.pivot.as_deref().and_then(parse_ref) == parse_ref(&own);
        let mut steps = Vec::new();
        for (sheet, s) in self.sheets().iter().enumerate().filter(|(_, s)| s.charts.iter().any(plots)) {
            let before = s.charts.clone();
            let again = |c: &Chart| c.series.len() != now.columns.len() || was.columns.len() != now.columns.len();
            if before.iter().any(|c| plots(c) && again(c)) {
                let mut after = before.clone();
                for c in after.iter_mut().filter(|c| plots(c)) {
                    replace_series(c, now.series(&new));
                    c.pivot = Some(own_now.clone());
                }
                steps.push(CStep::Charts { sheet, before, after });
                continue;
            }
            let refs = before.iter().enumerate().filter(|(_, c)| plots(c)).flat_map(|(chart, c)| {
                let last = c.refs().count() - 1;
                c.refs().enumerate().map(move |(place, f)| (chart, place, f, place == last)).collect::<Vec<_>>()
            });
            let to = |f: &str, pivot: bool| if pivot { (own != own_now).then(|| own_now.clone()) } else { moved(f) };
            let moves: Vec<RefMove> = refs
                .filter_map(|(chart, place, f, pivot)| Some(RefMove { chart, place, from: f.to_string(), to: to(f, pivot)? }))
                .collect();
            if !moves.is_empty() {
                steps.push(CStep::ChartRefs { sheet, moves });
            }
        }
        for step in &steps {
            self.apply(step, false);
        }
        steps
    }

    /// Makes a chart of a pivot table, beside it: its place among the sheet's charts.
    pub(super) fn chart_pivot(
        &mut self,
        sheet: usize,
        name: &str,
        kind: ChartKind,
        combine: bool,
        id: Option<String>,
    ) -> Result<usize, String> {
        self.editable_rules()?;
        if matches!(kind, ChartKind::Scatter | ChartKind::Bubble | ChartKind::Stock) {
            return Err("That kind of chart can’t plot a PivotTable. Pick another type.".into());
        }
        let open = self.open_pivot(sheet, name)?;
        let body = Body::of(open.def_at());
        let own = self.sheets()[sheet].name.clone();
        let series = body.series(&own);
        if open.def_at().values.is_empty() || series.is_empty() {
            return Err("Put a value in the PivotTable first, to plot".into());
        }
        let right = CellRef::new(body.start.row, open.def_at().range.end.col + 1);
        let start = Range { start: body.start, end: body.start };
        let chart = Chart {
            title: if series.len() > 1 { None } else { open.def_at().values.first().map(|v| v.name.clone()) },
            // Also for one series, as in Excel, since the table can get more.
            legend: Some(office_core::model::LegendPosition::Right),
            series,
            pivot: Some(make_ref(&own, start)),
            id,
            ..Default::default()
        };
        let how = ChartPatch { kind: (!combine).then_some(kind), combine, ..Default::default() };
        let chart = plotted(chart, &how).ok_or("That kind of chart needs two or more columns of values")?;
        Ok(self.put_chart_at(sheet, chart, right))
    }

    /// Has the charts of a table call it by its new name, those that were read from a file.
    pub(super) fn charts_renamed(&mut self, sheet: usize, at: CellRef, name: &str) {
        let own = make_ref(&self.sheets()[sheet].name, Range { start: at, end: at });
        let of = |c: &Chart| c.source.as_ref().filter(|_| c.pivot.as_ref() == Some(&own)).map(|s| s.part.clone());
        let parts: Vec<String> = self.sheets().iter().flat_map(|s| s.charts.iter().filter_map(of)).collect();
        for part in parts {
            self.edit_part(&part, |root| {
                let named = root.child_mut(ns::C, "pivotSource").and_then(|p| p.child_mut(ns::C, "name"));
                if let Some(e) = named {
                    let text = e.text();
                    let book = text.rsplit_once('!').map_or("", |t| t.0);
                    e.children = vec![office_core::xml::Node::Text(format!("{book}!{name}"))];
                }
            });
        }
    }

    /// Whether a table can go where it's going.
    #[allow(clippy::too_many_arguments)]
    fn has_room(
        &self,
        open: &Open,
        i: usize,
        sheet: usize,
        at: CellRef,
        l: &Layout,
        done: &[(usize, usize, CellRef, Layout)],
        over: bool,
    ) -> Result<(), String> {
        // The table, and the filters over it.
        let areas = |at: CellRef, l: &Layout| {
            let own = Range { start: at, end: CellRef::new(at.row + l.height - 1, at.col + l.width - 1) };
            let pages = write::page_cells(l, at);
            let bounds = |r: Range, c: &CellRef| Range {
                start: CellRef::new(r.start.row.min(c.row), r.start.col.min(c.col)),
                end: CellRef::new(r.end.row.max(c.row), r.end.col.max(c.col)),
            };
            let over = pages.first().map(|c| pages.iter().fold(Range { start: *c, end: *c }, bounds));
            std::iter::once(own).chain(over).collect::<Vec<Range>>()
        };
        let all = areas(at, l);
        let new = all[0];
        let overlaps = |r: &Range| all.iter().any(|own| crate::view::commands::overlaps(r, own));
        let another = |name: &str| Err(format!("It would overlap another PivotTable, {name}. Move one of them first."));
        for (j, on, at, l) in done.iter().filter(|d| d.0 != i) {
            if *on == sheet && areas(*at, l).iter().any(overlaps) {
                return another(&open.tables[*j].def.name);
            }
        }
        let pkg = self.doc.package.as_ref();
        for part in self.pivot_parts(sheet) {
            if done.iter().any(|d| open.tables[d.0].part == part) {
                continue;
            }
            let Some(xml) = pkg.and_then(|p| p.xml_shared(&part).ok()) else { continue };
            if crate::pivots::areas(&xml.root).iter().any(overlaps) {
                return another(xml.root.attr("name").unwrap_or_default());
            }
        }
        for table in self.tables(sheet) {
            if Range::parse(&table.range).is_some_and(|r| overlaps(&r)) {
                return Err(format!("It would overlap the table {}", table.name));
            }
        }
        if over {
            return Ok(());
        }
        // The cells the tables have now are theirs to give up.
        let theirs = |c: CellRef| {
            done.iter().any(|d| {
                let t = &open.tables[d.0];
                t.sheet == sheet && (t.was.contains(c) || t.was_pages.contains(&c))
            })
        };
        let s = &self.sheets()[sheet];
        let pages: HashSet<CellRef> = write::page_cells(l, at).into_iter().collect();
        let first = pages.iter().map(|c| c.row).min().unwrap_or(new.start.row).min(new.start.row);
        let from = s.rows.partition_point(|r| r.index < first);
        for row in s.rows[from..].iter().take_while(|r| r.index <= new.end.row) {
            for c in row.cells.iter().filter(|c| !c.value.is_empty()) {
                let at = CellRef::new(row.index, c.col);
                if (new.contains(at) || pages.contains(&at)) && !theirs(at) {
                    return Err(OVER.into());
                }
            }
        }
        Ok(())
    }

    /// The part a cache's records are in, made if there's none.
    fn records_part(&mut self, open: &mut Open, steps: &mut Vec<CStep>) -> Result<String, String> {
        let pkg = self.doc.package.as_mut().ok_or("That PivotTable is gone")?;
        if let Some((_, part)) = pkg.related(&open.cache_part, "pivotCacheRecords").ok().and_then(|r| r.into_iter().next()) {
            return Ok(part);
        }
        let part = pkg.unused_name("xl/pivotCache/pivotCacheRecords{}.xml");
        let (id, step) = relate(pkg, &open.cache_part, "pivotCacheRecords", &part)?;
        steps.push(step);
        open.cache.root.declare(Some("r"), ns::R);
        open.cache.root.set_attr(ns::R, "id", id);
        // The file has them from now on.
        open.cache.root.remove_attr("", "saveData");
        open.cache_changed = true;
        Ok(part)
    }

    /// Moves a table's part from one sheet's to another's.
    fn move_pivot_part(&mut self, part: &str, from: usize, to: usize) -> Result<Vec<CStep>, String> {
        let mut steps = Vec::new();
        let there = self.sheet_part(to, &mut steps)?;
        let here = self.sheets()[from].part.clone().ok_or("That sheet is gone")?;
        let pkg = self.doc.package.as_mut().ok_or("That PivotTable is gone")?;
        let bytes = |pkg: &office_core::opc::Package, name: &str| pkg.part(name).map(<[u8]>::to_vec).unwrap_or_default();
        let (name, before) = (rels_part(&here), bytes(pkg, &rels_part(&here)));
        let mut rels = pkg.rels(&here).map_err(|e| e.to_string())?;
        let id = pkg.related(&here, "pivotTable").ok().and_then(|r| r.into_iter().find(|(_, p)| p == part)).map(|(r, _)| r.id.clone());
        if let Some(id) = id {
            rels.remove(&id);
        }
        pkg.put_rels(&here, &rels);
        steps.push(CStep::Part { before, after: bytes(pkg, &name), name });
        steps.push(relate(pkg, &there, "pivotTable", part)?.1);
        Ok(steps)
    }

    /// The part a sheet is in. One made in Writan has none until something needs to relate to it.
    pub(in crate::view) fn sheet_part(&mut self, sheet: usize, steps: &mut Vec<CStep>) -> Result<String, String> {
        let before = self.sheets().get(sheet).ok_or("That sheet is gone")?.clone();
        let pkg = self.doc.package.as_mut().ok_or("This workbook can’t hold PivotTables")?;
        if let Some(part) = before.part.clone().filter(|p| pkg.has(p)) {
            return Ok(part);
        }
        let part = pkg.unused_name("xl/worksheets/sheet{}.xml");
        let bytes = XmlDoc::new(crate::view::rules::new_worksheet()).to_bytes();
        put_part(pkg, &part, &bytes);
        steps.push(CStep::Part { name: part.clone(), before: Vec::new(), after: bytes });
        self.sheets_mut()[sheet].part = Some(part.clone());
        let after = self.sheets()[sheet].clone();
        steps.push(CStep::Sheet { sheet, before: Box::new(before), after: Box::new(after), shift: None, moved: Some(Vec::new()) });
        Ok(part)
    }

    /// The slicers' and timelines' own parts that pick from a table: each part, and which of the cache's
    /// fields it's for.
    fn slicers_of(&self, t: &Table, cache: &Cache) -> Vec<(String, usize)> {
        let Some(pkg) = &self.doc.package else { return Vec::new() };
        let Ok(main) = pkg.main_part() else { return Vec::new() };
        let mut out = Vec::new();
        for kind in ["slicerCache", "timelineCache"] {
            for (_, part) in pkg.related(&main, kind).unwrap_or_default() {
                let Ok(xml) = pkg.xml_shared(&part) else { continue };
                if !self.sliced_tables(&xml.root).iter().any(|(sheet, name)| *sheet == t.sheet && *name == t.def.name) {
                    continue;
                }
                let of = xml.root.attr("sourceName").map(office_core::formats::xlsx::unescape);
                if let Some(field) = of.and_then(|n| cache.fields.iter().position(|f| f.name == n)) {
                    out.push((part, field));
                }
            }
        }
        out
    }

    pub(super) fn sliced_fields(&self, t: &Table, cache: &Cache) -> Vec<usize> {
        self.slicers_of(t, cache).into_iter().map(|s| s.1).collect()
    }

    /// Has the slicers of a table show what it's filtered to now.
    pub(super) fn sync_slicers(&mut self, t: &Table, cache: &Cache) -> Vec<CStep> {
        let mut steps = Vec::new();
        for (part, field) in self.slicers_of(t, cache) {
            let Some(pkg) = &mut self.doc.package else { break };
            let Ok(mut xml) = pkg.xml(&part) else { continue };
            let was = xml.root.clone();
            if let Some(state) = xml.root.elements_mut().find(|e| e.local == "state") {
                sync_timeline(state, &t.def, field, cache);
            }
            let picks: HashMap<u32, (bool, bool)> = t.def.picks(field).into_iter().map(|(at, on, data)| (at, (on, data))).collect();
            let mut order: Vec<u32> = picks.keys().copied().collect();
            order.sort_by(|a, b| by_name(cache, field, *a, *b));
            if let Some(tabular) = find_mut(&mut xml.root, "tabular") {
                if tabular.attr("sortOrder") == Some("descending") {
                    order.reverse();
                }
                let items = tabular.elements().find(|e| e.local == "items").cloned().unwrap_or_else(|| {
                    let mut e = Element::new("", "items");
                    (e.ns, e.prefix) = (tabular.ns.clone(), tabular.prefix.clone());
                    e
                });
                let same = |i: &Element| i.attr("x").and_then(|v| v.parse().ok()).unwrap_or(0u32);
                let mut now = Element { children: Vec::new(), ..items.clone() };
                for at in order {
                    let (picked, data) = picks[&at];
                    let mut i = items.elements().find(|i| same(i) == at).cloned().unwrap_or_else(|| {
                        let mut i = Element::new("", "i");
                        (i.ns, i.prefix) = (items.ns.clone(), items.prefix.clone());
                        i.set_attr("", "x", at.to_string());
                        i
                    });
                    office_core::formats::dml::set_opt(&mut i, "s", picked.then(|| "1".into()));
                    office_core::formats::dml::set_opt(&mut i, "nd", (!data).then(|| "1".into()));
                    now.push(i);
                }
                now.set_attr("", "count", now.elements().count().to_string());
                tabular.children.retain(|n| !matches!(n, office_core::xml::Node::Element(e) if e.local == "items"));
                if now.elements().next().is_some() {
                    tabular.children.insert(0, office_core::xml::Node::Element(now));
                }
            }
            if xml.root == was {
                continue;
            }
            let Ok(before) = pkg.part(&part).map(<[u8]>::to_vec) else { continue };
            let after = xml.to_bytes();
            put_part(pkg, &part, &after);
            steps.push(CStep::Part { name: part, before, after });
        }
        steps
    }

    /// The workbook's name for a cache's part.
    pub(super) fn pivot_cache_ids(&self) -> Vec<(String, String)> {
        let list = || {
            let pkg = self.doc.package.as_ref()?;
            let main = pkg.main_part().ok()?;
            let rels = pkg.rels(&main).ok()?;
            let caches = self.doc.origin.get()?.child(ns::X, "pivotCaches")?;
            let one = |c: &Element| Some((c.attr("cacheId")?.to_string(), pkg.target(&main, rels.get(rel_attr(c, "id")?)?)?));
            Some(caches.elements().filter_map(one).collect())
        };
        list().unwrap_or_default()
    }
}

/// Relates one part to another: the relationship's id, and the step that made it.
pub fn relate(pkg: &mut office_core::opc::Package, from: &str, kind: &str, to: &str) -> Result<(String, CStep), String> {
    let name = rels_part(from);
    let before = pkg.part(&name).map(<[u8]>::to_vec).unwrap_or_default();
    let id = pkg.relate(from, kind, to).map_err(|e| e.to_string())?;
    let after = pkg.part(&name).map(<[u8]>::to_vec).unwrap_or_default();
    Ok((id, CStep::Part { name, before, after }))
}

struct OfficeParts<'a> {
    styles: &'a mut crate::styles::StyleSheet,
    sheets: &'a [office_core::model::Sheet],
}

fn find_mut<'a>(e: &'a mut Element, local: &str) -> Option<&'a mut Element> {
    e.elements_mut().find_map(|e| if e.local == local { Some(e) } else { find_mut(e, local) })
}

/// One entry of a field's new list, and where it was in the old one.
pub type Moved = (Option<u32>, Entry);

/// A field's own entries, each where it is, without its subtotals'.
pub fn entries_of(def: &Def, field: usize) -> Vec<Moved> {
    let all = def.fields[field].entries.iter().enumerate();
    all.filter(|(_, e)| **e != Entry::Total).map(|(i, e)| (Some(i as u32), e.clone())).collect()
}

/// Makes a field's list say what the cache has: values that are new, gone, or in another place. `was` is
/// what the cache listed when the table was last written, if that changed places.
pub fn sync_entries(cache: &Cache, def: &mut Def, field: usize, was: Option<&[Item]>) {
    let listed = cache.listed(field).to_vec();
    let group = cache.fields.get(field).and_then(|f| f.group.as_ref()).filter(|g| !g.items.is_empty());
    let spans = group.is_some_and(|g| g.discrete().is_none());
    let mut entries = entries_of(def, field);
    if let Some(was) = was.filter(|w| *w != listed) {
        let places: HashMap<Same, u32> = listed.iter().enumerate().map(|(i, v)| (v.same(), i as u32)).collect();
        entries.retain_mut(|(_, e)| {
            let Entry::Value { at, .. } = e else { return false };
            let now = match was.get(*at as usize) {
                // What's before and after a span's ends.
                Some(_) if spans && *at == 0 => Some(0),
                Some(_) if spans && *at as usize + 1 == was.len() => Some(listed.len() as u32 - 1),
                Some(v) => places.get(&v.same()).copied(),
                None => None,
            };
            now.is_some_and(|now| {
                *at = now;
                true
            })
        });
    }
    let used = cache.used(field);
    let own = def.root.child(ns::X, "pivotFields").and_then(|l| l.elements().nth(field));
    let takes_new = own.is_some_and(|f| super::def::on(f, "includeNewItemsInFilter", false));
    let hidden = def.fields[field].hides() && !takes_new;
    let place = |e: &Entry| if let Entry::Value { at, .. } = e { *at } else { u32::MAX };
    let there: HashSet<u32> = entries.iter().map(|(_, e)| place(e)).collect();
    let made = cache.fields.get(field).map(|f| f.calculated.clone()).unwrap_or_default();
    let is_used = |at: u32| group.is_some() || made.contains(&at) || used.get(at as usize).copied().unwrap_or(false);
    let mut new: Vec<u32> = (0..listed.len() as u32).filter(|i| !there.contains(i) && is_used(*i)).collect();
    // Someone's own order stays, with what's new after it. A list that's all new is in order.
    if there.is_empty() {
        new.sort_by(|a, b| by_name(cache, field, *a, *b));
    }
    entries.extend(new.into_iter().map(|at| {
        (None, Entry::Value { at, hidden, folded: false, missing: false, calculated: group.is_none() && made.contains(&at), name: None })
    }));
    for (_, e) in &mut entries {
        if let Entry::Value { at, missing, .. } = e {
            *missing = !is_used(*at);
        }
    }
    if let Some(sort) = &def.fields[field].sort {
        sort_entries(cache, field, sort.down && sort.by.is_none(), &mut entries);
    }
    put_entries(def, field, entries);
}

/// Puts a field's items in order by name.
pub fn sort_entries(cache: &Cache, field: usize, down: bool, entries: &mut [Moved]) {
    let place = |e: &Moved| if let Entry::Value { at, .. } = e.1 { at } else { u32::MAX };
    let blank = |at: u32| cache.listed(field).get(at as usize) == Some(&Item::Blank);
    entries.sort_by(|a, b| {
        let (a, b) = (place(a), place(b));
        let order = by_name(cache, field, a, b);
        // Blank goes last either way.
        if down && !blank(a) && !blank(b) {
            order.reverse()
        } else {
            order
        }
    });
}

/// Gives a field another list, and has what refers to its items by their places follow them.
pub fn put_entries(def: &mut Def, field: usize, new: Vec<Moved>) {
    let count = def.fields[field].entries.len();
    let mut moved: Vec<Option<u32>> = vec![None; count];
    for (now, (was, _)) in new.iter().enumerate() {
        if let Some(was) = was {
            moved[*was as usize] = Some(now as u32);
        }
    }
    let own = def.fields[field].entries.iter().filter(|e| **e != Entry::Total).count();
    let stays = moved[..own].iter().enumerate().all(|(i, m)| *m == Some(i as u32));
    def.fields[field].entries = new.into_iter().map(|e| e.1).collect();
    if !stays {
        let to = |i: u32| moved.get(i as usize).copied().flatten();
        write::follow_items(&mut def.root, field, &to);
        for p in def.pages.iter_mut().filter(|p| p.field == field) {
            p.item = p.item.and_then(to);
        }
        write::write_axes(def);
    }
    write::write_entries(def, field);
    def.reread();
}

/// Has a timeline say what its field is filtered to, and span the dates there are.
fn sync_timeline(state: &mut Element, def: &Def, field: usize, cache: &Cache) {
    use crate::view::slicers::iso;
    let day = |n: f64| crate::dates::from_serial(n, cache.system);
    let text = |d: crate::dates::DateTime| format!("{}T00:00:00", iso(d));
    let filter = def.filters.iter().find(|f| f.field == field);
    let picked = filter.filter(|f| f.kind == "dateBetween").and_then(|f| Some((day(f.first.parse().ok()?)?, day(f.second.parse().ok()?)?)));
    let like = |local: &str, (a, b): (crate::dates::DateTime, crate::dates::DateTime)| {
        let mut e = Element::new("", local);
        e.set_attr("", "startDate", text(a));
        e.set_attr("", "endDate", text(b));
        e
    };
    let (ns, prefix) = (state.ns.clone(), state.prefix.clone());
    let own = |mut e: Element| {
        (e.ns, e.prefix) = (ns.clone(), prefix.clone());
        office_core::xml::Node::Element(e)
    };
    let is = |n: &office_core::xml::Node, local: &str| matches!(n, office_core::xml::Node::Element(e) if e.local == local);
    state.children.retain(|n| !is(n, "selection"));
    if let Some(picked) = picked {
        state.children.insert(0, own(like("selection", picked)));
    }
    state.set_attr("", "filterType", filter.map_or("unknown", |f| f.kind.as_str()));
    let dates = (0..cache.records).filter_map(|r| cache.value(field, r).number());
    let (min, max) = dates.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), n| (a.min(n), b.max(n)));
    if let (Some(a), Some(b)) = (day(min).filter(|_| min.is_finite()), day(max).filter(|_| max.is_finite())) {
        let bounds = like("bounds", (crate::dates::DateTime::date(a.year, 1, 1), crate::dates::DateTime::date(b.year + 1, 1, 1)));
        let at = state.children.iter().position(|n| is(n, "bounds"));
        state.children.retain(|n| !is(n, "bounds"));
        state.children.insert(at.unwrap_or(state.children.len()).min(state.children.len()), own(bounds));
    }
}
