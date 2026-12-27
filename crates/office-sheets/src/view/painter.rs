//! The format painter: how a range's cells look, and others made to look like them. All of a cell's
//! format goes along. What's in the cells, merged cells, conditional formatting and sizes don't.

use office_core::model::{CellRef, Kind, Range};
use serde::{Deserialize, Serialize};

use super::commands::{all_cells, FormatPatch, MAX_TILED};
use super::lines::style_at;
use super::SheetsView;
use crate::CellFormat;

/// A copied format, as the page keeps it.
#[derive(Serialize, Deserialize)]
struct Look {
    rows: u32,
    cols: u32,
    formats: Vec<CellFormat>,
    /// Each cell's place in `formats`, a row at a time.
    cells: Vec<usize>,
    /// Whole columns (`true`) or rows were copied: the format of each, where its cells in use end.
    lines: Option<(bool, Vec<usize>)>,
}

/// Which of a block's cells goes on `c`, where the block repeats from `start`.
fn look_at(c: CellRef, start: CellRef, rows: u32, cols: u32) -> usize {
    (((c.row - start.row) % rows) * cols + (c.col - start.col) % cols) as usize
}

impl SheetsView {
    /// How the cells of `range` look (JSON), for [`SheetsView::paint_format`]. `exact`: just those
    /// cells, also where they're all of a column or a row.
    pub fn copy_format(&mut self, sheet: usize, range: Range, exact: bool) -> Option<String> {
        if self.kind == Kind::Csv || self.sheets().get(sheet).is_none() {
            return None;
        }
        let whole = self.whole_lines(sheet, range).filter(|_| !exact);
        let mut used = if exact { range } else { self.in_use(sheet, range) };
        // A copy of more than this takes the first of them.
        used.end.col = used.end.col.min(used.start.col + 999);
        used.end.row = used.end.row.min(used.start.row + (MAX_TILED / u64::from(used.cols())) as u32 - 1);
        let s = self.sheets().get(sheet)?;
        let mut styles: Vec<u32> = Vec::new();
        let mut place = |style: u32| {
            styles.iter().position(|&s| s == style).unwrap_or_else(|| {
                styles.push(style);
                styles.len() - 1
            })
        };
        let cells = all_cells(used, MAX_TILED as usize).into_iter().map(|at| place(style_at(s, at))).collect();
        let lines = whole.map(|cols| {
            let past = |i: u32| if cols { CellRef::new(crate::MAX_ROWS - 1, i) } else { CellRef::new(i, crate::MAX_COLS - 1) };
            let of = if cols { used.start.col..=used.end.col } else { used.start.row..=used.end.row };
            (cols, of.map(|i| place(style_at(s, past(i)))).collect())
        });
        let book = crate::excel(&self.doc);
        let formats = styles.iter().map(|&s| book.map(|x| x.styles.format(s)).unwrap_or_default()).collect();
        serde_json::to_string(&Look { rows: used.rows(), cols: used.cols(), formats, cells, lines }).ok()
    }

