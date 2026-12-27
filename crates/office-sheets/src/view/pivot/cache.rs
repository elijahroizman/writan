//! A pivot cache: the copy of the source a pivot table is worked out from. Its definition lists the
//! fields, each with the different values it has, and its records say which of those each source row
//! has. Several pivot tables can share one, so a value's place in a field's list never changes: a
//! refresh adds what's new at the end, as Excel does.

use std::collections::HashMap;
use std::sync::Arc;

use office_core::model::Value;
use office_core::opc::Package;
use office_core::units::parse_bool;
use office_core::xml::stream::{for_each_element, parse_hollow};
use office_core::xml::{ns, Element};

use super::group::Group;
use crate::dates::{self, DateSystem, DateTime};
use crate::view::sort::Key;

/// The days between the first days of Excel's two date systems.
const SYSTEMS_APART: f64 = 1462.0;

/// One value of a field.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Blank,
    Number(f64),
    /// A serial number in the workbook's date system.
    Date(f64),
    Text(Arc<str>),
    Bool(bool),
    Error(Box<str>),
}

/// What tells two values of a field apart. As in Excel, case doesn't.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Same {
    Blank,
    Number(u64),
    Date(u64),
    Text(String),
    Bool(bool),
    Error(Box<str>),
}

impl Item {
    pub fn same(&self) -> Same {
        // 0 and -0 are one value.
        let bits = |n: f64| (n + 0.0).to_bits();
        match self {
            Item::Blank => Same::Blank,
            Item::Number(n) => Same::Number(bits(*n)),
            Item::Date(n) => Same::Date(bits(*n)),
            Item::Text(t) => Same::Text(t.to_lowercase()),
            Item::Bool(b) => Same::Bool(*b),
            Item::Error(e) => Same::Error(e.clone()),
        }
    }

    pub fn number(&self) -> Option<f64> {
        match self {
            Item::Number(n) | Item::Date(n) => Some(*n),
            _ => None,
        }
    }

    pub fn value(&self) -> Value {
        match self {
            Item::Blank => Value::Empty,
            Item::Number(n) | Item::Date(n) => Value::Number(*n),
            Item::Text(t) => Value::Text(t.clone()),
            Item::Bool(b) => Value::Bool(*b),
            Item::Error(e) => Value::Error(e.clone()),
        }
    }

    /// How sorting compares it.
    pub(in crate::view) fn key(&self) -> Key {
        Key::new(&self.value())
    }

    /// Reads `<s v="…"/>`, `<n>`, `<d>`, `<b>`, `<e>` or `<m/>`.
    pub fn read(e: &Element, system: DateSystem) -> Item {
        Item::parse(&e.local, e.attr("v").unwrap_or_default(), system)
    }

    fn parse(kind: &str, v: &str, system: DateSystem) -> Item {
        match kind {
            "n" => v.parse().map_or(Item::Blank, Item::Number),
            "d" => read_date(v, system).map_or_else(|| Item::Text(v.into()), Item::Date),
            "b" => Item::Bool(parse_bool(v) == Some(true)),
            "e" => Item::Error(v.into()),
            "s" => Item::Text(office_core::formats::xlsx::unescape(v).into()),
            _ => Item::Blank,
        }
    }

    fn tag(&self) -> &'static str {
        match self {
            Item::Blank => "m",
            Item::Number(_) => "n",
            Item::Date(_) => "d",
            Item::Text(_) => "s",
            Item::Bool(_) => "b",
            Item::Error(_) => "e",
        }
    }

    fn text(&self, system: DateSystem) -> Option<String> {
        Some(match self {
            Item::Blank => return None,
            Item::Number(n) => office_core::model::format_number(*n),
            Item::Date(n) => write_date(*n, system),
            Item::Text(t) => office_core::formats::xlsx::escape(t),
            Item::Bool(b) => if *b { "1" } else { "0" }.into(),
            Item::Error(e) => e.to_string(),
        })
    }

    pub fn write(&self, system: DateSystem) -> Element {
        let e = Element::new(ns::X, self.tag());
        match self.text(system) {
            Some(v) => e.with_attr("", "v", v),
            None => e,
        }
    }
}

