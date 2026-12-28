//! Using slicers and timelines, and changing and removing them. What one picks is its table's filter, or the
//! filters of its pivot tables, so those say what's picked and its cache follows (`sync_slicers`).

use office_core::formats::xlsx::frames;
use office_core::model::{CellRef, ChartAnchor};
use office_core::opc::names::rels_part;
use office_core::opc::Package;
use office_core::xml::{ns, Element, Node, XmlDoc};
use serde::Deserialize;

use super::ask::Connected;
use super::{frames_of, within, Made, Picked};
use crate::tables;
use crate::view::rules::put_part;
use crate::view::{CStep, SheetsView};

pub const X14: &str = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";
pub const X15: &str = "http://schemas.microsoft.com/office/spreadsheetml/2010/11/main";
/// Where a slicer's cache says that it leaves out items without data.
const HIDES_EMPTY: &str = "{470722E0-AACD-4C17-9CDC-17EF765DBC7E}";

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub caption: Option<String>,
    pub header: Option<bool>,
    pub style: Option<String>,
    pub columns: Option<u32>,
    /// In pixels.
    pub row_height: Option<f64>,
    pub descending: Option<bool>,
    pub data_first: Option<bool>,
    pub hide_empty: Option<bool>,
    /// A timeline's periods: years, quarters, months or days, 0 to 3.
    pub level: Option<u32>,
    pub label: Option<bool>,
    pub level_label: Option<bool>,
    pub scrollbar: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "do")]
pub enum SliceOp {
    /// Shows only the items with these keys, or all of them.
    Pick {
        keys: Option<Vec<String>>,
    },
    /// Shows only the days from one to another, as `2026-08-01`, or all of them.
    Range {
        from: Option<String>,
        to: Option<String>,
    },
    Set {
        patch: Settings,
    },
    /// Moves it, or makes it another size, in pixels.
    Place {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    },
    /// Has it filter a pivot table of the same data too, or no longer.
    Connect {
        sheet: usize,
        pivot: String,
        on: bool,
    },
    Remove,
}

/// A slicer that keeps its size, and its box in pixels, before a change to the rows or columns under it.
pub struct Held {
    name: String,
    at: ChartAnchor,
    was: (f64, f64, f64, f64),
}

/// What a slicer picks from.
pub enum Source {
    Table { sheet: usize, part: String, name: String, column: u32 },
    Pivots,
    Olap,
}

/// The part of `kind` that `from` relates to by the id it uses for `to`.
fn relation(pkg: &Package, from: &str, kind: &str, to: &str) -> Option<String> {
    pkg.related(from, kind).ok()?.into_iter().find(|(_, p)| p == to).map(|(r, _)| r.id.clone())
}

/// Takes the entry with relationship `id` out of the lists in an element's extensions, and what's left empty.
fn drop_entry(root: &mut Element, id: &str) {
    let Some(exts) = root.child_mut(ns::X, "extLst") else { return };
    let is = |n: &Node| matches!(n, Node::Element(e) if e.attr_ns(ns::R, "id") == Some(id));
    let empty = |e: &Element| e.elements().next().is_none();
    for ext in exts.elements_mut() {
        let mut had = false;
        for list in ext.elements_mut() {
            let count = list.children.len();
            list.children.retain(|n| !is(n));
            had |= list.children.len() < count;
        }
        if had {
            ext.children.retain(|n| !matches!(n, Node::Element(e) if empty(e)));
            ext.local = if empty(ext) { "gone".into() } else { ext.local.clone() };
        }
    }
    exts.children.retain(|n| !matches!(n, Node::Element(e) if e.local == "gone"));
    if empty(exts) {
        root.remove_children(ns::X, "extLst");
    }
}

pub(super) fn child_named<'a>(el: &'a mut Element, local: &str) -> Option<&'a mut Element> {
    el.elements_mut().find_map(|e| if e.local == local { Some(e) } else { child_named(e, local) })
}

