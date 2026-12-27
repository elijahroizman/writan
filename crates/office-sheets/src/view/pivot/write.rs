//! Writes a pivot table that changed: its definition's markup, and the cells it shows. A cell someone
//! formatted keeps its look when the table moves it, as Excel's **Preserve cell formatting** does.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use office_core::drawing::{Color, Rgb};
use office_core::formats::dml::set_opt;
use office_core::model::{CellRef, Range, Sheet, Value};
use office_core::xml::{ns, Element, Node};
use office_engine::FxHasher;

use super::arrange::{label_format, Kind, Layout, Level, Line, Role, Side};
use super::cache::{Cache, Item};
use super::def::{Def, Entry, Fun, DATA, ORDER};
use crate::styles::{CellFormat, StyleSheet};

fn x(local: &str) -> Element {
    Element::new(ns::X, local)
}

/// A list element with its count.
fn list(name: &str, items: impl Iterator<Item = Element>) -> Element {
    let mut out = x(name);
    items.for_each(|i| {
        out.push(i);
    });
    let count = out.elements().count();
    out.set_attr("", "count", count.to_string());
    out
}

/// Puts a list among a definition's others, or takes it out when it's empty.
pub fn place_list(root: &mut Element, name: &str, items: Vec<Element>) {
    if items.is_empty() {
        root.remove_children(ns::X, name);
    } else {
        root.place(list(name, items.into_iter()), ORDER);
    }
}

/// `rowItems` or `colItems`.
fn items(name: &str, side: &Side) -> Element {
    let mut before: &[u32] = &[];
    let lines = side.lines.iter().map(|l| {
        let mut e = x("i");
        let kind = match l.kind {
            Kind::Item => None,
            Kind::Total(None) => Some("default"),
            Kind::Total(Some(f)) => Some(f.item()),
            Kind::Grand => Some("grand"),
            Kind::Blank => Some("blank"),
        };
        set_opt(&mut e, "t", kind.map(str::to_string));
        // The first ones are as in the line before, except the last.
        let same = l.path.iter().zip(before).take_while(|(a, b)| a == b).count();
        let same = if l.kind == Kind::Grand { 0 } else { same.min(l.path.len().saturating_sub(1)) };
        if same > 0 {
            e.set_attr("", "r", same.to_string());
        }
        if let Some(v) = l.value.filter(|v| *v > 0) {
            e.set_attr("", "i", v.to_string());
        }
        for i in &l.path[same..] {
            let mut item = x("x");
            if *i > 0 {
                item.set_attr("", "v", i.to_string());
            }
            e.push(item);
        }
        before = if l.kind == Kind::Grand { &[] } else { &l.path };
        e
    });
    list(name, lines)
}

/// Where the table is, and what its rows and columns are for.
pub fn write_layout(def: &mut Def, l: &Layout, at: CellRef) {
    let range = Range { start: at, end: CellRef::new(at.row + l.height - 1, at.col + l.width - 1) };
    let mut location = def.root.child(ns::X, "location").cloned().unwrap_or_else(|| x("location"));
    location.set_attr("", "ref", range.to_string());
    for (k, v) in [("firstHeaderRow", l.first_header_row), ("firstDataRow", l.first_data_row), ("firstDataCol", l.first_data_col)] {
        location.set_attr("", k, v.to_string());
    }
    for (k, v) in [("rowPageCount", l.page_size.0), ("colPageCount", l.page_size.1)] {
        set_opt(&mut location, k, (v > 0).then(|| v.to_string()));
    }
    let root = &mut def.root;
    root.place(location, ORDER);
    let empty = l.rows.levels.is_empty() && l.cols.levels.is_empty() && def.values.is_empty();
    for (name, side) in [("rowItems", &l.rows), ("colItems", &l.cols)] {
        if empty {
            root.remove_children(ns::X, name);
        } else {
            root.place(items(name, side), ORDER);
        }
    }
    def.range = range;
}

