//! The Excel layer's view: workbooks (and CSV files) drawn as grids and edited on the shared
//! engine. The engine lays out cells' text and keeps the history; this adds the grid: column
//! widths and row heights, number formats, fills and borders, merged cells, formulas worked out
//! again after each change, and sheets.

mod agents;
mod autofill;
mod carried;
mod carried_sparks;
mod charts;
mod collab;
pub(crate) mod commands;
mod comments;
mod controls;
mod date_axis;
mod encoding;
mod fills;
pub(crate) mod filter;
mod find;
mod follow;
mod freeze;
mod gridlines;
mod grow;
mod headers;
mod hide;
pub mod history;
mod icons;
pub(crate) mod lines;
mod links;
pub mod names;
pub mod on_demand;
pub mod outline;
pub mod page_setup;
mod painter;
pub mod pivot;
mod print;
mod print_comments;
pub mod protect;
mod repeat;
mod rich;
mod rules;
pub mod shape_edit;
mod shape_steps;
pub(crate) mod slicers;
pub(crate) mod sort;
pub mod spark_edit;
mod sparks;
pub mod table_edit;
mod table_look;
mod trends;
mod turned;

use std::collections::HashMap;

use office_core::drawing::{Rgb, Rgba};
use office_core::model::{Body, CellRef, Document, Kind, Range, RunProps, Sheet, Value};
use office_core::units::FontSize;
use office_core::xml::ns;
use office_core::{Compiler, Csv, Xlsx};
use office_engine::display::{self, r, Item, NoObjects, Sink};
use office_engine::flow::{self, BlockBox, FlowLayout, Keep, ParaBox};
use office_engine::history::{History, Step};
use office_engine::measure::{Measure, Measurer};
use office_engine::para::{self, Ctx, ParaSpec, Styles};
use office_engine::pos::Path;
use office_engine::style::TextStyle;
use serde::Serialize;

pub use crate::check::CheckedCells;
use crate::widths::{digit_ratio, CharWidth, DEFAULT_FONT, DEFAULT_PT};
use crate::{format_of, CellFormat, Sheets};
pub use charts::{ChartPatch, ChartView, PictureView, SeriesPatch, SeriesView};
pub(crate) use commands::parse_typed_date;
pub use commands::{ClipboardRange, FormatPatch, PasteKind};
pub use comments::{CommentOp, CommentView, PostView};
pub use date_axis::DatePlaces;
use fills::CellFill;
pub use filter::{Condition, FilterColumn, FilterItem, FilterView};
pub use find::Found;
pub use lines::Stats;
pub use links::LinkView;
pub use print::PrintRange;
pub use rich::{CellText, TextLook, TextRun};
pub use rules::{valid_table_name, TableView};
pub use sort::{SortKey, SortPlan};

/// A picked range: where it started and where it's been extended to.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default, Serialize)]
pub struct SheetSel {
    pub sheet: usize,
    pub anchor: (u32, u32),
    pub focus: (u32, u32),
}

impl SheetSel {
    pub fn range(&self) -> Range {
        let (r0, r1) = (self.anchor.0.min(self.focus.0), self.anchor.0.max(self.focus.0));
        let (c0, c1) = (self.anchor.1.min(self.focus.1), self.anchor.1.max(self.focus.1));
        Range { start: CellRef::new(r0, c0), end: CellRef::new(r1, c1) }
    }
}

/// A row, and its XML metadata as it was and became. `None`: no row, unless it holds cells.
pub type RowChange = (u32, Option<office_core::model::Origin>, Option<office_core::model::Origin>);

/// One change, for undo.
#[derive(Clone, Debug)]
pub enum CStep {
    /// Cells as they were and became (`None`: no cell).
    Cells { sheet: usize, cells: Vec<(CellRef, Option<office_core::model::SheetCell>, Option<office_core::model::SheetCell>)> },
    /// A sheet's XML metadata (column widths, conditional formatting, data validation) and/or shown size.
    SheetMeta {
        sheet: usize,
        before_origin: office_core::model::Origin,
        after_origin: office_core::model::Origin,
        before_size: Option<(u32, u32)>,
        after_size: Option<(u32, u32)>,
    },
    /// Rows' XML metadata (height, hidden, group), from the top.
    Rows { sheet: usize, rows: Vec<RowChange> },
    /// A sheet's merged ranges (any cleared cells go in a companion `Cells` step).
    Merges { sheet: usize, before: Vec<Range>, after: Vec<Range> },
    /// A sheet inserted at `index` (e.g. `add_sheet`, or the inverse of `RemoveSheet`).
    InsertSheet { index: usize, sheet: std::sync::Arc<Sheet> },
    /// A sheet removed from `index` (e.g. `delete_sheet`, or the inverse of `InsertSheet`).
    RemoveSheet { index: usize, sheet: std::sync::Arc<Sheet> },
    /// A sheet moved from tab `from` to tab `to`.
    MoveSheet { from: usize, to: usize },
    /// A sheet hidden or shown.
    HideSheet { sheet: usize, before: bool, after: bool },
    /// A sheet renamed in place (rewritten references go in companion steps).
    /// `with` is how many of the steps after it are those (before it, when it's negative).
    RenameSheet { sheet: usize, before: String, after: String, with: i32 },
    /// A whole sheet (rows or columns added or removed, tables created).
    Sheet { sheet: usize, before: Box<Sheet>, after: Box<Sheet>, shift: Option<Shift>, moved: Lines },
    /// The sheets themselves (cross-sheet structural edits). `stale` in the undo history: others moved
    /// rows or columns since, and it can only go back where the workbook is just as it left it.
    Book { before: Vec<Sheet>, after: Vec<Sheet>, shift: Option<Shift>, moved: Lines, stale: bool },
    /// A sheet's charts.
    Charts { sheet: usize, before: Vec<office_core::model::Chart>, after: Vec<office_core::model::Chart> },
    /// Pictures and shapes on a sheet that changed, came or went. Each is changed beside what others did to it.
    Shapes { sheet: usize, shapes: Vec<shape_steps::ShapeChange> },
    /// References in a sheet's charts that followed cells cut and pasted. One that no longer says what
    /// it did, since someone changed or deleted the chart, stays as it is.
    ChartRefs { sheet: usize, moves: Vec<charts::RefMove> },
    /// Names, rules and links that followed cells cut and pasted. One that no longer says what it did stays
    /// as it is, as with [`CStep::ChartRefs`].
    Follow { names: Vec<follow::NameMove>, rules: Vec<follow::RuleMove>, whole: follow::Whole },
    /// The workbook's defined names, with the workbook XML they're saved in.
    Names {
        before: Box<(Vec<crate::DefinedName>, office_core::model::Origin)>,
        after: Box<(Vec<crate::DefinedName>, office_core::model::Origin)>,
    },
    /// Formulas' results as they were and became, as working them out again doesn't bring back one
    /// Writan can't work out. Only in the undo history: other copies work out their own.
    Results(Vec<crate::calc::Result>),
    /// An imported Excel part whose references changed, outside the editable sheet model.
    Part { name: String, before: Vec<u8>, after: Vec<u8> },
    /// What the next steps are for: having a table grow, which other copies make anew. It does nothing itself.
    Grow(grow::Growth),
}

/// Every insertion and deletion of rows or columns in a [`CStep::Sheet`] or [`CStep::Book`], in
/// order, for moving what others do meanwhile. Unlike its `shift`, it's there whatever else the step
/// does, such as put back what was in deleted rows. `None` when it isn't known. A [`CStep::Book`] whose
/// lines are all deletions does nothing else (rows deleted through a filter), and the `with` of the
/// first counts the steps after it for them all.
pub type Lines = Option<Vec<Shift>>;

/// The rows or columns a [`CStep::Sheet`] or [`CStep::Book`] inserted (or deleted, for a negative
/// `n`), so other changes can be told apart from it (see `agents`).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Shift {
    pub sheet: usize,
    pub rows: bool,
    pub at: u32,
    pub n: i64,
    /// How many of the steps after it move other sheets' references with it (before it, when
    /// it's negative).
    #[serde(default)]
    pub with: i32,
}

/// A cell someone is typing in, followed past others' changes (see `collab`).
pub(crate) struct Typing {
    sheet: usize,
    /// `None` once it's deleted.
    at: Option<CellRef>,
    /// Rows and columns moved since its text was last asked for, each with its sheet's name and
    /// whether that's the sheet the cell is on.
    moves: Vec<collab::Move>,
    moved: bool,
}

fn approx_element_bytes(el: &office_core::xml::Element) -> usize {
    let mut bytes = std::mem::size_of::<office_core::xml::Element>() + el.local.len();
    for a in &el.attrs {
        bytes += std::mem::size_of_val(a) + a.local.len() + a.value.capacity();
    }
    for n in &el.children {
        bytes += match n {
            office_core::xml::Node::Element(child) => approx_element_bytes(child),
            office_core::xml::Node::Text(t)
            | office_core::xml::Node::CData(t)
            | office_core::xml::Node::Comment(t)
            | office_core::xml::Node::DocType(t) => t.capacity(),
            office_core::xml::Node::Pi(a, b) => a.capacity() + b.capacity(),
        };
    }
    bytes
}

fn approx_origin_bytes(origin: &office_core::model::Origin) -> usize {
    origin.get().map_or(0, approx_element_bytes)
}

fn approx_cell_bytes(cell: &office_core::model::SheetCell) -> usize {
    let value_bytes = match &cell.value {
        office_core::model::Value::Text(s) => s.len(),
        office_core::model::Value::Error(s) => s.len(),
        office_core::model::Value::Rich(runs) => runs.iter().map(|r| std::mem::size_of_val(r) + r.text.capacity()).sum(),
        _ => 0,
    };
    let formula_bytes = cell.formula.as_ref().map_or(0, |f| f.capacity());
    std::mem::size_of::<office_core::model::SheetCell>() + value_bytes + formula_bytes
}

fn approx_sheet_bytes(sheet: &Sheet) -> usize {
    let cell_bytes: usize = sheet.rows.iter().flat_map(|r| &r.cells).map(approx_cell_bytes).sum();
    std::mem::size_of::<Sheet>()
        + sheet.name.capacity()
        + std::mem::size_of_val(sheet.rows.as_slice())
        + cell_bytes
        + std::mem::size_of_val(sheet.merges.as_slice())
        + sheet.charts.len() * 1024
        + sheet.pictures.len() * 256
}

impl Step for CStep {
    fn absorb(&mut self, next: &Self) -> bool {
        match (self, next) {
            (CStep::Shapes { sheet, shapes: a }, CStep::Shapes { sheet: on, shapes: b }) => {
                let ([a], [b]) = (&mut a[..], &b[..]) else { return false };
                *sheet == *on && a.absorb(b)
            }
            _ => false,
        }
    }

    fn approx_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + match self {
                CStep::Cells { cells, .. } => cells
                    .iter()
                    .map(|(_, before, after)| {
                        std::mem::size_of::<CellRef>()
                            + before.as_ref().map_or(0, approx_cell_bytes)
                            + after.as_ref().map_or(0, approx_cell_bytes)
                    })
                    .sum(),
                CStep::SheetMeta { before_origin, after_origin, .. } => {
                    if before_origin.id() == after_origin.id() {
                        approx_origin_bytes(before_origin)
                    } else {
                        approx_origin_bytes(before_origin) + approx_origin_bytes(after_origin)
                    }
                }
                CStep::Rows { rows, .. } => {
                    // Many rows can share one's markup.
                    let mut last = (0, 0);
                    let mut own = |o: &Option<office_core::model::Origin>, side: usize| {
                        let Some(o) = o else { return 0 };
                        let seen = if side == 0 { &mut last.0 } else { &mut last.1 };
                        if std::mem::replace(seen, o.id()) == o.id() {
                            0
                        } else {
                            approx_origin_bytes(o)
                        }
                    };
                    std::mem::size_of_val(rows.as_slice()) + rows.iter().map(|(_, a, b)| own(a, 0) + own(b, 1)).sum::<usize>()
                }
                CStep::Merges { before, after, .. } => std::mem::size_of_val(before.as_slice()) + std::mem::size_of_val(after.as_slice()),
                CStep::InsertSheet { sheet, .. } | CStep::RemoveSheet { sheet, .. } => approx_sheet_bytes(sheet),
                CStep::MoveSheet { .. } | CStep::HideSheet { .. } => 0,
                CStep::RenameSheet { before, after, .. } => before.capacity() + after.capacity(),
                CStep::Sheet { before, after, .. } => approx_sheet_bytes(before) + approx_sheet_bytes(after),
                CStep::Book { before, after, .. } => {
                    before.iter().map(approx_sheet_bytes).sum::<usize>() + after.iter().map(approx_sheet_bytes).sum::<usize>()
                }
                CStep::Charts { before, after, .. } => (before.len() + after.len()) * 1024,
                CStep::Shapes { shapes, .. } => shapes.iter().map(shape_steps::ShapeChange::approx_bytes).sum(),
                CStep::ChartRefs { moves, .. } => moves.iter().map(|m| 64 + m.from.capacity() + m.to.capacity()).sum(),
                CStep::Follow { names, rules, whole } => {
                    let text = |els: &[office_core::xml::Element]| els.iter().map(|e| e.to_xml_string().len() * 4).sum::<usize>();
                    names.iter().map(|n| 64 + n.name.capacity() + n.from.capacity() + n.to.capacity()).sum::<usize>()
                        + rules.iter().map(|r| 64 + text(&r.from) + text(&r.to)).sum::<usize>()
                        + whole.origins().map(approx_origin_bytes).sum::<usize>()
                }
                CStep::Names { before, after } => (before.0.len() + after.0.len()) * 128 + 256,
                CStep::Results(results) => std::mem::size_of_val(results.as_slice()),
                CStep::Grow(growth) => std::mem::size_of_val(growth),
                CStep::Part { name, before, after } => name.capacity() + before.capacity() + after.capacity(),
            }
    }
}

#[derive(Clone, Debug, Default)]
struct AxisEntry {
    index: u32,
    size: f64,
    /// Exact start pixel of `index` (`index * default_size + cum_delta_before`).
    start: f64,
    /// Cumulative `(size - default_size)` through and including this entry.
    cum_delta_after: f64,
}

/// Sparse pixel-coordinate mapping for a sheet's rows or columns.
/// Stores only entries whose size differs from `default_size` (including hidden rows/cols with
/// size `0.0`), giving O(log k) position and hit-test lookups and O(k) memory where `k` is the
/// number of customized entries.
#[derive(Clone, Debug, Default)]
pub(crate) struct SparseAxis {
    count: u32,
    default_size: f64,
    entries: Vec<AxisEntry>,
    total: f64,
}

impl SparseAxis {
    pub(crate) fn from_sorted_unique(count: u32, default_size: f64, custom: &[(u32, f64)]) -> Self {
        let mut entries = Vec::with_capacity(custom.len());
        let mut cum_delta = 0.0;
        for &(index, size) in custom {
            if index >= count || !size.is_finite() || size < 0.0 {
                continue;
            }
            let start = f64::from(index) * default_size + cum_delta;
            cum_delta += size - default_size;
            entries.push(AxisEntry { index, size, start, cum_delta_after: cum_delta });
        }
        let total = f64::from(count) * default_size + cum_delta;
        Self { count, default_size, entries, total }
    }

