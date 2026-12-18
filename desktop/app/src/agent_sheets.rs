//! What an agent can do in a workbook, as main's `agents/sheets.ts`: read cells with their
//! formulas, write and clear cells, format them, size columns and rows, insert and delete rows
//! and columns, merge cells, add, edit, move and delete charts, and add, rename, move and delete
//! sheets.
use super::*;
use office_core::model::{CellRef, ChartGrouping, ChartKind, Range};
use office_sheets::view::{ChartPatch, ChartView, FormatPatch};

const CHART_KINDS: [&str; 7] = [
    "column", "bar", "line", "area", "pie", "doughnut", "scatter",
];

fn sheet_prop() -> Value {
    json!({ "type": "string", "description": "Default: the first sheet." })
}
fn range_prop() -> Value {
    json!({ "type": "string", "description": "Cells like B3, or a range like A1:F40." })
}
fn chart_prop() -> Value {
    json!({ "type": "integer", "description": "As read_document numbers them." })
}
const SHEET_NAME: &str = "1 to 31 characters, without \\ / ? * [ ] or :.";

pub fn tools() -> Vec<Value> {
    vec![
        tool(
            "write_cells",
            "Excel: writes cells as a person types them: text, numbers, dates or formulas. \"\" empties a cell, and `clear` empties a range. Returns what the cells show.",
            json!({
                "document": doc_prop(),
                "sheet": sheet_prop(),
                "cells": { "type": "object", "additionalProperties": { "type": "string" }, "description": "Like { \"A1\": \"Total\", \"B1\": \"=SUM(B2:B9)\" }." },
                "clear": { "type": "string", "description": "A range to empty, like A1:F40." },
            }),
            &["document"],
        ),
        tool(
            "format_cells",
            "Excel: formats, merges or unmerges the cells in `range`. Give only what changes.",
            json!({
                "document": doc_prop(),
                "sheet": sheet_prop(),
                "range": range_prop(),
                "bold": { "type": "boolean" },
                "italic": { "type": "boolean" },
                "underline": { "type": "boolean" },
                "strikethrough": { "type": "boolean" },
                "font": { "type": "string", "description": "Like \"Arial\"." },
                "size": { "type": "number", "description": "In points." },
                "color": { "type": "string", "description": "Like \"#1F4E79\", or \"\" for automatic." },
                "fill": { "type": "string", "description": "Like \"#DDEBF7\", or \"\" for none." },
                "align": { "type": "string", "enum": ["left", "center", "right", "general"] },
                "vertical_align": { "type": "string", "enum": ["top", "center", "bottom"] },
                "wrap": { "type": "boolean", "description": "Wrap text in the cell." },
                "number_format": { "type": "string", "description": "Like \"$#,##0.00\", \"0%\" or \"yyyy-mm-dd\"." },
                "borders": { "type": "string", "enum": ["all", "outside", "bottom", "none"] },
                "merge": { "type": "boolean", "description": "true merges, keeping the top-left value; false unmerges." },
            }),
            &["document", "range"],
        ),
        tool(
            "insert_rows_columns",
            "Excel: inserts empty rows before `row`, or columns before `column`. Formulas adjust.",
            json!({
                "document": doc_prop(),
                "sheet": sheet_prop(),
                "row": { "type": "integer", "description": "A row number." },
                "column": { "type": "string", "description": "Like \"C\"." },
                "count": { "type": "integer", "description": "Default 1." },
            }),
            &["document"],
        ),
        tool(
            "delete_rows_columns",
            "Excel: deletes whole rows or columns. Formulas adjust.",
            json!({
                "document": doc_prop(), "sheet": sheet_prop(),
                "rows": { "type": "string", "description": "Like \"3:5\"." },
                "columns": { "type": "string", "description": "Like \"C:E\"." },
            }),
            &["document"],
        ),
        tool(
            "resize_rows_columns",
            "Excel: sets column widths and row heights, in pixels.",
            json!({
                "document": doc_prop(), "sheet": sheet_prop(),
                "columns": { "type": "string", "description": "Like \"B:D\"." },
                "width": { "type": ["number", "string"], "description": "Pixels, or \"auto\" for the default." },
                "rows": { "type": "string", "description": "Like \"3:10\"." },
                "height": { "type": ["number", "string"], "description": "Pixels, or \"auto\" for the default." },
            }),
            &["document"],
        ),
        tool(
            "add_chart",
            "Excel: adds a chart of `range`, with labels in its first row and column, and returns its number.",
            json!({
                "document": doc_prop(), "sheet": sheet_prop(), "range": range_prop(),
                "kind": { "type": "string", "enum": CHART_KINDS, "description": "Default column." },
            }),
            &["document", "range"],
        ),
        tool(
            "edit_chart",
            "Excel: changes a chart’s titles, kind, stacking, legend, data, colors or position. Give only what changes.",
            json!({
                "document": doc_prop(), "sheet": sheet_prop(), "chart": chart_prop(),
                "title": { "type": "string", "description": "\"\" removes it." },
                "x_title": { "type": "string", "description": "\"\" removes it." },
                "y_title": { "type": "string", "description": "\"\" removes it." },
                "kind": { "type": "string", "enum": CHART_KINDS },
                "grouping": { "type": "string", "enum": ["standard", "stacked", "percent"], "description": "percent stacks to 100%." },
                "legend": { "type": "string", "enum": ["none", "right", "bottom", "top", "left"], "description": "Where it goes." },
                "range": { "type": "string", "description": "Cells to plot, like Sheet2!A1:C7." },
                "colors": { "type": "array", "items": { "type": ["string", "null"] }, "description": "Per series, like \"#4472C4\"; \"\" for automatic, null to leave it." },
                "x": { "type": "number", "description": "In pixels." },
                "y": { "type": "number", "description": "In pixels." },
                "width": { "type": "number", "description": "In pixels." },
                "height": { "type": "number", "description": "In pixels." },
            }),
            &["document", "chart"],
        ),
        tool(
            "delete_chart",
            "Excel: deletes a chart. The charts after it are numbered one lower.",
            json!({ "document": doc_prop(), "sheet": sheet_prop(), "chart": chart_prop() }),
            &["document", "chart"],
        ),
        tool(
            "add_sheet",
            "Excel: adds a sheet at the end.",
            json!({ "document": doc_prop(), "name": { "type": "string", "description": SHEET_NAME } }),
            &["document"],
        ),
        tool(
            "edit_sheet",
            "Excel: renames or moves a sheet.",
            json!({
                "document": doc_prop(),
                "sheet": { "type": "string", "description": "Its name now." },
                "name": { "type": "string", "description": format!("New name, {SHEET_NAME}") },
                "to": { "type": "integer", "description": "Its new position." },
            }),
            &["document", "sheet"],
        ),
        tool(
            "delete_sheet",
            "Excel: deletes a sheet.",
            json!({ "document": doc_prop(), "sheet": { "type": "string", "description": "Its name." } }),
            &["document", "sheet"],
        ),
    ]
}

