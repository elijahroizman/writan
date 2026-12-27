//! A pivot table's definition: which fields go where, what each lists, and how it all shows. The
//! markup stays the one copy of it, so what Writan doesn't know is kept, and this reads it.

use office_core::model::Range;
use office_core::units::parse_bool;
use office_core::xml::{ns, Element};

/// What stands for the values among an axis's fields.
pub const DATA: i64 = -2;
/// The same as a filter or a sort refers to it.
pub const DATA_REF: u32 = u32::MAX - 1;
pub const X14: &str = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";
/// Where Excel 2010 and later keep more about a table, a field and a value.
pub const TABLE_EXT: &str = "{962EF5D1-5CA2-4c93-8EF4-DBF5C05439D2}";
pub const FIELD_EXT: &str = "{2946ED86-A175-432a-8AC1-64E0C546D7DE}";
pub const VALUE_EXT: &str = "{E15A36E0-9728-4e99-A89B-3F7291B0FE68}";
/// The item before or after, as `baseItem` says it.
pub const PREVIOUS: u32 = 1_048_828;
pub const NEXT: u32 = 1_048_829;

/// How values are summarized.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Fun {
    #[default]
    Sum,
    Count,
    Average,
    Max,
    Min,
    Product,
    CountNums,
    StdDev,
    StdDevP,
    Var,
    VarP,
}

impl Fun {
    pub const ALL: [Fun; 11] = [
        Fun::Sum,
        Fun::Count,
        Fun::Average,
        Fun::Max,
        Fun::Min,
        Fun::Product,
        Fun::CountNums,
        Fun::StdDev,
        Fun::StdDevP,
        Fun::Var,
        Fun::VarP,
    ];

    /// As a value field, a subtotal's item, and a field's attribute say it, and what its totals are called.
    fn names(self) -> (&'static str, &'static str, &'static str, &'static str) {
        match self {
            Fun::Sum => ("sum", "sum", "sumSubtotal", "Sum"),
            Fun::Count => ("count", "countA", "countASubtotal", "Count"),
            Fun::Average => ("average", "avg", "avgSubtotal", "Average"),
            Fun::Max => ("max", "max", "maxSubtotal", "Max"),
            Fun::Min => ("min", "min", "minSubtotal", "Min"),
            Fun::Product => ("product", "product", "productSubtotal", "Product"),
            Fun::CountNums => ("countNums", "count", "countSubtotal", "Count"),
            Fun::StdDev => ("stdDev", "stdDev", "stdDevSubtotal", "StdDev"),
            Fun::StdDevP => ("stdDevp", "stdDevP", "stdDevPSubtotal", "StdDevp"),
            Fun::Var => ("var", "var", "varSubtotal", "Var"),
            Fun::VarP => ("varp", "varP", "varPSubtotal", "Varp"),
        }
    }

    pub fn attr(self) -> &'static str {
        self.names().0
    }

    pub fn item(self) -> &'static str {
        self.names().1
    }

    pub fn flag(self) -> &'static str {
        self.names().2
    }

    pub fn label(self) -> &'static str {
        self.names().3
    }
}

/// How values show: as they are, or against others.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShowAs {
    #[default]
    Normal,
    Difference,
    Percent,
    PercentDiff,
    RunTotal,
    PercentOfRow,
    PercentOfCol,
    PercentOfTotal,
    Index,
    PercentOfParent,
    PercentOfParentRow,
    PercentOfParentCol,
    PercentOfRunningTotal,
    RankAscending,
    RankDescending,
}

