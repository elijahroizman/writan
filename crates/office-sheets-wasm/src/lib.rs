//! Excel workbooks and CSV files in the app, as WebAssembly: `SheetsDoc` opens bytes, draws
//! blocks of cells as display lists (JSON), takes editing commands and saves. Only Excel's and
//! CSV's readers and writers are linked.

mod command;

use office_core::model::ChartKind;
use office_core::model::{CellRef, Kind, Range};
use office_sheets::eval::DateOrder;
use office_sheets::view::{on_demand, FormatPatch, Found, PasteKind, SheetsView, TextRun};
use serde::Deserialize;
use serde_json::Value;
use wasm_bindgen::prelude::*;

use office_wasm::{byte_array, err, json, resolve_media, shared_bytes, Host, JsMeasurer};

#[wasm_bindgen]
pub struct SheetsDoc {
    view: SheetsView,
    host: Host,
    found: Found,
}

#[derive(Deserialize, Clone, Copy)]
struct R {
    r0: u32,
    c0: u32,
    r1: u32,
    c1: u32,
}

impl R {
    fn range(self) -> Range {
        Range {
            start: CellRef::new(self.r0.min(self.r1), self.c0.min(self.c1)),
            end: CellRef::new(self.r0.max(self.r1), self.c0.max(self.c1)),
        }
    }
}

/// `visible` in `Clear` and `Format` leaves the rows a filter hides as they are.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(crate) enum Cmd {
    Select {
        sheet: usize,
        anchor: (u32, u32),
        focus: (u32, u32),
    },
    Input {
        sheet: usize,
        row: u32,
        col: u32,
        text: String,
        in_place: Option<bool>,
    },
    Protect {
        sheet: usize,
        draft: Value,
    },
    SetRuns {
        sheet: usize,
        row: u32,
        col: u32,
        runs: Vec<TextRun>,
    },
    Clear {
        sheet: usize,
        range: R,
        visible: Option<bool>,
    },
    Cut {
        sheet: usize,
        range: R,
        move_id: String,
    },
    Format {
        sheet: usize,
        range: R,
        patch: Box<FormatPatch>,
        visible: Option<bool>,
    },
    BeginGroup,
    EndGroup,
    CopyFormat {
        sheet: usize,
        range: R,
        exact: Option<bool>,
    },
    PaintFormat {
        sheet: usize,
        range: R,
        look: String,
        exact: Option<bool>,
    },
    ColumnWidth {
        sheet: usize,
        col: u32,
        px: Option<f64>,
    },
    RowHeight {
        sheet: usize,
        row: u32,
        px: Option<f64>,
    },
    ShiftRows {
        sheet: usize,
        at: u32,
        n: i64,
    },
    DeleteVisibleRows {
        sheet: usize,
        from: u32,
        to: u32,
    },
    ShiftCols {
        sheet: usize,
        at: u32,
        n: i64,
    },
    HideLines {
        sheet: usize,
        rows: bool,
        from: u32,
        to: u32,
        hide: bool,
    },
    GroupLines {
        sheet: usize,
        rows: bool,
        from: u32,
        to: u32,
        group: bool,
    },
    FoldGroup {
        sheet: usize,
        rows: bool,
        level: u8,
        start: u32,
        fold: bool,
    },
    ShowLevels {
        sheet: usize,
        rows: bool,
        level: u8,
    },
    ClearOutline {
        sheet: usize,
    },
    SetSummary {
        sheet: usize,
        rows: bool,
        first: bool,
    },
    Freeze {
        sheet: usize,
        rows: u32,
        cols: u32,
    },
    RightToLeft {
        sheet: usize,
        on: bool,
    },
    SheetSize {
        sheet: usize,
        rows: u32,
        cols: u32,
    },
    PageSetup {
        sheet: usize,
        patch: Value,
    },
    Merge {
        sheet: usize,
        range: R,
    },
    AddSheet,
    RenameSheet {
        sheet: usize,
        name: String,
    },
    DeleteSheet {
        sheet: usize,
    },
    MoveSheet {
        from: usize,
        to: usize,
    },
    HideSheet {
        sheet: usize,
        hide: bool,
    },
    FitColumns {
        sheet: usize,
        from: u32,
        to: u32,
    },
    Paste {
        sheet: usize,
        range: R,
        text: String,
    },
    Autofill {
        sheet: usize,
        source: R,
        target: R,
    },
    AutofillDoubleClick {
        sheet: usize,
        source: R,
    },
    Undo,
    Redo,
    MarkSaved,
    SetEncoding {
        encoding: String,
    },
    Find {
        query: String,
    },
    ReplaceMatch {
        index: usize,
        text: String,
    },
    ReplaceAll {
        text: String,
    },
    AddChart {
        sheet: usize,
        range: R,
        kind: ChartKind,
        #[serde(default)]
        combine: bool,
        id: Option<String>,
    },
    SetChart {
        sheet: usize,
        index: usize,
        patch: Value,
    },
    MoveChart {
        sheet: usize,
        index: usize,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    },
    DeleteChart {
        sheet: usize,
        index: usize,
    },
    SetConditional {
        sheet: usize,
        id: Option<String>,
        rule: Value,
    },
    DeleteConditional {
        sheet: usize,
        id: String,
    },
    SetValidation {
        sheet: usize,
        range: R,
        rule: Value,
    },
    ClearValidation {
        sheet: usize,
        range: R,
    },
    Sort {
        sheet: usize,
        range: R,
        keys: Value,
        header: Option<bool>,
    },
    ToggleFilter {
        sheet: usize,
        range: R,
    },
    SetFilter {
        sheet: usize,
        row: u32,
        col: u32,
        off: Option<Vec<String>>,
        condition: Option<Value>,
    },
    ClearFilter {
        sheet: usize,
        row: u32,
        col: u32,
    },
    ReapplyFilter {
        sheet: usize,
        row: u32,
        col: u32,
    },
    CreateTable {
        sheet: usize,
        range: R,
    },
    RenameTable {
        name: String,
        to: String,
    },
    /// A table's alt text, by its name.
    TableAltText {
        name: String,
        alt: office_core::drawing::AltText,
    },
    Comment {
        sheet: usize,
        op: Value,
    },
    SetLink {
        sheet: usize,
        range: R,
        address: Option<String>,
    },
    LinkTyped {
        sheet: usize,
        row: u32,
        col: u32,
    },
    CutWent {
        move_id: String,
    },
    LinkTip {
        sheet: usize,
        row: u32,
        col: u32,
        tip: String,
    },
}

