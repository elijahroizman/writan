//! Cutting a table's rows across pages, as Word does. Pages are stretches of one flow, so a row that
//! goes on on the next page has what doesn't fit moved down to where that page starts: each cell on
//! its own, after its last line that fits. Every line then has one place in the flow, which is where
//! it's drawn, found and clicked.
//!
//! A table remembers its cuts and what they changed ([`Cut`]), so it can be made whole again when
//! what's above it changes.

use std::sync::Arc;

use office_core::model::Block;

use crate::flow::{cap_beside, cell_content_y, BlockBox, CellBox, FlowLayout, ParaBox, TableBox};

/// Where a table goes on on another page. All in the table's own y.
#[derive(Clone, Debug)]
pub struct Cut {
    /// Where the piece before it ends, and where the one after it starts.
    pub end: f64,
    pub y: f64,
    /// The row it's in, or that starts after it.
    pub row: usize,
    pub inside: bool,
    /// The cells and heights it changed, as they were.
    pub(crate) cells: Vec<(usize, CellBox)>,
    heights: Vec<(usize, f64)>,
    row_was: (f64, bool),
}

const NEAR: f64 = 0.01;

/// Where in a flow what doesn't fit starts.
#[derive(Clone, Debug, PartialEq)]
enum At {
    /// At a block.
    Block(usize),
    /// At a line of a paragraph.
    Line(usize, usize),
    /// At a row of a table in it.
    Row(usize, usize),
    /// In a row, which is cut too, ending there; and whether more is there than would fit.
    InRow(usize, usize, f64, bool),
    /// In a content control.
    In(usize, Box<At>),
}

/// How much of a flow fits.
#[derive(Debug)]
struct Fit {
    /// The bottom of what does.
    bottom: f64,
    /// Something does.
    some: bool,
    /// Where the rest starts, if there's any.
    rest: Option<At>,
}

impl ParaBox {
    /// Line `i`'s top and bottom for the page it's on, from the paragraph's `y`: with the drawings
    /// placed from it.
    pub fn line_extent(&self, i: usize) -> (f64, f64) {
        let l = &self.layout.lines[i];
        // (A drop cap goes with the paragraph it's beside, however far down that paragraph's
        // boxes move the two.)
        let from = if self.spec.floats && i == 0 { 0.0 } else { self.layout.anchor_top(&self.spec, i) };
        (from, self.line_reach(i).max(l.top + l.height))
    }

    /// How far down line `i`'s drawings go, or its top without any.
    pub fn line_reach(&self, i: usize) -> f64 {
        let placed = self.spec.drawings.iter().enumerate().zip(self.spec.placed_floats(&self.layout.anchor_lines));
        let here = placed.filter(|((k, f), _)| self.layout.float_line(*k, f) == i);
        here.map(|(_, f)| f.bottom).fold(self.layout.lines[i].top, f64::max)
    }
}

/// The first line of paragraph `p` that goes on the next page when line `i` doesn't fit and line
/// `first` is its first on this one: `first` when nothing of it can stay. (In a table Word leaves a
/// paragraph's first or last line alone, whatever its widow control says.)
fn keep_lines(p: &ParaBox, i: usize, first: usize) -> usize {
    if p.keep.together && first == 0 {
        0
    } else {
        i
    }
}

