//! What slicers and timelines need of the pivot tables they filter.

use office_core::formats::xlsx::{escape, unescape};
use office_core::xml::{ns, Element, Node};

use super::cache::Item;
use super::def::{Def, Entry};
use super::edit::{FilterSpec, PivotOp};
use super::open::{entries_of, sync_entries, Open};
use crate::view::slicers::{picked, Made, Picked};
use crate::view::{CStep, SheetsView};

/// Excel 2010's id for a cache, which its slicers and timelines go by.
const CACHE_EXT: &str = "{725AE2AE-9491-48be-B2B4-4EB974FC3084}";
/// Where a filter says that it's for whole days, as a timeline's is.
const FILTER_EXT: &str = "{0605FD5F-26C8-4aeb-8148-2DB25E43C511}";

/// An item of a field: its place in the cache, whether it's picked, and whether anything has it.
type Listed = (u32, bool, bool);

/// What a new slicer or timeline needs: its cache's id, the items, and its first and last dates.
type Ready = (String, Vec<Listed>, Option<(f64, f64)>);

impl Def {
    /// The items of a field but those at `keys` in the cache, by their places in its list.
    fn all_but(&self, field: usize, keys: &[u32]) -> Vec<u32> {
        let entries = self.fields[field].entries.iter().enumerate();
        entries.filter(|(_, e)| matches!(e, Entry::Value { at, .. } if !keys.contains(at))).map(|(i, _)| i as u32).collect()
    }

    /// Whether the filter over the table, or in it, leaves an item out.
    pub fn picks(&self, field: usize) -> Vec<Listed> {
        let only = self.pages.iter().find(|p| p.field == field).and_then(|p| p.item);
        let entries = self.fields[field].entries.iter().enumerate();
        entries
            .filter_map(|(i, e)| match e {
                Entry::Value { at, hidden, missing, .. } => Some((*at, only.map_or(!hidden, |o| o == i as u32), !missing)),
                Entry::Total => None,
            })
            .collect()
    }
}

impl Open {
    pub fn def_at(&self) -> &Def {
        &self.tables[self.at].def
    }
}

impl SheetsView {
    /// The sheet with the id a slicer's cache gives it.
    fn sheet_with_id(&self, id: &str) -> Option<usize> {
        let pkg = self.doc.package.as_ref()?;
        let main = pkg.main_part().ok()?;
        let rels = pkg.rels(&main).ok()?;
        let entry = self.doc.origin.get()?.child(ns::X, "sheets")?.elements().find(|s| s.attr("sheetId") == Some(id))?;
        let part = pkg.target(&main, rels.get(entry.attr_ns(ns::R, "id")?)?)?;
        self.sheets().iter().position(|s| s.part.as_ref() == Some(&part))
    }

    /// The pivot tables a slicer's or timeline's cache names: the sheet and the name of each.
    pub(in crate::view) fn sliced_tables(&self, cache: &Element) -> Vec<(usize, String)> {
        cache.elements().filter(|e| e.local == "pivotTables").flat_map(Element::elements).filter_map(|t| self.sliced_table(t)).collect()
    }

    pub(in crate::view) fn sliced_table(&self, t: &Element) -> Option<(usize, String)> {
        Some((self.sheet_with_id(t.attr("tabId")?)?, unescape(t.attr("name")?)))
    }