fn date_order(order: &str) -> DateOrder {
    match order {
        "dmy" => DateOrder::Dmy,
        "ymd" => DateOrder::Ymd,
        _ => DateOrder::Mdy,
    }
}

#[wasm_bindgen]
impl SheetsDoc {
    /// Opens a workbook or CSV file (`name` says which), or makes a new one when `bytes` is empty
    /// (`csv` in the name for a CSV file).
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: js_sys::Uint8Array, name: &str, host: Host, now: Option<f64>, order: Option<String>) -> Result<SheetsDoc, JsError> {
        let order = order.as_deref().map(date_order);
        let csv = name.to_ascii_lowercase().ends_with(".csv") || name.to_ascii_lowercase().ends_with(".tsv");
        let bytes = shared_bytes(&bytes);
        let empty = bytes.is_empty();
        let mut view = if empty {
            let mut v = SheetsView::blank(if csv { Kind::Csv } else { Kind::Sheets });
            if let Some(order) = order {
                v.set_date_order(order);
            }
            if let Some(n) = now {
                v.set_now(n);
            }
            v
        } else {
            SheetsView::open_with_locale_arc(bytes, name, now, order).map_err(err)?
        };
        if view.kind == Kind::Csv && !empty {
            view.fit_columns(&mut JsMeasurer(&host), 0);
        }
        Ok(SheetsDoc { view, host, found: Found::default() })
    }

    /// The order this computer writes dates in: `dmy`, `ymd` or `mdy`, for reading text as a
    /// date in formulas when the workbook's own date formats don't say.
    #[wasm_bindgen(js_name = setDateOrder)]
    pub fn set_date_order(&mut self, order: &str) {
        self.view.set_date_order(date_order(order));
    }

    #[wasm_bindgen(js_name = exportCsv)]
    pub fn export_csv(&mut self) -> Result<Option<js_sys::Uint8Array>, JsError> {
        Ok(self.view.export_csv().map_err(err)?.map(|bytes| byte_array(&bytes)))
    }

    #[wasm_bindgen(js_name = exportMarkdown)]
    pub fn export_markdown(&self) -> Result<Option<js_sys::Uint8Array>, JsError> {
        Ok(self.view.export_markdown().map_err(err)?.map(|s| byte_array(s.as_bytes())))
    }

    /// The parts of a sheet to print, as `[firstRow, firstCol, endRow, endCol, endFilledCol,
    /// textPt]` each (ends excluded).
    #[wasm_bindgen(js_name = printRanges)]
    pub fn print_ranges(&mut self, sheet: usize, host: &Host) -> String {
        let ranges = self.view.print_ranges(&mut JsMeasurer(host), sheet);
        let row = |p: &office_sheets::view::PrintRange| {
            let (r, n) = (p.range, f64::from);
            [n(r.start.row), n(r.start.col), n(r.end.row + 1), n(r.end.col + 1), n(p.filled + 1), p.text]
        };
        json(&ranges.iter().map(row).collect::<Vec<_>>())
    }

    /// How a sheet goes on paper (see `PageSetup`).
    #[wasm_bindgen(js_name = pageSetup)]
    pub fn page_setup(&self, sheet: usize) -> String {
        json(&self.view.page_setup(sheet))
    }

    /// A page's header or footer, `width` pixels across: `{ height, items }`. `place` is a
    /// `HeaderPlace` and `fields` are `PageFields`, as JSON.
    #[wasm_bindgen(js_name = headerItems)]
    pub fn header_items(&mut self, sheet: usize, place: &str, fields: &str, width: f64, host: &Host) -> Result<String, JsError> {
        on_demand::header_items_from_json(&mut self.view, &mut JsMeasurer(host), sheet, place, fields, width).map_err(err)
    }

    /// The font of the workbook's normal text: `{ name, size }`.
    #[wasm_bindgen(js_name = normalFont)]
    pub fn normal_font(&self) -> String {
        let (name, size) = self.view.normal_font();
        json(&serde_json::json!({ "name": name, "size": size }))
    }

    /// Adds a picture for a sheet , and gives the id that puts it in.
    #[wasm_bindgen(js_name = addSheetPicture)]
    pub fn add_sheet_picture(&mut self, content_type: &str, bytes: &[u8]) -> String {
        self.view.add_sheet_picture(content_type, bytes)
    }

    /// Adds a picture for a header or footer, and gives the id a page setup names it by.
    #[wasm_bindgen(js_name = addHeaderPicture)]
    pub fn add_header_picture(&mut self, content_type: &str, bytes: &[u8]) -> String {
        self.view.add_header_picture(content_type, bytes)
    }

    /// A sheet's comments as they're listed after its pages, `width` by `height` pixels each: the items of each page.
    #[wasm_bindgen(js_name = commentPages)]
    pub fn comment_pages(&mut self, sheet: usize, width: f64, height: f64, host: &Host) -> String {
        json(&self.view.comment_pages(&mut JsMeasurer(host), sheet, width, height))
    }

    /// The notes that always show, as items in the sheet's pixels.
    #[wasm_bindgen(js_name = shownNotes)]
    pub fn shown_notes(&mut self, sheet: usize, host: &Host) -> String {
        json(&self.view.shown_notes(&mut JsMeasurer(host), sheet))
    }

    /// A paint style like `style`, in black.
    #[wasm_bindgen(js_name = blackStyle)]
    pub fn black_style(&mut self, style: u32) -> u32 {
        self.view.black_style(style)
    }

    /// The paint style of the workbook's normal text.
    #[wasm_bindgen(js_name = normalStyle)]
    pub fn normal_style(&mut self) -> u32 {
        self.view.normal_style()
    }

    #[wasm_bindgen(js_name = canPrintPages)]
    pub fn can_print_pages(&self) -> bool {
        self.view.can_print_pages()
    }

    /// The cells of rows `r0..r1` that show in columns `c0..c1`, packed for the PDF writer as
    /// `[bytes, styleIds]`, or `undefined` where the full export path is needed. Measured with the print host so bulk
    /// measurement doesn't evict the editor's widths.
    #[wasm_bindgen(js_name = printPage)]
    #[allow(clippy::too_many_arguments)]
    pub fn print_page(&mut self, sheet: usize, r0: u32, r1: u32, c0: u32, c1: u32, gridlines: bool, host: &Host) -> Option<js_sys::Array> {
        let mut m = JsMeasurer(host);
        let (bytes, used) = self.view.print_page(&mut m, sheet, r0..r1, c0..c1, gridlines)?;
        let out = js_sys::Array::new();
        out.push(&byte_array(&bytes));
        out.push(&js_sys::Uint32Array::from(used.as_slice()));
        Some(out)
    }

    /// The sheets: `[{ name, hidden, veryHidden }]`.
    pub fn sheets(&self) -> String {
        #[derive(serde::Serialize)]
        struct SheetMeta<'a> {
            name: &'a str,
            hidden: bool,
            #[serde(skip_serializing_if = "std::ops::Not::not", rename = "veryHidden")]
            very_hidden: bool,
        }
        let very: Vec<&str> = self.view.very_hidden();
        let sheets = self.view.sheets().iter();
        let out: Vec<_> = sheets
            .map(|s| SheetMeta { name: &s.name, hidden: s.hidden, very_hidden: s.hidden && very.contains(&s.name.as_str()) })
            .collect();
        json(&out)
    }

    /// A sheet's columns and rows: counts, default sizes and the ones with their own.
    pub fn grid(&mut self, sheet: usize) -> String {
        json(self.view.grid(sheet))
    }

    /// Draws rows `r0..r1`, columns `c0..c1` of a sheet: `{ items, styles }` in grid pixels, with the
    /// lines between cells or without, or as the sheet shows them.
    #[allow(clippy::too_many_arguments)]
    pub fn paint(&mut self, sheet: usize, r0: u32, r1: u32, c0: u32, c1: u32, gridlines: Option<bool>, errors: Option<String>) -> String {
        #[derive(serde::Serialize)]
        struct PaintOut<'a> {
            items: &'a [office_engine::display::Item],
            styles: &'a [office_engine::style::PaintStyle],
        }
        let mut m = JsMeasurer(&self.host);
        let p = match gridlines {
            Some(on) => {
                let errors = errors.and_then(|e| serde_json::from_value(e.into()).ok()).unwrap_or_default();
                self.view.paint_inner(&mut m, sheet, r0..r1, c0..c1, on, errors)
            }
            None => self.view.paint(&mut m, sheet, r0, r1, c0, c1),
        };
        let styles = self.view.new_styles();
        json(&PaintOut { items: &p.items, styles: &styles })
    }

    /// Ordered text cells and escaped decorations for the live grid.
    #[wasm_bindgen(js_name = paintGrid)]
    pub fn paint_grid(&mut self, sheet: usize, r0: u32, r1: u32, c0: u32, c1: u32, prefix: &str) -> String {
        let mut m = JsMeasurer(&self.host);
        self.view.paint_grid(&mut m, sheet, r0..r1, c0..c1, prefix)
    }

    /// Returns any newly registered paint styles as a JSON array, or `""` if none were added.
    #[wasm_bindgen(js_name = takeNewStyles)]
    pub fn take_new_styles(&mut self) -> String {
        let styles = self.view.new_styles();
        if styles.is_empty() {
            String::new()
        } else {
            json(&styles)
        }
    }

    /// Sets cell input directly without JSON command round-tripping. `in_place` says the cell's own
    /// text was changed, not typed over.
    #[wasm_bindgen(js_name = inputCell)]
    pub fn input_cell(&mut self, sheet: usize, row: u32, col: u32, text: &str, in_place: bool) {
        match in_place {
            true => self.view.edit_input(sheet, CellRef::new(row, col), text),
            false => self.view.set_input(sheet, CellRef::new(row, col), text),
        }
    }

    /// The person started typing in a cell (see `SheetsView::typing_started`).
    #[wasm_bindgen(js_name = typingStarted)]
    pub fn typing_started(&mut self, sheet: usize, row: u32, col: u32) {
        self.view.typing_started(sheet, CellRef::new(row, col));
    }

    #[wasm_bindgen(js_name = typingEnded)]
    pub fn typing_ended(&mut self) {
        self.view.typing_ended();
    }

    /// Where the cell being typed in is, when someone moved it since the last call, and what
    /// `text` typed in it, and what the cell said before (`original`), say now:
    /// `{ at: [sheet, row, col] | null, text, original }`, `at` null when the cell was deleted.
    #[wasm_bindgen(js_name = typingMoved)]
    pub fn typing_moved(&mut self, text: &str, original: &str) -> Option<String> {
        let (at, [text, original]) = self.view.typing_moved([text, original])?;
        let at = at.map(|(sheet, at)| (sheet, at.row, at.col));
        Some(serde_json::json!({ "at": at, "text": text, "original": original }).to_string())
    }

    /// A font as CSS, with what stands in for it where it isn't installed.
    #[wasm_bindgen(js_name = cssFamily)]
    pub fn css_family(&self, font: &str) -> String {
        office_engine::style::css_family(font)
    }

    /// How a cell's text looks, and its parts if they look different.
    #[wasm_bindgen(js_name = cellText)]
    pub fn cell_text(&self, sheet: usize, row: u32, col: u32) -> String {
        json(&self.view.cell_text(sheet, CellRef::new(row, col)))
    }

    /// Updates the selection directly without JSON command round-tripping.
    #[wasm_bindgen(js_name = selectCell)]
    pub fn select_cell(&mut self, sheet: usize, ar: u32, ac: u32, fr: u32, fc: u32) {
        self.view.pick(sheet, (ar, ac), (fr, fc));
    }

    /// The theme's colors to pick from, `[[name, "#rrggbb"], …]`.
    #[wasm_bindgen(js_name = themeColors)]
    pub fn theme_colors(&self) -> String {
        json(&self.view.theme_colors())
    }

    /// The number formats the workbook has of its own.
    #[wasm_bindgen(js_name = numberFormats)]
    pub fn number_formats(&self) -> String {
        json(&self.view.own_number_formats())
    }

    /// Changes when there are more of them.
    #[wasm_bindgen(js_name = numberFormatCount)]
    pub fn number_format_count(&self) -> usize {
        self.view.number_format_count()
    }

    /// A sheet's conditional formatting rules, highest priority first (see `RuleView`).
    #[wasm_bindgen(js_name = conditionalRules)]
    pub fn conditional_rules(&self, sheet: usize) -> String {
        json(&self.view.conditional_rules(sheet))
    }

    /// A sheet's comments and notes, by row and column (see `CommentView`), or `undefined` when they're what
    /// this gave last.
    #[wasm_bindgen(js_name = newComments)]
    pub fn new_comments(&mut self, sheet: usize) -> Option<String> {
        self.view.new_comments(sheet).map(|c| json(&c))
    }

    /// Where in the workbook `place` is, such as `Sheet2!A1` or a name, for a link on `sheet`:
    /// `[sheet, r0, c0, r1, c1]`, or empty when there's no such place.
    #[wasm_bindgen(js_name = findPlace)]
    pub fn find_place(&self, sheet: usize, place: &str) -> Vec<u32> {
        let found = self.view.find_place(sheet, place);
        found.map_or_else(Vec::new, |(s, r)| vec![s as u32, r.start.row, r.start.col, r.end.row, r.end.col])
    }

    /// A comment is being written for a cell, followed until [`Self::draft_ended`].
    #[wasm_bindgen(js_name = draftStarted)]
    pub fn draft_started(&mut self, sheet: usize, row: u32, col: u32) {
        self.view.draft_comment(Some((sheet, CellRef::new(row, col))));
    }

    #[wasm_bindgen(js_name = draftEnded)]
    pub fn draft_ended(&mut self) {
        self.view.draft_comment(None);
    }

    /// Where that cell is: `[sheet, row, col]`, or empty when it was deleted.
    #[wasm_bindgen(js_name = draftCell)]
    pub fn draft_cell(&self) -> Vec<u32> {
        self.view.draft_place().and_then(|(sheet, at)| at.map(|at| vec![sheet as u32, at.row, at.col])).unwrap_or_default()
    }

    /// A sheet's tables: `[{ name, range, alt }]`.
    pub fn tables(&self, sheet: usize) -> String {
        json(&self.view.tables(sheet))
    }

    /// A sheet's charts as the app draws them (see `ChartView`).
    pub fn charts(&mut self, sheet: usize) -> String {
        json(&self.view.charts(sheet))
    }

    /// Monotonic version of `sheet`'s charts; stays constant across unrelated cell edits.
    #[wasm_bindgen(js_name = chartsRevision)]
    pub fn charts_revision(&self, sheet: usize) -> f64 {
        self.view.charts_revision(sheet) as f64
    }

    /// A sheet's pictures as the app draws them: `{ x, y, w, h, media, front, crop, name }`. Without
    /// `media`, it's a shape or control ([`Self::shapes_html`]).
    pub fn pictures(&mut self, sheet: usize) -> String {
        json(&self.view.pictures(sheet))
    }

    /// What a sheet's shapes and controls show: `[[place in pictures, html], …]`. `media_cb` gives
    /// the URL of a picture in one.
    #[wasm_bindgen(js_name = shapesHtml)]
    pub fn shapes_html(&mut self, sheet: usize, prefix: &str, media_cb: &js_sys::Function) -> String {
        let mut m = JsMeasurer(&self.host);
        json(&self.view.shapes_html(&mut m, sheet, prefix, &mut |id| resolve_media(media_cb, id)))
    }

    /// The same as display lists, for a PDF: `{ shapes: [[place, items], …], styles }`.
    #[wasm_bindgen(js_name = paintShapes)]
    pub fn paint_shapes(&mut self, sheet: usize) -> String {
        let mut m = JsMeasurer(&self.host);
        let shapes = self.view.paint_shapes(&mut m, sheet);
        json(&serde_json::json!({ "shapes": shapes, "styles": self.view.new_styles() }))
    }

    /// A picture's bytes, by media id.
    pub fn media(&self, id: &str) -> Option<js_sys::Uint8Array> {
        self.view.media(id).map(|(b, _)| byte_array(&b))
    }

    /// A picture's media type.
    #[wasm_bindgen(js_name = mediaType)]
    pub fn media_type(&self, id: &str) -> Option<String> {
        self.view.media_type(id).map(str::to_string)
    }

    /// A cell as the formula bar and inspector see it.
    pub fn cell(&self, sheet: usize, row: u32, col: u32) -> String {
        json(&self.view.cell_info(sheet, CellRef::new(row, col)))
    }

    /// For the layout check: `{ numbers, broken }` on a sheet, each `[[row, col, text], …]`:
    /// text that reads as a number, and formulas that refer to a cell that's gone. At most
    /// `limit` of each.
    #[wasm_bindgen(js_name = checkCells)]
    pub fn check_cells(&self, sheet: usize, limit: usize) -> String {
        json(&self.view.check_cells(sheet, limit))
    }

    /// The count, sum and average of a range's cells (see `Stats`).
    pub fn stats(&self, sheet: usize, r0: u32, c0: u32, r1: u32, c1: u32) -> String {
        json(&self.view.stats(sheet, cells(r0, c0, r1, c1)))
    }

    /// Where Ctrl and an arrow key go from a cell, as `[row, col]`.
    pub fn edge(&mut self, sheet: usize, row: u32, col: u32, down: i32, right: i32) -> Vec<u32> {
        let to = self.view.edge(sheet, CellRef::new(row, col), down, right);
        vec![to.row, to.col]
    }

    /// For the layout check: the charts on a sheet that cover filled cells, each
    /// `{ index, cells: "D3:D9", row, col, x }`, where `x` is how far right it covers none.
    #[wasm_bindgen(js_name = coveringCharts)]
    pub fn covering_charts(&mut self, sheet: usize) -> String {
        json(&self.view.covering_charts(sheet))
    }

    /// What the filter menu shows for a header cell (see `FilterColumn`), or `null` if it has none.
    #[wasm_bindgen(js_name = filterColumn)]
    pub fn filter_column(&self, sheet: usize, row: u32, col: u32) -> String {
        json(&self.view.filter_column(sheet, CellRef::new(row, col)))
    }

    /// What sorting a range would sort: `{ range, header, columns }`, or `{ error }`.
    #[wasm_bindgen(js_name = sortPlan)]
    pub fn sort_plan(&self, sheet: usize, r0: u32, c0: u32, r1: u32, c1: u32) -> String {
        match self.view.sort_plan(sheet, cells(r0, c0, r1, c1)) {
            Ok(plan) => json(&plan),
            Err(e) => json(&serde_json::json!({ "error": e })),
        }
    }

    /// Why typing `text` into a cell would be refused by its data validation, as
    /// `{ style, title, message }`, `{ deferred: true }` if validation needs the on-demand
    /// evaluator before it can decide, or `null` when it's taken.
    pub fn validate(&self, sheet: usize, row: u32, col: u32, text: &str, in_place: bool, parts: Option<bool>) -> String {
        let at = CellRef::new(row, col);
        if self.view.has_deferred_eval() && self.view.has_validation(sheet, at) {
            return r#"{"deferred":true}"#.into();
        }
        let prev = on_demand::take_deferred_call();
        let out = self.view.refusal(sheet, at, text, in_place, parts);
        let deferred = on_demand::take_deferred_call();
        if prev {
            on_demand::mark_deferred_call();
        }
        if deferred {
            return r#"{"deferred":true}"#.into();
        }
        json(&out)
    }

    /// `{ sheet, anchor, focus, canUndo, canRedo, dirty, csv, encoding, encodings, circular }`:
    /// a CSV file's encoding and those it can be read in, and the formulas in a circular reference
    /// as `{ sheet, row, col }`.
    pub fn state(&self) -> String {
        let s = self.view.selection();
        let (encoding, encodings) = self.view.encodings().unzip();
        json(&serde_json::json!({
            "sheet": s.sheet,
            "anchor": s.anchor,
            "focus": s.focus,
            "canUndo": self.view.can_undo(),
            "canRedo": self.view.can_redo(),
            "dirty": self.view.is_dirty(),
            "csv": self.view.kind == Kind::Csv,
            "encoding": encoding.map(|e| e.name()),
            "encodings": encodings.unwrap_or_default().iter().map(|e| e.name()).collect::<Vec<_>>(),
            "circular": self
                .view
                .circular()
                .iter()
                .map(|(s, c)| serde_json::json!({ "sheet": s, "row": c.row, "col": c.col }))
                .collect::<Vec<_>>(),
        }))
    }

    /// Asks something of the workbook's pivot tables, or changes one: JSON both ways (see
    /// `office_sheets::view::pivot::ask`). Empty while the module's second file isn't here.
    pub fn pivot(&mut self, ask: &str) -> String {
        self.view.pivot(&mut JsMeasurer(&self.host), ask)
    }

    /// The names someone gave ranges and formulas (see `names::Name`).
    #[wasm_bindgen(js_name = definedNames)]
    pub fn defined_names(&self) -> String {
        json(&self.view.names_shown())
    }

    /// What a sheet lets people do, if it's protected.
    pub fn protection(&self, sheet: usize) -> Option<String> {
        self.view.protection(sheet).map(|p| json(&p))
    }

    /// Whether a range has a locked cell on a protected sheet.
    #[wasm_bindgen(js_name = lockedIn)]
    pub fn locked_in(&self, sheet: usize, r0: u32, c0: u32, r1: u32, c1: u32) -> bool {
        self.view.locked_in(sheet, cells(r0, c0, r1, c1))
    }

    /// What there is to check the password of a sheet's protection with.
    #[wasm_bindgen(js_name = passwordCheck)]
    pub fn password_check(&self, sheet: usize) -> Option<String> {
        self.view.password_check(sheet).map(|c| json(&c))
    }

    /// Whether a range has some (1) or all (2) of a pivot table's cells, or none (0).
    #[wasm_bindgen(js_name = pivotIn)]
    pub fn pivot_in(&self, sheet: usize, r0: u32, c0: u32, r1: u32, c1: u32) -> u8 {
        self.view.pivot_in(sheet, cells(r0, c0, r1, c1))
    }

    /// The cells whose content merging a range would drop: each one's row and column, and what it holds.
    #[wasm_bindgen(js_name = mergeDrops)]
    pub fn merge_drops(&self, sheet: usize, r0: u32, c0: u32, r1: u32, c1: u32) -> String {
        let drops = self.view.merge_drops(sheet, cells(r0, c0, r1, c1));
        let held = self.view.stored(sheet, &drops);
        json(&drops.iter().zip(held).map(|(at, held)| (at.row, at.col, held)).collect::<Vec<_>>())
    }

    /// The outline of each preset shape in a box `w` by `h` pixels, `{ name: [[path, filled, drawn]] }`, for
    /// choosing one.
    #[wasm_bindgen(js_name = shapeOutlines)]
    pub fn shape_outlines(&self, w: f64, h: f64) -> Option<String> {
        on_demand::shape_outlines(w, h)
    }

    /// Whether any sheet has a picture or shape that can be changed.
    #[wasm_bindgen(js_name = hasShapes)]
    pub fn has_shapes(&self) -> bool {
        self.view.has_shapes()
    }

    /// Whether any sheet has a sparkline.
    #[wasm_bindgen(js_name = hasSparks)]
    pub fn has_sparks(&self) -> bool {
        (0..self.view.sheets().len()).any(|i| self.view.has_sparks(i))
    }

    /// Whether the workbook has slicers or timelines.
    #[wasm_bindgen(js_name = hasSlicers)]
    pub fn has_slicers(&self) -> bool {
        self.view.has_slicers()
    }

    /// Whether inserting `n` rows or columns at `at`, or deleting them for less than 0, would split a pivot table.
    #[wasm_bindgen(js_name = splitsPivot)]
    pub fn splits_pivot(&self, sheet: usize, rows: bool, at: u32, n: i32) -> bool {
        self.view.splits_pivot(sheet, rows, at, n.into())
    }

    /// Has everything drawn again: what draws some of it has loaded.
    #[wasm_bindgen(js_name = drawAgain)]
    pub fn draw_again(&mut self) {
        self.view.draw_again();
    }

    /// Goes up with every change.
    pub fn revision(&self) -> f64 {
        self.view.revision() as f64
    }

    /// Goes up when column widths, row heights, or sheet bounds change.
    #[wasm_bindgen(js_name = gridRevision)]
    pub fn grid_revision(&self) -> f64 {
        self.view.grid_revision() as f64
    }

    /// A range as clipboard data: its text, and the spreadsheet data as JSON if it has any. Both
    /// go to the page as they are, since a big copy is slow to quote and read again.
    #[wasm_bindgen(js_name = copyCells)]
    #[allow(clippy::too_many_arguments)]
    pub fn copy_cells(&self, sheet: usize, r0: u32, c0: u32, r1: u32, c1: u32, move_id: Option<String>) -> js_sys::Array {
        let (text, clipboard) = self.view.copy(sheet, cells(r0, c0, r1, c1), move_id.as_deref());
        let clipboard = clipboard.map_or(JsValue::NULL, |c| json(&c).into());
        js_sys::Array::of2(&text.into(), &clipboard)
    }

    /// Says which folder the workbook is in, for the links on copied cells that count from there.
    #[wasm_bindgen(js_name = setFolder)]
    pub fn set_folder(&mut self, folder: Option<String>) {
        self.view.folder = folder;
    }

    /// Pastes what [`Self::copy_cells`] gave, or text from elsewhere. Gives the id of a cut from another workbook
    /// that took its links and comments along.
    #[wasm_bindgen(js_name = pasteCells)]
    #[allow(clippy::too_many_arguments)]
    pub fn paste_cells(
        &mut self,
        sheet: usize,
        r0: u32,
        c0: u32,
        r1: u32,
        c1: u32,
        text: &str,
        clipboard: Option<String>,
        values: bool,
    ) -> Option<String> {
        let clipboard = clipboard.as_deref().and_then(|data| serde_json::from_str(data).ok());
        if clipboard.is_none() && text.is_empty() {
            return None;
        }
        let kind = if values { PasteKind::Values } else { PasteKind::All };
        self.view.paste_as(sheet, cells(r0, c0, r1, c1), text, clipboard, kind)
    }

    /// The last of the `rows` rows that a block pasted from `row` on goes to.
    #[wasm_bindgen(js_name = pasteEnd)]
    pub fn paste_end(&self, sheet: usize, row: u32, rows: u32) -> u32 {
        self.view.paste_end(sheet, row, rows)
    }

    /// Whether a filter is in the way of the cells cut as `move_id` there.
    #[wasm_bindgen(js_name = cutMeetsFilter)]
    pub fn cut_meets_filter(&self, sheet: usize, r0: u32, c0: u32, r1: u32, c1: u32, move_id: &str) -> bool {
        self.view.cut_meets_filter(sheet, cells(r0, c0, r1, c1), move_id)
    }

    /// What links find each of a sheet's charts by.
    #[wasm_bindgen(js_name = knownCharts)]
    pub fn known_charts(&self, sheet: usize) -> String {
        json(&self.view.known_charts(sheet))
    }

    /// Evaluated display text and styling for a range (e.g. `A1:C5`) on `sheet`, for linked tables.
    #[wasm_bindgen(js_name = rangeSnapshot)]
    pub fn range_snapshot(&self, sheet: usize, range_a1: &str) -> String {
        let out = Range::parse(range_a1).and_then(|r| self.view.range_snapshot(sheet, r));
        json(&out)
    }

    #[wasm_bindgen(js_name = fontsChanged)]
    pub fn fonts_changed(&mut self) {
        self.view.fonts_changed();
    }

    /// The `find` command, for typing in a big workbook: three numbers for each match, its sheet,
    /// row and column.
    #[wasm_bindgen(js_name = findCells)]
    pub fn find_cells(&mut self, query: &str) -> js_sys::Uint32Array {
        const CHUNK: usize = 1024;
        self.view.find_again(&mut self.found, query);
        let out = js_sys::Uint32Array::new_with_length(self.found.cells.len() as u32 * 3);
        let mut part = Vec::with_capacity(CHUNK * 3);
        for (i, cells) in self.found.cells.chunks(CHUNK).enumerate() {
            part.clear();
            part.extend(cells.iter().flat_map(|(sheet, at)| [*sheet as u32, at.row, at.col]));
            let from = (i * CHUNK * 3) as u32;
            out.subarray(from, from + part.len() as u32).copy_from(&part);
        }
        out
    }

    /// Whether the workbook as opened needs `office_sheets_on_demand.wasm` right away.
    #[wasm_bindgen(js_name = needsOnDemand)]
    pub fn needs_on_demand(&self) -> bool {
        on_demand::needed(&self.view)
    }

    /// Whether any formula cell in this workbook is waiting on `office_sheets_on_demand.wasm`.
    #[wasm_bindgen(js_name = hasDeferredEval)]
    pub fn has_deferred_eval(&self) -> bool {
        self.view.has_deferred_eval()
    }

    pub fn command(&mut self, cmd: &str) -> Result<String, JsError> {
        let cmd: Cmd = command::read(cmd).map_err(err)?;
        let no_change = matches!(
            cmd,
            Cmd::Select { .. }
                | Cmd::Protect { .. }
                | Cmd::Undo
                | Cmd::Redo
                | Cmd::BeginGroup
                | Cmd::EndGroup
                | Cmd::CopyFormat { .. }
                | Cmd::Cut { .. }
                | Cmd::Find { .. }
                | Cmd::MarkSaved
                | Cmd::CutWent { .. }
        );
        let takes_away =
            matches!(cmd, Cmd::ShiftRows { .. } | Cmd::ShiftCols { .. } | Cmd::DeleteVisibleRows { .. } | Cmd::DeleteSheet { .. });
        let host = &self.host;
        let found = &mut self.found;
        let out = if no_change {
            run_cmd(&mut self.view, host, found, cmd)
        } else {
            on_demand::with_slicers(&mut self.view, takes_away, |v| run_cmd(v, host, found, cmd))
        }
        .map_err(err)?;
        Ok(json(&out))
    }
}