/// How much of a flow from `from` on goes above `limit`. With `force` something always does, however
/// little room there is and whatever its text asks to be kept with.
fn fit(flow: &FlowLayout, from: f64, limit: f64, force: bool) -> Fit {
    let blocks = &flow.blocks;
    let mut out = Fit { bottom: from.max(0.0), some: false, rest: None };
    // The block of the first thing on this page, and the bottom of what's before each one after it.
    let mut start = None;
    let mut bottoms: Vec<f64> = Vec::new();
    for (b, block) in blocks.iter().enumerate() {
        if block.bottom_y() <= from + NEAR || matches!(block, BlockBox::Empty { .. }) {
            continue;
        }
        let start = *start.get_or_insert(b);
        bottoms.resize(b + 1 - start, out.bottom);
        let whole = block.top_y() >= from - NEAR;
        let rest = match block {
            BlockBox::Para(p) => {
                let first = p.layout.lines.iter().position(|l| p.y + l.top + l.height > from + NEAR).unwrap_or(0);
                let over = (first..p.layout.lines.len()).find(|&i| p.y + p.line_extent(i).1 > limit + NEAR);
                let end = over.map_or(p.layout.lines.len(), |i| match keep_lines(p, i, first) {
                    end if end == first && force && !out.some => i.max(first + 1),
                    end => end,
                });
                for i in first..end {
                    (out.bottom, out.some) = (out.bottom.max(p.y + p.line_extent(i).1), true);
                }
                over.filter(|_| end < p.layout.lines.len()).map(|_| if end == 0 { None } else { Some(At::Line(b, end)) })
            }
            BlockBox::Table(t) => {
                let mut rest = None;
                for (r, row) in t.rows.iter().enumerate().filter(|(_, r)| t.y + r.y + r.height > from + NEAR) {
                    if t.y + row.y + row.height <= limit + NEAR {
                        (out.bottom, out.some) = (out.bottom.max(t.y + row.y + row.height), true);
                        continue;
                    }
                    let forced = (force && !out.some).then(|| t.force_row(r, from - t.y, limit - t.y));
                    if forced.is_some_and(|(end, _)| end >= row.y + row.height - NEAR) {
                        (out.bottom, out.some) = (t.y + row.y + row.height, true);
                        continue;
                    }
                    rest = Some(match forced.or_else(|| Some((t.fit_row(r, from - t.y, limit - t.y)?, false))) {
                        Some((end, forced)) => {
                            (out.bottom, out.some) = (out.bottom.max(t.y + end), true);
                            Some(At::InRow(b, r, end, forced))
                        }
                        // One that started before has nothing on this page.
                        None if t.y + row.y < from - NEAR => Some(At::InRow(b, r, from - t.y, false)),
                        None if r > 0 => Some(At::Row(b, r)),
                        None => None,
                    });
                    break;
                }
                rest
            }
            BlockBox::Preview { y, flow, .. } => {
                let inner = fit(flow, from - y, limit - y, force && !out.some);
                if inner.some {
                    (out.bottom, out.some) = (out.bottom.max(y + inner.bottom), true);
                }
                inner.rest.map(|at| (inner.some || !whole).then(|| At::In(b, Box::new(at))))
            }
            BlockBox::Empty { .. } => None,
        };
        let Some(rest) = rest else { continue };
        if let Some(at) = rest {
            out.rest = Some(at);
            return out;
        }
        // Nothing of this block fits: it goes, with the headings that stay with it.
        let mut cut = b;
        while cut > start && whole && b - cut < 16 {
            let with = |p: &ParaBox| p.keep.with_next || cap_beside(blocks, cut - 1);
            if !matches!(&blocks[cut - 1], BlockBox::Para(p) if with(p) && p.y >= from - NEAR) {
                break;
            }
            cut -= 1;
        }
        if cut == start && force {
            cut = b;
        }
        (out.bottom, out.some) = (bottoms[cut - start], cut > start);
        out.rest = Some(At::Block(cut));
        return out;
    }
    out
}

/// The least of a flow from `from` on that can go on a page: the bottom of it, if anything's left.
fn least(flow: &FlowLayout, from: f64) -> Option<f64> {
    let mut last = None;
    for block in &flow.blocks {
        if block.bottom_y() <= from + NEAR {
            continue;
        }
        let ends: Vec<f64> = match block {
            BlockBox::Para(p) => (0..p.layout.lines.len()).map(|i| p.y + p.line_extent(i).1).filter(|y| *y > from + NEAR).collect(),
            BlockBox::Table(t) => {
                let rows = t.rows.iter().enumerate().filter(|(_, r)| t.y + r.y + r.height > from + NEAR);
                rows.flat_map(|(r, row)| [t.y + t.least(r, from - t.y).min(row.y + row.height), t.y + row.y + row.height]).collect()
            }
            BlockBox::Preview { y, flow, .. } => least(flow, from - y).into_iter().map(|b| b + y).chain([block.bottom_y()]).collect(),
            BlockBox::Empty { .. } => continue,
        };
        for end in ends {
            if fit(flow, from, end, false).some {
                return Some(end);
            }
            last = Some(end);
        }
    }
    last
}