/// Writes which fields go where: the lists of each axis, and each field's own word on it.
pub fn write_axes(def: &mut Def) {
    let fields = |list: &[i64]| list.iter().map(|f| x("field").with_attr("", "x", f.to_string())).collect::<Vec<_>>();
    let (rows, cols) = (fields(&def.rows), fields(&def.cols));
    place_list(&mut def.root, "rowFields", rows);
    place_list(&mut def.root, "colFields", cols);
    let old: Vec<Element> = def.root.child(ns::X, "pageFields").into_iter().flat_map(Element::elements).cloned().collect();
    let pages = def.pages.iter().map(|p| {
        let was = old.iter().find(|e| e.attr("fld") == Some(&p.field.to_string())).cloned();
        let mut e = was.unwrap_or_else(|| x("pageField").with_attr("", "fld", p.field.to_string()).with_attr("", "hier", "-1"));
        set_opt(&mut e, "item", p.item.map(|i| i.to_string()));
        e
    });
    let pages: Vec<Element> = pages.collect();
    place_list(&mut def.root, "pageFields", pages);
    // With fewer than two values, it's where the next one puts them.
    if def.values.len() > 1 {
        set_opt(&mut def.root, "dataOnRows", def.rows.contains(&DATA).then(|| "1".into()));
    }
    let axes: HashMap<usize, &str> = def
        .pages
        .iter()
        .map(|p| (p.field, "axisPage"))
        .chain(def.cols.iter().filter_map(|f| Some((usize::try_from(*f).ok()?, "axisCol"))))
        .chain(def.rows.iter().filter_map(|f| Some((usize::try_from(*f).ok()?, "axisRow"))))
        .collect();
    let values: HashSet<usize> = def.values.iter().map(|v| v.field).collect();
    if let Some(list) = def.root.child_mut(ns::X, "pivotFields") {
        for (i, f) in list.elements_mut().enumerate() {
            set_opt(f, "axis", axes.get(&i).map(|a| a.to_string()));
            set_opt(f, "dataField", values.contains(&i).then(|| "1".into()));
        }
    }
}

/// Writes a field's list of items.
pub fn write_entries(def: &mut Def, field: usize) {
    const FIELD: &[&[&str]] = &[&["items"], &["autoSortScope"], &["extLst"]];
    let shown = &def.fields[field];
    let mut out: Vec<Element> = Vec::new();
    for e in &shown.entries {
        let Entry::Value { at, hidden, folded, missing, calculated, name } = e else { continue };
        let mut i = x("item");
        set_opt(&mut i, "n", name.as_deref().map(office_core::formats::xlsx::escape));
        for (k, on, v) in [("h", *hidden, "1"), ("sd", *folded, "0"), ("m", *missing, "1"), ("f", *calculated, "1")] {
            if on {
                i.set_attr("", k, v);
            }
        }
        i.set_attr("", "x", at.to_string());
        out.push(i);
    }
    if shown.subtotals {
        let functions = shown.functions.iter().map(|f| f.item()).chain(shown.functions.is_empty().then_some("default"));
        out.extend(functions.map(|t| x("item").with_attr("", "t", t)));
    }
    let any = !shown.entries.is_empty();
    if let Some(f) = def.field_mut(field) {
        if any {
            f.place(list("items", out.into_iter()), FIELD);
        } else {
            f.remove_children(ns::X, "items");
        }
    }
}

/// Follows items that changed places in a field's list, wherever the definition refers to them: the
/// cells a format or a chart's color is for, and the column a sort goes by.
pub fn follow_items(root: &mut Element, field: usize, to: &dyn Fn(u32) -> Option<u32>) {
    if root.local == "reference" && root.attr("field").and_then(|f| f.parse().ok()) == Some(field) {
        root.children.retain_mut(|n| {
            let Node::Element(e) = n else { return true };
            if e.local != "x" {
                return true;
            }
            let was = e.attr("v").and_then(|v| v.parse().ok()).unwrap_or(0);
            match to(was) {
                Some(now) => {
                    e.set_attr("", "v", now.to_string());
                    true
                }
                None => false,
            }
        });
        let count = root.elements().filter(|e| e.local == "x").count();
        root.set_attr("", "count", count.to_string());
        return;
    }
    for e in root.elements_mut() {
        if !matches!(e.local.as_str(), "items" | "rowItems" | "colItems" | "location") {
            follow_items(e, field, to);
        }
    }
}