    /// Makes the cells of `at` look as copied, as one change. One cell's look goes on all of them, and
    /// a block's as a paste puts a block: once from the first cell, or over and over in a selection
    /// that's a whole number of blocks. Rows a filter hides stay as they are.
    /// `exact`: a block repeats to the end of `at`, also past the cells in use of a whole column.
    pub fn paint_format(&mut self, sheet: usize, at: Range, look: &str, exact: bool) -> bool {
        let Ok(look) = serde_json::from_str::<Look>(look) else { return false };
        let size = u64::from(look.rows) * u64::from(look.cols);
        let known = |i: &usize| *i < look.formats.len();
        let lines = look.lines.as_ref().map_or(&[][..], |(_, l)| &l[..]);
        if self.kind == Kind::Csv
            || self.sheets().get(sheet).is_none()
            || look.cells.is_empty()
            || look.cells.len() as u64 != size
            || !look.cells.iter().chain(lines).all(known)
        {
            return false;
        }
        let whole = |i: usize| FormatPatch { whole: Some(Box::new(look.formats[i].clone())), ..Default::default() };
        let first = look.cells[0];
        if look.cells.iter().chain(lines).all(|&i| i == first) && (look.lines.is_none() || self.whole_lines(sheet, at).is_some()) {
            // A block that looks the same all over goes on as much as a block does.
            let at = if look.lines.is_none() && at.start == at.end { self.reaching(at, look.rows, look.cols) } else { at };
            self.paint_all(sheet, at, &whole(first));
            return true;
        }
        let mut at = at;
        self.begin_group();
        if let Some((cols, lines)) = &look.lines {
            // Whole columns go on whole columns, from the one picked.
            let g = self.grid(sheet);
            let n = lines.len() as u32;
            if *cols {
                at = Range { start: CellRef::new(0, at.start.col), end: CellRef::new(g.rows - 1, at.end.col.min(g.cols - 1)) };
            } else {
                at = Range { start: CellRef::new(at.start.row, 0), end: CellRef::new(at.end.row.min(g.rows - 1), g.cols - 1) };
            }
            let picked = if *cols { at.cols() } else { at.rows() };
            let count = if picked.is_multiple_of(n) { picked } else { n };
            for i in 0..count {
                let mut line = at;
                if *cols {
                    (line.start.col, line.end.col) = (at.start.col + i, at.start.col + i);
                } else {
                    (line.start.row, line.end.row) = (at.start.row + i, at.start.row + i);
                }
                if line.end.row < crate::MAX_ROWS && line.end.col < crate::MAX_COLS {
                    self.paint_all(sheet, line, &whole(lines[(i % n) as usize]));
                }
            }
            // What was copied of their cells goes on once down (or across).
            if *cols {
                at.end.row = look.rows - 1;
                at.end.col = at.start.col + count - 1;
            } else {
                at.end.col = look.cols - 1;
                at.end.row = at.start.row + count - 1;
            }
        } else if !exact {
            at = self.in_use(sheet, at);
        }
        let times = |cells: u32, block: u32| if cells.is_multiple_of(block) { cells / block } else { 1 };
        let (down, across) = (times(at.rows(), look.rows), times(at.cols(), look.cols));
        let (down, across) = if u64::from(down) * u64::from(across) * size <= MAX_TILED { (down, across) } else { (1, 1) };
        let on = self.reaching(at, down * look.rows, across * look.cols);
        let mut cells = self.visible(sheet, on, all_cells(on, MAX_TILED as usize));
        let index = |c: &CellRef| look_at(*c, on.start, look.rows, look.cols);
        // A plain cell stays out of the file where there's none.
        let plain: Vec<bool> = {
            let own = crate::excel(&self.doc).map(|x| x.styles.format(0)).unwrap_or_default();
            look.formats.iter().map(|f| *f == own).collect()
        };
        if let Some(s) = self.sheets().get(sheet) {
            cells.retain(|c| !plain[look.cells[index(c)]] || s.cell(*c).is_some() || style_at(s, *c) != 0);
        }
        let patches: Vec<FormatPatch> = (0..look.formats.len()).map(whole).collect();
        let mut by_format: Vec<Vec<CellRef>> = vec![Vec::new(); patches.len()];
        for c in cells {
            by_format[look.cells[index(&c)]].push(c);
        }
        for (cells, patch) in by_format.into_iter().zip(&patches) {
            if !cells.is_empty() {
                self.format_cells(sheet, on, cells, patch);
            }
        }
        self.end_group();
        true
    }

    /// Gives every cell of `at` one format, and whole columns or rows one of their own.
    fn paint_all(&mut self, sheet: usize, at: Range, patch: &FormatPatch) {
        if self.whole_lines(sheet, at).is_some() && self.filtered_out(sheet, at.start.row..=at.end.row).is_empty() {
            return self.format(sheet, at, patch);
        }
        let at = self.in_use(sheet, at);
        let cells = self.visible(sheet, at, all_cells(at, MAX_TILED as usize));
        self.format_cells(sheet, at, cells, patch);
    }

    /// `rows` by `cols` cells from the first of `at`, as far as the sheet can go.
    fn reaching(&self, at: Range, rows: u32, cols: u32) -> Range {
        let end = CellRef::new(
            at.start.row.saturating_add(rows - 1).min(crate::MAX_ROWS - 1),
            at.start.col.saturating_add(cols - 1).min(crate::MAX_COLS - 1),
        );
        Range { start: at.start, end }
    }
}