/// `2026-01-31T09:30:00` as a serial number. The cache counts days from 30 December 1899 without the
/// day in 1900 that never was.
pub fn read_date(v: &str, system: DateSystem) -> Option<f64> {
    let (day, time) = v.split_once('T').unwrap_or((v, ""));
    let mut parts = day.splitn(3, '-').map(|p| p.parse::<u32>().ok());
    let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || year > 9999 {
        return None;
    }
    let mut dt = DateTime::date(year as i32, month, day);
    let mut clock = time.trim_end_matches('Z').splitn(3, ':');
    let mut next = || clock.next().and_then(|p| p.parse::<f64>().ok()).unwrap_or(0.0);
    (dt.hour, dt.minute) = (next() as u32, next() as u32);
    dt.second = next() as u32;
    let since_1904 = dates::to_serial(dt, DateSystem::From1904);
    Some(if system == DateSystem::From1904 { since_1904 } else { since_1904 + SYSTEMS_APART })
}

pub fn write_date(serial: f64, system: DateSystem) -> String {
    // To the second, as Excel does.
    let seconds = (serial * 86_400.0).round();
    let serial = seconds / 86_400.0;
    let early = system == DateSystem::From1900 && serial < 61.0;
    let dt = if early && serial < 2.0 {
        dates::from_serial(serial.max(0.0), system).map(|t| DateTime { year: 1899, month: 12, day: 30 + serial.max(0.0) as u32, ..t })
    } else {
        dates::from_serial(if early { serial - 1.0 } else { serial }, system)
    };
    let dt = dt.unwrap_or_else(|| DateTime::date(1899, 12, 30));
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", dt.year, dt.month, dt.day, dt.hour, dt.minute, dt.second)
}

/// What each record has in one field.
#[derive(Clone, Debug)]
pub enum Column {
    /// The place of each one's value in the field's list.
    Shared(Vec<u32>),
    /// The values themselves, for a field nothing has listed yet.
    Own(Vec<Item>),
    /// None: the field is a calculation, or a group of another's.
    None,
}

#[derive(Clone, Debug)]
pub struct Field {
    pub name: String,
    /// The number format of its values, as the style sheet numbers them.
    pub format: u32,
    /// What a calculated field works out.
    pub formula: Option<String>,
    /// Its different values, where something needs the list.
    pub items: Vec<Item>,
    /// The places of those that are calculated from others, and no record has.
    pub calculated: Vec<u32>,
    pub group: Option<Group>,
    pub column: Column,
    /// Whether it's one of the source's columns.
    pub database: bool,
    /// Whether what it says in the definition isn't what the file has.
    changed: bool,
}

pub struct Cache {
    pub root: Element,
    pub fields: Vec<Field>,
    pub records: usize,
    /// Whether the file keeps the records. Without them only a refresh can work anything out.
    pub has_records: bool,
    pub system: DateSystem,
    /// The workbook's own number formats.
    pub codes: HashMap<u32, String>,
}

fn number<T: std::str::FromStr>(e: &Element, k: &str) -> Option<T> {
    e.attr(k)?.parse().ok()
}

impl Cache {
    /// Reads a cache from its definition's part, with its records.
    pub fn read(pkg: &Package, part: &str, excel: Option<&crate::Excel>) -> Result<Cache, String> {
        let mut cache = Cache::read_definition(pkg, part, excel)?;
        let records = pkg.related(part, "pivotCacheRecords").ok().and_then(|r| r.into_iter().next()).map(|(_, p)| p);
        if let Some(bytes) = records.and_then(|p| pkg.xml_bytes_uncached(&p).ok()) {
            cache.read_records(&bytes)?;
        }
        Ok(cache)
    }