    pub(crate) fn pos(&self, index: u32) -> f64 {
        if self.entries.is_empty() {
            return f64::from(index) * self.default_size;
        }
        let j = self.entries.partition_point(|e| e.index < index);
        let delta = if j == 0 { 0.0 } else { self.entries[j - 1].cum_delta_after };
        f64::from(index) * self.default_size + delta
    }

    pub(crate) fn size(&self, index: u32) -> f64 {
        if self.entries.is_empty() {
            return self.default_size;
        }
        match self.entries.binary_search_by_key(&index, |e| e.index) {
            Ok(j) => self.entries[j].size,
            Err(_) => self.default_size,
        }
    }

    pub(crate) fn total(&self) -> f64 {
        self.total
    }

    /// Largest index in `0..self.count` whose start pixel is `<= v` (or `0` when empty or `v < 0`).
    pub(crate) fn index_at(&self, v: f64) -> u32 {
        if self.count == 0 || v.is_nan() || v < 0.0 {
            return 0;
        }
        if v.is_infinite() {
            return self.count - 1;
        }
        let k = self.entries.len();
        if k == 0 {
            return self.step_in_default_run(0, 0.0, 0.0, self.count, v);
        }
        let j = self.entries.partition_point(|e| e.start <= v);
        if j == 0 {
            return self.step_in_default_run(0, 0.0, 0.0, self.entries[0].index, v);
        }
        let prev = &self.entries[j - 1];
        let hi_excl = if j < k { self.entries[j].index } else { self.count };
        let next_idx = prev.index + 1;
        if next_idx >= hi_excl {
            return prev.index;
        }
        let after_prev = prev.start + prev.size;
        if after_prev > v {
            return prev.index;
        }
        self.step_in_default_run(next_idx, after_prev, prev.cum_delta_after, hi_excl, v)
    }

    fn step_in_default_run(&self, base_idx: u32, base_pos: f64, delta: f64, hi_excl: u32, v: f64) -> u32 {
        debug_assert!(base_idx < hi_excl);
        if self.default_size <= 0.0 {
            return hi_excl - 1;
        }
        let max_offset = hi_excl - 1 - base_idx;
        let offset = ((v - base_pos) / self.default_size).floor().clamp(0.0, f64::from(max_offset)) as u32;
        let mut i = base_idx + offset;
        while i + 1 < hi_excl && f64::from(i + 1) * self.default_size + delta <= v {
            i += 1;
        }
        while i > base_idx && f64::from(i) * self.default_size + delta > v {
            i -= 1;
        }
        i
    }

    /// The index and start pixel holding `v`, extending past `self.count` by `default_size`.
    pub(crate) fn locate(&self, v: f64) -> (u32, f64) {
        if !v.is_finite() || v <= 0.0 {
            return (0, 0.0);
        }
        if v >= self.total && self.default_size > 0.0 {
            let extra = ((v - self.total) / self.default_size).floor();
            let idx = self.count.saturating_add(extra.min(f64::from(u32::MAX)) as u32);
            return (idx, self.total + extra * self.default_size);
        }
        let idx = self.index_at(v);
        (idx, self.pos(idx))
    }

    /// Smallest index `r` in `0..=limit` with `self.pos(r) >= v`, or `limit + 1` if none.
    pub(crate) fn first_index_ge(&self, v: f64, max_idx: u32) -> u32 {
        if !v.is_finite() || v <= 0.0 {
            return 0;
        }
        let limit = max_idx.min(self.count);
        let past = limit.saturating_add(1);
        if self.pos(limit) < v {
            return past;
        }
        let j = self.entries.partition_point(|e| e.start < v);
        let (base_idx, base_pos, delta) = if j == 0 {
            (0, 0.0, 0.0)
        } else {
            let prev = &self.entries[j - 1];
            (prev.index + 1, prev.start + prev.size, prev.cum_delta_after)
        };
        let hi_excl = self.entries.get(j).map_or(past, |e| e.index.min(past));
        if base_idx >= hi_excl || base_pos >= v {
            return base_idx.min(hi_excl);
        }
        if self.default_size <= 0.0 {
            return hi_excl;
        }
        let max_off = hi_excl - base_idx;
        let off = ((v - base_pos) / self.default_size).ceil().clamp(0.0, f64::from(max_off)) as u32;
        let mut r = base_idx + off;
        while r > base_idx && f64::from(r - 1) * self.default_size + delta >= v {
            r -= 1;
        }
        while r < hi_excl && f64::from(r) * self.default_size + delta < v {
            r += 1;
        }
        r
    }

    /// Calls `f(pos(r))` for every `r` in `0..=max_idx` whose `pos(r)` lies in `[low, high]`.
    pub(crate) fn for_each_pos_in(&self, max_idx: u32, low: f64, high: f64, mut f: impl FnMut(f64)) {
        if !high.is_finite() || low > high {
            return;
        }
        let limit = max_idx.min(self.count);
        let mut r = self.first_index_ge(low, limit);
        if r > limit {
            return;
        }
        let mut entry_idx = self.entries.partition_point(|e| e.index < r);
        let mut delta = if entry_idx == 0 { 0.0 } else { self.entries[entry_idx - 1].cum_delta_after };
        while r <= limit {
            let y = f64::from(r) * self.default_size + delta;
            if y > high {
                break;
            }
            f(y);
            if entry_idx < self.entries.len() && self.entries[entry_idx].index == r {
                delta = self.entries[entry_idx].cum_delta_after;
                entry_idx += 1;
            }
            r += 1;
        }
    }
}

fn normalize_custom_sizes(mut raw: Vec<(u32, f64)>, count: u32) -> Vec<(u32, f64)> {
    raw.retain(|&(i, s)| i < count && s.is_finite() && s >= 0.0);
    if raw.len() <= 1 || raw.windows(2).all(|w| w[0].0 < w[1].0) {
        return raw;
    }
    // Preserve last-wins semantics for overlapping `<col>` ranges.
    let mut indexed: Vec<(u32, usize, f64)> = raw.into_iter().enumerate().map(|(ord, (i, s))| (i, ord, s)).collect();
    indexed.sort_unstable_by_key(|&(i, ord, _)| (i, ord));
    let mut out: Vec<(u32, f64)> = Vec::with_capacity(indexed.len());
    for (i, _, s) in indexed {
        if let Some(last) = out.last_mut() {
            if last.0 == i {
                last.1 = s;
                continue;
            }
        }
        out.push((i, s));
    }
    out
}

/// A sheet's columns and rows: each one's size in pixels, for a grid big enough to scroll.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Grid {
    pub rows: u32,
    pub cols: u32,
    /// The rows and columns that have something in them (cells, merges, charts), from the top left.
    pub content: (u32, u32),
    pub default_width: f64,
    pub default_height: f64,
    /// Rows with no size in `heights` are hidden, not as high as usual.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub rest_hidden: bool,
    /// Columns with their own width: (column, pixels).
    pub widths: Vec<(u32, f64)>,
    /// Rows with their own height: (row, pixels).
    pub heights: Vec<(u32, f64)>,
    /// How many rows at the top and columns at the left are frozen.
    pub frozen: (u32, u32),
    /// Column A is at the right, and columns go on to the left. Every position here still counts from
    /// column A: [`Grid::across`] says where something is on the screen.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub rtl: bool,
    /// The sheet's filters: their header cells and rows.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<FilterView>,
    /// The rows and columns someone has start a new page.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub row_breaks: Vec<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub col_breaks: Vec<u32>,
    /// Groups of rows and of columns, outer ones before those in them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub row_groups: Vec<outline::Group>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub col_groups: Vec<outline::Group>,
    /// The rows and the columns that sum groups up are before them, not after.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub summary_above: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub summary_left: bool,
    #[serde(skip)]
    pub(crate) col_axis: SparseAxis,
    #[serde(skip)]
    pub(crate) row_axis: SparseAxis,
    #[serde(skip)]
    tables: Vec<table_look::TableLook>,
    #[serde(skip)]
    pivots: Vec<table_look::PivotLook>,
    #[serde(skip)]
    sparks: Vec<sparks::Sparks>,
}

impl Grid {
    pub fn x(&self, col: u32) -> f64 {
        self.col_axis.pos(col)
    }

    pub fn y(&self, row: u32) -> f64 {
        self.row_axis.pos(row)
    }

    /// The left and right edges of the columns `from..to` as drawn.
    pub fn across(&self, from: u32, to: u32) -> (f64, f64) {
        let (a, b) = (self.x(from), self.x(to));
        if self.rtl {
            (self.total_width() - b, self.total_width() - a)
        } else {
            (a, b)
        }
    }

    pub fn width(&self, col: u32) -> f64 {
        self.col_axis.size(col)
    }

    pub fn height(&self, row: u32) -> f64 {
        self.row_axis.size(row)
    }

    pub fn col_at(&self, x: f64) -> u32 {
        self.col_axis.index_at(x)
    }

    pub fn row_at(&self, y: f64) -> u32 {
        self.row_axis.index_at(y)
    }

    pub fn total_width(&self) -> f64 {
        self.col_axis.total()
    }

    pub(crate) fn for_each_row_y_in(&self, max_row: u32, low: f64, high: f64, f: impl FnMut(f64)) {
        self.row_axis.for_each_pos_in(max_row, low, high, f);
    }
}

pub struct SheetsView {
    pub(crate) doc: Document,
    /// What it saves as: a workbook, or CSV.
    pub kind: Kind,
    pub(crate) measure: Measure,
    pub(crate) styles: Styles,
    pub(crate) cache: flow::Cache,
    pub(crate) sel: SheetSel,
    pub(crate) history: History<CStep, SheetSel>,
    pub(crate) saved: u64,
    pub(crate) styles_sent: usize,
    pub(crate) grids: HashMap<usize, Grid>,
    /// Charts and diagrams in the sheets' shapes, as last drawn.
    drawn: office_slides::view::Graphics,
    /// What the slicers of pivot tables list.
    slicer_labels: slicers::Labels,
    /// How far each slicer and timeline is scrolled, when that's not where the file has it. Nobody else's.
    slicer_places: std::collections::HashMap<String, u32>,
    /// Where slicers were before a change that's under way (`hold_slicers`).
    slicers_held: Vec<slicers::Held>,
    /// Cached pivot table cell ranges per sheet, keyed by `grid_revision`.
    pivot_areas: std::cell::RefCell<PivotAreaCache>,
    /// Cached per-sheet chart looks and rendered views, invalidated per affected source range.
    pub(crate) chart_cache: HashMap<usize, ChartSheetCache>,
    /// Monotonic version counter for `chart_cache` entries and eviction misses.
    pub(crate) chart_version_seq: std::cell::Cell<u64>,
    /// Goes up with every change, so the app knows to draw again.
    pub(crate) revision: u64,
    /// Goes up when column/row geometry or sheet structure changes.
    pub(crate) grid_revision: u64,
    /// Conditional formatting rules cached per sheet until invalidated.
    pub(crate) cf_cache: HashMap<usize, crate::conditional::Rules>,
    /// What NOW() and TODAY() give: a serial number.
    pub(crate) now: Option<f64>,
    /// Rows made for cells where the file hides those it doesn't mention, until they're recorded.
    hidden_rows: Vec<(usize, u32, office_core::model::Origin)>,
    pending_cut: Option<commands::PendingCut>,
    /// The folder the workbook is in, which its links to files count from.
    pub folder: Option<String>,
    /// The markup and merged cells whose comments the page has.
    comments_sent: Option<(usize, office_core::model::Origin, Vec<Range>)>,
    /// The formulas in a circular reference, as of the last recalculation.
    pub(crate) circular: Vec<(usize, CellRef)>,
    /// Whether the workbook may currently contain any formulas. When false, editing plain values
    /// skips scanning all cells in [`Self::recalculate`].
    pub(crate) has_formulas: bool,
    /// Persistent parsed ASTs & reverse dependency graph for incremental recalculation.
    pub(crate) calc: Option<crate::calc::CalcEngine>,
    /// Set while the workbook is shared with other copies (see `collab`).
    /// While shared: style indexes below this were in the workbook when sharing started, so every
    /// copy has them (see `collab`).
    pub(crate) shared_styles: usize,
    /// How many differential formats every copy had when sharing started (see `collab`).
    pub(crate) shared_dxfs: usize,
    /// Another copy changed the document since it was saved here, while shared. Their changes
    /// aren't in the undo history, which [`Self::is_dirty`] otherwise goes by.
    pub(crate) others_changed: bool,
    /// Someone chose the CSV file's encoding, and opening its bytes again would find another. They
    /// can't be kept with the changes since for crash recovery, only whole.
    pub(crate) encoding_chosen: bool,
    /// It was written since it was opened, and what's kept for crash recovery may be that copy (see `recovery_take`).
    written: bool,
    /// What's sent holds its markup itself, and doesn't point into what it replaces.
    whole: bool,
    /// A crash log for a copy that was written is being put back: what each step replaces is there, maybe written otherwise.
    rewritten: bool,
    /// The last number a new picture or shape got here. Another one never gets it again: someone else may still change
    /// the first.
    last_shape: u32,
    pub(crate) replica: Option<office_engine::collab::Replica<CStep>>,
    /// The changes made since an agent's first, to undo the agent's (see `agents`).
    pub(crate) trail: Option<office_engine::trail::Trail<CStep>>,
    /// What the last undo or redo left as it is, since someone else changed it after.
    pub(crate) undo_stays: office_engine::collab::Stays,
    /// The cell being typed in while its text isn't in the workbook yet.
    pub(crate) typing: Option<Typing>,
    /// The cell a comment is being written for (`None` once it's deleted).
    pub(crate) comment_at: Option<(usize, Option<CellRef>)>,
    /// How many steps of the change being taken still go with the rows or columns it inserted or
    /// deleted, and what they are here (`collab`).
    pub(crate) companions: Option<(usize, Vec<CStep>)>,
    /// The table that a step just taken had grow: its cells come next, and then the rules on them.
    growing: Option<grow::Growing>,
    /// The table whose columns the change being taken just called something else, and what.
    renaming: Option<(String, headers::Renamed)>,
    /// What it has done itself so far (`collab`).
    pub(crate) made: collab::Made,
    /// The sheets it and the changes put on again after it removed, as they were.
    pub(crate) removed: Vec<std::sync::Arc<Sheet>>,
    pub(crate) journal: Option<office_engine::collab::Journal<CStep>>,
    /// While a change's formulas are worked out: the results that change with it, for undo.
    results: Option<crate::calc::Changes>,
}

/// A block of the grid drawn: items in grid pixels.
#[derive(Clone, Debug, Serialize)]
pub struct GridPaint {
    pub items: Vec<Item>,
}