impl ShowAs {
    const ALL: [(ShowAs, &'static str); 15] = [
        (ShowAs::Normal, "normal"),
        (ShowAs::Difference, "difference"),
        (ShowAs::Percent, "percent"),
        (ShowAs::PercentDiff, "percentDiff"),
        (ShowAs::RunTotal, "runTotal"),
        (ShowAs::PercentOfRow, "percentOfRow"),
        (ShowAs::PercentOfCol, "percentOfCol"),
        (ShowAs::PercentOfTotal, "percentOfTotal"),
        (ShowAs::Index, "index"),
        (ShowAs::PercentOfParent, "percentOfParent"),
        (ShowAs::PercentOfParentRow, "percentOfParentRow"),
        (ShowAs::PercentOfParentCol, "percentOfParentCol"),
        (ShowAs::PercentOfRunningTotal, "percentOfRunningTotal"),
        (ShowAs::RankAscending, "rankAscending"),
        (ShowAs::RankDescending, "rankDescending"),
    ];

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(s, _)| *s == self).map_or("normal", |(_, n)| n)
    }

    /// Whether only Excel 2010 and later have it.
    pub fn is_new(self) -> bool {
        Self::ALL.iter().position(|(s, _)| *s == self).is_some_and(|i| i > 8)
    }

    /// Whether it's against an item or along a field.
    pub fn has_base(self) -> bool {
        matches!(
            self,
            ShowAs::Difference
                | ShowAs::Percent
                | ShowAs::PercentDiff
                | ShowAs::RunTotal
                | ShowAs::PercentOfParent
                | ShowAs::PercentOfRunningTotal
                | ShowAs::RankAscending
                | ShowAs::RankDescending
        )
    }

    pub fn is_percent(self) -> bool {
        self.name().starts_with("percent")
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Axis {
    Row,
    Col,
    Page,
}

/// One entry of a field's list.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    /// One of the values the cache lists for the field.
    Value { at: u32, hidden: bool, folded: bool, missing: bool, calculated: bool, name: Option<String> },
    /// Where a subtotal goes, which says nothing more than the field's own attributes.
    Total,
}

/// What a field's items are ordered by, when it isn't by hand.
#[derive(Clone, Debug, PartialEq)]
pub struct Sort {
    pub down: bool,
    /// By this value rather than by their own names, in the column (or row) of these items.
    pub by: Option<(usize, Vec<(usize, u32)>)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub axis: Option<Axis>,
    pub is_value: bool,
    pub name: Option<String>,
    pub entries: Vec<Entry>,
    /// The functions its subtotals use; none means each value's own.
    pub functions: Vec<Fun>,
    pub subtotals: bool,
    pub compact: bool,
    pub outline: bool,
    /// Whether its subtotal is on the item's own row, above what it sums.
    pub top: bool,
    pub blank_row: bool,
    /// Whether items without data show too.
    pub all: bool,
    pub repeat: bool,
    pub sort: Option<Sort>,
    pub several: bool,
    pub format: Option<u32>,
    pub total_name: Option<String>,
}

impl Shown {
    /// The place in the cache's list, and the rest, of the item at `i`.
    pub fn value(&self, i: u32) -> Option<(u32, bool, bool, Option<&str>)> {
        match self.entries.get(i as usize)? {
            Entry::Value { at, hidden, folded, name, .. } => Some((*at, *hidden, *folded, name.as_deref())),
            Entry::Total => None,
        }
    }

    pub fn hides(&self) -> bool {
        self.entries.iter().any(|e| matches!(e, Entry::Value { hidden: true, .. }))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Value {
    pub field: usize,
    pub name: String,
    pub fun: Fun,
    pub show: ShowAs,
    pub base_field: usize,
    pub base_item: u32,
    pub format: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub field: usize,
    pub item: Option<u32>,
}

/// A filter on a field's names, dates or totals.
#[derive(Clone, Debug, PartialEq)]
pub struct Filter {
    pub field: usize,
    /// As the file calls it: `captionContains`, `valueGreaterThan`, `count`…
    pub kind: String,
    /// The value it goes by.
    pub measure: Option<usize>,
    pub first: String,
    pub second: String,
    pub down: bool,
}

#[derive(Clone, Debug)]
pub struct Def {
    pub root: Element,
    pub name: String,
    pub cache_id: String,
    pub fields: Vec<Shown>,
    pub rows: Vec<i64>,
    pub cols: Vec<i64>,
    pub pages: Vec<Page>,
    pub values: Vec<Value>,
    pub filters: Vec<Filter>,
    /// Where it is, without its page fields.
    pub range: Range,
}

pub fn on(e: &Element, k: &str, or: bool) -> bool {
    e.attr(k).and_then(parse_bool).unwrap_or(or)
}

fn number<T: std::str::FromStr>(e: &Element, k: &str) -> Option<T> {
    e.attr(k)?.parse().ok()
}

fn list<'a>(root: &'a Element, name: &str) -> impl Iterator<Item = &'a Element> {
    root.child(ns::X, name).into_iter().flat_map(Element::elements)
}

