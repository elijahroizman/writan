//! What the app asks of pivot tables, and the answers, both as JSON. One way in keeps all of this out of
//! the engine's first file (see `on_demand`).

use office_core::model::{CellRef, Range};
use office_engine::measure::Measurer;
use serde::Deserialize;
use serde_json::{json, Value};

use super::edit::PivotOp;
use super::open::OVER;
use crate::view::SheetsView;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "ask")]
enum Ask {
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
    /// Something of slicers or timelines.
    Slicers {
        #[serde(flatten)]
        of: crate::view::slicers::Ask,
    },
    /// Something of sparklines.
    Sparks {
        #[serde(flatten)]
        of: crate::view::spark_edit::Ask,
    },
    /// Something of pictures and shapes.
    Shapes {
        #[serde(flatten)]
        of: crate::view::shape_edit::Ask,
    },
    /// How a table looks and which rows it has.
    Tables {
        #[serde(flatten)]
        of: crate::view::table_edit::Ask,
    },
    /// Something of the workbook's names.
    Names {
        #[serde(flatten)]
        of: crate::view::names::Ask,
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

/// Answers one of the above. A refusal is `{ error }`, with `over` when asking again with that would do.
pub fn answer(v: &mut SheetsView, host: &mut dyn Measurer, ask: &str) -> String {
    let out = match serde_json::from_str::<Ask>(ask) {
        Ok(ask) => {
            reply(v, host, ask).unwrap_or_else(|e| if e == OVER { json!({ "error": e, "over": true }) } else { json!({ "error": e }) })
        }
        Err(e) => json!({ "error": e.to_string() }),
    };
    out.to_string()
}

fn reply(v: &mut SheetsView, host: &mut dyn Measurer, ask: Ask) -> Result<Value, String> {
    let to_json = |v: &dyn erased::Json| v.json();
    Ok(match ask {
        Ask::At { sheet, row, col } => {
            let at = CellRef::new(row, col);
            let view = v.pivot_name_at(sheet, at).and_then(|name| v.pivot_view(sheet, &name, Some(at)));
            to_json(&view)
        }
        Ask::View { sheet, name } => to_json(&v.pivot_view(sheet, &name, None)),
        Ask::Slicers { of } => crate::view::slicers::answer(v, host, of)?,
        Ask::Sparks { of } => crate::view::spark_edit::answer(v, of)?,
        Ask::Shapes { of } => crate::view::shape_edit::answer(v, host, of)?,
        Ask::Tables { of } => crate::view::table_edit::answer(v, of)?,
        Ask::Names { of } => crate::view::names::answer(v, of)?,
        Ask::List { sheet } => to_json(&v.pivot_list(sheet)),
        Ask::Chart { sheet, name, kind, combine, id } => json!({ "chart": v.chart_pivot(sheet, &name, kind, combine, id)? }),
        Ask::Marks { sheet } => to_json(&v.pivot_marks(sheet)),
        Ask::Styles => to_json(&v.pivot_styles()),
        Ask::Items { sheet, name, field } => to_json(&v.pivot_items(sheet, &name, field)),
        Ask::Change { sheet, name, op, over } => {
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
        Ask::Source { sheet, source } => {
            let (on, range, name) = v.pivot_list_of(sheet, &source)?;
            let place = || format!("{}{range}", crate::formula::write_sheet(&v.sheets()[on].name));
            json!(if name.is_empty() { place() } else { name })
        }
        Ask::Create { sheet, source, to, over } => {
            let (sheet, name) = v.create_pivot(sheet, &source, to.map(|(s, r, c)| (s, CellRef::new(r, c))), over)?;
            json!({ "sheet": sheet, "name": name })
        }
        Ask::RefreshAll { over, opening } => {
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
        Ask::Details { sheet, row, col } => {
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