    /// Reads a cache without its records, which is quick however many there are.
    pub fn read_definition(pkg: &Package, part: &str, excel: Option<&crate::Excel>) -> Result<Cache, String> {
        let system = excel.map(|x| x.date_system).unwrap_or_default();
        let codes = excel.map(|x| x.styles.own_formats().iter().cloned().collect()).unwrap_or_default();
        let root = pkg.xml(part).map_err(|e| e.to_string())?.root;
        let mut fields: Vec<Field> = Vec::new();
        for f in root.child(ns::X, "cacheFields").into_iter().flat_map(|l| l.children_named(ns::X, "cacheField")) {
            let shared = f.child(ns::X, "sharedItems");
            let items = shared.map(|l| l.elements().map(|e| Item::read(e, system)).collect());
            let made = shared.into_iter().flat_map(Element::elements).enumerate();
            let made = made.filter(|(_, e)| e.attr("f").and_then(parse_bool) == Some(true)).map(|(i, _)| i as u32);
            let database = f.attr("databaseField").and_then(parse_bool) != Some(false);
            fields.push(Field {
                name: office_core::formats::xlsx::unescape(f.attr("name").unwrap_or_default()),
                format: number(f, "numFmtId").unwrap_or(0),
                formula: f.attr("formula").map(str::to_string),
                items: items.unwrap_or_default(),
                calculated: made.collect(),
                group: f.child(ns::X, "fieldGroup").and_then(|g| Group::read(g, system)),
                column: Column::None,
                database,
                changed: false,
            });
        }
        Ok(Cache { root, fields, records: 0, has_records: false, system, codes })
    }

    /// What the definition sums up about a field's values, such as `containsNumber`.
    pub fn says(&self, field: usize, what: &str) -> Option<bool> {
        let list = self.root.child(ns::X, "cacheFields")?.elements().nth(field)?.child(ns::X, "sharedItems")?;
        list.attr(what).and_then(parse_bool)
    }

    /// Whether it's from an OLAP cube or the data model, which only their server can work out.
    pub fn is_olap(&self) -> bool {
        self.root.child(ns::X, "cacheHierarchies").is_some()
    }

    fn read_records(&mut self, bytes: &[u8]) -> Result<(), String> {
        let system = self.system;
        let hollow = parse_hollow(bytes, None)?;
        let own: Vec<usize> = (0..self.fields.len()).filter(|&i| self.fields[i].database).collect();
        let mut columns: Vec<Column> = own
            .iter()
            .map(|&i| if self.fields[i].items.is_empty() { Column::Own(Vec::new()) } else { Column::Shared(Vec::new()) })
            .collect();
        // For a value of its own that a record has in a field with a list.
        let mut known: Vec<Option<HashMap<Same, u32>>> = vec![None; own.len()];
        let fields = &mut self.fields;
        let mut put = |at: usize, column: &mut Column, kind: &str, v: &str| match column {
            Column::Shared(places) if kind == "x" => places.push(v.parse().unwrap_or(0)),
            Column::Shared(places) => {
                let field = &mut fields[own[at]];
                let known = known[at].get_or_insert_with(|| places_of(&field.items));
                let listed = field.items.len();
                places.push(place_of(&mut field.items, known, Item::parse(kind, v, system)));
                // Its list has to have it once the records are written with places in that.
                field.changed |= field.items.len() > listed;
            }
            Column::Own(values) => values.push(Item::parse(kind, v, system)),
            Column::None => {}
        };
        let mut count = 0usize;
        for_each_element(hollow.inner.as_deref().unwrap_or_default(), |record| {
            let mut tags = Tags(record).skip(1);
            for (at, column) in columns.iter_mut().enumerate() {
                // A short record has nothing in the rest.
                let (kind, v) = tags.next().unwrap_or(("m", "".into()));
                put(at, column, kind, &v);
            }
            count += 1;
            Ok(())
        })?;
        for (i, column) in own.into_iter().zip(columns) {
            self.fields[i].column = column;
        }
        self.records = count;
        self.has_records = true;
        Ok(())
    }