/// The element called `local` in the extension `uri` of `e`.
pub fn extension<'a>(e: &'a Element, uri: &str, local: &str) -> Option<&'a Element> {
    let ext = e.child(ns::X, "extLst")?.elements().find(|x| x.attr("uri").is_some_and(|u| u.eq_ignore_ascii_case(uri)))?;
    ext.elements().find(|x| x.local == local)
}

fn text(e: &Element, k: &str) -> Option<String> {
    e.attr(k).map(office_core::formats::xlsx::unescape)
}

impl Def {
    pub fn read(root: Element) -> Option<Def> {
        if !root.is(ns::X, "pivotTableDefinition") {
            return None;
        }
        let range = crate::tables::range(root.child(ns::X, "location")?)?;
        let fields = list(&root, "pivotFields").map(read_field).collect::<Vec<_>>();
        let axis = |name: &str| -> Vec<i64> {
            let known = |x: &i64| *x == DATA || usize::try_from(*x).is_ok_and(|x| x < fields.len());
            list(&root, name).map(|f| number(f, "x").unwrap_or(0)).filter(known).collect()
        };
        let known = |f: &usize| *f < fields.len();
        let pages =
            list(&root, "pageFields").filter_map(|p| Some(Page { field: number(p, "fld").filter(known)?, item: number(p, "item") }));
        let values = list(&root, "dataFields").filter_map(|d| {
            let more = extension(d, VALUE_EXT, "dataField").and_then(|x| x.attr("pivotShowAs"));
            let show = more.or(d.attr("showDataAs")).and_then(|n| ShowAs::ALL.iter().find(|(_, name)| *name == n));
            Some(Value {
                field: number(d, "fld").filter(known)?,
                name: text(d, "name").unwrap_or_default(),
                fun: d.attr("subtotal").and_then(|n| Fun::ALL.into_iter().find(|f| f.attr() == n)).unwrap_or_default(),
                show: show.map_or(ShowAs::Normal, |(s, _)| *s),
                base_field: number(d, "baseField").and_then(|n: i64| usize::try_from(n).ok()).unwrap_or(0),
                base_item: number(d, "baseItem").unwrap_or(0),
                format: number(d, "numFmtId"),
            })
        });
        let (rows, cols, pages, values) = (axis("rowFields"), axis("colFields"), pages.collect(), values.collect());
        Some(Def {
            name: text(&root, "name").unwrap_or_default(),
            cache_id: root.attr("cacheId").unwrap_or_default().to_string(),
            rows,
            cols,
            pages,
            values,
            filters: list(&root, "filters").filter_map(read_filter).filter(|f| f.field < fields.len()).collect(),
            range,
            fields,
            root,
        })
    }

    /// Reads the markup again after changing it.
    pub fn reread(&mut self) {
        if let Some(def) = Def::read(std::mem::replace(&mut self.root, Element::new(ns::X, ""))) {
            *self = def;
        }
    }

    pub fn on(&self, k: &str, or: bool) -> bool {
        on(&self.root, k, or)
    }

    /// What Excel 2010 and later say more of it.
    pub fn more(&self) -> Option<&Element> {
        extension(&self.root, TABLE_EXT, "pivotTableDefinition")
    }

    /// The field at `i`'s own markup.
    pub fn field_mut(&mut self, i: usize) -> Option<&mut Element> {
        self.root.child_mut(ns::X, "pivotFields")?.elements_mut().nth(i)
    }

    /// Whether the older layout with a place to drop fields on the sheet.
    pub fn is_classic(&self) -> bool {
        self.on("gridDropZones", false)
    }
}