/// A cell as the formula bar and inspector see it.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CellInfo {
    /// `B7`.
    pub address: String,
    /// What typing in it starts from: the formula with `=`, or the value as text.
    pub input: String,
    /// What it shows.
    pub display: String,
    pub number_format: String,
    pub font: Option<String>,
    /// Points.
    pub size: f64,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    /// `#RRGGBB`, with the theme's name for one of its colors (`#8FAADC@accent1+40`), as the rest are.
    pub color: Option<String>,
    pub fill: Option<String>,
    /// What it's filled with in place of a color: a pattern and its colors in front and behind, or a gradient.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pattern: Option<(String, String, String)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gradient: Option<fills::CellGradient>,
    pub align: Option<String>,
    pub valign: Option<String>,
    pub wrap: bool,
    pub shrink: bool,
    /// Whether it can't be changed on a protected sheet, and whether its formula doesn't show there.
    pub locked: bool,
    pub hidden: bool,
    /// Its formula is one of those, so `input` is empty.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub formula_hidden: bool,
    pub diagonal_up: bool,
    pub diagonal_down: bool,
    /// The color of its borders, if it has any.
    pub border_color: Option<String>,
    pub border_style: Option<String>,
    /// Whether the cell is part of a merged range.
    pub merged: bool,
    /// The last row and column of the merged cells it's the first of.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reaches: Option<(u32, u32)>,
    /// The cell's data validation: its list and input message.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub validation: Option<crate::validation::ValidationInfo>,
    /// The same rule as the inspector edits it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub validation_rule: Option<crate::rules::ValidationSpec>,
    /// Where the cell links to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<LinkView>,
    /// The table the cell is in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table: Option<TableView>,
    /// It has a sparkline.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub spark: bool,
    /// Its formula wasn't worked out again: it shows the result stored in the file.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub kept: bool,
}

/// The corner mark on a formula that kept the file's result: quiet, and readable on light and
/// dark fills.
const KEPT_MARK: &str = "#8a8f98";

/// Cap cached per-sheet grids, parsed CF rule sets, and chart views so flipping through large
/// multi-sheet workbooks stays bounded in memory.
const MAX_GRID_CACHE_SHEETS: usize = 32;
const MAX_CF_CACHE_SHEETS: usize = 16;
pub(crate) const MAX_CHART_CACHE_SHEETS: usize = 16;

pub(crate) struct CachedChart {
    pub(crate) view: Option<ChartView>,
    pub(crate) look: Option<(Option<office_core::model::ChartLook>, Option<Vec<usize>>)>,
    pub(crate) refs: Option<Vec<(usize, Range)>>,
}

impl CachedChart {
    fn affected_by_sheet(&self, sheet: usize, cells: &[CellRef]) -> bool {
        let Some(refs) = &self.refs else { return true };
        refs.iter().any(|(s, r)| *s == sheet && cells.iter().any(|&at| r.contains(at)))
    }

    fn affected_by_keys(&self, keys: &[crate::CellKey]) -> bool {
        let Some(refs) = &self.refs else { return true };
        refs.iter().any(|(s, r)| keys.iter().any(|&(ks, kr, kc)| ks == *s && r.contains(CellRef::new(kr, kc))))
    }
}

type PivotAreaCache = HashMap<usize, (u64, Vec<Vec<Range>>)>;

pub(crate) struct ChartSheetCache {
    pub(crate) grid_rev: u64,
    pub(crate) version: u64,
    pub(crate) entries: Vec<CachedChart>,
}

impl SheetsView {
    /// Opens a workbook or a CSV file (`name` tells which, with the bytes).
    pub fn open(bytes: &[u8], name: &str) -> office_core::Result<SheetsView> {
        Self::open_with_now(bytes, name, None)
    }

    /// Opens a workbook or CSV file with a known clock serial, avoiding duplicate open-time passes.
    pub fn open_with_now(bytes: &[u8], name: &str, now: Option<f64>) -> office_core::Result<SheetsView> {
        Self::open_with_now_arc(std::sync::Arc::from(bytes), name, now)
    }

    /// Opens a workbook whose bytes are already shared, without copying its zip again.
    pub fn open_with_now_arc(bytes: std::sync::Arc<[u8]>, name: &str, now: Option<f64>) -> office_core::Result<SheetsView> {
        Self::open_with_locale_arc(bytes, name, now, None)
    }

    /// Set the locale before evaluating uncached formulas. Workbook date formats take precedence.
    pub fn open_with_locale_arc(
        bytes: std::sync::Arc<[u8]>,
        name: &str,
        now: Option<f64>,
        order: Option<crate::eval::DateOrder>,
    ) -> office_core::Result<SheetsView> {
        // Only a workbook (a zip) or CSV (text): a zip that's another kind of document fails
        // with what it is.
        let compiler = Compiler::new().with_layer(Sheets);
        let mut doc = if office_core::is_zip(&bytes) {
            compiler.read_arc_as::<Xlsx>(bytes, Some(name))?
        } else {
            compiler.read_arc_as::<Csv>(bytes, Some(name))?
        };
        let kind = doc.kind;
        // A CSV file is edited as a workbook of one sheet, and saved back as CSV.
        if kind == Kind::Csv || order.is_some() {
            crate::excel_mut(&mut doc).locale_date_order = order;
        }
        Ok(SheetsView::from_document_with_now(doc, kind, now))
    }

    /// A new, empty workbook (or CSV file).
    pub fn blank(kind: Kind) -> SheetsView {
        let doc = Document::new(Kind::Sheets);
        let bytes = Compiler::new().with_layer(Sheets).write_as::<Xlsx>(&doc).expect("a new workbook writes");
        let mut v = SheetsView::open(&bytes, "Book.xlsx").expect("a new workbook reads");
        v.kind = kind;
        v
    }

    pub fn from_document(doc: Document, kind: Kind) -> SheetsView {
        Self::from_document_with_now(doc, kind, None)
    }

    pub fn from_document_with_now(mut doc: Document, kind: Kind, now: Option<f64>) -> SheetsView {
        // With the clock known at open (see set_now), the static cycle pre-check and uncached
        // formula pass share one parsed AST graph, and formula-free workbooks skip evaluation.
        let (has_formulas, circular, calc) = crate::open_evaluate_with_engine(&mut doc, now);
        let mut view = SheetsView { now, circular, has_formulas, calc, ..Self::scratch(doc, kind) };
        view.note_kept();
        view
    }

    /// A workbook to change without showing it: its formulas aren't worked out.
    pub(crate) fn scratch(doc: Document, kind: Kind) -> SheetsView {
        SheetsView {
            doc,
            kind,
            measure: Measure::new(),
            styles: Styles::new(),
            cache: flow::Cache::new(),
            sel: SheetSel::default(),
            history: History::new(),
            saved: 0,
            styles_sent: 0,
            grids: HashMap::new(),
            drawn: Default::default(),
            slicer_labels: Default::default(),
            slicer_places: Default::default(),
            slicers_held: Vec::new(),
            pivot_areas: std::cell::RefCell::new(HashMap::new()),
            chart_cache: HashMap::new(),
            chart_version_seq: std::cell::Cell::new(1),
            revision: 1,
            grid_revision: 1,
            cf_cache: HashMap::new(),
            hidden_rows: Vec::new(),
            pending_cut: None,
            folder: None,
            comments_sent: None,
            now: None,
            circular: Vec::new(),
            has_formulas: false,
            calc: None,
            shared_styles: 0,
            shared_dxfs: 0,
            others_changed: false,
            encoding_chosen: false,
            written: false,
            last_shape: 0,
            whole: false,
            rewritten: false,
            replica: None,
            trail: None,
            undo_stays: Default::default(),
            typing: None,
            comment_at: None,
            companions: None,
            growing: None,
            renaming: None,
            made: Default::default(),
            removed: Vec::new(),
            journal: None,
            results: None,
        }
    }

    /// Whether the current values can be exported as they are: a Sheets workbook with no
    /// formula still missing its result.
    fn can_export_values(&self) -> bool {
        if self.kind != Kind::Sheets {
            return false;
        }
        !(self.has_formulas
            && self
                .sheets()
                .iter()
                .flat_map(|s| &s.rows)
                .flat_map(|r| &r.cells)
                .any(|c| (c.value.is_empty() || matches!(&c.value, Value::Text(t) if t.is_empty())) && crate::cell_has_formula(c)))
    }

    /// Export from the current values, without writing and reopening the workbook: for a big one,
    /// that takes several times as long as writing the CSV, and as much memory again. Leave
    /// unusually large expansions and formulas needing evaluation to the conversion worker.
    /// It gets a CSV file whose encoding someone chose as Unicode, or it would find another.
    pub fn export_csv(&mut self) -> office_core::Result<Option<Vec<u8>>> {
        if self.encoding_chosen {
            return self.unicode_csv().map(Some);
        }
        if !self.can_export_values() {
            return Ok(None);
        }
        let sheets = self.sheets();
        if let Some(sheet) = sheets.iter().find(|s| !s.hidden).or(sheets.first()) {
            // Sparse rows and repeated shared strings can each make a small file expand many times.
            // Below these, writing takes a fraction of a second, or about one if they're all dates.
            const MAX_FIELDS: u64 = 2_500_000;
            const MAX_TEXT: usize = 32 * 1024 * 1024;
            let mut fields = sheet.rows.last().map_or(0, |r| u64::from(r.index) + 1);
            let mut text = 0usize;
            for row in &sheet.rows {
                fields += row.cells.last().map_or(0, |c| u64::from(c.col) + 1);
                if fields > MAX_FIELDS {
                    return Ok(None);
                }
                for c in &row.cells {
                    match &c.value {
                        Value::Text(s) => text = text.saturating_add(s.len()),
                        Value::Rich(_) => return Ok(None),
                        Value::Error(s) => text = text.saturating_add(s.len()),
                        _ => {}
                    }
                    if text > MAX_TEXT {
                        return Ok(None);
                    }
                }
            }
        }
        crate::write_csv(&self.doc).map(Some)
    }

    /// Export all visible sheets from live values when the tables are small enough to write on the editor thread.
    pub fn export_markdown(&self) -> office_core::Result<Option<String>> {
        if !self.can_export_values() {
            return Ok(None);
        }
        // Markdown pads every row to the widest one, across all visible sheets. Keep large expansions on the worker.
        let mut fields = 0u64;
        let mut text = 0usize;
        for sheet in self.sheets().iter().filter(|s| !s.hidden) {
            text = text.saturating_add(sheet.name.len());
            if text > 2 * 1024 * 1024 {
                return Ok(None);
            }
            let Some(used) = sheet.used_range() else { continue };
            fields = fields.saturating_add((u64::from(used.end.row) + 2).saturating_mul(u64::from(used.end.col) + 1));
            if fields > 500_000 {
                return Ok(None);
            }
            for cell in sheet.rows.iter().flat_map(|r| &r.cells) {
                let bytes = match &cell.value {
                    Value::Text(s) => s.len(),
                    Value::Error(s) => s.len(),
                    Value::Rich(_) => return Ok(None),
                    Value::Number(n) if !n.is_finite() => return Ok(None),
                    // Plain decimal notation can take over 320 bytes for a subnormal f64.
                    Value::Number(n) if n.abs() >= 1e15 || (*n != 0. && n.abs() < 1e-6) => 350,
                    _ => 0,
                };
                text = text.saturating_add(bytes);
                if text > 2 * 1024 * 1024 {
                    return Ok(None);
                }
            }
        }
        office_core::markdown::sheets_to_markdown(self.sheets()).map(Some)
    }

    pub fn save(&mut self) -> office_core::Result<Vec<u8>> {
        self.written = true;
        let compiler = Compiler::new().with_layer(Sheets);
        if self.kind == Kind::Csv {
            crate::write_csv(&self.doc)
        } else {
            let was = outline::say_depths(self.sheets_mut());
            let out = compiler.write_as::<Xlsx>(&self.doc);
            was.into_iter().for_each(|(i, origin)| self.sheets_mut()[i].origin = origin);
            out
        }
    }

    pub fn mark_saved(&mut self) {
        self.saved = self.history.version();
        self.others_changed = false;
    }

