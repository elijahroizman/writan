//! What a pass remembers of the ranges its formulas read, so that a column of formulas over one
//! range, or over ranges that grow from one first cell (`SUM(B$2:B2)` filled down), reads each
//! cell once instead of once per formula.
//!
//! Each answer has the same bits as reading the range again would give:
//!
//! - A total carries on from a shorter range with the same first row and columns, in the same
//!   order of additions. One is never subtracted from another, and a range that starts elsewhere
//!   is added up by itself.
//! - Cells are read as [`Workbook::visit_range`] or [`Workbook::value`] reads them, no further
//!   than the formula asks, and in the same order, up to the same error.
//! - Nothing read while a cell is still being worked out is kept: `value` notes a circular
//!   reference or a chain cut short, and the answer is dropped. In the pass that lists what each
//!   formula reads, to find circular references, every formula reads for itself.
//!
//! All of it belongs to one pass and counts towards [`MAX_LOOKUP_ENTRIES`]. A range used once, or
//! of a few cells, is read directly: remembering it would only cost time.

use std::rc::Rc;

use office_engine::FxHashMap;

use crate::eval::{Bounds, Tally, TallyKind, V};
use crate::{repeated_range, FxHashSet, Workbook, MAX_LOOKUP_ENTRIES};

/// Ranges of fewer cells are read each time. The tests' sheets are small.
const MIN_CELLS: u64 = if cfg!(test) { 3 } else { 64 };

/// Where the ranges a tally can carry on along start: the sheet, the first row, the columns.
type Start = (usize, u32, u32, u32, TallyKind);
type Exact = (usize, u32, u32, u32, u32);
/// A row or column of keys: the sheet, first and last cell along it, its place across, whether
/// it's a row, the type of key looked for, and whether the values go up.
type Line = (usize, u32, u32, u32, bool, std::mem::Discriminant<V>, bool);

/// A range's tally up to `last_row`.
#[derive(Clone, Copy)]
struct TallyEnd {
    last_row: u32,
    tally: Result<Tally, &'static str>,
    /// A cell read for it keeps its stored result, so whatever uses the tally does too.
    kept: bool,
}

struct Sorted {
    numbers: Result<Rc<[f64]>, &'static str>,
    kept: bool,
}

/// The cells of a line that hold one type of value, for an approximate match: the last before the
/// first that passes the key. Only a value past all those before it can be the first.
struct Steps {
    /// Where along the line each cell is.
    cells: Vec<u32>,
    /// Each value past all before it, and its place in `cells`.
    records: Vec<(usize, V)>,
    kept: bool,
}

#[derive(Default)]
pub(crate) struct RangeCaches {
    /// By last row.
    tallies: FxHashMap<Start, Vec<TallyEnd>>,
    tallies_seen: FxHashSet<Start>,
    sorted: FxHashMap<Exact, Sorted>,
    sorted_seen: FxHashSet<Exact>,
    steps: FxHashMap<Line, Steps>,
    steps_seen: FxHashSet<Line>,
}

#[cfg(test)]
thread_local! {
    /// Has every formula read its ranges itself, to compare with.
    pub(crate) static PLAIN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Low, it has small sheets reach it.
    static LIMIT: std::cell::Cell<usize> = const { std::cell::Cell::new(MAX_LOOKUP_ENTRIES) };
}

pub(crate) fn plain() -> bool {
    #[cfg(test)]
    return PLAIN.get();
    #[cfg(not(test))]
    false
}

/// How many entries one pass may remember.
pub(crate) fn limit() -> usize {
    #[cfg(test)]
    return LIMIT.get();
    #[cfg(not(test))]
    MAX_LOOKUP_ENTRIES
}

impl Steps {
    /// Where along the line the match for `key` is.
    fn find(&self, key: &V, up: bool) -> Option<usize> {
        let past = self.records.partition_point(|(_, v)| !crate::eval::passes(v, key, up));
        let end = self.records.get(past).map_or(self.cells.len(), |r| r.0);
        end.checked_sub(1).map(|i| self.cells[i] as usize)
    }
}

