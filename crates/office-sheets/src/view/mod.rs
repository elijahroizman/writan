//! The Excel layer's view: workbooks (and CSV files) drawn as grids and edited on the shared
//! engine. The engine lays out cells' text and keeps the history; this adds the grid: column
//! widths and row heights, number formats, fills and borders, merged cells, formulas worked out
//! again after each change, and sheets.

mod autofill;
mod charts;
mod collab;
mod commands;
pub mod history;
mod print;
mod rules;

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
use crate::{format_of, CellFormat, Sheets};
pub use charts::{ChartPatch, ChartView, PictureView, SeriesView};
pub(crate) use commands::parse_typed_date;
pub use commands::{ClipboardRange, FormatPatch};
pub use rules::{valid_table_name, TableView};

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
    /// One row's XML metadata (height, hidden). `None` means the row did not exist.
    RowOrigin { sheet: usize, row: u32, before: Option<office_core::model::Origin>, after: Option<office_core::model::Origin> },
    /// A sheet's merged ranges (any cleared cells go in a companion `Cells` step).
    Merges { sheet: usize, before: Vec<Range>, after: Vec<Range> },
    /// A sheet inserted at `index` (e.g. `add_sheet`, or the inverse of `RemoveSheet`).
    InsertSheet { index: usize, sheet: std::sync::Arc<Sheet> },
    /// A sheet removed from `index` (e.g. `delete_sheet`, or the inverse of `InsertSheet`).
    RemoveSheet { index: usize, sheet: std::sync::Arc<Sheet> },
    /// A sheet moved from tab `from` to tab `to`.
    MoveSheet { from: usize, to: usize },
    /// A sheet renamed in place (rewritten references go in companion steps).
    RenameSheet { sheet: usize, before: String, after: String },
    /// A whole sheet (rows or columns added or removed, tables created).
    Sheet { sheet: usize, before: Box<Sheet>, after: Box<Sheet> },
    /// The sheets themselves (cross-sheet structural edits).
    Book { before: Vec<Sheet>, after: Vec<Sheet> },
    /// A sheet's charts.
    Charts { sheet: usize, before: Vec<office_core::model::Chart>, after: Vec<office_core::model::Chart> },
    /// The workbook's defined names, with the workbook XML they're saved in.
    Names {
        before: Box<(Vec<crate::DefinedName>, office_core::model::Origin)>,
        after: Box<(Vec<crate::DefinedName>, office_core::model::Origin)>,
    },
    /// An imported Excel part whose references changed, outside the editable sheet model.
    Part { name: String, before: Vec<u8>, after: Vec<u8> },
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
                CStep::RowOrigin { before, after, .. } => {
                    before.as_ref().map_or(0, approx_origin_bytes) + after.as_ref().map_or(0, approx_origin_bytes)
                }
                CStep::Merges { before, after, .. } => std::mem::size_of_val(before.as_slice()) + std::mem::size_of_val(after.as_slice()),
                CStep::InsertSheet { sheet, .. } | CStep::RemoveSheet { sheet, .. } => approx_sheet_bytes(sheet),
                CStep::MoveSheet { .. } => 0,
                CStep::RenameSheet { before, after, .. } => before.capacity() + after.capacity(),
                CStep::Sheet { before, after, .. } => approx_sheet_bytes(before) + approx_sheet_bytes(after),
                CStep::Book { before, after } => {
                    before.iter().map(approx_sheet_bytes).sum::<usize>() + after.iter().map(approx_sheet_bytes).sum::<usize>()
                }
                CStep::Charts { before, after, .. } => (before.len() + after.len()) * 1024,
                CStep::Names { before, after } => (before.0.len() + after.0.len()) * 128 + 256,
                CStep::Part { name, before, after } => name.capacity() + before.capacity() + after.capacity(),
            }
    }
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
    /// Columns with their own width: (column, pixels).
    pub widths: Vec<(u32, f64)>,
    /// Rows with their own height: (row, pixels).
    pub heights: Vec<(u32, f64)>,
    /// Frozen rows and columns at the top left.
    pub frozen: (u32, u32),
    #[serde(skip)]
    pub col_x: Vec<f64>,
    #[serde(skip)]
    pub row_y: Vec<f64>,
}

impl Grid {
    pub fn x(&self, col: u32) -> f64 {
        self.col_x.get(col as usize).copied().unwrap_or_else(|| {
            self.col_x.last().copied().unwrap_or(0.0) + (col as usize + 1 - self.col_x.len()) as f64 * self.default_width
        })
    }

