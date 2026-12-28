//! Builds a table from a decision about which cell each word is in.
use super::{BBox, CellBuild, Piece, Span, TableBuild};

/// The cell a word is in: its first row and column, how many of each the cell spans, and which
/// of the region's tables it belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Place {
    pub row: usize,
    pub col: usize,
    pub rows: usize,
    pub cols: usize,
    pub table: usize,
}

/// A character's width in a typical sans-serif font, in thousandths of its size: enough to
/// share out a run's width between its words.
fn advance(c: char) -> f64 {
    match c {
        'i' | 'j' | 'l' | '\'' | '|' => 222.0,
        ' ' | '\u{A0}' | '.' | ',' | ':' | ';' | '!' | 'I' | 'f' | 't' | '/' | '\\' | '[' | ']' => 278.0,
        '(' | ')' | 'r' | '-' | '*' | '`' | '"' => 333.0,
        'c' | 'k' | 's' | 'v' | 'x' | 'y' | 'z' | 'J' => 500.0,
        'F' | 'T' | 'Z' | 'L' => 611.0,
        'A' | 'B' | 'E' | 'K' | 'P' | 'S' | 'V' | 'X' | 'Y' | '&' => 667.0,
        'w' | 'C' | 'D' | 'H' | 'N' | 'R' | 'U' => 722.0,
        'G' | 'O' | 'Q' => 778.0,
        'm' | 'M' => 833.0,
        '%' => 889.0,
        'W' | '—' | '…' => 960.0,
        _ => 556.0,
    }
}

/// Splits a piece into its words, each with the space after it.
pub(super) fn words(piece: &Piece) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    let mut open = false;
    for span in &piece.spans {
        let total: f64 = span.text.chars().map(advance).sum::<f64>().max(1.0);
        let scale = span.w / total;
        let mut at = 0.0;
        for c in span.text.chars() {
            let (x0, x1) = (span.x + at * scale, span.x + (at + advance(c)) * scale);
            at += advance(c);
            if c.is_whitespace() {
                open = false;
                if let Some(s) = out.last_mut().and_then(|p| p.spans.last_mut()) {
                    s.text.push(c);
                }
                continue;
            }
            if !open {
                let cap = if out.is_empty() { piece.cap.clone() } else { None };
                out.push(Piece { b: BBox { x: x0, w: 0.0, ..piece.b }, spans: Vec::new(), cap, ..piece.clone() });
                open = true;
            }
            let word = out.last_mut().unwrap();
            // The word's own copy of the span it comes from.
            let same =
                word.spans.last().is_some_and(|s| s.at == span.x && s.size == span.size && s.bold == span.bold && s.italic == span.italic);
            if !same {
                word.spans.push(Span { text: String::new(), at: span.x, x: x0, w: 0.0, ..span.clone() });
            }
            let s = word.spans.last_mut().unwrap();
            s.text.push(c);
            s.w = x1 - s.x;
            word.b.w = x1 - word.b.x;
        }
    }
    out
}

/// Tables with each of `words` in the cell `places` gives it. None if two cells overlap.
pub(super) fn build(words: Vec<Piece>, places: &[Place]) -> Option<Vec<TableBuild>> {
    let mut out: Vec<TableBuild> = Vec::new();
    for t in 0..places.iter().map(|p| p.table + 1).max()? {
        let own = || places.iter().filter(|p| p.table == t);
        let (nr, nc) = (own().map(|p| p.row + p.rows).max()?, own().map(|p| p.col + p.cols).max()?);
        if nr * nc > 20_000 {
            return None;
        }
        let mut rows = vec![vec![CellBuild::empty(); nc]; nr];
        for (word, p) in words.iter().zip(places).filter(|(_, p)| p.table == t) {
            if rows[p.row][p.col].covered {
                return None;
            }
            if rows[p.row][p.col].pieces.is_empty() {
                for (r, row) in rows.iter_mut().enumerate().skip(p.row).take(p.rows) {
                    for (c, cell) in row.iter_mut().enumerate().skip(p.col).take(p.cols) {
                        if (r, c) != (p.row, p.col) {
                            if cell.covered || !cell.pieces.is_empty() {
                                return None;
                            }
                            cell.covered = true;
                        }
                    }
                }
                rows[p.row][p.col].row_span = p.rows as u32;
                rows[p.row][p.col].col_span = p.cols as u32;
            }
            rows[p.row][p.col].pieces.push(word.clone());
        }
        let bbox = words.iter().zip(places).filter(|(_, p)| p.table == t).map(|(w, _)| w.b).reduce(super::union)?;
        out.push(TableBuild {
            edges: (0..=nc).map(|i| bbox.x + bbox.w * i as f64 / nc as f64).collect(),
            rows,
            row_heights: vec![None; nr],
            ruled_h: false,
            ruled_v: false,
            explicit_borders: false,
            bbox,
            strain: Default::default(),
        });
    }
    Some(out)
}
