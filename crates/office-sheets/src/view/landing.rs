//! Where the rows of a pasted block go: each on the next row that shows, past the ones a filter hides.
//!
//! The paste counts as if no row was hidden. [`Landing`] goes between that and where a row is.

use std::collections::HashSet;

use office_core::model::{CellRef, Range};

use super::commands::{existing_cells, overlaps, PendingCut};
use super::follow::minus;
use super::SheetsView;

/// The rows a filter hides from the first a paste goes to on.
#[derive(Default)]
pub(super) struct Landing {
    /// In order.
    hidden: Vec<u32>,
    /// What each of them counts as: the same as the next row that shows.
    counts: Vec<u32>,
}

impl Landing {
    /// Where the row that counts as `row` is.
    pub fn row(&self, row: u32) -> u32 {
        row.saturating_add(self.counts.partition_point(|&c| c <= row) as u32)
    }

    /// What a row counts as.
    pub fn counted(&self, row: u32) -> u32 {
        row - self.hidden.partition_point(|&r| r < row) as u32
    }

    pub fn hides(&self, row: u32) -> bool {
        self.hidden.binary_search(&row).is_ok()
    }

    /// What the sheet's last row that shows counts as.
    pub fn last(&self) -> u32 {
        crate::MAX_ROWS - 1 - self.hidden.len() as u32
    }

    /// Where the cells of a range are, which hidden rows split.
    pub fn parts(&self, range: Range) -> Vec<Range> {
        if range.start.row > range.end.row {
            return Vec::new();
        }
        let (mut from, last) = (self.row(range.start.row), self.row(range.end.row));
        let rows = |from: u32, to: u32| Range { start: CellRef::new(from, range.start.col), end: CellRef::new(to, range.end.col) };
        let place = |row: u32| self.hidden.partition_point(|&r| r < row);
        let mut parts = Vec::new();
        for &gap in &self.hidden[place(from)..place(last)] {
            if gap > from {
                parts.push(rows(from, gap - 1));
            }
            from = gap + 1;
        }
        parts.push(rows(from, last));
        parts
    }

    /// Where a range is when it stays in one piece.
    pub fn whole(&self, range: Range) -> Option<Range> {
        let parts = self.parts(range);
        (parts.len() == 1).then(|| parts[0])
    }
}

impl SheetsView {
    /// How a block pasted from `row` on lands.
    pub(super) fn landing(&self, sheet: usize, row: u32) -> Landing {
        let mut hidden: Vec<u32> = self.filtered_out(sheet, row..=crate::MAX_ROWS - 1).into_iter().collect();
        hidden.sort_unstable();
        let counts = hidden.iter().zip(0..).map(|(row, before)| row - before).collect();
        Landing { hidden, counts }
    }

    /// The last of the `rows` rows that a block pasted from `row` on goes to.
    pub fn paste_end(&self, sheet: usize, row: u32, rows: u32) -> u32 {
        self.landing(sheet, row).row(row.saturating_add(rows.saturating_sub(1)))
    }

    /// Whether a filter is in the way of the cells cut as `id` at `at`, so that pasting them does nothing.
    pub fn cut_meets_filter(&self, sheet: usize, at: Range, id: &str) -> bool {
        let cut = self.pending_cut.as_ref().filter(|cut| cut.id == id);
        cut.is_some_and(|cut| self.filter_stops(sheet, self.over_merged(sheet, at).start, cut))
    }

    /// Cut cells move in one piece, as a formula about all of them has to stay about only them. So they can't go past
    /// hidden rows, and would end up out of sight or over what is. Moved sideways in a filtered list, the cells in its
    /// hidden rows stay in those, which is fine where nothing else is there.
    pub(super) fn filter_stops(&self, sheet: usize, to: CellRef, cut: &PendingCut) -> bool {
        let Some(s) = self.sheets().get(sheet) else { return false };
        let source = cut.source;
        let end = CellRef::new(to.row.saturating_add(source.rows() - 1), to.col.saturating_add(source.cols() - 1));
        let hidden = self.filtered_out(sheet, to.row..=end.row);
        if hidden.is_empty() {
            return false;
        }
        if s.name != cut.sheet || to.row != source.start.row {
            return true;
        }
        let shown: HashSet<u32> = (to.row..=end.row).filter(|row| !hidden.contains(row)).collect();
        let holds =
            |at: &CellRef| s.cell(*at).is_some_and(|c| !c.value.is_empty() || crate::cell_has_formula(c) || c.style.unwrap_or(0) != 0);
        minus(&[Range { start: to, end }], &[source]).into_iter().any(|r| {
            existing_cells(Some(s), r).iter().any(|at| hidden.contains(&at.row) && holds(at))
                || s.merges.iter().any(|m| overlaps(m, &r) && (m.start.row..=m.end.row).any(|row| hidden.contains(&row)))
                || !self.carried(sheet, r, &shown, &|row| row).is_empty()
        })
    }
}

#[cfg(test)]
#[path = "landing_tests.rs"]
mod tests;
