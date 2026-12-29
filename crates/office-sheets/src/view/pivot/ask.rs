//! What the app asks of pivot tables, and the answers, both as JSON. One way in keeps all of this out of
//! the engine's first file (see `on_demand`).
//!
//! Uses explicit two-level dispatch on `"ask"` + non-tagged enum deserialization from `Value`
//! instead of `#[serde(tag = "ask")]` + `#[serde(flatten)]`, avoiding serde's internal `Content`
//! buffering codegen across all nested sub-command enums.

use office_core::model::{CellRef, Range};
use office_engine::measure::Measurer;
use serde::de::{DeserializeOwned, DeserializeSeed, Deserializer, EnumAccess, Error as _, VariantAccess, Visitor};
use serde::Deserialize;
use serde_json::{json, Error, Value};

use super::edit::PivotOp;
use super::open::OVER;
use crate::view::SheetsView;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
enum PivotAsk {
    /// The table over a cell: a `PivotView`, or null.
    At {
        sheet: usize,
        row: u32,
        col: u32,
    },
    /// The table of a name on a sheet, the same way.
    View {
        sheet: usize,
        name: String,
    },
    /// A sheet's tables, as `[name, range]`.
    List {
        sheet: usize,
    },
    /// Makes a chart of a table, beside it: its place among the sheet's.
    Chart {
        sheet: usize,
        name: String,
        kind: office_core::model::ChartKind,
        #[serde(default)]
        combine: bool,
        id: Option<String>,
    },
    /// The buttons on a sheet's tables.
    Marks {
        sheet: usize,
    },
    /// The styles there are: the workbook's own, then Excel's.
    Styles,
    Items {
        sheet: usize,
        name: String,
        field: usize,
    },
    Change {
        sheet: usize,
        name: String,
        op: PivotOp,
        #[serde(default)]
        over: bool,
    },
    /// The list a range is in, as someone would type it.
    Source {
        sheet: usize,
        source: String,
    },
    /// `to` is a sheet and a cell, or none for a new sheet.
    Create {
        sheet: usize,
        source: String,
        to: Option<(usize, u32, u32)>,
        #[serde(default)]
        over: bool,
    },
    /// The names of those that weren't, each with why. `opening`: only those that are refreshed when the
    /// workbook opens.
    RefreshAll {
        #[serde(default)]
        over: bool,
        #[serde(default)]
        opening: bool,
    },
    Details {
        sheet: usize,
        row: u32,
        col: u32,
    },
}

/// Deserializes an externally-tagged enum from a JSON object whose variant name is in `tag`.
pub(crate) fn read_tagged<T: DeserializeOwned>(mut fields: Value, tag: &'static str) -> Result<T, Error> {
    let name = fields.get_mut(tag).ok_or_else(|| Error::missing_field(tag))?.take();
    T::deserialize(Tagged { name, fields })
}

struct Tagged {
    name: Value,
    fields: Value,
}

impl<'de> Deserializer<'de> for Tagged {
    type Error = Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_enum(self)
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option unit
        unit_struct newtype_struct seq tuple tuple_struct map struct enum identifier ignored_any
    }
}

impl<'de> EnumAccess<'de> for Tagged {
    type Error = Error;
    type Variant = Fields;

    fn variant_seed<S: DeserializeSeed<'de>>(self, seed: S) -> Result<(S::Value, Fields), Error> {
        Ok((seed.deserialize(self.name)?, Fields(self.fields)))
    }
}

struct Fields(Value);

impl<'de> VariantAccess<'de> for Fields {
    type Error = Error;

    fn unit_variant(self) -> Result<(), Error> {
        Ok(())
    }

    fn struct_variant<V: Visitor<'de>>(self, fields: &'static [&'static str], visitor: V) -> Result<V::Value, Error> {
        self.0.deserialize_struct("", fields, visitor)
    }

    fn newtype_variant_seed<S: DeserializeSeed<'de>>(self, _: S) -> Result<S::Value, Error> {
        Err(Error::custom("fields need names"))
    }

    fn tuple_variant<V: Visitor<'de>>(self, _: usize, _: V) -> Result<V::Value, Error> {
        Err(Error::custom("fields need names"))
    }
}

/// Answers one of the above. A refusal is `{ error }`, with `over` when asking again with that would do.
pub fn answer(v: &mut SheetsView, host: &mut dyn Measurer, ask: &str) -> String {
    let out = match serde_json::from_str::<Value>(ask) {
        Ok(val) => {
            dispatch(v, host, val).unwrap_or_else(|e| if e == OVER { json!({ "error": e, "over": true }) } else { json!({ "error": e }) })
        }
        Err(e) => json!({ "error": e.to_string() }),
    };
    out.to_string()
}

fn dispatch(v: &mut SheetsView, host: &mut dyn Measurer, val: Value) -> Result<Value, String> {
    match val.get("ask").and_then(Value::as_str) {
        Some("slicers") => answer_slicers(v, host, val),
        Some("sparks") => answer_sparks(v, val),
        Some("shapes") => answer_shapes(v, host, val),
        Some("tables") => answer_tables(v, val),
        Some("names") => answer_names(v, val),
        Some(_) => answer_pivot(v, host, val),
        None => Err("missing field `ask`".into()),
    }
}

#[inline(never)]
fn answer_slicers(v: &mut SheetsView, host: &mut dyn Measurer, val: Value) -> Result<Value, String> {
    let of: crate::view::slicers::Ask = read_tagged(val, "slicer").map_err(|e| e.to_string())?;
    crate::view::slicers::answer(v, host, of)
}