impl SheetsView {
    /// Changes a slicer or timeline. The sheets with pivot tables that did too.
    pub(super) fn change_slicer(&mut self, sheet: usize, name: &str, op: &SliceOp, over: bool) -> Result<Vec<usize>, String> {
        self.editable_rules()?;
        let gone = "That slicer is gone";
        let frame = self.sheets().get(sheet).and_then(|s| frames_of(s).into_iter().find(|f| f.name == name)).ok_or(gone)?;
        let made = Made::find(&self.doc, sheet, name, frame.holds == frames::Holds::Timeline).ok_or(gone)?;
        let mut touched = Vec::new();
        match op {
            SliceOp::Pick { keys } => touched = self.pick_in(&made, keys.as_deref(), over)?,
            SliceOp::Range { from, to } => {
                let days = Picked::Days(from.clone().zip(to.clone()));
                touched = self.slice_pivots(&made, &days, over)?;
                // It says so in the periods it was picked in.
                let level = made.view().attr("level").unwrap_or("2").to_string();
                self.edit_part(&made.view_part, |root| {
                    if let Some(view) = root.elements_mut().nth(made.at) {
                        view.set_attr("", "selectionLevel", level);
                    }
                });
            }
            SliceOp::Set { patch } => self.set_slicer(&made, patch),
            SliceOp::Place { x, y, w, h } => {
                if ![x, y, w, h].iter().all(|v| v.is_finite()) {
                    return Err("That isn’t a place on the sheet".into());
                }
                let grid = self.grid(sheet);
                let (x, y) = (x.max(0.0), y.max(0.0));
                let at = ChartAnchor { from: grid.point_at(x, y), to: Some(grid.point_at(x + w.max(40.0), y + h.max(40.0))), size: None };
                self.change_rules(sheet, |root| {
                    frames::set(root, name, Some(&frames::Frame { at, ..frame }));
                    Ok(())
                })?;
                self.slicers_held.retain(|h| h.name != name);
            }
            SliceOp::Connect { sheet, pivot, on } => touched = self.connect(&made, *sheet, pivot, *on, over)?,
            SliceOp::Remove => touched = self.remove_slicer(sheet, name, &made, over)?,
        }
        Ok(touched)
    }

    /// Notes where slicers are, for [`Self::settle_slicers`] after a change.
    pub(in crate::view) fn hold_slicers(&mut self) {
        self.slicers_held.clear();
        for sheet in 0..self.sheets().len() {
            let frames = frames_of(&self.sheets()[sheet]);
            for f in frames.into_iter().filter(|f| f.moves != frames::Moves::WithCells) {
                let was = self.grid(sheet).chart_rect(&f.at);
                self.slicers_held.push(Held { name: f.name, at: f.at, was });
            }
        }
    }

    /// Has slicers that don't go with the size of the cells under them keep their own, as when those are
    /// hidden by what one picks. One that isn't to move at all keeps its place too.
    pub(in crate::view) fn settle_slicers(&mut self) {
        let held = std::mem::take(&mut self.slicers_held);
        if held.is_empty() {
            return;
        }
        for sheet in 0..self.sheets().len() {
            for f in frames_of(&self.sheets()[sheet]) {
                let Some(h) = held.iter().find(|h| h.name == f.name) else { continue };
                let stays = f.moves == frames::Moves::Not;
                // Someone moved it in the change itself.
                if stays && h.at != f.at {
                    continue;
                }
                let grid = self.grid(sheet);
                let (x, y, w, h_now) = grid.chart_rect(&f.at);
                let (x0, y0) = if stays { (h.was.0, h.was.1) } else { (x, y) };
                let near = |a: f64, b: f64| (a - b).abs() < 0.51;
                if near(x, x0) && near(y, y0) && near(w, h.was.2) && near(h_now, h.was.3) {
                    continue;
                }
                let at = ChartAnchor { from: grid.point_at(x0, y0), to: Some(grid.point_at(x0 + h.was.2, y0 + h.was.3)), size: None };
                let name = f.name.clone();
                let _ = self.change_rules(sheet, |root| {
                    frames::set(root, &name, Some(&frames::Frame { at, ..f }));
                    Ok(())
                });
            }
        }
    }

