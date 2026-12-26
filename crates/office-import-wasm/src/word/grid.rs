//! Old formats say where the sides of each row's cells are. The new one has a grid for the whole table,
//! and cells that cover some of its columns.

use super::model::*;

/// Sides closer than this are one side.
const NEAR: i32 = 12;

pub struct GridRow {
    /// Where its cells' sides are: one more than there are cells.
    pub edges: Vec<i32>,
    pub row: Row,
    /// Cells that are part of the one before them.
    pub merged: Vec<bool>,
}

/// Gives `table` these rows, with its columns, and where it starts.
pub fn grid(mut table: Table, rows: Vec<GridRow>) -> Table {
    let mut grid: Vec<i32> = rows.iter().flat_map(|r| r.edges.iter().copied()).collect();
    grid.sort_unstable();
    grid.dedup_by(|a, b| a.saturating_sub(*b) < NEAR);
    let column = |edge: i32| grid.partition_point(|g| *g <= edge).saturating_sub(1);
    table.grid = grid.windows(2).map(|w| w[1].saturating_sub(w[0])).collect();
    // Its side is where the line is, as the new format counts too.
    table.indent = grid.first().copied().filter(|_| table.align.is_none());
    for GridRow { edges, mut row, merged } in rows {
        let edge = |i: usize| edges.get(i).copied();
        let last = edges.last().map_or(0, |e| column(*e));
        row.before = edge(0).map_or(0, |e| column(e) as u32);
        row.after = grid.len().saturating_sub(1 + last) as u32;
        for (i, mut cell) in std::mem::take(&mut row.cells).into_iter().enumerate() {
            let (from, to) = (edge(i).map_or(last, column), edge(i + 1).map_or(last, column));
            let width = edge(i).zip(edge(i + 1)).map(|(a, b)| b.saturating_sub(a));
            if let Some(before) = row.cells.last_mut().filter(|_| merged.get(i) == Some(&true)) {
                before.span += to.saturating_sub(from) as u32;
                if let (Some(Width::Twips(w)), Some(more)) = (&mut before.width, width) {
                    *w = w.saturating_add(more);
                }
                before.borders.right = cell.borders.right.or(before.borders.right);
                continue;
            }
            // One too narrow to have a column of its own.
            if let Some(before) = row.cells.last_mut().filter(|_| from == to) {
                if cell.blocks.iter().any(|b| !matches!(b, Block::Paragraph(p) if p.content.is_empty())) {
                    before.blocks.append(&mut cell.blocks);
                }
                continue;
            }
            cell.width = width.map(Width::Twips);
            cell.span = to.saturating_sub(from) as u32;
            row.cells.push(cell);
        }
        table.rows.push(row);
    }
    table
}