    /// Gives a field a list of its different values, which it needs to be put on an axis. Whether it
    /// had none.
    pub fn share(&mut self, field: usize) -> bool {
        let Some(f) = self.fields.get_mut(field) else { return false };
        let Column::Own(values) = &mut f.column else { return false };
        let values = std::mem::take(values);
        let mut places = HashMap::new();
        let places: Vec<u32> = values.into_iter().map(|v| place_of(&mut f.items, &mut places, v)).collect();
        f.column = Column::Shared(places);
        f.changed = true;
        true
    }

    /// What a record has in a field of the source.
    pub fn value(&self, field: usize, record: usize) -> &Item {
        match self.fields.get(field).map(|f| (&f.column, f)) {
            Some((Column::Shared(places), f)) => places.get(record).and_then(|&i| f.items.get(i as usize)).unwrap_or(&Item::Blank),
            Some((Column::Own(values), _)) => values.get(record).unwrap_or(&Item::Blank),
            _ => &Item::Blank,
        }
    }

    /// The values a pivot table lists for a field: its groups if it has any.
    pub fn listed(&self, field: usize) -> &[Item] {
        let Some(f) = self.fields.get(field) else { return &[] };
        match &f.group {
            Some(g) if !g.items.is_empty() => &g.items,
            _ => &f.items,
        }
    }

    /// Which of [`Self::listed`] each record has.
    pub fn places(&self, field: usize) -> Vec<u32> {
        self.places_in(field, 0)
    }

    fn places_in(&self, field: usize, depth: usize) -> Vec<u32> {
        let Some(f) = self.fields.get(field).filter(|_| depth < 16) else { return vec![0; self.records] };
        let raw = |f: &Field| match &f.column {
            Column::Shared(places) => places.clone(),
            _ => vec![0; self.records],
        };
        match &f.group {
            Some(g) if !g.items.is_empty() => {
                if let Some(map) = g.discrete() {
                    let under = if g.base == field { raw(f) } else { self.places_in(g.base, depth + 1) };
                    return under.into_iter().map(|i| map.get(i as usize).copied().unwrap_or(0)).collect();
                }
                // Each different value once: there are often far fewer than records.
                let base = self.fields.get(g.base).unwrap_or(f);
                match &base.column {
                    Column::Shared(places) => {
                        let of: Vec<u32> = base.items.iter().map(|v| g.place(v, self.system)).collect();
                        places.iter().map(|&i| of.get(i as usize).copied().unwrap_or(0)).collect()
                    }
                    Column::Own(values) => values.iter().map(|v| g.place(v, self.system)).collect(),
                    Column::None => vec![0; self.records],
                }
            }
            _ => raw(f),
        }
    }

    /// Whether anything differs from what the file has.
    pub fn is_changed(&self) -> bool {
        self.fields.iter().any(|f| f.changed)
    }