/// Moves what's in a flow from `at` on down to start at `to`, and answers how far.
fn push(flow: &mut FlowLayout, at: &At, from: f64, to: f64) -> f64 {
    let (b, moved) = match at {
        At::Block(b) => {
            let top = flow.blocks[*b].top_y() + if let BlockBox::Para(p) = &flow.blocks[*b] { p.line_extent(0).0 } else { 0.0 };
            flow.blocks[*b].move_by(to - top);
            (*b, to - top)
        }
        At::Line(b, i) => {
            let BlockBox::Para(p) = &mut flow.blocks[*b] else { return 0.0 };
            let by = to - p.y - p.line_extent(*i).0;
            Arc::make_mut(&mut p.layout).move_lines(&p.spec, *i, by);
            (*b, by)
        }
        At::Row(b, r) => {
            let BlockBox::Table(t) = &mut flow.blocks[*b] else { return 0.0 };
            let was = t.height;
            t.push_rows(*r, from - t.y, to - t.y);
            (*b, t.height - was)
        }
        At::InRow(b, r, end, force) => {
            let BlockBox::Table(t) = &mut flow.blocks[*b] else { return 0.0 };
            let was = t.height;
            t.cut_row(*r, from - t.y, *end, to - t.y, *force);
            t.forget();
            (*b, t.height - was)
        }
        At::In(b, at) => {
            let BlockBox::Preview { y, flow, .. } = &mut flow.blocks[*b] else { return 0.0 };
            (*b, push(flow, at, from - *y, to - *y))
        }
    };
    flow.blocks[b + 1..].iter_mut().for_each(|b| b.move_by(moved));
    flow.height += moved;
    moved
}

/// What [`BlockBox::each_table`] does to a table.
pub type EachTable<'a> = dyn FnMut(&mut TableBox, f64, Option<&[Block]>) -> bool + 'a;

impl BlockBox {
    /// Moves the block down its flow.
    pub fn move_by(&mut self, dy: f64) {
        match self {
            BlockBox::Para(p) => p.y += dy,
            BlockBox::Table(t) => {
                t.y += dy;
                t.from += dy;
                t.anchor = t.anchor.map(|at| at + dy);
            }
            BlockBox::Preview { y, from, .. } => {
                *y += dy;
                *from += dy;
            }
            BlockBox::Empty { y, .. } => *y += dy,
        }
    }

    /// Visits the tables in the text of the block, itself or in a content control, from the top down,
    /// with where each one's top is from the block's, and the blocks its paths are in where those
    /// aren't the story's, until `f` says to stop. What `f` does to a table's height moves what's
    /// below it.
    pub fn each_table(&mut self, f: &mut EachTable) -> bool {
        fn inside(block: &mut BlockBox, dy: f64, story: Option<&[Block]>, f: &mut EachTable) -> bool {
            match block {
                BlockBox::Table(t) if t.anchor.is_none() => f(t, dy, story),
                BlockBox::Preview { flow, blocks, .. } => {
                    for i in 0..flow.blocks.len() {
                        let (top, was) = (flow.blocks[i].top_y(), flow.blocks[i].bottom_y());
                        let on = inside(&mut flow.blocks[i], dy + top, Some(blocks), f);
                        let by = flow.blocks[i].bottom_y() - was;
                        if by != 0.0 {
                            flow.blocks[i + 1..].iter_mut().for_each(|b| b.move_by(by));
                            flow.height += by;
                        }
                        if !on {
                            return false;
                        }
                    }
                    true
                }
                _ => true,
            }
        }
        inside(self, 0.0, None, f)
    }