    pub fn is_dirty(&self) -> bool {
        self.history.version() != self.saved || self.others_changed
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn grid_revision(&self) -> u64 {
        self.grid_revision
    }

    /// The order this computer writes dates in, for reading text such as `20/09/2026` as a
    /// date in formulas, when the workbook's own date formats don't say.
    pub fn set_date_order(&mut self, order: crate::eval::DateOrder) {
        crate::excel_mut(&mut self.doc).locale_date_order = Some(order);
    }

    /// Sets what NOW() and TODAY() give, and works out the formulas that have no result yet.
    /// Opening a file must keep its cached results: our evaluator cannot reproduce every
    /// formula Excel supports.
    pub fn set_now(&mut self, serial: f64) {
        if self.now == Some(serial) {
            return;
        }
        self.now = Some(serial);
        // Conditional formatting rules capture `now` for TODAY()/NOW() evaluation.
        self.cf_cache.clear();
        if !self.has_formulas {
            return;
        }
        // A circular reference's cached result is whatever the app that saved it got to round
        // the loop, so it is 0 instead, before the formulas that read it are worked out. (Not in
        // a workbook that iterates: Excel put it there on purpose, and it isn't in the list.)
        // Without the clock, NOW() would make some look circular.
        if self.calc.is_none() {
            let (engine, _) = crate::calc::CalcEngine::build(&self.doc);
            if engine.formula_count() == 0 {
                self.has_formulas = false;
                self.circular.clear();
                return;
            }
            self.calc = Some(engine);
        }
        let calc = self.calc.as_mut().unwrap();
        self.circular = calc.find_circular(&self.doc, self.now, &self.circular);
        let mut zeroed = false;
        if let Body::Workbook { sheets } = &mut self.doc.body {
            for &(s, c) in &self.circular {
                let cell = sheets[s].cell_mut(c);
                if cell.value != Value::Number(0.0) {
                    cell.value = Value::Number(0.0);
                    zeroed = true;
                }
            }
        }
        // Evaluate only uncached formulas using the already-parsed ASTs.
        let mut uncached: Vec<crate::CellKey> = Vec::new();
        if let Body::Workbook { sheets } = &self.doc.body {
            for &(s, r, c) in calc.parsed.keys() {
                if sheets.get(s).is_some_and(|sh| sh.value(CellRef::new(r, c)).is_empty()) {
                    uncached.push((s, r, c));
                }
            }
        }
        uncached.sort_unstable();
        let worked_out = if uncached.is_empty() {
            false
        } else {
            let mut calc = self.calc.take().unwrap();
            let count = calc.evaluate_only(&mut self.doc, self.now, &uncached);
            self.calc = Some(calc);
            self.note_kept();
            count > 0
        };
        if worked_out || zeroed {
            self.changed(None);
        }
    }

    /// For the layout check: on sheet `sheet`, text that reads as a number (`numbers`) and
    /// formulas that refer to a cell that's gone (`broken`), each as `(row, col, what it holds)`,
    /// and numbers typed in among matching formulas (`typed`), at most `limit` of each.
    pub fn check_cells(&self, sheet: usize, limit: usize) -> CheckedCells {
        let mut out = CheckedCells::default();
        let Some(s) = self.sheets().get(sheet) else { return out };
        out.typed = self.typed_over(sheet, limit);
        for row in &s.rows {
            for cell in &row.cells {
                let at = CellRef::new(row.index, cell.col);
                let formula = cell.formula.as_deref().map(String::as_str);
                // A shared formula's copies have no text of their own: one showing #REF! is looked up.
                let shows_ref = matches!(&cell.value, Value::Error(e) if &**e == "#REF!");
                let broken = match formula {
                    Some(f) => crate::check::has_ref_error(f),
                    None => shows_ref && crate::formula(&self.doc, sheet, at).is_some_and(|f| crate::check::has_ref_error(&f)),
                };
                if broken && out.broken.len() < limit {
                    let text = crate::formula(&self.doc, sheet, at).map(|f| format!("={f}")).unwrap_or_else(|| "#REF!".into());
                    out.broken.push((at.row, at.col, text));
                } else if formula.is_none() && out.numbers.len() < limit {
                    if let Value::Text(t) = &cell.value {
                        if crate::check::reads_as_number(t) && crate::formula(&self.doc, sheet, at).is_none() {
                            out.numbers.push((at.row, at.col, t.to_string()));
                        }
                    }
                }
                if out.broken.len() >= limit && out.numbers.len() >= limit {
                    return out;
                }
            }
        }
        out
    }

    fn typed_over(&self, sheet: usize, limit: usize) -> Vec<(u32, u32, String, String)> {
        if !self.has_formulas {
            return Vec::new();
        }
        let built;
        let calc = match &self.calc {
            Some(calc) => calc,
            None => {
                built = crate::calc::CalcEngine::build(&self.doc).0;
                &built
            }
        };
        let parsed = |at: CellRef| calc.parsed.get(&(sheet, at.row, at.col)).map(|e| &**e);
        let filled = |at: CellRef| calc.arrays.children.contains_key(&(sheet, at.row, at.col));
        crate::check::typed_over(&self.sheets()[sheet], parsed, filled)
            .into_iter()
            .filter_map(|(at, near)| {
                // A date is often fixed on purpose.
                if crate::numfmt::is_date_format(&format_of(&self.doc, sheet, at).number_format) {
                    return None;
                }
                // A hidden formula stays hidden, so there's nothing to say about it.
                let theirs = self.cell_info(sheet, near).input;
                let (rows, cols) = (i64::from(at.row) - i64::from(near.row), i64::from(at.col) - i64::from(near.col));
                let here = crate::formula::shift(theirs.strip_prefix('=')?, rows, cols).ok()?;
                // A format can show a number without its digits, like a dash for 0.
                let shown = crate::display(&self.doc, sheet, at);
                let shown = if shown.contains(|c: char| c.is_ascii_digit()) { shown } else { self.cell_info(sheet, at).input };
                Some((at.row, at.col, shown, format!("={here}")))
            })
            .take(limit)
            .collect()
    }

    /// The formulas in a circular reference (sheet index and cell), in sheet order.
    pub fn circular(&self) -> &[(usize, CellRef)] {
        &self.circular
    }

    /// Marks `has_formulas` if a step could have introduced or modified a formula.
    pub(crate) fn note_step_formulas(&mut self, step: &CStep) {
        if self.has_formulas {
            return;
        }
        match step {
            CStep::Cells { cells, .. } => {
                if cells.iter().any(|(_, old, new)| {
                    old.as_ref().is_some_and(crate::cell_has_formula) || new.as_ref().is_some_and(crate::cell_has_formula)
                }) {
                    self.has_formulas = true;
                }
            }
            CStep::InsertSheet { sheet, .. } | CStep::RemoveSheet { sheet, .. } => {
                if sheet.rows.iter().any(|r| r.cells.iter().any(crate::cell_has_formula)) {
                    self.has_formulas = true;
                }
            }
            // Rules, links and comments aren't formulas in cells.
            CStep::Follow { names, .. } if names.is_empty() => {}
            CStep::Sheet { .. } | CStep::Book { .. } | CStep::Follow { .. } | CStep::Names { .. } | CStep::Part { .. } => {
                self.has_formulas = true;
            }
            CStep::SheetMeta { .. }
            | CStep::Rows { .. }
            | CStep::Merges { .. }
            | CStep::MoveSheet { .. }
            | CStep::HideSheet { .. }
            | CStep::RenameSheet { .. }
            | CStep::Results(_)
            | CStep::Grow(_)
            | CStep::ChartRefs { .. }
            | CStep::Shapes { .. }
            | CStep::Charts { .. } => {}
        }
    }

    /// Works all formulas out again after a structural change (rebuilding the calc cache if needed).
    pub(crate) fn recalculate(&mut self) {
        if !self.has_formulas {
            return;
        }
        if self.calc.is_none() {
            let (mut engine, _) = crate::calc::CalcEngine::build(&self.doc);
            if engine.formula_count() == 0 {
                self.has_formulas = false;
                self.circular.clear();
                // The last formula may have been an array, taken out by someone else.
                engine.rejoin(&mut self.doc);
                return;
            }
            self.calc = Some(engine);
        }
        let mut calc = self.calc.take().unwrap();
        calc.rejoin(&mut self.doc);
        let circular = calc.evaluate_all(&mut self.doc, self.now, &self.circular, self.results.as_mut());
        if calc.arrays.has_dynamic() {
            // They may reach past what was the last used row or column.
            self.grids.clear();
            self.grid_revision += 1;
        }
        self.has_formulas = calc.formula_count() > 0;
        self.circular = circular;
        self.calc = if self.has_formulas { Some(calc) } else { None };
        self.note_kept();
        self.invalidate_cf_values_all();
        self.invalidate_charts_all();
    }

    /// Incrementally recalculates only formulas affected by `changed_cells` (plus volatiles/dynamic
    /// formulas). Falls back to building `CalcEngine` and running a full pass if uncached.
    pub(crate) fn recalculate_changed(&mut self, changed_cells: &[crate::CellKey]) {
        if !self.has_formulas {
            return;
        }
        let Some(mut calc) = self.calc.take() else {
            self.recalculate();
            return;
        };
        if calc.formula_count() == 0 && !calc.spills.pending() {
            self.has_formulas = false;
            self.circular.clear();
            return;
        }
        let (circular, dirty) = calc.evaluate_incremental(&mut self.doc, self.now, changed_cells, &self.circular, self.results.as_mut());
        self.has_formulas = calc.formula_count() > 0;
        self.circular = circular;
        let arrays = calc.arrays.has_dynamic();
        self.calc = if self.has_formulas { Some(calc) } else { None };
        self.note_kept();
        if arrays {
            for (&sheet, grid) in &self.grids {
                if dirty.iter().any(|&(s, r, c)| s == sheet && (r >= grid.content.0 || c >= grid.content.1)) {
                    self.grids.clear();
                    self.grid_revision += 1;
                    break;
                }
            }
        }
        if !dirty.is_empty() && self.cf_cache.values().any(crate::conditional::Rules::has_populated_value_caches) {
            self.invalidate_cf_values_for_keys(&dirty);
        }
        if !dirty.is_empty() && !self.chart_cache.is_empty() {
            self.invalidate_charts_for_keys(&dirty);
        }
    }

    /// Re-evaluates only cells whose evaluation was deferred until `office_sheets_on_demand.wasm`
    /// arrived (plus their transitive static dependents), without touching unrelated cached
    /// volatile formulas such as `NOW()`, `TODAY()`, or `RAND()`.
    pub(crate) fn recalculate_deferred(&mut self, deferred_cells: &[crate::CellKey]) {
        if !self.has_formulas || deferred_cells.is_empty() {
            return;
        }
        let Some(mut calc) = self.calc.take() else {
            self.recalculate();
            return;
        };
        if calc.formula_count() == 0 && !calc.spills.pending() {
            self.has_formulas = false;
            self.circular.clear();
            return;
        }
        let (circular, dirty) = calc.evaluate_deferred(&mut self.doc, self.now, deferred_cells, &self.circular, self.results.as_mut());
        self.has_formulas = calc.formula_count() > 0;
        self.circular = circular;
        let arrays = calc.arrays.has_dynamic();
        self.calc = if self.has_formulas { Some(calc) } else { None };
        self.note_kept();
        if arrays {
            for (&sheet, grid) in &self.grids {
                if dirty.iter().any(|&(s, r, c)| s == sheet && (r >= grid.content.0 || c >= grid.content.1)) {
                    self.grids.clear();
                    self.grid_revision += 1;
                    break;
                }
            }
        }
        if !dirty.is_empty() && self.cf_cache.values().any(crate::conditional::Rules::has_populated_value_caches) {
            self.invalidate_cf_values_for_keys(&dirty);
        }
        if !dirty.is_empty() && !self.chart_cache.is_empty() {
            self.invalidate_charts_for_keys(&dirty);
        }
    }

    pub(crate) fn with_pivot_areas<R>(&self, sheet: usize, f: impl FnOnce(&[Vec<Range>]) -> R) -> R {
        let rev = self.grid_revision;
        let mut cache = self.pivot_areas.borrow_mut();
        let fresh = cache.get(&sheet).is_some_and(|(r, _)| *r == rev);
        if !fresh {
            if cache.len() >= MAX_GRID_CACHE_SHEETS {
                cache.clear();
            }
            let areas = crate::pivots::on_sheet(&self.doc, sheet);
            cache.insert(sheet, (rev, areas));
        }
        f(&cache[&sheet].1)
    }

    /// Whether any formula cell in this workbook is waiting for `office_sheets_on_demand.wasm`.
    pub fn has_deferred_eval(&self) -> bool {
        self.calc.as_ref().is_some_and(|c| !c.deferred.is_empty())
    }

    /// Allocates a strictly monotonic chart revision token that cannot collide after eviction.
    pub(crate) fn next_chart_version(&self) -> u64 {
        let next = self.chart_version_seq.get().wrapping_add(1).max(1);
        self.chart_version_seq.set(next);
        next
    }

    /// Monotonic version of `sheet`'s charts; stays constant across unrelated cell edits.
    pub fn charts_revision(&self, sheet: usize) -> u64 {
        if self.sheets().get(sheet).is_none_or(|s| s.charts.is_empty()) {
            return 0;
        }
        match self.chart_cache.get(&sheet) {
            Some(c) if c.grid_rev == self.grid_revision => c.version,
            _ => self.next_chart_version(),
        }
    }

    fn invalidate_charts_all(&mut self) {
        let next = self.next_chart_version();
        for cache in self.chart_cache.values_mut() {
            let mut any = false;
            for entry in &mut cache.entries {
                if entry.view.take().is_some() {
                    any = true;
                }
            }
            if any {
                cache.version = next;
            }
        }
    }

    fn invalidate_charts_for_sheet_cells(&mut self, sheet: usize, cells: &[CellRef]) {
        let mut next = None;
        for cache in self.chart_cache.values_mut() {
            let mut any = false;
            for entry in &mut cache.entries {
                if entry.view.is_some() && entry.affected_by_sheet(sheet, cells) {
                    entry.view = None;
                    any = true;
                }
            }
            if any {
                cache.version = *next.get_or_insert_with(|| {
                    let v = self.chart_version_seq.get().wrapping_add(1).max(1);
                    self.chart_version_seq.set(v);
                    v
                });
            }
        }
    }

    fn invalidate_charts_for_keys(&mut self, keys: &[crate::CellKey]) {
        let mut next = None;
        for cache in self.chart_cache.values_mut() {
            let mut any = false;
            for entry in &mut cache.entries {
                if entry.view.is_some() && entry.affected_by_keys(keys) {
                    entry.view = None;
                    any = true;
                }
            }
            if any {
                cache.version = *next.get_or_insert_with(|| {
                    let v = self.chart_version_seq.get().wrapping_add(1).max(1);
                    self.chart_version_seq.set(v);
                    v
                });
            }
        }
    }

    pub fn doc(&self) -> &Document {
        &self.doc
    }

    /// Mutable access to the underlying workbook; marks formulas as potentially present and drops
    /// the cached dependency graph so subsequent edits and [`Self::set_now`] stay exact.
    pub fn doc_mut(&mut self) -> &mut Document {
        self.has_formulas = true;
        self.calc = None;
        self.cf_cache.clear();
        self.grids.clear();
        self.pivot_areas.borrow_mut().clear();
        self.chart_cache.clear();
        &mut self.doc
    }

    pub fn sheets(&self) -> &[Sheet] {
        match &self.doc.body {
            Body::Workbook { sheets } => sheets,
            _ => &[],
        }
    }

    pub(crate) fn sheets_mut(&mut self) -> &mut Vec<Sheet> {
        match &mut self.doc.body {
            Body::Workbook { sheets } => sheets,
            _ => panic!("a sheets view holds a workbook"),
        }
    }

    /// The names of sheets hidden so that Excel's own Unhide doesn't list them.
    pub fn very_hidden(&self) -> Vec<&str> {
        let list = self.doc.origin.get().and_then(|w| w.child(ns::X, "sheets"));
        list.into_iter()
            .flat_map(|l| l.elements())
            .filter(|s| s.attr("state") == Some("veryHidden"))
            .filter_map(|s| s.attr("name"))
            .collect()
    }

    pub fn selection(&self) -> SheetSel {
        self.sel
    }

    /// The sheet's columns and rows, worked out once per change.
    pub fn grid(&mut self, sheet: usize) -> &Grid {
        if !self.grids.contains_key(&sheet) {
            if self.grids.len() >= MAX_GRID_CACHE_SHEETS {
                self.grids.clear();
            }
            let g = self.make_grid(sheet);
            self.grids.insert(sheet, g);
        }
        &self.grids[&sheet]
    }

    pub(crate) fn ensure_cf_rules(&mut self, sheet: usize) {
        if !self.cf_cache.contains_key(&sheet) {
            if self.cf_cache.len() >= MAX_CF_CACHE_SHEETS {
                self.cf_cache.clear();
            }
            let r = crate::conditional::Rules::read(&self.doc, sheet, self.now);
            self.cf_cache.insert(sheet, r);
        }
    }

    pub(crate) fn changed(&mut self, sheet: Option<usize>) {
        match sheet {
            Some(s) => {
                self.grids.remove(&s);
                self.cf_cache.remove(&s);
                self.pivot_areas.borrow_mut().remove(&s);
                self.chart_cache.remove(&s);
                for (&other, cache) in &mut self.chart_cache {
                    if other != s {
                        let mut any = false;
                        for entry in &mut cache.entries {
                            if entry.view.is_some() && entry.refs.as_ref().is_none_or(|rs| rs.iter().any(|(rs_s, _)| *rs_s == s)) {
                                entry.view = None;
                                any = true;
                            }
                        }
                        if any {
                            let v = self.chart_version_seq.get().wrapping_add(1).max(1);
                            self.chart_version_seq.set(v);
                            cache.version = v;
                        }
                    }
                }
                for (&other, rules) in &mut self.cf_cache {
                    if other != s {
                        rules.invalidate_cross_sheet_values();
                    }
                }
            }
            None => {
                self.grids.clear();
                self.cf_cache.clear();
                self.pivot_areas.borrow_mut().clear();
                self.chart_cache.clear();
                self.slicer_labels = Default::default();
            }
        }
        self.revision += 1;
        self.grid_revision += 1;
    }

    pub(crate) fn cells_changed(&mut self, sheet: usize, cells: &[CellRef]) {
        for (&cached_sheet, rules) in &mut self.cf_cache {
            if cached_sheet == sheet {
                rules.invalidate_cells_and_ranges(cells, &[]);
            } else {
                rules.invalidate_cross_sheet_values();
            }
        }
        if !self.chart_cache.is_empty() {
            self.invalidate_charts_for_sheet_cells(sheet, cells);
        }
        self.revision += 1;
        if let Some(g) = self.grids.get(&sheet) {
            let needs_grid = cells.iter().any(|at| at.row >= g.content.0 || at.col >= g.content.1);
            if needs_grid {
                self.grids.remove(&sheet);
                self.grid_revision += 1;
            }
        }
    }

    fn invalidate_cf_values_all(&mut self) {
        for rules in self.cf_cache.values_mut() {
            rules.invalidate_all_values();
        }
    }

    fn invalidate_cf_values_for_keys(&mut self, keys: &[crate::CellKey]) {
        if self.cf_cache.is_empty() {
            return;
        }
        // Large cascades clear value caches per touched sheet rather than scanning every cell.
        if keys.len() > 256 {
            let mut touched_sheets = crate::FxHashSet::default();
            for &(s, _, _) in keys {
                touched_sheets.insert(s);
            }
            for (&s, rules) in &mut self.cf_cache {
                if touched_sheets.contains(&s) {
                    rules.invalidate_all_values();
                } else {
                    rules.invalidate_cross_sheet_values();
                }
            }
            return;
        }
        let mut by_sheet: HashMap<usize, (Vec<CellRef>, Vec<Range>)> = HashMap::new();
        let sheets = self.sheets();
        for &(s, r, c) in keys {
            let at = CellRef::new(r, c);
            let entry = by_sheet.entry(s).or_default();
            entry.0.push(at);
            if let Some(range) = sheets
                .get(s)
                .and_then(|sh| sh.cell(at))
                .and_then(|cell| cell.origin.get())
                .and_then(|o| o.child(ns::X, "f"))
                .filter(|f| f.attr("t") == Some("array"))
                .and_then(|f| f.attr("ref"))
                .and_then(Range::parse)
            {
                entry.1.push(range);
            }
        }
        for (&s, rules) in &mut self.cf_cache {
            if let Some((cells, ranges)) = by_sheet.get(&s) {
                rules.invalidate_cells_and_ranges(cells, ranges);
            } else {
                rules.invalidate_cross_sheet_values();
            }
        }
    }

    fn make_grid(&self, sheet: usize) -> Grid {
        let Some(s) = self.sheets().get(sheet) else { return Grid::default() };
        let used = lines::end_of_use(s);
        let merges_end = s.merges.iter().map(|m| (m.end.row, m.end.col)).fold((0, 0), |a, b| (a.0.max(b.0), a.1.max(b.1)));
        let sparks = sparks::read(&self.doc, s);
        // Room for the charts, pictures and sparklines too.
        let charts_end = s
            .charts
            .iter()
            .map(|c| c.anchor)
            .chain(s.pictures.iter().map(|p| p.anchor))
            .chain(slicers::frames_of(s).iter().map(|f| f.at))
            .map(|a| a.to.unwrap_or(a.from))
            .map(|p| (p.row, p.col))
            .chain(sparks.iter().flat_map(sparks::Sparks::cells).map(|c| (c.row, c.col)))
            .fold((0, 0), |a, p| (a.0.max(p.0), a.1.max(p.1)));
        let content = (
            used.map(|u| u.row.saturating_add(1)).unwrap_or(0).max(merges_end.0.saturating_add(1)).max(charts_end.0.saturating_add(1)),
            used.map(|u| u.col.saturating_add(1)).unwrap_or(0).max(merges_end.1.saturating_add(1)).max(charts_end.1.saturating_add(1)),
        );
        // A size someone set, but never cutting off what's there; otherwise room to carry on.
        let (rows, cols) = match s.size {
            Some((r, c)) => (r.max(content.0), c.max(content.1)),
            None => (content.0.saturating_add(200), content.1.max(26).saturating_add(26)),
        };
        // No further than Excel's last row and column: a row numbered in the billions (a damaged
        // file) would otherwise ask for gigabytes of row positions.
        let (rows, cols) = (rows.min(crate::MAX_ROWS), cols.min(crate::MAX_COLS));
        let content = (content.0.min(rows), content.1.min(cols));
        let origin = s.origin.get();
        let fmt = origin.and_then(|o| o.child(ns::X, "sheetFormatPr"));
        let unit = CharWidth::of(&self.doc);
        let plain_width = lines::default_chars(origin, unit);
        let default_width = unit.px(plain_width).max(1.0);
        let default_height = fmt
            .and_then(|f| f.attr("defaultRowHeight"))
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|pt| pt.is_finite() && *pt > 0.0)
            .map(|pt| (pt * 96.0 / 72.0).round().max(1.0))
            .unwrap_or(20.0);
        let mut widths = Vec::new();
        if let Some(cols_el) = origin.and_then(|o| o.child(ns::X, "cols")) {
            for c in cols_el.children_named(ns::X, "col") {
                let n = |k: &str| c.attr(k).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
                let hidden = c.attr("hidden").and_then(office_core::units::parse_bool).unwrap_or(false);
                let w = if hidden {
                    Some(0.0)
                } else {
                    // A column with a format of its own has to say a width, which can be the usual one.
                    let own = |w: &f64| c.attr("customWidth").is_some() || (w - plain_width).abs() > 1e-6;
                    c.attr("width").and_then(|v| v.parse::<f64>().ok()).filter(|w| w.is_finite() && *w >= 0.0 && own(w)).map(|w| unit.px(w))
                };
                if let Some(w) = w {
                    if hidden || (w - default_width).abs() > 0.01 {
                        for col in n("min").max(1)..=n("max").min(cols) {
                            widths.push((col - 1, w));
                        }
                    }
                }
            }
        }
        let mut heights = Vec::new();
        let rest_hidden = hide::rest_hidden(s);
        for row in &s.rows {
            if rest_hidden {
                let o = row.origin.get();
                let height = o.and_then(|o| o.attr("ht")).and_then(|v| v.parse::<f64>().ok()).filter(|h| h.is_finite() && *h >= 0.0);
                let shows = !o.is_some_and(|o| hide::is_hidden(o, &hide::SIZE_OF_ROW));
                heights.push((row.index, if shows { height.map_or(default_height, |h| (h * 96.0 / 72.0).round()) } else { 0.0 }));
                continue;
            }
            let Some(o) = row.origin.get() else { continue };
            if o.attr("hidden").and_then(office_core::units::parse_bool).unwrap_or(false) {
                heights.push((row.index, 0.0));
            } else if let Some(h) = o.attr("ht").and_then(|v| v.parse::<f64>().ok()).filter(|h| h.is_finite() && *h >= 0.0) {
                if o.attr("customHeight").is_some() || (h - default_height * 0.75).abs() > 0.1 {
                    heights.push((row.index, (h * 96.0 / 72.0).round()));
                }
            }
        }
        let frozen = freeze::frozen(&s.origin);
        let frozen = (frozen.0.min(rows), frozen.1.min(cols));
        let widths = normalize_custom_sizes(widths, cols);
        let heights = normalize_custom_sizes(heights, rows);
        let col_axis = SparseAxis::from_sorted_unique(cols, default_width, &widths);
        let row_axis = SparseAxis::from_sorted_unique(rows, if rest_hidden { 0.0 } else { default_height }, &heights);
        let ((row_groups, summary_above), (col_groups, summary_left)) = (outline::read(s, true), outline::read(s, false));
        Grid {
            row_groups,
            col_groups,
            summary_above,
            summary_left,
            rows,
            cols,
            content,
            default_width,
            default_height,
            rest_hidden,
            widths,
            heights,
            frozen,
            rtl: view_flag(s, "rightToLeft").unwrap_or(false),
            filters: filter::views(&self.doc, s),
            row_breaks: origin.map_or(Vec::new(), |o| page_setup::breaks(o, "rowBreaks", rows)),
            col_breaks: origin.map_or(Vec::new(), |o| page_setup::breaks(o, "colBreaks", cols)),
            tables: table_look::read(&self.doc, s),
            pivots: on_demand::pivot_looks(&self.doc, s),
            sparks,
            col_axis,
            row_axis,
        }
    }