    /// Takes a new source: each column's name, number format and values. A field keeps its place and its
    /// list when a column of its name is still there. Gives where each old field is now, `None` for one
    /// that's gone, and whether the records differ.
    pub fn refresh(&mut self, columns: Vec<(String, u32, Vec<Item>)>) -> (Vec<Option<usize>>, bool) {
        let was = (self.fields.iter().filter(|f| f.database).count(), self.records, self.has_records);
        let mut differs = false;
        let records = columns.first().map_or(0, |c| c.2.len());
        let mut old: Vec<Option<Field>> = std::mem::take(&mut self.fields).into_iter().map(Some).collect();
        let mut at: Vec<Option<usize>> = vec![None; old.len()];
        for (name, format, values) in columns {
            let is = |f: &Option<Field>| f.as_ref().is_some_and(|f| f.database && f.name.to_lowercase() == name.to_lowercase());
            let found = old.iter().position(is);
            let new = found.is_none();
            let mut field = match found {
                Some(i) => {
                    at[i] = Some(self.fields.len());
                    old[i].take().unwrap()
                }
                None => Field {
                    name: String::new(),
                    format: 0,
                    formula: None,
                    items: Vec::new(),
                    calculated: Vec::new(),
                    group: None,
                    column: Column::None,
                    database: true,
                    changed: true,
                },
            };
            let listed = !field.items.is_empty() || field.group.is_some();
            let same = field.column.is(&values, &field.items) && field.name == name;
            if !same {
                (field.changed, differs) = (true, true);
                field.column = Column::Own(values);
                if listed {
                    let Column::Own(values) = std::mem::replace(&mut field.column, Column::None) else { unreachable!() };
                    let items = &mut field.items;
                    let mut places = places_of(items);
                    field.column = Column::Shared(values.into_iter().map(|v| place_of(items, &mut places, v)).collect());
                }
            }
            if new {
                field.format = format;
            }
            field.name = name;
            self.fields.push(field);
        }
        // Calculations and groups stay, after the source's columns, while what they're of does.
        for i in 0..old.len() {
            let Some(mut f) = old[i].take().filter(|f| !f.database) else { continue };
            if let Some(g) = &mut f.group {
                let Some(base) = at.get(g.base).copied().flatten() else { continue };
                if base != g.base {
                    (g.base, f.changed) = (base, true);
                }
            }
            at[i] = Some(self.fields.len());
            self.fields.push(f);
        }
        for f in &mut self.fields {
            if let Some(parent) = f.group.as_ref().and_then(|g| g.parent) {
                let now = at.get(parent).copied().flatten();
                if now != Some(parent) {
                    f.group.as_mut().unwrap().parent = now;
                    f.changed = true;
                }
            }
        }
        self.records = records;
        self.has_records = true;
        self.regroup();
        // A column that moved or went changes every record.
        differs |= was != (self.fields.iter().filter(|f| f.database).count(), records, true)
            || at.iter().enumerate().any(|(i, now)| *now != Some(i));
        (at, differs)
    }

    /// Lets groups take in what the source has now: a range that starts and ends with it, and a
    /// value in no group.
    fn regroup(&mut self) {
        for i in 0..self.fields.len() {
            let Some(mut g) = self.fields[i].group.clone() else { continue };
            let base = g.base;
            if g.discrete().is_some() {
                let under: Vec<Item> = if base == i { self.fields[i].items.clone() } else { self.listed(base).to_vec() };
                g.take_in(&under);
            } else {
                g.fit(self.fields.get(base).map(|f| f.items.as_slice()).unwrap_or_default(), self.used(base), self.system);
            }
            if Some(&g) != self.fields[i].group.as_ref() {
                self.fields[i].group = Some(g);
                self.fields[i].changed = true;
            }
        }
    }

    /// Which of a field's own values some record has.
    pub fn used(&self, field: usize) -> Vec<bool> {
        let Some(f) = self.fields.get(field) else { return Vec::new() };
        let mut used = vec![false; f.items.len()];
        if let Column::Shared(places) = &f.column {
            for &p in places {
                if let Some(u) = used.get_mut(p as usize) {
                    *u = true;
                }
            }
        }
        used
    }

    /// The items worked out from others: the field each is of, its place there, and its formula.
    pub fn calculated_items(&self) -> Vec<(usize, u32, String)> {
        let list = self.root.child(ns::X, "calculatedItems").into_iter().flat_map(Element::elements);
        let one = |c: &Element| {
            let mut on = c.child(ns::X, "pivotArea")?.child(ns::X, "references")?.elements();
            // One for only some of the others' items isn't one Writan knows.
            let (of, None) = (on.next()?, on.next()) else { return None };
            Some((number(of, "field")?, number(of.child(ns::X, "x")?, "v").unwrap_or(0), c.attr("formula")?.to_string()))
        };
        list.filter_map(one).filter(|(f, ..)| *f < self.fields.len()).collect()
    }