    /// Whether a table in it is cut across pages.
    pub fn is_cut(&self) -> bool {
        match self {
            BlockBox::Table(t) => !t.cuts.is_empty(),
            BlockBox::Preview { flow, .. } => flow.blocks.iter().any(BlockBox::is_cut),
            _ => false,
        }
    }

    /// Makes its tables whole again from `y` (of the block's own) on.
    pub fn join(&mut self, y: f64) {
        self.each_table(&mut |t, dy, _| {
            t.join(y - dy);
            true
        });
    }
}

impl TableBox {
    /// The cells row `r` runs through that have something in them after `from`.
    fn covering(&self, r: usize, from: f64) -> Vec<usize> {
        let through = |c: &CellBox| (c.row as usize..(c.row + c.row_span) as usize).contains(&r) && c.y + c.height > from + NEAR;
        let spanning = self.spanning_cells.iter().copied().filter(|&i| (self.cells[i].row as usize) < r);
        spanning.chain(self.row_cell_starts[r]..self.row_cell_starts[r + 1]).filter(|&i| through(&self.cells[i])).collect()
    }

    /// Where the piece of row `r` a page starts with goes on from, in the table's y.
    fn piece_from(&self, r: usize, from: f64) -> f64 {
        from.max(self.rows[r].y)
    }

    /// Where the text of cell `i` starts when a page is cut in it: at its top, wherever it's aligned.
    pub fn text_top(&self, i: usize) -> f64 {
        let cell = &self.cells[i];
        cell.y
            + if cell.look.turn != 0 {
                0.0
            } else if cell.room.is_none() {
                cell.look.margins[0]
            } else {
                cell.content_y
            }
    }

    /// Whether row `r` is cut when it doesn't fit, rather than going on the next page whole.
    pub fn splits(&self, r: usize) -> bool {
        let row = &self.rows[r];
        !row.whole && !row.exact && !(row.header && self.rows[..r].iter().all(|r| r.header))
    }

    /// Where row `r` ends on a page whose room ends at `limit`, when it goes on on the next: with at
    /// least a line of every cell that starts in it, as in Word. `None` when it can't. `from` is where
    /// the page starts.
    pub fn fit_row(&self, r: usize, from: f64, limit: f64) -> Option<f64> {
        self.splits(r).then(|| self.fit_any(r, from, limit, false))?
    }

    fn fit_any(&self, r: usize, from: f64, limit: f64, force: bool) -> Option<f64> {
        let starts = from <= self.rows[r].y + NEAR;
        let (mut end, mut some, mut rest) = (self.piece_from(r, from), false, false);
        for i in self.covering(r, from) {
            let cell = &self.cells[i];
            let m = &cell.look.margins;
            if cell.look.turn != 0 {
                // Turned text is all on the page its cell starts on.
                if cell.room.is_none() {
                    let bottom = cell.y + m[0] + cell.turned_length() + m[2];
                    if bottom > limit + NEAR && !force {
                        return None;
                    }
                    (end, some) = (end.max(bottom), true);
                }
                continue;
            }
            let top = self.text_top(i);
            let fit = fit(&cell.content, from - top, limit - m[2] - top, force);
            if fit.some {
                (end, some) = (end.max(top + fit.bottom + m[2]), true);
            }
            if fit.rest.is_some() {
                if !fit.some && starts && cell.row as usize == r {
                    return None;
                }
                rest = true;
            }
        }
        (some && rest && (force || end <= limit + NEAR)).then_some(end)
    }

    /// The bottom of the least of row `r` that can go on a page starting at `from`.
    pub fn least(&self, r: usize, from: f64) -> f64 {
        let row = &self.rows[r];
        let starts = from <= row.y + NEAR;
        let bottoms = self.covering(r, from).into_iter().filter_map(|i| {
            let cell = &self.cells[i];
            let m = &cell.look.margins;
            if starts && (cell.row as usize) < r {
                return None;
            }
            if cell.look.turn != 0 {
                return cell.room.is_none().then(|| cell.y + m[0] + cell.turned_length() + m[2]);
            }
            let top = self.text_top(i);
            least(&cell.content, from - top).map(|b| top + b + m[2])
        });
        let least = if starts { bottoms.fold(row.y, f64::max) } else { bottoms.fold(f64::INFINITY, f64::min) };
        if least.is_finite() {
            least.min(row.y + row.height)
        } else {
            row.y + row.height
        }
    }