    fn style_of(&mut self, f: &CellFormat) -> para::StyleId {
        style_of(&self.doc, &mut self.styles, &mut self.measure, f)
    }

    /// Draws a block of a sheet: rows `r0..r1`, columns `c0..c1` (ends excluded), in grid pixels.
    pub fn paint(&mut self, host: &mut dyn Measurer, sheet: usize, r0: u32, r1: u32, c0: u32, c1: u32) -> GridPaint {
        let gridlines = self.show_gridlines(sheet);
        let mut paint = self.paint_inner(host, sheet, r0..r1, c0..c1, gridlines, Default::default());
        paint.items.extend(self.comment_marks(sheet, r0..r1, c0..c1));
        paint
    }

    /// [`SheetsView::paint`] with the gridlines chosen by the caller: paper has them only when the
    /// sheet's page setup says so, and [`SheetsView::print_page`] draws its own, as long as the page.
    pub fn paint_inner(
        &mut self,
        host: &mut dyn Measurer,
        sheet: usize,
        rows: std::ops::Range<u32>,
        cols: std::ops::Range<u32>,
        gridlines: bool,
        errors: page_setup::ErrorsAs,
    ) -> GridPaint {
        self.paint_block(host, sheet, rows, cols, gridlines, errors, false)
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_block(
        &mut self,
        host: &mut dyn Measurer,
        sheet: usize,
        rows: std::ops::Range<u32>,
        cols: std::ops::Range<u32>,
        gridlines: bool,
        errors: page_setup::ErrorsAs,
        dom: bool,
    ) -> GridPaint {
        let (r0, mut r1, c0, mut c1) = (rows.start, rows.end, cols.start, cols.end);
        self.grid(sheet);
        self.ensure_cf_rules(sheet);
        let SheetsView { doc, measure, styles, cache, grids, cf_cache, calc, revision, .. } = self;
        let kept = calc.as_ref().filter(|c| c.any_not_worked_out());
        let doc: &Document = doc;
        let rules = &cf_cache[&sheet];
        let grid = &grids[&sheet];
        let Some(s) = (match &doc.body {
            Body::Workbook { sheets } => sheets.get(sheet),
            _ => None,
        }) else {
            return GridPaint { items: Vec::new() };
        };
        r1 = r1.min(grid.rows);
        c1 = c1.min(grid.cols);
        let mut items = Vec::new();
        let visible_merges: Vec<&Range> =
            s.merges.iter().filter(|m| m.end.row >= r0 && m.start.row <= r1 && m.end.col >= c0 && m.start.col <= (c1 + 40)).collect();
        if gridlines {
            gridlines::paint(grid, &visible_merges, r0..r1, c0..c1, &mut items);
        }
        let covered = |at: CellRef| visible_merges.iter().copied().find(|m| m.contains(at));
        let mut texts = Vec::new();
        let mut borders = Vec::new();
        let start = s.rows.partition_point(|row| row.index < r0);
        // Merged ranges that start above or left of the block but reach into it are drawn whole.
        let mut extra: Vec<CellRef> = s
            .merges
            .iter()
            .filter(|m| {
                m.end.row >= r0 && m.start.row < r1 && m.end.col >= c0 && m.start.col < c1 && (m.start.row < r0 || m.start.col < c0)
            })
            .map(|m| m.start)
            .collect();
        extra.sort();
        // Carry borrowed row/cell references directly from the viewport scan so the paint loop
        // avoids doing two binary searches per visible cell.
        let mut cells: Vec<(CellRef, Option<&office_core::model::SheetRow>, Option<&office_core::model::SheetCell>)> = extra
            .into_iter()
            .map(|at| {
                let row_ref = s.rows.binary_search_by_key(&at.row, |row| row.index).ok().map(|i| &s.rows[i]);
                let cell_ref = row_ref.and_then(|row| row.cells.binary_search_by_key(&at.col, |c| c.col).ok().map(|i| &row.cells[i]));
                (at, row_ref, cell_ref)
            })
            .collect();
        // "Center across selection": an empty cell with it carries the text of a cell before it.
        let across = |c: &office_core::model::SheetCell| {
            c.style.is_some_and(|style| crate::excel(doc).is_some_and(|x| x.styles.centers_across(style)))
        };
        for row in s.rows[start..].iter().take_while(|row| row.index < r1).filter(|row| grid.height(row.index) > 0.0) {
            // Text running into the block from the cell to its left: start a column early.
            let lo = row.cells.partition_point(|c| c.col < c0);
            let mut from = lo.saturating_sub(1);
            while from > 0 && row.cells[from].value.is_empty() && across(&row.cells[from]) {
                from -= 1;
            }
            // From the next one too in a right-to-left sheet, where text at the left runs on to column A.
            let next = grid.rtl.then(|| row.cells.iter().find(|c| c.col >= c1 && !c.value.is_empty())).flatten();
            for c in row.cells[from..].iter().take_while(|c| c.col < c1).chain(next) {
                cells.push((CellRef::new(row.index, c.col), Some(row), Some(c)));
            }
        }
        // Rules can format cells that hold nothing, which the rows don't list.
        if !rules.is_empty() {
            let have: std::collections::HashSet<CellRef> = cells.iter().map(|(at, _, _)| *at).collect();
            let mut blank = Vec::new();
            for range in rules.blank_ranges() {
                for row in range.start.row.max(r0)..=range.end.row.min(r1.saturating_sub(1)) {
                    if grid.height(row) <= 0.0 {
                        continue;
                    }
                    for col in range.start.col.max(c0)..=range.end.col.min(c1.saturating_sub(1)) {
                        let at = CellRef::new(row, col);
                        if !have.contains(&at) {
                            blank.push(at);
                        }
                    }
                }
            }
            blank.sort();
            blank.dedup();
            cells.extend(blank.into_iter().map(|at| (at, None, None)));
        }
        // So do columns and rows with a format of their own, whose empty cells aren't listed
        // either. Only a fill or a border shows in one.
        let columns = lines::column_styles(s);
        let excel_opt = crate::excel(doc);
        let shows =
            |style: u32| excel_opt.map(|x| x.styles.format(style)).is_some_and(|f| fills::read(doc, &f).is_some() || f.border.shows());
        let columns: Vec<(u32, u32, u32, bool)> =
            columns.filter(|&(a, b, _)| a < c1 && b >= c0).map(|(a, b, style)| (a, b, style, shows(style))).collect();
        let mut line_styles: HashMap<CellRef, u32> = HashMap::new();
        let styled_rows: HashMap<u32, u32> = s.rows[start..]
            .iter()
            .take_while(|row| row.index < r1)
            .filter_map(|row| Some((row.index, lines::row_style(&row.origin)?)))
            .collect();
        if columns.iter().any(|c| c.3) || styled_rows.values().any(|&style| shows(style)) {
            let have: std::collections::HashSet<CellRef> = cells.iter().map(|(at, _, _)| *at).collect();
            for row in (r0..r1).filter(|&row| grid.height(row) > 0.0) {
                let own = styled_rows.get(&row).copied();
                if own.is_some_and(|style| !shows(style)) {
                    continue;
                }
                for col in c0..c1 {
                    let at = CellRef::new(row, col);
                    let style = own.or_else(|| columns.iter().find(|c| c.3 && (c.0..=c.1).contains(&col)).map(|c| c.2));
                    if let Some(style) = style {
                        line_styles.insert(at, style);
                        if !have.contains(&at) {
                            cells.push((at, None, None));
                        }
                    }
                }
            }
        }
        // And a table's empty cells, which have its stripes and lines.
        let styled = grid.tables.iter().map(|t| &t.range).chain(grid.pivots.iter().map(|p| &p.range));
        if !grid.tables.is_empty() || !grid.pivots.is_empty() {
            let have: std::collections::HashSet<CellRef> = cells.iter().map(|(at, _, _)| *at).collect();
            for range in styled {
                for row in (range.start.row.max(r0)..r1.min(range.end.row + 1)).filter(|&row| grid.height(row) > 0.0) {
                    let cols = range.start.col.max(c0)..c1.min(range.end.col + 1);
                    cells.extend(cols.map(|col| CellRef::new(row, col)).filter(|at| !have.contains(at)).map(|at| (at, None, None)));
                }
            }
        }
        let plain = if grid.tables.is_empty() && grid.pivots.is_empty() { None } else { excel_opt.map(|x| x.styles.format(0)) };
        // Stripes skip hidden rows. A row's cells come one after another, so its count is kept.
        let any_hidden = plain.is_some() && grid.heights.iter().any(|h| h.1 <= 0.0);
        let counted = std::cell::Cell::new((u32::MAX, 0, 0));
        let hidden = |from: u32, to: u32| {
            if any_hidden && (counted.get().0, counted.get().1) != (from, to) {
                let before = |row: u32| grid.heights.partition_point(|h| h.0 < row);
                counted.set((from, to, grid.heights[before(from)..before(to)].iter().filter(|h| h.1 <= 0.0).count() as u32));
            }
            counted.get().2
        };
        struct CachedStyle {
            fmt: CellFormat,
            fill: Option<CellFill>,
            style_id: para::StyleId,
            /// [`digit_ratio`]. A conditional format doesn't change the font or its size.
            ratio: f64,
        }
        let mut style_cache: HashMap<(u32, Option<table_look::Place>), CachedStyle> = HashMap::new();
        let date_system = excel_opt.map(|x| x.date_system).unwrap_or_default();
        // Reuse a single Stored evaluation context across all visible cells so conditional
        // formatting expression rules (COUNTIF/SUMIF/VLOOKUP) share their range indexes.
        // Skip constructing Stored altogether when no CF rule overlaps any cell we are about to draw
        // (including merged anchors above/left of the viewport and left-spilling neighbors).
        let cf_needed = !rules.is_empty() && {
            let mut cf_r0 = r0;
            let mut cf_r1 = r1;
            let mut cf_c0 = c0;
            let mut cf_c1 = c1;
            for &(at, _, _) in &cells {
                cf_r0 = cf_r0.min(at.row);
                cf_r1 = cf_r1.max(at.row.saturating_add(1));
                cf_c0 = cf_c0.min(at.col);
                cf_c1 = cf_c1.max(at.col.saturating_add(1));
            }
            rules.intersects_rect(cf_r0, cf_r1, cf_c0, cf_c1)
        };
        let mut cf_book = cf_needed.then(|| rules.book(doc));
        let mut run: Option<table_look::Run> = None;
        for (at, row_ref, cell_ref) in cells {
            let merge = covered(at);
            if merge.is_some_and(|m| m.start != at) {
                continue;
            }
            let cy = grid.y(at.row);
            let mut cx = grid.across(at.col, merge.map_or(at.col, |m| m.end.col) + 1).0;
            let (cw, ch) = match merge {
                Some(m) => (grid.x(m.end.col + 1) - grid.x(at.col), grid.y(m.end.row + 1) - cy),
                None => (grid.width(at.col), grid.height(at.row)),
            };
            if cw <= 0.0 || ch <= 0.0 {
                continue;
            }
            let raw_style_idx = match cell_ref {
                Some(c) => c.style.unwrap_or(0),
                None => line_styles.get(&at).copied().unwrap_or(0),
            };
            let place = plain
                .as_ref()
                .and_then(|_| table_look::place(&grid.tables, at, hidden).or_else(|| table_look::pivot_place(&grid.pivots, at)));
            let cached = style_cache.entry((raw_style_idx, place)).or_insert_with(|| {
                let mut fmt = excel_opt.map(|x| x.styles.format(raw_style_idx)).unwrap_or_default();
                if let Some((place, plain)) = place.zip(plain.as_ref()) {
                    place.under(&grid.tables, &grid.pivots, &mut fmt, plain);
                }
                let fill = fills::read(doc, &fmt);
                let style_id = style_of(doc, styles, measure, &fmt);
                let ratio = digit_ratio(fmt.font.name.as_deref(), fmt.font.size);
                CachedStyle { fmt, fill, style_id, ratio }
            });
            let look = match &mut cf_book {
                Some(book) => rules.look_with_book(doc, book, at),
                None => None,
            };
            let has_dxf = look.is_some();
            let mut dxf_fmt: Option<CellFormat> = None;
            let f: &CellFormat = if let Some(look) = &look {
                let mut cloned = cached.fmt.clone();
                look.dxf.apply(&mut cloned);
                dxf_fmt.insert(cloned)
            } else {
                &cached.fmt
            };
            let own = if has_dxf { fills::read(doc, f) } else { None };
            let fill = if has_dxf { own.as_ref() } else { cached.fill.as_ref() };
            // Only a plain color and lines along the edges can be made longer.
            let plain_look = matches!(fill, None | Some(CellFill::Color(_))) && f.border.diagonal.style.is_none();
            let key = (raw_style_idx, place.filter(|_| merge.is_none() && !has_dxf && plain_look && !grid.rtl));
            if !run.as_mut().is_some_and(|run| run.carry(key, at, (cx, cw), &mut items, &mut borders)) {
                let (filled, lined) = (fill.is_some().then_some(items.len()), borders.len());
                if let Some(fill) = fill {
                    fill.paint((cx, cy, cw, ch), &mut items);
                }
                borders_of(doc, f, grid.rtl, cx, cy, cw, ch, &mut borders);
                run = key.1.map(|_| table_look::Run { key, at, x: cx, fill: filled, lines: lined..borders.len() });
            }
            // A formula that kept the file's result: a small mark in the top-left corner.
            if kept.is_some_and(|k| k.not_worked_out(&(sheet, at.row, at.col))) {
                let size = 6.0f64.min(cw / 2.0).min(ch / 2.0);
                items.push(Item::Path {
                    x: r(cx),
                    y: r(cy),
                    d: format!("M0 0H{0}L0 {0}Z", r(size)),
                    fill: Some(KEPT_MARK.into()),
                    stroke: None,
                    sw: 0.0,
                    dash: "solid",
                    ink: false,
                });
            }
            // The text of a cell centered across the empty ones after it has their room too.
            let mut cw = cw;
            let mut last_col = merge.map_or(at.col, |m| m.end.col);
            if let (None, Some(row), Some(c)) = (merge, row_ref, cell_ref.filter(|c| !c.value.is_empty() && across(c))) {
                let after = row.cells.partition_point(|x| x.col <= c.col);
                for (next, x) in (c.col + 1..).zip(&row.cells[after..]) {
                    if x.col != next || !x.value.is_empty() || !across(x) || covered(CellRef::new(at.row, next)).is_some() {
                        break;
                    }
                    cw += grid.width(next);
                    last_col = next;
                }
            }
            if grid.rtl {
                cx = grid.across(at.col, last_col + 1).0;
            }
            static EMPTY_VAL: Value = Value::Empty;
            let value = cell_ref.map(|c| &c.value).unwrap_or(&EMPTY_VAL);
            if value.is_empty() {
                continue;
            }
            let mut icon_room = 0.0;
            if let Some(look) = &look {
                if let Some(bar) = &look.bar {
                    let c = bar.color.resolve(&|n| doc.theme.as_ref()?.scheme_color(n));
                    let fill = if bar.gradient {
                        format!(
                            "linear-gradient({}deg, {} 0%, {} 100%)",
                            if grid.rtl { 270 } else { 90 },
                            c.css(),
                            Rgba { rgb: tint(c.rgb, 0.85), alpha: 1.0 }.css()
                        )
                    } else {
                        c.css()
                    };
                    let w = ((cw - 4.0) * bar.len).max(0.0);
                    let x = if grid.rtl { cx + cw - 2.0 - w } else { cx + 2.0 };
                    items.push(Item::Rect { x: r(x), y: r(cy + 2.0), w: r(w), h: r((ch - 4.0).max(0.0)), fill: Some(fill) });
                }
                if let Some(icon) = &look.icon {
                    let size = 12.0f64.min(ch - 2.0).max(0.0);
                    icons::draw(icon, cx + 2.0, cy + (ch - size) / 2.0, size, &mut items);
                    icon_room = size + 3.0;
                }
                if look.hide_value {
                    continue;
                }
            }
            let formatted = crate::numfmt::format(value, &f.number_format, date_system);
            let mut shown = formatted.text;
            if let (Value::Error(_), Some(instead)) = (value, errors.text()) {
                if instead.is_empty() {
                    continue;
                }
                shown = instead.into();
            }
            let mut fill = formatted.fill;
            let is_number = matches!(value, Value::Number(_));
            let rtl = reads_rtl(&f.alignment, &shown);
            let align = f.alignment.horizontal.as_deref().unwrap_or(match value {
                Value::Number(_) => "right",
                Value::Bool(_) | Value::Error(_) => "center",
                _ if rtl => "right",
                _ => "left",
            });
            let angle = turned::angle(&f.alignment);
            let stacked = f.alignment.rotation == turned::STACKED;
            // Stacked letters are centered unless the cell says otherwise.
            let align = if stacked && f.alignment.horizontal.is_none() { "center" } else { align };
            let mut style = if has_dxf { style_of(doc, styles, measure, f) } else { cached.style_id };
            if let Some(color) = formatted.color.as_deref().and_then(numfmt_color) {
                let mut ts = styles.get(style).clone();
                ts.color = color;
                style = styles.add(measure, ts);
            }
            let shrinks = f.alignment.shrink
                && !f.alignment.wrap
                && f.alignment.rotation == 0
                && !matches!(align, "fill" | "justify" | "distributed");
            // Text running past the cell into empty cells, as Excel draws it: how much room there is at
            // its left or right, up to `need`.
            let spill = |to_left: bool, need: f64| {
                let (mut room, onward) = (0.0, to_left == grid.rtl);
                let mut next = if onward { Some(last_col + 1) } else { at.col.checked_sub(1) };
                let far = |col: u32| if onward { col >= c1.max(at.col + 40) } else { col + 40 <= at.col };
                while let Some(col) = next.filter(|&col| merge.is_none() && room < need && col < grid.cols && !far(col)) {
                    let empty = |row: &office_core::model::SheetRow| {
                        row.cells.binary_search_by_key(&col, |c| c.col).ok().is_none_or(|i| row.cells[i].value.is_empty())
                    };
                    if !row_ref.is_none_or(empty) || covered(CellRef::new(at.row, col)).is_some() {
                        break;
                    }
                    room += grid.width(col);
                    next = if onward { Some(col + 1) } else { col.checked_sub(1) };
                }
                room
            };
            let runs_on = !f.alignment.wrap && !shrinks && !is_number && angle.is_none();
            let room = if runs_on && align == "left" { cw + spill(false, 4000.0 - cw) } else { cw };
            // Where centered text, or text at the right, wider than its cell shows: `dx` is how far left
            // of the cell it starts.
            let shown_part = |dx: f64| {
                let over = -dx.min(0.0);
                let left = spill(true, over).min(over);
                let right = if align == "right" { 0.0 } else { spill(false, over).min(over) };
                (-left, cw + left + right)
            };
            // Text with formatting inside the cell has a style for each of its runs.
            let mut runs = match value {
                Value::Rich(runs) => {
                    Some((runs, rich::styles(doc, styles, measure, &cached.fmt, look.as_ref().map(|look| &look.dxf), runs)))
                }
                _ => None,
            };
            let mut ctx = Ctx { host, measure, styles };
            // A number too wide for its cell shows as ###, as in Excel. In General it first
            // loses decimal places until it fits.
            // A number shows if it fits in the cell at all: it takes the padding if it has to.
            let ratio = cached.ratio;
            // An indent is from the side the text is at. An icon stays at the left.
            let indent = if align == "right" && f.alignment.horizontal.is_none() { 0.0 } else { f64::from(f.alignment.indent) * 9.0 };
            let indent =
                if grid.pivots.is_empty() || align == "right" { indent } else { indent + table_look::button_room(&grid.pivots, at).0 };
            let (taken_left, taken_right) = if align == "right" { (icon_room, indent) } else { (indent + icon_room, 0.0) };
            let taken = taken_left + taken_right;
            let fits = |w: f64| w <= cw - taken;
            let mut measured_w: Option<f64> = None;
            if is_number && !f.alignment.wrap && angle.is_none() && !stacked {
                // The parts around a repeated character are drawn apart, so they're measured apart.
                let mut w = match fill {
                    Some((at, _)) => ctx.text_width(style, &shown[..at]) + ctx.text_width(style, &shown[at..]),
                    None => ctx.text_width(style, &shown),
                };
                if let (Value::Number(n), true) =
                    (value, !fits(w) && f.number_format.eq_ignore_ascii_case("General") && shown.contains('.') && !shown.contains('E'))
                {
                    let decimals = shown.split_once('.').map_or(0, |(_, d)| d.len());
                    for d in (0..decimals).rev() {
                        let s = format!("{:.*}", d, n);
                        let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
                        w = ctx.text_width(style, &s);
                        shown = s;
                        if fits(w) {
                            break;
                        }
                    }
                }
                // Then it goes to an exponent, with as many digits as fit.
                if let (Value::Number(n), true) = (value, !fits(w) && f.number_format.eq_ignore_ascii_case("General")) {
                    for d in (0..=5).rev() {
                        let s = crate::numfmt::exponent(*n, d);
                        let short = ctx.text_width(style, &s);
                        if fits(short) {
                            (shown, w) = (s, short);
                            break;
                        }
                    }
                }
                // The room a format leaves on both sides (`_(0_)`) goes before the number does.
                if !fits(w) && shown.trim() != shown {
                    let bare = shown.trim();
                    let short = ctx.text_width(style, bare);
                    if fits(short) {
                        (shown, w) = (bare.to_string(), short);
                        fill = None;
                    }
                }
                if !fits(w) && !shrinks {
                    let hash = ctx.text_width(style, "#").max(1.0);
                    shown = "#".repeat(((cw - taken - 4.0) / hash).floor().max(1.0) as usize);
                    fill = None;
                    w = ctx.text_width(style, &shown);
                }
                measured_w = Some(w);
            }
            if shrinks && !measured_w.is_some_and(fits) {
                let w = measured_w.unwrap_or_else(|| {
                    let spec = match &runs {
                        Some((runs, styles)) => rich::para(&shown, runs, styles, style),
                        None => ParaSpec::plain(&shown, style),
                    };
                    rich::width(&mut ctx, &spec)
                });
                // With the padding on both sides.
                let share = (cw - taken - 7.0) / w.max(0.01);
                if share < 1.0 {
                    // In steps, so a sheet of these doesn't have a style for each cell.
                    let share = (share * 50.0).floor().max(5.0) / 50.0;
                    style = shrunk(&mut ctx, style, share);
                    for style in runs.iter_mut().flat_map(|(_, styles)| styles) {
                        *style = shrunk(&mut ctx, *style, share);
                    }
                    measured_w = None;
                }
            }
            if let Some(fill) = fill.filter(|_| angle.is_none() && !stacked) {
                let runs = runs.as_ref().map(|(runs, styles)| (&runs[..], &styles[..]));
                let filled = repeat::Filled { text: &shown, fill, style, runs };
                if filled.paint(&mut ctx, cache, (cx, cy, cw, ch), (taken_left, taken_right), f.alignment.vertical.as_deref(), &mut texts) {
                    continue;
                }
            }
            // A number that needs the padding takes it, from both sides.
            let tight = measured_w.map_or(0.0, |w| (w + taken + 6.0 - cw) / 2.0).clamp(0.0, 3.0);
            let indent_start = if f.alignment.wrap { 2.0 } else { 3.0 - tight } + taken_left;
            // Text wraps where Excel's narrower letters let it.
            let indent_end =
                if f.alignment.wrap { (3.0 - (cw - 5.0) * (1.0 / ratio - 1.0)).clamp(0.0, 3.0) } else { 3.0 - tight } + taken_right;
            // Fast path for unwrapped single-line ASCII cells (the vast majority of visible cells):
            // emits the exact same Item::Text directly without constructing ParaSpec/FlowLayout.
            let plain_single_line = f.alignment.rotation == 0
                && runs.is_none()
                && !f.alignment.wrap
                && !shown.is_empty()
                && !rtl
                && shown.is_ascii()
                && !shown.bytes().any(|b| matches!(b, b'\n' | b'\t' | b'\r' | 0x0c))
                && !matches!(align, "justify" | "distributed")
                && !ctx.styles.get(style).caps
                && !ctx.styles.get(style).small_caps;
            if plain_single_line {
                // The DOM clips left-aligned text to the available run of empty cells.
                // It never uses the span's advance. Keep exact widths for display lists
                // and print, numeric overflow, and positioning centered or right text.
                let text_w = measured_w.unwrap_or_else(|| {
                    if dom && !matches!(align, "center" | "centerContinuous" | "right") {
                        0.0
                    } else {
                        ctx.text_width(style, &shown)
                    }
                });
                let natural = text_w + indent_start + indent_end + 1.0;
                let (m, _) = ctx.metrics(style);
                let line_h = m.ascent + m.descent;
                let dy = match f.alignment.vertical.as_deref() {
                    Some("top") => 1.0,
                    Some("center") => (ch - line_h) / 2.0,
                    _ => ch - line_h - 2.0,
                };
                let (dx, fx, is_left) = match align {
                    "center" | "centerContinuous" => {
                        let w = natural.max(cw);
                        let avail = (w - indent_start - indent_end).max(0.0);
                        ((cw - w) / 2.0, indent_start + (avail - text_w).max(0.0) / 2.0, false)
                    }
                    "right" => {
                        let w = natural.max(cw);
                        let avail = (w - indent_start - indent_end).max(0.0);
                        (cw - w, indent_start + (avail - text_w).max(0.0), false)
                    }
                    _ => (0.0, indent_start, true),
                };
                let (clip_x, clip_w) = if is_number || shrinks {
                    (0.0, cw)
                } else if is_left {
                    (0.0, room)
                } else {
                    shown_part(dx)
                };
                texts.push(repeat::clip(
                    (cx + clip_x, cy, clip_w, ch),
                    vec![Item::Text {
                        x: r(dx + fx - clip_x),
                        y: r(dy + m.ascent),
                        w: r(text_w),
                        s: style.0,
                        text: shown,
                        ws: 0.0,
                        link: None,
                        rtl: false,
                    }],
                ));
                continue;
            }
            let mut spec = match &runs {
                Some((runs, styles)) if stacked => {
                    let runs = turned::stack_runs(runs);
                    rich::para(&runs.iter().map(|r| r.text.as_str()).collect::<String>(), &runs, styles, style)
                }
                Some((runs, styles)) => rich::para(&shown, runs, styles, style),
                None if stacked => ParaSpec::plain(&turned::stack(&shown), style),
                None => ParaSpec::plain(&shown, style),
            };
            spec.rtl = rtl && !stacked;
            if let Some(angle) = angle {
                // Slanted text leans out over the cells beside it that are empty or slant the same way,
                // as a row of headings does, and stops at any other.
                let alike = |at: CellRef| {
                    excel_opt.is_some_and(|x| x.styles.format(lines::style_at(s, at)).alignment.rotation == f.alignment.rotation)
                };
                let last = merge.map_or(at, |m| m.end);
                let free = |col: u32| {
                    let filled = |row: &office_core::model::SheetRow| {
                        row.cells.binary_search_by_key(&col, |c| c.col).is_ok_and(|i| !row.cells[i].value.is_empty())
                            && !alike(CellRef::new(row.index, col))
                    };
                    let from = s.rows.partition_point(|row| row.index < at.row);
                    !s.rows[from..].iter().take_while(|row| row.index <= last.row).any(filled)
                        && !s.merges.iter().any(|m| {
                            m.start.row <= last.row && m.end.row >= at.row && (m.start.col..=m.end.col).contains(&col) && !alike(m.start)
                        })
                };
                let reach = |need: f64, to_left: bool| {
                    let back = to_left != grid.rtl;
                    let (mut room, mut col) = (0.0, if back { at.col } else { last.col + 1 });
                    while room < need && if back { col > 0 } else { col < grid.cols } {
                        let next = if back { col - 1 } else { col };
                        if !free(next) {
                            break;
                        }
                        room += grid.width(next);
                        col = if back { next } else { next + 1 };
                    }
                    room
                };
                let mut turn = |spec| turned::paint(&mut ctx, cache, spec, angle, &f.alignment, align, (cx, cy, cw, ch), &reach);
                let (mut item, whole) = turn(spec);
                if is_number && !whole {
                    item = turn(ParaSpec::plain("###", style)).0;
                }
                texts.push(item);
                continue;
            }
            spec.align = match align {
                "center" | "centerContinuous" => para::Align::Center,
                "right" => para::Align::Right,
                "justify" | "distributed" => para::Align::Justify,
                _ => para::Align::Left,
            };
            // From where its lines start, which is the right for text that reads that way.
            (spec.indent_start, spec.indent_end) = if spec.rtl { (indent_end, indent_start) } else { (indent_start, indent_end) };
            spec.line_gap = false;
            // Unwrapped text is one line at its own width: centered or right-aligned text wider
            // than its cell runs out on both sides or to the left, as in Excel.
            let (layout_w, dx) = if f.alignment.wrap {
                // Layout measures the pieces it wraps. The full string's advance is unused.
                (cw, 0.0)
            } else {
                let natural = measured_w.unwrap_or_else(|| rich::width(&mut ctx, &spec)) + spec.indent_start + spec.indent_end + 1.0;
                if spec.align == para::Align::Left {
                    (natural.max(room), 0.0)
                } else {
                    let w = natural.max(cw);
                    (w, if spec.align == para::Align::Center { (cw - w) / 2.0 } else { cw - w })
                }
            };
            let spec = std::sync::Arc::new(spec);
            let layout = cache.layout(&mut ctx, &spec, layout_w);
            let flow = FlowLayout {
                height: layout.height,
                floats: Vec::new(),
                may_float: false,
                blocks: vec![BlockBox::Para(ParaBox { path: Path::top(0), spec, layout, keep: Keep::default(), y: 0.0, around: None })],
            };
            let dy = match f.alignment.vertical.as_deref() {
                Some("top") => 1.0,
                Some("center") => (ch - flow.height) / 2.0,
                _ => ch - flow.height - 2.0,
            };
            let mut out = Vec::new();
            let links = |_: &Path, _: u32| None;
            display::paint_flow(
                &mut ctx,
                &flow,
                dx,
                dy,
                (f64::MIN, f64::MAX),
                &mut Sink { objects: &mut NoObjects, links: &links, out: &mut out },
            );
            let (clip_x, clip_w) = if f.alignment.wrap || is_number || shrinks {
                (0.0, cw)
            } else if spec_align_left(&flow) {
                (0.0, room)
            } else {
                shown_part(dx)
            };
            for it in &mut out {
                if let Item::Text { x, .. } = it {
                    *x = r(*x - clip_x);
                }
            }
            texts.push(repeat::clip((cx + clip_x, cy, clip_w, ch), out));
        }
        sparks::paint(doc, sheet, grid, *revision, r0..r1, c0..c1, &mut items);
        items.extend(texts);
        items.extend(borders);
        GridPaint { items }
    }

    /// Whether the sheet shows gridlines (`showGridLines`).
    fn show_gridlines(&self, sheet: usize) -> bool {
        self.sheets().get(sheet).and_then(|s| view_flag(s, "showGridLines")).unwrap_or(true)
    }

    /// The live grid uses clip boxes and spans. Keep rich groups and decorations
    /// in paint order, using the same escaped markup as the other editors.
    pub fn paint_grid(
        &mut self,
        host: &mut dyn Measurer,
        sheet: usize,
        rows: std::ops::Range<u32>,
        cols: std::ops::Range<u32>,
        prefix: &str,
    ) -> String {
        #[derive(Serialize)]
        #[serde(untagged)]
        enum Node<'a> {
            // Clip box, span position (baseline), style id and literal text.
            Cell(f64, f64, f64, f64, f64, f64, u32, &'a str),
            Html(String),
        }
        let mut paint = self.paint_block(host, sheet, rows.clone(), cols.clone(), self.show_gridlines(sheet), Default::default(), true);
        paint.items.extend(self.comment_marks(sheet, rows, cols));
        let nodes: Vec<_> = paint
            .items
            .iter()
            .map(|item| {
                if let Item::Group { x, y, w, h, rot: 0.0, fh: false, fv: false, clip: true, id: None, items } = item {
                    if let [Item::Text { x: tx, y: ty, s, text, ws: 0.0, link: None, rtl: false, .. }] = items.as_slice() {
                        return Node::Cell(*x, *y, *w, *h, *tx, *ty, *s, text);
                    }
                }
                Node::Html(office_engine::html::render_items_html(
                    std::slice::from_ref(item),
                    prefix,
                    &self.styles,
                    &mut self.measure,
                    host,
                    &mut |_| None,
                ))
            })
            .collect();
        serde_json::to_string(&nodes).expect("grid nodes are serializable")
    }

    /// Paint styles the host hasn't had yet.
    pub fn new_styles(&mut self) -> Vec<office_engine::style::PaintStyle> {
        let out = display::styles_since(&self.styles, self.styles_sent);
        self.styles_sent = self.styles.len();
        out
    }

    pub fn fonts_changed(&mut self) {
        self.measure.clear();
        self.cache.clear();
        self.revision += 1;
    }

    /// Widens a sheet's columns to fit what the first rows hold (up to 320px), for a CSV file,
    /// which keeps no widths. Not an edit: nothing to undo, and the file isn't dirty.
    pub fn fit_columns(&mut self, host: &mut dyn Measurer, sheet: usize) {
        const SAMPLE: usize = 500;
        let default = self.grid(sheet).default_width;
        let Some(s) = self.sheets().get(sheet) else { return };
        let system = crate::excel(&self.doc).map(|x| x.date_system).unwrap_or_default();
        let mut cells = Vec::new();
        for row in s.rows.iter().take(SAMPLE) {
            for c in &row.cells {
                let at = CellRef::new(row.index, c.col);
                let f = format_of(&self.doc, sheet, at);
                let mut text = crate::numfmt::format(&c.value, &f.number_format, system).text;
                // General numbers give up decimals to fit, so a long one needn't widen the column. A
                // date or an amount can't: it would show as `####`.
                if matches!(c.value, Value::Number(_)) && f.number_format.eq_ignore_ascii_case("General") {
                    text.truncate(9);
                }
                cells.push((c.col, f, text));
            }
        }
        let mut widths: HashMap<u32, f64> = HashMap::new();
        for (col, f, text) in cells {
            if text.is_empty() {
                continue;
            }
            let style = self.style_of(&f);
            let w = Ctx { host, measure: &mut self.measure, styles: &mut self.styles }.text_width(style, &text) + 10.0;
            let e = widths.entry(col).or_insert(0.0);
            *e = e.max(w);
        }
        let mut widths: Vec<_> = widths.into_iter().filter(|&(_, w)| w > default).collect();
        widths.sort_by_key(|&(c, _)| c);
        let unit = CharWidth::of(&self.doc);
        for (col, w) in widths {
            crate::set_column_width(&mut self.doc, sheet, col, Some(unit.chars(w.min(320.0).ceil())));
        }
        self.changed(Some(sheet));
    }

    /// A cell, as the formula bar and inspector see it.
    fn has_spark(&self, sheet: usize, at: CellRef) -> bool {
        match self.grids.get(&sheet) {
            Some(grid) => grid.sparks.iter().flat_map(sparks::Sparks::cells).any(|c| c == at),
            None => {
                self.sheets().get(sheet).is_some_and(|s| sparks::read(&self.doc, s).iter().flat_map(sparks::Sparks::cells).any(|c| c == at))
            }
        }
    }

    pub fn cell_info(&self, sheet: usize, at: CellRef) -> CellInfo {
        let f = format_of(&self.doc, sheet, at);
        let s = self.sheets().get(sheet);
        let value = s.map(|s| s.value(at).clone()).unwrap_or_default();
        let formula = crate::formula(&self.doc, sheet, at);
        let formula_hidden = f.hidden && formula.is_some() && self.hides_formula(sheet, at);
        let input = match formula {
            Some(_) if formula_hidden => String::new(),
            Some(fm) => format!("={}", self.with_at(sheet, at, crate::formula::display_text(&self.typed_formula(sheet, at, fm)))),
            None => match &value {
                Value::Number(n) if crate::numfmt::is_date_format(&f.number_format) => crate::display(&self.doc, sheet, at),
                Value::Number(n) => office_core::model::format_number(*n),
                v => v.display(),
            },
        };
        let say = |c: &office_core::drawing::Color| fills::say(&self.doc, c);
        let b = &f.border;
        let line = [&b.top, &b.bottom, &b.left, &b.right, &b.diagonal].into_iter().find(|l| l.style.is_some() && b.shows());
        let rule = crate::validation::at(&self.doc, sheet, at);
        CellInfo {
            address: format!("{}{}", CellRef::column_name(at.col), at.row + 1),
            input,
            display: crate::display(&self.doc, sheet, at),
            number_format: f.number_format.clone(),
            font: f.font.name.clone(),
            size: f.font.size.unwrap_or(DEFAULT_PT),
            bold: f.font.bold,
            italic: f.font.italic,
            underline: f.font.underline.as_deref().is_some_and(|u| u != "none"),
            strike: f.font.strike,
            color: f.font.color.as_ref().map(say),
            fill: f.fill.fg.as_ref().filter(|_| f.fill.pattern == "solid").map(say),
            pattern: fills::pattern_of(&self.doc, &f.fill),
            gradient: fills::gradient_of(&self.doc, &f.fill),
            align: f.alignment.horizontal.clone(),
            valign: f.alignment.vertical.clone(),
            wrap: f.alignment.wrap,
            shrink: f.alignment.shrink,
            locked: f.locked,
            hidden: f.hidden,
            formula_hidden,
            diagonal_up: b.diagonal_up && b.diagonal.style.is_some(),
            diagonal_down: b.diagonal_down && b.diagonal.style.is_some(),
            border_color: line.map(|l| l.color.as_ref().map_or_else(|| "#000000".into(), say)),
            border_style: line.and_then(|l| l.style.clone()),
            merged: s.is_some_and(|s| s.merges.iter().any(|m| m.contains(at))),
            reaches: s.and_then(|s| s.merges.iter().find(|m| m.start == at)).map(|m| (m.end.row, m.end.col)),
            validation: rule.as_ref().map(|v| v.info(&self.doc, sheet, at, self.now)),
            validation_rule: rule.map(|v| v.spec(crate::excel(&self.doc).map(|x| x.date_system).unwrap_or_default())),
            table: self.table_at(sheet, at),
            spark: self.has_spark(sheet, at),
            kept: self.kept(sheet, at),
            link: self.link_at(sheet, at),
        }
    }

    /// The theme's colors to pick from, in the order Office has them. None in a CSV file, which keeps no colors.
    pub fn theme_colors(&self) -> Vec<(&'static str, String)> {
        const NAMES: [&str; 10] = ["bg1", "tx1", "bg2", "tx2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6"];
        let Some(theme) = self.doc.theme.as_ref().filter(|_| self.kind != Kind::Csv) else { return Vec::new() };
        let slots = office_core::formats::xlsx::THEME_INDEX;
        NAMES.into_iter().zip(slots).filter_map(|(name, slot)| Some((name, format!("#{}", theme.scheme_color(slot)?.hex())))).collect()
    }

    /// The number formats the workbook has of its own.
    pub fn own_number_formats(&self) -> Vec<&str> {
        let mut out: Vec<&str> = crate::excel(&self.doc).map(|x| x.styles.custom_number_formats().collect()).unwrap_or_default();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// How many of those there are, with any it lists twice.
    pub fn number_format_count(&self) -> usize {
        crate::excel(&self.doc).map_or(0, |x| x.styles.custom_number_formats().count())
    }

    /// What a defined name or table is, for [`crate::formula::arrays`].
    pub(crate) fn named(&self, sheet: usize, name: &str) -> crate::formula::arrays::Named {
        use crate::formula::{arrays::Named, Expr};
        let names = crate::names(&self.doc);
        let Some(i) = crate::name_on(&self.doc, sheet, name) else {
            let is = |tables: &[crate::tables::Table]| tables.iter().any(|t| t.is_called(name));
            let table = match (&self.calc, &self.doc.package) {
                (Some(calc), _) => is(&calc.tables),
                (None, Some(pkg)) => is(&crate::tables::Table::read(pkg, self.sheets())),
                (None, None) => false,
            };
            return if table { Named::Many } else { Named::One };
        };
        match &crate::parse_formula(&names[i].formula) {
            Expr::Ref(r) if r.end.is_none_or(|end| end == r.start) => Named::One,
            Expr::Number(_) | Expr::Text(_) | Expr::Bool(_) | Expr::Error(_) => Named::One,
            _ => Named::Many,
        }
    }

    /// A cell's formula as typing it again would make the same one: with an `@` where one from
    /// before dynamic arrays takes a single value from a range.
    pub(crate) fn typed_formula(&self, sheet: usize, at: CellRef, text: String) -> String {
        let cell = self.sheets().get(sheet).and_then(|s| s.cell(at));
        if cell.is_some_and(crate::spill::is_array) {
            return text;
        }
        crate::formula::arrays::explicit(&text, &|name| self.named(sheet, name))
    }

    /// A formula with `@` for its own row of a table, as Excel shows it.
    fn with_at(&self, sheet: usize, at: CellRef, text: String) -> String {
        if !text.as_bytes().windows(9).any(|w| w.eq_ignore_ascii_case(b"#This Row")) {
            return text;
        }
        let tables = self.doc.package.as_ref().map(|pkg| crate::tables::Table::read(pkg, self.sheets())).unwrap_or_default();
        let home = crate::tables::Table::find(&tables, None, Some((sheet, at)));
        crate::formula::with_at(&text, |name| home.is_some_and(|t| t.is_called(name)))
    }

    /// Puts a formula in a cell as if it had been typed.
    pub(crate) fn put_formula(&mut self, sheet: usize, at: CellRef, text: &str) {
        let (text, origin) = self.settled(sheet, at, text.to_string());
        let Some(s) = self.sheets_mut().get_mut(sheet) else { return };
        let cell = s.cell_mut(at);
        cell.formula = Some(Box::new(text));
        cell.origin = origin;
    }

    /// A typed formula as its cell keeps it, with its markup if it's an array.
    fn settled(&self, sheet: usize, at: CellRef, text: String) -> (String, office_core::model::Origin) {
        let (text, array) = crate::formula::arrays::settle(text, &|name| self.named(sheet, name));
        let origin = if array { crate::spill::markup(&text, at, crate::spill::mark(&self.doc)) } else { Default::default() };
        (text, origin)
    }

    /// Whether the formula at `at` was due to be worked out again but kept the result stored in
    /// the file, because it uses something Writan can't work out or reads a formula that does.
    pub fn kept(&self, sheet: usize, at: CellRef) -> bool {
        self.calc.as_ref().is_some_and(|c| c.not_worked_out(&(sheet, at.row, at.col)))
    }

    /// After a pass: a workbook with kept results asks Excel to work everything out on open. It
    /// stays asked, as the results that were kept are in the file's history of this session.
    fn note_kept(&mut self) {
        if self.calc.as_ref().is_some_and(|c| c.any_not_worked_out()) && self.kind == Kind::Sheets {
            crate::excel_mut(&mut self.doc).recalc_on_open = true;
        }
    }

    /// Evaluated display text and basic styling for the cells in `range`, up to its first 200 rows and 63
    /// columns, for embedding a linked Excel range into Word or Slides.
    pub fn range_snapshot(&self, sheet: usize, range: Range) -> Option<RangeSnapshot> {
        let s = self.sheets().get(sheet)?;
        let r0 = range.start.row.min(range.end.row);
        let c0 = range.start.col.min(range.end.col);
        let end = CellRef::new(range.start.row.max(range.end.row), range.start.col.max(range.end.col));
        let (r1, c1) = (end.row.min(r0 + 199), end.col.min(c0 + 62));
        let theme = self.doc.theme.clone();
        let css = |c: &office_core::drawing::Color| c.resolve(&|n| theme.as_ref()?.scheme_color(n)).rgb.hex();
        let mut rows = Vec::with_capacity((r1 - r0 + 1) as usize);
        for row in r0..=r1 {
            let mut cells = Vec::with_capacity((c1 - c0 + 1) as usize);
            for col in c0..=c1 {
                let at = CellRef::new(row, col);
                let f = format_of(&self.doc, sheet, at);
                let val = s.value(at);
                let align = f.alignment.horizontal.clone().or_else(|| match val {
                    Value::Number(_) => Some("right".into()),
                    Value::Bool(_) | Value::Error(_) => Some("center".into()),
                    _ => None,
                });
                cells.push(RangeCellSnapshot {
                    text: crate::display(&self.doc, sheet, at),
                    bold: f.font.bold,
                    italic: f.font.italic,
                    color: f.font.color.as_ref().map(css),
                    fill: if f.fill.pattern == "solid" { f.fill.fg.as_ref().map(css) } else { None },
                    align,
                });
            }
            rows.push(cells);
        }
        let whole = Range { start: CellRef::new(r0, c0), end };
        let cut = (end != CellRef::new(r1, c1)).then(|| [whole.rows(), whole.cols()]);
        Some(RangeSnapshot { sheet: s.name.clone(), range: whole.to_string(), rows, cut })
    }
}

/// One cell of a linked Excel range, ready to populate a Word or Slides table.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RangeCellSnapshot {
    pub text: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bold: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub italic: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RangeSnapshot {
    pub sheet: String,
    /// All that was asked for, even when `rows` is only the start of it.
    pub range: String,
    pub rows: Vec<Vec<RangeCellSnapshot>>,
    /// How many rows and columns `range` has, when `rows` doesn't have them all.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cut: Option<[u32; 2]>,
}

/// What a sheet's view says about `name`, on or off.
fn view_flag(s: &Sheet, name: &str) -> Option<bool> {
    s.origin.get()?.descendant(ns::X, "sheetView")?.attr(name).and_then(office_core::units::parse_bool)
}

/// Whether a cell's text reads right to left: as it says, or else as its first letter does.
fn reads_rtl(alignment: &crate::Alignment, text: &str) -> bool {
    match alignment.reading_order {
        1 => false,
        2 => true,
        _ => !text.is_ascii() && para::first_strong_rtl(text) == Some(true),
    }
}

fn spec_align_left(flow: &FlowLayout) -> bool {
    matches!(flow.blocks.first(), Some(BlockBox::Para(p)) if p.spec.align == para::Align::Left)
}

/// A number format's color name (`[Red]`) as paint.
fn numfmt_color(name: &str) -> Option<Rgba> {
    let rgb = match name.to_ascii_lowercase().as_str() {
        "red" => Rgb(255, 0, 0),
        "blue" => Rgb(0, 0, 255),
        "green" => Rgb(0, 128, 0),
        "magenta" => Rgb(255, 0, 255),
        "cyan" => Rgb(0, 255, 255),
        "yellow" => Rgb(255, 255, 0),
        "white" => Rgb(255, 255, 255),
        "black" => Rgb(0, 0, 0),
        _ => return None,
    };
    Some(Rgba { rgb, alpha: 1.0 })
}

/// `c` taken `t` of the way to white.
fn tint(c: Rgb, t: f64) -> Rgb {
    let m = |x: u8| (f64::from(x) + (255.0 - f64::from(x)) * t).round() as u8;
    Rgb(m(c.0), m(c.1), m(c.2))
}

/// A path's numbers multiplied by `k`, for an icon drawn smaller than 12 pixels.
fn scale_path(d: &str, k: f64) -> String {
    if (k - 1.0).abs() < 1e-9 {
        return d.into();
    }
    let mut out = String::new();
    let mut num = String::new();
    // In an `a` arc the 4th and 5th numbers are flags, which stay as they are.
    let mut arc_index: Option<usize> = None;
    let flush = |num: &mut String, out: &mut String, arc_index: &mut Option<usize>| {
        if num.is_empty() {
            return;
        }
        let v: f64 = num.parse().unwrap_or(0.0);
        let flag = arc_index.is_some_and(|i| i % 7 == 3 || i % 7 == 4);
        out.push_str(&if flag { num.clone() } else { format!("{}", (v * k * 100.0).round() / 100.0) });
        if let Some(i) = arc_index {
            *arc_index = Some(*i + 1);
        }
        num.clear();
    };
    for ch in d.chars() {
        if ch.is_ascii_digit() || ch == '.' || (ch == '-' && num.is_empty()) {
            num.push(ch);
        } else {
            flush(&mut num, &mut out, &mut arc_index);
            if ch.is_ascii_alphabetic() {
                arc_index = matches!(ch, 'a' | 'A').then_some(0);
            }
            out.push(ch);
        }
    }
    flush(&mut num, &mut out, &mut arc_index);
    out
}

/// A cell format's text style.
fn style_of(doc: &Document, styles: &mut Styles, measure: &mut Measure, f: &CellFormat) -> para::StyleId {
    let props = RunProps {
        font: Some(f.font.name.clone().unwrap_or_else(|| DEFAULT_FONT.into())),
        size: Some(FontSize::from_points(f.font.size.unwrap_or(DEFAULT_PT))),
        bold: f.font.bold.then_some(true),
        italic: f.font.italic.then_some(true),
        underline: f.font.underline.clone(),
        strike: f.font.strike.then_some(office_core::model::Strike::Single),
        baseline: match f.font.vert_align.as_deref() {
            Some("superscript") => Some(office_core::model::Baseline::Superscript),
            Some("subscript") => Some(office_core::model::Baseline::Subscript),
            _ => None,
        },
        ..Default::default()
    };
    let theme = doc.theme.as_ref();
    let paint = move |c: &office_core::drawing::Color| c.resolve(&|n| theme?.scheme_color(n));
    let mut s = TextStyle::from_props(&props, DEFAULT_PT * 96.0 / 72.0, &paint);
    if let Some(c) = &f.font.color {
        s.color = paint(c);
    }
    styles.add(measure, s)
}

/// `style` at this share of its size.
fn shrunk(ctx: &mut Ctx, style: para::StyleId, share: f64) -> para::StyleId {
    let mut s = ctx.styles.get(style).clone();
    s.font.size = (f64::from(s.font.size) * share).round() as u32;
    s.full_px *= share;
    ctx.styles.add(ctx.measure, s)
}

/// `mirrored`: in a right-to-left sheet, a cell's left border is the one towards column A, at its right.
#[allow(clippy::too_many_arguments)]
fn borders_of(doc: &Document, f: &CellFormat, mirrored: bool, x: f64, y: f64, w: f64, h: f64, out: &mut Vec<Item>) {
    let (left, right) = if mirrored { (&f.border.right, &f.border.left) } else { (&f.border.left, &f.border.right) };
    let sides = [
        (&f.border.top, (x, y, x + w, y)),
        (&f.border.bottom, (x, y + h, x + w, y + h)),
        (left, (x, y, x, y + h)),
        (right, (x + w, y, x + w, y + h)),
    ];
    let b = &f.border;
    let up = b.diagonal_up.then_some((&b.diagonal, (x, y + h, x + w, y)));
    let down = b.diagonal_down.then_some((&b.diagonal, (x, y, x + w, y + h)));
    for (side, (x1, y1, x2, y2)) in sides.into_iter().chain(up).chain(down) {
        let Some(style) = side.style.as_deref().filter(|s| *s != "none") else { continue };
        let (width, dash) = match style {
            "medium" | "mediumDashed" | "mediumDashDot" | "mediumDashDotDot" => (2.0, if style == "medium" { "solid" } else { "dashed" }),
            "thick" => (3.0, "solid"),
            "double" => (3.0, "double"),
            "dashed" | "dashDot" | "dashDotDot" | "slantDashDot" => (1.0, "dashed"),
            "dotted" | "hair" => (1.0, "dotted"),
            _ => (1.0, "solid"),
        };
        let color =
            side.color.as_ref().map(|c| c.resolve(&|n| doc.theme.as_ref()?.scheme_color(n)).css()).unwrap_or_else(|| "#000000".into());
        if dash == "double" && x1 != x2 && y1 != y2 {
            // Only a line that's level or upright is a CSS border, which can be double.
            let long = (x2 - x1).hypot(y2 - y1);
            for off in [-1.0, 1.0] {
                let (dx, dy) = (off * (y1 - y2) / long, off * (x2 - x1) / long);
                let (x1, y1, x2, y2) = (r(x1 + dx), r(y1 + dy), r(x2 + dx), r(y2 + dy));
                out.push(Item::Line { x1, y1, x2, y2, color: color.clone(), w: 1.0, dash: "solid" });
            }
            continue;
        }
        out.push(Item::Line { x1: r(x1), y1: r(y1), x2: r(x2), y2: r(y2), color, w: width, dash });
    }
}

#[cfg(test)]
mod painter_tests;
#[cfg(test)]
mod shape_tests;
#[cfg(test)]
mod slicer_tests;
#[cfg(test)]
mod tests;