    pub fn y(&self, row: u32) -> f64 {
        self.row_y.get(row as usize).copied().unwrap_or_else(|| {
            self.row_y.last().copied().unwrap_or(0.0) + (row as usize + 1 - self.row_y.len()) as f64 * self.default_height
        })
    }

    pub fn width(&self, col: u32) -> f64 {
        self.x(col + 1) - self.x(col)
    }

    pub fn height(&self, row: u32) -> f64 {
        self.y(row + 1) - self.y(row)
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
    /// Goes up with every change, so the app knows to draw again.
    pub(crate) revision: u64,
    /// Goes up when column/row geometry or sheet structure changes.
    pub(crate) grid_revision: u64,
    /// Conditional formatting rules cached per sheet until invalidated.
    pub(crate) cf_cache: HashMap<usize, crate::conditional::Rules>,
    /// What NOW() and TODAY() give: a serial number.
    pub(crate) now: Option<f64>,
    pending_cut: Option<commands::PendingCut>,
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
    pub(crate) replica: Option<office_engine::collab::Replica<CStep>>,
    pub(crate) journal: Option<office_engine::collab::Journal<CStep>>,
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
    pub color: Option<String>,
    pub fill: Option<String>,
    pub align: Option<String>,
    pub valign: Option<String>,
    pub wrap: bool,
    /// Whether the cell is part of a merged range.
    pub merged: bool,
    /// The cell's data validation: its list and input message.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub validation: Option<crate::validation::ValidationInfo>,
    /// The same rule as the inspector edits it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub validation_rule: Option<crate::rules::ValidationSpec>,
    /// The table the cell is in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table: Option<TableView>,
    /// Its formula wasn't worked out again: it shows the result stored in the file.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub kept: bool,
}

/// The corner mark on a formula that kept the file's result: quiet, and readable on light and
/// dark fills.
const KEPT_MARK: &str = "#8a8f98";

/// Excel's default font and size, when the style sheet says nothing.
const DEFAULT_FONT: &str = "Calibri";
const DEFAULT_PT: f64 = 11.0;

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
        let mut view = SheetsView {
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
            revision: 1,
            grid_revision: 1,
            cf_cache: HashMap::new(),
            pending_cut: None,
            now,
            circular,
            has_formulas,
            calc,
            shared_styles: 0,
            shared_dxfs: 0,
            others_changed: false,
            replica: None,
            journal: None,
        };
        view.note_kept();
        view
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

