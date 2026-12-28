//! Merging and splitting a table's cells, and changing single borders. They're for the selected cells, the caret's, or
//! all of a table that's selected as a whole.

use std::collections::BTreeMap;

use office_core::drawing::look::{FillLook, HeadLook, LineLook};
use office_core::formats::pptx::TC_PR;
use office_core::model::{Block, Cell, FrameContent, Origin, Paragraph, Row, Table};
use office_core::units::Emu;
use office_core::xml::{ns, Element};
use office_engine::pos::{self, Path, Pos, Selection};
use office_engine::text;
use serde::{Deserialize, Serialize};

use super::{table_style, SlidesView};

/// The borders of a cell in a file, and the one each is beside.
const SIDES: [(&str, &str); 4] = [("lnT", "lnB"), ("lnR", "lnL"), ("lnB", "lnT"), ("lnL", "lnR")];
/// What a row that doesn't say is high, as [`office_core::formats::pptx`] writes it.
const ROW: i64 = 370_840;
const MOST_ROWS: usize = 50;
const MOST_COLUMNS: usize = 20;

/// Some of a table's cells, with all of any that's partly among them.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
struct Cells {
    /// The first and the last row, and column.
    rows: (usize, usize),
    cols: (usize, usize),
}

/// What the inspector shows of the cells.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CellsLook {
    can_merge: bool,
    /// Whether they're one cell, which can be split.
    one: bool,
    /// The lines on each side of them and between them that there are: `null` when they aren't alike.
    borders: BTreeMap<&'static str, Option<LineLook>>,
}

/// A line for borders.
#[derive(Clone, Debug, Deserialize)]
pub struct Border {
    /// `#RRGGBB`, or none for no line.
    pub color: Option<String>,
    #[serde(default)]
    pub width: f64,
    #[serde(default)]
    pub dash: String,
}

fn blank() -> Vec<Block> {
    vec![Block::Paragraph(Paragraph::default())]
}

fn says_nothing(blocks: &[Block]) -> bool {
    blocks.iter().all(|b| matches!(b, Block::Paragraph(p) if text::len(p) == 0))
}

fn spans(cell: &Cell) -> (usize, usize) {
    (cell.row_span.max(1) as usize, cell.col_span.max(1) as usize)
}

/// Which borders of a cell at (`r`, `c`) in the grid are its merged cell's, and what each is of all the `cells`: top,
/// right, bottom and left.
fn edges(t: &Table, cells: &Cells, r: usize, c: usize) -> [Option<&'static str>; 4] {
    let (or, oc) = t.owner(r, c).unwrap_or((r, c));
    let (down, across) = spans(&t.rows[or].cells[oc]);
    let side = |mine: bool, last: bool, outer, inner| mine.then_some(if last { outer } else { inner });
    [
        side(r == or, r == cells.rows.0, "top", "insideH"),
        side(c + 1 == oc + across, c == cells.cols.1, "right", "insideV"),
        side(r + 1 == or + down, r == cells.rows.1, "bottom", "insideH"),
        side(c == oc, c == cells.cols.0, "left", "insideV"),
    ]
}

/// Keeps cells from going on past the table's end, once it has fewer rows or columns.
pub(super) fn fit_spans(t: &mut Table) {
    let (rows, cols) = (t.rows.len(), t.columns.len());
    for (r, row) in t.rows.iter_mut().enumerate() {
        for (c, cell) in row.cells.iter_mut().enumerate() {
            cell.row_span = cell.row_span.min((rows - r) as u32);
            cell.col_span = cell.col_span.min(cols.saturating_sub(c).max(1) as u32);
        }
    }
}