fn run_cmd(v: &mut SheetsView, host: &Host, found: &mut Found, cmd: Cmd) -> Result<serde_json::Value, String> {
    Ok(match cmd {
        Cmd::Select { sheet, anchor, focus } => {
            v.pick(sheet, anchor, focus);
            serde_json::Value::Null
        }
        Cmd::Input { sheet, row, col, text, in_place: Some(true) } => {
            v.edit_input(sheet, CellRef::new(row, col), &text);
            serde_json::Value::Null
        }
        Cmd::Input { sheet, row, col, text, .. } => {
            v.set_input(sheet, CellRef::new(row, col), &text);
            serde_json::Value::Null
        }
        Cmd::Clear { sheet, range, visible: Some(true) } => {
            v.clear_visible(sheet, range.range());
            serde_json::Value::Null
        }
        Cmd::Clear { sheet, range, .. } => {
            v.clear(sheet, range.range());
            serde_json::Value::Null
        }
        Cmd::Format { sheet, range, patch, visible: Some(true) } => {
            v.format_visible(sheet, range.range(), &patch);
            serde_json::Value::Null
        }
        Cmd::Format { sheet, range, patch, .. } => {
            v.format(sheet, range.range(), &patch);
            serde_json::Value::Null
        }
        Cmd::BeginGroup => {
            v.begin_group();
            serde_json::Value::Null
        }
        Cmd::EndGroup => {
            v.end_group();
            serde_json::Value::Null
        }
        Cmd::Undo => serde_json::json!(v.undo()),
        Cmd::Redo => serde_json::json!(v.redo()),
        Cmd::MarkSaved => {
            v.mark_saved();
            serde_json::Value::Null
        }
        cmd @ (Cmd::Cut { .. }
        | Cmd::SetRuns { .. }
        | Cmd::Paste { .. }
        | Cmd::CutWent { .. }
        | Cmd::CopyFormat { .. }
        | Cmd::PaintFormat { .. }) => run_cell_cmd(v, cmd),
        cmd @ (Cmd::ColumnWidth { .. }
        | Cmd::RowHeight { .. }
        | Cmd::ShiftRows { .. }
        | Cmd::DeleteVisibleRows { .. }
        | Cmd::ShiftCols { .. }
        | Cmd::Freeze { .. }
        | Cmd::RightToLeft { .. }
        | Cmd::SheetSize { .. }
        | Cmd::Merge { .. }
        | Cmd::AddSheet
        | Cmd::RenameSheet { .. }
        | Cmd::DeleteSheet { .. }
        | Cmd::MoveSheet { .. }
        | Cmd::HideSheet { .. }
        | Cmd::FitColumns { .. }
        | Cmd::SetEncoding { .. }) => run_sheet_cmd(v, host, cmd),
        cmd @ (Cmd::Find { .. } | Cmd::ReplaceMatch { .. } | Cmd::ReplaceAll { .. }) => run_find_cmd(v, found, cmd),
        cmd => return run_feature_cmd(v, cmd),
    })
}