    /// Writes those again.
    pub fn set_calculated_items(&mut self, items: &[(usize, u32, String)]) {
        let x = |n: &str| Element::new(ns::X, n);
        self.root.remove_children(ns::X, "calculatedItems");
        if items.is_empty() {
            return;
        }
        let mut list = x("calculatedItems").with_attr("", "count", items.len().to_string());
        for (field, item, formula) in items {
            let of = x("reference").with_attr("", "field", field.to_string()).with_attr("", "count", "1");
            let of = of.with_child(x("x").with_attr("", "v", item.to_string()));
            let area = x("pivotArea").with_attr("", "cacheIndex", "1").with_attr("", "outline", "0").with_attr("", "fieldPosition", "0");
            let area = area.with_child(x("references").with_attr("", "count", "1").with_child(of));
            list.push(x("calculatedItem").with_attr("", "formula", formula).with_child(area));
        }
        self.root.place(list, DEFINITION);
    }

    /// Marks a field as different from what the file says of it.
    pub fn touch(&mut self, field: usize) {
        if let Some(f) = self.fields.get_mut(field) {
            f.changed = true;
        }
    }

    /// Adds a field that's a calculation, or a group of another's values.
    pub fn add(&mut self, name: String, formula: Option<String>, group: Option<Group>) -> usize {
        self.fields.push(Field {
            name,
            format: 0,
            formula,
            items: Vec::new(),
            calculated: Vec::new(),
            group,
            column: Column::None,
            database: false,
            changed: true,
        });
        self.fields.len() - 1
    }

    /// Writes what changed into the definition.
    pub fn write_definition(&mut self) {
        let old: Vec<Element> =
            self.root.child(ns::X, "cacheFields").map(|l| l.children_named(ns::X, "cacheField").cloned().collect()).unwrap_or_default();
        let mut list = Element::new(ns::X, "cacheFields").with_attr("", "count", self.fields.len().to_string());
        for i in 0..self.fields.len() {
            let f = &self.fields[i];
            let was = old.iter().find(|e| e.attr("name").is_some_and(|n| office_core::formats::xlsx::unescape(n) == f.name));
            if let Some(was) = was.filter(|_| !f.changed) {
                list.push(was.clone());
                continue;
            }
            let mut e = was.cloned().unwrap_or_else(|| Element::new(ns::X, "cacheField"));
            e.set_attr("", "name", office_core::formats::xlsx::escape(&f.name));
            e.set_attr("", "numFmtId", f.format.to_string());
            office_core::formats::dml::set_opt(&mut e, "formula", f.formula.clone());
            office_core::formats::dml::set_opt(&mut e, "databaseField", (!f.database).then(|| "0".to_string()));
            const ORDER: &[&[&str]] = &[&["sharedItems"], &["fieldGroup"], &["mpMap"], &["extLst"]];
            if f.database {
                e.place(self.shared_items(i), ORDER);
            }
            e.remove_children(ns::X, "fieldGroup");
            if let Some(g) = &f.group {
                e.place(g.write(self.system), ORDER);
            }
            list.push(e);
        }
        for f in &mut self.fields {
            f.changed = false;
        }
        self.root.place(list, DEFINITION);
        if self.has_records {
            self.root.set_attr("", "recordCount", self.records.to_string());
        }
    }