    /// Where row `r` ends on a page that starts with it and has no room for it, whatever the row
    /// says about being cut: something has to go on the page. With nothing to go on, that's the end
    /// of the room. And whether more has to go there than would.
    pub fn force_row(&self, r: usize, from: f64, limit: f64) -> (f64, bool) {
        if let Some(end) = self.fit_any(r, from, limit, false) {
            return (end, false);
        }
        // The least that may be on its own, or a line that asks to be kept with others when that's less.
        let kept = self.fit_any(r, from, self.least(r, from), false).unwrap_or(f64::INFINITY);
        let any = self.fit_any(r, from, limit, true).unwrap_or(limit.max(self.piece_from(r, from) + 1.0));
        (kept.min(any).min(self.rows[r].y + self.rows[r].height), any < kept)
    }

    /// Cuts row `r`, on a page from `from` on, at `end`: the rest goes on at `to`. With `force`, each
    /// cell has something before that, whether it fits or not.
    pub fn cut_row(&mut self, r: usize, from: f64, end: f64, to: f64, force: bool) {
        let row_was = (self.rows[r].natural_height, self.rows[r].exact);
        let mut cells = Vec::new();
        // The row goes down to its longest cell, and no less than what's left of the height it asks for.
        let mut bottom = to + (self.rows[r].min_height - (end - self.rows[r].y)).max(0.0);
        for i in self.covering(r, from) {
            cells.push((i, self.cells[i].clone()));
            self.cut_cell(i, from, end, to, force);
            let cell = &self.cells[i];
            if cell.row_span == 1 && cell.look.turn == 0 {
                bottom = bottom.max(cell.y + cell.need());
            }
        }
        let row = &mut self.rows[r];
        (row.natural_height, row.exact) = (bottom - row.y, false);
        let heights = self.restretch();
        self.cuts.push(Cut { end, y: to, row: r, inside: true, cells, heights, row_was });
    }

    /// Moves what cells that run on from the rows before into row `r` have after its top down past
    /// it, when a page starts there.
    pub fn cut_above(&mut self, r: usize, from: f64) {
        let at = self.rows[r].y;
        if self.spanning_cells.is_empty() || self.cuts.iter().any(|c| c.y == at) {
            return;
        }
        let cells = self.cut_spans(r, from, at);
        if !cells.is_empty() {
            let heights = self.restretch();
            let row_was = (self.rows[r].natural_height, self.rows[r].exact);
            self.cuts.push(Cut { end: at, y: at, row: r, inside: false, cells, heights, row_was });
        }
    }

    /// Cuts the cells that run on into row `r` above it, on a page from `from` on. Answers them as they were.
    fn cut_spans(&mut self, r: usize, from: f64, to: f64) -> Vec<(usize, CellBox)> {
        let at = self.rows[r].y;
        let mut cells = self.covering(r, at);
        cells.retain(|&i| (self.cells[i].row as usize) < r);
        let was = cells.iter().map(|&i| (i, self.cells[i].clone())).collect();
        cells.into_iter().for_each(|i| self.cut_cell(i, from, at, to, false));
        was
    }

    /// Moves what doesn't fit in a cell above `end`, on a page from `from` on, down to `to`.
    fn cut_cell(&mut self, i: usize, from: f64, end: f64, to: f64, force: bool) {
        let cell = &mut self.cells[i];
        let m = cell.look.margins;
        let first = cell.room.is_none();
        if first {
            cell.room = Some(end - cell.y);
        }
        if cell.look.turn != 0 {
            return;
        }
        if first {
            cell.content_y = m[0];
        }
        let top = cell.y + cell.content_y;
        let (from, limit) = (from - top, end - m[2] - top);
        let fitted = fit(&cell.content, from, limit, force);
        match fitted.rest {
            Some(at) => {
                push(&mut cell.content, &at, from, to + m[0] - top);
                cell.goes_on = true;
            }
            // All of it is on its first page: it sits there as it would in a cell that ends there.
            None if first => cell.content_y = cell_content_y(end - cell.y, cell.need(), &cell.look),
            None => {}
        }
    }

