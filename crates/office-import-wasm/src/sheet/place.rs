//! Where things on a sheet are: how far each column and row is from its corner.

use std::collections::BTreeMap;
use std::fmt::Write;

use office_legacy::shape::Rect;

use super::book::{Book, Sheet, COLS, ROWS};

/// DrawingML's units in a pixel, and in a twentieth of a point.
const PIXEL: i64 = 9525;
const TWIP: i64 = 635;

/// How wide a digit of the workbook's usual font is, in pixels, which column widths are measured in.
pub fn digit(book: &Book) -> f64 {
    let font = book.styles.cells.list.first().and_then(|x| book.styles.fonts.list.get(x.font as usize));
    let (name, size) = font.map_or(("", 200), |f| (f.name.as_str(), f.size));
    let share = match name {
        "Calibri" | "Carlito" => 0.507,
        "Times New Roman" | "Liberation Serif" | "Garamond" => 0.5,
        "Courier New" | "Liberation Mono" | "Courier" => 0.6,
        "Verdana" | "DejaVu Sans" => 0.636,
        "Comic Sans MS" => 0.61,
        "Tahoma" | "Segoe UI" | "Aptos" => 0.543,
        // Arial's, and most others are close to it.
        _ => 0.556,
    };
    (size as f64 / 15.0 * share).round().max(1.0)
}

/// A corner of something: a cell, and how far into it, in DrawingML's units.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Corner {
    pub col: u32,
    pub x: i64,
    pub row: u32,
    pub y: i64,
}

/// A sheet's columns and rows, in DrawingML's units.
pub struct Grid {
    /// Where runs of columns start and end, how wide each is, and how far the first is from the edge.
    cols: Vec<(u32, u32, i64, i64)>,
    col: i64,
    /// Each row that isn't the usual height: its height, and how much more all up to it come to than
    /// as many usual ones.
    rows: BTreeMap<u32, (i64, i64)>,
    row: i64,
}

impl Grid {
    /// `digit` is what [`digit`] says.
    pub fn new(sheet: &Sheet, digit: f64) -> Grid {
        let pixels = |w: f64| ((w.clamp(0.0, 255.0) * 256.0 + (128.0 / digit).trunc()) / 256.0 * digit) as i64;
        // The usual width is rounded up to eight pixels.
        let usual = (sheet.base_width.unwrap_or(8).min(255) as i64 * digit as i64 + 5 + 7) / 8 * 8;
        let col = sheet.default_width.map_or(usual, pixels) * PIXEL;
        let mut cols: Vec<(u32, u32, i64, i64)> = Vec::new();
        let mut sorted: Vec<_> = sheet.cols.iter().collect();
        sorted.sort_by_key(|c| c.first);
        let (mut next, mut at) = (0u32, 0i64);
        for c in sorted {
            let (first, last) = (c.first.max(next), c.last.min(COLS - 1));
            if first > last {
                continue;
            }
            at += (first - next) as i64 * col;
            let width = if c.hidden { 0 } else { c.width.map_or(col, |w| pixels(w) * PIXEL) };
            cols.push((first, last, width, at));
            at += (last - first + 1) as i64 * width;
            next = last + 1;
        }
        let row = if sheet.default_hidden { 0 } else { sheet.default_height.unwrap_or(255) as i64 * TWIP };
        let mut more = 0;
        let mut rows = BTreeMap::new();
        for (&n, r) in &sheet.rows {
            let height = if r.hidden { 0 } else { r.height.map_or(row, |h| h as i64 * TWIP) };
            if height != row {
                more += height - row;
                rows.insert(n, (height, more));
            }
        }
        Grid { cols, col, rows, row }
    }

    fn col_at(&self, n: u32) -> (i64, i64) {
        let at = self.cols.partition_point(|c| c.0 <= n);
        match at.checked_sub(1).map(|i| self.cols[i]) {
            Some((first, last, width, start)) if n <= last => (start + (n - first) as i64 * width, width),
            Some((first, last, width, start)) => (start + (last - first + 1) as i64 * width + (n - last - 1) as i64 * self.col, self.col),
            None => (n as i64 * self.col, self.col),
        }
    }

    fn row_at(&self, n: u32) -> (i64, i64) {
        let more = self.rows.range(..n).next_back().map_or(0, |r| r.1 .1);
        (n as i64 * self.row + more, self.rows.get(&n).map_or(self.row, |r| r.0))
    }

    /// A corner that's a share of the way through its cell.
    pub fn share(&self, col: u32, across: f64, row: u32, down: f64) -> Corner {
        let (col, row) = (col.min(COLS - 1), row.min(ROWS - 1));
        let part = |size: i64, share: f64| (size as f64 * share.clamp(0.0, 1.0)) as i64;
        Corner { col, x: part(self.col_at(col).1, across), row, y: part(self.row_at(row).1, down) }
    }

    /// The corner this far from the sheet's own.
    pub fn corner(&self, x: i64, y: i64) -> Corner {
        // The last one that starts no further than `v`.
        let find = |v: i64, most: u32, at: &dyn Fn(u32) -> i64| {
            let (mut low, mut high) = (0, most);
            while low + 1 < high {
                let middle = (low + high) / 2;
                if at(middle) <= v {
                    low = middle;
                } else {
                    high = middle;
                }
            }
            low
        };
        let (x, y) = (x.max(0), y.max(0));
        let col = find(x, COLS, &|n| self.col_at(n).0);
        let row = find(y, ROWS, &|n| self.row_at(n).0);
        let (left, width) = self.col_at(col);
        let (top, height) = self.row_at(row);
        Corner { col, x: (x - left).min(width), row, y: (y - top).min(height) }
    }

    /// How far a corner is from the sheet's own.
    pub fn at(&self, c: &Corner) -> (i64, i64) {
        (self.col_at(c.col).0 + c.x, self.row_at(c.row).0 + c.y)
    }

    pub fn rect(&self, corners: &[Corner; 2]) -> Rect {
        let fit = |v: i64| v.clamp(0, 1 << 30) as i32;
        let (a, b) = (self.at(&corners[0]), self.at(&corners[1]));
        Rect { left: fit(a.0.min(b.0)), top: fit(a.1.min(b.1)), right: fit(a.0.max(b.0)), bottom: fit(a.1.max(b.1)) }
    }

    /// Writes something between two corners. `moves` says whether it moves with its cells.
    pub fn anchor(&self, out: &mut String, moves: &str, corners: &[Corner; 2], inside: &str) {
        let _ = write!(out, "<xdr:twoCellAnchor{moves}>");
        for (tag, c) in ["from", "to"].iter().zip(corners) {
            let _ = write!(
                out,
                "<xdr:{tag}><xdr:col>{}</xdr:col><xdr:colOff>{}</xdr:colOff><xdr:row>{}</xdr:row><xdr:rowOff>{}</xdr:rowOff></xdr:{tag}>",
                c.col, c.x, c.row, c.y
            );
        }
        let _ = write!(out, "{inside}<xdr:clientData/></xdr:twoCellAnchor>");
    }
}