    /// The id Excel knows a sheet by. One made here gets its own now, not when it's saved.
    pub(in crate::view) fn tab_id(&mut self, sheet: usize) -> Result<String, String> {
        let sel = self.sel;
        let mut steps = Vec::new();
        self.know_workbook()?;
        let part = self.sheet_part(sheet, &mut steps)?;
        let pkg = self.doc.package.as_mut().ok_or("This workbook can’t hold slicers")?;
        let main = pkg.main_part().map_err(|e| e.to_string())?;
        let (rid, step) = super::open::relate(pkg, &main, office_core::opc::rels::kind::WORKSHEET, &part)?;
        if !matches!(&step, CStep::Part { before, after, .. } if before == after) {
            steps.push(step);
        }
        let list = self.doc.origin.get().and_then(|w| w.child(ns::X, "sheets"));
        let known = list.and_then(|l| l.elements().find(|s| s.attr_ns(ns::R, "id") == Some(&rid))?.attr("sheetId").map(str::to_string));
        if let Some(id) = known {
            if !steps.is_empty() {
                self.record(steps, sel);
            }
            return Ok(id);
        }
        let used = list.into_iter().flat_map(Element::elements).filter_map(|s| s.attr("sheetId")?.parse::<u32>().ok()).max();
        let id = (used.unwrap_or(0) + 1).to_string();
        let entry = Element { prefix: None, ..Element::new(ns::X, "sheet") }
            .with_attr("", "name", &self.sheets()[sheet].name)
            .with_attr("", "sheetId", &id)
            .with_attr(ns::R, "id", rid);
        steps.extend(self.change_workbook(|w| {
            let mut list = w.child(ns::X, "sheets").cloned().unwrap_or_else(|| Element::new(ns::X, "sheets"));
            list.push(entry);
            w.place(list, crate::WORKBOOK_ORDER);
        }));
        self.record(steps, sel);
        Ok(id)
    }

    /// Filters each pivot table of a slicer or timeline by what's picked in it, as one change. The sheets
    /// they're on.
    pub(in crate::view) fn slice_pivots(&mut self, made: &Made, picked: &Picked, over: bool) -> Result<Vec<usize>, String> {
        let named = self.sliced_tables(&made.cache.root);
        let field = unescape(made.cache.root.attr("sourceName").unwrap_or_default());
        let (sheet, name) = named.first().cloned().ok_or("The PivotTable it filters is gone")?;
        let mut open = self.open_pivot(sheet, &name)?;
        if !open.cache.has_records {
            self.refresh_open(&mut open)?;
        }
        let at = open.cache.fields.iter().position(|f| f.name == field).ok_or("That field is gone")?;
        let mut on = Vec::new();
        for i in 0..open.tables.len() {
            let t = &open.tables[i];
            if !named.iter().any(|(s, n)| *s == t.sheet && *n == t.def.name) {
                continue;
            }
            on.push(t.sheet);
            open.at = i;
            list_items(&mut open, at);
            let op = match picked {
                Picked::All => PivotOp::Pick { field: at, hidden: Vec::new() },
                Picked::Items(keys) => PivotOp::Pick { field: at, hidden: open.def_at().all_but(at, keys) },
                Picked::Days(days) => PivotOp::Filter {
                    field: at,
                    filter: days.as_ref().map(|(first, second)| FilterSpec {
                        kind: "dateBetween".into(),
                        first: first.clone(),
                        second: second.clone(),
                        ..Default::default()
                    }),
                },
            };
            self.apply_pivot(&mut open, &op)?;
            if matches!(&op, PivotOp::Filter { filter: Some(f), .. } if f.kind == "dateBetween") {
                whole_days(open.def(), at, &field);
            }
            open.table().touched = true;
        }
        self.commit_pivot(open, over)?;
        on.dedup();
        Ok(on)
    }

    /// The fields of a pivot table that can have a slicer, and whether each is dates.
    pub(in crate::view) fn sliceable_fields(&self, sheet: usize, name: &str) -> Result<Vec<(String, bool)>, String> {
        let view = self.pivot_view(sheet, name, None).ok_or("That PivotTable is gone")?;
        if let Some(why) = view.locked {
            return Err(why.into());
        }
        let own = view.fields.iter().filter(|f| f.formula.is_none());
        Ok(own.map(|f| (f.source.clone().unwrap_or_else(|| f.name.clone()), f.dates && f.groups.is_none())).collect())
    }

