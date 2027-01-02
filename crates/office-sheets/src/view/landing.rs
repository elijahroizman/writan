//! Where the rows of a pasted block go: each on the next row that shows, past the ones a filter hides.
//!
//! The paste counts as if no row was hidden. [`Landing`] goes between that and where a row is.

use std::collections::HashSet;

use office_core::model::{CellRef, Range};
use office_engine::collab::fingerprint;

use super::commands::{existing_cells, overlaps, ClipboardRange, PasteKind};
use super::follow::minus;
use super::SheetsView;

/// Why a paste can't go where it would.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteStop {
    /// It hides rows there, and cut cells go in one piece.
    Filter,
    /// Some of the cells are locked, on a protected sheet.
    Locked,
    /// Some are a pivot table's.
    Pivot,
}

/// A cut with rows that a filter hid.
pub(super) struct GappedCut {
    id: String,
    sheet: String,
    source: Range,
    hidden: Vec<u32>,
    /// What tells its text from another.
    text: String,
}

/// What a paste writes besides values: formats, and the merged cells, links, comments and rules.
#[derive(Clone, Copy)]
struct Writes {
    formats: bool,
    rest: bool,
}

/// What tells a text from another, however its lines end.
fn said(text: &str) -> String {
    fingerprint(text.replace("\r\n", "\n").trim_end_matches('\n'))
}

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

    /// What to keep of a cut, if a filter hides some of its rows.
    pub(super) fn gapped(&self, sheet: usize, source: Range, id: &str) -> Option<GappedCut> {
        let mut hidden: Vec<u32> = self.filtered_out(sheet, source.start.row..=source.end.row).into_iter().collect();
        hidden.sort_unstable();
        let name = self.sheets().get(sheet).filter(|_| !hidden.is_empty())?.name.clone();
        let text = said(&self.copy(sheet, source, Some(id)).0);
        Some(GappedCut { id: id.to_string(), sheet: name, source, hidden, text })
    }

    /// How the clipboard's cells land from `to` on, or `None` when a filter is in the way.
    ///
    /// Cut cells can have rows that a filter hid, which would take the places of the ones that show. And as they move, a
    /// formula about all of them has to stay about only them. So those go in one piece.
    pub(super) fn clipboard_landing(&self, sheet: usize, to: CellRef, clipboard: &ClipboardRange, kind: PasteKind) -> Option<Landing> {
        let moving = self.moving(clipboard, kind);
        if moving.is_none() && (!clipboard.cut || clipboard.hidden.is_empty()) {
            return Some(self.landing(sheet, to.row));
        }
        let id = clipboard.move_id.as_deref();
        let last = self.gapped_cut.as_ref().filter(|cut| id == Some(cut.id.as_str())).map(|cut| &cut.sheet);
        let from = moving.map(|cut| &cut.sheet).or(last);
        // A protected sheet keeps its formats, and what's about its cells unless they move.
        let formats = kind == PasteKind::All && self.protection(sheet).is_none();
        let writes = Writes { formats, rest: formats || moving.is_some() };
        let own = from.is_some_and(|from| self.sheets().get(sheet).is_some_and(|s| s.name == *from));
        (!self.filter_stops(sheet, to, clipboard.source, &clipboard.hidden, own, writes)).then(Landing::default)
    }

    /// [`Self::clipboard_landing`] for text. That's all there is of cut cells once the page can't be sure that the
    /// clipboard still has them, and it has the hidden rows too.
    pub(super) fn text_landing(&self, sheet: usize, to: CellRef, text: &str) -> Option<Landing> {
        let Some(cut) = self.gapped_cut.as_ref().filter(|cut| cut.text == said(text)) else { return Some(self.landing(sheet, to.row)) };
        let writes = Writes { formats: false, rest: false };
        (!self.filter_stops(sheet, to, cut.source, &cut.hidden, false, writes)).then(Landing::default)
    }

    /// Whether cells in one piece would end up out of sight, or over what is. They go where the same of their rows are
    /// hidden, such as sideways in their list, if there's nothing in those. `own`: they were cut from this sheet, so what's
    /// left there is theirs.
    fn filter_stops(&self, sheet: usize, to: CellRef, source: Range, gaps: &[u32], own: bool, writes: Writes) -> bool {
        let Some(s) = self.sheets().get(sheet) else { return false };
        let end = CellRef::new(to.row.saturating_add(source.rows() - 1), to.col.saturating_add(source.cols() - 1));
        let hidden = self.filtered_out(sheet, to.row..=end.row);
        if hidden.is_empty() {
            return false;
        }
        let there = |row: &u32| row.checked_sub(source.start.row).is_some_and(|by| hidden.contains(&to.row.saturating_add(by)));
        if gaps.len() != hidden.len() || !gaps.iter().all(there) {
            return true;
        }
        let on = Range { start: to, end };
        let cells = existing_cells(Some(s), on).into_iter().filter(|at| hidden.contains(&at.row));
        let mut cells = cells.filter_map(|at| Some((at, s.cell(at)?)));
        let look = |at: CellRef, style: Option<u32>| writes.formats && !(own && source.contains(at)) && style.unwrap_or(0) != 0;
        if cells.any(|(at, c)| !c.value.is_empty() || crate::cell_has_formula(c) || look(at, c.style)) {
            return true;
        }
        let shown: HashSet<u32> = (to.row..=end.row).filter(|row| !hidden.contains(row)).collect();
        let others = if own { minus(&[on], &[source]) } else { vec![on] };
        writes.rest
            && others.into_iter().any(|r| {
                s.merges.iter().any(|m| overlaps(m, &r) && (m.start.row..=m.end.row).any(|row| hidden.contains(&row)))
                    || !self.carried(sheet, r, &shown, &|row| row).is_empty()
            })
    }

    /// Why a paste can't go there, if it can't. It goes by the cells that would change, not by hidden ones between them.
    pub fn paste_stops(
        &mut self,
        sheet: usize,
        at: Range,
        text: &str,
        clipboard: Option<&ClipboardRange>,
        kind: PasteKind,
    ) -> Option<PasteStop> {
        let guarded = self.protection(sheet).is_some();
        let whole = Range { start: CellRef::new(0, 0), end: CellRef::new(crate::MAX_ROWS - 1, crate::MAX_COLS - 1) };
        let pivots = self.pivot_in(sheet, whole) > 0;
        if !guarded && !pivots && !clipboard.map_or(self.gapped_cut.is_some(), |c| c.cut) {
            return None;
        }
        let mut at = self.in_use(sheet, at);
        if kind == PasteKind::All && !guarded && clipboard.is_some() {
            at = self.over_merged(sheet, at);
        }
        let (landing, rows, cols) = match clipboard {
            Some(c) => match self.clipboard_landing(sheet, at.start, c, kind) {
                Some(landing) => (landing, c.source.rows(), c.source.cols()),
                None => return Some(PasteStop::Filter),
            },
            None => {
                let lines = text.trim_end_matches(['\n', '\r']).split('\n');
                let (rows, cols) = lines.fold((0, 1), |(rows, cols), l| (rows + 1, cols.max(l.split('\t').count() as u32)));
                let one = (rows, cols) == (1, 1);
                match if one { Some(self.landing(sheet, at.start.row)) } else { self.text_landing(sheet, at.start, text) } {
                    Some(landing) => (landing, rows, cols),
                    None => return Some(PasteStop::Filter),
                }
            }
        };
        let last_row = landing.counted(at.end.row + 1).saturating_sub(1).max(at.start.row.saturating_add(rows - 1));
        let last_col = at.end.col.max(at.start.col.saturating_add(cols - 1));
        let end = CellRef::new(last_row.min(landing.last()), last_col.min(crate::MAX_COLS - 1));
        let parts = landing.parts(Range { start: at.start, end });
        let (Some(first), Some(last)) = (parts.first(), parts.last()) else { return None };
        let all = Range { start: first.start, end: last.end };
        if guarded && self.locked_in(sheet, all) && parts.iter().any(|r| self.locked_in(sheet, *r)) {
            return Some(PasteStop::Locked);
        }
        (pivots && parts.iter().any(|r| self.pivot_in(sheet, *r) > 0)).then_some(PasteStop::Pivot)
    }
}

#[cfg(test)]
#[path = "landing_tests.rs"]
mod tests;
