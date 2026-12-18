// The spreadsheet editor: its state beside the engine's view, typed commands,
// typing into cells, keys and the pointer. Rendering is in sheet_ui.rs.
use super::*;
use crate::sheet_formula as formula;
use anyhow::{Result, bail};
use gpui_component::input::{InputEvent, InputState, TextareaState};
use office_core::model::{CellRef, ChartKind, Range};
use office_sheets::rules::{RuleSpec, ValidationSpec};
use office_sheets::view::history::RestoreError;
use office_sheets::view::{ChartPatch, FormatPatch, SheetsView};
use std::ops::{Deref, DerefMut};

pub const HEAD_W: f64 = 46.;

// gpui-base's Root binds Tab and Shift+Tab to moving focus, and bindings run
// before key listeners. A deeper key context on the workspace while a sheet is
// open takes them first, so they move the selected cell as in main.
gpui::actions!(sheet, [GridTab, GridTabBack]);
pub const GRID_CONTEXT: &str = "SheetGrid";

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        gpui::KeyBinding::new("tab", GridTab, Some(GRID_CONTEXT)),
        gpui::KeyBinding::new("shift-tab", GridTabBack, Some(GRID_CONTEXT)),
    ]);
}
pub const HEAD_H: f64 = 24.;
pub const ZOOM_STEPS: [f64; 10] = [0.5, 0.67, 0.75, 0.9, 1., 1.1, 1.25, 1.5, 1.75, 2.];

/// A workbook tab: the engine's view and what the editor around it holds.
pub struct Sheet {
    pub view: SheetsView,
    pub edit: Option<CellEdit>,
    pub chart: Option<usize>,
    pub drag: Option<Drag>,
    pub menu: Option<Menu>,
    pub rename: Option<(usize, Entity<InputState>, Subscription)>,
    /// A message for one block of the inspector: why a chart, table or rule wasn't made.
    pub note: Option<(Note, String)>,
    pub fields: Vec<FieldState>,
    pub rule: Option<RuleDraft>,
    pub validation: Option<ValidationDraft>,
    pub open: Blocks,
    /// Circular references already announced, by sheet name so moving a sheet doesn't
    /// announce them again. `None` until the first check, which the first draw runs, so
    /// a workbook that opens with one says so, as main does.
    pub circular: Option<Vec<(String, CellRef)>>,
    /// The last cut, so cutting the same cells again (a held Ctrl+X) keeps its data
    /// instead of cutting the cells it just emptied.
    pub cut: Option<CutMemo>,
    /// Whether a CSV file's columns were widened to fit, once, as main does on open.
    pub fitted: bool,
    /// The grid's text input, made when the grid is first drawn.
    pub ime: Option<Entity<crate::sheet_ime::SheetIme>>,
    /// The layout check's problems, once asked for.
    pub checks: Option<Vec<Problem>>,
    /// Where the pointer is while a fill drag waits for the next frame to scroll
    /// again, as main's requestAnimationFrame loop.
    pub frame: Option<gpui::Point<Pixels>>,
}

/// The inspector block a note belongs under.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Note {
    Chart,
    Table,
    Rules,
    Validation,
}

impl Sheet {
    /// The note for `block`, if the last message was for it.
    pub fn note_for(&self, block: Note) -> Option<String> {
        self.note
            .as_ref()
            .filter(|(b, _)| *b == block)
            .map(|(_, t)| t.clone())
    }
}

/// The offset from UTC when the app started. On Linux `time` reads the local offset only
/// while the process has one thread, so `main` reads it first thing.
static START_OFFSET: std::sync::OnceLock<time::UtcOffset> = std::sync::OnceLock::new();

/// Reads the local offset; `main` calls it before any thread starts.
pub fn remember_offset() {
    if let Ok(offset) = time::UtcOffset::current_local_offset() {
        let _ = START_OFFSET.set(offset);
    }
}

/// The time on the local clock: the offset now where the platform gives it, else the one
/// at start, else UTC.
pub fn local_now() -> time::OffsetDateTime {
    time::OffsetDateTime::now_local().unwrap_or_else(|_| {
        let now = time::OffsetDateTime::now_utc();
        START_OFFSET.get().map_or(now, |o| now.to_offset(*o))
    })
}

/// When a version was saved, as main's part history says it: "Today at 14:05",
/// "Yesterday at 09:30", "3 Dec at 18:00", and the year when it isn't this one.
pub fn saved_when(ms: u64, now: time::OffsetDateTime) -> String {
    let Ok(t) = time::OffsetDateTime::from_unix_timestamp((ms / 1000) as i64) else {
        return String::new();
    };
    let t = t.to_offset(now.offset());
    let month = || t.month().to_string()[..3].to_owned();
    let day = if t.date() == now.date() {
        "Today".to_owned()
    } else if Some(t.date()) == now.date().previous_day() {
        "Yesterday".to_owned()
    } else if t.year() == now.year() {
        format!("{} {}", t.day(), month())
    } else {
        format!("{} {} {}", t.day(), month(), t.year())
    };
    format!("{day} at {:02}:{:02}", t.hour(), t.minute())
}

/// Now as a spreadsheet serial (days since 30 December 1899, the time as a fraction),
/// on the local clock, as main's serialNow works it out.
pub fn serial_now() -> f64 {
    let now = local_now();
    let local = now.unix_timestamp_nanos() as f64 / 1e9 + now.offset().whole_seconds() as f64;
    local / 86_400. + 25_569.
}

/// A workbook or CSV file, or a new one for no bytes, with the clock set as main opens
/// them: formulas saved without their results and TODAY() are worked out at once.
pub fn open(data: Option<std::sync::Arc<[u8]>>, name: &str) -> Result<SheetsView> {
    let now = serial_now();
    Ok(match data {
        Some(b) => SheetsView::open_with_now_arc(b, name, Some(now))?,
        None => {
            let lower = name.to_ascii_lowercase();
            let csv = lower.ends_with(".csv") || lower.ends_with(".tsv");
            let mut v = SheetsView::blank(if csv {
                office_core::Kind::Csv
            } else {
                office_core::Kind::Sheets
            });
            v.set_now(now);
            v
        }
    })
}

/// What a cut put on the clipboard: its id, cells, and the text and data written.
#[derive(Clone, Debug, PartialEq)]
pub struct CutMemo {
    pub id: String,
    pub sheet: usize,
    pub range: Range,
    pub text: String,
    pub data: String,
}

/// A problem the layout check lists: numbers stored as text and broken references.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub sheet: usize,
    pub row: u32,
    pub col: u32,
    pub place: String,
    pub text: String,
    /// What a number stored as text holds, for "Make it a number".
    pub fix: bool,
    pub value: String,
}

/// The layout check for a workbook, as main's src/check/sheets.ts words it.
pub fn check(v: &SheetsView) -> Vec<Problem> {
    const LIMIT: usize = 50;
    let mut out = vec![];
    for (i, sheet) in v.sheets().iter().enumerate() {
        if sheet.hidden {
            continue;
        }
        let found = v.check_cells(i, LIMIT);
        let place = |row: u32, col: u32| {
            format!(
                "{}!{}",
                formula::quote_sheet(&sheet.name),
                formula::a1((row, col), (row, col))
            )
        };
        for (row, col, text) in found.numbers {
            out.push(Problem {
                sheet: i,
                row,
                col,
                place: place(row, col),
                text: format!(
                    "{} is stored as text, so sums and sorting skip it.",
                    text.trim()
                ),
                fix: true,
                value: text.trim().to_owned(),
            });
        }
        for (row, col, f) in found.broken {
            out.push(Problem {
                sheet: i,
                row,
                col,
                place: place(row, col),
                text: format!(
                    "{f} refers to a cell that was deleted, so it shows #REF!. Point it at the cell it should use."
                ),
                fix: false,
                value: String::new(),
            });
        }
    }
    out
}

#[derive(Default, Clone, Copy)]
pub struct Blocks {
    pub conditional: bool,
    pub validation: bool,
    pub sheet: bool,
    pub file: bool,
}

impl Sheet {
    /// The first visible sheet as CSV. Main writes it from live values when it is small
    /// and otherwise converts the saved workbook; both give the same text.
    pub fn export_text(&self) -> anyhow::Result<Vec<u8>> {
        Ok(match self.export_csv()? {
            Some(data) => data,
            None => office_core::formats::csv::write(self.doc())?,
        })
    }
}

impl Deref for Sheet {
    type Target = SheetsView;
    fn deref(&self) -> &SheetsView {
        &self.view
    }
}
impl DerefMut for Sheet {
    fn deref_mut(&mut self) -> &mut SheetsView {
        &mut self.view
    }
}

impl Sheet {
    pub fn new(view: SheetsView) -> Self {
        Sheet {
            view,
            edit: None,
            chart: None,
            drag: None,
            menu: None,
            rename: None,
            note: None,
            fields: vec![],
            rule: None,
            validation: None,
            open: Blocks::default(),
            circular: None,
            cut: None,
            fitted: false,
            ime: None,
            checks: None,
            frame: None,
        }
    }
    /// Whether the cell being typed into holds text that isn't in the cell yet.
    pub fn draft_dirty(&self, cx: &App) -> bool {
        self.edit
            .as_ref()
            .is_some_and(|e| e.input.read(cx).value() != e.original.as_str())
    }
    pub fn csv(&self) -> bool {
        self.view.kind == office_core::Kind::Csv
    }
    /// The frozen rows and columns of the open sheet.
    pub fn grid_frozen(&self) -> (u32, u32) {
        let sheet = self.selection().sheet;
        self.cached_grid(sheet).map_or((0, 0), |g| g.frozen)
    }

    pub fn focus(&self) -> CellRef {
        let (r, c) = self.selection().focus;
        CellRef::new(r, c)
    }
    pub fn info(&self) -> office_sheets::view::CellInfo {
        self.cell_info(self.selection().sheet, self.focus())
    }
    /// Commits a finished drag as one change. False when it changed nothing.
    pub fn finish_drag(&mut self, drag: Drag) -> bool {
        let sheet = self.selection().sheet;
        match drag {
            Drag::Fill {
                source,
                target: Some(target),
                ..
            } => {
                self.autofill(sheet, source, target);
            }
            Drag::Column { index, edge } => {
                let width = (edge - self.grid(sheet).x(index)).clamp(4., 1800.);
                if (width - self.grid(sheet).width(index)).abs() > 0.01 {
                    self.set_column_width(sheet, index, Some(width.round()));
                }
            }
            Drag::Row { index, edge } => {
                let height = (edge - self.grid(sheet).y(index)).clamp(4., 545.);
                if (height - self.grid(sheet).height(index)).abs() > 0.01 {
                    self.set_row_height(sheet, index, Some(height.round()));
                }
            }
            Drag::Chart {
                index, from, to, ..
            } => {
                if from != to {
                    let (x, y, cw, ch) = to;
                    self.move_chart(sheet, index, x.round(), y.round(), cw.round(), ch.round());
                }
            }
            _ => return false,
        }
        true
    }
    /// Whether a cell holds a value or a formula.
    pub fn filled(&self, sheet: usize, row: u32, col: u32) -> bool {
        self.sheets()
            .get(sheet)
            .and_then(|s| s.cell(CellRef::new(row, col)))
            .is_some_and(|c| {
                c.formula.is_some() || !matches!(c.value, office_core::model::Value::Empty)
            })
    }
    /// Where Ctrl+arrow goes, as in Excel: the edge of the block of filled
    /// cells, or the next filled cell, or the edge of the sheet.
    pub fn jump(&mut self, (r, c): (u32, u32), dr: i32, dc: i32) -> (u32, u32) {
        let sheet = self.selection().sheet;
        let g = self.grid(sheet);
        let (rows, cols, content) = (g.rows, g.cols, g.content);
        if dr != 0 {
            let last = rows.saturating_sub(1);
            let filled = |i: u32| i < content.0 && self.filled(sheet, i, c);
            (jump(filled, r, last, dr > 0, content.0), c)
        } else {
            let last = cols.saturating_sub(1);
            let filled = |i: u32| i < content.1 && self.filled(sheet, r, i);
            (r, jump(filled, c, last, dc > 0, content.1))
        }
    }
}

/// One step of Excel's Ctrl+arrow along a line of `last + 1` cells, where
/// nothing at or past `content` is filled.
pub fn jump(
    filled: impl Fn(u32) -> bool,
    from: u32,
    last: u32,
    forward: bool,
    content: u32,
) -> u32 {
    let next = |i: u32| {
        if forward {
            (i < last).then_some(i + 1)
        } else {
            i.checked_sub(1)
        }
    };
    let Some(first) = next(from) else {
        return from;
    };
    if filled(from) && filled(first) {
        let mut at = first;
        while let Some(n) = next(at) {
            if !filled(n) {
                break;
            }
            at = n
        }
        return at;
    }
    let mut at = first;
    loop {
        if filled(at) {
            return at;
        }
        if forward && at >= content {
            return last;
        }
        match next(at) {
            Some(n) => at = n,
            None => return at,
        }
    }
}