    /// The list of a field's values, with what Excel sums up about them.
    fn shared_items(&self, field: usize) -> Element {
        let f = &self.fields[field];
        let mut list = summary(f.column.values(&f.items), self.system);
        if !f.items.is_empty() {
            list.set_attr("", "count", f.items.len().to_string());
            let used = self.used(field);
            for (i, (item, used)) in f.items.iter().zip(used).enumerate() {
                let mut e = item.write(self.system);
                if f.calculated.contains(&(i as u32)) {
                    e.set_attr("", "f", "1");
                } else if !used {
                    e.set_attr("", "u", "1");
                }
                list.push(e);
            }
        }
        if f.column.values(&f.items).into_iter().any(is_long) {
            list.set_attr("", "longText", "1");
        }
        list
    }

    /// The part with the records.
    pub fn write_records(&self) -> Vec<u8> {
        use std::fmt::Write;
        let mut out = String::with_capacity(self.records * self.fields.len() * 12 + 256);
        out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n");
        let _ = write!(
            out,
            "<pivotCacheRecords xmlns=\"{}\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" count=\"{}\">",
            ns::X,
            self.records
        );
        for r in 0..self.records {
            out.push_str("<r>");
            for f in self.fields.iter().filter(|f| f.database) {
                match &f.column {
                    Column::Shared(places) => {
                        let _ = write!(out, "<x v=\"{}\"/>", places.get(r).copied().unwrap_or(0));
                    }
                    Column::Own(values) => {
                        let v = values.get(r).unwrap_or(&Item::Blank);
                        out.push('<');
                        out.push_str(v.tag());
                        if let Some(text) = v.text(self.system) {
                            out.push_str(" v=\"");
                            office_core::xml::escape_attr(&text, &mut out);
                            out.push('"');
                        }
                        out.push_str("/>");
                    }
                    Column::None => out.push_str("<m/>"),
                }
            }
            out.push_str("</r>");
        }
        out.push_str("</pivotCacheRecords>");
        out.into_bytes()
    }
}

/// A cache definition's children, in the order Excel needs them.
pub const DEFINITION: &[&[&str]] = &[
    &["cacheSource"],
    &["cacheFields"],
    &["cacheHierarchies"],
    &["kpis"],
    &["tupleCache"],
    &["calculatedItems"],
    &["calculatedMembers"],
    &["dimensions"],
    &["measureGroups"],
    &["maps"],
    &["extLst"],
];

/// Excel says when a value is longer than 255 characters.
fn is_long(v: &Item) -> bool {
    matches!(v, Item::Text(t) if t.len() > 255 && t.chars().count() > 255)
}

impl Column {
    fn values<'a>(&'a self, items: &'a [Item]) -> Vec<&'a Item> {
        match self {
            // Each once is enough.
            Column::Shared(places) => {
                let mut used = vec![false; items.len()];
                places.iter().for_each(|&p| {
                    if let Some(u) = used.get_mut(p as usize) {
                        *u = true;
                    }
                });
                items.iter().zip(used).filter(|(_, used)| *used).map(|(v, _)| v).collect()
            }
            Column::Own(values) => values.iter().collect(),
            Column::None => Vec::new(),
        }
    }

    /// Whether it holds just these values already.
    fn is(&self, values: &[Item], items: &[Item]) -> bool {
        match self {
            Column::Shared(places) => {
                places.len() == values.len() && places.iter().zip(values).all(|(&p, v)| items.get(p as usize).is_some_and(|i| i == v))
            }
            Column::Own(own) => own == values,
            Column::None => false,
        }
    }
}