/// Makes some cells one, with all their text.
fn merge(t: &mut Table, cells: &Cells) {
    let (r0, c0) = (cells.rows.0, cells.cols.0);
    let mut all = Vec::new();
    for (r, row) in t.rows.iter_mut().enumerate().take(cells.rows.1 + 1).skip(r0) {
        for (c, cell) in row.cells.iter_mut().enumerate().take(cells.cols.1 + 1).skip(c0) {
            let own = std::mem::replace(&mut cell.blocks, blank());
            if !cell.covered && !says_nothing(&own) {
                all.extend(own);
            }
            (cell.covered, cell.row_span, cell.col_span) = ((r, c) != (r0, c0), 1, 1);
        }
    }
    let lead = &mut t.rows[r0].cells[c0];
    (lead.row_span, lead.col_span) = ((cells.rows.1 - r0 + 1) as u32, (cells.cols.1 - c0 + 1) as u32);
    if !all.is_empty() {
        lead.blocks = all;
    }
}

/// Where to cut something that's in `sizes` into `n` parts: how many of those are before each cut. It's cut along the lines
/// there are if there are enough. Otherwise the parts are equal, and where there's no line near enough, one is cut in two, with `cut` told which and how large its first part is.
fn cuts(sizes: &mut Vec<i64>, n: usize, cut: &mut dyn FnMut(usize, i64)) -> Vec<usize> {
    if n <= sizes.len() {
        return (0..=n).map(|k| sizes.len() * k / n).collect();
    }
    let whole: i64 = sizes.iter().sum();
    let near = whole / n as i64 / 20;
    let mut out = vec![0];
    for k in 1..n {
        let want = whole * k as i64 / n as i64;
        let (mut at, mut from) = (0, 0);
        while from + sizes[at] <= want + near {
            from += sizes[at];
            at += 1;
        }
        if want - from > near {
            let first = want - from;
            cut(at, first);
            sizes.insert(at + 1, sizes[at] - first);
            sizes[at] = first;
            at += 1;
        }
        out.push(at);
    }
    out.push(sizes.len());
    out
}

/// Cuts a cell into rows and columns, along the lines there are where it can. Its text stays in the first.
fn split(t: &mut Table, (r, c): (usize, usize), rows: usize, cols: usize) -> bool {
    let (down, across) = spans(&t.rows[r].cells[c]);
    if rows * cols < 2
        || t.rows.len() + rows.saturating_sub(down) > MOST_ROWS
        || t.columns.len() + cols.saturating_sub(across) > MOST_COLUMNS
    {
        return false;
    }
    let mut widths: Vec<i64> = t.columns[c..c + across].iter().map(|w| w.0).collect();
    let mut heights: Vec<i64> = t.rows[r..r + down].iter().map(|row| row.height.map_or(ROW, |h| h.0)).collect();
    if widths.iter().sum::<i64>() < cols as i64 * 20 || heights.iter().sum::<i64>() < rows as i64 * 20 {
        return false;
    }
    // Every other cell across a new line goes on past it.
    let covered = |like: &Cell| Cell { blocks: blank(), covered: true, row_span: 1, col_span: 1, ..like.clone() };
    let col_cuts = cuts(&mut widths, cols, &mut |at, first| {
        let at = c + at;
        let mut owners: Vec<_> = (0..t.rows.len()).filter_map(|r| t.owner(r, at)).collect();
        owners.dedup();
        owners.iter().for_each(|&(r, c)| t.rows[r].cells[c].col_span += 1);
        for row in &mut t.rows {
            let cell = covered(&row.cells[at]);
            row.cells.insert(at + 1, cell);
        }
        t.columns.insert(at + 1, Emu(t.columns[at].0 - first));
        t.columns[at] = Emu(first);
    });
    let row_cuts = cuts(&mut heights, rows, &mut |at, first| {
        let at = r + at;
        let mut owners: Vec<_> = (0..t.columns.len()).filter_map(|c| t.owner(at, c)).collect();
        owners.dedup();
        owners.iter().for_each(|&(r, c)| t.rows[r].cells[c].row_span += 1);
        let row = &mut t.rows[at];
        let height = row.height.map_or(ROW, |h| h.0);
        row.height = Some(Emu(first));
        let new = Row { cells: row.cells.iter().map(covered).collect(), height: Some(Emu(height - first)), ..Default::default() };
        t.rows.insert(at + 1, new);
    });
    let like = t.rows[r].cells[c].clone();
    for down in row_cuts.windows(2) {
        for across in col_cuts.windows(2) {
            let cell = &mut t.rows[r + down[0]].cells[c + across[0]];
            if (down[0], across[0]) != (0, 0) {
                *cell = Cell { blocks: blank(), ..like.clone() };
            }
            (cell.row_span, cell.col_span) = ((down[1] - down[0]) as u32, (across[1] - across[0]) as u32);
        }
    }
    true
}