    /// Changes a part's markup, as a step.
    pub(in crate::view) fn edit_part(&mut self, part: &str, f: impl FnOnce(&mut Element)) {
        let sel = self.sel;
        let Some(pkg) = self.doc.package.as_mut() else { return };
        let Ok(mut xml) = pkg.xml(part) else { return };
        let Ok(before) = pkg.part(part).map(<[u8]>::to_vec) else { return };
        let was = xml.root.clone();
        f(&mut xml.root);
        if xml.root == was {
            return;
        }
        let after = xml.to_bytes();
        put_part(pkg, part, &after);
        self.changed(None);
        self.record(vec![CStep::Part { name: part.to_string(), before, after }], sel);
    }

    pub(super) fn slicer_source(&self, made: &Made) -> Option<Source> {
        let cache = &made.cache.root;
        if let Some(of) = within(cache, "tableSlicerCache") {
            let pkg = self.doc.package.as_ref()?;
            return self.sheets().iter().enumerate().find_map(|(sheet, s)| {
                tables::parts(pkg, s).into_iter().find_map(|(_, part)| {
                    let xml = pkg.xml_shared(&part).ok().filter(|x| x.root.attr("id") == of.attr("tableId"))?;
                    let mut columns = xml.root.child(ns::X, "tableColumns")?.children_named(ns::X, "tableColumn");
                    let column = columns.position(|c| c.attr("id") == of.attr("column"))? as u32;
                    let name = xml.root.attr("displayName").or_else(|| xml.root.attr("name"))?.to_string();
                    Some(Source::Table { sheet, part, name, column })
                })
            });
        }
        if within(cache, "olap").is_some() {
            return Some(Source::Olap);
        }
        self.connected(made).iter().any(|c| c.on).then_some(Source::Pivots)
    }

    /// The pivot tables with the data a slicer or timeline is of.
    pub(in crate::view) fn connected(&self, made: &Made) -> Vec<Connected> {
        let named = self.sliced_tables(&made.cache.root);
        let Some(pkg) = &self.doc.package else { return Vec::new() };
        let cache_of = |part: &str| pkg.related(part, "pivotCacheDefinition").ok()?.into_iter().next().map(|(_, p)| p);
        let all: Vec<(usize, String, String)> = (0..self.sheets().len())
            .flat_map(|sheet| self.pivot_parts(sheet).into_iter().map(move |part| (sheet, part)))
            .filter_map(|(sheet, part)| {
                let name = office_core::formats::xlsx::unescape(pkg.xml_shared(&part).ok()?.root.attr("name")?);
                Some((sheet, name, cache_of(&part)?))
            })
            .collect();
        let is = |sheet: usize, name: &str| named.iter().any(|(s, n)| *s == sheet && n == name);
        let Some(own) = all.iter().find(|(s, n, _)| is(*s, n)).map(|c| c.2.clone()) else { return Vec::new() };
        all.into_iter().filter(|c| c.2 == own).map(|(sheet, name, _)| Connected { on: is(sheet, &name), sheet, name }).collect()
    }

    fn pick_in(&mut self, made: &Made, keys: Option<&[String]>, over: bool) -> Result<Vec<usize>, String> {
        match self.slicer_source(made).ok_or("What it picks from is gone")? {
            Source::Olap => Err("This slicer picks from a data model, which only Excel can work out".into()),
            Source::Pivots => {
                let picked = keys.map_or(Picked::All, |k| Picked::Items(k.iter().filter_map(|k| k.parse().ok()).collect()));
                self.slice_pivots(made, &picked, over)
            }
            Source::Table { sheet, part, column, .. } => {
                let pkg = self.doc.package.as_ref().ok_or("That table is gone")?;
                let xml = pkg.xml_shared(&part).map_err(|_| "That table is gone")?;
                let range = tables::range(&xml.root).ok_or("That table is gone")?;
                if xml.root.attr("headerRowCount") == Some("0") {
                    return Err("Show the table’s header row first, which its filter is on".into());
                }
                let values = crate::view::filter::column_values(&self.doc, &self.sheets()[sheet], &xml.root, column, false);
                let off: Vec<String> =
                    values.into_iter().flatten().map(|v| v.label).filter(|label| keys.is_some_and(|keys| !keys.contains(label))).collect();
                // Its filter buttons can be off, and the filter with them.
                if xml.root.child(ns::X, "autoFilter").is_none() {
                    let rows = self.table_part_at(sheet, range.start).map_or(range, |(_, rows)| rows);
                    let filter = Element::new(ns::X, "autoFilter").with_attr("", "ref", rows.to_string());
                    self.edit_part(&part, |root| root.children.insert(0, Node::Element(filter)));
                }
                let at = CellRef::new(range.start.row, range.start.col + column);
                self.set_filter(sheet, at, &off, None)?;
                Ok(Vec::new())
            }
        }
    }