fn cell_ref(text: &str) -> ToolResult<(u32, u32)> {
    let t = text.trim();
    let bad = || format!("“{text}” isn’t a cell like B3.");
    let t = t.strip_prefix('$').unwrap_or(t);
    let letters: String = t.chars().take_while(char::is_ascii_alphabetic).collect();
    let rest = t[letters.len()..]
        .strip_prefix('$')
        .unwrap_or(&t[letters.len()..]);
    if letters.is_empty()
        || letters.len() > 3
        || rest.is_empty()
        || rest.len() > 7
        || !rest.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(bad());
    }
    let row: u32 = rest.parse().map_err(|_| bad())?;
    if row == 0 {
        return Err(bad());
    }
    Ok((row - 1, column_index(&letters)?))
}

fn column_index(name: &str) -> ToolResult<u32> {
    let n = name.trim();
    if n.is_empty() || n.len() > 3 || !n.bytes().all(|b| b.is_ascii_alphabetic()) {
        return Err(format!("“{name}” isn’t a column like C."));
    }
    Ok(n.to_ascii_uppercase()
        .bytes()
        .fold(0u32, |c, b| c * 26 + (b - b'A' + 1) as u32)
        - 1)
}

pub fn column_name(c: u32) -> String {
    let mut s = String::new();
    let mut n = c + 1;
    while n > 0 {
        s.insert(0, (b'A' + ((n - 1) % 26) as u8) as char);
        n = (n - 1) / 26;
    }
    s
}
pub fn ref_name(r: u32, c: u32) -> String {
    format!("{}{}", column_name(c), r + 1)
}

#[derive(Clone, Copy)]
pub struct Cells {
    pub r0: u32,
    pub c0: u32,
    pub r1: u32,
    pub c1: u32,
}
impl Cells {
    fn range(self) -> Range {
        Range {
            start: CellRef::new(self.r0, self.c0),
            end: CellRef::new(self.r1, self.c1),
        }
    }
    fn count(self) -> u64 {
        (self.r1 - self.r0 + 1) as u64 * (self.c1 - self.c0 + 1) as u64
    }
    fn name(self) -> String {
        let a = ref_name(self.r0, self.c0);
        if self.r1 > self.r0 || self.c1 > self.c0 {
            format!("{a}:{}", ref_name(self.r1, self.c1))
        } else {
            a
        }
    }
}
/// A range like A1:F40 (or one cell), as rows and columns from 0.
pub fn range_of(text: &str) -> ToolResult<Cells> {
    let (a, b) = text.split_once(':').unwrap_or((text, text));
    let (r0, c0) = cell_ref(a)?;
    let (r1, c1) = cell_ref(b)?;
    Ok(Cells {
        r0: r0.min(r1),
        c0: c0.min(c1),
        r1: r0.max(r1),
        c1: c0.max(c1),
    })
}
/// "3" or "3:5" as rows from 0; "C" or "C:E" as columns.
fn span(text: &str, rows: bool) -> ToolResult<(u32, u32)> {
    let (a, b) = text.split_once(':').unwrap_or((text, text));
    let one = |s: &str| -> ToolResult<u32> {
        let s = s.trim();
        if rows {
            let n: u32 = s
                .parse()
                .ok()
                .filter(|n| *n >= 1 && s.len() <= 7)
                .ok_or_else(|| format!("“{s}” isn’t a row number like 3."))?;
            Ok(n - 1)
        } else {
            column_index(s)
        }
    };
    let (x, y) = (one(a)?, one(b)?);
    Ok((x.min(y), x.max(y)))
}