    /// Has a pivot table and its cache list what a new slicer or timeline of `field` needs: the cache's id, the
    /// items, and its first and last dates.
    pub(in crate::view) fn ready_to_slice(&mut self, sheet: usize, name: &str, field: &str, timeline: bool) -> Result<Ready, String> {
        let mut open = self.open_pivot(sheet, name)?;
        if !open.cache.has_records {
            self.refresh_open(&mut open)?;
        }
        let at = open.cache.fields.iter().position(|f| f.name == field).ok_or("That field is gone")?;
        let mut days = None;
        if timeline {
            for r in 0..open.cache.records {
                if let (Item::Date(_), Some(n)) = (open.cache.value(at, r), open.cache.value(at, r).number()) {
                    let (a, b) = days.unwrap_or((n, n));
                    days = Some((n.min(a), n.max(b)));
                }
            }
        }
        if open.cache.share(at) {
            (open.records_changed, open.cache_changed) = (true, true);
        }
        list_items(&mut open, at);
        let mut items = open.def().picks(at);
        items.sort_by(|a, b| super::arrange::by_name(&open.cache, at, a.0, b.0));
        let cache_part = open.cache_part.clone();
        open.table().touched = true;
        self.commit_pivot(open, false)?;
        let mut id = None;
        self.edit_part(&cache_part, |root| id = Some(slicer_id(root, &cache_part)));
        Ok((id.ok_or("That PivotTable’s data is gone")?, items, days))
    }

    /// Puts a slicer's items in order again, which its cache lists them in.
    pub(in crate::view) fn resort_slicer(&mut self, part: &str) {
        let Some(pkg) = &self.doc.package else { return };
        let Ok(xml) = pkg.xml_shared(part) else { return };
        let Some((sheet, name)) = self.sliced_tables(&xml.root).into_iter().next() else { return };
        let Ok(open) = self.open_pivot(sheet, &name) else { return };
        let i = open.at;
        let steps = self.sync_slicers(&open.tables[i], &open.cache);
        if !steps.is_empty() {
            let sel = self.sel;
            self.changed(None);
            self.record(steps, sel);
        }
    }

    /// Has a slicer or timeline filter another pivot table of the same data, as it does those it has, or no
    /// longer.
    pub(in crate::view) fn connect(&mut self, made: &Made, sheet: usize, pivot: &str, on: bool, over: bool) -> Result<Vec<usize>, String> {
        let now = self.connected(made);
        let there = now.iter().find(|c| c.sheet == sheet && c.name == pivot).ok_or("That PivotTable has other data")?.on;
        if there == on {
            return Ok(Vec::new());
        }
        if !on && now.iter().filter(|c| c.on).count() == 1 {
            return Err("It has to filter at least one PivotTable. Delete it instead.".into());
        }
        let tab = self.tab_id(sheet)?;
        if !on {
            // What it left out of that one shows again.
            let touched = self.let_go_of(made, sheet, pivot, over)?;
            self.edit_part(&made.cache_part, |root| {
                for list in root.elements_mut().filter(|e| e.local == "pivotTables") {
                    list.children.retain(
                        |n| !matches!(n, Node::Element(t) if t.attr("tabId") == Some(&tab) && t.attr("name").map(unescape).as_deref() == Some(pivot)),
                    );
                }
            });
            return Ok(touched);
        }
        let picked = picked(&made.cache.root);
        self.edit_part(&made.cache_part, |root| {
            for list in root.elements_mut().filter(|e| e.local == "pivotTables") {
                let mut t = Element::new("", "pivotTable");
                (t.ns, t.prefix) = (list.ns.clone(), list.prefix.clone());
                t.set_attr("", "tabId", &tab);
                t.set_attr("", "name", escape(pivot));
                list.push(t);
            }
        });
        let xml = self.doc.package.as_ref().and_then(|p| p.xml_shared(&made.cache_part).ok()).ok_or("That slicer is gone")?;
        let mut made = made.clone();
        made.cache = xml;
        self.slice_pivots(&made, &picked, over)
    }