#[inline(never)]
fn run_cell_cmd(v: &mut SheetsView, cmd: Cmd) -> serde_json::Value {
    match cmd {
        Cmd::Cut { sheet, range, move_id } => v.cut(sheet, range.range(), move_id),
        Cmd::SetRuns { sheet, row, col, runs } => v.set_runs(sheet, CellRef::new(row, col), &runs),
        Cmd::Paste { sheet, range, text } if !text.is_empty() => v.paste(sheet, range.range(), &text, None),
        Cmd::Paste { .. } => {}
        Cmd::CutWent { move_id } => v.cut_went(&move_id),
        Cmd::CopyFormat { sheet, range, exact } => return serde_json::json!(v.copy_format(sheet, range.range(), exact == Some(true))),
        Cmd::PaintFormat { sheet, range, look, exact } => {
            return serde_json::json!(v.paint_format(sheet, range.range(), &look, exact == Some(true)));
        }
        _ => {}
    }
    serde_json::Value::Null
}

#[inline(never)]
fn run_sheet_cmd(v: &mut SheetsView, host: &Host, cmd: Cmd) -> serde_json::Value {
    match cmd {
        Cmd::ColumnWidth { sheet, col, px } => v.around_shapes(sheet, |v| v.set_column_width(sheet, col, px)),
        Cmd::RowHeight { sheet, row, px } => v.around_shapes(sheet, |v| v.set_row_height(sheet, row, px)),
        Cmd::ShiftRows { sheet, at, n } => v.around_shapes(sheet, |v| v.shift_rows(sheet, at, n)),
        Cmd::DeleteVisibleRows { sheet, from, to } => v.around_shapes(sheet, |v| v.delete_visible_rows(sheet, from..=to)),
        Cmd::ShiftCols { sheet, at, n } => v.around_shapes(sheet, |v| v.shift_cols(sheet, at, n)),
        Cmd::Freeze { sheet, rows, cols } => return refused(v.freeze(sheet, rows, cols)),
        Cmd::RightToLeft { sheet, on } => return refused(v.set_rtl(sheet, on)),
        Cmd::SheetSize { sheet, rows, cols } => v.set_sheet_size(sheet, rows, cols),
        Cmd::Merge { sheet, range } => v.toggle_merge(sheet, range.range()),
        Cmd::AddSheet => v.add_sheet(),
        Cmd::RenameSheet { sheet, name } => v.rename_sheet(sheet, &name),
        Cmd::DeleteSheet { sheet } => v.delete_sheet(sheet),
        Cmd::MoveSheet { from, to } => v.move_sheet(from, to),
        Cmd::HideSheet { sheet, hide } => v.hide_sheet(sheet, hide),
        Cmd::FitColumns { sheet, from, to } => {
            let host = &mut JsMeasurer(host);
            v.around_shapes(sheet, |v| v.fit_width(host, sheet, from, to));
        }
        Cmd::SetEncoding { encoding } => {
            let chosen = v.encodings().and_then(|(_, all)| all.iter().find(|e| e.name() == encoding));
            if let Some(&chosen) = chosen {
                let out = refused(v.set_encoding(chosen));
                v.fit_columns(&mut JsMeasurer(host), 0);
                return out;
            }
        }
        _ => {}
    }
    serde_json::Value::Null
}