pub fn sheet_index(v: &SheetsView, name: Option<&str>) -> ToolResult<usize> {
    let sheets = v.sheets();
    match name {
        None => Ok(sheets.iter().position(|s| !s.hidden).unwrap_or(0)),
        Some(n) => sheets
            .iter()
            .position(|s| s.name.eq_ignore_ascii_case(n))
            .ok_or_else(|| {
                format!(
                    "No sheet “{n}”. Sheets: {}.",
                    sheets
                        .iter()
                        .map(|s| s.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }),
    }
}

fn cell_text(v: &SheetsView, s: usize, r: u32, c: u32) -> Option<String> {
    let cell = v.cell_info(s, CellRef::new(r, c));
    if cell.input.is_empty() {
        return None;
    }
    Some(if cell.input.starts_with('=') {
        format!("{}: {} → {}", ref_name(r, c), cell.input, cell.display)
    } else {
        format!("{}: {}", ref_name(r, c), cell.display)
    })
}

fn kind_name(k: ChartKind) -> &'static str {
    match k {
        ChartKind::Column => "column",
        ChartKind::Bar => "bar",
        ChartKind::Line => "line",
        ChartKind::Area => "area",
        ChartKind::Pie => "pie",
        ChartKind::Doughnut => "doughnut",
        ChartKind::Scatter => "scatter",
        ChartKind::Other => "chart",
    }
}
fn kind_of(name: &str) -> Option<ChartKind> {
    Some(match name {
        "column" => ChartKind::Column,
        "bar" => ChartKind::Bar,
        "line" => ChartKind::Line,
        "area" => ChartKind::Area,
        "pie" => ChartKind::Pie,
        "doughnut" => ChartKind::Doughnut,
        "scatter" => ChartKind::Scatter,
        _ => return None,
    })
}

/// A chart as one line, numbered as view_document and edit_chart see it.
pub fn describe_chart(c: &ChartView, n: usize) -> String {
    let stack = match c.grouping {
        ChartGrouping::Stacked => "stacked ",
        ChartGrouping::PercentStacked => "100% stacked ",
        ChartGrouping::Standard => "",
    };
    let mut parts = vec![format!("chart {n}: {stack}{}", kind_name(c.kind))];
    if let Some(r) = &c.range {
        parts.push(format!("of {r}"));
    }
    if let Some(t) = c.title.as_ref().filter(|t| !t.is_empty()) {
        parts.push(format!("“{t}”"));
    }
    let bar = c.kind == ChartKind::Bar;
    let (x, y) = if bar {
        (&c.val_title, &c.cat_title)
    } else {
        (&c.cat_title, &c.val_title)
    };
    if let Some(x) = x.as_ref().filter(|t| !t.is_empty()) {
        parts.push(format!("x axis “{x}”"));
    }
    if let Some(y) = y.as_ref().filter(|t| !t.is_empty()) {
        parts.push(format!("y axis “{y}”"));
    }
    parts.push(match c.legend {
        Some(l) => format!(
            "legend {}",
            serde_json::to_value(l)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default()
        ),
        None => "no legend".into(),
    });
    if !c.series.is_empty() {
        let list: Vec<String> = c
            .series
            .iter()
            .enumerate()
            .map(|(i, s)| {
                format!(
                    "{}{}",
                    if s.name.is_empty() {
                        (i + 1).to_string()
                    } else {
                        s.name.clone()
                    },
                    s.color
                        .as_ref()
                        .map(|c| format!(" #{}", c.trim_start_matches('#')))
                        .unwrap_or_default()
                )
            })
            .collect();
        parts.push(format!("series {}", list.join(", ")));
    }
    parts.join(", ")
}

/// The chart numbered `n` on the sheet.
pub fn chart_at(v: &mut SheetsView, s: usize, n: Option<i64>) -> ToolResult<ChartView> {
    let charts = v.charts(s);
    let name = v.sheets()[s].name.clone();
    if charts.is_empty() {
        return Err(format!("“{name}” has no charts."));
    }
    let more = if charts.len() > 1 {
        format!(" to {}", charts.len())
    } else {
        String::new()
    };
    let Some(n) = n else {
        return Err(format!("Give the chart’s number, 1{more}."));
    };
    if n < 1 || n as usize > charts.len() {
        return Err(format!(
            "“{name}” has {}: chart is 1{more}.",
            plural(charts.len(), "chart")
        ));
    }
    Ok(charts[n as usize - 1].clone())
}

fn view(c: &mut Copy) -> ToolResult<&mut SheetsView> {
    match c.engine.as_mut() {
        Some(Engine::Sheets(v)) => Ok(v),
        _ => Err("This isn’t a workbook.".into()),
    }
}

pub fn read(c: &mut Copy, args: &Value) -> ToolResult<String> {
    let v = view(c)?;
    let s = sheet_index(v, str_arg(args, "sheet"))?;
    let content = v.grid(s).content;
    let mut cells = Cells {
        r0: 0,
        c0: 0,
        r1: content.0.min(200).saturating_sub(1),
        c1: content.1.min(52).saturating_sub(1),
    };
    if let Some(want) = str_arg(args, "range") {
        cells = range_of(want)?;
    }
    if cells.count() > 20_000 {
        return Err("That range is too big to read at once. Read up to 20,000 cells at a time, like A1:Z500.".into());
    }
    let names: Vec<&str> = v.sheets().iter().map(|x| x.name.as_str()).collect();
    let mut out = vec![format!(
        "Sheets: {}. Reading {}!{}:{}.",
        names.join(", "),
        v.sheets()[s].name,
        ref_name(cells.r0, cells.c0),
        ref_name(cells.r1.max(cells.r0), cells.c1.max(cells.c0))
    )];
    for r in cells.r0..=cells.r1 {
        let row: Vec<String> = (cells.c0..=cells.c1)
            .filter_map(|c| cell_text(v, s, r, c))
            .collect();
        if !row.is_empty() {
            out.push(row.join(" | "));
        }
    }
    if out.len() == 1 {
        out.push("(empty)".into());
    }
    let charts = v.charts(s);
    if !charts.is_empty() {
        out.push(String::new());
        out.push("Charts:".into());
        out.extend(
            charts
                .iter()
                .enumerate()
                .map(|(i, c)| format!("- {}", describe_chart(c, i + 1))),
        );
    }
    Ok(out.join("\n"))
}

/// find_text in a workbook: each cell, on every sheet, that shows the text or has it in its formula.
pub fn find(c: &mut Copy, find: &str, match_case: bool) -> String {
    let Ok(v) = view(c) else {
        return String::new();
    };
    let mut total = 0;
    let mut looked = 0;
    let mut places = vec![];
    for s in 0..v.sheets().len() {
        let (rows, cols) = v.grid(s).content;
        let name = v.sheets()[s].name.clone();
        'rows: for r in 0..rows {
            for col in 0..cols {
                if looked >= 400_000 {
                    break 'rows;
                }
                looked += 1;
                let cell = v.cell_info(s, CellRef::new(r, col));
                if cell.input.is_empty() {
                    continue;
                }
                let hit = found(&cell.display, find, match_case).or_else(|| {
                    cell.input
                        .starts_with('=')
                        .then(|| found(&cell.input, find, match_case))
                        .flatten()
                });
                if hit.is_none() {
                    continue;
                }
                total += 1;
                places.push(format!(
                    "- {name}!{}",
                    cell_text(v, s, r, col).unwrap_or_default()
                ));
            }
        }
    }
    let note = if looked >= 400_000 {
        "\n(The workbook is too big to search all of it; read_document a range to see the rest.)"
    } else {
        ""
    };
    format!("{}{note}", found_answer(find, &places, total))
}