impl Workbook<'_> {
    /// Whether what a range of `cells` comes to may be remembered, or taken from memory.
    fn remembers(&self, cells: u64) -> bool {
        cells >= MIN_CELLS && !self.unsettled() && !plain()
    }

    /// Whether what was just read may not be what the cells come to. From the first circular
    /// reference on, so also while every formula's reads are listed (`record_reads`).
    fn unsettled(&self) -> bool {
        self.saw_cycle || self.deep.is_some()
    }

    pub(crate) fn room_for(&self, entries: usize) -> bool {
        entries <= limit().saturating_sub(self.lookup_entries)
    }

    /// Runs `read`, and says whether it read a cell that makes the formula being worked out keep
    /// its stored result, without marking the formula.
    pub(crate) fn noting_kept<T>(&mut self, read: impl FnOnce(&mut Self) -> T) -> (T, bool) {
        let Some(&reader) = self.path.last() else { return (read(self), false) };
        let before = self.kept.remove(&reader);
        let out = read(self);
        let kept = if before { !self.kept.insert(reader) } else { self.kept.remove(&reader) };
        (out, kept)
    }

    pub(crate) fn tally_range(&mut self, (sheet, r0, r1, c0, c1): Bounds<'_>, kind: TallyKind) -> Option<Result<Tally, &'static str>> {
        if !self.remembers(u64::from(r1 - r0 + 1) * u64::from(c1 - c0 + 1)) {
            return None;
        }
        let start = (self.sheet_index(sheet)?, r0, c0, c1, kind);
        if !self.ranges.tallies.contains_key(&start) && !repeated_range(&mut self.ranges.tallies_seen, start) {
            return None;
        }
        let ends = self.ranges.tallies.get(&start).map_or(&[][..], Vec::as_slice);
        let before = ends[..ends.partition_point(|e| e.last_row <= r1)].last().copied();
        let end = match before {
            // An error is the answer for every longer range too.
            Some(end) if end.last_row == r1 || end.tally.is_err() => end,
            _ => {
                let (from, mut tally, kept) = match before {
                    Some(TallyEnd { last_row, tally: Ok(tally), kept }) => (last_row + 1, tally, kept),
                    _ => (r0, Tally::default(), false),
                };
                let (read, kept_now) =
                    self.noting_kept(|book| book.visit_cells(start.0, from, r1, c0, c1, &mut |_, _, v| tally.cell(kind, &v)));
                if self.unsettled() {
                    return None;
                }
                let end = TallyEnd { last_row: r1, tally: read.map(|_| tally), kept: kept || kept_now };
                if self.room_for(1) {
                    let ends = self.ranges.tallies.entry(start).or_default();
                    let i = ends.partition_point(|e| e.last_row < r1);
                    if ends.get(i).is_none_or(|e| e.last_row != r1) {
                        ends.insert(i, end);
                        self.lookup_entries += 1;
                    }
                }
                end
            }
        };
        if end.kept {
            self.keep_reader();
        }
        Some(end.tally)
    }

    pub(crate) fn sorted_range(&mut self, (sheet, r0, r1, c0, c1): Bounds<'_>) -> Option<Result<Rc<[f64]>, &'static str>> {
        let cells = u64::from(r1 - r0 + 1) * u64::from(c1 - c0 + 1);
        if !self.remembers(cells) {
            return None;
        }
        let range = (self.sheet_index(sheet)?, r0, r1, c0, c1);
        if !self.ranges.sorted.contains_key(&range) {
            if !self.room_for(cells as usize + 1) || !repeated_range(&mut self.ranges.sorted_seen, range) {
                return None;
            }
            let mut numbers = Vec::new();
            let (read, kept) = self.noting_kept(|book| {
                book.visit_cells(range.0, r0, r1, c0, c1, &mut |_, _, v| match v {
                    V::Err(e) => Err(e),
                    V::Num(n) => {
                        numbers.push(n);
                        Ok(())
                    }
                    _ => Ok(()),
                })
            });
            // Not a number has no place in the order RANK counts by.
            if self.unsettled() || numbers.iter().any(|n| n.is_nan()) {
                return None;
            }
            let entries = 1 + if read.is_ok() { numbers.len() } else { 0 };
            let numbers = read.map(|_| {
                numbers.sort_by(f64::total_cmp);
                numbers.into()
            });
            // Formulas in the range can have filled the room there was before.
            if !self.room_for(entries) {
                if kept {
                    self.keep_reader();
                }
                return Some(numbers);
            }
            self.lookup_entries += entries;
            self.ranges.sorted.insert(range, Sorted { numbers, kept });
        }
        let Sorted { numbers, kept } = &self.ranges.sorted[&range];
        let (numbers, kept) = (numbers.clone(), *kept);
        if kept {
            self.keep_reader();
        }
        Some(numbers)
    }

    pub(crate) fn step_match(&mut self, (sheet, r0, r1, c0, c1): Bounds<'_>, across: bool, key: &V, up: bool) -> Option<Option<usize>> {
        let (first, last, place) = if across { (c0, c1, r0) } else { (r0, r1, c0) };
        let len = (last - first + 1) as usize;
        if !self.remembers(len as u64) || !matches!(key, V::Num(_) | V::Text(_) | V::Bool(_)) {
            return None;
        }
        let kind = std::mem::discriminant(key);
        let line = (self.sheet_index(sheet)?, first, last, place, across, kind, up);
        if !self.ranges.steps.contains_key(&line) {
            if !self.room_for(2 * len + 1) || !repeated_range(&mut self.ranges.steps_seen, line) {
                return None;
            }
            let mut steps = Steps { cells: Vec::new(), records: Vec::new(), kept: false };
            let (ordered, kept) = self.noting_kept(|book| {
                let mut ordered = true;
                for i in first..=last {
                    let v = if across { book.value(line.0, place, i) } else { book.value(line.0, i, place) };
                    if std::mem::discriminant(&v) != kind {
                        continue;
                    }
                    ordered &= !matches!(v, V::Num(n) if n.is_nan());
                    if steps.records.last().is_none_or(|(_, top)| crate::eval::passes(&v, top, up)) {
                        steps.records.push((steps.cells.len(), v));
                    }
                    steps.cells.push(i - first);
                }
                ordered
            });
            if self.unsettled() || !ordered {
                return None;
            }
            steps.kept = kept;
            let entries = 1 + steps.cells.len() + steps.records.len();
            if !self.room_for(entries) {
                if kept {
                    self.keep_reader();
                }
                return Some(steps.find(key, up));
            }
            self.lookup_entries += entries;
            self.ranges.steps.insert(line, steps);
        }
        if self.ranges.steps[&line].kept {
            self.keep_reader();
        }
        Some(self.ranges.steps[&line].find(key, up))
    }
}

#[cfg(test)]
mod tests;