#[inline(never)]
fn answer_sparks(v: &mut SheetsView, val: Value) -> Result<Value, String> {
    let of: crate::view::spark_edit::Ask = read_tagged(val, "spark").map_err(|e| e.to_string())?;
    crate::view::spark_edit::answer(v, of)
}

#[inline(never)]
fn answer_shapes(v: &mut SheetsView, host: &mut dyn Measurer, val: Value) -> Result<Value, String> {
    let of: crate::view::shape_edit::Ask = read_tagged(val, "shape").map_err(|e| e.to_string())?;
    crate::view::shape_edit::answer(v, host, of)
}

#[inline(never)]
fn answer_tables(v: &mut SheetsView, val: Value) -> Result<Value, String> {
    let of: crate::view::table_edit::Ask = read_tagged(val, "table").map_err(|e| e.to_string())?;
    crate::view::table_edit::answer(v, of)
}

#[inline(never)]
fn answer_names(v: &mut SheetsView, val: Value) -> Result<Value, String> {
    let of: crate::view::names::Ask = read_tagged(val, "names").map_err(|e| e.to_string())?;
    crate::view::names::answer(v, of)
}

#[inline(never)]
fn answer_pivot(v: &mut SheetsView, host: &mut dyn Measurer, val: Value) -> Result<Value, String> {
    let ask: PivotAsk = read_tagged(val, "ask").map_err(|e| e.to_string())?;
    let to_json = |v: &dyn erased::Json| v.json();
    Ok(match ask {
        PivotAsk::At { sheet, row, col } => {
            let at = CellRef::new(row, col);
            let view = v.pivot_name_at(sheet, at).and_then(|name| v.pivot_view(sheet, &name, Some(at)));
            to_json(&view)
        }
        PivotAsk::View { sheet, name } => to_json(&v.pivot_view(sheet, &name, None)),
        PivotAsk::List { sheet } => to_json(&v.pivot_list(sheet)),
        PivotAsk::Chart { sheet, name, kind, combine, id } => json!({ "chart": v.chart_pivot(sheet, &name, kind, combine, id)? }),
        PivotAsk::Marks { sheet } => to_json(&v.pivot_marks(sheet)),
        PivotAsk::Styles => to_json(&v.pivot_styles()),
        PivotAsk::Items { sheet, name, field } => to_json(&v.pivot_items(sheet, &name, field)),
        PivotAsk::Change { sheet, name, op, over } => {
            // One that's renamed or moved is somewhere else after.
            let (mut on, mut named) = (sheet, name.clone());
            match &op {
                PivotOp::Move { sheet, .. } => on = *sheet,
                PivotOp::SetOptions { patch } => named = patch.name.as_ref().map_or(named, |n| n.trim().to_string()),
                _ => {}
            }
            v.begin_group();
            v.hold_slicers();
            let done = v.edit_pivot(sheet, &name, &op, over).map(|()| v.fit_pivots(host, on, Some(&named)));
            v.settle_slicers();
            v.end_group();
            done.map(|()| Value::Null)?
        }
        PivotAsk::Source { sheet, source } => {
            let (on, range, name) = v.pivot_list_of(sheet, &source)?;
            let place = || format!("{}{range}", crate::formula::write_sheet(&v.sheets()[on].name));
            json!(if name.is_empty() { place() } else { name })
        }
        PivotAsk::Create { sheet, source, to, over } => {
            let (sheet, name) = v.create_pivot(sheet, &source, to.map(|(s, r, c)| (s, CellRef::new(r, c))), over)?;
            json!({ "sheet": sheet, "name": name })
        }
        PivotAsk::RefreshAll { over, opening } => {
            v.begin_group();
            v.hold_slicers();
            let done = v.refresh_pivots(over, opening).inspect(|done| {
                for sheet in &done.sheets {
                    v.fit_pivots(host, *sheet, None);
                }
            });
            v.settle_slicers();
            v.end_group();
            json!({ "left": done?.left })
        }
        PivotAsk::Details { sheet, row, col } => {
            v.begin_group();
            let done = v.pivot_details(sheet, CellRef::new(row, col)).inspect(|new| {
                let last = v.sheets()[*new].used_range().map_or(0, |r| r.end.col);
                v.fit_width(host, *new, 0, last);
            });
            v.end_group();
            json!({ "sheet": done? })
        }
    })
}

/// Serializes any of the answers through one function.
mod erased {
    pub trait Json {
        fn json(&self) -> serde_json::Value;
    }

    impl<T: serde::Serialize> Json for T {
        fn json(&self) -> serde_json::Value {
            serde_json::to_value(self).unwrap_or_default()
        }
    }
}

impl SheetsView {
    /// Fits the columns of a sheet's pivot tables to them, for those that are to.
    pub(in crate::view) fn fit_pivots(&mut self, host: &mut dyn Measurer, sheet: usize, name: Option<&str>) {
        let fit: Vec<Range> = self
            .pivot_list(sheet)
            .into_iter()
            .filter(|(n, _)| name.is_none_or(|name| n.eq_ignore_ascii_case(name)))
            .filter(|(n, _)| self.pivot_view(sheet, n, None).is_some_and(|v| v.options.fit_columns))
            .filter_map(|(_, range)| Range::parse(&range))
            .collect();
        for r in fit {
            self.fit_width(host, sheet, r.start.col, r.end.col);
        }
    }
}
