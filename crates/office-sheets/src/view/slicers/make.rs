//! Making slicers and timelines, as Excel does: a part for how those on a sheet look, a cache each in the
//! workbook for what it picks from, and a name in the workbook that refers to nothing.

use office_core::formats::xlsx::frames::{self, Frame, Holds, Moves};
use office_core::model::ChartAnchor;
use office_core::opc::Package;
use office_core::xml::{ns, Element, Node};

use super::ask::{iso, Of};
use super::edit::{bytes_of, X14, X15};
use super::frames_of;
use crate::dates;
use crate::rules::WORKSHEET;
use crate::view::pivot::open::relate;
use crate::view::rules::put_part;
use crate::view::{CStep, SheetsView};
use crate::{tables, WORKBOOK_ORDER};

/// How big Excel makes them, in pixels.
const SLICER: (f64, f64) = (192.0, 265.0);
const TIMELINE: (f64, f64) = (350.0, 144.0);

/// Where a sheet or the workbook lists parts of one kind: the extension, its list, and an entry in it. Each
/// element comes with its namespace and the prefix Excel gives that.
struct Listed {
    uri: &'static str,
    space: (&'static str, &'static str),
    list: (&'static str, &'static str, &'static str),
    entry: (&'static str, &'static str, &'static str),
}

const IN_SHEET: [Listed; 3] = [
    Listed {
        uri: "{A8765BA9-456A-4dab-B4F3-ACF838C121DE}",
        space: (X14, "x14"),
        list: (X14, "x14", "slicerList"),
        entry: (X14, "x14", "slicer"),
    },
    Listed {
        uri: "{3A4CF648-6AED-40f4-86FF-DC5316D8AED3}",
        space: (X15, "x15"),
        list: (X14, "x14", "slicerList"),
        entry: (X14, "x14", "slicer"),
    },
    Listed {
        uri: "{7E03D99C-DC04-49d9-9315-930204A7B6E9}",
        space: (X15, "x15"),
        list: (X15, "x15", "timelineRefs"),
        entry: (X15, "x15", "timelineRef"),
    },
];
const IN_BOOK: [Listed; 3] = [
    Listed {
        uri: "{BBE1A952-AA13-448e-AADC-164F8A28A991}",
        space: (X14, "x14"),
        list: (X14, "x14", "slicerCaches"),
        entry: (X14, "x14", "slicerCache"),
    },
    Listed {
        uri: "{46BE6895-7355-4a93-B00E-2C351335B9C9}",
        space: (X15, "x15"),
        list: (X15, "x15", "slicerCaches"),
        entry: (X14, "x14", "slicerCache"),
    },
    Listed {
        uri: "{D0CA8CA8-9F24-4464-BF8E-62219DCF47F9}",
        space: (X15, "x15"),
        list: (X15, "x15", "timelineCacheRefs"),
        entry: (X15, "x15", "timelineCacheRef"),
    },
];

fn at_of(holds: Holds) -> usize {
    match holds {
        Holds::Slicer => 0,
        Holds::TableSlicer => 1,
        Holds::Timeline => 2,
    }
}

impl Listed {
    /// Adds an entry for relationship `id` to the list in `root`, made if it isn't there.
    fn add(&self, root: &mut Element, order: &[&[&str]], id: &str) {
        let el = |(space, prefix, local): (&str, &str, &str)| {
            let mut e = Element::new(space, local);
            e.prefix = Some(prefix.into());
            e
        };
        let entry = el(self.entry).with_attr(ns::R, "id", id);
        if root.child(ns::X, "extLst").is_none() {
            root.place(Element { prefix: None, ..Element::new(ns::X, "extLst") }, order);
        }
        let exts = root.child_mut(ns::X, "extLst").expect("just made");
        if let Some(list) = exts
            .elements_mut()
            .filter(|e| e.attr("uri").is_some_and(|u| u.eq_ignore_ascii_case(self.uri)))
            .flat_map(Element::elements_mut)
            .next()
        {
            list.push(entry);
            return;
        }
        let mut ext = Element { prefix: None, ..Element::new(ns::X, "ext") }.with_attr("", "uri", self.uri);
        ext.declare(Some(self.space.1), self.space.0);
        let mut list = el(self.list);
        for (space, prefix, _) in [self.list, self.entry] {
            if space != self.space.0 {
                list.declare(Some(prefix), space);
            }
        }
        list.push(entry);
        ext.push(list);
        exts.push(ext);
        let order = if IN_SHEET_ORDER.contains(&self.uri) { IN_SHEET_ORDER } else { IN_BOOK_ORDER };
        in_order(exts, &order);
    }
}

/// The order Excel has them in. With a table's slicers listed in the workbook before a PivotTable's, it repairs the file and takes
/// the table's out.
const IN_SHEET_ORDER: [&str; 3] = [IN_SHEET[0].uri, IN_SHEET[1].uri, IN_SHEET[2].uri];
const IN_BOOK_ORDER: [&str; 3] = [IN_BOOK[0].uri, IN_BOOK[2].uri, IN_BOOK[1].uri];

/// Puts the extensions with these `uris` in their order, in the places they have among the others. Whether that changed anything.
fn in_order(exts: &mut Element, uris: &[&str]) -> bool {
    let rank = |n: &Node| match n {
        Node::Element(e) => uris.iter().position(|u| e.attr("uri").is_some_and(|uri| uri.eq_ignore_ascii_case(u))),
        _ => None,
    };
    let places: Vec<usize> = (0..exts.children.len()).filter(|&i| rank(&exts.children[i]).is_some()).collect();
    if places.is_sorted_by_key(|&i| rank(&exts.children[i])) {
        return false;
    }
    let mut own: Vec<Node> = places.iter().map(|&i| exts.children[i].clone()).collect();
    own.sort_by_key(rank);
    for (i, ext) in places.into_iter().zip(own) {
        exts.children[i] = ext;
    }
    true
}

/// Puts the workbook's lists of slicers and timelines in Excel's order.
pub(crate) fn order_in_book(workbook: &mut Element) -> bool {
    workbook.child_mut(ns::X, "extLst").is_some_and(|exts| in_order(exts, &IN_BOOK_ORDER))
}

/// `name`, or with the first number that makes it one nothing has.
fn free(name: &str, between: &str, taken: impl Fn(&str) -> bool) -> String {
    std::iter::once(name.to_string()).chain((1..).map(|n| format!("{name}{between}{n}"))).find(|n| !taken(n)).unwrap()
}

/// What slicers are made from.
struct Data {
    holds: Holds,
    /// The cache's own markup after its name and field.
    children: Vec<Element>,
}

impl SheetsView {
    /// The fields that can have a slicer, and whether each is dates.
    pub(super) fn sliceable(&self, of: &Of) -> Result<Vec<(String, bool)>, String> {
        match of {
            Of::Table { table } => {
                let (_, root) = self.table_markup(table).ok_or("That table is gone")?;
                let columns = root.child(ns::X, "tableColumns").into_iter().flat_map(Element::elements);
                Ok(columns.filter_map(|c| Some((office_core::formats::xlsx::unescape(c.attr("name")?), false))).collect())
            }
            Of::Pivot { on, pivot } => self.sliceable_fields(*on, pivot),
        }
    }

    fn table_markup(&self, name: &str) -> Option<(usize, Element)> {
        let pkg = self.doc.package.as_ref()?;
        self.sheets().iter().enumerate().find_map(|(i, s)| {
            let is = |e: &Element| ["displayName", "name"].iter().any(|k| e.attr(k).is_some_and(|n| n.eq_ignore_ascii_case(name)));
            tables::parts(pkg, s)
                .into_iter()
                .find_map(|(_, part)| Some((i, pkg.xml_shared(&part).ok().filter(|x| is(&x.root))?.root.clone())))
        })
    }

    /// Adds a slicer for each of `fields`, or a timeline, to a sheet. What they're called.
    pub(super) fn add_slicers(&mut self, sheet: usize, of: &Of, fields: &[String], timeline: bool) -> Result<Vec<String>, String> {
        self.editable_rules()?;
        if self.sheets().get(sheet).is_none() {
            return Err("That sheet is gone".into());
        }
        let known = self.sliceable(of)?;
        for f in fields {
            let (_, dates) = known.iter().find(|(n, _)| n == f).ok_or(format!("There’s no field called {f}"))?;
            if timeline && !dates {
                return Err(format!("{f} isn’t all dates, which a timeline needs"));
            }
        }
        if timeline && matches!(of, Of::Table { .. }) {
            return Err("Only a PivotTable can have a timeline".into());
        }
        let mut made = Vec::new();
        for field in fields {
            let data = match of {
                Of::Table { table } => {
                    let (_, root) = self.table_markup(table).ok_or("That table is gone")?;
                    let columns = root.child(ns::X, "tableColumns").into_iter().flat_map(Element::elements);
                    let named = |c: &&Element| c.attr("name").map(office_core::formats::xlsx::unescape).as_deref() == Some(field);
                    let column = columns.into_iter().find(named).and_then(|c| c.attr("id")).ok_or("That column is gone")?.to_string();
                    let mut own = Element::new(X15, "tableSlicerCache")
                        .with_attr("", "tableId", root.attr("id").unwrap_or_default())
                        .with_attr("", "column", column);
                    own.prefix = Some("x15".into());
                    let mut ext = Element::new(ns::X, "ext").with_attr("", "uri", "{2F2917AC-EB37-4324-AD4E-5DD8C200BD13}").with_child(own);
                    ext.prefix = Some("x".into());
                    ext.declare(Some("x15"), X15);
                    Data {
                        holds: Holds::TableSlicer,
                        children: vec![Element { prefix: None, ..Element::new(X14, "extLst") }.with_child(ext)],
                    }
                }
                Of::Pivot { on, pivot } => self.pivot_slicer_data(*on, pivot, field, timeline)?,
            };
            let at = self.place_for_slicer(sheet, if timeline { TIMELINE } else { SLICER });
            made.push(self.add_slicer(sheet, field, data, at)?);
        }
        Ok(made)
    }

    /// Where a new one of a size goes: beside the table that's selected, or the cell, and clear of what's there.
    fn place_for_slicer(&mut self, sheet: usize, (w, h): (f64, f64)) -> (f64, f64) {
        let sel = self.sel;
        let grid = self.grid(sheet).clone();
        let own = if sel.sheet == sheet { (sel.focus.0, sel.focus.1) } else { (0, 0) };
        let at = office_core::model::CellRef::new(own.0, own.1);
        let pivots = crate::pivots::on_sheet(&self.doc, sheet).into_iter().flatten();
        let tables = self.tables(sheet).into_iter().filter_map(|t| office_core::model::Range::parse(&t.range));
        let under = pivots.chain(tables).find(|r| r.contains(at));
        let (row, col) = under.map_or((own.0, own.1 + 1), |r| (r.start.row, r.end.col + 1));
        let (x, y) = (grid.x(col) + 16.0, grid.y(row) + 8.0);
        (self.clear_x(sheet, (x, y, w, h), None), y)
    }

    fn add_slicer(&mut self, sheet: usize, field: &str, data: Data, (x, y): (f64, f64)) -> Result<String, String> {
        let timeline = data.holds == Holds::Timeline;
        let (kind, space) = if timeline { ("timeline", X15) } else { ("slicer", X14) };
        let sel = self.sel;
        let mut steps = Vec::new();
        let sheet_part = self.sheet_part(sheet, &mut steps)?;
        self.know_workbook()?;
        let plain: String = field.chars().map(|c| if c.is_alphanumeric() || c == '_' { c } else { '_' }).collect();
        let names: Vec<String> = crate::names(&self.doc).iter().map(|n| n.name.to_lowercase()).collect();
        let cache_name =
            free(&format!("{}{plain}", if timeline { "NativeTimeline_" } else { "Slicer_" }), "", |n| names.contains(&n.to_lowercase()));
        let taken: Vec<String> = self.sheets().iter().flat_map(frames_of).map(|f| f.name.to_lowercase()).collect();
        let name = free(field, " ", |n| taken.contains(&n.to_lowercase()));

        let el = |space: &str, local: &str| Element { prefix: None, ..Element::new(space, local) };
        let mut cache = el(space, if timeline { "timelineCacheDefinition" } else { "slicerCacheDefinition" });
        cache.declare(None, space);
        cache.declare(Some("x"), ns::X);
        cache.declare(Some("mc"), ns::MC);
        cache.set_attr(ns::MC, "Ignorable", "x");
        cache.set_attr("", "name", &cache_name);
        cache.set_attr("", "sourceName", office_core::formats::xlsx::escape(field));
        data.children.into_iter().for_each(|c| _ = cache.push(c));
        let mut view = el(space, kind).with_attr("", "name", &name).with_attr("", "cache", &cache_name).with_attr("", "caption", field);
        if timeline {
            view.set_attr("", "level", "2");
            view.set_attr("", "selectionLevel", "2");
        } else {
            view.set_attr("", "rowHeight", "241300");
        }

        let pkg = self.doc.package.as_mut().ok_or("This workbook can’t hold slicers")?;
        let mut new_part = |pkg: &mut Package, name: String, bytes: Vec<u8>| {
            put_part(pkg, &name, &bytes);
            steps.push(CStep::Part { name: name.clone(), before: Vec::new(), after: bytes });
            name
        };
        let folder = format!("xl/{kind}Caches/{kind}Cache{{}}.xml");
        let cache_part = pkg.unused_name(&folder);
        let cache_part = new_part(pkg, cache_part, bytes_of(cache));
        // Those of tables are in a part of their own, as Excel 2010 doesn't know them.
        let listed = &IN_SHEET[at_of(data.holds)];
        let there = self.sheets()[sheet].origin.get().and_then(|r| {
            let exts = r.child(ns::X, "extLst")?;
            exts.elements()
                .find(|e| e.attr("uri").is_some_and(|u| u.eq_ignore_ascii_case(listed.uri)))?
                .elements()
                .next()?
                .elements()
                .next()?
                .attr_ns(ns::R, "id")
                .map(str::to_string)
        });
        let pkg = self.doc.package.as_mut().ok_or("This workbook can’t hold slicers")?;
        let there = there.and_then(|id| pkg.target(&sheet_part, pkg.rels(&sheet_part).ok()?.get(&id)?));
        let mut new_id = None;
        match there {
            Some(part) => {
                let before = pkg.part(&part).map(<[u8]>::to_vec).map_err(|e| e.to_string())?;
                let mut xml = pkg.xml(&part).map_err(|e| e.to_string())?;
                xml.root.push(view);
                let after = xml.to_bytes();
                put_part(pkg, &part, &after);
                steps.push(CStep::Part { name: part, before, after });
            }
            None => {
                let mut root = el(space, &format!("{kind}s"));
                root.declare(None, space);
                root.push(view);
                let part = pkg.unused_name(&format!("xl/{kind}s/{kind}{{}}.xml"));
                let bytes = bytes_of(root);
                put_part(pkg, &part, &bytes);
                steps.push(CStep::Part { name: part.clone(), before: Vec::new(), after: bytes });
                let (id, step) = relate(pkg, &sheet_part, relation_kind(kind), &part)?;
                steps.push(step);
                new_id = Some(id);
            }
        }
        let main = pkg.main_part().map_err(|e| e.to_string())?;
        let (id, step) = relate(pkg, &main, relation_kind(&format!("{kind}Cache")), &cache_part)?;
        steps.push(step);
        steps.extend(self.change_book(&cache_name, true, |w| IN_BOOK[at_of(data.holds)].add(w, WORKBOOK_ORDER, &id)));
        self.changed(None);
        self.record(steps, sel);
        let (w, h) = if timeline { TIMELINE } else { SLICER };
        let grid = self.grid(sheet);
        let at = ChartAnchor { from: grid.point_at(x, y), to: Some(grid.point_at(x + w, y + h)), size: None };
        // As Excel has them: what a table's hides is often beside it.
        let moves = if data.holds == Holds::TableSlicer { Moves::Not } else { Moves::ButKeepsSize };
        self.change_rules(sheet, |root| {
            if let Some(id) = &new_id {
                listed.add(root, WORKSHEET, id);
            }
            frames::set(root, &name, Some(&Frame { name: name.clone(), holds: data.holds, at, moves }));
            Ok(())
        })?;
        Ok(name)
    }

    /// Has the workbook's own markup at hand, which a new one doesn't until it's saved.
    pub(in crate::view) fn know_workbook(&mut self) -> Result<(), String> {
        if self.doc.origin.get().is_none() {
            let pkg = self.doc.package.as_ref().ok_or("This workbook can’t hold that")?;
            let main = pkg.main_part().map_err(|e| e.to_string())?;
            self.doc.origin = office_core::model::Origin::new(pkg.xml(&main).map_err(|e| e.to_string())?.root);
        }
        Ok(())
    }

    /// What a pivot table's new slicer or timeline picks from.
    fn pivot_slicer_data(&mut self, sheet: usize, pivot: &str, field: &str, timeline: bool) -> Result<Data, String> {
        let (id, items, days) = self.ready_to_slice(sheet, pivot, field, timeline)?;
        let tab = self.tab_id(sheet)?;
        let space = if timeline { X15 } else { X14 };
        let el = |local: &str| Element { prefix: None, ..Element::new(space, local) };
        let table = el("pivotTable").with_attr("", "tabId", tab).with_attr("", "name", office_core::formats::xlsx::escape(pivot));
        let tables = el("pivotTables").with_child(table);
        let own = if timeline {
            let (min, max) = days.ok_or(format!("{field} has no dates"))?;
            let year = |serial: f64, more: i32| {
                let d = dates::from_serial(serial, self.date_system()).unwrap_or_else(|| dates::DateTime::date(1900, 1, 1));
                format!("{}T00:00:00", iso(dates::DateTime::date(d.year + more, 1, 1)))
            };
            // Whole years around the dates.
            let bounds = el("bounds").with_attr("", "startDate", year(min, 0)).with_attr("", "endDate", year(max, 1));
            el("state")
                .with_attr("", "minimalRefreshVersion", "6")
                .with_attr("", "lastRefreshVersion", "6")
                .with_attr("", "pivotCacheId", id)
                .with_attr("", "filterType", "unknown")
                .with_child(bounds)
        } else {
            let mut list = el("items").with_attr("", "count", items.len().to_string());
            for (at, picked, data) in items {
                let mut i = el("i").with_attr("", "x", at.to_string());
                office_core::formats::dml::set_opt(&mut i, "s", picked.then(|| "1".into()));
                office_core::formats::dml::set_opt(&mut i, "nd", (!data).then(|| "1".into()));
                list.push(i);
            }
            el("data").with_child(el("tabular").with_attr("", "pivotCacheId", id).with_child(list))
        };
        let holds = if timeline { Holds::Timeline } else { Holds::Slicer };
        Ok(Data { holds, children: vec![tables, own] })
    }

    pub(super) fn date_system(&self) -> dates::DateSystem {
        crate::excel(&self.doc).map(|x| x.date_system).unwrap_or_default()
    }
}

/// The relationship a part of this kind has.
fn relation_kind(kind: &str) -> &str {
    match kind {
        "slicer" => "http://schemas.microsoft.com/office/2007/relationships/slicer",
        "slicerCache" => "http://schemas.microsoft.com/office/2007/relationships/slicerCache",
        "timeline" => "http://schemas.microsoft.com/office/2011/relationships/timeline",
        "timelineCache" => "http://schemas.microsoft.com/office/2011/relationships/timelineCache",
        k => k,
    }
}