    fn set_slicer(&mut self, made: &Made, p: &Settings) {
        use office_core::formats::dml::set_opt;
        let flag = |e: &mut Element, k: &str, v: Option<bool>| {
            if let Some(v) = v {
                set_opt(e, k, (!v).then(|| "0".into()));
            }
        };
        let timeline = made.cache.root.local == "timelineCacheDefinition";
        self.edit_part(&made.view_part, |root| {
            let Some(view) = root.elements_mut().nth(made.at) else { return };
            if let Some(caption) = &p.caption {
                view.set_attr("", "caption", caption);
            }
            if let Some(style) = &p.style {
                set_opt(view, "style", (!style.is_empty()).then(|| style.clone()));
            }
            flag(view, if timeline { "showHeader" } else { "showCaption" }, p.header);
            flag(view, "showSelectionLabel", p.label);
            flag(view, "showTimeLevel", p.level_label);
            flag(view, "showHorizontalScrollbar", p.scrollbar);
            if let Some(n) = p.columns {
                set_opt(view, "columnCount", (n > 1).then(|| n.clamp(1, 20_000).to_string()));
            }
            if let Some(px) = p.row_height.filter(|px| px.is_finite()) {
                view.set_attr("", "rowHeight", ((px.clamp(10.0, 1000.0) * super::EMU_PX).round() as i64).to_string());
            }
            if let Some(level) = p.level {
                view.set_attr("", "level", level.min(3).to_string());
                view.remove_attr("", "scrollPosition");
            }
        });
        if p.level.is_some() {
            if let Some(name) = made.view().attr("name") {
                self.slicer_places.remove(name);
            }
        }
        let resort = p.descending.is_some();
        self.edit_part(&made.cache_part, |root| {
            let table = within(root, "tableSlicerCache").is_some();
            if let Some(says) = child_named(root, if table { "tableSlicerCache" } else { "tabular" }) {
                if let Some(down) = p.descending {
                    set_opt(says, "sortOrder", down.then(|| "descending".into()));
                }
                if let Some(first) = p.data_first {
                    set_opt(says, "crossFilter", (!first).then(|| "showItemsWithNoData".into()));
                }
            }
            if let Some(hide) = p.hide_empty {
                hide_empty(root, hide);
            }
        });
        if resort {
            self.resort_slicer(&made.cache_part);
        }
    }

    /// Removes a slicer, and its cache with the last one of it. What it filtered stays filtered, but a field
    /// that nothing else shows is all there again.
    pub(in crate::view) fn remove_slicer(&mut self, sheet: usize, name: &str, made: &Made, over: bool) -> Result<Vec<usize>, String> {
        let timeline = made.cache.root.local == "timelineCacheDefinition";
        let used = self.cache_uses(made.cache.root.attr("name"), if timeline { "timeline" } else { "slicer" }) > 1;
        let touched = if used { Vec::new() } else { self.let_go(made, over) };
        // The part may be another by now.
        let made = &Made::find(&self.doc, sheet, name, timeline).ok_or("That slicer is gone")?;
        let sel = self.sel;
        let part = self.sheets()[sheet].part.clone().ok_or("That sheet is gone")?;
        let kind = if timeline { "timeline" } else { "slicer" };
        let mut steps = Vec::new();
        let last = made.views.root.elements().count() == 1;
        let pkg = self.doc.package.as_mut().ok_or("That slicer is gone")?;
        let mut lost = None;
        if last {
            lost = relation(pkg, &part, kind, &made.view_part);
            unrelate(pkg, &part, lost.as_deref(), &mut steps);
            drop_part(pkg, &made.view_part, &mut steps);
        }
        if !used {
            steps.extend(self.drop_cache(&made.cache_part, kind));
        }
        self.changed(None);
        self.record(steps, sel);
        if !last {
            self.edit_part(&made.view_part, |root| {
                let own = root.elements().nth(made.at).cloned();
                root.children.retain(|n| !matches!((n, &own), (Node::Element(e), Some(own)) if e == own));
            });
        }
        self.change_rules(sheet, |root| {
            frames::set(root, name, None);
            if let Some(id) = &lost {
                drop_entry(root, id);
            }
            Ok(())
        })?;
        self.slicer_places.remove(name);
        Ok(touched)
    }