/// `sharedItems` without the items: which kinds of values there are, and the least and most of them.
fn summary(values: Vec<&Item>, system: DateSystem) -> Element {
    let mut e = Element::new(ns::X, "sharedItems");
    let any = |f: fn(&Item) -> bool| values.iter().any(|v| f(v));
    let (blank, text) = (any(|v| matches!(v, Item::Blank)), any(|v| matches!(v, Item::Text(_))));
    let (date, number) = (any(|v| matches!(v, Item::Date(_))), any(|v| matches!(v, Item::Number(_))));
    let other = any(|v| matches!(v, Item::Bool(_) | Item::Error(_)));
    let mut set = |k: &str, v: String| e.set_attr("", k, v);
    // Text, logical values and errors count as text. So does a blank, for the first of these.
    let texts = text || other;
    if !(texts || blank) && (date || number) {
        set("containsSemiMixedTypes", "0".into());
    }
    if !texts && !number && (date || blank) {
        set("containsNonDate", "0".into());
    }
    if date {
        set("containsDate", "1".into());
    }
    if !texts && (date || number || blank) {
        set("containsString", "0".into());
    }
    if blank {
        set("containsBlank", "1".into());
    }
    if [texts, date, number].iter().filter(|k| **k).count() > 1 {
        set("containsMixedTypes", "1".into());
    }
    let numbers: Vec<f64> = values.iter().filter_map(|v| v.number()).collect();
    let (min, max) = numbers.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &n| (a.min(n), b.max(n)));
    if date {
        // Numbers among dates count as dates.
        set("minDate", write_date(min, system));
        // The day after a last date with no time of day.
        set("maxDate", write_date(if max.fract() == 0.0 { max + 1.0 } else { max }, system));
    } else if number {
        set("containsNumber", "1".into());
        if numbers.iter().all(|n| n.fract() == 0.0) {
            set("containsInteger", "1".into());
        }
        set("minValue", office_core::model::format_number(min));
        set("maxValue", office_core::model::format_number(max));
    }
    e
}

fn places_of(items: &[Item]) -> HashMap<Same, u32> {
    let mut places = HashMap::with_capacity(items.len());
    for (i, v) in items.iter().enumerate() {
        places.entry(v.same()).or_insert(i as u32);
    }
    places
}

fn place_of(items: &mut Vec<Item>, places: &mut HashMap<Same, u32>, v: Item) -> u32 {
    *places.entry(v.same()).or_insert_with(|| {
        items.push(v);
        items.len() as u32 - 1
    })
}

/// The tags of a record's source text, each with its name and its `v`.
struct Tags<'a>(&'a str);

impl<'a> Iterator for Tags<'a> {
    type Item = (&'a str, std::borrow::Cow<'a, str>);

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let open = self.0.find('<')?;
            let rest = &self.0[open + 1..];
            // An attribute can hold a `>`.
            let mut quote = None;
            let end = rest.bytes().position(|b| match quote {
                Some(q) => {
                    if b == q {
                        quote = None;
                    }
                    false
                }
                None if b == b'"' || b == b'\'' => {
                    quote = Some(b);
                    false
                }
                None => b == b'>',
            })?;
            let tag = &rest[..end];
            self.0 = &rest[end + 1..];
            if tag.starts_with(['/', '?', '!']) {
                continue;
            }
            let name_end = tag.find(|c: char| c.is_whitespace() || c == '/').unwrap_or(tag.len());
            let name = tag[..name_end].rsplit(':').next().unwrap_or_default();
            return Some((name, attribute(&tag[name_end..]).unwrap_or_default()));
        }
    }
}

/// The value of `v` among a tag's attributes.
fn attribute(attrs: &str) -> Option<std::borrow::Cow<'_, str>> {
    let mut rest = attrs;
    loop {
        rest = rest.trim_start();
        let eq = rest.find('=')?;
        let name = rest[..eq].trim_end();
        let value = rest[eq + 1..].trim_start();
        let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let end = value[1..].find(quote)?;
        if name == "v" {
            let raw = &value[1..=end];
            return Some(if raw.contains(['&', '\n', '\t', '\r']) {
                // Anything out of the ordinary is the XML reader's to read.
                let text = format!("<_ v={quote}{raw}{quote}/>");
                office_core::xml::parse_element(&text).ok()?.attr("v")?.to_string().into()
            } else {
                raw.into()
            });
        }
        rest = &value[end + 2..];
    }
}