    /// Moves row `r` and those after it down to `to`, on another page than the rows before.
    fn push_rows(&mut self, r: usize, from: f64, to: f64) {
        let end = self.rows[r].y;
        self.cut_spans(r, from, to);
        self.cuts.push(Cut { end, y: to, row: r, inside: false, cells: Vec::new(), heights: Vec::new(), row_was: (0.0, false) });
        self.restretch();
        self.forget();
    }

    /// Forgets how to undo its cuts: it's in a cell, which remembers what it was.
    fn forget(&mut self) {
        for cut in &mut self.cuts {
            cut.cells = Vec::new();
            cut.heights = Vec::new();
        }
        // (One that changed nothing but cells is only in the way.)
        self.cuts.retain(|c| c.y > c.end);
    }

    /// How far below the row before it row `r` is, on another page.
    fn gap(&self, r: usize) -> f64 {
        self.cuts.iter().filter(|c| c.row == r && !c.inside).map(|c| c.y - c.end).sum()
    }

    /// Undoes the cuts after `y`.
    pub fn join(&mut self, y: f64) {
        while let Some(cut) = self.cuts.pop_if(|c| c.y > y + NEAR) {
            cut.cells.into_iter().for_each(|(i, cell)| self.cells[i] = cell);
            cut.heights.into_iter().for_each(|(r, h)| self.rows[r].height = h);
            (self.rows[cut.row].natural_height, self.rows[cut.row].exact) = cut.row_was;
            self.stack_rows();
        }
    }

    /// Works the rows' heights out again from what's in them. Answers the ones that changed, as they were.
    fn restretch(&mut self) -> Vec<(usize, f64)> {
        let mut heights: Vec<f64> = self.rows.iter().map(|r| r.natural_height).collect();
        for &i in &self.spanning_cells {
            let cell = &self.cells[i];
            let (r0, r1) = (cell.row as usize, (cell.row + cell.row_span) as usize);
            let have = heights[r0..r1].iter().sum::<f64>() + (r0 + 1..r1).map(|r| self.gap(r)).sum::<f64>();
            if cell.need() > have && cell.look.turn == 0 {
                heights[r1 - 1] += cell.need() - have;
            }
        }
        let mut was = Vec::new();
        for (r, h) in heights.into_iter().enumerate() {
            if h != self.rows[r].height {
                was.push((r, std::mem::replace(&mut self.rows[r].height, h)));
            }
        }
        self.stack_rows();
        was
    }

    /// Puts the rows one under another, and the cells in them.
    fn stack_rows(&mut self) {
        let mut y = 0.0;
        for r in 0..self.rows.len() {
            self.rows[r].y = y + self.gap(r);
            y = self.rows[r].y + self.rows[r].height;
        }
        self.height = y;
        for cell in &mut self.cells {
            let (r0, r1) = (cell.row as usize, (cell.row + cell.row_span) as usize);
            cell.y = self.rows[r0].y;
            cell.height = self.rows[r1 - 1].y + self.rows[r1 - 1].height - cell.y;
            if cell.look.turn == 0 && !cell.goes_on {
                cell.content_y = cell_content_y(cell.room.unwrap_or(cell.height), cell.need(), &cell.look);
            }
        }
    }

    /// The pieces row `r` is in: its top and bottom on each page it's on.
    pub fn pieces(&self, r: usize) -> impl Iterator<Item = (f64, f64)> + '_ {
        let row = &self.rows[r];
        let from = self.cuts.partition_point(|c| c.row < r);
        let cuts = self.cuts[from..].iter().take_while(move |c| c.row == r).filter(|c| c.inside);
        let tops = std::iter::once(row.y).chain(cuts.clone().map(|c| c.y));
        tops.zip(cuts.map(|c| c.end).chain([row.y + row.height]))
    }
}