impl SlidesView {
    /// The table selected or being edited, and which of its cells are.
    fn cells(&self) -> Option<(u32, Cells)> {
        let [id] = self.sel.frames[..] else { return None };
        let f = self.shown()?.frames.iter().find(|f| f.id == id)?;
        let FrameContent::Table { table } = &f.content else { return None };
        let all = Cells { rows: (0, table.rows.len().checked_sub(1)?), cols: (0, table.columns.len().checked_sub(1)?) };
        // A damaged file's rows may not have all their cells.
        if table.rows.iter().any(|r| r.cells.len() != table.columns.len()) {
            return None;
        }
        let Some(e) = self.sel.editing.as_ref() else { return Some((id, all)) };
        let blocks = [Block::Table(table.clone())];
        if let Some([a, b]) = pos::cells_between(&blocks, &e.sel.anchor.path, &e.sel.focus.path) {
            return Some((id, Cells { rows: (a.1, b.1), cols: (a.2, b.2) }));
        }
        let (_, r, c) = e.sel.focus.path.cell()?;
        let (r, c) = table.owner(r as usize, c as usize)?;
        let (down, across) = spans(&table.rows[r].cells[c]);
        Some((id, Cells { rows: (r, (r + down - 1).min(all.rows.1)), cols: (c, (c + across - 1).min(all.cols.1)) }))
    }

    /// How the selected cells look, for the inspector.
    pub fn cells_look(&self) -> Option<CellsLook> {
        let (id, cells) = self.cells()?;
        let slide = self.shown()?;
        let FrameContent::Table { table: t } = &self.frame(id)?.content else { return None };
        self.reading(slide, slide.relationship_part(), |reader, paint| {
            let style = table_style::style_for(&self.tables, t);
            let mut borders: BTreeMap<&'static str, Option<LineLook>> = BTreeMap::new();
            for r in cells.rows.0..=cells.rows.1 {
                for c in cells.cols.0..=cells.cols.1 {
                    let lead = t.owner(r, c).unwrap_or((r, c));
                    let own = table_style::cell_markup(&t.rows[lead.0].cells[lead.1]);
                    let given = table_style::inherited(paint, t, style, lead.0, lead.1);
                    for (edge, (name, _)) in edges(t, &cells, r, c).into_iter().zip(SIDES) {
                        let Some(edge) = edge else { continue };
                        let ln = own.child(ns::A, name).or_else(|| given.child(ns::A, name));
                        let look = LineLook::read(ln.unwrap_or(&Element::new(ns::A, "ln")), reader);
                        let same = borders.entry(edge).or_insert_with(|| Some(look.clone()));
                        *same = same.take().filter(|s| *s == look);
                    }
                }
            }
            let lead = t.owner(cells.rows.0, cells.cols.0);
            let one = lead.is_some() && t.owner(cells.rows.1, cells.cols.1) == lead;
            Some(CellsLook { can_merge: !one, one, borders })
        })
    }

    /// Changes the table being edited or selected through `f`. The caret goes to the first of the cells.
    fn change_cells(&mut self, f: impl FnOnce(&mut Table, &Cells) -> bool) -> bool {
        let Some((id, cells)) = self.cells() else { return false };
        let mut done = false;
        self.change_slide(self.sel.active, None, |s| {
            let Some(FrameContent::Table { table }) = s.frames.iter_mut().find(|f| f.id == id).map(|f| &mut f.content) else { return };
            done = f(table, &cells);
        });
        if let Some(e) = self.sel.editing.as_mut().filter(|_| done) {
            let (r, c) = (cells.rows.0 as u32, cells.cols.0 as u32);
            e.sel = Selection::caret(Pos::new(Path(vec![0, r, c, 0]), 0));
            e.cell = Some((r, c));
        }
        done
    }