/// What cells show now, for the answer.
fn after_cells(s: usize, refs: Vec<(u32, u32)>) -> impl FnOnce(&mut Copy, &mut Host) -> String {
    move |c, _| {
        let Ok(v) = view(c) else {
            return String::new();
        };
        if s >= v.sheets().len() {
            return String::new();
        }
        let shown: Vec<String> = refs
            .iter()
            .take(40)
            .map(|&(r, c)| {
                cell_text(v, s, r, c).unwrap_or_else(|| format!("{}: (empty)", ref_name(r, c)))
            })
            .collect();
        let more = if refs.len() > 40 {
            format!(" (and {} more)", refs.len() - 40)
        } else {
            String::new()
        };
        format!("\nNow: {}{more}", shown.join(" | "))
    }
}

pub fn run(c: &mut Copy, name: &str, args: &Value) -> ToolResult<Answer> {
    let v = view(c)?;
    if matches!(name, "add_sheet" | "edit_sheet" | "delete_sheet") {
        return edit_sheet(v, name, args);
    }
    let s = sheet_index(v, str_arg(args, "sheet"))?;
    match name {
        "write_cells" => {
            let clear = str_arg(args, "clear");
            let given = args.get("cells").filter(|c| !c.is_null());
            // Some clients send every property: an empty cells beside clear isn't both.
            let cells =
                given.filter(|g| !(g.as_object().is_some_and(|o| o.is_empty()) && clear.is_some()));
            if let Some(clear) = clear {
                if cells.is_some() {
                    return Err("Give cells or clear, not both.".into());
                }
                let r = range_of(clear)?;
                v.clear(s, r.range());
                v.select(s, (r.r0, r.c0), (r.r1, r.c1));
                return Ok(Answer::text(format!("Emptied {}.", r.name())));
            }
            let Some(cells) = cells.and_then(Value::as_object) else {
                return Err(
                    "Give cells, like { \"A1\": \"Total\" }, or clear, like \"A1:F40\".".into(),
                );
            };
            let mut entries = vec![];
            for (k, val) in cells {
                let text = match val {
                    Value::String(s) => s.clone(),
                    Value::Null => String::new(),
                    other => other.to_string(),
                };
                entries.push((cell_ref(k)?, text));
            }
            if entries.is_empty() {
                return Ok(Answer::text("Nothing to write."));
            }
            for ((row, col), text) in &entries {
                v.set_input(s, CellRef::new(*row, *col), text);
            }
            let rows = entries.iter().map(|((r, _), _)| *r);
            let cols = entries.iter().map(|((_, c), _)| *c);
            v.select(
                s,
                (rows.clone().min().unwrap(), cols.clone().min().unwrap()),
                (rows.max().unwrap(), cols.max().unwrap()),
            );
            let refs: Vec<(u32, u32)> = entries.iter().map(|(rc, _)| *rc).collect();
            Ok(
                Answer::text(format!("Wrote {}.", plural(entries.len(), "cell")))
                    .then(after_cells(s, refs)),
            )
        }
        "format_cells" => {
            let r = range_of(need(str_arg(args, "range"), "the range")?)?;
            if r.count() > 20_000 {
                return Err(
                    "That range is too big to format at once. Format up to 20,000 cells at a time."
                        .into(),
                );
            }
            let mut p = FormatPatch {
                bold: bool_arg(args, "bold"),
                italic: bool_arg(args, "italic"),
                underline: bool_arg(args, "underline"),
                strike: bool_arg(args, "strikethrough"),
                wrap: bool_arg(args, "wrap"),
                font: str_arg(args, "font")
                    .filter(|f| !f.is_empty())
                    .map(str::to_owned),
                ..Default::default()
            };
            if let Some(size) = num_arg(args, "size") {
                if !(1. ..=409.).contains(&size) {
                    return Err("Give a font size in points, from 1 to 409.".into());
                }
                p.size = Some(size);
            }
            for k in ["color", "fill"] {
                if let Some(val) = str_arg(args, k) {
                    let t = val.trim();
                    let hex = if t.is_empty() || t.eq_ignore_ascii_case("none") {
                        String::new()
                    } else {
                        hex_color(t, &format!("The {k}"))?.to_uppercase()
                    };
                    if k == "color" {
                        p.color = Some(hex)
                    } else {
                        p.fill = Some(hex)
                    }
                }
            }
            if let Some(a) = str_arg(args, "align") {
                p.align = Some(match a {
                    "left" | "center" | "right" => a.into(),
                    "general" => String::new(),
                    _ => return Err("align is left, center, right or general.".into()),
                });
            }
            if let Some(va) = str_arg(args, "vertical_align") {
                if !["top", "center", "bottom"].contains(&va) {
                    return Err("vertical_align is top, center or bottom.".into());
                }
                p.valign = Some(va.into());
            }
            let nf = str_arg(args, "number_format");
            p.number_format = nf.map(str::to_owned);
            if let Some(b) = str_arg(args, "borders") {
                if !["all", "outside", "bottom", "none"].contains(&b) {
                    return Err("borders is all, outside, bottom or none.".into());
                }
                p.borders = Some(b.into());
            }
            let merge = bool_arg(args, "merge");
            let any = p.bold.is_some()
                || p.italic.is_some()
                || p.underline.is_some()
                || p.strike.is_some()
                || p.font.is_some()
                || p.size.is_some()
                || p.color.is_some()
                || p.fill.is_some()
                || p.align.is_some()
                || p.valign.is_some()
                || p.wrap.is_some()
                || p.number_format.is_some()
                || p.borders.is_some();
            if !any && merge.is_none() {
                return Err("Give what to change: bold, italic, underline, strikethrough, font, size, color, fill, align, vertical_align, wrap, number_format, borders or merge.".into());
            }
            if any {
                v.format(s, r.range(), &p);
            }
            if let Some(m) = merge {
                // The engine's merge is a toggle: it unmerges what the range touches, or else merges it.
                let touches = (r.r0..=r.r1).any(|row| {
                    (r.c0..=r.c1).any(|col| v.cell_info(s, CellRef::new(row, col)).merged)
                });
                if touches {
                    v.toggle_merge(s, r.range());
                }
                if m && (r.r1 > r.r0 || r.c1 > r.c0) {
                    v.toggle_merge(s, r.range());
                }
            }
            v.select(s, (r.r0, r.c0), (r.r1, r.c1));
            let mut refs = vec![];
            if nf.is_some() {
                'out: for row in r.r0..=r.r1 {
                    for col in r.c0..=r.c1 {
                        if refs.len() >= 41 {
                            break 'out;
                        }
                        if !v.cell_info(s, CellRef::new(row, col)).input.is_empty() {
                            refs.push((row, col));
                        }
                    }
                }
            }
            let a = Answer::text(format!("Formatted {}.", r.name()));
            Ok(if refs.is_empty() {
                a
            } else {
                a.then(after_cells(s, refs))
            })
        }
        "resize_rows_columns" => {
            let cols = str_arg(args, "columns");
            let rows = str_arg(args, "rows");
            if cols.is_none() && rows.is_none() {
                return Err(
                    "Give columns (like \"B:D\") with width, or rows (like \"3:10\") with height."
                        .into(),
                );
            }
            let px = |k: &str| -> ToolResult<Option<f64>> {
                if args.get(k).and_then(Value::as_str) == Some("auto") {
                    return Ok(None);
                }
                let n =
                    num_arg(args, k).ok_or_else(|| format!("Give {k} in pixels, or \"auto\"."))?;
                if !(0. ..=2000.).contains(&n) {
                    return Err(format!("{k} is from 0 to 2000 pixels."));
                }
                Ok(Some(n))
            };
            if let Some(cs) = cols {
                let (a, b) = span(cs, false)?;
                let w = px("width")?;
                for col in a..=b {
                    v.set_column_width(s, col, w);
                }
            }
            if let Some(rs) = rows {
                let (a, b) = span(rs, true)?;
                let h = px("height")?;
                for row in a..=b {
                    v.set_row_height(s, row, h);
                }
            }
            let what: Vec<String> = [
                cols.map(|c| format!("columns {c}")),
                rows.map(|r| format!("rows {r}")),
            ]
            .into_iter()
            .flatten()
            .collect();
            Ok(Answer::text(format!("Set {}.", what.join(" and "))))
        }
        "insert_rows_columns" => {
            let count = int_arg(args, "count").unwrap_or(1);
            if !(1..=1000).contains(&count) {
                return Err("count is from 1 to 1000.".into());
            }
            let row = int_arg(args, "row");
            let col = str_arg(args, "column");
            if row.is_some() == col.is_some() {
                return Err("Give row (a number) or column (a letter), not both.".into());
            }
            if let Some(row) = row {
                if row < 1 {
                    return Err("Rows count from 1.".into());
                }
                v.shift_rows(s, (row - 1) as u32, count);
                return Ok(Answer::text(format!(
                    "Inserted {} at row {row}.",
                    plural(count as usize, "row")
                )));
            }
            let c = column_index(col.unwrap())?;
            v.shift_cols(s, c, count);
            Ok(Answer::text(format!(
                "Inserted {} at column {}.",
                plural(count as usize, "column"),
                column_name(c)
            )))
        }
        "delete_rows_columns" => {
            let rows = str_arg(args, "rows")
                .map(str::to_owned)
                .or_else(|| int_arg(args, "rows").map(|n| n.to_string()));
            let cols = str_arg(args, "columns");
            if rows.is_some() == cols.is_some() {
                return Err("Give rows (like \"3:5\") or columns (like \"C:E\"), not both.".into());
            }
            if let Some(rows) = rows {
                let (a, b) = span(&rows, true)?;
                v.shift_rows(s, a, -((b - a + 1) as i64));
                return Ok(Answer::text(format!(
                    "Deleted {}.",
                    plural((b - a + 1) as usize, "row")
                )));
            }
            let (a, b) = span(cols.unwrap(), false)?;
            v.shift_cols(s, a, -((b - a + 1) as i64));
            Ok(Answer::text(format!(
                "Deleted {}.",
                plural((b - a + 1) as usize, "column")
            )))
        }
        "add_chart" => {
            let r = range_of(need(str_arg(args, "range"), "the range")?)?;
            let kind = str_arg(args, "kind").unwrap_or("column");
            let k = kind_of(kind)
                .ok_or("kind is column, bar, line, area, pie, doughnut or scatter.")?;
            if v.add_chart(s, r.range(), k).is_none() {
                return Err("Those cells can’t make that chart. Give a range with numbers in it, labels in its first row or column.".into());
            }
            Ok(Answer::text(format!(
                "Added chart {}, a {kind} chart of {}:{} on {}.",
                v.charts(s).len(),
                ref_name(r.r0, r.c0),
                ref_name(r.r1, r.c1),
                v.sheets()[s].name
            )))
        }
        "edit_chart" => {
            let i = need(int_arg(args, "chart"), "the chart’s number")?;
            let ch = chart_at(v, s, Some(i))?;
            let kind = match str_arg(args, "kind") {
                Some(k) => Some(
                    kind_of(k)
                        .ok_or("kind is column, bar, line, area, pie, doughnut or scatter.")?,
                ),
                None => None,
            };
            let grouping = match str_arg(args, "grouping") {
                None => None,
                Some("standard") => Some(ChartGrouping::Standard),
                Some("stacked") => Some(ChartGrouping::Stacked),
                Some("percent") => Some(ChartGrouping::PercentStacked),
                Some(_) => return Err("grouping is standard, stacked or percent.".into()),
            };
            let legend = str_arg(args, "legend");
            if let Some(l) = legend
                && !["none", "right", "bottom", "top", "left"].contains(&l)
            {
                return Err("legend is none, right, bottom, top or left.".into());
            }
            let mut p = ChartPatch {
                kind,
                grouping,
                legend: legend.map(str::to_owned),
                title: str_arg(args, "title").map(str::to_owned),
                range: str_arg(args, "range").map(str::to_owned),
                ..Default::default()
            };
            // A bar chart's value axis runs along the bottom, so its X axis is the value one.
            let bar = kind.unwrap_or(ch.kind) == ChartKind::Bar;
            if let Some(x) = str_arg(args, "x_title") {
                if bar {
                    p.val_title = Some(x.into())
                } else {
                    p.cat_title = Some(x.into())
                }
            }
            if let Some(y) = str_arg(args, "y_title") {
                if bar {
                    p.cat_title = Some(y.into())
                } else {
                    p.val_title = Some(y.into())
                }
            }
            if let Some(colors) = args.get("colors") {
                let Some(list) = colors.as_array() else {
                    return Err("colors is a list of colors, one per series, like [\"#4472C4\", \"#ED7D31\"].".into());
                };
                let mut out = vec![];
                for (n, val) in list.iter().enumerate() {
                    out.push(match val {
                        Value::Null => None,
                        other => {
                            let t = other
                                .as_str()
                                .map_or_else(|| other.to_string(), str::to_owned);
                            let t = t.trim();
                            if t.is_empty()
                                || ["auto", "automatic", "none", "default"]
                                    .contains(&t.to_lowercase().as_str())
                            {
                                Some(String::new())
                            } else {
                                Some(
                                    hex_color(t, &format!("Series {}’s color", n + 1))?
                                        .to_uppercase(),
                                )
                            }
                        }
                    });
                }
                p.colors = Some(out);
            }
            let place: Vec<Option<f64>> = ["x", "y", "width", "height"]
                .iter()
                .map(|k| num_arg(args, k))
                .collect();
            if place.iter().flatten().any(|v| *v < 0.) {
                return Err("x, y, width and height are 0 or more pixels.".into());
            }
            let moving = place.iter().any(Option::is_some);
            let patched = p.kind.is_some()
                || p.grouping.is_some()
                || p.title.is_some()
                || p.cat_title.is_some()
                || p.val_title.is_some()
                || p.legend.is_some()
                || p.range.is_some()
                || p.colors.is_some();
            if !patched && !moving {
                return Err("Give what to change: title, x_title, y_title, kind, grouping, legend, range, colors, x, y, width or height.".into());
            }
            let index = i as usize - 1;
            if patched {
                v.set_chart(s, index, &p);
            }
            if moving {
                v.move_chart(
                    s,
                    index,
                    place[0].unwrap_or(ch.x).round(),
                    place[1].unwrap_or(ch.y).round(),
                    place[2].unwrap_or(ch.w).max(20.).round(),
                    place[3].unwrap_or(ch.h).max(20.).round(),
                );
            }
            let now = v.charts(s).get(index).cloned().unwrap_or(ch);
            Ok(Answer::text(format!(
                "Changed {}.",
                describe_chart(&now, i as usize)
            )))
        }
        "delete_chart" => {
            let i = need(int_arg(args, "chart"), "the chart’s number")?;
            chart_at(v, s, Some(i))?;
            v.delete_chart(s, i as usize - 1);
            let left = v.charts(s).len();
            Ok(Answer::text(format!(
                "Deleted chart {i}. {} has {} now.",
                v.sheets()[s].name,
                plural(left, "chart")
            )))
        }
        _ => Err(format!("{name} isn’t for workbooks.")),
    }
}