// ---- cells ----

/// What a cell of the table is for, which it keeps wherever the table puts it.
fn hash(parts: impl Hash) -> u64 {
    let mut h = FxHasher::default();
    parts.hash(&mut h);
    h.finish()
}

fn of_level(cache: &Cache, def: &Def, level: Level, item: u32) -> u64 {
    match level {
        Level::Values => hash((0u8, def.values.get(item as usize).map(|v| (&v.name, cache.fields.get(v.field).map(|f| &f.name))))),
        Level::Field(f) => {
            let value = def.fields[f].value(item).and_then(|(at, ..)| cache.listed(f).get(at as usize)).map(Item::same);
            hash((1u8, cache.fields.get(f).map(|f| &f.name), value))
        }
    }
}

fn of_line(cache: &Cache, def: &Def, side: &Side, line: &Line) -> u64 {
    let kind = match line.kind {
        Kind::Item => 0,
        Kind::Total(None) => 1,
        Kind::Total(Some(f)) => 2 + f as u32,
        Kind::Grand => 100,
        Kind::Blank => 101,
    };
    let path: Vec<u64> = match line.kind {
        Kind::Grand => Vec::new(),
        _ => line.path.iter().zip(&side.levels).map(|(i, l)| of_level(cache, def, *l, *i)).collect(),
    };
    let value = line.value.and_then(|v| def.values.get(v)).map(|v| &v.name);
    hash((kind, path, value))
}

/// The cells of a laid out table: which one each is, and which it's alike with.
fn keys(cache: &Cache, def: &Def, l: &Layout) -> Vec<(u64, u64)> {
    let rows: Vec<u64> = l.rows.lines.iter().map(|line| of_line(cache, def, &l.rows, line)).collect();
    let cols: Vec<u64> = l.cols.lines.iter().map(|line| of_line(cache, def, &l.cols, line)).collect();
    // The filters over it come after its own cells.
    let pages = l.pages.iter().map(|p| {
        let field = def.pages.get((p.col / 3 * l.page_size.0 + p.row) as usize).and_then(|p| cache.fields.get(p.field)).map(|f| &f.name);
        (hash((3u8, field, p.col % 3)), hash((3u8, p.col % 3)))
    });
    let line = |list: &[u64], at: u32, first: u32| at.checked_sub(first).and_then(|i| list.get(i as usize)).copied();
    l.cells
        .iter()
        .map(|p| {
            let row = line(&rows, p.row, l.first_data_row);
            let col = line(&cols, p.col, l.first_data_col);
            let grand = |side: &Side, at: u32, first: u32| {
                at.checked_sub(first).and_then(|i| side.lines.get(i as usize)).is_some_and(|l| l.kind == Kind::Grand)
            };
            let total = (grand(&l.rows, p.row, l.first_data_row), grand(&l.cols, p.col, l.first_data_col));
            match p.role {
                Role::Value { value } => {
                    let name = def.values.get(value).map(|v| &v.name);
                    (hash((0u8, row, col, name)), hash((0u8, name, total)))
                }
                Role::Label { field, .. } => {
                    let name = field.and_then(|f| cache.fields.get(f)).map(|f| &f.name);
                    (hash((1u8, row, col, p.row.min(l.first_data_row), p.col.min(l.first_data_col))), hash((1u8, name, total)))
                }
                Role::Box(_) => (hash((4u8, p.row, p.col)), hash((4u8, p.row, p.col))),
                Role::Button | Role::Name | Role::Empty => {
                    let place = (p.row.min(l.first_data_row), p.col.min(l.first_data_col));
                    (hash((2u8, place, row, col, matches!(p.role, Role::Empty))), hash((2u8, matches!(p.role, Role::Button))))
                }
            }
        })
        .chain(pages)
        .collect()
}