#[inline(never)]
fn run_find_cmd(v: &mut SheetsView, found: &mut Found, cmd: Cmd) -> serde_json::Value {
    match cmd {
        Cmd::Find { query } => {
            v.find_again(found, &query);
            serde_json::json!(found
                .cells
                .iter()
                .map(|(s, c)| serde_json::json!({ "sheet": s, "row": c.row, "col": c.col }))
                .collect::<Vec<_>>())
        }
        Cmd::ReplaceMatch { index, text } => {
            if let Some(m) = found.cells.get(index).copied() {
                v.replace(&[m], &found.query, &text);
            }
            serde_json::Value::Null
        }
        Cmd::ReplaceAll { text } => {
            let count = v.replace(&found.cells, &found.query, &text);
            serde_json::json!(count)
        }
        _ => serde_json::Value::Null,
    }
}

#[inline(never)]
fn run_feature_cmd(v: &mut SheetsView, cmd: Cmd) -> Result<serde_json::Value, String> {
    let to = if let Cmd::Autofill { target, .. } = &cmd { Some(target.range()) } else { None };
    Ok(match cmd {
        Cmd::Protect { sheet, draft } => refused(on_demand::protect_from_json(v, sheet, draft)?),
        Cmd::HideLines { sheet, rows, from, to, hide } => refused(v.around_shapes(sheet, |v| v.hide_lines(sheet, rows, from..=to, hide))),
        Cmd::GroupLines { sheet, rows, from, to, group } => refused(v.group_lines(sheet, rows, from..=to, group)),
        Cmd::FoldGroup { sheet, rows, level, start, fold } => {
            refused(v.around_shapes(sheet, |v| v.fold_group(sheet, rows, level, start, fold)))
        }
        Cmd::ShowLevels { sheet, rows, level } => refused(v.around_shapes(sheet, |v| v.show_levels(sheet, rows, level))),
        Cmd::ClearOutline { sheet } => refused(v.around_shapes(sheet, |v| v.clear_outline(sheet))),
        Cmd::SetSummary { sheet, rows, first } => refused(v.set_summary(sheet, rows, first)),
        Cmd::PageSetup { sheet, patch } => refused(on_demand::set_page_setup_from_json(v, sheet, patch)?),
        Cmd::Autofill { sheet, source, .. } | Cmd::AutofillDoubleClick { sheet, source } if v.fill_locked(sheet, source.range(), to) => {
            "locked".into()
        }
        Cmd::Autofill { sheet, source, target } => serde_json::json!(v.autofill(sheet, source.range(), target.range())),
        Cmd::AutofillDoubleClick { sheet, source } => serde_json::json!(v.autofill_double_click(sheet, source.range())),
        Cmd::AddChart { sheet, range, kind, combine, id } => serde_json::json!(v.add_chart_as(sheet, range.range(), kind, combine, id)),
        Cmd::SetChart { sheet, index, patch } => serde_json::json!(on_demand::set_chart_from_json(v, sheet, index, patch)?),
        Cmd::MoveChart { sheet, index, x, y, w, h } => {
            v.move_chart(sheet, index, x, y, w, h);
            serde_json::Value::Null
        }
        Cmd::DeleteChart { sheet, index } => {
            v.delete_chart(sheet, index);
            serde_json::Value::Null
        }
        Cmd::SetConditional { sheet, id, rule } => refused(on_demand::set_conditional_from_json(v, sheet, id.as_deref(), rule)?),
        Cmd::DeleteConditional { sheet, id } => refused(v.delete_conditional(sheet, &id)),
        Cmd::SetValidation { sheet, range, rule } => refused(on_demand::set_validation_from_json(v, sheet, range.range(), rule)?),
        Cmd::ClearValidation { sheet, range } => refused(v.clear_validation(sheet, range.range())),
        Cmd::Sort { sheet, range, keys, header } => refused(on_demand::sort_from_json(v, sheet, range.range(), keys, header)?),
        Cmd::ToggleFilter { sheet, range } => refused(v.around_shapes(sheet, |v| v.toggle_filter(sheet, range.range()))),
        Cmd::SetFilter { sheet, row, col, off, condition } => {
            refused(on_demand::set_filter_from_json(v, sheet, CellRef::new(row, col), &off.unwrap_or_default(), condition)?)
        }
        Cmd::ClearFilter { sheet, row, col } => refused(v.around_shapes(sheet, |v| v.clear_filter(sheet, CellRef::new(row, col)))),
        Cmd::ReapplyFilter { sheet, row, col } => refused(v.around_shapes(sheet, |v| v.reapply_filter(sheet, CellRef::new(row, col)))),
        Cmd::CreateTable { sheet, range } => match v.create_table(sheet, range.range()) {
            Ok(name) => serde_json::json!({ "name": name }),
            Err(e) => serde_json::json!({ "error": e }),
        },
        Cmd::SetLink { sheet, range, address } => refused(v.set_link(sheet, range.range(), address.as_deref())),
        Cmd::LinkTip { sheet, row, col, tip } => {
            v.set_link_tip(sheet, CellRef::new(row, col), &tip);
            serde_json::Value::Null
        }
        Cmd::LinkTyped { sheet, row, col } => {
            v.link_typed(sheet, &[CellRef::new(row, col)]);
            serde_json::Value::Null
        }
        Cmd::Comment { sheet, op } => refused(on_demand::comment_from_json(v, sheet, op)?),
        Cmd::RenameTable { name, to } => refused(v.rename_table(&name, &to)),
        Cmd::TableAltText { name, alt } => refused(v.set_alt_text(&name, &alt)),
        _ => serde_json::Value::Null,
    })
}