fn sheets_now(c: &mut Copy, _: &mut Host) -> String {
    match c.engine.as_ref() {
        Some(Engine::Sheets(v)) => format!(
            "\nSheets now: {}.",
            v.sheets()
                .iter()
                .map(|x| x.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
        _ => String::new(),
    }
}

fn edit_sheet(v: &mut SheetsView, tool: &str, args: &Value) -> ToolResult<Answer> {
    let name = str_arg(args, "name").map(str::trim);
    if let Some(n) = name
        && (n.is_empty()
            || n.chars().count() > 31
            || n.contains(['\\', '/', '?', '*', '[', ']', ':']))
    {
        return Err("A sheet’s name is 1 to 31 characters, without \\ / ? * [ ] or :.".into());
    }
    if tool == "add_sheet" {
        if let Some(n) = name
            && v.sheets().iter().any(|x| x.name.eq_ignore_ascii_case(n))
        {
            return Err(format!("There’s a sheet “{n}” already."));
        }
        v.add_sheet();
        if let Some(n) = name {
            v.rename_sheet(v.sheets().len() - 1, n);
        }
        return Ok(Answer::text("Added.").then(sheets_now));
    }
    let s = sheet_index(v, Some(need(str_arg(args, "sheet"), "the sheet")?))?;
    if tool == "delete_sheet" {
        if v.sheets().iter().filter(|x| !x.hidden).count() <= 1 && !v.sheets()[s].hidden {
            return Err("That’s the only sheet showing; a workbook needs one.".into());
        }
        v.delete_sheet(s);
        return Ok(Answer::text("Deleted.").then(sheets_now));
    }
    let to = int_arg(args, "to");
    if name.is_none() && to.is_none() {
        return Err("Give name, to, or both.".into());
    }
    let len = v.sheets().len();
    if let Some(t) = to
        && (t < 1 || t as usize > len)
    {
        return Err(format!("to is from 1 to {len}."));
    }
    if let Some(n) = name
        && v.sheets()
            .iter()
            .enumerate()
            .any(|(i, x)| i != s && x.name.eq_ignore_ascii_case(n))
    {
        return Err(format!("There’s a sheet “{n}” already."));
    }
    if let Some(n) = name {
        v.rename_sheet(s, n);
    }
    if let Some(t) = to {
        v.move_sheet(s, t as usize - 1);
    }
    Ok(Answer::text("Done.").then(sheets_now))
}

/// replace_text in a workbook: in cell values on every sheet, whatever their case; formulas stay.
pub fn replace(c: &mut Copy, find: &str, by: &str) -> ToolResult<String> {
    if find.is_empty() {
        return Err("Give the text to find.".into());
    }
    let v = view(c)?;
    let found = v.find(find);
    let values: Vec<(usize, CellRef)> = found
        .iter()
        .copied()
        .filter(|(s, at)| !v.cell_info(*s, *at).input.starts_with('='))
        .collect();
    if values.is_empty() {
        return Ok(if found.is_empty() {
            format!("“{find}” isn’t in the workbook.")
        } else {
            format!(
                "“{find}” is only in formulas, which replace_text leaves as they are. Use write_cells."
            )
        });
    }
    v.replace(&values, find, by);
    let left = found.len() - values.len();
    Ok(format!(
        "Replaced in {}.{}",
        plural(values.len(), "cell"),
        if left > 0 {
            format!(
                " {} {} in formulas, which replace_text leaves as they are.",
                plural_as(left, "more match", "more matches"),
                if left == 1 { "is" } else { "are" }
            )
        } else {
            String::new()
        }
    ))
}

/// Where someone's selection is, from their presence.
pub fn describe_place(at: &Value) -> String {
    let pair = |v: &Value| -> Option<(u32, u32)> {
        Some((v.get(0)?.as_u64()? as u32, v.get(1)?.as_u64()? as u32))
    };
    let (Some((ar, ac)), Some((fr, fc))) = (pair(&at["a"]), pair(&at["f"])) else {
        return "somewhere".into();
    };
    let a = ref_name(ar.min(fr), ac.min(fc));
    let b = ref_name(ar.max(fr), ac.max(fc));
    format!(
        "sheet {}, {}",
        at["sheet"].as_str().unwrap_or_default(),
        if a == b { a } else { format!("{a}:{b}") }
    )
}

#[cfg(test)]
mod tests {
    use super::{cell_ref, column_index, column_name, describe_place, range_of, span};
    use serde_json::json;

    #[test]
    fn cell_names_read_both_ways() {
        assert_eq!(cell_ref("$B$3").unwrap(), (2, 1));
        assert_eq!(column_name(27), "AB");
        assert_eq!(column_index("ab").unwrap(), 27);
        let r = range_of("C5:A1").unwrap();
        assert_eq!((r.r0, r.c0, r.r1, r.c1), (0, 0, 4, 2));
        assert!(cell_ref("B0").is_err());
        assert_eq!(span("5:3", true).unwrap(), (2, 4));
        assert_eq!(
            describe_place(&json!({"sheet":"Data","a":[0,0],"f":[1,1]})),
            "sheet Data, A1:B2"
        );
    }
}