    /// Has the slicers of a pivot table that went to another sheet know where it is.
    pub(super) fn slicers_follow(&mut self, name: &str, from: &str, to: usize) -> Result<(), String> {
        let parts = self.slicer_caches();
        if parts.is_empty() {
            return Ok(());
        }
        let tab = self.tab_id(to)?;
        for (_, part) in parts {
            self.edit_part(&part, |root| {
                for t in root.elements_mut().filter(|e| e.local == "pivotTables").flat_map(Element::elements_mut) {
                    if t.attr("tabId") == Some(from) && t.attr("name").map(unescape).as_deref() == Some(name) {
                        t.set_attr("", "tabId", &tab);
                    }
                }
            });
        }
        Ok(())
    }

    /// Shows all of a field again in the pivot tables that a slicer filters and that don't have it themselves.
    pub(in crate::view) fn let_go(&mut self, made: &Made, over: bool) -> Vec<usize> {
        let mut on = Vec::new();
        for (sheet, name) in self.sliced_tables(&made.cache.root) {
            on.extend(self.let_go_of(made, sheet, &name, over).unwrap_or_default());
        }
        on
    }

    fn let_go_of(&mut self, made: &Made, sheet: usize, pivot: &str, over: bool) -> Result<Vec<usize>, String> {
        let field = unescape(made.cache.root.attr("sourceName").unwrap_or_default());
        let mut open = self.open_pivot(sheet, pivot)?;
        let Some(at) = open.cache.fields.iter().position(|f| f.name == field) else { return Ok(Vec::new()) };
        let def = open.def();
        let own = at as i64;
        if def.rows.contains(&own) || def.cols.contains(&own) || def.pages.iter().any(|p| p.field == at) {
            return Ok(Vec::new());
        }
        self.apply_pivot(&mut open, &PivotOp::ClearFilters { field: Some(at) })?;
        open.table().touched = true;
        self.commit_pivot(open, over)?;
        Ok(vec![sheet])
    }
}

/// Has a field list its items, which one that isn't in the table needn't.
fn list_items(open: &mut Open, field: usize) {
    if open.cache.share(field) {
        (open.records_changed, open.cache_changed) = (true, true);
    }
    let Open { cache, tables, at, .. } = open;
    if entries_of(&tables[*at].def, field).is_empty() {
        sync_entries(cache, &mut tables[*at].def, field, None);
    }
}

/// Marks the filter of a timeline as Excel does.
fn whole_days(def: &mut Def, field: usize, name: &str) {
    let Some(filters) = def.root.child_mut(ns::X, "filters") else { return };
    for f in filters.elements_mut().filter(|f| f.attr("fld") == Some(&field.to_string())) {
        f.set_attr("", "name", escape(name));
        let mut own = Element::new(super::super::slicers::X15, "pivotFilter").with_attr("", "useWholeDay", "1");
        own.prefix = Some("x15".into());
        super::edit::set_extension(f, FILTER_EXT, Some(own));
    }
}

/// The id slicers know a cache by, given to it if it has none.
fn slicer_id(root: &mut Element, part: &str) -> String {
    let exts = root.child(ns::X, "extLst").into_iter().flat_map(Element::elements).flat_map(Element::elements);
    if let Some(id) = exts.into_iter().find(|e| e.local == "pivotCacheDefinition").and_then(|e| e.attr("pivotCacheId")) {
        return id.to_string();
    }
    // Every copy of a shared workbook makes the same one. The part's name is this cache's alone.
    let seed = part.bytes().fold(2_166_136_261u32, |h, b| (h ^ u32::from(b)).wrapping_mul(16_777_619));
    let id = (seed % 2_000_000_000 + 1).to_string();
    let mut own = Element::new(super::def::X14, "pivotCacheDefinition").with_attr("", "pivotCacheId", &id);
    own.prefix = Some("x14".into());
    super::edit::set_extension(root, CACHE_EXT, Some(own));
    id
}