/// How the table itself formats a cell.
fn own_format(plain: &CellFormat, styles: &StyleSheet, cache: &Cache, def: &Def, role: &Role) -> CellFormat {
    let mut f = plain.clone();
    let code = |id: u32| styles.number_format(id).to_string();
    if def.on("mergeItem", false) && matches!(role, Role::Label { .. }) {
        f.alignment.horizontal = Some("center".into());
        f.alignment.vertical = Some("center".into());
    }
    match role {
        Role::Empty | Role::Name => {}
        Role::Button => f.pivot_button = true,
        Role::Box(edges) => {
            let line = crate::styles::BorderSide { style: Some("thin".into()), color: Some(Color::rgb(Rgb(0xAB, 0xAB, 0xAB))) };
            let b = &mut f.border;
            for (side, on) in [&mut b.left, &mut b.right, &mut b.top, &mut b.bottom].into_iter().zip(edges) {
                if *on {
                    *side = line.clone();
                }
            }
        }
        Role::Label { field, indent } => {
            let compact = def.on("compact", true);
            if compact && field.is_none_or(|f| def.rows.contains(&(f as i64))) || *indent > 0 {
                f.alignment.horizontal = Some("left".into());
                f.alignment.indent = *indent;
            }
            if let Some(id) = field.and_then(|field| label_format(cache, def, field)) {
                f.number_format = code(id);
            } else if field.is_some_and(|f| cache.listed(f).iter().any(|i| matches!(i, Item::Date(_)))) {
                f.number_format = code(14);
            }
        }
        Role::Value { value } => {
            let v = &def.values[*value];
            if let Some(id) = v.format.filter(|id| *id != 0) {
                f.number_format = code(id);
            }
        }
    }
    f
}

/// `new` with whatever `is` has that `was` didn't: what someone changed about the cell.
fn carry(new: &CellFormat, was: &CellFormat, is: &CellFormat) -> CellFormat {
    let mut out = new.clone();
    macro_rules! each {
        ($($($part:ident).+),*) => {
            $(if is.$($part).+ != was.$($part).+ {
                out.$($part).+ = is.$($part).+.clone();
            })*
        };
    }
    each!(
        number_format,
        font.name,
        font.size,
        font.bold,
        font.italic,
        font.underline,
        font.strike,
        font.color,
        font.vert_align,
        font.scheme,
        fill,
        border.left,
        border.right,
        border.top,
        border.bottom,
        border.diagonal,
        border.diagonal_up,
        border.diagonal_down,
        alignment.horizontal,
        alignment.vertical,
        alignment.wrap,
        alignment.indent,
        alignment.rotation,
        alignment.shrink,
        alignment.reading_order,
        locked,
        hidden,
        pivot_button
    );
    out
}

/// What someone changed about the look of a table's cells: the format each has, and the one the table
/// gave it.
#[derive(Default)]
pub struct Looks {
    cells: HashMap<u64, (u32, u32)>,
    /// The same for all cells alike, for ones that weren't there.
    alike: HashMap<u64, Option<(u32, u32)>>,
}

impl Looks {
    /// Reads them off the table as it is on `s`.
    pub fn read(styles: &mut StyleSheet, s: &Sheet, cache: &Cache, def: &Def, l: &Layout) -> Looks {
        let mut out = Looks::default();
        let mut own = Formats::new(styles);
        let mut seen: HashMap<u64, u32> = HashMap::new();
        let pages = l.pages.iter().zip(page_cells(l, def.range.start));
        let start = def.range.start;
        let own_cells = l.cells.iter().map(|p| (p, CellRef::new(start.row + p.row, start.col + p.col)));
        for ((p, at), (key, alike)) in own_cells.chain(pages).zip(keys(cache, def, l)) {
            let is = s.cell(at).and_then(|c| c.style).unwrap_or(0);
            let was = own.of(styles, cache, def, &p.role);
            let changed = (is != was && !styles.same_format(is, was)).then_some((is, was));
            if let Some(changed) = changed {
                out.cells.insert(key, changed);
            }
            *seen.entry(alike).or_default() += 1;
            out.alike.entry(alike).and_modify(|a| *a = a.filter(|a| changed.is_some_and(|c| c.0 == a.0))).or_insert(changed);
        }
        out.alike.retain(|k, _| seen.get(k).is_some_and(|n| *n > 1));
        out
    }
}