fn read_field(f: &Element) -> Shown {
    let entry = |i: &Element| {
        if i.attr("t").is_some_and(|t| t != "data") {
            return Entry::Total;
        }
        Entry::Value {
            at: number(i, "x").unwrap_or(0),
            hidden: on(i, "h", false),
            folded: !on(i, "sd", true),
            missing: on(i, "m", false),
            calculated: on(i, "f", false),
            name: text(i, "n"),
        }
    };
    let functions: Vec<Fun> = Fun::ALL.into_iter().filter(|fun| on(f, fun.flag(), false)).collect();
    let sort = f.attr("sortType").filter(|s| *s != "manual").map(|s| {
        let area = f.child(ns::X, "autoSortScope").and_then(|s| s.child(ns::X, "pivotArea"));
        let mut by = None;
        let mut at = Vec::new();
        for r in area.into_iter().flat_map(|a| list(a, "references")) {
            let item = r.child(ns::X, "x").and_then(|x| number::<u32>(x, "v")).unwrap_or(0);
            match number::<u32>(r, "field") {
                Some(DATA_REF) => by = Some(item as usize),
                Some(field) => at.push((field as usize, item)),
                None => {}
            }
        }
        Sort { down: s == "descending", by: by.map(|v| (v, at)) }
    });
    Shown {
        axis: match f.attr("axis") {
            Some("axisRow") => Some(Axis::Row),
            Some("axisCol") => Some(Axis::Col),
            Some("axisPage") => Some(Axis::Page),
            _ => None,
        },
        is_value: on(f, "dataField", false),
        name: text(f, "name"),
        entries: list(f, "items").map(entry).collect(),
        subtotals: !functions.is_empty() || on(f, "defaultSubtotal", true),
        functions,
        compact: on(f, "compact", true),
        outline: on(f, "outline", true),
        top: on(f, "subtotalTop", true),
        blank_row: on(f, "insertBlankRow", false),
        all: on(f, "showAll", true),
        repeat: extension(f, FIELD_EXT, "pivotField").is_some_and(|x| on(x, "fillDownLabels", false)),
        sort,
        several: on(f, "multipleItemSelectionAllowed", false),
        format: number(f, "numFmtId"),
        total_name: text(f, "subtotalCaption"),
    }
}

fn read_filter(f: &Element) -> Option<Filter> {
    let column = f.child(ns::X, "autoFilter")?.child(ns::X, "filterColumn");
    let top = column.and_then(|c| c.child(ns::X, "top10"));
    let custom: Vec<&str> = column
        .and_then(|c| c.child(ns::X, "customFilters"))
        .into_iter()
        .flat_map(Element::elements)
        .filter_map(|c| c.attr("val"))
        .collect();
    // The span a moving date was when it was last worked out.
    let moving = column.and_then(|c| c.child(ns::X, "dynamicFilter"));
    if let Some(m) = moving.filter(|m| m.attr("maxVal").is_some()) {
        let said = |k: &str| m.attr(k).unwrap_or_default().to_string();
        let kind = f.attr("type")?.to_string();
        return Some(Filter { field: number(f, "fld")?, kind, measure: None, first: said("val"), second: said("maxVal"), down: true });
    }
    let from = |own: &str, i: usize| f.attr(own).map(str::to_string).or_else(|| custom.get(i).map(|s| s.to_string()));
    Some(Filter {
        field: number(f, "fld")?,
        kind: f.attr("type")?.to_string(),
        measure: number(f, "iMeasureFld"),
        first: top.and_then(|t| t.attr("val")).map(str::to_string).or_else(|| from("stringValue1", 0)).unwrap_or_default(),
        second: from("stringValue2", 1).unwrap_or_default(),
        down: top.is_none_or(|t| on(t, "top", true)),
    })
}

/// A definition's children, in the order Excel needs them.
pub const ORDER: &[&[&str]] = &[
    &["location"],
    &["pivotFields"],
    &["rowFields"],
    &["rowItems"],
    &["colFields"],
    &["colItems"],
    &["pageFields"],
    &["dataFields"],
    &["formats"],
    &["conditionalFormats"],
    &["chartFormats"],
    &["pivotHierarchies"],
    &["pivotTableStyleInfo"],
    &["filters"],
    &["rowHierarchiesUsage"],
    &["colHierarchiesUsage"],
    &["extLst"],
];