    /// The caches of the workbook's slicers and timelines: the kind and the part of each.
    pub(in crate::view) fn slicer_caches(&self) -> Vec<(&'static str, String)> {
        let list = |kind: &'static str| {
            let pkg = self.doc.package.as_ref()?;
            let related = pkg.related(&pkg.main_part().ok()?, &format!("{kind}Cache")).ok()?;
            Some(related.into_iter().map(move |(_, p)| (kind, p)).collect::<Vec<_>>())
        };
        ["slicer", "timeline"].into_iter().filter_map(list).flatten().collect()
    }

    /// Takes out what's left of slicers whose table, column, pivot table or sheet went, which Excel would find
    /// a workbook broken for.
    pub(in crate::view) fn tidy_slicers(&mut self) {
        if self.slicer_caches().is_empty() {
            return;
        }
        for sheet in 0..self.sheets().len() {
            for f in frames_of(&self.sheets()[sheet]) {
                let made = Made::find(&self.doc, sheet, &f.name, f.holds == frames::Holds::Timeline);
                if let Some(made) = made.filter(|m| self.slicer_source(m).is_none()) {
                    let _ = self.remove_slicer(sheet, &f.name, &made, false);
                }
            }
        }
        for (kind, part) in self.slicer_caches() {
            let Some(cache) = self.doc.package.as_ref().and_then(|p| p.xml_shared(&part).ok()) else { continue };
            let sel = self.sel;
            if self.cache_uses(cache.root.attr("name"), kind) == 0 {
                let steps = self.drop_cache(&part, kind);
                self.changed(None);
                self.record(steps, sel);
                continue;
            }
            let there: Vec<bool> = cache
                .root
                .elements()
                .filter(|e| e.local == "pivotTables")
                .flat_map(Element::elements)
                .map(|t| self.sliced_table(t).is_some_and(|(sheet, name)| self.pivot_at(sheet, &name)))
                .collect();
            if there.contains(&false) && there.contains(&true) {
                let mut there = there.into_iter();
                self.edit_part(&part, |root| {
                    for list in root.elements_mut().filter(|e| e.local == "pivotTables") {
                        list.children.retain(|n| !matches!(n, Node::Element(_)) || there.next().unwrap_or(true));
                    }
                });
            }
        }
    }

    fn pivot_at(&self, sheet: usize, name: &str) -> bool {
        let pkg = self.doc.package.as_ref();
        let named = |p: &String| pkg?.xml_shared(p).ok()?.root.attr("name").map(office_core::formats::xlsx::unescape);
        self.pivot_parts(sheet).iter().any(|p| named(p).as_deref() == Some(name))
    }

    /// How many slicers there are of a cache.
    fn cache_uses(&self, own: Option<&str>, kind: &str) -> usize {
        let Some(pkg) = &self.doc.package else { return 0 };
        let parts = self.sheets().iter().filter_map(|s| s.part.as_deref()).flat_map(|p| pkg.related(p, kind).unwrap_or_default());
        parts.filter_map(|(_, p)| pkg.xml_shared(&p).ok()).map(|x| x.root.elements().filter(|e| e.attr("cache") == own).count()).sum()
    }

    /// Takes a cache out of the workbook: its part, the workbook's link to it, and the name Excel has for it.
    pub(in crate::view) fn drop_cache(&mut self, part: &str, kind: &str) -> Vec<CStep> {
        let mut steps = Vec::new();
        let Some(pkg) = self.doc.package.as_mut() else { return steps };
        let Ok(main) = pkg.main_part() else { return steps };
        let name = pkg.xml_shared(part).ok().and_then(|x| x.root.attr("name").map(str::to_string));
        let id = relation(pkg, &main, &format!("{kind}Cache"), part);
        unrelate(pkg, &main, id.as_deref(), &mut steps);
        drop_part(pkg, part, &mut steps);
        steps.extend(self.change_book(name.as_deref().unwrap_or_default(), false, |w| {
            if let Some(id) = &id {
                drop_entry(w, id);
            }
        }));
        steps
    }

    /// Changes the workbook's own markup, and adds or removes the name that goes with a cache.
    pub(super) fn change_book(&mut self, name: &str, add: bool, f: impl FnOnce(&mut Element)) -> Option<CStep> {
        let was = crate::names(&self.doc).to_vec();
        let before = self.doc.origin.clone();
        let mut root = before.get()?.clone();
        f(&mut root);
        let mut now = was.clone();
        now.retain(|n| n.name != name);
        let mut list = root.child(ns::X, "definedNames").cloned().unwrap_or_else(|| Element::new(ns::X, "definedNames"));
        list.children.retain(|n| !matches!(n, Node::Element(e) if e.attr("name") == Some(name)));
        if add {
            // Formulas can't use it.
            now.push(crate::DefinedName { name: name.to_string(), sheet: None, formula: "#N/A".into(), hidden: false });
            let mut own = Element::new(ns::X, "definedName").with_attr("", "name", name);
            own.children.push(Node::Text("#N/A".into()));
            list.push(own);
        }
        root.remove_children(ns::X, "definedNames");
        if list.elements().next().is_some() {
            root.place(list, crate::WORKBOOK_ORDER);
        }
        self.doc.origin = office_core::model::Origin::new(root);
        crate::excel_mut(&mut self.doc).names = now.clone();
        let after = self.doc.origin.clone();
        Some(CStep::Names { before: Box::new((was, before)), after: Box::new((now, after)) })
    }
}