office_wasm::impl_wasm_doc_common!(SheetsDoc);

// ---- one range's history (office_sheets::view::history) ----

fn refused(result: Result<(), String>) -> serde_json::Value {
    match result {
        Ok(()) => serde_json::Value::Null,
        Err(e) => serde_json::json!({ "error": e }),
    }
}

fn cells(r0: u32, c0: u32, r1: u32, c1: u32) -> Range {
    R { r0, c0, r1, c1 }.range()
}

/// A hash of what's typed in a range of sheet `sheet` in a saved version's bytes (hex), equal
/// for ranges that say the same, or undefined if that version has no such sheet. `name` is the
/// file's name, which says whether it's CSV.
#[wasm_bindgen(js_name = rangeState)]
#[allow(clippy::too_many_arguments)]
pub fn range_state(bytes: &[u8], name: &str, sheet: &str, r0: u32, c0: u32, r1: u32, c1: u32) -> Result<Option<String>, JsError> {
    let state = office_sheets::view::history::range_state(bytes, name, sheet, cells(r0, c0, r1, c1)).map_err(err)?;
    Ok(state.map(|h| format!("{h:016x}")))
}

/// What a range of sheet `sheet` in a saved version's bytes shows, as rows of text (JSON), or
/// undefined if that version has no such sheet.
#[wasm_bindgen(js_name = rangeText)]
#[allow(clippy::too_many_arguments)]
pub fn range_text(bytes: &[u8], name: &str, sheet: &str, r0: u32, c0: u32, r1: u32, c1: u32) -> Result<Option<String>, JsError> {
    let rows = office_sheets::view::history::range_text(bytes, name, sheet, cells(r0, c0, r1, c1)).map_err(err)?;
    Ok(rows.map(|r| json(&r)))
}