    /// Export from the current values, without writing and reopening the workbook. Leave
    /// unusually large expansions and formulas needing evaluation to the conversion worker.
    pub fn export_csv(&self) -> office_core::Result<Option<Vec<u8>>> {
        if !self.can_export_values() {
            return Ok(None);
        }
        let sheets = self.sheets();
        if let Some(sheet) = sheets.iter().find(|s| !s.hidden).or(sheets.first()) {
            // Sparse rows and repeated shared strings can each make a small file expand many times.
            let mut fields = sheet.rows.last().map_or(0, |r| u64::from(r.index) + 1);
            let mut text = 0usize;
            for row in &sheet.rows {
                fields += row.cells.last().map_or(0, |c| u64::from(c.col) + 1);
                if fields > 500_000 {
                    return Ok(None);
                }
                for c in &row.cells {
                    match &c.value {
                        Value::Text(s) => text = text.saturating_add(s.len()),
                        Value::Rich(_) => return Ok(None),
                        Value::Error(s) => text = text.saturating_add(s.len()),
                        _ => {}
                    }
                    if text > 8 * 1024 * 1024 {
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
        let compiler = Compiler::new().with_layer(Sheets);
        if self.kind == Kind::Csv {
            crate::write_csv(&self.doc)
        } else {
            compiler.write_as::<Xlsx>(&self.doc)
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
        if !self.has_formulas {
            return;
        }
        // A circular reference's cached result is whatever the app that saved it got to round
        // the loop, so it is 0 instead, before the formulas that read it are worked out.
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
        let calc = self.calc.as_ref().unwrap();
        self.circular = match calc.cycle_keys() {
            Some(keys) => crate::evaluate_parsed(&self.doc, self.now, &calc.parsed, keys, Some(&calc.tables)),
            None => Vec::new(),
        };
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
    /// at most `limit` of each.
    pub fn check_cells(&self, sheet: usize, limit: usize) -> CheckedCells {
        let mut out = CheckedCells::default();
        let Some(s) = self.sheets().get(sheet) else { return out };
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
            CStep::Sheet { .. } | CStep::Book { .. } | CStep::Names { .. } | CStep::Part { .. } => {
                self.has_formulas = true;
            }
            CStep::SheetMeta { .. }
            | CStep::RowOrigin { .. }
            | CStep::Merges { .. }
            | CStep::MoveSheet { .. }
            | CStep::RenameSheet { .. }
            | CStep::Charts { .. } => {}
        }
    }

    /// Works all formulas out again after a structural change (rebuilding the calc cache if needed).
    pub(crate) fn recalculate(&mut self) {
        if !self.has_formulas {
            return;
        }
        if self.calc.is_none() {
            let (engine, _) = crate::calc::CalcEngine::build(&self.doc);
            if engine.formula_count() == 0 {
                self.has_formulas = false;
                self.circular.clear();
                return;
            }
            self.calc = Some(engine);
        }
        let mut calc = self.calc.take().unwrap();
        let circular = calc.evaluate_all(&mut self.doc, self.now);
        self.has_formulas = calc.formula_count() > 0;
        self.circular = circular;
        self.calc = if self.has_formulas { Some(calc) } else { None };
        self.note_kept();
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
        if calc.formula_count() == 0 {
            self.has_formulas = false;
            self.circular.clear();
            return;
        }
        let circular = calc.evaluate_incremental(&mut self.doc, self.now, changed_cells, &self.circular);
        self.has_formulas = calc.formula_count() > 0;
        self.circular = circular;
        self.calc = if self.has_formulas { Some(calc) } else { None };
        self.note_kept();
    }

    pub fn doc(&self) -> &Document {
        &self.doc
    }

    /// Mutable access to the underlying workbook; marks formulas as potentially present and drops
    /// the cached dependency graph so subsequent edits and [`Self::set_now`] stay exact.
    pub fn doc_mut(&mut self) -> &mut Document {
        self.has_formulas = true;
        self.calc = None;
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

    pub fn selection(&self) -> SheetSel {
        self.sel
    }

    /// The sheet's columns and rows, worked out once per change.
    pub fn grid(&mut self, sheet: usize) -> &Grid {
        if !self.grids.contains_key(&sheet) {
            let g = self.make_grid(sheet);
            self.grids.insert(sheet, g);
        }
        &self.grids[&sheet]
    }

    pub(crate) fn changed(&mut self, sheet: Option<usize>) {
        match sheet {
            Some(s) => {
                self.grids.remove(&s);
            }
            None => self.grids.clear(),
        }
        self.cf_cache.clear();
        self.revision += 1;
        self.grid_revision += 1;
    }

    pub(crate) fn cells_changed(&mut self, sheet: usize, cells: &[CellRef]) {
        self.cf_cache.clear();
        self.revision += 1;
        if let Some(g) = self.grids.get(&sheet) {
            let needs_grid = cells.iter().any(|at| at.row >= g.content.0 || at.col >= g.content.1);
            if needs_grid {
                self.grids.remove(&sheet);
                self.grid_revision += 1;
            }
        }
    }

    fn make_grid(&self, sheet: usize) -> Grid {
        let Some(s) = self.sheets().get(sheet) else { return Grid::default() };
        let used = s.used_range();
        let merges_end = s.merges.iter().map(|m| (m.end.row, m.end.col)).fold((0, 0), |a, b| (a.0.max(b.0), a.1.max(b.1)));
        // Room for the charts and pictures too.
        let charts_end = s
            .charts
            .iter()
            .map(|c| c.anchor)
            .chain(s.pictures.iter().map(|p| p.anchor))
            .map(|a| a.to.unwrap_or(a.from))
            .fold((0, 0), |a, p| (a.0.max(p.row), a.1.max(p.col)));
        let content = (
            used.map(|u| u.end.row.saturating_add(1)).unwrap_or(0).max(merges_end.0.saturating_add(1)).max(charts_end.0.saturating_add(1)),
            used.map(|u| u.end.col.saturating_add(1)).unwrap_or(0).max(merges_end.1.saturating_add(1)).max(charts_end.1.saturating_add(1)),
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
        let chars = |w: f64| (w * 7.0 + 5.0).round();
        let default_width = fmt
            .and_then(|f| f.attr("defaultColWidth"))
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|w| w.is_finite() && *w > 0.0)
            .map(|w| (w * 7.0).round().max(1.0))
            .unwrap_or_else(|| chars(8.43));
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
                    c.attr("width").and_then(|v| v.parse::<f64>().ok()).filter(|w| w.is_finite() && *w >= 0.0).map(chars)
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
        for row in &s.rows {
            let Some(o) = row.origin.get() else { continue };
            if o.attr("hidden").and_then(office_core::units::parse_bool).unwrap_or(false) {
                heights.push((row.index, 0.0));
            } else if let Some(h) = o.attr("ht").and_then(|v| v.parse::<f64>().ok()).filter(|h| h.is_finite() && *h >= 0.0) {
                if o.attr("customHeight").is_some() || (h - default_height * 0.75).abs() > 0.1 {
                    heights.push((row.index, (h * 96.0 / 72.0).round()));
                }
            }
        }
        let pane = origin.and_then(|o| o.descendant(ns::X, "pane")).filter(|p| p.attr("state").is_some_and(|s| s.starts_with("frozen")));
        let frozen = pane
            .map(|p| {
                (
                    p.attr("ySplit").and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0) as u32,
                    p.attr("xSplit").and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0) as u32,
                )
            })
            .unwrap_or((0, 0));
        let mut col_x = Vec::with_capacity(cols as usize + 1);
        let mut x = 0.0;
        let wmap: HashMap<u32, f64> = widths.iter().copied().collect();
        for c in 0..=cols {
            col_x.push(x);
            x += wmap.get(&c).copied().unwrap_or(default_width);
        }
        let hmap: HashMap<u32, f64> = heights.iter().copied().collect();
        let mut row_y = Vec::with_capacity(rows as usize + 1);
        let mut y = 0.0;
        for rr in 0..=rows {
            row_y.push(y);
            y += hmap.get(&rr).copied().unwrap_or(default_height);
        }
        Grid { rows, cols, content, default_width, default_height, widths, heights, frozen, col_x, row_y }
    }

    fn style_of(&mut self, f: &CellFormat) -> para::StyleId {
        style_of(&self.doc, &mut self.styles, &mut self.measure, f)
    }

    /// Draws a block of a sheet: rows `r0..r1`, columns `c0..c1` (ends excluded), in grid pixels.
    pub fn paint(&mut self, host: &mut dyn Measurer, sheet: usize, r0: u32, r1: u32, c0: u32, c1: u32) -> GridPaint {
        let gridlines = self.show_gridlines(sheet);
        self.paint_inner(host, sheet, r0..r1, c0..c1, gridlines)
    }

    /// [`SheetsView::paint`] with the gridlines chosen by the caller: the print path draws its
    /// own page-spanning lines instead of the block's.
    fn paint_inner(
        &mut self,
        host: &mut dyn Measurer,
        sheet: usize,
        rows: std::ops::Range<u32>,
        cols: std::ops::Range<u32>,
        gridlines: bool,
    ) -> GridPaint {
        self.paint_block(host, sheet, rows, cols, gridlines, false)
    }

    fn paint_block(
        &mut self,
        host: &mut dyn Measurer,
        sheet: usize,
        rows: std::ops::Range<u32>,
        cols: std::ops::Range<u32>,
        gridlines: bool,
        dom: bool,
    ) -> GridPaint {
        let (r0, mut r1, c0, mut c1) = (rows.start, rows.end, cols.start, cols.end);
        self.grid(sheet);
        if !self.cf_cache.contains_key(&sheet) {
            let r = crate::conditional::Rules::read(&self.doc, sheet, self.now);
            self.cf_cache.insert(sheet, r);
        }
        let SheetsView { doc, measure, styles, cache, grids, cf_cache, calc, .. } = self;
        let kept = calc.as_ref().map(|c| &c.kept).filter(|k| !k.is_empty());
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
        if gridlines {
            let (x0, x1, y0, y1) = (grid.x(c0), grid.x(c1), grid.y(r0), grid.y(r1));
            for c in c0..=c1 {
                let x = grid.x(c);
                items.push(Item::Line { x1: r(x), y1: r(y0), x2: r(x), y2: r(y1), color: "#e1e1e1".into(), w: 1.0, dash: "solid" });
            }
            for rr in r0..=r1 {
                let y = grid.y(rr);
                items.push(Item::Line { x1: r(x0), y1: r(y), x2: r(x1), y2: r(y), color: "#e1e1e1".into(), w: 1.0, dash: "solid" });
            }
        }
        let visible_merges: Vec<&Range> =
            s.merges.iter().filter(|m| m.end.row >= r0 && m.start.row <= r1 && m.end.col >= c0 && m.start.col <= (c1 + 40)).collect();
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
        for row in s.rows[start..].iter().take_while(|row| row.index < r1) {
            // Text running into the block from the cell to its left: start a column early.
            let lo = row.cells.partition_point(|c| c.col < c0);
            let from = lo.saturating_sub(1);
            for c in row.cells[from..].iter().take_while(|c| c.col < c1) {
                cells.push((CellRef::new(row.index, c.col), Some(row), Some(c)));
            }
        }
        // Rules can format cells that hold nothing, which the rows don't list.
        if !rules.is_empty() {
            let have: std::collections::HashSet<CellRef> = cells.iter().map(|(at, _, _)| *at).collect();
            let mut blank = Vec::new();
            for range in rules.blank_ranges() {
                for row in range.start.row.max(r0)..=range.end.row.min(r1.saturating_sub(1)) {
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
        struct CachedStyle {
            fmt: CellFormat,
            fill: Option<String>,
            style_id: para::StyleId,
        }
        let mut style_cache: HashMap<u32, CachedStyle> = HashMap::new();
        let excel_opt = crate::excel(doc);
        let date_system = excel_opt.map(|x| x.date_system).unwrap_or_default();
        // Reuse a single Stored evaluation context across all visible cells so conditional
        // formatting expression rules (COUNTIF/SUMIF/VLOOKUP) share their range indexes.
        let mut cf_book = (!rules.is_empty()).then(|| rules.book(doc));
        for (at, row_ref, cell_ref) in cells {
            let merge = covered(at);
            if merge.is_some_and(|m| m.start != at) {
                continue;
            }
            let (cx, cy) = (grid.x(at.col), grid.y(at.row));
            let (cw, ch) = match merge {
                Some(m) => (grid.x(m.end.col + 1) - cx, grid.y(m.end.row + 1) - cy),
                None => (grid.width(at.col), grid.height(at.row)),
            };
            if cw <= 0.0 || ch <= 0.0 {
                continue;
            }
            let raw_style_idx = cell_ref.and_then(|c| c.style).unwrap_or(0);
            let cached = style_cache.entry(raw_style_idx).or_insert_with(|| {
                let fmt = excel_opt.map(|x| x.styles.format(raw_style_idx)).unwrap_or_default();
                let fill = fill_css(doc, &fmt);
                let style_id = style_of(doc, styles, measure, &fmt);
                CachedStyle { fmt, fill, style_id }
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
            let fill = if has_dxf { fill_css(doc, f) } else { cached.fill.clone() };
            if let Some(fill) = fill {
                items.push(Item::Rect { x: r(cx), y: r(cy), w: r(cw), h: r(ch), fill: Some(fill) });
            }
            borders_of(doc, f, cx, cy, cw, ch, &mut borders);
            // A formula that kept the file's result: a small mark in the top-left corner.
            if kept.is_some_and(|k| k.contains(&(sheet, at.row, at.col))) {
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
                        format!("linear-gradient(90deg, {} 0%, {} 100%)", c.css(), Rgba { rgb: tint(c.rgb, 0.85), alpha: 1.0 }.css())
                    } else {
                        c.css()
                    };
                    let w = ((cw - 4.0) * bar.len).max(0.0);
                    items.push(Item::Rect { x: r(cx + 2.0), y: r(cy + 2.0), w: r(w), h: r((ch - 4.0).max(0.0)), fill: Some(fill) });
                }
                if let Some(icon) = &look.icon {
                    let size = 12.0f64.min(ch - 2.0).max(0.0);
                    let (d, fill) = icon_path(icon);
                    let k = size / 12.0;
                    items.push(Item::Path {
                        x: r(cx + 2.0),
                        y: r(cy + (ch - size) / 2.0),
                        d: scale_path(&d, k),
                        fill: Some(fill),
                        stroke: None,
                        sw: 0.0,
                        dash: "solid",
                        ink: false,
                    });
                    icon_room = size + 3.0;
                }
                if look.hide_value {
                    continue;
                }
            }
            let formatted = crate::numfmt::format(value, &f.number_format, date_system);
            let mut shown = formatted.text;
            let is_number = matches!(value, Value::Number(_));
            let align = f.alignment.horizontal.as_deref().unwrap_or(match value {
                Value::Number(_) => "right",
                Value::Bool(_) | Value::Error(_) => "center",
                _ => "left",
            });
            let mut style = if has_dxf { style_of(doc, styles, measure, f) } else { cached.style_id };
            if let Some(color) = formatted.color.as_deref().and_then(numfmt_color) {
                let mut ts = styles.get(style).clone();
                ts.color = color;
                style = styles.add(measure, ts);
            }
            // Text running past the cell into empty cells, as Excel draws it (left-aligned only).
            let mut room = cw;
            if merge.is_none() && !f.alignment.wrap && align == "left" && !is_number {
                let mut next = at.col + 1;
                while next < c1.max(at.col + 40)
                    && row_ref.is_none_or(|row| {
                        row.cells.binary_search_by_key(&next, |c| c.col).ok().is_none_or(|idx| row.cells[idx].value.is_empty())
                    })
                    && covered(CellRef::new(at.row, next)).is_none()
                {
                    room += grid.width(next);
                    next += 1;
                    if room > 4000.0 {
                        break;
                    }
                }
            }
            let mut ctx = Ctx { host, measure, styles };
            // A number too wide for its cell shows as ###, as in Excel. In General it first
            // loses decimal places until it fits.
            let mut measured_w: Option<f64> = None;
            if is_number && !f.alignment.wrap {
                let mut w = ctx.text_width(style, &shown);
                if let (Value::Number(n), true) =
                    (value, w > cw - 4.0 && f.number_format.eq_ignore_ascii_case("General") && shown.contains('.') && !shown.contains('E'))
                {
                    let decimals = shown.split_once('.').map_or(0, |(_, d)| d.len());
                    for d in (0..decimals).rev() {
                        let s = format!("{:.*}", d, n);
                        let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
                        w = ctx.text_width(style, &s);
                        shown = s;
                        if w <= cw - 4.0 {
                            break;
                        }
                    }
                }
                if w > cw - 4.0 {
                    let hash = ctx.text_width(style, "#").max(1.0);
                    shown = "#".repeat(((cw - 4.0) / hash).floor().max(1.0) as usize);
                    w = ctx.text_width(style, &shown);
                }
                measured_w = Some(w);
            }
            let indent_start = 3.0 + f.alignment.indent as f64 * 9.0 + icon_room;
            let indent_end = 3.0;
            // Fast path for unwrapped single-line ASCII cells (the vast majority of visible cells):
            // emits the exact same Item::Text directly without constructing ParaSpec/FlowLayout.
            let plain_single_line = !f.alignment.wrap
                && !shown.is_empty()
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
                let (clip_x, clip_w) = if is_number {
                    (0.0, cw)
                } else if is_left {
                    (0.0, room)
                } else {
                    (dx.min(0.0), cw - 2.0 * dx.min(0.0))
                };
                texts.push(Item::Group {
                    x: r(cx + clip_x),
                    y: r(cy),
                    w: r(clip_w),
                    h: r(ch),
                    rot: 0.0,
                    fh: false,
                    fv: false,
                    clip: true,
                    id: None,
                    items: vec![Item::Text {
                        x: r(dx + fx - clip_x),
                        y: r(dy + m.ascent),
                        w: r(text_w),
                        s: style.0,
                        text: shown,
                        ws: 0.0,
                        link: None,
                        rtl: false,
                    }],
                });
                continue;
            }
            let mut spec = ParaSpec::plain(&shown, style);
            spec.align = match align {
                "center" | "centerContinuous" => para::Align::Center,
                "right" => para::Align::Right,
                "justify" | "distributed" => para::Align::Justify,
                _ => para::Align::Left,
            };
            spec.indent_start = indent_start;
            spec.indent_end = indent_end;
            spec.line_gap = false;
            // Unwrapped text is one line at its own width: centered or right-aligned text wider
            // than its cell runs out on both sides or to the left, as in Excel.
            let (layout_w, dx) = if f.alignment.wrap {
                // Layout measures the pieces it wraps. The full string's advance is unused.
                (cw, 0.0)
            } else {
                let natural = measured_w.unwrap_or_else(|| ctx.text_width(style, &shown)) + spec.indent_start + spec.indent_end + 1.0;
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
                blocks: vec![BlockBox::Para(ParaBox { path: Path::top(0), spec, layout, keep: Keep::default(), y: 0.0 })],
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
            let (clip_x, clip_w) = if f.alignment.wrap || is_number {
                (0.0, cw)
            } else if spec_align_left(&flow) {
                (0.0, room)
            } else {
                (dx.min(0.0), cw - 2.0 * dx.min(0.0))
            };
            for it in &mut out {
                if let Item::Text { x, .. } = it {
                    *x = r(*x - clip_x);
                }
            }
            texts.push(Item::Group {
                x: r(cx + clip_x),
                y: r(cy),
                w: r(clip_w),
                h: r(ch),
                rot: 0.0,
                fh: false,
                fv: false,
                clip: true,
                id: None,
                items: out,
            });
        }
        items.extend(texts);
        items.extend(borders);
        GridPaint { items }
    }

    /// Whether the sheet shows gridlines (`showGridLines`).
    fn show_gridlines(&self, sheet: usize) -> bool {
        self.sheets()
            .get(sheet)
            .and_then(|s| s.origin.get())
            .and_then(|o| o.descendant(ns::X, "sheetView"))
            .and_then(|v| v.attr("showGridLines"))
            .and_then(office_core::units::parse_bool)
            .unwrap_or(true)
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
        let paint = self.paint_block(host, sheet, rows, cols, self.show_gridlines(sheet), true);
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
                // General numbers give up decimals to fit, so a long one needn't widen the column.
                // Cut on a character: `123.45 €` is only eight characters, but byte 9 is inside `€`.
                if matches!(c.value, Value::Number(_)) {
                    if let Some((i, _)) = text.char_indices().nth(9) {
                        text.truncate(i);
                    }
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
        for (col, w) in widths {
            crate::set_column_width(&mut self.doc, sheet, col, Some(((w.min(320.0).ceil() - 5.0) / 7.0).max(0.0)));
        }
        self.changed(Some(sheet));
    }

    /// A cell, as the formula bar and inspector see it.
    pub fn cell_info(&self, sheet: usize, at: CellRef) -> CellInfo {
        let f = format_of(&self.doc, sheet, at);
        let s = self.sheets().get(sheet);
        let value = s.map(|s| s.value(at).clone()).unwrap_or_default();
        let input = match crate::formula(&self.doc, sheet, at) {
            Some(fm) => format!("={}", crate::formula::display_text(&fm)),
            None => match &value {
                Value::Number(n) if crate::numfmt::is_date_format(&f.number_format) => crate::display(&self.doc, sheet, at),
                Value::Number(n) => office_core::model::format_number(*n),
                v => v.display(),
            },
        };
        let theme = self.doc.theme.clone();
        let css = |c: &office_core::drawing::Color| c.resolve(&|n| theme.as_ref()?.scheme_color(n)).rgb.hex();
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
            color: f.font.color.as_ref().map(css),
            fill: if f.fill.pattern == "solid" { f.fill.fg.as_ref().map(css) } else { None },
            align: f.alignment.horizontal.clone(),
            valign: f.alignment.vertical.clone(),
            wrap: f.alignment.wrap,
            merged: s.is_some_and(|s| s.merges.iter().any(|m| m.contains(at))),
            validation: rule.as_ref().map(|v| v.info(&self.doc, sheet, at, self.now)),
            validation_rule: rule.map(|v| v.spec(crate::excel(&self.doc).map(|x| x.date_system).unwrap_or_default())),
            table: self.table_at(sheet, at),
            kept: self.kept(sheet, at),
        }
    }

    /// Whether the formula at `at` was due to be worked out again but kept the result stored in
    /// the file, because it uses something Writan can't work out or reads a formula that does.
    pub fn kept(&self, sheet: usize, at: CellRef) -> bool {
        self.calc.as_ref().is_some_and(|c| c.kept.contains(&(sheet, at.row, at.col)))
    }

    /// After a pass: a workbook with kept results asks Excel to work everything out on open. It
    /// stays asked, as the results that were kept are in the file's history of this session.
    fn note_kept(&mut self) {
        if self.calc.as_ref().is_some_and(|c| !c.kept.is_empty()) && self.kind == Kind::Sheets {
            crate::excel_mut(&mut self.doc).recalc_on_open = true;
        }
    }

    /// Evaluated display text and basic styling for every cell in `range` (clamped to 200x63),
    /// for embedding a linked Excel range into Word or Slides.
    pub fn range_snapshot(&self, sheet: usize, range: Range) -> Option<RangeSnapshot> {
        let s = self.sheets().get(sheet)?;
        let r0 = range.start.row.min(range.end.row);
        let c0 = range.start.col.min(range.end.col);
        let r1 = range.start.row.max(range.end.row).min(r0 + 199);
        let c1 = range.start.col.max(range.end.col).min(c0 + 62);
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
        let norm = Range { start: CellRef::new(r0, c0), end: CellRef::new(r1, c1) };
        Some(RangeSnapshot { sheet: s.name.clone(), range: norm.to_string(), rows })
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
    pub range: String,
    pub rows: Vec<Vec<RangeCellSnapshot>>,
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

fn fill_css(doc: &Document, f: &CellFormat) -> Option<String> {
    if f.fill.pattern == "none" || f.fill.pattern.is_empty() {
        return None;
    }
    let c = f.fill.fg.as_ref().or(f.fill.bg.as_ref())?;
    Some(c.resolve(&|n| doc.theme.as_ref()?.scheme_color(n)).css())
}

/// `c` taken `t` of the way to white.
fn tint(c: Rgb, t: f64) -> Rgb {
    let m = |x: u8| (f64::from(x) + (255.0 - f64::from(x)) * t).round() as u8;
    Rgb(m(c.0), m(c.1), m(c.2))
}

/// An icon-set icon as a 12-pixel path and its color: arrows and triangles point the way the
/// band goes, everything else is a dot colored from red (lowest) to green (highest).
fn icon_path(icon: &crate::conditional::Icon) -> (String, String) {
    let t = if icon.count > 1 { icon.index as f64 / (icon.count - 1) as f64 } else { 1.0 };
    let gray = icon.set.contains("Gray");
    let ramp = |t: f64| -> String {
        if gray {
            return Rgba { rgb: tint(Rgb(0x59, 0x59, 0x59), 0.6 * (1.0 - t)), alpha: 1.0 }.css();
        }
        let (red, yellow, green) = (Rgb(0xe0, 0x39, 0x3e), Rgb(0xf5, 0xc2, 0x42), Rgb(0x3e, 0xa0, 0x55));
        let mix = |a: Rgb, b: Rgb, t: f64| {
            let m = |x: u8, y: u8| (f64::from(x) + (f64::from(y) - f64::from(x)) * t).round() as u8;
            Rgb(m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
        };
        let rgb = if t < 0.5 { mix(red, yellow, t * 2.0) } else { mix(yellow, green, (t - 0.5) * 2.0) };
        Rgba { rgb, alpha: 1.0 }.css()
    };
    let up = t > 0.75;
    let down = t < 0.25;
    let shape = if icon.set.contains("Arrows") {
        if up {
            "M6 0L12 6L8.5 6L8.5 12L3.5 12L3.5 6L0 6Z"
        } else if down {
            "M3.5 0L8.5 0L8.5 6L12 6L6 12L0 6L3.5 6Z"
        } else {
            "M0 3.5L6 3.5L6 0L12 6L6 12L6 8.5L0 8.5Z"
        }
    } else if icon.set.contains("Triangles") {
        if up {
            "M6 1L11 11L1 11Z"
        } else if down {
            "M1 1L11 1L6 11Z"
        } else {
            "M1 5L11 5L11 7L1 7Z"
        }
    } else if icon.set.contains("Flags") {
        "M1 0L2.5 0L2.5 1L11 1L8 4.5L11 8L2.5 8L2.5 12L1 12Z"
    } else if icon.set.contains("Rating") || icon.set.contains("Quarters") || icon.set.contains("Boxes") || icon.set.contains("Stars") {
        return (
            "M0 6a6 6 0 1 0 12 0a6 6 0 1 0 -12 0Z".into(),
            Rgba { rgb: tint(Rgb(0x44, 0x72, 0xc4), 0.8 * (1.0 - t)), alpha: 1.0 }.css(),
        );
    } else {
        "M0 6a6 6 0 1 0 12 0a6 6 0 1 0 -12 0Z"
    };
    (shape.into(), ramp(t))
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

fn borders_of(doc: &Document, f: &CellFormat, x: f64, y: f64, w: f64, h: f64, out: &mut Vec<Item>) {
    let sides = [
        (&f.border.top, (x, y, x + w, y)),
        (&f.border.bottom, (x, y + h, x + w, y + h)),
        (&f.border.left, (x, y, x, y + h)),
        (&f.border.right, (x + w, y, x + w, y + h)),
    ];
    for (side, (x1, y1, x2, y2)) in sides {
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
        out.push(Item::Line { x1: r(x1), y1: r(y1), x2: r(x2), y2: r(y2), color, w: width, dash });
    }
}

#[cfg(test)]
mod tests;