    /// Makes the selected cells one, which gets all their text.
    pub fn merge_cells(&mut self) -> bool {
        if !self.cells_look().is_some_and(|l| l.can_merge) {
            return false;
        }
        self.change_cells(|t, cells| {
            merge(t, cells);
            true
        })
    }

    /// Cuts the selected cell into rows and columns.
    pub fn split_cell(&mut self, rows: usize, cols: usize) -> bool {
        if !self.cells_look().is_some_and(|l| l.one) {
            return false;
        }
        self.change_cells(|t, cells| split(t, (cells.rows.0, cells.cols.0), rows.clamp(1, MOST_ROWS), cols.clamp(1, MOST_COLUMNS)))
    }

    /// Gives some borders of the selected cells (`top`, `right`, `bottom`, `left`, `insideH`, `insideV`) a line, or none.
    pub fn set_borders(&mut self, sides: &[String], line: &Border) -> bool {
        let head = || HeadLook { kind: "none".into(), width: "med".into(), length: "med".into() };
        let fill = line.color.clone().map_or(FillLook::None, |hex| FillLook::Color { hex });
        let width = if line.width > 0.0 { line.width } else { 1.0 };
        let dash = if line.dash.is_empty() { "solid".into() } else { line.dash.clone() };
        let look = LineLook { fill, width, dash, start: head(), end: head() };
        let Some(slide) = self.shown() else { return false };
        let ln = self.reading(slide, None, |reader, _| {
            let mut ln = Element::new(ns::A, "ln").with_attr("", "w", "12700").with_attr("", "cmpd", "sng");
            // From a line that has nothing in common with it, so that all of it is written.
            let was =
                Element::new(ns::A, "ln").with_attr("", "w", "0").with_child(Element::new(ns::A, "prstDash").with_attr("", "val", "x"));
            look.write(&was, &mut ln, reader)?;
            if look.fill == FillLook::None {
                ln.place(Element::new(ns::A, "noFill"), &[&["noFill"], &["prstDash"]]);
            }
            Some(ln)
        });
        let Some(ln) = ln else { return false };
        let sel = self.sel.clone();
        let done = self.change_cells(|t, cells| {
            for r in cells.rows.0..=cells.rows.1 {
                for c in cells.cols.0..=cells.cols.1 {
                    let lead = t.owner(r, c).unwrap_or((r, c));
                    let beside = [(r.checked_sub(1), Some(c)), (Some(r), Some(c + 1)), (Some(r + 1), Some(c)), (Some(r), c.checked_sub(1))];
                    for ((edge, (mine, theirs)), (nr, nc)) in edges(t, cells, r, c).into_iter().zip(SIDES).zip(beside) {
                        if !edge.is_some_and(|e| sides.iter().any(|s| s == e)) {
                            continue;
                        }
                        // The cell beside says the same of the line between them, as PowerPoint writes it.
                        let next = nr.zip(nc).map(|at| (at, theirs));
                        for (at, name) in [Some(((r, c), mine)), Some((lead, mine)), next].into_iter().flatten() {
                            let Some(cell) = t.rows.get_mut(at.0).and_then(|row| row.cells.get_mut(at.1)) else { continue };
                            let mut tc = cell.origin.get().cloned().unwrap_or_else(|| Element::new(ns::A, "tc"));
                            if tc.child(ns::A, "tcPr").is_none() {
                                tc.place(Element::new(ns::A, "tcPr"), &[&["txBody"], &["tcPr"], &["extLst"]]);
                            }
                            tc.child_or_insert(ns::A, "tcPr").place(Element { local: name.into(), ..ln.clone() }, TC_PR);
                            cell.origin = Origin::new(tc);
                        }
                    }
                }
            }
            true
        });
        // The same cells stay selected.
        self.sel = sel;
        done
    }
}

#[cfg(test)]
#[path = "table_cells_tests.rs"]
mod tests;