/// Takes a relationship out of a part's.
fn unrelate(pkg: &mut Package, from: &str, id: Option<&str>, steps: &mut Vec<CStep>) {
    let (Some(id), Ok(mut rels)) = (id, pkg.rels(from)) else { return };
    let name = rels_part(from);
    let bytes = |pkg: &Package| pkg.part(&name).map(<[u8]>::to_vec).unwrap_or_default();
    let before = bytes(pkg);
    rels.remove(id);
    pkg.put_rels(from, &rels);
    steps.push(CStep::Part { before, after: bytes(pkg), name });
}

fn drop_part(pkg: &mut Package, part: &str, steps: &mut Vec<CStep>) {
    let before = pkg.part(part).map(<[u8]>::to_vec).unwrap_or_default();
    if !before.is_empty() {
        pkg.remove(part);
        steps.push(CStep::Part { name: part.to_string(), before, after: Vec::new() });
    }
}

/// Has a slicer's cache leave out items without data, or not.
fn hide_empty(root: &mut Element, hide: bool) {
    let was = within(root, "slicerCacheHideItemsWithNoData").is_some();
    if was == hide {
        return;
    }
    let is = |n: &Node, local: &str| matches!(n, Node::Element(e) if e.local == local);
    if !hide {
        for list in root.elements_mut().filter(|e| e.local == "extLst") {
            list.children.retain(|n| !matches!(n, Node::Element(e) if within(e, "slicerCacheHideItemsWithNoData").is_some()));
        }
        let empty = |n: &Node| matches!(n, Node::Element(e) if e.local == "extLst" && e.elements().next().is_none());
        root.children.retain(|n| !empty(n));
        return;
    }
    let mut own = Element::new(X15, "slicerCacheHideItemsWithNoData");
    own.prefix = Some("x15".into());
    let mut ext = Element::new(ns::X, "ext").with_attr("", "uri", HIDES_EMPTY).with_child(own);
    ext.prefix = Some("x".into());
    ext.declare(Some("x"), ns::X);
    ext.declare(Some("x15"), X15);
    if !root.children.iter().any(|n| is(n, "extLst")) {
        let mut list = Element::new(X14, "extLst");
        (list.ns, list.prefix) = (root.ns.clone(), root.prefix.clone());
        root.push(list);
    }
    if let Some(list) = root.elements_mut().find(|e| e.local == "extLst") {
        list.push(ext);
    }
}

/// A new part's bytes.
pub(super) fn bytes_of(root: Element) -> Vec<u8> {
    XmlDoc::new(root).to_bytes()
}