/// The style indexes of the table's own formats.
struct Formats {
    plain: CellFormat,
    known: Vec<(Role, u32)>,
}

impl Formats {
    fn new(styles: &StyleSheet) -> Formats {
        Formats { plain: styles.format(0), known: Vec::new() }
    }

    fn of(&mut self, styles: &mut StyleSheet, cache: &Cache, def: &Def, role: &Role) -> u32 {
        if let Some((_, i)) = self.known.iter().find(|(r, _)| r == role) {
            return *i;
        }
        let i = styles.add(&own_format(&self.plain, styles, cache, def, role));
        self.known.push((*role, i));
        i
    }
}

/// The cells of the table as laid out at `at`, each with its value and style.
pub fn cells(styles: &mut StyleSheet, cache: &Cache, def: &Def, l: &Layout, at: CellRef, looks: &Looks) -> Vec<(CellRef, Value, u32)> {
    let mut own = Formats::new(styles);
    let mut carried: HashMap<(u32, u32, u32), u32> = HashMap::new();
    let mut out = Vec::with_capacity(l.cells.len() + l.pages.len());
    let pages = l.pages.iter().zip(page_cells(l, at));
    let cells = l.cells.iter().map(|p| (p, CellRef::new(at.row + p.row, at.col + p.col)));
    for ((p, at), (key, alike)) in cells.chain(pages).zip(keys(cache, def, l)) {
        let mut style = own.of(styles, cache, def, &p.role);
        if let Some((is, was)) = looks.cells.get(&key).copied().or_else(|| looks.alike.get(&alike).copied().flatten()) {
            style = *carried.entry((style, was, is)).or_insert_with(|| {
                let f = carry(&styles.format(style), &styles.format(was), &styles.format(is));
                styles.add(&f)
            });
        }
        out.push((at, p.value.clone(), style));
    }
    out
}

/// The cells its page fields take, when it's at `at`.
pub fn page_cells(l: &Layout, at: CellRef) -> Vec<CellRef> {
    let Some(top) = at.row.checked_sub(l.page_size.0 + 1).filter(|_| l.page_size.0 > 0) else { return Vec::new() };
    l.pages.iter().map(|p| CellRef::new(top + p.row, at.col + p.col)).collect()
}

/// Reads the lines of an axis back from the definition, for a table that's there already.
pub fn read_side(def: &Def, name: &str, fields: &[i64]) -> Side {
    let levels: Vec<Level> = fields
        .iter()
        .filter(|f| **f != DATA || def.values.len() > 1)
        .map(|f| if *f == DATA { Level::Values } else { Level::Field(*f as usize) })
        .collect();
    let mut before: Vec<u32> = Vec::new();
    let mut lines = Vec::new();
    for i in def.root.child(ns::X, name).into_iter().flat_map(Element::elements) {
        let number = |k: &str| i.attr(k).and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
        let mut path = before[..number("r").min(before.len())].to_vec();
        path.extend(i.elements().map(|x| x.attr("v").and_then(|v| v.parse::<u32>().ok()).unwrap_or(0)));
        path.truncate(levels.len());
        let kind = match i.attr("t") {
            None | Some("data") => Kind::Item,
            Some("default") => Kind::Total(None),
            Some("grand") => Kind::Grand,
            Some("blank") => Kind::Blank,
            Some(t) => Kind::Total(Fun::ALL.into_iter().find(|f| f.item() == t)),
        };
        // Older versions say which value only by its place in the path.
        let value = levels.iter().position(|l| *l == Level::Values).map(|at| match (&kind, path.get(at)) {
            (Kind::Item | Kind::Total(_), Some(v)) => *v as usize,
            _ => number("i"),
        });
        before = path.clone();
        lines.push(Line::read(kind, path, value));
    }
    if lines.is_empty() {
        lines.push(Line::read(Kind::Item, Vec::new(), None));
    }
    Side::read(levels, lines)
}