/// Typing into a cell. One text box, shown on the cell or in the formula bar.
pub struct CellEdit {
    pub sheet: usize,
    pub at: CellRef,
    pub original: String,
    pub input: Entity<TextareaState>,
    pub in_bar: bool,
    /// The reference last put in by clicking a cell: the next click replaces it.
    pub pointer: Option<Pointer>,
    pub pick: usize,
    pub moved: bool,
    pub dismissed: Option<usize>,
    /// Ctrl+Enter puts the text in every selected cell.
    pub _changes: Subscription,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pointer {
    pub start: usize,
    pub end: usize,
    pub anchor: (u32, u32),
    pub sheet: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Move {
    Down,
    Up,
    Right,
    Left,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Point3 {
    Replace,
    Extend,
    Add,
}

#[derive(Clone, Copy, Debug)]
pub enum Drag {
    Cells((u32, u32)),
    Rows(u32),
    Columns(u32),
    Point((u32, u32)),
    Fill {
        source: Range,
        target: Option<Range>,
        start: (f64, f64),
        moved: bool,
    },
    Column {
        index: u32,
        edge: f64,
    },
    Row {
        index: u32,
        edge: f64,
    },
    /// A scroll bar's thumb, held `grab` pixels from its start.
    Scroll {
        vertical: bool,
        grab: f64,
    },
    Chart {
        index: usize,
        handle: Handle,
        start: (f64, f64),
        from: (f64, f64, f64, f64),
        to: (f64, f64, f64, f64),
    },
}

/// Which part of a chart is dragged: its body, or a side or corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Handle {
    pub n: bool,
    pub s: bool,
    pub e: bool,
    pub w: bool,
}
impl Handle {
    pub const MOVE: Handle = Handle {
        n: false,
        s: false,
        e: false,
        w: false,
    };
    pub fn all() -> [Handle; 8] {
        let h = |n, s, e, w| Handle { n, s, e, w };
        [
            h(true, false, false, true),
            h(true, false, false, false),
            h(true, false, true, false),
            h(false, false, true, false),
            h(false, true, true, false),
            h(false, true, false, false),
            h(false, true, false, true),
            h(false, false, false, true),
        ]
    }
    /// Where the handle sits on a box, as fractions of its width and height.
    pub fn at(self) -> (f64, f64) {
        let x = if self.w {
            0.
        } else if self.e {
            1.
        } else {
            0.5
        };
        let y = if self.n {
            0.
        } else if self.s {
            1.
        } else {
            0.5
        };
        (x, y)
    }
    pub fn apply(
        self,
        (x, y, w, h): (f64, f64, f64, f64),
        dx: f64,
        dy: f64,
    ) -> (f64, f64, f64, f64) {
        if self == Handle::MOVE {
            return ((x + dx).max(0.), (y + dy).max(0.), w, h);
        }
        let (mut x, mut y, mut w, mut h) = (x, y, w, h);
        if self.e {
            w = (w + dx).max(40.)
        }
        if self.s {
            h = (h + dy).max(40.)
        }
        if self.w {
            let nw = (w - dx).max(40.);
            x = (x + w - nw).max(0.);
            w = nw
        }
        if self.n {
            let nh = (h - dy).max(40.);
            y = (y + h - nh).max(0.);
            h = nh
        }
        (x, y, w, h)
    }
}

pub struct Menu {
    pub at: gpui::Point<Pixels>,
    pub items: Vec<Entry>,
    /// A color menu's own hex box, for any other color.
    pub hex: Option<Paint>,
}
pub enum Entry {
    Item {
        label: SharedString,
        cmd: SheetCmd,
        danger: bool,
        disabled: bool,
        on: bool,
    },
    Sep,
}
impl Entry {
    pub fn item(label: impl Into<SharedString>, cmd: SheetCmd) -> Entry {
        Entry::Item {
            label: label.into(),
            cmd,
            danger: false,
            disabled: false,
            on: false,
        }
    }
    pub fn danger(label: impl Into<SharedString>, cmd: SheetCmd, disabled: bool) -> Entry {
        Entry::Item {
            label: label.into(),
            cmd,
            danger: true,
            disabled,
            on: false,
        }
    }
    pub fn check(label: impl Into<SharedString>, cmd: SheetCmd, on: bool) -> Entry {
        Entry::Item {
            label: label.into(),
            cmd,
            danger: false,
            disabled: false,
            on,
        }
    }
}

/// The inspector's text boxes. Each commits on Enter or when it loses focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    FontSize,
    Rows,
    Cols,
    SheetName,
    TableName,
    ChartTitle,
    ChartRange,
    CatTitle,
    ValTitle,
    RuleValue1,
    RuleValue2,
    RuleText,
    RuleRank,
    RuleRange,
    Value1,
    Value2,
    Prompt,
    Error,
    Hex,
}
pub struct FieldState {
    pub id: Field,
    pub key: String,
    pub input: Entity<InputState>,
    pub _sub: Subscription,
}

#[derive(Clone)]
pub struct RuleDraft {
    pub id: Option<String>,
    pub original: Option<office_sheets::rules::RuleView>,
    pub spec: RuleSpec,
}
#[derive(Clone)]
pub struct ValidationDraft {
    pub key: String,
    pub had: bool,
    pub spec: ValidationSpec,
}

/// A color the inspector sets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paint {
    Text,
    Fill,
    RuleFill,
    RuleText,
    Scale(usize),
    Bar,
    Series(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zoom {
    In,
    Out,
    Reset,
}

/// Everything the spreadsheet editor does, from keys, menus and the inspector.
#[derive(Clone, Debug, PartialEq)]
pub enum SheetCmd {
    Undo,
    Redo,
    Copy,
    Cut,
    Paste,
    Clear,
    SelectAll,
    Edit,
    EditBar,
    Format(Box<FormatPatch>),
    Bold,
    Italic,
    Underline,
    Strike,
    Wrap,
    Align(&'static str),
    VAlign(&'static str),
    Borders(&'static str),
    NumberFormat(String),
    Font(String),
    Color(Paint, String),
    Merge,
    FillDown,
    InsertRows(bool),
    InsertCols(bool),
    DeleteRows,
    DeleteCols,
    FitColumns,
    /// Keeps this many rows and columns on screen; zero for both unfreezes.
    Freeze(u32, u32),
    /// Sorts by the selected cell's column, Z to A when true.
    Sort(bool),
    /// Shows only the rows whose cell in this column reads as the selected one's.
    FilterToValue,
    ShowAllRows,
    AddSheet,
    OpenSheet(usize),
    StartRename(usize),
    DeleteSheet(usize),
    MoveSheet(usize, usize),
    InsertChart(ChartKind),
    SetChart(Box<ChartPatch>),
    DeleteChart,
    MakeTable,
    ToggleBlock(&'static str),
    NewRule,
    EditRule(String),
    DeleteRule(String),
    RuleChoice(&'static str),
    RuleToggle(&'static str),
    SaveRule,
    CancelRule,
    ValidationKind(&'static str),
    ValidationOperator(&'static str),
    ValidationToggle(&'static str),
    ValidationStyle(&'static str),
    ApplyValidation,
    ClearValidation,
    Choose(String),
    Zoom(Zoom),
    GoToCircular,
    Find,
    Replace,
    Accept(usize),
    History(gpui::Point<Pixels>),
    RestoreRange(String),
    CheckLayout,
    ShowProblem(usize),
    FixProblem(usize),
    // Menus anchored at a window position.
    CellMenu(gpui::Point<Pixels>),
    SheetMenu(usize, gpui::Point<Pixels>),
    ChartKinds(gpui::Point<Pixels>),
    ChartMenu(usize, gpui::Point<Pixels>),
    Pick(Pick, gpui::Point<Pixels>),
    CloseMenu,
}

/// The inspector's drop-down lists.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pick {
    NumberFormat,
    Font,
    Borders,
    Freeze,
    Legend,
    RuleChoice,
    ValidationKind,
    ValidationOperator,
    Color(Paint),
}

pub const NUMBER_FORMATS: [(&str, &str); 12] = [
    ("General", "General"),
    ("0", "Number (1234)"),
    ("#,##0.00", "Number (1,234.00)"),
    ("\"$\"#,##0.00", "Currency ($1,234.00)"),
    ("0%", "Percent (12%)"),
    ("0.00%", "Percent (12.34%)"),
    ("yyyy-mm-dd", "Date (2026-01-31)"),
    ("m/d/yyyy", "Date (1/31/2026)"),
    ("mmm d, yyyy", "Date (Jan 31, 2026)"),
    ("h:mm AM/PM", "Time (9:30 AM)"),
    ("0.00E+00", "Scientific (1.23E+03)"),
    ("@", "Text"),
];
pub const FONTS: [&str; 8] = [
    "Calibri",
    "Arial",
    "Helvetica",
    "Times New Roman",
    "Courier New",
    "Georgia",
    "Verdana",
    "Aptos",
];
pub const CHART_KINDS: [(ChartKind, &str, &str); 7] = [
    (ChartKind::Column, "Column", "ChartColumn"),
    (ChartKind::Bar, "Bar", "ChartBar"),
    (ChartKind::Line, "Line", "ChartLine"),
    (ChartKind::Area, "Area", "ChartArea"),
    (ChartKind::Pie, "Pie", "ChartPie"),
    (ChartKind::Doughnut, "Doughnut", "Donut"),
    (ChartKind::Scatter, "Scatter", "ChartScatter"),
];
pub const LEGENDS: [(&str, &str); 5] = [
    ("none", "No legend"),
    ("right", "Legend right"),
    ("bottom", "Legend below"),
    ("top", "Legend above"),
    ("left", "Legend left"),
];
/// Conditional formatting choices: (id, label, kind, operator).
pub const RULES: [(&str, &str, &str, &str); 23] = [
    ("greaterThan", "Greater than", "cellIs", "greaterThan"),
    ("lessThan", "Less than", "cellIs", "lessThan"),
    ("between", "Between", "cellIs", "between"),
    ("equal", "Equal to", "cellIs", "equal"),
    ("notEqual", "Not equal to", "cellIs", "notEqual"),
    (
        "greaterThanOrEqual",
        "At least",
        "cellIs",
        "greaterThanOrEqual",
    ),
    ("lessThanOrEqual", "At most", "cellIs", "lessThanOrEqual"),
    ("notBetween", "Not between", "cellIs", "notBetween"),
    ("containsText", "Text contains", "containsText", ""),
    (
        "notContainsText",
        "Text doesn\u{2019}t contain",
        "notContainsText",
        "",
    ),
    ("beginsWith", "Text begins with", "beginsWith", ""),
    ("endsWith", "Text ends with", "endsWith", ""),
    ("containsBlanks", "Blank", "containsBlanks", ""),
    ("notContainsBlanks", "Not blank", "notContainsBlanks", ""),
    ("duplicateValues", "Duplicates", "duplicateValues", ""),
    ("uniqueValues", "Unique values", "uniqueValues", ""),
    ("top", "Top", "top10", ""),
    ("bottom", "Bottom", "top10", ""),
    ("above", "Above average", "aboveAverage", ""),
    ("below", "Below average", "aboveAverage", ""),
    ("expression", "Formula", "expression", ""),
    ("colorScale", "Color scale", "colorScale", ""),
    ("dataBar", "Data bar", "dataBar", ""),
];
pub const ALLOW: [(&str, &str); 7] = [
    ("any", "Any value"),
    ("list", "List"),
    ("whole", "Whole number"),
    ("decimal", "Decimal"),
    ("date", "Date"),
    ("textLength", "Text length"),
    ("custom", "Formula"),
];
pub const OPERATORS: [(&str, &str); 8] = [
    ("between", "Between"),
    ("notBetween", "Not between"),
    ("equal", "Equal to"),
    ("notEqual", "Not equal to"),
    ("greaterThan", "Greater than"),
    ("lessThan", "Less than"),
    ("greaterThanOrEqual", "At least"),
    ("lessThanOrEqual", "At most"),
];

pub fn rule_choice(r: &RuleSpec) -> &str {
    match r.kind.as_str() {
        "cellIs" => &r.operator,
        "top10" if r.bottom => "bottom",
        "top10" => "top",
        "aboveAverage" if r.below => "below",
        "aboveAverage" => "above",
        k => k,
    }
}

/// A rule in a few words: `Greater than 4`, `Top 10%`, `Color scale`.
pub fn describe(r: &RuleSpec) -> String {
    let choice = rule_choice(r);
    let Some(&(_, label, ..)) = RULES.iter().find(|c| c.0 == choice) else {
        return r.kind.clone();
    };
    match r.kind.as_str() {
        "cellIs" if r.operator.ends_with("etween") => {
            format!("{label} {} and {}", r.value1, r.value2)
        }
        "cellIs" => format!("{label} {}", r.value1),
        "containsText" | "notContainsText" | "beginsWith" | "endsWith" => {
            format!("{label} \u{201c}{}\u{201d}", r.text)
        }
        "top10" => format!("{label} {}{}", r.rank, if r.percent { "%" } else { "" }),
        "expression" => r.value1.clone(),
        _ => label.to_owned(),
    }
}

pub fn new_rule(range: String) -> RuleSpec {
    RuleSpec {
        range,
        kind: "cellIs".into(),
        operator: "greaterThan".into(),
        rank: 10,
        fill: Some("FFC7CE".into()),
        color: Some("9C0006".into()),
        ..Default::default()
    }
}

pub fn no_validation() -> ValidationSpec {
    ValidationSpec {
        kind: "any".into(),
        operator: "between".into(),
        allow_blank: true,
        dropdown: true,
        show_error: true,
        error_style: "stop".into(),
        ..Default::default()
    }
}

/// Ranges like `A1:B5 D2`, rows and columns from 0.
pub fn ranges_of(text: &str) -> Vec<Range> {
    office_sheets::rules::parse_ranges(text).unwrap_or_default()
}

pub fn a1_range(r: Range) -> String {
    formula::a1((r.start.row, r.start.col), (r.end.row, r.end.col))
}

fn overlaps(a: Range, b: Range) -> bool {
    a.start.row <= b.end.row
        && b.start.row <= a.end.row
        && a.start.col <= b.end.col
        && b.start.col <= a.end.col
}

/// Commands named by the app's menus, palette and shortcuts.
pub fn named(cmd: &str) -> Option<SheetCmd> {
    Some(match cmd {
        "Undo" => SheetCmd::Undo,
        "Redo" => SheetCmd::Redo,
        "Copy" => SheetCmd::Copy,
        "Cut" => SheetCmd::Cut,
        "Paste" => SheetCmd::Paste,
        "Select All" => SheetCmd::SelectAll,
        "Clear" | "Delete" => SheetCmd::Clear,
        "Bold" => SheetCmd::Bold,
        "Italic" => SheetCmd::Italic,
        "Underline" => SheetCmd::Underline,
        "Strikethrough" => SheetCmd::Strike,
        "AlignLeft" => SheetCmd::Align("left"),
        "AlignCenter" => SheetCmd::Align("center"),
        "AlignRight" => SheetCmd::Align("right"),
        "Duplicate" => SheetCmd::FillDown,
        "Plus" => SheetCmd::Zoom(Zoom::In),
        "Minus" => SheetCmd::Zoom(Zoom::Out),
        "Fit" | "Actual size" => SheetCmd::Zoom(Zoom::Reset),
        "Find" => SheetCmd::Find,
        "Replace" => SheetCmd::Replace,
        "New sheet" => SheetCmd::AddSheet,
        "Insert chart" => SheetCmd::InsertChart(ChartKind::Column),
        "Make table" => SheetCmd::MakeTable,
        "Fit columns" => SheetCmd::FitColumns,
        "Merge" | "Unmerge" => SheetCmd::Merge,
        "Wrap" => SheetCmd::Wrap,
        "Row above" => SheetCmd::InsertRows(true),
        "Row below" => SheetCmd::InsertRows(false),
        "Column left" => SheetCmd::InsertCols(true),
        "Column right" => SheetCmd::InsertCols(false),
        "Delete row" => SheetCmd::DeleteRows,
        "Delete column" => SheetCmd::DeleteCols,
        _ => return None,
    })
}

fn move_id() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let n = blake3::hash(&[t.to_le_bytes(), (std::process::id() as u128).to_le_bytes()].concat());
    n.to_hex()[..32].to_owned()
}

/// The active sheet tab, split into its view state and the sheet.
pub fn parts(n: &mut Native) -> Option<(&mut Sheet, &mut f64, &mut (f64, f64))> {
    let Native {
        model: Model::Sheet(s),
        zoom,
        offset,
        ..
    } = n
    else {
        return None;
    };
    Some((s, zoom, offset))
}

impl Native {
    /// Keeps the focused cell in view.
    pub fn reveal_cell(&mut self, viewport: Size<Pixels>) {
        let Some((s, zoom, offset)) = parts(self) else {
            return;
        };
        let sel = s.selection();
        reveal(s, sel.focus, *zoom, offset, viewport)
    }
}

/// Where sheet coordinates land on the canvas. Frozen rows and columns stay
/// put; the rest scrolls by `offset`, continuing under the frozen ones.
#[derive(Clone, Copy, Debug)]
pub struct Pane {
    pub zoom: f64,
    pub offset: (f64, f64),
    /// The frozen width and height, in sheet pixels.
    pub frozen: (f64, f64),
    /// How many rows and columns are frozen.
    pub lines: (u32, u32),
}

impl Pane {
    pub fn new(g: &office_sheets::view::Grid, zoom: f64, offset: (f64, f64)) -> Pane {
        let lines = (g.frozen.0.min(g.rows), g.frozen.1.min(g.cols));
        Pane {
            zoom,
            offset,
            frozen: (g.x(lines.1), g.y(lines.0)),
            lines,
        }
    }

    /// The canvas x of sheet x.
    pub fn sx(&self, x: f64) -> f64 {
        let scrolled = if x < self.frozen.0 {
            x
        } else {
            x - self.offset.0
        };
        HEAD_W + scrolled * self.zoom
    }

    /// The canvas y of sheet y.
    pub fn sy(&self, y: f64) -> f64 {
        let scrolled = if y < self.frozen.1 {
            y
        } else {
            y - self.offset.1
        };
        HEAD_H + scrolled * self.zoom
    }

    /// The sheet point under a canvas point.
    pub fn at(&self, sx: f64, sy: f64) -> (f64, f64) {
        let (x, y) = ((sx - HEAD_W) / self.zoom, (sy - HEAD_H) / self.zoom);
        (
            if x < self.frozen.0 {
                x
            } else {
                x + self.offset.0
            },
            if y < self.frozen.1 {
                y
            } else {
                y + self.offset.1
            },
        )
    }
}

/// How thick the scroll bars are, in canvas pixels.
pub const BAR: f64 = 10.;

/// A scroll bar along one side of the grid: where its track and thumb lie along it, in
/// canvas pixels, and the farthest the sheet scrolls that way, in sheet pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    pub start: f64,
    pub len: f64,
    pub thumb: f64,
    pub thumb_len: f64,
    pub max: f64,
}

impl Bar {
    /// A bar for `view` of `total` sheet pixels scrolled to `offset`, or none when all fits.
    fn new(start: f64, len: f64, total: f64, view: f64, offset: f64) -> Option<Bar> {
        if total <= view + 0.5 || len < 24. || view <= 0. {
            return None;
        }
        let max = total - view;
        let thumb_len = (len * view / total).clamp(24., len);
        let thumb = start + (len - thumb_len) * (offset / max).clamp(0., 1.);
        Some(Bar {
            start,
            len,
            thumb,
            thumb_len,
            max,
        })
    }
    /// The scroll position that puts the thumb's start at `at` along the track.
    pub fn offset_at(&self, at: f64) -> f64 {
        ((at - self.start) / (self.len - self.thumb_len).max(1.)).clamp(0., 1.) * self.max
    }
    pub fn on_thumb(&self, at: f64) -> bool {
        (self.thumb..=self.thumb + self.thumb_len).contains(&at)
    }
}

/// The vertical and horizontal scroll bars over a canvas `size` wide and high, along the
/// part that scrolls: past the headers and the frozen rows and columns.
pub fn bars(
    g: &office_sheets::view::Grid,
    zoom: f64,
    offset: (f64, f64),
    (width, height): (f64, f64),
) -> [Option<Bar>; 2] {
    let pane = Pane::new(g, zoom, offset);
    let (fx, fy) = pane.frozen;
    let (view_w, view_h) = ((width - HEAD_W) / zoom, (height - HEAD_H) / zoom);
    let top = HEAD_H + fy * zoom;
    let left = HEAD_W + fx * zoom;
    [
        Bar::new(
            top,
            height - BAR - top,
            g.y(g.rows) - fy,
            view_h - fy,
            offset.1,
        ),
        Bar::new(
            left,
            width - BAR - left,
            g.x(g.cols) - fx,
            view_w - fx,
            offset.0,
        ),
    ]
}

pub fn reveal(
    s: &mut Sheet,
    (r, c): (u32, u32),
    zoom: f64,
    offset: &mut (f64, f64),
    viewport: Size<Pixels>,
) {
    let sheet = s.selection().sheet;
    let g = s.grid(sheet);
    // The scroll bars lie over the cells' far edges, so a cell revealed there clears them.
    let width = (f32::from(viewport.width) as f64 - HEAD_W - BAR) / zoom;
    let height = (f32::from(viewport.height) as f64 - HEAD_H - BAR) / zoom;
    if width <= 0. || height <= 0. {
        return;
    }
    // Frozen lines are always on screen; the rest must clear them.
    let pane = Pane::new(g, zoom, *offset);
    let (fx, fy) = pane.frozen;
    if c >= pane.lines.1 {
        offset.0 = offset.0.max(g.x(c + 1) - width).min(g.x(c) - fx).max(0.);
    }
    if r >= pane.lines.0 {
        offset.1 = offset.1.max(g.y(r + 1) - height).min(g.y(r) - fy).max(0.);
    }
}

/// Page Down and Page Up, as Excel does them: the view moves by the rows (or
/// columns) that fit on screen, and the selected cell moves by as many, so it
/// keeps its place on screen. `edge(i)` is where line `i` starts, `start` the
/// scroll position and `span` the visible length. Returns the new line and scroll.
pub fn page(
    n: u32,
    edge: impl Fn(u32) -> f64,
    start: f64,
    span: f64,
    at: u32,
    forward: bool,
) -> (u32, f64) {
    let last = n.saturating_sub(1);
    let first = index_at(n, start, &edge);
    let step = if forward {
        // Lines wholly on screen, at least one.
        let mut end = first + 1;
        while end < n && edge(end + 1) <= edge(first) + span {
            end += 1
        }
        end - first
    } else {
        let mut begin = first;
        while begin > 0 && edge(first) - edge(begin - 1) <= span {
            begin -= 1
        }
        (first - begin).max(1)
    };
    let (line, top) = if forward {
        ((at + step).min(last), (first + step).min(last))
    } else {
        (at.saturating_sub(step), first.saturating_sub(step))
    };
    (line, edge(top))
}

pub fn index_at(n: u32, at: f64, edge: impl Fn(u32) -> f64) -> u32 {
    let (mut lo, mut hi) = (0, n);
    while lo + 1 < hi {
        let mid = lo + (hi - lo) / 2;
        if edge(mid) <= at { lo = mid } else { hi = mid }
    }
    lo
}

/// The cells a fill handle dragged to `(row, col)` covers, or none inside the source.
pub fn fill_target(
    source: Range,
    (row, col): (u32, u32),
    (px, py): (f64, f64),
    g: &office_sheets::view::Grid,
) -> Option<Range> {
    let inside = (source.start.row..=source.end.row).contains(&row)
        && (source.start.col..=source.end.col).contains(&col);
    if inside {
        return None;
    }
    let (left, right) = (g.x(source.start.col), g.x(source.end.col + 1));
    let (top, bottom) = (g.y(source.start.row), g.y(source.end.row + 1));
    let dx = if px < left {
        left - px
    } else if px > right {
        px - right
    } else {
        0.
    };
    let dy = if py < top {
        top - py
    } else if py > bottom {
        py - bottom
    } else {
        0.
    };
    let mut t = source;
    if dy >= dx {
        if row > source.end.row {
            t.end.row = row
        } else if row < source.start.row {
            t.start.row = row
        } else {
            return None;
        }
    } else if col > source.end.col {
        t.end.col = col
    } else if col < source.start.col {
        t.start.col = col
    } else {
        return None;
    }
    Some(t)
}

impl Workspace {
    pub fn sheet_tab(&mut self) -> Option<&mut Native> {
        self.tabs
            .get_mut(self.active)
            .and_then(File::native)
            .filter(|n| matches!(n.model, Model::Sheet(_)))
    }
    fn sheet_mut(&mut self) -> Option<&mut Sheet> {
        match &mut self.sheet_tab()?.model {
            Model::Sheet(s) => Some(s),
            _ => None,
        }
    }
    pub fn sheet_ref(&self) -> Option<&Sheet> {
        match self.tabs.get(self.active)? {
            File::Other(n) => match &n.model {
                Model::Sheet(s) => Some(s),
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether the cell editor (on the cell or in the formula bar) has focus.
    pub fn sheet_editing(&self, w: &Window, cx: &App) -> bool {
        self.sheet_ref()
            .and_then(|s| s.edit.as_ref())
            .is_some_and(|e| e.input.focus_handle(cx).is_focused(w))
    }

    /// Whether one of the sheet's own text boxes (inspector, sheet name) has focus.
    pub fn sheet_field_focused(&self, w: &Window, cx: &App) -> bool {
        self.sheet_ref().is_some_and(|s| {
            s.fields
                .iter()
                .any(|f| f.input.focus_handle(cx).is_focused(w))
                || s.rename
                    .as_ref()
                    .is_some_and(|r| r.1.focus_handle(cx).is_focused(w))
        })
    }

    /// Escape in one of the sheet's text boxes: back to the grid. A sheet name being typed
    /// is left as it was, as in main; other boxes keep what was typed.
    pub fn sheet_field_escape(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = self.sheet_mut()
            && s.rename
                .as_ref()
                .is_some_and(|r| r.1.focus_handle(cx).is_focused(w))
        {
            s.rename = None;
        }
        self.focus.focus(w, cx);
        cx.notify();
    }

    /// Runs a command named by the app's menus or keys. False if it isn't one.
    pub fn sheet_named(&mut self, cmd: &str, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(cmd) = named(cmd) else {
            return false;
        };
        self.sheet_cmd(cmd, w, cx);
        true
    }

    pub fn sheet_cmd(&mut self, cmd: SheetCmd, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.status.clear();
        let keeps_edit = matches!(
            cmd,
            SheetCmd::Accept(_)
                | SheetCmd::OpenSheet(_)
                | SheetCmd::CloseMenu
                | SheetCmd::Zoom(_)
                | SheetCmd::EditBar
        );
        let keeps_menu = matches!(
            cmd,
            SheetCmd::History(_)
                | SheetCmd::CellMenu(_)
                | SheetCmd::SheetMenu(..)
                | SheetCmd::ChartKinds(_)
                | SheetCmd::ChartMenu(..)
                | SheetCmd::Pick(..)
        );
        if !keeps_edit {
            self.sheet_flush(w, cx);
        }
        if let Some(s) = self.sheet_mut()
            && !keeps_menu
        {
            s.menu = None;
        }
        let result = self.sheet_run(cmd, w, cx);
        if let Err(e) = result {
            self.status = e.to_string();
        }
        self.sheet_after_change(w, cx);
        self.redraw(w, cx)
    }

    fn sheet_run(&mut self, cmd: SheetCmd, w: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        let viewport = self.bounds.size;
        match cmd {
            SheetCmd::Find | SheetCmd::Replace => {
                self.open_find(cmd == SheetCmd::Replace, w, cx);
                return Ok(());
            }
            SheetCmd::Edit => return self.sheet_begin(None, false, w, cx),
            SheetCmd::EditBar => {
                if let Some(e) = self.sheet_ref().and_then(|s| s.edit.as_ref()) {
                    let focus = e.input.focus_handle(cx);
                    if let Some(e) = self.sheet_mut().and_then(|s| s.edit.as_mut()) {
                        e.in_bar = true
                    }
                    focus.focus(w, cx);
                    return Ok(());
                }
                return self.sheet_begin(None, true, w, cx);
            }
            SheetCmd::History(at) => return self.sheet_history(Some(at), None),
            SheetCmd::RestoreRange(id) => return self.sheet_history(None, Some(id)),
            SheetCmd::Accept(i) => return self.sheet_accept(i, w, cx),
            SheetCmd::Choose(value) => {
                let Some(s) = self.sheet_mut() else {
                    return Ok(());
                };
                let sel = s.selection();
                let at = s.focus();
                return self.sheet_put(sel.sheet, at, value, Move::None, w, cx);
            }
            SheetCmd::StartRename(i) => {
                let name = self
                    .sheet_ref()
                    .and_then(|s| s.sheets().get(i))
                    .map(|s| s.name.clone())
                    .unwrap_or_default();
                let input = cx.new(|cx| InputState::new(w, cx).default_value(name));
                input.focus_handle(cx).focus(w, cx);
                input.update(cx, |s, cx| s.select_all(w, cx));
                let sub = cx.subscribe_in(&input, w, move |a, input, e: &InputEvent, w, cx| {
                    if matches!(e, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        let name = input.read(cx).value().to_string();
                        if let Some(s) = a.sheet_mut()
                            && s.rename.as_ref().is_some_and(|r| r.0 == i)
                        {
                            s.rename = None;
                            if !name.trim().is_empty()
                                && s.sheets().get(i).is_some_and(|x| x.name != name)
                            {
                                s.rename_sheet(i, &name)
                            }
                            a.focus.focus(w, cx);
                            a.redraw(w, cx)
                        }
                    }
                });
                if let Some(s) = self.sheet_mut() {
                    s.rename = Some((i, input, sub));
                }
                return Ok(());
            }
            _ => {}
        }
        let Some(n) = self.sheet_tab() else {
            return Ok(());
        };
        let Some((s, zoom, offset)) = parts(n) else {
            return Ok(());
        };
        let sel = s.selection();
        let i = sel.sheet;
        let r = sel.range();
        let info = s.cell_info(i, s.focus());
        if matches!(
            cmd,
            SheetCmd::Undo
                | SheetCmd::Redo
                | SheetCmd::AddSheet
                | SheetCmd::DeleteSheet(_)
                | SheetCmd::OpenSheet(_)
        ) {
            s.chart = None
        }
        let format = |s: &mut Sheet, patch: FormatPatch| s.view.format(i, r, &patch);
        match cmd {
            SheetCmd::Undo => {
                s.undo();
            }
            SheetCmd::Redo => {
                s.redo();
            }
            SheetCmd::Copy | SheetCmd::Cut => {
                if cmd == SheetCmd::Cut {
                    // The same cells cut again, untouched since: they are empty now, so
                    // write what the first cut took, as main does for a held Ctrl+X.
                    if let Some(memo) = s.cut.clone().filter(|m| {
                        m.sheet == i && m.range == r && s.pending_cut_id() == Some(m.id.as_str())
                    }) {
                        cx.write_to_clipboard(ClipboardItem::new_string_with_metadata(
                            memo.text, memo.data,
                        ));
                        return Ok(());
                    }
                    let id = move_id();
                    let (text, data) = s.copy(i, r, Some(&id));
                    let data = serde_json::to_string(&data)?;
                    cx.write_to_clipboard(ClipboardItem::new_string_with_metadata(
                        text.clone(),
                        data.clone(),
                    ));
                    s.cut(i, r, id.clone());
                    s.cut = Some(CutMemo {
                        id,
                        sheet: i,
                        range: r,
                        text,
                        data,
                    });
                } else {
                    let (text, data) = s.copy(i, r, None);
                    cx.write_to_clipboard(ClipboardItem::new_string_with_metadata(
                        text,
                        serde_json::to_string(&data)?,
                    ));
                }
            }
            SheetCmd::Paste => {
                if let Some(it) = cx.read_from_clipboard()
                    && let Some(text) = it.text()
                {
                    let data = it.metadata().and_then(|m| serde_json::from_str(m).ok());
                    s.paste(i, r, &text, data);
                }
            }
            SheetCmd::Clear => {
                if let Some(index) = s.chart.take() {
                    s.delete_chart(i, index)
                } else {
                    s.clear(i, r)
                }
            }
            SheetCmd::SelectAll => {
                let g = s.grid(i);
                let (rows, cols) = (g.rows, g.cols);
                // The active cell goes to A1, where typing then goes, as in Excel.
                s.select(i, (rows.saturating_sub(1), cols.saturating_sub(1)), (0, 0))
            }
            SheetCmd::Format(patch) => format(s, *patch),
            SheetCmd::Bold => format(
                s,
                FormatPatch {
                    bold: Some(!info.bold),
                    ..Default::default()
                },
            ),
            SheetCmd::Italic => format(
                s,
                FormatPatch {
                    italic: Some(!info.italic),
                    ..Default::default()
                },
            ),
            SheetCmd::Underline => format(
                s,
                FormatPatch {
                    underline: Some(!info.underline),
                    ..Default::default()
                },
            ),
            SheetCmd::Strike => format(
                s,
                FormatPatch {
                    strike: Some(!info.strike),
                    ..Default::default()
                },
            ),
            SheetCmd::Wrap => format(
                s,
                FormatPatch {
                    wrap: Some(!info.wrap),
                    ..Default::default()
                },
            ),
            SheetCmd::Align(a) => format(
                s,
                FormatPatch {
                    align: Some(a.into()),
                    ..Default::default()
                },
            ),
            SheetCmd::VAlign(a) => format(
                s,
                FormatPatch {
                    valign: Some(a.into()),
                    ..Default::default()
                },
            ),
            SheetCmd::Borders(b) => format(
                s,
                FormatPatch {
                    borders: Some(b.into()),
                    ..Default::default()
                },
            ),
            SheetCmd::NumberFormat(f) => format(
                s,
                FormatPatch {
                    number_format: Some(f),
                    ..Default::default()
                },
            ),
            SheetCmd::Font(f) => format(
                s,
                FormatPatch {
                    font: Some(f),
                    ..Default::default()
                },
            ),
            SheetCmd::Color(paint, hex) => {
                let hex = hex.trim().trim_start_matches('#').to_uppercase();
                if !(hex.is_empty() || hex.len() == 6 && hex.bytes().all(|c| c.is_ascii_hexdigit()))
                {
                    bail!("Enter six hex digits")
                }
                match paint {
                    Paint::Text => format(
                        s,
                        FormatPatch {
                            color: Some(hex),
                            ..Default::default()
                        },
                    ),
                    Paint::Fill => format(
                        s,
                        FormatPatch {
                            fill: Some(hex),
                            ..Default::default()
                        },
                    ),
                    Paint::Series(k) => {
                        if let Some(index) = s.chart {
                            s.set_chart(
                                i,
                                index,
                                &ChartPatch {
                                    color: Some((k, hex)),
                                    ..Default::default()
                                },
                            )
                        }
                    }
                    _ => {
                        if let Some(d) = &mut s.rule {
                            let value = (!hex.is_empty()).then_some(hex.clone());
                            match paint {
                                Paint::RuleFill => d.spec.fill = value,
                                Paint::RuleText => d.spec.color = value,
                                Paint::Scale(k) => {
                                    if let Some(c) = d.spec.colors.get_mut(k) {
                                        *c = hex
                                    }
                                }
                                Paint::Bar => d.spec.colors = vec![hex],
                                _ => {}
                            }
                        }
                    }
                }
            }
            SheetCmd::Merge => s.toggle_merge(i, r),
            SheetCmd::FillDown => {
                // Excel's Ctrl+D: the top row of the selection down through the rest.
                if r.end.row > r.start.row {
                    let mut source = r;
                    source.end.row = r.start.row;
                    s.autofill(i, source, r);
                }
            }
            SheetCmd::InsertRows(above) => {
                s.shift_rows(i, if above { r.start.row } else { r.end.row + 1 }, 1)
            }
            SheetCmd::InsertCols(left) => {
                s.shift_cols(i, if left { r.start.col } else { r.end.col + 1 }, 1)
            }
            SheetCmd::DeleteRows => {
                s.shift_rows(i, r.start.row, -((r.end.row - r.start.row + 1) as i64))
            }
            SheetCmd::DeleteCols => {
                s.shift_cols(i, r.start.col, -((r.end.col - r.start.col + 1) as i64))
            }
            SheetCmd::FitColumns => s.fit_columns(&mut Host(w.text_system().clone()), i),
            SheetCmd::Sort(descending) => {
                // A single cell sorts its block, as Excel does.
                let range = if r.start == r.end {
                    s.sort_range(i, r.start)
                } else {
                    r
                };
                if !s.sort(i, range, sel.focus.1, descending) {
                    bail!("Unmerge the cells to sort them.")
                }
            }
            SheetCmd::FilterToValue => {
                let at = s.focus();
                let range = s.filter_region(i, at);
                if at.row == range.start.row {
                    bail!("Pick a cell under the headers to filter by it.")
                }
                let keep = s.cell_info(i, at).display;
                s.filter(i, range, at.col, Some(&keep))
            }
            SheetCmd::ShowAllRows => {
                if let Some(range) = s.active_filter(i, s.focus()) {
                    s.filter(i, range, range.start.col, None)
                }
            }
            SheetCmd::Freeze(rows, cols) => {
                s.freeze(i, rows, cols);
                // Start the scrolled part right after the frozen lines.
                *offset = (0., 0.);
                reveal(s, sel.focus, *zoom, offset, viewport);
            }
            SheetCmd::AddSheet => {
                if !s.csv() {
                    s.add_sheet()
                }
            }
            SheetCmd::OpenSheet(j) => {
                if j < s.sheets().len() {
                    let pointing = s.edit.as_ref().is_some_and(|e| {
                        let text = e.input.read(cx).value();
                        e.pointer.is_some()
                            || formula::can_point_at(&text, e.input.read(cx).cursor())
                    });
                    if s.edit.is_some() && !pointing {
                        // Leave the cell on its own sheet before switching.
                        let _ = s;
                        self.sheet_flush(w, cx);
                        if let Some((s, _, offset)) = self.sheet_tab().and_then(parts) {
                            s.select(j, (0, 0), (0, 0));
                            *offset = (0., 0.);
                        }
                        return Ok(());
                    }
                    s.select(j, (0, 0), (0, 0));
                    *offset = (0., 0.);
                    if let Some(e) = &mut s.edit {
                        // The cell's own editor stays on its sheet; the formula bar carries on here.
                        e.in_bar = true;
                        let focus = e.input.focus_handle(cx);
                        focus.focus(w, cx);
                    }
                }
            }
            // The engine keeps the last shown sheet.
            SheetCmd::DeleteSheet(j) => s.delete_sheet(j),
            SheetCmd::MoveSheet(from, to) => {
                if from < s.sheets().len() && to < s.sheets().len() && from != to {
                    s.move_sheet(from, to)
                }
            }
            SheetCmd::InsertChart(kind) => {
                if s.csv() {
                    bail!("CSV files hold only cells. Save as an Excel workbook to add charts.")
                }
                match s.add_chart(i, r, kind) {
                    None => s.note = Some((
                        Note::Chart,
                        "Select cells with numbers to chart, with their labels if they have any."
                            .into(),
                    )),
                    Some(index) => {
                        s.note = None;
                        s.chart = Some(index);
                    }
                }
            }
            SheetCmd::SetChart(patch) => {
                if let Some(index) = s.chart {
                    s.set_chart(i, index, &patch)
                }
            }
            SheetCmd::DeleteChart => {
                if let Some(index) = s.chart.take() {
                    s.delete_chart(i, index)
                }
            }
            SheetCmd::MakeTable => {
                if s.csv() {
                    bail!("CSV files hold only cells. Save as an Excel workbook to make a table.")
                }
                s.note = s.create_table(i, r).err().map(|e| (Note::Table, e));
            }
            SheetCmd::ToggleBlock(name) => match name {
                "conditional" => s.open.conditional = !s.open.conditional,
                "validation" => s.open.validation = !s.open.validation,
                "sheet" => s.open.sheet = !s.open.sheet,
                _ => s.open.file = !s.open.file,
            },
            SheetCmd::NewRule => {
                s.note = None;
                s.fields.clear();
                s.rule = Some(RuleDraft {
                    id: None,
                    original: None,
                    spec: new_rule(a1_range(r)),
                })
            }
            SheetCmd::EditRule(id) => {
                s.note = None;
                s.fields.clear();
                if let Some(rule) = s.conditional_rules(i).into_iter().find(|x| x.id == id) {
                    s.rule = Some(RuleDraft {
                        id: Some(id),
                        spec: rule.spec.clone(),
                        original: Some(rule),
                    })
                }
            }
            SheetCmd::DeleteRule(id) => {
                s.rule = None;
                s.note = s.delete_conditional(i, &id).err().map(|e| (Note::Rules, e));
            }
            SheetCmd::RuleChoice(value) => {
                if let Some(d) = &mut s.rule
                    && let Some(&(_, _, kind, op)) = RULES.iter().find(|c| c.0 == value)
                {
                    let spec = &mut d.spec;
                    spec.colors = match kind {
                        "colorScale" if spec.colors.len() >= 2 => spec.colors.clone(),
                        "colorScale" => vec!["F8696B".into(), "FFEB84".into(), "63BE7B".into()],
                        "dataBar" => vec![
                            spec.colors
                                .first()
                                .cloned()
                                .unwrap_or_else(|| "638EC6".into()),
                        ],
                        _ => vec![],
                    };
                    if !matches!(kind, "colorScale" | "dataBar")
                        && spec.fill.is_none()
                        && spec.color.is_none()
                        && !spec.bold
                    {
                        spec.fill = Some("FFC7CE".into());
                        spec.color = Some("9C0006".into());
                    }
                    spec.kind = kind.into();
                    if !op.is_empty() {
                        spec.operator = op.into()
                    }
                    spec.bottom = value == "bottom";
                    spec.below = value == "below";
                    if spec.rank == 0 {
                        spec.rank = 10
                    }
                }
            }
            SheetCmd::RuleToggle(what) => {
                if let Some(d) = &mut s.rule {
                    let spec = &mut d.spec;
                    match what {
                        "bold" => spec.bold = !spec.bold,
                        "percent" => spec.percent = true,
                        "items" => spec.percent = false,
                        "two" => {
                            if let (Some(a), Some(b)) = (spec.colors.first(), spec.colors.last()) {
                                spec.colors = vec![a.clone(), b.clone()]
                            }
                        }
                        _ => {
                            if let (Some(a), Some(b)) = (spec.colors.first(), spec.colors.last()) {
                                spec.colors = vec![a.clone(), "FFEB84".into(), b.clone()]
                            }
                        }
                    }
                }
            }
            SheetCmd::CancelRule => {
                s.rule = None;
                s.note = None;
            }
            SheetCmd::SaveRule => {
                if let Some(d) = s.rule.clone() {
                    // A rule is found by its place in the sheet. If someone else changed
                    // the rules since, that place can hold another one.
                    let now = d
                        .id
                        .as_ref()
                        .and_then(|id| s.conditional_rules(i).into_iter().find(|x| &x.id == id));
                    if d.original.is_some() && now != d.original {
                        s.rule = None;
                        s.note = Some((
                            Note::Rules,
                            "That rule changed meanwhile. Open it again to edit it.".into(),
                        ));
                    } else {
                        s.note = s
                            .set_conditional(i, d.id.as_deref(), &d.spec)
                            .err()
                            .map(|e| (Note::Rules, e));
                        if s.note.is_none() {
                            s.rule = None;
                            s.fields.clear();
                        }
                    }
                }
            }
            SheetCmd::ValidationKind(kind) => {
                if let Some(d) = &mut s.validation {
                    if d.spec.kind == "any" {
                        d.spec.show_error = true
                    }
                    d.spec.kind = kind.into()
                }
            }
            SheetCmd::ValidationOperator(op) => {
                if let Some(d) = &mut s.validation {
                    d.spec.operator = op.into()
                }
            }
            SheetCmd::ValidationToggle(what) => {
                if let Some(d) = &mut s.validation {
                    match what {
                        "dropdown" => d.spec.dropdown = !d.spec.dropdown,
                        _ => d.spec.allow_blank = !d.spec.allow_blank,
                    }
                }
            }
            SheetCmd::ValidationStyle(style) => {
                if let Some(d) = &mut s.validation {
                    d.spec.error_style = style.into();
                    d.spec.show_error = true;
                }
            }
            SheetCmd::ApplyValidation => {
                if let Some(d) = s.validation.clone() {
                    s.note = s
                        .set_validation(i, r, &d.spec)
                        .err()
                        .map(|e| (Note::Validation, e));
                    if s.note.is_none() {
                        s.validation = None;
                        s.fields.clear();
                    }
                }
            }
            SheetCmd::ClearValidation => {
                s.note = s
                    .clear_validation(i, r)
                    .err()
                    .map(|e| (Note::Validation, e));
                s.validation = None;
                s.fields.clear();
            }
            SheetCmd::Zoom(z) => {
                let now = *zoom;
                n_zoom(zoom, z, now);
                n.fit = false;
            }
            SheetCmd::GoToCircular => {
                let c = s
                    .circular()
                    .iter()
                    .find(|c| c.0 == i)
                    .or(s.circular().first())
                    .copied();
                if let Some((sheet, at)) = c {
                    s.select(sheet, (at.row, at.col), (at.row, at.col));
                    reveal(s, (at.row, at.col), *zoom, offset, viewport);
                }
            }
            SheetCmd::CheckLayout => s.checks = Some(check(s)),
            SheetCmd::ShowProblem(k) => {
                if let Some(p) = s.checks.as_ref().and_then(|c| c.get(k)).cloned() {
                    s.chart = None;
                    s.select(p.sheet, (p.row, p.col), (p.row, p.col));
                    reveal(s, (p.row, p.col), *zoom, offset, viewport);
                }
            }
            SheetCmd::FixProblem(k) => {
                // Checked again first: the document may have changed since the list was made.
                let now = check(s);
                let listed = s.checks.clone().unwrap_or_default();
                if now != listed {
                    s.checks = Some(now);
                } else if let Some(p) = listed.get(k).filter(|p| p.fix) {
                    let at = CellRef::new(p.row, p.col);
                    let cell = Range { start: at, end: at };
                    // A cell formatted as text keeps what is typed as text.
                    if s.cell_info(p.sheet, at).number_format == "@" {
                        s.view.format(
                            p.sheet,
                            cell,
                            &FormatPatch {
                                number_format: Some("General".into()),
                                ..Default::default()
                            },
                        );
                    }
                    s.set_input(p.sheet, at, &p.value);
                    s.checks = Some(check(s));
                }
            }
            SheetCmd::CellMenu(at) => s.menu = Some(cell_menu(s, at)),
            SheetCmd::SheetMenu(j, at) => {
                // Moves go past hidden sheets, which the list doesn't show.
                let shown = |k: &usize| !s.sheets()[*k].hidden;
                let up = (0..j).rev().find(shown);
                let down = (j + 1..s.sheets().len()).find(shown);
                let mut items = vec![Entry::item("Rename\u{2026}", SheetCmd::StartRename(j))];
                if let Some(to) = up {
                    items.push(Entry::item("Move up", SheetCmd::MoveSheet(j, to)))
                }
                if let Some(to) = down {
                    items.push(Entry::item("Move down", SheetCmd::MoveSheet(j, to)))
                }
                items.push(Entry::Sep);
                items.push(Entry::danger(
                    "Delete sheet",
                    SheetCmd::DeleteSheet(j),
                    up.is_none() && down.is_none(),
                ));
                s.menu = Some(Menu {
                    at,
                    items,
                    hex: None,
                })
            }
            SheetCmd::ChartKinds(at) => {
                s.menu = Some(Menu {
                    at,
                    hex: None,
                    items: CHART_KINDS
                        .iter()
                        .map(|(k, label, _)| {
                            Entry::item(format!("{label} chart"), SheetCmd::InsertChart(*k))
                        })
                        .collect(),
                })
            }
            SheetCmd::ChartMenu(index, at) => {
                s.chart = Some(index);
                s.menu = Some(Menu {
                    at,
                    hex: None,
                    items: vec![Entry::danger("Delete chart", SheetCmd::DeleteChart, false)],
                })
            }
            SheetCmd::Pick(pick, at) => {
                let mut menu = pick_menu(s, pick, at);
                if let Pick::Color(paint) = pick {
                    menu.hex = Some(paint);
                    let current = current_color(s, paint);
                    s.fields.retain(|f| f.id != Field::Hex);
                    s.menu = Some(menu);
                    // The box for another color, keyed so each menu starts afresh.
                    self.sheet_input(
                        Field::Hex,
                        format!("{paint:?}{at:?}"),
                        current,
                        "RRGGBB",
                        w,
                        cx,
                    );
                    return Ok(());
                }
                s.menu = Some(menu)
            }
            SheetCmd::CloseMenu => s.menu = None,
            _ => {}
        }
        Ok(())
    }

    /// The saved versions in which the selected cells read differently, newest first,
    /// as main's part history lists them; or, with `restore`, those cells put back as
    /// they were in that version, as one change.
    fn sheet_history(
        &mut self,
        at: Option<gpui::Point<Pixels>>,
        restore: Option<String>,
    ) -> Result<()> {
        // Reading each version costs a file read and a parse, so look this far back.
        const LOOK_BACK: usize = 50;
        let Some(path) = self.tabs.get(self.active).and_then(File::path).cloned() else {
            bail!("Save the workbook first")
        };
        let root =
            crate::storage::history_dir().ok_or_else(|| anyhow::anyhow!("No profile directory"))?;
        let key = path.to_string_lossy().into_owned();
        let name = self.tabs[self.active].name().to_owned();
        let Some(s) = self.sheet_mut() else {
            return Ok(());
        };
        let sel = s.selection();
        let range = sel.range();
        let sheet = s.sheets()[sel.sheet].name.clone();
        if let Some(id) = restore {
            let bytes = writan_history::read(&root, key, id).map_err(anyhow::Error::msg)?;
            return match s.restore_range(&bytes, &name, &sheet, range) {
                Ok(_) => Ok(()),
                // Main's words.
                Err(RestoreError::NotInVersion) => {
                    bail!("That version hasn\u{2019}t got this range.")
                }
                Err(RestoreError::NotInDocument) => {
                    bail!("This range isn\u{2019}t in the document any more.")
                }
            };
        }
        let versions = writan_history::list(&root, key.clone()).map_err(anyhow::Error::msg)?;
        let mut last = s.range_hash(&sheet, range);
        let mut items = vec![];
        let now = local_now();
        for v in versions.iter().take(LOOK_BACK) {
            let Ok(bytes) = writan_history::read(&root, key.clone(), v.id.clone()) else {
                continue;
            };
            let Some((state, first)) =
                office_sheets::view::history::range_version(&bytes, &name, &sheet, range, 3)?
            else {
                continue;
            };
            if Some(state) == last {
                continue;
            }
            last = Some(state);
            let shown = if first.is_empty() {
                "Empty".to_owned()
            } else {
                first.join(", ")
            };
            let mut preview: String = shown.chars().take(24).collect();
            if preview.len() < shown.len() {
                preview.push('\u{2026}');
            }
            items.push(Entry::item(
                format!("{} \u{b7} {preview}", saved_when(v.time, now)),
                SheetCmd::RestoreRange(v.id.clone()),
            ));
        }
        if items.is_empty() {
            items.push(Entry::Item {
                label: format!("No earlier versions of {}", a1_range(range)).into(),
                cmd: SheetCmd::CloseMenu,
                danger: false,
                disabled: true,
                on: false,
            });
        }
        s.menu = Some(Menu {
            at: at.unwrap_or_default(),
            items,
            hex: None,
        });
        Ok(())
    }

    /// After any change: keep the selected chart valid and warn about a new circular reference.
    pub(crate) fn sheet_after_change(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.sheet_mut() else {
            return;
        };
        let sheet = s.selection().sheet;
        if s.chart.is_some_and(|c| c >= s.sheets()[sheet].charts.len()) {
            s.chart = None
        }
        if s.checks.is_some() {
            s.checks = Some(check(s));
        }
        let now: Vec<(String, CellRef)> = s
            .circular()
            .iter()
            .map(|(i, at)| (s.sheets()[*i].name.clone(), *at))
            .collect();
        let seen = s.circular.take().unwrap_or_default();
        let fresh = s
            .circular()
            .iter()
            .zip(&now)
            .find(|(_, named)| !seen.contains(named))
            .map(|(c, _)| *c);
        s.circular = Some(now);
        if let Some((sheet, at)) = fresh {
            let name = circular_name(s, sheet, at);
            let message = format!(
                "A formula refers to its own cell, directly or through other formulas ({name}), so it can\u{2019}t be worked out. It shows 0 until you change or remove it."
            );
            // Windows closes a native dialog whose answer nobody waits for, so wait.
            let answer = w.prompt(
                PromptLevel::Warning,
                "Circular reference",
                Some(&message),
                &[gpui::PromptButton::ok("OK")],
                cx,
            );
            cx.background_spawn(async move {
                answer.await.ok();
            })
            .detach();
        }
    }

    /// Starts typing into the focused cell: with `text` replacing what is there,
    /// or with what is there when none.
    pub fn sheet_begin(
        &mut self,
        text: Option<String>,
        in_bar: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Some(s) = self.sheet_mut() else {
            return Ok(());
        };
        if s.edit.is_some() {
            return Ok(());
        }
        s.chart = None;
        let sel = s.selection();
        let at = s.focus();
        let original = s.cell_info(sel.sheet, at).input;
        let value = text.unwrap_or_else(|| original.clone());
        let input = cx.new(|cx| {
            TextareaState::new(w, cx)
                .auto_grow(1, 12)
                .submit_on_enter(true)
                .default_value(value.clone())
        });
        let end = value.len();
        input.update(cx, |s, cx| s.set_selected_range(end..end, cx));
        let changes = cx.subscribe_in(&input, w, |a, _, e: &InputEvent, _, cx| {
            if matches!(e, InputEvent::Change)
                && let Some(edit) = a.sheet_mut().and_then(|s| s.edit.as_mut())
            {
                // Typing moves on from the reference last clicked in, and shows suggestions again.
                let caret = edit.input.read(cx).cursor();
                if edit.pointer.is_some_and(|p| p.end != caret) {
                    edit.pointer = None
                }
                edit.dismissed = None;
                edit.pick = 0;
                edit.moved = false;
                cx.notify()
            }
        });
        input.focus_handle(cx).focus(w, cx);
        if let Some(s) = self.sheet_mut() {
            s.edit = Some(CellEdit {
                sheet: sel.sheet,
                at,
                original,
                input,
                in_bar,
                pointer: None,
                pick: 0,
                moved: false,
                dismissed: None,
                _changes: changes,
            });
        }
        let size = self.bounds.size;
        if let Some(n) = self.sheet_tab() {
            n.reveal_cell(size)
        }
        cx.notify();
        Ok(())
    }

    /// Puts what was typed into its cell, without asking about validation.
    /// A value the cell's validation stops is dropped, as in main.
    pub fn sheet_flush(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.sheet_mut() else {
            return;
        };
        let Some(edit) = s.edit.take() else {
            return;
        };
        let text = edit.input.read(cx).value().to_string();
        if edit.sheet != s.selection().sheet {
            s.select(
                edit.sheet,
                (edit.at.row, edit.at.col),
                (edit.at.row, edit.at.col),
            );
        }
        if text != edit.original
            && s.refusal(edit.sheet, edit.at, &text)
                .is_none_or(|r| r.style != "stop")
        {
            s.set_input(edit.sheet, edit.at, &text)
        }
        self.focus.focus(w, cx);
    }

    /// Stops typing without changing the cell.
    pub fn sheet_cancel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = self.sheet_mut()
            && let Some(edit) = s.edit.take()
            && edit.sheet != s.selection().sheet
        {
            s.select(
                edit.sheet,
                (edit.at.row, edit.at.col),
                (edit.at.row, edit.at.col),
            );
        }
        self.focus.focus(w, cx);
        self.redraw(w, cx)
    }

    /// Commits what was typed, then moves as Enter or Tab asks.
    pub fn sheet_commit(&mut self, mv: Move, fill: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.sheet_mut() else {
            return;
        };
        let Some(edit) = s.edit.take() else {
            return;
        };
        let text = edit.input.read(cx).value().to_string();
        let (sheet, at) = (edit.sheet, edit.at);
        if sheet != s.selection().sheet {
            s.select(sheet, (at.row, at.col), (at.row, at.col));
        }
        self.focus.focus(w, cx);
        if fill {
            // Ctrl+Enter: the same entry in every selected cell, as in Excel.
            let Some(s) = self.sheet_mut() else {
                return;
            };
            let range = s.selection().range();
            s.fill_input(sheet, range, at, &text);
            self.sheet_after_change(w, cx);
            self.redraw(w, cx);
            return;
        }
        if text == edit.original {
            self.sheet_step(mv, w, cx);
            return;
        }
        let _ = self.sheet_put(sheet, at, text, mv, w, cx);
    }

    /// Puts a value into a cell, asking first as its validation says.
    fn sheet_put(
        &mut self,
        sheet: usize,
        at: CellRef,
        text: String,
        mv: Move,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Some(s) = self.sheet_mut() else {
            return Ok(());
        };
        let Some(refusal) = s.refusal(sheet, at, &text) else {
            s.set_input(sheet, at, &text);
            self.sheet_step(mv, w, cx);
            self.sheet_after_change(w, cx);
            return Ok(());
        };
        // As Excel does: Stop refuses the value, Warning asks, Information tells and takes it.
        let message = refusal.message.clone().unwrap_or_else(|| {
            "This value doesn\u{2019}t match the data validation rules for this cell.".into()
        });
        let stop = refusal.style == "stop";
        let title = refusal.title.clone().unwrap_or_else(|| {
            if stop {
                "Value not allowed"
            } else {
                "Check this value"
            }
            .into()
        });
        // "No" and "Cancel" are what Escape answers, as main's cancel values.
        let (level, message, answers) = match refusal.style.as_str() {
            "stop" => (
                PromptLevel::Critical,
                message,
                vec![gpui::PromptButton::ok("OK")],
            ),
            "warning" => (
                PromptLevel::Warning,
                format!("{message}\n\nContinue?"),
                vec![
                    gpui::PromptButton::ok("Yes"),
                    gpui::PromptButton::cancel("No"),
                ],
            ),
            _ => (
                PromptLevel::Info,
                message,
                vec![
                    gpui::PromptButton::ok("OK"),
                    gpui::PromptButton::cancel("Cancel"),
                ],
            ),
        };
        let answer = w.prompt(level, &title, Some(&message), &answers, cx);
        self.busy = true;
        cx.spawn_in(w, async move |this, cx| {
            let yes = answer.await == Ok(0) && !stop;
            let _ = this.update_in(cx, |a, w, cx| {
                a.busy = false;
                if yes && let Some(s) = a.sheet_mut() {
                    s.set_input(sheet, at, &text);
                    a.sheet_step(mv, w, cx);
                    a.sheet_after_change(w, cx);
                }
                a.redraw(w, cx)
            });
        })
        .detach();
        Ok(())
    }

    /// Moves the focused cell as Enter and Tab do, one cell, as in main.
    pub fn sheet_step(&mut self, mv: Move, w: &mut Window, cx: &mut Context<Self>) {
        let viewport = self.bounds.size;
        let Some((s, zoom, offset)) = self.sheet_tab().and_then(parts) else {
            return;
        };
        let sel = s.selection();
        let g = s.grid(sel.sheet);
        let (rows, cols) = (g.rows, g.cols);
        let (row, col) = sel.focus;
        let next = match mv {
            Move::Down => ((row + 1).min(rows.saturating_sub(1)), col),
            Move::Up => (row.saturating_sub(1), col),
            Move::Right => (row, (col + 1).min(cols.saturating_sub(1))),
            Move::Left => (row, col.saturating_sub(1)),
            Move::None => (row, col),
        };
        s.select(sel.sheet, next, next);
        reveal(s, next, *zoom, offset, viewport);
        self.redraw(w, cx);
    }

    /// Accepts suggestion `i`: the function's name and its bracket replace what was typed.
    fn sheet_accept(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        let Some(edit) = self.sheet_mut().and_then(|s| s.edit.as_mut()) else {
            return Ok(());
        };
        let state = edit.input.read(cx);
        let text = state.value().to_string();
        let caret = state.cursor();
        let list = formula::suggestions(&text, caret, edit.dismissed);
        let Some(f) = list.get(i.min(list.len().saturating_sub(1))) else {
            return Ok(());
        };
        let start = formula::name_at(&text, caret).map_or(caret, |(s, _)| s);
        let insert = if f.args.is_empty() {
            format!("{}()", f.name)
        } else {
            format!("{}(", f.name)
        };
        let next = format!("{}{insert}{}", &text[..start], &text[caret..]);
        let at = start + insert.len();
        edit.pointer = None;
        let input = edit.input.clone();
        input.update(cx, |s, cx| {
            s.set_value(next, w, cx);
            s.set_selected_range(at..at, cx);
        });
        input.focus_handle(cx).focus(w, cx);
        Ok(())
    }

    /// Keys while the cell editor has focus. True when handled here.
    pub fn sheet_editor_key(
        &mut self,
        k: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.sheet_editing(w, cx) {
            return false;
        }
        let key = k.key.as_str();
        let m = k.modifiers;
        let primary = m.platform || m.control;
        // Save and the like flush the cell first; other shortcuts belong to the text box.
        if primary && matches!(key, "s" | "w" | "o" | "n" | "t" | "k" | "f" | "h") {
            self.sheet_flush(w, cx);
            return false;
        }
        let Some(edit) = self.sheet_ref().and_then(|s| s.edit.as_ref()) else {
            return false;
        };
        let state = edit.input.read(cx);
        let text = state.value().to_string();
        let caret = state.cursor();
        let list = formula::suggestions(&text, caret, edit.dismissed);
        let (pick, moved) = (edit.pick, edit.moved);
        if !list.is_empty() {
            let n = list.len();
            match key {
                "down" | "up" if !primary => {
                    if let Some(e) = self.sheet_mut().and_then(|s| s.edit.as_mut()) {
                        e.pick = if key == "down" {
                            (pick + 1) % n
                        } else {
                            (pick + n - 1) % n
                        };
                        e.moved = true;
                    }
                    cx.stop_propagation();
                    self.redraw(w, cx);
                    return true;
                }
                "tab" if !m.shift => {
                    let _ = self.sheet_accept(pick, w, cx);
                    cx.stop_propagation();
                    return true;
                }
                "enter" if moved && !m.alt && !primary => {
                    let _ = self.sheet_accept(pick, w, cx);
                    cx.stop_propagation();
                    return true;
                }
                "escape" => {
                    let start = formula::name_at(&text, caret).map_or(1, |(s, _)| s);
                    if let Some(e) = self.sheet_mut().and_then(|s| s.edit.as_mut()) {
                        e.dismissed = Some(start)
                    }
                    cx.stop_propagation();
                    self.redraw(w, cx);
                    return true;
                }
                _ => {}
            }
        }
        let newline =
            key == "enter" && (m.alt || (cfg!(target_os = "macos") && m.control && !m.platform));
        match key {
            _ if newline => {
                let input = edit.input.clone();
                input.update(cx, |s, cx| s.insert("\n", w, cx));
            }
            "enter" if primary => self.sheet_commit(Move::None, true, w, cx),
            "enter" => self.sheet_commit(if m.shift { Move::Up } else { Move::Down }, false, w, cx),
            "tab" => {
                self.sheet_commit(if m.shift { Move::Left } else { Move::Right }, false, w, cx)
            }
            "escape" => self.sheet_cancel(w, cx),
            _ => return false,
        }
        cx.stop_propagation();
        true
    }

    /// Keys on the grid, while no cell is being typed into.
    pub fn sheet_key(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        let viewport = self.bounds.size;
        let key = k.key.as_str();
        let m = k.modifiers;
        // Ctrl on Windows and Linux, Cmd on a Mac, as in main.
        let primary = if cfg!(target_os = "macos") {
            m.platform
        } else {
            m.control
        };
        // A cell left half typed when focus went elsewhere is put in first, so the
        // key acts on the grid and typing starts afresh.
        if self.sheet_ref().is_some_and(|s| s.edit.is_some()) {
            self.sheet_flush(w, cx);
        }
        let Some((s, zoom, offset)) = self.sheet_tab().and_then(parts) else {
            return;
        };
        if key == "escape" {
            if s.menu.take().is_some() || s.rule.take().is_some() {
            } else if let Some(Drag::Fill { .. }) = s.drag {
                s.drag = None
            } else {
                s.chart = None
            }
            cx.stop_propagation();
            return self.redraw(w, cx);
        }
        if matches!(s.drag, Some(Drag::Fill { .. })) {
            cx.stop_propagation();
            return;
        }
        // A selected chart: arrows nudge it, Delete removes it.
        if let Some(index) = s.chart {
            let sheet = s.selection().sheet;
            let nudge = if m.shift { 10. } else { 1. };
            let (dx, dy) = match key {
                "left" => (-nudge, 0.),
                "right" => (nudge, 0.),
                "up" => (0., -nudge),
                "down" => (0., nudge),
                "delete" | "backspace" => {
                    s.chart = None;
                    s.delete_chart(sheet, index);
                    cx.stop_propagation();
                    return self.redraw(w, cx);
                }
                _ => (f64::NAN, 0.),
            };
            if !dx.is_nan() && !primary {
                if let Some(c) = s.sheets()[sheet].charts.get(index) {
                    let anchor = c.anchor;
                    let (x, y, cw, ch) = s.grid(sheet).chart_rect(&anchor);
                    s.move_chart(sheet, index, (x + dx).max(0.), (y + dy).max(0.), cw, ch);
                }
                cx.stop_propagation();
                return self.redraw(w, cx);
            }
            if !primary {
                s.chart = None;
            }
        }
        let sel = s.selection();
        let g = s.grid(sel.sheet);
        let (rows, cols) = (g.rows, g.cols);
        let (view_w, view_h) = (
            (f32::from(viewport.width) as f64 - HEAD_W) / *zoom,
            (f32::from(viewport.height) as f64 - HEAD_H) / *zoom,
        );
        let (r, c) = sel.focus;
        let clamp =
            |(r, c): (u32, u32)| (r.min(rows.saturating_sub(1)), c.min(cols.saturating_sub(1)));
        let target = match key {
            "left" | "right" | "up" | "down" if primary => {
                let (dr, dc) = match key {
                    "left" => (0, -1),
                    "right" => (0, 1),
                    "up" => (-1, 0),
                    _ => (1, 0),
                };
                Some(s.jump((r, c), dr, dc))
            }
            "left" => Some((r, c.saturating_sub(1))),
            "right" => Some((r, c + 1)),
            "up" => Some((r.saturating_sub(1), c)),
            "down" => Some((r + 1, c)),
            "pageup" | "pagedown" if primary => {
                // Ctrl+Page Up and Page Down open the sheet before or after, as in Excel.
                let shown: Vec<usize> = (0..s.sheets().len())
                    .filter(|&j| !s.sheets()[j].hidden)
                    .collect();
                let at = shown.iter().position(|&j| j == sel.sheet).unwrap_or(0);
                let to = if key == "pagedown" {
                    shown.get(at + 1)
                } else {
                    at.checked_sub(1).and_then(|i| shown.get(i))
                };
                cx.stop_propagation();
                if let Some(&j) = to {
                    self.sheet_cmd(SheetCmd::OpenSheet(j), w, cx)
                }
                return;
            }
            // Frozen lines stay; the page is what scrolls below or beside them.
            "pageup" | "pagedown" if m.alt => {
                let g = s.grid(sel.sheet);
                let fx = Pane::new(g, *zoom, *offset).frozen.0;
                let (col, x) = page(
                    cols,
                    |i| g.x(i),
                    offset.0 + fx,
                    view_w - fx,
                    c,
                    key == "pagedown",
                );
                offset.0 = (x - fx).max(0.);
                Some((r, col))
            }
            "pageup" | "pagedown" => {
                let g = s.grid(sel.sheet);
                let fy = Pane::new(g, *zoom, *offset).frozen.1;
                let (row, y) = page(
                    rows,
                    |i| g.y(i),
                    offset.1 + fy,
                    view_h - fy,
                    r,
                    key == "pagedown",
                );
                offset.1 = (y - fy).max(0.);
                Some((row, c))
            }
            // With frozen panes, Excel's Home keys stop at the first line that scrolls.
            "home" if primary => {
                let (fr, fc) = s.grid(sel.sheet).frozen;
                Some((fr, fc))
            }
            "home" => {
                let fc = s.grid(sel.sheet).frozen.1;
                Some((r, if c > fc { fc } else { 0 }))
            }
            "end" if primary => {
                let (cr, cc) = s.grid(sel.sheet).content;
                Some((cr.saturating_sub(1), cc.saturating_sub(1)))
            }
            " " if primary && !m.shift => {
                // Excel's Ctrl+Space and Shift+Space pick whole columns and rows.
                let rg = sel.range();
                s.select(
                    sel.sheet,
                    (rows.saturating_sub(1), rg.start.col),
                    (0, rg.end.col),
                );
                cx.stop_propagation();
                return self.redraw(w, cx);
            }
            " " if m.shift && !primary => {
                let rg = sel.range();
                s.select(
                    sel.sheet,
                    (rg.start.row, cols.saturating_sub(1)),
                    (rg.end.row, 0),
                );
                cx.stop_propagation();
                return self.redraw(w, cx);
            }
            _ => None,
        };
        if let Some(next) = target {
            let next = clamp(next);
            s.select(sel.sheet, if m.shift { sel.anchor } else { next }, next);
            reveal(s, next, *zoom, offset, viewport);
            cx.stop_propagation();
            return self.text_input_changed(w, cx);
        }
        let cmd = match key {
            "enter" if !primary && !m.alt => {
                return self.sheet_step_key(if m.shift { Move::Up } else { Move::Down }, w, cx);
            }
            "tab" if !primary => {
                return self.sheet_step_key(if m.shift { Move::Left } else { Move::Right }, w, cx);
            }
            "delete" | "backspace" => SheetCmd::Clear,
            "f2" => SheetCmd::Edit,
            "a" if primary => SheetCmd::SelectAll,
            "z" if primary && m.shift => SheetCmd::Redo,
            "z" if primary => SheetCmd::Undo,
            "y" if primary && !cfg!(target_os = "macos") => SheetCmd::Redo,
            "b" if primary => SheetCmd::Bold,
            "i" if primary => SheetCmd::Italic,
            "u" if primary => SheetCmd::Underline,
            "c" if primary => SheetCmd::Copy,
            "x" if primary => SheetCmd::Cut,
            "v" if primary => SheetCmd::Paste,
            "d" if primary => SheetCmd::FillDown,
            "5" if primary => SheetCmd::Strike,
            _ => {
                // With the grid's text input drawn, the platform hands it the text next,
                // composed by any dead key or input method. Before that, start here.
                let ime = self.sheet_ref().is_some_and(|s| s.ime.is_some());
                if !ime
                    && !primary
                    && !m.alt
                    && let Some(t) = k
                        .key_char
                        .as_ref()
                        .filter(|t| !t.chars().any(char::is_control))
                {
                    let _ = self.sheet_begin(Some(t.clone()), false, w, cx);
                    cx.stop_propagation();
                }
                return;
            }
        };
        cx.stop_propagation();
        self.sheet_cmd(cmd, w, cx)
    }

    /// Tab on the grid moves the cell; anywhere else in the window it moves focus.
    pub fn sheet_grid_tab(&mut self, back: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.focus.is_focused(w) || self.sheet_ref().is_none() {
            return if back {
                w.focus_prev(cx)
            } else {
                w.focus_next(cx)
            };
        }
        let k = Keystroke {
            modifiers: Modifiers {
                shift: back,
                ..Default::default()
            },
            key: "tab".into(),
            key_char: None,
        };
        self.sheet_key(&k, w, cx)
    }

    fn sheet_step_key(&mut self, mv: Move, w: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        self.sheet_step(mv, w, cx)
    }

    /// Puts a reference into the formula being typed: `Replace` the one last put in,
    /// `Extend` it from its first cell (Shift-click), or `Add` another after a comma.
    pub fn sheet_point(
        &mut self,
        from: (u32, u32),
        to: (u32, u32),
        how: Point3,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> (u32, u32) {
        let Some(s) = self.sheet_mut() else {
            return from;
        };
        let here = s.selection().sheet;
        let name = s.sheets()[here].name.clone();
        let Some(edit) = s.edit.as_mut() else {
            return from;
        };
        let state = edit.input.read(cx);
        let mut text = state.value().to_string();
        let caret = state.cursor();
        let last = edit.pointer;
        let from = match (how, last) {
            (Point3::Extend, Some(p)) if p.sheet == here => p.anchor,
            _ => from,
        };
        let mut reference = formula::a1(from, to);
        if here != edit.sheet {
            reference = format!("{}!{reference}", formula::quote_sheet(&name));
        }
        let (start, at) = match (how, last) {
            (Point3::Add, Some(p)) => {
                text.insert(p.end, ',');
                (p.end + 1, p.end + 1)
            }
            (_, Some(p)) => (p.start, p.end),
            (_, None) => (caret, caret),
        };
        edit.pointer = Some(Pointer {
            start,
            end: start + reference.len(),
            anchor: from,
            sheet: here,
        });
        let next = format!("{}{reference}{}", &text[..start], &text[at..]);
        let end = start + reference.len();
        let input = edit.input.clone();
        if next != state_text(&input, cx) {
            input.update(cx, |s, cx| {
                s.set_value(next, w, cx);
                s.set_selected_range(end..end, cx);
            });
            // set_value does not report a change; keep the pointer it just set.
        }
        input.focus_handle(cx).focus(w, cx);
        from
    }

    /// Whether a click on a cell now puts its reference into the formula.
    pub fn sheet_can_point(&self, cx: &App) -> bool {
        let Some(edit) = self.sheet_ref().and_then(|s| s.edit.as_ref()) else {
            return false;
        };
        let state = edit.input.read(cx);
        let text = state.value();
        if !text.starts_with('=') {
            return false;
        }
        edit.pointer.is_some() || formula::can_point_at(&text, state.cursor())
    }

    /// An inspector text box committed.
    pub fn sheet_field(
        &mut self,
        id: Field,
        value: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(s) = self.sheet_mut() else {
            return;
        };
        let i = s.selection().sheet;
        let set = |d: &mut Option<RuleDraft>, f: &dyn Fn(&mut RuleSpec)| {
            if let Some(d) = d {
                f(&mut d.spec)
            }
        };
        let vset = |d: &mut Option<ValidationDraft>, f: &dyn Fn(&mut ValidationSpec)| {
            if let Some(d) = d {
                f(&mut d.spec)
            }
        };
        let cmd = match id {
            Field::FontSize => match value.trim().parse::<f64>() {
                Ok(size) if (1.0..=409.).contains(&size) => {
                    SheetCmd::Format(Box::new(FormatPatch {
                        size: Some(size),
                        ..Default::default()
                    }))
                }
                _ => {
                    self.status = "Choose a size from 1 to 409".into();
                    return self.redraw(w, cx);
                }
            },
            Field::Rows | Field::Cols => {
                let Ok(n) = value.trim().parse::<u32>() else {
                    return;
                };
                let g = s.grid(i);
                let (rows, cols) = if id == Field::Rows {
                    (n, g.cols)
                } else {
                    (g.rows, n)
                };
                if !((1..=office_sheets::MAX_ROWS).contains(&rows)
                    && (1..=office_sheets::MAX_COLS).contains(&cols))
                {
                    self.status = "Enter a valid sheet size".into();
                    return self.redraw(w, cx);
                }
                if (rows, cols) != (g.rows, g.cols) {
                    s.set_sheet_size(i, rows, cols)
                }
                return self.redraw(w, cx);
            }
            Field::SheetName => {
                if !value.trim().is_empty() && s.sheets()[i].name != value {
                    s.rename_sheet(i, &value)
                }
                return self.redraw(w, cx);
            }
            Field::TableName => {
                if let Some(t) = s.table_at(i, s.focus()) {
                    let to = value.trim();
                    s.note = (!to.is_empty() && to != t.name)
                        .then(|| s.view.rename_table(&t.name, to).err())
                        .flatten()
                        .map(|e| (Note::Table, e));
                    s.fields.retain(|f| f.id != Field::TableName);
                }
                return self.redraw(w, cx);
            }
            Field::ChartTitle => SheetCmd::SetChart(Box::new(ChartPatch {
                title: Some(value),
                ..Default::default()
            })),
            Field::CatTitle => SheetCmd::SetChart(Box::new(ChartPatch {
                cat_title: Some(value),
                ..Default::default()
            })),
            Field::ValTitle => SheetCmd::SetChart(Box::new(ChartPatch {
                val_title: Some(value),
                ..Default::default()
            })),
            Field::ChartRange => {
                if value.trim().is_empty() {
                    return;
                }
                SheetCmd::SetChart(Box::new(ChartPatch {
                    range: Some(value.trim().into()),
                    ..Default::default()
                }))
            }
            Field::RuleValue1 => return set(&mut s.rule, &|r| r.value1 = value.clone()),
            Field::RuleValue2 => return set(&mut s.rule, &|r| r.value2 = value.clone()),
            Field::RuleText => return set(&mut s.rule, &|r| r.text = value.clone()),
            Field::RuleRange => return set(&mut s.rule, &|r| r.range = value.clone()),
            Field::RuleRank => {
                let n = value
                    .trim()
                    .parse::<f64>()
                    .map_or(0, |n| n.max(0.).floor() as u32);
                return set(&mut s.rule, &|r| r.rank = n);
            }
            Field::Value1 => return vset(&mut s.validation, &|r| r.value1 = value.clone()),
            Field::Value2 => return vset(&mut s.validation, &|r| r.value2 = value.clone()),
            Field::Prompt => return vset(&mut s.validation, &|r| r.prompt = value.clone()),
            Field::Error => {
                return vset(&mut s.validation, &|r| {
                    r.error = value.clone();
                    r.show_error = true
                });
            }
            Field::Hex => match s.menu.as_ref().and_then(|m| m.hex) {
                Some(paint) => SheetCmd::Color(paint, value),
                None => return,
            },
        };
        self.sheet_cmd(cmd, w, cx)
    }

    /// The pointer on the grid. `down` is a press; otherwise the pointer moved with
    /// the button held. `pos` is in window pixels.
    pub fn sheet_pointer(
        &mut self,
        pos: gpui::Point<Pixels>,
        down: Option<&MouseDownEvent>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bounds = self.bounds;
        let pointing = down.is_some() && self.sheet_can_point(cx);
        let Some((s, zoom, offset)) = self.sheet_tab().and_then(parts) else {
            return;
        };
        let z = *zoom;
        let local = pos - bounds.origin;
        let (sx, sy) = (f32::from(local.x) as f64, f32::from(local.y) as f64);
        let sel = s.selection();
        let sheet = sel.sheet;
        let g = s.grid(sheet);
        let (x, y) = Pane::new(g, z, *offset).at(sx, sy);
        let (rows, cols) = (g.rows, g.cols);
        let (full_w, full_h) = (g.x(cols), g.y(rows));
        let cell = (
            index_at(rows, y, |i| g.y(i)).min(rows.saturating_sub(1)),
            index_at(cols, x, |i| g.x(i)).min(cols.saturating_sub(1)),
        );
        // Edges near the pointer and the fill handle, read before the sheet changes.
        let (ex0, ex1, ey0, ey1) = (g.x(cell.1), g.x(cell.1 + 1), g.y(cell.0), g.y(cell.0 + 1));
        let source = sel.range();
        let (hx, hy) = (g.x(source.end.col + 1), g.y(source.end.row + 1));
        let (bw, bh) = (
            f32::from(bounds.size.width) as f64,
            f32::from(bounds.size.height) as f64,
        );
        let [vbar, hbar] = bars(g, z, *offset, (bw, bh));
        let Some(e) = down else {
            // A drag.
            let Some(drag) = s.drag else {
                return;
            };
            match drag {
                Drag::Cells(from) => s.select(sheet, from, cell),
                Drag::Rows(from) => s.select(sheet, (from, cols.saturating_sub(1)), (cell.0, 0)),
                Drag::Columns(from) => s.select(sheet, (rows.saturating_sub(1), from), (0, cell.1)),
                Drag::Point(from) => {
                    let _ = s;
                    self.sheet_point(from, cell, Point3::Replace, w, cx);
                    return self.redraw(w, cx);
                }
                Drag::Fill {
                    source,
                    start,
                    moved,
                    ..
                } => {
                    if !moved && (sx - start.0).hypot(sy - start.1) < 4. {
                        return;
                    }
                    // Scroll while the pointer is near an edge, one step a frame, and
                    // keep scrolling while it stays there.
                    let waiting = s.frame.is_some();
                    let before = *offset;
                    if waiting {
                        s.frame = Some(pos);
                    } else {
                        let edge = 28.;
                        let speed = |d: f64| (d * 0.45).clamp(6., 48.) / z;
                        if sy > bh - edge {
                            offset.1 += speed(sy - (bh - edge))
                        } else if sy < HEAD_H + edge {
                            offset.1 = (offset.1 - speed(HEAD_H + edge - sy)).max(0.)
                        }
                        if sx > bw - edge {
                            offset.0 += speed(sx - (bw - edge))
                        } else if sx < HEAD_W + edge {
                            offset.0 = (offset.0 - speed(HEAD_W + edge - sx)).max(0.)
                        }
                        let (vw, vh) = ((bw - HEAD_W) / z, (bh - HEAD_H) / z);
                        offset.0 = offset.0.min((full_w - vw).max(0.));
                        offset.1 = offset.1.min((full_h - vh).max(0.));
                    }
                    if !waiting && *offset != before {
                        s.frame = Some(pos);
                        cx.on_next_frame(w, |a, w, cx| {
                            if let Some(at) = a.sheet_mut().and_then(|s| s.frame.take()) {
                                a.sheet_pointer(at, None, w, cx)
                            }
                        });
                    }
                    let g = s.grid(sheet);
                    let target = fill_target(source, cell, (x, y), g);
                    s.drag = Some(Drag::Fill {
                        source,
                        target,
                        start,
                        moved: true,
                    });
                }
                Drag::Scroll { vertical, grab } => {
                    if vertical && let Some(b) = vbar {
                        offset.1 = b.offset_at(sy - grab)
                    } else if !vertical && let Some(b) = hbar {
                        offset.0 = b.offset_at(sx - grab)
                    }
                }
                Drag::Column { index, .. } => {
                    let left = s.grid(sheet).x(index);
                    s.drag = Some(Drag::Column {
                        index,
                        edge: x.max(left + 4.),
                    })
                }
                Drag::Row { index, .. } => {
                    let top = s.grid(sheet).y(index);
                    s.drag = Some(Drag::Row {
                        index,
                        edge: y.max(top + 4.),
                    })
                }
                Drag::Chart {
                    index,
                    handle,
                    start,
                    from,
                    ..
                } => {
                    let to = handle.apply(from, (sx - start.0) / z, (sy - start.1) / z);
                    s.drag = Some(Drag::Chart {
                        index,
                        handle,
                        start,
                        from,
                        to,
                    });
                }
            }
            return self.redraw(w, cx);
        };
        s.menu = None;
        // The scroll bars: drag the thumb, or click the track to move a screen that way.
        let on_v = vbar.filter(|b| sx >= bw - BAR && (b.start..=b.start + b.len).contains(&sy));
        let on_h = hbar.filter(|b| sy >= bh - BAR && (b.start..=b.start + b.len).contains(&sx));
        if let Some((b, at, vertical)) =
            on_v.map(|b| (b, sy, true)).or(on_h.map(|b| (b, sx, false)))
        {
            if b.on_thumb(at) {
                s.drag = Some(Drag::Scroll {
                    vertical,
                    grab: at - b.thumb,
                });
            } else {
                // The track is about as long as the part of the sheet on screen.
                let page = if at < b.thumb { -b.len / z } else { b.len / z };
                let o = if vertical {
                    &mut offset.1
                } else {
                    &mut offset.0
                };
                *o = (*o + page).clamp(0., b.max);
            }
            // Typing goes on in the cell; the canvas took focus on the press.
            if let Some(e) = &s.edit {
                let focus = e.input.focus_handle(cx);
                focus.focus(w, cx);
            }
            return self.redraw(w, cx);
        }
        let extend = e.modifiers.shift;
        let add = if cfg!(target_os = "macos") {
            e.modifiers.platform
        } else {
            e.modifiers.control
        };
        // Typing a formula: the click puts the cell's reference into it.
        if pointing && sx >= HEAD_W && sy >= HEAD_H {
            let how = if extend {
                Point3::Extend
            } else if add {
                Point3::Add
            } else {
                Point3::Replace
            };
            let from = self.sheet_point(cell, cell, how, w, cx);
            if let Some(s) = self.sheet_mut() {
                s.drag = Some(Drag::Point(from))
            }
            return self.redraw(w, cx);
        }
        let _ = s;
        if self.sheet_ref().is_some_and(|s| s.edit.is_some()) {
            self.sheet_flush(w, cx);
        }
        let Some((s, zoom, offset)) = self.sheet_tab().and_then(parts) else {
            return;
        };
        let z = *zoom;
        let margin = 4. / z;
        let double = e.click_count >= 2;
        s.drag = None;
        if sx < HEAD_W && sy < HEAD_H {
            s.chart = None;
            s.select(
                sheet,
                (rows.saturating_sub(1), cols.saturating_sub(1)),
                (0, 0),
            );
            return self.redraw(w, cx);
        }
        if sy < HEAD_H {
            s.chart = None;
            let (near, edge) = if (x - ex0).abs() < margin && cell.1 > 0 {
                (cell.1, ex0)
            } else {
                (cell.1 + 1, ex1)
            };
            if (x - edge).abs() < margin {
                if double {
                    // Excel's double click: as wide as the widest text, or the default if none.
                    let fit = s.fit_column(&mut Host(w.text_system().clone()), sheet, near - 1);
                    s.set_column_width(sheet, near - 1, fit)
                } else {
                    s.drag = Some(Drag::Column {
                        index: near - 1,
                        edge,
                    })
                }
            } else {
                let start = if extend { sel.anchor.1 } else { cell.1 };
                s.drag = Some(Drag::Columns(start));
                // Whole columns, the active cell at the top of the one clicked, as in Excel.
                s.select(sheet, (rows.saturating_sub(1), start), (0, cell.1))
            }
            return self.redraw(w, cx);
        }
        if sx < HEAD_W {
            s.chart = None;
            let (near, edge) = if (y - ey0).abs() < margin && cell.0 > 0 {
                (cell.0, ey0)
            } else {
                (cell.0 + 1, ey1)
            };
            if (y - edge).abs() < margin {
                if double {
                    s.set_row_height(sheet, near - 1, None)
                } else {
                    s.drag = Some(Drag::Row {
                        index: near - 1,
                        edge,
                    })
                }
            } else {
                let start = if extend { sel.anchor.0 } else { cell.0 };
                s.drag = Some(Drag::Rows(start));
                s.select(sheet, (start, cols.saturating_sub(1)), (cell.0, 0))
            }
            return self.redraw(w, cx);
        }
        // A selected chart's handles, then any chart, front first.
        let charts = s.sheets()[sheet].charts.len();
        let handle_size = 8. / z;
        if let Some(index) = s.chart.filter(|&i| i < charts) {
            let anchor = s.sheets()[sheet].charts[index].anchor;
            let rect = s.grid(sheet).chart_rect(&anchor);
            for h in Handle::all() {
                let (fx, fy) = h.at();
                let (hx, hy) = (rect.0 + rect.2 * fx, rect.1 + rect.3 * fy);
                if (x - hx).abs() <= handle_size && (y - hy).abs() <= handle_size {
                    s.drag = Some(Drag::Chart {
                        index,
                        handle: h,
                        start: (sx, sy),
                        from: rect,
                        to: rect,
                    });
                    return self.redraw(w, cx);
                }
            }
        }
        for index in (0..charts).rev() {
            let anchor = s.sheets()[sheet].charts[index].anchor;
            let rect = s.grid(sheet).chart_rect(&anchor);
            if (rect.0..=rect.0 + rect.2).contains(&x) && (rect.1..=rect.1 + rect.3).contains(&y) {
                if s.chart != Some(index) {
                    s.fields.clear()
                }
                s.chart = Some(index);
                s.drag = Some(Drag::Chart {
                    index,
                    handle: Handle::MOVE,
                    start: (sx, sy),
                    from: rect,
                    to: rect,
                });
                return self.redraw(w, cx);
            }
        }
        if s.chart.take().is_some() {
            s.fields.clear()
        }
        // The fill handle at the selection's bottom-right corner.
        if (hx - x).abs() <= margin + 2. / z && (hy - y).abs() <= margin + 2. / z {
            if double {
                s.autofill_double_click(sheet, source);
            } else {
                s.drag = Some(Drag::Fill {
                    source,
                    target: None,
                    start: (sx, sy),
                    moved: false,
                });
            }
            return self.redraw(w, cx);
        }
        if double {
            s.select(sheet, cell, cell);
            let _ = self.sheet_begin(None, false, w, cx);
            return self.redraw(w, cx);
        }
        if extend {
            s.select(sheet, sel.anchor, cell);
            s.drag = Some(Drag::Cells(sel.anchor));
        } else {
            s.select(sheet, cell, cell);
            s.drag = Some(Drag::Cells(cell));
        }
        let _ = offset;
        self.redraw(w, cx)
    }

    /// A right click on the grid: select what was clicked unless it is already
    /// part of the selection, then open the menu where the click happened.
    pub fn sheet_context(
        &mut self,
        pos: gpui::Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bounds = self.bounds;
        self.sheet_flush(w, cx);
        let Some((s, zoom, offset)) = self.sheet_tab().and_then(parts) else {
            return;
        };
        let local = pos - bounds.origin;
        let (sx, sy) = (f32::from(local.x) as f64, f32::from(local.y) as f64);
        let sel = s.selection();
        let sheet = sel.sheet;
        let g = s.grid(sheet);
        let (x, y) = Pane::new(g, *zoom, *offset).at(sx, sy);
        let (rows, cols) = (g.rows, g.cols);
        let cell = (
            index_at(rows, y, |i| g.y(i)).min(rows.saturating_sub(1)),
            index_at(cols, x, |i| g.x(i)).min(cols.saturating_sub(1)),
        );
        let r = sel.range();
        let all_rows = r.start.row == 0 && r.end.row + 1 >= rows;
        let all_cols = r.start.col == 0 && r.end.col + 1 >= cols;
        let in_rows = (r.start.row..=r.end.row).contains(&cell.0);
        let in_cols = (r.start.col..=r.end.col).contains(&cell.1);
        // Charts take their own menu.
        if sx >= HEAD_W && sy >= HEAD_H {
            for index in (0..s.sheets()[sheet].charts.len()).rev() {
                let anchor = s.sheets()[sheet].charts[index].anchor;
                let rect = s.grid(sheet).chart_rect(&anchor);
                if (rect.0..=rect.0 + rect.2).contains(&x)
                    && (rect.1..=rect.1 + rect.3).contains(&y)
                {
                    return self.sheet_cmd(SheetCmd::ChartMenu(index, pos), w, cx);
                }
            }
        }
        if sx < HEAD_W && sy < HEAD_H {
            if !(all_rows && all_cols) {
                s.select(
                    sheet,
                    (rows.saturating_sub(1), cols.saturating_sub(1)),
                    (0, 0),
                )
            }
        } else if sy < HEAD_H {
            if !(all_rows && in_cols) {
                s.select(sheet, (rows.saturating_sub(1), cell.1), (0, cell.1))
            }
        } else if sx < HEAD_W {
            if !(all_cols && in_rows) {
                s.select(sheet, (cell.0, cols.saturating_sub(1)), (cell.0, 0))
            }
        } else if !(in_rows && in_cols) {
            s.select(sheet, cell, cell)
        }
        self.sheet_cmd(SheetCmd::CellMenu(pos), w, cx)
    }

    /// The button came up: commit a drag once, so it is a single undo.
    pub fn sheet_release(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(s) = self.sheet_mut() else {
            return false;
        };
        let Some(drag) = s.drag.take() else {
            return false;
        };
        if !s.finish_drag(drag) {
            if let Some(e) = &s.edit {
                // Keep typing after picking a reference.
                let focus = e.input.focus_handle(cx);
                focus.focus(w, cx);
            }
            return true;
        }
        self.sheet_after_change(w, cx);
        self.redraw(w, cx);
        true
    }

    /// A pinch: `delta` is how much bigger, 0.1 for 10%. Zoom stays within main's steps.
    pub fn sheet_pinch(&mut self, delta: f64, w: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.sheet_tab() else {
            return;
        };
        n.zoom = pinch_zoom(n.zoom, delta);
        n.fit = false;
        self.redraw(w, cx)
    }

    /// The wheel: scroll, or zoom with Ctrl or a pinch.
    pub fn sheet_scroll(&mut self, e: &ScrollEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.sheet_tab() else {
            return;
        };
        let delta = e.delta.pixel_delta(px(32.));
        if e.modifiers.control || e.modifiers.platform {
            let dy = f32::from(delta.y) as f64;
            if dy != 0. {
                let z = (n.zoom * (1. + dy / 300.)).clamp(ZOOM_STEPS[0], ZOOM_STEPS[9]);
                n.zoom = z;
                n.fit = false;
            }
        } else {
            let (mut dx, mut dy) = (f32::from(delta.x) as f64, f32::from(delta.y) as f64);
            // Shift turns a wheel sideways, as browsers and Excel do on Windows and Linux.
            if e.modifiers.shift && dx == 0. {
                (dx, dy) = (dy, 0.)
            }
            n.offset.0 = (n.offset.0 - dx / n.zoom).max(0.);
            n.offset.1 = (n.offset.1 - dy / n.zoom).max(0.);
        }
        self.redraw(w, cx)
    }
}

fn state_text(input: &Entity<TextareaState>, cx: &App) -> String {
    input.read(cx).value().to_string()
}

/// The zoom after a pinch, between main's smallest and largest steps.
pub fn pinch_zoom(zoom: f64, delta: f64) -> f64 {
    (zoom * (1. + delta)).clamp(ZOOM_STEPS[0], ZOOM_STEPS[9])
}

pub fn n_zoom(zoom: &mut f64, z: Zoom, now: f64) {
    *zoom = match z {
        Zoom::Reset => 1.,
        Zoom::In => ZOOM_STEPS
            .iter()
            .copied()
            .find(|&s| s > now + 0.001)
            .unwrap_or(now),
        Zoom::Out => ZOOM_STEPS
            .iter()
            .rev()
            .copied()
            .find(|&s| s < now - 0.001)
            .unwrap_or(now),
    }
}

/// A cell in a circular reference as Excel's status bar names it.
pub fn circular_name(s: &Sheet, sheet: usize, at: CellRef) -> String {
    let cell = formula::a1((at.row, at.col), (at.row, at.col));
    if sheet == s.selection().sheet {
        cell
    } else {
        format!("{}!{cell}", formula::quote_sheet(&s.sheets()[sheet].name))
    }
}

fn cell_menu(s: &Sheet, at: gpui::Point<Pixels>) -> Menu {
    let merged = s.info().merged;
    let mut items = vec![
        Entry::item("Insert row above", SheetCmd::InsertRows(true)),
        Entry::item("Insert column left", SheetCmd::InsertCols(true)),
        Entry::Sep,
        Entry::item("Delete rows", SheetCmd::DeleteRows),
        Entry::item("Delete columns", SheetCmd::DeleteCols),
        Entry::Sep,
        Entry::item(
            if merged { "Unmerge" } else { "Merge cells" },
            SheetCmd::Merge,
        ),
        Entry::Sep,
        Entry::item("Sort A to Z", SheetCmd::Sort(false)),
        Entry::item("Sort Z to A", SheetCmd::Sort(true)),
        Entry::item("Filter to this value", SheetCmd::FilterToValue),
    ];
    if s.active_filter(s.selection().sheet, s.focus()).is_some() {
        items.push(Entry::item("Show all rows", SheetCmd::ShowAllRows));
    }
    if !s.csv() {
        items.push(Entry::Sep);
        items.push(Entry::item(
            "Insert chart\u{2026}",
            SheetCmd::ChartKinds(at),
        ));
    }
    items.push(Entry::Sep);
    items.push(Entry::item("History", SheetCmd::History(at)));
    items.push(Entry::Sep);
    items.push(Entry::danger("Clear", SheetCmd::Clear, false));
    Menu {
        at,
        items,
        hex: None,
    }
}

fn pick_menu(s: &Sheet, pick: Pick, at: gpui::Point<Pixels>) -> Menu {
    let info = s.info();
    let chart = s
        .chart
        .and_then(|i| s.sheets()[s.selection().sheet].charts.get(i));
    let items = match pick {
        Pick::NumberFormat => NUMBER_FORMATS
            .iter()
            .map(|(v, l)| {
                Entry::check(
                    *l,
                    SheetCmd::NumberFormat((*v).into()),
                    info.number_format == *v,
                )
            })
            .collect(),
        Pick::Font => {
            let current = info.font.clone().unwrap_or_else(|| "Calibri".into());
            let mut fonts: Vec<String> = vec![current.clone()];
            fonts.extend(
                FONTS
                    .iter()
                    .map(|f| f.to_string())
                    .filter(|f| *f != current),
            );
            fonts
                .into_iter()
                .map(|f| Entry::check(f.clone(), SheetCmd::Font(f.clone()), f == current))
                .collect()
        }
        Pick::Freeze => {
            let now = s.grid_frozen();
            let (r, c) = s.selection().focus;
            vec![
                Entry::check("Top row", SheetCmd::Freeze(1, 0), now == (1, 0)),
                Entry::check("First column", SheetCmd::Freeze(0, 1), now == (0, 1)),
                Entry::check(
                    "Above and left of the cell",
                    SheetCmd::Freeze(r, c),
                    now == (r, c) && now != (0, 0),
                ),
                Entry::Sep,
                Entry::item("Unfreeze", SheetCmd::Freeze(0, 0)),
            ]
        }
        Pick::Borders => vec![
            Entry::item("All borders", SheetCmd::Borders("all")),
            Entry::item("Outside borders", SheetCmd::Borders("outside")),
            Entry::item("Bottom border", SheetCmd::Borders("bottom")),
            Entry::item("No borders", SheetCmd::Borders("none")),
        ],
        Pick::Legend => {
            let now = chart
                .and_then(|c| c.legend)
                .map(|l| format!("{l:?}").to_lowercase())
                .unwrap_or_else(|| "none".into());
            LEGENDS
                .iter()
                .map(|(v, l)| {
                    Entry::check(
                        *l,
                        SheetCmd::SetChart(Box::new(ChartPatch {
                            legend: Some((*v).into()),
                            ..Default::default()
                        })),
                        now == *v,
                    )
                })
                .collect()
        }
        Pick::RuleChoice => {
            let now = s
                .rule
                .as_ref()
                .map(|d| rule_choice(&d.spec).to_owned())
                .unwrap_or_default();
            RULES
                .iter()
                .map(|(v, l, ..)| Entry::check(*l, SheetCmd::RuleChoice(v), now == *v))
                .collect()
        }
        Pick::ValidationKind => {
            let now = s
                .validation
                .as_ref()
                .map(|d| d.spec.kind.clone())
                .unwrap_or_default();
            ALLOW
                .iter()
                .map(|(v, l)| Entry::check(*l, SheetCmd::ValidationKind(v), now == *v))
                .collect()
        }
        Pick::ValidationOperator => {
            let now = s
                .validation
                .as_ref()
                .map(|d| d.spec.operator.clone())
                .unwrap_or_default();
            OPERATORS
                .iter()
                .map(|(v, l)| Entry::check(*l, SheetCmd::ValidationOperator(v), now == *v))
                .collect()
        }
        Pick::Color(paint) => {
            let mut items: Vec<Entry> = SWATCHES
                .iter()
                .map(|(hex, name)| Entry::item(*name, SheetCmd::Color(paint, (*hex).into())))
                .collect();
            if matches!(
                paint,
                Paint::Text | Paint::Fill | Paint::RuleFill | Paint::RuleText | Paint::Series(_)
            ) {
                items.push(Entry::Sep);
                items.push(Entry::item(
                    match paint {
                        Paint::Fill | Paint::RuleFill => "No fill",
                        _ => "Automatic",
                    },
                    SheetCmd::Color(paint, String::new()),
                ));
            }
            items
        }
    };
    Menu {
        at,
        items,
        hex: None,
    }
}

/// The color a color menu changes, as `RRGGBB`.
fn current_color(s: &Sheet, paint: Paint) -> String {
    let info = s.info();
    let rule = s.rule.as_ref().map(|d| &d.spec);
    match paint {
        Paint::Text => info.color,
        Paint::Fill => info.fill,
        Paint::RuleFill => rule.and_then(|r| r.fill.clone()),
        Paint::RuleText => rule.and_then(|r| r.color.clone()),
        Paint::Scale(k) => rule.and_then(|r| r.colors.get(k).cloned()),
        Paint::Bar => rule.and_then(|r| r.colors.first().cloned()),
        Paint::Series(k) => {
            let sheet = s.selection().sheet;
            s.chart
                .and_then(|c| s.sheets()[sheet].charts.get(c))
                .and_then(|c| c.series.get(k))
                .and_then(|x| x.color.clone())
        }
    }
    .unwrap_or_default()
    .trim_start_matches('#')
    .to_owned()
}

/// Colors offered beside the custom one: Office's standard row and grays.
pub const SWATCHES: [(&str, &str); 16] = [
    ("000000", "Black"),
    ("7F7F7F", "Gray"),
    ("D9D9D9", "Light gray"),
    ("FFFFFF", "White"),
    ("C00000", "Dark red"),
    ("FF0000", "Red"),
    ("FFC000", "Orange"),
    ("FFFF00", "Yellow"),
    ("92D050", "Light green"),
    ("00B050", "Green"),
    ("00B0F0", "Light blue"),
    ("0070C0", "Blue"),
    ("002060", "Dark blue"),
    ("7030A0", "Purple"),
    ("FFC7CE", "Light red"),
    ("C6EFCE", "Light green fill"),
];

pub fn chart_rule_overlap(s: &Sheet) -> Vec<office_sheets::rules::RuleView> {
    let sel = s.selection();
    let r = sel.range();
    s.conditional_rules(sel.sheet)
        .into_iter()
        .filter(|x| ranges_of(&x.spec.range).into_iter().any(|g| overlaps(g, r)))
        .collect()
}

#[cfg(test)]
mod tests {
    // Not a glob: gpui's `test` attribute would shadow the standard one.
    use super::{
        CellRef, Drag, HEAD_H, HEAD_W, Handle, Pane, Range, Sheet, SheetCmd, SheetsView, Zoom,
        check, describe, fill_target, jump, n_zoom, named, new_rule, reveal,
    };

    #[test]
    fn a_note_shows_only_under_its_own_block() {
        use super::Note;
        let mut s = Sheet::new(SheetsView::blank(office_core::Kind::Sheets));
        let e = s.view.rename_table("Nope", "1bad").unwrap_err();
        s.note = Some((Note::Table, e.clone()));
        assert_eq!(s.note_for(Note::Table), Some(e));
        assert_eq!(s.note_for(Note::Chart), None);
        assert_eq!(s.note_for(Note::Rules), None);
    }

    #[test]
    fn saved_versions_read_as_main_names_them() {
        use super::saved_when;
        use time::{Date, Month, PrimitiveDateTime, Time, UtcOffset};
        let at = |y, m: u8, d, h, min, off| {
            let day = Date::from_calendar_date(y, Month::try_from(m).unwrap(), d).unwrap();
            PrimitiveDateTime::new(day, Time::from_hms(h, min, 0).unwrap())
                .assume_offset(UtcOffset::from_hms(off, 0, 0).unwrap())
        };
        let ms = |t: time::OffsetDateTime| (t.unix_timestamp() * 1000) as u64;
        let now = at(2026, 12, 18, 14, 30, 2);
        // A version saved at 23:10 UTC on the 17th is past midnight here.
        assert_eq!(
            saved_when(ms(at(2026, 12, 17, 23, 10, 0)), now),
            "Today at 01:10"
        );
        assert_eq!(
            saved_when(ms(at(2026, 12, 17, 9, 5, 2)), now),
            "Yesterday at 09:05"
        );
        assert_eq!(
            saved_when(ms(at(2026, 3, 2, 18, 0, 2)), now),
            "2 Mar at 18:00"
        );
        assert_eq!(
            saved_when(ms(at(2025, 12, 31, 8, 0, 2)), now),
            "31 Dec 2025 at 08:00"
        );
    }

    #[test]
    fn a_sheet_too_large_for_the_live_export_still_exports_its_text() {
        let mut s = Sheet::new(SheetsView::blank(office_core::Kind::Sheets));
        s.set_input(0, CellRef::new(0, 0), "a, b");
        s.set_input(0, CellRef::new(900_000, 1), "7");
        assert!(s.export_csv().unwrap().is_none());
        let text = String::from_utf8(s.export_text().unwrap()).unwrap();
        assert!(text.starts_with("\u{feff}\"a, b\"\r\n\r\n"));
        assert!(text.ends_with(",7\r\n"));
        assert_eq!(text.lines().count(), 900_001);
    }

    #[test]
    fn a_fill_drag_translates_formulas_once_and_a_resize_is_one_undo() {
        let mut s = Sheet::new(SheetsView::blank(office_core::Kind::Sheets));
        s.set_input(0, CellRef::new(0, 0), "=B1+1");
        let source = s.selection().range();
        let g = s.grid(0).clone();
        let target = fill_target(source, (3, 0), (g.x(0) + 1., g.y(3) + 1.), &g).unwrap();
        let fill = Drag::Fill {
            source,
            target: Some(target),
            start: (0., 0.),
            moved: true,
        };
        assert!(s.finish_drag(fill));
        assert_eq!(s.cell_info(0, CellRef::new(3, 0)).input, "=B4+1");
        assert!(s.undo());
        assert!(s.cell_info(0, CellRef::new(3, 0)).input.is_empty());
        // A press that never moved fills nothing.
        let none = Drag::Fill {
            source,
            target: None,
            start: (0., 0.),
            moved: false,
        };
        assert!(!s.finish_drag(none));
        let old = s.grid(0).width(0);
        assert!(s.finish_drag(Drag::Column {
            index: 0,
            edge: old + 50.
        }));
        assert_eq!(s.grid(0).width(0), old + 50.);
        assert!(s.undo());
        assert_eq!(s.grid(0).width(0), old);
    }

    #[test]
    fn a_workbook_saved_without_results_shows_them_on_open() {
        // openpyxl and other tools save formulas without their results.
        let mut v = SheetsView::blank(office_core::Kind::Sheets);
        v.set_input(0, CellRef::new(0, 0), "5");
        v.set_input(0, CellRef::new(1, 0), "=A1*2");
        v.set_input(0, CellRef::new(2, 0), "=TODAY()");
        let bytes = v.save().unwrap();
        let mut pkg = office_core::opc::Package::read(&bytes).unwrap();
        let name = "xl/worksheets/sheet1.xml";
        let xml = String::from_utf8(pkg.part(name).unwrap().to_vec()).unwrap();
        let bare = regex_lite_strip_values(&xml);
        assert!(!bare.contains("<v>10</v>"), "{bare}");
        pkg.replace(name, bare.into_bytes()).unwrap();
        let bytes = pkg.to_bytes().unwrap();
        let s = super::open(Some(bytes.into()), "bare.xlsx").unwrap();
        assert_eq!(s.cell_info(0, CellRef::new(1, 0)).display, "10");
        let today = s.cell_info(0, CellRef::new(2, 0)).display;
        assert!(!today.is_empty(), "TODAY() shows a date");
        assert!((super::serial_now() - 46_000.).abs() < 20_000.);
    }

    /// The sheet XML without its formulas' cached `<v>` results.
    fn regex_lite_strip_values(xml: &str) -> String {
        let mut out = String::new();
        let mut rest = xml;
        while let Some(i) = rest.find("</f>") {
            out.push_str(&rest[..i + 4]);
            rest = &rest[i + 4..];
            if rest.starts_with("<v>")
                && let Some(j) = rest.find("</v>")
            {
                rest = &rest[j + 4..];
            }
        }
        out.push_str(rest);
        out
    }

    #[test]
    fn the_layout_check_lists_the_fixture_problems() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/stress/samples/L1-layout-check.xlsx");
        let bytes = std::fs::read(path).unwrap();
        let s = Sheet::new(SheetsView::open(&bytes, "L1-layout-check.xlsx").unwrap());
        let found = check(&s);
        assert!(found.iter().any(|p| p.fix), "{found:?}");
        assert!(found.iter().all(|p| p.place.contains('!')));
    }

    #[test]
    fn frozen_panes_stay_put_and_reveal_below_them() {
        use gpui::{px, size};
        let mut s = Sheet::new(SheetsView::blank(office_core::Kind::Sheets));
        s.freeze(0, 2, 1);
        let g = s.grid(0).clone();
        assert_eq!(g.frozen, (2, 1));
        let pane = Pane::new(&g, 1., (500., 300.));
        // Frozen cells stay put; the rest moves by the offset.
        assert_eq!(pane.sx(g.x(0)), HEAD_W);
        assert_eq!(pane.sy(g.y(1)), HEAD_H + g.y(1));
        assert_eq!(pane.sy(g.y(10)), HEAD_H + g.y(10) - 300.);
        // Points on screen map back to where they came from.
        for (x, y) in [(10., 10.), (g.x(12) + 3., g.y(40) + 2.)] {
            assert_eq!(pane.at(pane.sx(x), pane.sy(y)), (x, y));
        }
        let view = size(px(800.), px(600.));
        // A row under the frozen ones scrolls to just below them.
        let mut offset = (0., 1000.);
        reveal(&mut s, (3, 0), 1., &mut offset, view);
        assert_eq!(offset.1, g.y(3) - g.y(2));
        // A frozen row is always on screen.
        let mut offset = (0., 1000.);
        reveal(&mut s, (1, 0), 1., &mut offset, view);
        assert_eq!(offset.1, 1000.);
    }

    #[test]
    fn page_keys_move_by_the_rows_on_screen() {
        use super::page;
        // Rows 20 high, except row 3 which is 100.
        let edge = |i: u32| (i * 20 + if i > 3 { 80 } else { 0 }) as f64;
        // From the top, 200 high: rows 0..=2 and 3 (ends at 160) and 4 (180), 5 (200) fit.
        assert_eq!(page(1000, edge, 0., 200., 2, true), (8, edge(6)));
        // Back again from there.
        assert_eq!(page(1000, edge, edge(6), 200., 8, false), (2, 0.));
        // A row taller than the screen still moves one.
        assert_eq!(page(1000, edge, edge(3), 50., 3, true), (4, edge(4)));
        // Clamped at both ends.
        assert_eq!(page(10, |i| i as f64 * 20., 0., 400., 5, true), (9, 180.));
        assert_eq!(page(10, |i| i as f64 * 20., 0., 400., 5, false), (4, 0.));
    }

    #[test]
    fn ctrl_arrow_jumps_like_excel() {
        // Filled: 2,3,4 and 8.
        let filled = |i: u32| matches!(i, 2..=4 | 8);
        assert_eq!(jump(filled, 0, 99, true, 9), 2);
        assert_eq!(jump(filled, 2, 99, true, 9), 4);
        assert_eq!(jump(filled, 4, 99, true, 9), 8);
        assert_eq!(jump(filled, 8, 99, true, 9), 99);
        assert_eq!(jump(filled, 8, 99, false, 9), 4);
        assert_eq!(jump(filled, 3, 99, false, 9), 2);
        assert_eq!(jump(filled, 2, 99, false, 9), 0);
        assert_eq!(jump(filled, 0, 99, false, 9), 0);
        assert_eq!(jump(|_| false, 5, 99, true, 0), 99);
    }

    #[test]
    fn fill_target_follows_the_dominant_direction() {
        let mut v = SheetsView::blank(office_core::Kind::Sheets);
        let g = v.grid(0).clone();
        let source = Range {
            start: CellRef::new(0, 0),
            end: CellRef::new(1, 1),
        };
        let below = fill_target(source, (5, 1), (g.x(1) + 1., g.y(5) + 1.), &g).unwrap();
        assert_eq!(
            (below.start, below.end),
            (CellRef::new(0, 0), CellRef::new(5, 1))
        );
        let right = fill_target(source, (1, 6), (g.x(6) + 1., g.y(1) + 1.), &g).unwrap();
        assert_eq!(right.end, CellRef::new(1, 6));
        assert!(fill_target(source, (1, 1), (g.x(1) + 1., g.y(1) + 1.), &g).is_none());
    }

    #[test]
    fn chart_handles_resize_from_their_side() {
        let rect = (100., 100., 200., 150.);
        let se = Handle {
            n: false,
            s: true,
            e: true,
            w: false,
        };
        assert_eq!(se.apply(rect, 10., 20.), (100., 100., 210., 170.));
        let nw = Handle {
            n: true,
            s: false,
            e: false,
            w: true,
        };
        assert_eq!(nw.apply(rect, 10., 20.), (110., 120., 190., 130.));
        assert_eq!(Handle::MOVE.apply(rect, -150., 5.), (0., 105., 200., 150.));
        assert_eq!(se.apply(rect, -500., -500.).2, 40.);
    }

    #[test]
    fn zoom_steps_match_main() {
        let mut z = 1.;
        n_zoom(&mut z, Zoom::In, 1.);
        assert_eq!(z, 1.1);
        n_zoom(&mut z, Zoom::Out, 1.1);
        assert_eq!(z, 1.);
        n_zoom(&mut z, Zoom::Out, 0.5);
        assert_eq!(z, 0.5);
        n_zoom(&mut z, Zoom::In, 2.);
        assert_eq!(z, 2.);
        n_zoom(&mut z, Zoom::Reset, 2.);
        assert_eq!(z, 1.);
        // A pinch zooms smoothly, within the same bounds.
        assert!((super::pinch_zoom(1., 0.1) - 1.1).abs() < 1e-9);
        assert_eq!(super::pinch_zoom(1.9, 0.5), 2.);
        assert_eq!(super::pinch_zoom(0.6, -0.5), 0.5);
    }

    #[test]
    fn rules_describe_like_main() {
        let mut r = new_rule("A1:A4".into());
        r.value1 = "4".into();
        assert_eq!(describe(&r), "Greater than 4");
        r.operator = "between".into();
        r.value2 = "9".into();
        assert_eq!(describe(&r), "Between 4 and 9");
        r.kind = "top10".into();
        r.rank = 10;
        r.percent = true;
        assert_eq!(describe(&r), "Top 10%");
        assert_eq!(named("Bold"), Some(SheetCmd::Bold));
        assert_eq!(named("Unknown"), None);
    }
}