#[wasm_bindgen]
impl SheetsDoc {
    /// `rangeState` for the workbook as it is now.
    #[wasm_bindgen(js_name = rangeHash)]
    pub fn range_hash(&self, sheet: &str, r0: u32, c0: u32, r1: u32, c1: u32) -> Option<String> {
        self.view.range_hash(sheet, cells(r0, c0, r1, c1)).map(|h| format!("{h:016x}"))
    }

    /// Puts a range of sheet `sheet` back as it is in a saved version's bytes (a file named
    /// `name`), as one change: `"done"`, `"same"`, or why it can't (`"notInVersion"`,
    /// `"notInDocument"`).
    #[wasm_bindgen(js_name = restoreRange)]
    #[allow(clippy::too_many_arguments)]
    pub fn restore_range(&mut self, bytes: &[u8], name: &str, sheet: &str, r0: u32, c0: u32, r1: u32, c1: u32) -> String {
        use office_sheets::view::history::RestoreError;
        match self.view.restore_range(bytes, name, sheet, cells(r0, c0, r1, c1)) {
            Ok(true) => "done",
            Ok(false) => "same",
            Err(RestoreError::NotInVersion) => "notInVersion",
            Err(RestoreError::NotInDocument) => "notInDocument",
        }
        .into()
    }
}

/// Whether the module's second file is here (`office_sheets::view::on_demand`).
#[wasm_bindgen(js_name = hasOnDemand)]
pub fn has_on_demand() -> bool {
    on_demand::is_here()
}

/// Whether something was drawn before the second file arrived: the app then loads it and draws the
/// sheet again.
#[wasm_bindgen(js_name = onDemandWanted)]
pub fn on_demand_wanted() -> bool {
    on_demand::wanted()
}

/// The app has started the second file. Only true once it has: calling into it would fail.
#[wasm_bindgen(js_name = onDemandArrived)]
pub fn on_demand_arrived() {
    on_demand::arrived();
}
