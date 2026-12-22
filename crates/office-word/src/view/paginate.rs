//! Cutting each section's flow into pages: lines and table rows fill a page's body, and a page
//! ends early for a page break, to keep a heading with what follows it, or to avoid a
//! paragraph's first or last line alone on a page (widow and orphan control).
//!
//! A section with columns of text is cut into columns the same way, each one a page of its own
//! here (a [`Slot`]) that `joins` the page before it, as a continuous section does; footnotes go
//! at the foot of their column. Before a continuous section break, the last page's columns are
//! made level ([`balance_last_page`]).
//!
//! Each pagination pass records per-page checkpoints (`PaginationCache`) so body edits only
//! build units for and repaginate the dirty span, reusing unchanged prefix pages and stopping as
//! soon as a downstream page boundary converges with the previous pagination.

use std::collections::HashMap;

use office_core::model::{Block, Body, Document, Inline, Table};
use office_core::xml::{ns, Element};
use office_engine::flow::{BlockBox, CellBox, FlowLayout, Keep, TableBox};
use office_engine::measure::Measurer;
use office_engine::para::LineEnd;
use office_engine::pos::Path;

use super::resolve::emu_px;
use super::{NoteSlice, Page, WordView, NOTE_SEPARATOR};
use crate::sections::Section;
use crate::{word, NoteKind, StoryKind};

/// Something that goes on one page: a line of a paragraph, or a table row, which is cut in two when
/// it doesn't fit ([`UnitStream::split`]).
#[derive(Clone, Debug)]
struct Unit {
    /// Local index into `SectionFlow.flow.blocks`.
    block: usize,
    /// Sub-unit index within `block` (0-based line or table row).
    sub: usize,
    top: f64,
    bottom: f64,
    /// Which of its paragraph's units it is (0 for a row). The floats a line moved down past are a
    /// unit of their own before it.
    line: usize,
    /// The line of text it is, or that its floats are above, of how many.
    text: (usize, usize),
    keep: Keep,
    /// A page break ends this line.
    break_after: bool,
    /// A column break ends this line.
    col_break: bool,
    /// The footnotes referenced in it, by index in the layer's `notes`.
    notes: Vec<usize>,
    /// The row of a table in the text it is, or is the part of on a page.
    row: Option<usize>,
}

/// Checkpoint saved for each page so incremental pagination can reuse unchanged prefix/suffix pages.
#[derive(Clone, Debug)]
pub(crate) struct PageCheckpoint {
    pub(crate) start_block: usize,
    pub(crate) start_sub: usize,
    /// Highest local block index inspected while forming this page (including lookahead overflow).
    pub(crate) max_block_read: usize,
    /// Where the next page after this one starts (block, sub-unit).
    pub(crate) next_block: usize,
    pub(crate) next_sub: usize,
    /// Whether the final unit on this page ended with an explicit page break.
    pub(crate) ended_with_break_after: bool,
    /// `blocks[start_block].top_y()` when this page was formed, for O(1) vertical shift on suffix reuse.
    pub(crate) start_block_y: f64,
    /// Footnote carry entering this page.
    pub(crate) carry_in: Vec<(usize, f64)>,
    /// Footnote carry leaving this page.
    pub(crate) carry_out: Vec<(usize, f64)>,
    /// True for normal body-flowing pages; false for trailing notes-only or empty-section pages.
    pub(crate) is_body_page: bool,
    /// True for trailing endnote-only pages appended after the last body/footnote page.
    pub(crate) is_endnote_page: bool,
    /// Where it is, and where the one after it goes: (column, page of the section).
    pub(crate) slot: Slot,
    pub(crate) next: Slot,
}

/// A column of text on a page: which column, on which of its section's pages.
pub(crate) type Slot = (usize, usize);

/// Where the column after `slot` goes, of `columns`: the next one, or the first on a new page.
fn next_slot((col, page): Slot, columns: usize, new_page: bool) -> Slot {
    if new_page || col + 1 >= columns {
        (0, page + 1)
    } else {
        (col + 1, page)
    }
}

/// Cached endnote slice layout at the end of the last section, reused when referenced endnotes,
/// width, available room on the last body page, and trailing even/odd header parity stay compatible.
#[derive(Clone, Debug)]
pub(crate) struct CachedEndnotes {
    pub(crate) order: Vec<usize>,
    pub(crate) text_w_bits: u64,
    pub(crate) first_room: f64,
    pub(crate) first_page_slices: Vec<NoteSlice>,
    pub(crate) extra_pages: Vec<Vec<NoteSlice>>,
    pub(crate) first_extra_even: bool,
    /// The next column after the text, whether it's on the section's first page, and the room that
    /// page has when it's shared.
    first_extra_slot: (usize, bool, Option<Join>),
}

/// Cached pagination state from the previous layout pass.
#[derive(Clone, Debug, Default)]
pub(crate) struct PaginationCache {
    pub(crate) pages: Vec<PageCheckpoint>,
    pub(crate) section_page_counts: Vec<usize>,
    /// Where each section could go on under the one before, whether or not it did.
    joins: Vec<Option<Join>>,
    /// The pages as paginated, each showing one section, when some page shows several.
    split_pages: Option<Vec<Page>>,
    pub(crate) endnotes: Option<CachedEndnotes>,
    /// Sparse sorted `(top_level_block_idx, endnote_indices)` for incremental endnote-reference updates.
    pub(crate) block_endnote_refs: Vec<(u32, Vec<usize>)>,
    pub(crate) endnote_refs_valid: bool,
    #[cfg(test)]
    pub(crate) endnote_slice_reuses: usize,
    #[cfg(test)]
    pub(crate) endnote_slice_rebuilds: usize,
}

/// The room left under a section's last line for a continuous section to start in: where it starts
/// on the page, and where the room ends.
#[derive(Copy, Clone, Debug, PartialEq)]
struct Join {
    y: f64,
    bottom: f64,
}

impl Join {
    fn same(a: Option<Join>, b: Option<Join>) -> bool {
        match (a, b) {
            (Some(a), Some(b)) => (a.y - b.y).abs() < 1e-4 && (a.bottom - b.bottom).abs() < 1e-4,
            (None, None) => true,
            _ => false,
        }
    }
}

/// The number of the page after `pages`, or of the last one for a section going on under it.
fn next_number(pages: &[Page], joins: bool) -> u32 {
    pages.last().map_or(0, |p| p.number) + u32::from(!joins || pages.is_empty())
}

/// The number the page after `pages` shows in section `si`, or the last one's for a section going
/// on under it: one more, unless it's the section's first page of its own and the section starts
/// its numbers afresh. Odd and even pages go by it, as in Word.
fn next_shown(pages: &[Page], si: usize, start: Option<u32>, joins: bool) -> u32 {
    // Whose page the last one is: what goes on it, in its next column or under it, joins it.
    let own = pages.iter().rev().find(|p| !p.joins).is_some_and(|p| p.section == si);
    match pages.last() {
        Some(p) if joins => p.shown,
        Some(p) if own => p.shown + 1,
        last => start.unwrap_or(last.map_or(0, |p| p.shown) + 1),
    }
}

/// Where section `si` can start on the last of `pages`, when it's continuous and has the same
/// paper as the section before it.
fn join_of(view: &WordView, si: usize, pages: &[Page]) -> Option<Join> {
    let (before, this) = (view.sections.get(si.checked_sub(1)?)?, &view.sections[si]);
    let paper = |s: &Section| (s.page_width, s.page_height);
    if this.section.start != "continuous" || paper(&before.section) != paper(&this.section) {
        return None;
    }
    let starts_page = |b: &BlockBox| matches!(b, BlockBox::Para(p) if p.keep.page_break_before);
    if this.flow.blocks.first().is_some_and(starts_page) {
        return None;
    }
    // Under the longest column on the last page and what floats in it, and above every column's notes.
    let start = pages.iter().rposition(|p| !p.joins).unwrap_or(0);
    let on_page = pages.get(start..).filter(|p| !p.is_empty())?;
    let notes = |p: &Page| if p.footnotes.is_empty() { 0.0 } else { slices_height(&p.footnotes) + NOTE_SEPARATOR };
    let y = on_page.iter().map(|p| p.body_y + (p.bottom.max(p.content_bottom) - p.top).max(0.0)).fold(f64::NEG_INFINITY, f64::max);
    let bottom = on_page.iter().map(|p| p.notes_bottom - notes(p)).fold(f64::INFINITY, f64::min);
    Some(Join { y, bottom })
}

/// Puts the sections that share a page on one page: the first one's, with its header and footer.
fn join_pages(split: &[Page]) -> Vec<Page> {
    let mut out: Vec<Page> = Vec::with_capacity(split.len());
    for p in split {
        match out.last_mut().filter(|_| p.joins) {
            Some(page) => {
                let mut part = p.part();
                let (f, e) = (page.footnotes.len() as u32, page.endnotes.len() as u32);
                part.footnotes = (f, f + p.footnotes.len() as u32);
                part.endnotes = (e, e + p.endnotes.len() as u32);
                page.more.push(part);
                page.footnotes.extend_from_slice(&p.footnotes);
                page.endnotes.extend_from_slice(&p.endnotes);
            }
            None => out.push(p.clone()),
        }
    }
    out
}

/// Per-section dirty hint from `WordView::layout_inner` for incremental pagination.
#[derive(Clone, Debug)]
pub(crate) enum SectionDirty {
    Clean,
    Partial { dirty_lo: usize, dirty_hi: usize, delta: isize, old_height: f64 },
}

const FOOTNOTE: &str = "footnoteReference";

/// The note ids referenced inside a raw inline, by `local` (`footnoteReference` or
/// `endnoteReference`).
fn note_refs(el: &Element, local: &str, out: &mut Vec<String>) {
    if el.is(ns::W, local) {
        if let Some(id) = el.attr_ns(ns::W, "id") {
            out.push(id.to_string());
        }
    }
    for c in el.elements() {
        note_refs(c, local, out);
    }
}

/// The notes referenced in some blocks, at any depth, by `local` as for [`note_refs`].
fn block_notes(blocks: &[Block], local: &str, ids: &HashMap<String, usize>, out: &mut Vec<usize>) {
    for b in blocks {
        match b {
            Block::Paragraph(p) => {
                for inline in &p.content {
                    if let Inline::Raw { xml } = inline {
                        let mut refs = Vec::new();
                        note_refs(xml, local, &mut refs);
                        out.extend(refs.iter().filter_map(|r| ids.get(r.as_str())));
                    }
                }
            }
            Block::Table(t) => {
                for row in &t.rows {
                    for cell in &row.cells {
                        block_notes(&cell.blocks, local, ids, out);
                    }
                }
            }
            Block::Raw { xml, .. } => {
                let mut refs = Vec::new();
                note_refs(xml, local, &mut refs);
                out.extend(refs.iter().filter_map(|r| ids.get(r.as_str())));
            }
        }
    }
}

fn push_block_units(
    block: &BlockBox,
    block_idx: usize,
    sub: &mut usize,
    y: f64,
    body: &[Block],
    ids: &HashMap<String, usize>,
    out: &mut Vec<Unit>,
) {
    match block {
        BlockBox::Para(p) => {
            // Each reference's offset in the paragraph, for finding the line it's on.
            let mut refs: Vec<(u32, usize)> = Vec::new();
            if !ids.is_empty() {
                if let Some(para) = office_engine::pos::para(body, &p.path) {
                    let mut offset = 0;
                    for inline in &para.content {
                        if let Inline::Raw { xml } = inline {
                            let mut found = Vec::new();
                            note_refs(xml, FOOTNOTE, &mut found);
                            refs.extend(found.iter().filter_map(|r| ids.get(r.as_str())).map(|&n| (offset, n)));
                        }
                        offset += office_engine::text::inline_len(inline);
                    }
                }
            }
            let n = p.layout.lines.len();
            let start = out.len();
            for (i, l) in p.layout.lines.iter().enumerate() {
                let last = i + 1 == n;
                let notes = if refs.is_empty() {
                    Vec::new()
                } else {
                    let found: Vec<usize> = refs.iter().filter(|(o, _)| *o >= l.start && (*o < l.end || last)).map(|(_, n)| *n).collect();
                    refs.retain(|(o, _)| *o >= l.end || last);
                    found
                };
                let (from, to) = p.line_extent(i);
                let mut unit = Unit {
                    block: block_idx,
                    sub: 0,
                    notes,
                    top: y + p.y + from,
                    bottom: y + p.y + to,
                    line: 0,
                    text: (i, n),
                    keep: p.keep,
                    break_after: l.ends == LineEnd::PageBreak,
                    col_break: l.ends == LineEnd::ColumnBreak,
                    row: None,
                };
                // Text below its own floats can go on the page after them when it has to.
                let text_top = y + p.y + l.page_from;
                if text_top > unit.top + 0.01 && !l.frags.is_empty() && !p.spec.floats {
                    out.push(Unit {
                        bottom: y + p.y + p.line_reach(i),
                        notes: Vec::new(),
                        break_after: false,
                        col_break: false,
                        ..unit.clone()
                    });
                    unit.top = text_top;
                    unit.bottom = y + p.y + l.top + l.height;
                }
                out.push(unit);
            }
            for (line, u) in out[start..].iter_mut().enumerate() {
                (u.sub, u.line) = (*sub, line);
                *sub += 1;
            }
        }
        BlockBox::Table(t) if t.floating().is_some() => {
            let Some((float, at)) = t.floating() else { return };
            // One that floats is all on the page with the block it's anchored to.
            let mut notes = Vec::new();
            if let Some(own) = office_engine::pos::blocks_at(body, t.path.container()).and_then(|b| b.get(t.path.block() as usize)) {
                block_notes(std::slice::from_ref(own), FOOTNOTE, ids, &mut notes);
            }
            let bottom = if float.on_page { at } else { t.y + t.height };
            let keep = Keep { with_next: true, ..Keep::default() };
            out.push(Unit {
                block: block_idx,
                sub: *sub,
                notes,
                top: y + at,
                bottom: y + bottom,
                line: 0,
                text: (0, 1),
                keep,
                break_after: false,
                col_break: false,
                row: None,
            });
            *sub += 1;
        }
        BlockBox::Table(t) => {
            // (Notes are looked for by where they are only where a row's are on more than one page.)
            let model = if ids.is_empty() { None } else { table_at(body, &t.path) };
            let first = out.len();
            for ri in 0..t.rows.len() {
                for (k, (top, bottom)) in t.pieces(ri).enumerate() {
                    let mut notes = Vec::new();
                    if let Some(row) = model.filter(|_| k == 0).and_then(|m| m.rows.get(ri)) {
                        row.cells.iter().for_each(|cell| block_notes(&cell.blocks, FOOTNOTE, ids, &mut notes));
                    }
                    out.push(Unit {
                        block: block_idx,
                        sub: *sub,
                        notes,
                        top: y + t.y + top,
                        bottom: y + t.y + bottom,
                        line: 0,
                        text: (0, 1),
                        keep: Keep::default(),
                        break_after: false,
                        col_break: false,
                        row: Some(ri),
                    });
                    *sub += 1;
                }
            }
            if let Some(model) = model {
                place_notes_of(t, model, 0, y + t.y, body, ids, &mut out[first..]);
            }
        }
        BlockBox::Preview { y: top, flow, blocks, .. } => {
            for inner in &flow.blocks {
                push_block_units(inner, block_idx, sub, y + top, blocks, ids, out);
            }
        }
        BlockBox::Empty { .. } => {}
    }
}

/// The table at `path` in a story.
fn table_at<'a>(story: &'a [Block], path: &Path) -> Option<&'a Table> {
    match office_engine::pos::blocks_at(story, path.container())?.get(path.block() as usize)? {
        Block::Table(t) => Some(t),
        _ => None,
    }
}

/// The footnotes referenced in a laid-out block, each with where its line ends.
pub(super) fn notes_in(block: &BlockBox, y: f64, story: &[Block], ids: &HashMap<String, usize>, out: &mut Vec<(f64, usize)>) {
    match block {
        BlockBox::Para(p) => {
            let mut offset = 0;
            for inline in office_engine::pos::para(story, &p.path).map_or(&[][..], |p| &p.content) {
                if let Inline::Raw { xml } = inline {
                    let mut found = Vec::new();
                    note_refs(xml, FOOTNOTE, &mut found);
                    let end = || y + p.y + p.line_extent(p.layout.line_of(offset, false)).1;
                    out.extend(found.iter().filter_map(|r| ids.get(r.as_str())).map(|&n| (end(), n)));
                }
                offset += office_engine::text::inline_len(inline);
            }
        }
        // (From the top of each cell, where its text goes when a page is cut in it.)
        BlockBox::Table(t) => t.cells.iter().enumerate().for_each(|(i, c)| {
            let y = y + t.y + t.text_top(i);
            c.content.blocks.iter().for_each(|b| notes_in(b, y, story, ids, out))
        }),
        BlockBox::Preview { y: top, flow, blocks, .. } => {
            flow.blocks.iter().for_each(|b| notes_in(b, y + top, blocks, ids, out));
        }
        BlockBox::Empty { .. } => {}
    }
}

/// Gives the pieces of the rows of a table from `row` on, `units`, the footnotes referenced in each:
/// those of cells that go on over several of them by the lines they're on. The table is at `y`.
fn place_notes_of(t: &TableBox, model: &Table, row: usize, y: f64, story: &[Block], ids: &HashMap<String, usize>, units: &mut [Unit]) {
    let split = |c: &CellBox| c.row_span > 1 || t.pieces(c.row as usize).nth(1).is_some();
    let mut found = Vec::new();
    for (i, c) in t.cells.iter().enumerate().filter(|(_, c)| (c.row + c.row_span) as usize > row && split(c)) {
        let mut notes = Vec::new();
        block_notes(&model.rows[c.row as usize].cells[c.col as usize].blocks, FOOTNOTE, ids, &mut notes);
        if !notes.is_empty() {
            units.iter_mut().for_each(|u| u.notes.retain(|n| !notes.contains(n)));
            let top = y + t.text_top(i);
            c.content.blocks.iter().for_each(|b| notes_in(b, top, story, ids, &mut found));
        }
    }
    let top = units.first().map_or(0.0, |u| u.top);
    // (Those on the pages before stay there.)
    for (end, n) in found.into_iter().filter(|f| f.0 > top + 0.01) {
        if let Some(u) = units.iter_mut().find(|u| end <= u.bottom + 0.01) {
            u.notes.push(n);
        }
    }
}

fn flow_units(flow: &FlowLayout, y: f64, body: &[Block], ids: &HashMap<String, usize>, out: &mut Vec<Unit>) {
    for (bi, block) in flow.blocks.iter().enumerate() {
        let mut sub = 0;
        push_block_units(block, bi, &mut sub, y, body, ids, out);
    }
}

/// Lazily builds `Unit`s one `BlockBox` at a time starting from `start_block`, so incremental
/// pagination never materializes units for reused prefix or converged suffix blocks.
struct UnitStream {
    units: Vec<Unit>,
    next_block: usize,
    total_blocks: usize,
    /// For a section whose columns have different widths.
    fitting: Option<Fitting>,
    /// How far the blocks from `next_block` on have to move yet, for the rows cut before them.
    moved: f64,
    /// The first unit's place in its block, when the stream starts inside one: what's before stays cut
    /// as it is.
    resume: (usize, usize),
    /// The blocks with cuts from the last time, as they were: put back where the pages come out the same.
    cut_before: Vec<(usize, BlockBox)>,
    /// The first block worth keeping there: those before were edited.
    keep_from: usize,
}

/// Lays each block out across the column it's cut into, as its units are built. One that goes on
/// into a narrower column is laid out across that one in both, from the column it starts in.
#[derive(Default)]
struct Fitting {
    /// The column's width, and the block it starts in.
    width: f64,
    from: usize,
    /// The blocks that go on into a narrower column, in order, with its width.
    narrowed: Vec<(usize, f64)>,
    /// The block that goes on from before the stream, which stays where it was put there: what it
    /// goes around can be in that column.
    kept: Option<usize>,
    /// The next column to start is one to cut again with those.
    again: bool,
    /// The blocks laid out again, as they were: those that turn out to go in the next column are put
    /// back, so an edit can stop where the columns come out as before.
    before: Vec<(usize, BlockBox)>,
}

impl Fitting {
    /// Puts the blocks from `from` on back as they were. (`before` is in their order.)
    fn put_back(&mut self, blocks: &mut [BlockBox], from: usize) {
        while let Some((k, before)) = self.before.pop_if(|b| b.0 >= from) {
            blocks[k] = before;
        }
    }
}

/// Whether row `r` of a table at `y` is where flow y `at` is.
fn holds(t: &TableBox, y: f64, r: usize, at: f64) -> bool {
    t.rows.get(r).is_some_and(|row| (y + row.y - 0.01..=y + row.y + row.height + 0.01).contains(&at))
}

/// The room a row has on a page.
struct RowRoom<'a> {
    /// The page's first unit.
    first: usize,
    /// Where the page's room ends in the flow, above the notes it has.
    bottom: f64,
    /// What the line above the notes takes when there isn't one yet.
    sep: f64,
    /// The notes that take no more room: on the page already, or waiting for the next.
    seen: &'a [usize],
    note_w: f64,
    ids: &'a HashMap<String, usize>,
}

impl UnitStream {
    fn new(resume: (usize, usize), total_blocks: usize, fitted: bool) -> Self {
        let fitting = fitted.then(Fitting::default);
        let next_block = resume.0.min(total_blocks);
        Self { units: Vec::new(), next_block, total_blocks, fitting, moved: 0.0, resume, cut_before: Vec::new(), keep_from: 0 }
    }

    /// Makes block `bi`'s tables whole again, to be cut anew: from where the stream starts, in the
    /// block it starts in.
    fn uncut(&mut self, flow: &mut FlowLayout, bi: usize, body: &[Block]) {
        let block = &mut flow.blocks[bi];
        if !block.is_cut() {
            return;
        }
        if bi >= self.keep_from && !self.cut_before.iter().any(|b| b.0 == bi) {
            self.cut_before.push((bi, block.clone()));
        }
        let mut from = f64::MIN;
        if self.resume.0 == bi && self.resume.1 > 0 {
            let mut units = Vec::new();
            push_block_units(block, bi, &mut 0, 0.0, body, &HashMap::new(), &mut units);
            from = units.get(self.resume.1).map_or(f64::MIN, |u| u.top - block.top_y());
        }
        let was = block.bottom_y();
        block.join(from);
        let by = block.bottom_y() - was;
        self.move_after(flow, by);
    }

    /// Moves what the stream hasn't come to yet, for a table that got taller by `by`. (Columns of
    /// different widths place each block as they come to it.)
    fn move_after(&mut self, flow: &mut FlowLayout, by: f64) {
        if self.fitting.is_none() {
            self.moved += by;
            flow.height += by;
        }
    }

    /// Moves the blocks the stream didn't come to where they go now.
    fn finish(&mut self, flow: &mut FlowLayout) {
        let by = std::mem::take(&mut self.moved);
        if by != 0.0 {
            flow.blocks[self.next_block..].iter_mut().for_each(|b| b.move_by(by));
        }
    }

    /// How much taller the blocks from `from` on get when they're put back as they were cut before.
    fn put_back_by(&self, flow: &FlowLayout, from: usize) -> f64 {
        let was = self.cut_before.iter().filter(|b| b.0 >= from && b.0 < self.next_block);
        let height = |b: &BlockBox| b.bottom_y() - b.top_y();
        was.map(|(i, b)| height(b) - height(&flow.blocks[*i])).sum()
    }

    /// Puts the blocks from `from` on back as they were cut before.
    fn put_back(&mut self, flow: &mut FlowLayout, from: usize) {
        for (i, mut was) in std::mem::take(&mut self.cut_before).into_iter().filter(|b| b.0 >= from) {
            let now = &flow.blocks[i];
            was.move_by(now.top_y() - was.top_y());
            let by = was.bottom_y() - now.bottom_y();
            flow.blocks[i] = was;
            // (Columns of different widths can have gone back to before it.)
            flow.blocks[i + 1..self.next_block.max(i + 1)].iter_mut().for_each(|b| b.move_by(by));
            self.move_after(flow, by);
        }
    }

    /// Whether block `bi` is cut the same way as it was up to the start of its unit `sub`, which is at
    /// `y` in the flow.
    fn same_cuts(&self, flow: &FlowLayout, bi: usize, y: f64) -> bool {
        let Some((_, was)) = self.cut_before.iter().find(|b| b.0 == bi) else { return !flow.blocks[bi].is_cut() };
        let cuts = |b: &BlockBox| {
            let (mut out, top) = (Vec::new(), b.top_y());
            b.clone().each_table(&mut |t, dy, _| {
                out.extend(t.cuts.iter().map(|c| (dy + c.end, dy + c.y)).filter(|c| c.1 <= y - flow.blocks[bi].top_y() + 0.01));
                true
            });
            let _ = top;
            out
        };
        let (a, b) = (cuts(was), cuts(&flow.blocks[bi]));
        a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4)
    }

    /// Changes the table of the row at unit `i` with `change`, given the row and where the table is
    /// in the flow, and brings the units after it up to date, and the notes of all from unit `first` on.
    /// With `new`, the row is one piece more.
    #[allow(clippy::too_many_arguments)]
    fn change_row(
        &mut self,
        view: &mut WordView,
        si: usize,
        (first, i): (usize, usize),
        ids: &HashMap<String, usize>,
        new: bool,
        change: &mut dyn FnMut(&mut TableBox, usize, f64),
    ) {
        let (k, at) = (self.units[i].block, self.units[i].top);
        let Some(r) = self.units[i].row else { return };
        let WordView { sections, doc, .. } = view;
        let body: &[Block] = match &doc.body {
            Body::Flow { blocks } => blocks,
            _ => &[],
        };
        let flow = &mut sections[si].flow;
        let (was, y0) = (flow.blocks[k].bottom_y(), flow.blocks[k].top_y());
        let units = &mut self.units;
        let mut rows = 0;
        flow.blocks[k].each_table(&mut |t, dy, own| {
            let body = own.unwrap_or(body);
            let y = y0 + dy;
            if !holds(t, y, r, at) {
                return true;
            }
            change(t, r, y);
            if new {
                let rest = Unit { sub: units[i].sub + 1, notes: Vec::new(), ..units[i].clone() };
                units.insert(i + 1, rest);
                units[i + 2..].iter_mut().take_while(|u| u.block == k).for_each(|u| u.sub += 1);
            }
            let from = i + usize::from(new);
            // (The pieces before this one are on pages already.)
            let places = t.pieces(r).skip_while(|p| y + p.0 < at - 0.01).chain((r + 1..t.rows.len()).flat_map(|r| t.pieces(r)));
            for (u, (top, bottom)) in units[i..].iter_mut().zip(places) {
                (u.top, u.bottom) = (y + top, y + bottom);
            }
            rows = from + t.rows.len() - r;
            if let Some(model) = if ids.is_empty() { None } else { table_at(body, &t.path) } {
                // (A cell that runs on from a row before can have its note in that one, on this page.)
                let first = units[first..i].iter().rposition(|u| u.block != k || u.top < y - 0.01).map_or(first, |n| first + n + 1);
                place_notes_of(t, model, units[first].row.unwrap_or(r), y, body, ids, &mut units[first..rows]);
            }
            false
        });
        let by = flow.blocks[k].bottom_y() - was;
        flow.blocks[k + 1..self.next_block].iter_mut().for_each(|b| b.move_by(by));
        for u in &mut self.units[rows..] {
            u.top += by;
            u.bottom += by;
        }
        self.move_after(flow, by);
    }

    /// Cuts the row at unit `i` so that what's left of it at `i` fits, when the row allows it: above
    /// `room.bottom`, with room for the notes in it. With `force`, whatever fits or not.
    fn split(&mut self, view: &mut WordView, host: &mut dyn Measurer, si: usize, i: usize, room: &RowRoom, force: bool) -> bool {
        let unit = self.units[i].clone();
        let Some(r) = unit.row else { return false };
        let ids = room.ids;
        // The notes in the row by where their lines end, which don't go on the page yet.
        let mut notes: Vec<(f64, usize, f64, f64)> = Vec::new();
        let (mut cut, mut forced) = (None, false);
        for look in [true, false] {
            let mut done = false;
            let WordView { sections, doc, .. } = &mut *view;
            let body: &[Block] = match &doc.body {
                Body::Flow { blocks } => blocks,
                _ => &[],
            };
            let block = &mut sections[si].flow.blocks[unit.block];
            let y0 = block.top_y();
            block.each_table(&mut |t, dy, own| {
                let y = y0 + dy;
                if !holds(t, y, r, unit.top) {
                    return true;
                }
                if look {
                    if unit.notes.iter().any(|n| !room.seen.contains(n)) {
                        let mut found = Vec::new();
                        for (i, c) in t.cells.iter().enumerate() {
                            if (c.row..c.row + c.row_span).contains(&(r as u32)) {
                                let top = y + t.text_top(i);
                                c.content.blocks.iter().for_each(|b| notes_in(b, top, own.unwrap_or(body), ids, &mut found));
                            }
                        }
                        found.retain(|f| unit.notes.contains(&f.1) && !room.seen.contains(&f.1));
                        notes.extend(found.into_iter().map(|(end, n)| (end, n, 0.0, 0.0)));
                    }
                    done = !force && !t.splits(r);
                    return false;
                }
                let from = unit.top - y;
                // With the notes of as many of its lines as leave room for more of the row.
                let mut best: Option<f64> = None;
                for n in (0..=notes.len()).rev() {
                    let mut need = if n > 0 { room.sep } else { 0.0 };
                    need +=
                        notes[..n].iter().take(n.saturating_sub(1)).map(|n| n.2).sum::<f64>() + if n > 0 { notes[n - 1].3 } else { 0.0 };
                    let below = notes.get(n).map_or(f64::MAX, |next| next.0 - 0.02);
                    let limit = (room.bottom - need).min(below) - y;
                    if best.is_none_or(|b| limit > b) {
                        best = best.into_iter().chain(t.fit_row(r, from, limit)).reduce(f64::max);
                    }
                }
                let least = || force.then(|| t.force_row(r, from, room.bottom - y));
                let Some((end, more)) = best.map(|end| (end, false)).or_else(least) else { return false };
                (cut, forced) = (Some(end), more);
                cut = cut.filter(|end| *end < t.rows[r].y + t.rows[r].height - 0.01);
                false
            });
            if done {
                return false;
            }
            if look {
                notes.sort_by(|a, b| a.0.total_cmp(&b.0));
                for n in &mut notes {
                    if let Some(c) = view.note_cached(host, n.1, room.note_w) {
                        (n.2, n.3) = (c.flow.height, c.lines.first().map_or(0.0, |l| l.1));
                    }
                }
            }
        }
        let Some(end) = cut else { return false };
        self.change_row(view, si, (room.first, i), ids, true, &mut |t, r, y| t.cut_row(r, unit.top - y, end, end, forced));
        true
    }

    /// Moves what the cells that run on into the row at unit `i` have left to the page it starts, when
    /// the page before started with unit `first`.
    fn cut_above(&mut self, view: &mut WordView, si: usize, first: usize, i: usize, ids: &HashMap<String, usize>) {
        let top = self.units[first].top;
        if let Some(at) = self.units.get(i).filter(|u| u.row.is_some()).map(|u| u.top) {
            self.change_row(view, si, (first, i), ids, false, &mut |t, r, y| {
                // (A row that's cut there is dealt with.)
                if at <= y + t.rows[r].y + 0.01 {
                    t.cut_above(r, top - y);
                }
            });
        }
    }

    /// Starts a column this wide at unit `first`. When the block it goes on with is wider, drops
    /// that block's units and answers true: it's to be cut again from the column it starts in,
    /// laid out across this one.
    fn start_column(&mut self, view: &mut WordView, si: usize, first: usize, width: f64) -> bool {
        let Some(f) = &mut self.fitting else { return false };
        let blocks = &mut view.sections[si].flow.blocks;
        let (block, goes_on) = self.units.get(first).map_or((self.next_block, false), |u| (u.block, u.sub > 0));
        let too_wide = goes_on && blocks[block].across().is_some_and(|w| w > width + 0.01);
        let from = block + usize::from(goes_on && !too_wide);
        f.put_back(blocks, from);
        if !goes_on {
            // (The columns a block goes on through can all be cut again.)
            f.before.clear();
        }
        self.units.truncate(self.units.partition_point(|u| u.block < from));
        self.next_block = from;
        (f.width, f.from) = (width, block);
        if !std::mem::replace(&mut f.again, too_wide) {
            // (One that starts further on after all is as wide as the column it starts in.)
            f.narrowed.truncate(f.narrowed.partition_point(|n| n.0 < from));
        }
        if too_wide {
            f.narrowed.push((block, width));
        }
        too_wide
    }

    /// Lays block `k` out across the column, or the narrower one it goes on into.
    fn fit(&mut self, view: &mut WordView, host: &mut dyn Measurer, si: usize, k: usize) {
        let Some(f) = &mut self.fitting else { return };
        let width = f.narrowed.binary_search_by_key(&k, |n| n.0).map_or(f.width, |i| f.narrowed[i].1);
        if view.sections[si].flow.blocks[k].across().is_none_or(|w| (w - width).abs() > 0.01) {
            f.before.push((k, view.lay_across(host, si, k, width)));
        }
    }

    fn ensure(&mut self, idx: usize, view: &mut WordView, host: &mut dyn Measurer, si: usize, footnotes: &HashMap<String, usize>) -> bool {
        while self.units.len() <= idx && self.next_block < self.total_blocks {
            let bi = self.next_block;
            if self.moved != 0.0 {
                view.sections[si].flow.blocks[bi].move_by(self.moved);
            }
            if self.fitting.is_some() {
                self.fit(view, host, si, bi);
                // (A drop cap's place is the top of the paragraph it's beside.)
                let cap = matches!(&view.sections[si].flow.blocks[bi], BlockBox::Para(p) if p.spec.floats);
                let last = if cap { (bi + 1).min(self.total_blocks - 1) } else { bi };
                if last > bi {
                    self.fit(view, host, si, last);
                }
                let (from, kept) = self.fitting.as_ref().map_or((bi, None), |f| (f.from, f.kept));
                for k in (bi..=last).filter(|k| kept != Some(*k)) {
                    view.stack_block(host, si, from, k);
                }
            }
            let body: &[Block] = match &view.doc.body {
                Body::Flow { blocks } => blocks,
                _ => &[],
            };
            self.next_block += 1;
            self.uncut(&mut view.sections[si].flow, bi, body);
            let blocks = &view.sections[si].flow.blocks;
            let mut sub = 0;
            let from = self.units.len();
            push_block_units(&blocks[bi], bi, &mut sub, 0.0, body, footnotes, &mut self.units);
            // A table or a content control moved down past what floats starts where it would have without.
            if !view.sections[si].flow.floats.is_empty() {
                if let (Some(y), Some(u)) = (blocks[bi].from(), self.units.get_mut(from)) {
                    u.top = u.top.min(y);
                }
            }
        }
        idx < self.units.len()
    }
}

/// Top and bottom y-offsets of each line or table row inside a laid-out note flow.
pub(super) fn note_flow_lines(flow: &FlowLayout) -> Vec<(f64, f64)> {
    let mut units = Vec::new();
    flow_units(flow, 0.0, &[], &HashMap::new(), &mut units);
    units.into_iter().map(|u| (u.top, u.bottom)).collect()
}

/// The stretches of `pending` (notes, each from where it continues) that fit in `room`, in
/// order; the rest stays in `pending`. With `force`, the first is placed whole
/// even when not even its first line fits, so a page always takes something.
fn place_notes(
    view: &mut WordView,
    host: &mut dyn Measurer,
    w: f64,
    pending: &mut Vec<(usize, f64)>,
    mut room: f64,
    force: bool,
) -> Vec<NoteSlice> {
    let mut out = Vec::new();
    let queue = std::mem::take(pending);
    for (k, &(note, from)) in queue.iter().enumerate() {
        let Some(size) = view.note_cached(host, note, w) else {
            out.push(NoteSlice { note, top: from, bottom: from });
            continue;
        };
        let height = size.flow.height;
        let cut = match size.cut(from, room.max(0.0)) {
            Some(cut) if cut > from + 1e-6 || cut >= height - 0.01 => cut,
            // A page that must take something takes the rest of the note, so pagination
            // always gets further.
            _ if force && k == 0 => height,
            _ => {
                pending.extend_from_slice(&queue[k..]);
                return out;
            }
        };
        out.push(NoteSlice { note, top: from, bottom: cut });
        room -= cut - from;
        if cut < height - 0.01 {
            pending.push((note, cut));
            pending.extend_from_slice(&queue[k + 1..]);
            return out;
        }
    }
    out
}

/// The notes referenced in these, once each.
fn notes_of(units: &[Unit]) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::new();
    for &n in units.iter().flat_map(|u| &u.notes) {
        if !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

/// The least room a page starting with `unit` has to have for it: for a row that's cut, not all of it.
fn least_height(view: &mut WordView, si: usize, unit: &Unit) -> f64 {
    let mut least = unit.bottom - unit.top;
    if let Some(r) = unit.row {
        let block = &mut view.sections[si].flow.blocks[unit.block];
        let y0 = block.top_y();
        block.each_table(&mut |t, dy, _| {
            let y = y0 + dy;
            if !holds(t, y, r, unit.top) {
                return true;
            }
            if t.splits(r) {
                least = least.min(y + t.least(r, unit.top - y) - unit.top);
            }
            false
        });
    }
    least
}

/// How far down these go.
fn lowest(units: &[Unit]) -> f64 {
    units.iter().map(|u| u.bottom).fold(f64::MIN, f64::max)
}

fn slices_height(slices: &[NoteSlice]) -> f64 {
    slices.iter().map(|s| s.bottom - s.top).sum()
}

fn carry_eq(a: &[(usize, f64)], b: &[(usize, f64)]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|((na, fa), (nb, fb))| na == nb && (fa - fb).abs() < 1e-6)
}

/// Where to start a new page, wanting to start it at unit `i` with the page starting at unit
/// `first`: moved back to keep lines and headings together, never back to `first` itself.
fn adjust(units: &[Unit], i: usize, first: usize) -> usize {
    match keep_back(units, i, first) {
        cut if cut <= first => i,
        cut => cut,
    }
}

/// As [`adjust`], but it can be `first` or before it, when everything from there on belongs
/// together.
fn keep_back(units: &[Unit], i: usize, first: usize) -> usize {
    let mut cut = i;
    let u = &units[cut];
    let (line, lines) = u.text;
    if u.keep.together && u.line > 0 {
        cut -= u.line;
    } else {
        // Back over the units of its paragraph from text line `to` on.
        let back = |mut cut: usize, to: usize| {
            while units[cut].line > 0 && units[cut - 1].text.0 >= to {
                cut -= 1;
            }
            cut
        };
        // A line's floats stay with it.
        cut = back(cut, line);
        if u.keep.widows && lines >= 2 {
            if line == 1 {
                // An orphan: the paragraph's first line alone at the bottom of the page.
                cut = back(cut, 0);
            } else if line + 1 == lines && lines >= 3 {
                // A widow: its last line alone at the top of the next.
                cut = back(cut, line - 1);
            }
        }
    }
    // Headings stay with the paragraph after them.
    let mut guard = 0;
    while cut > first && units[cut].line == 0 && guard < 16 {
        let prev = &units[cut - 1];
        if !prev.keep.with_next {
            break;
        }
        cut -= prev.line + 1;
        guard += 1;
    }
    cut
}

/// The rows a page starting with `first` repeats above it, as (flow y, height): the header rows of
/// the table it's in, when the page starts below them and has room for them, the row, or as much of it
/// as goes on a page at the least, and the first line of the first footnote in that.
fn repeated_rows(
    view: &mut WordView,
    host: &mut dyn Measurer,
    si: usize,
    first: &Unit,
    avail: f64,
    (ids, width): (&HashMap<String, usize>, f64),
) -> Option<(f64, f64)> {
    let WordView { sections, doc, .. } = &*view;
    let BlockBox::Table(t) = sections[si].flow.blocks.get(first.block)? else { return None };
    let headers = t.rows.iter().take_while(|r| r.header).count();
    let row = first.row?;
    if headers == 0 || t.anchor.is_some() || row < headers {
        return None;
    }
    let (y, height) = (t.y, t.rows[..headers].iter().map(|r| r.height).sum::<f64>());
    let least = (t.splits(row) || height + first.bottom - first.top > avail + 0.01).then(|| t.y + t.least(row, first.top - t.y));
    let mut lines = Vec::new();
    if least.is_some() && !first.notes.is_empty() {
        notes_in(&sections[si].flow.blocks[first.block], 0.0, doc_blocks(doc), ids, &mut lines);
    }
    // With all of the row, or else with the least of it.
    let mut fits = |view: &mut WordView, end: f64, note: Option<usize>| {
        let height_of = |n: usize| view.note_cached(host, n, width).and_then(|c| c.lines.first().map(|l| NOTE_SEPARATOR + l.1));
        height + end - first.top + note.and_then(height_of).unwrap_or(0.0) <= avail + 0.01
    };
    let whole = fits(view, first.bottom, first.notes.first().copied());
    let fits = whole || {
        let in_it = |end: f64| lines.iter().find(|f| f.0 > first.top + 0.01 && f.0 <= end + 0.01).map(|f| f.1);
        least.is_some_and(|end| fits(view, end, in_it(end)))
    };
    (height > 0.0 && fits).then_some((y, height))
}

fn doc_blocks(doc: &Document) -> &[Block] {
    match &doc.body {
        Body::Flow { blocks } => blocks,
        _ => &[],
    }
}

/// Whether section `si`'s columns end level on its last page: when the section after it goes on
/// under it (a continuous break), as in Word. The document's last section's columns don't.
fn balances(view: &WordView, si: usize) -> bool {
    let (Some(this), Some(next)) = (view.sections.get(si), view.sections.get(si + 1)) else { return false };
    let paper = |s: &Section| (s.page_width, s.page_height);
    this.section.column_boxes().len() > 1 && next.section.start == "continuous" && paper(&next.section) == paper(&this.section)
}

/// Makes one column of a section on a page, as `make_page` in [`paginate_sections`] does: from
/// flow y to flow y, in a slot, with these lines and rows.
type MakeColumn<'a> =
    dyn FnMut(&mut WordView, &mut dyn Measurer, f64, f64, Slot, &[Unit], Option<(f64, f64)>, Vec<NoteSlice>, &mut Vec<Page>) + 'a;

/// Spreads the lines on section `si`'s last page, after its last column break, over the columns left as evenly as they go, keeping
/// lines together as pagination does: the shortest height they all fit in. Answers where the next
/// column goes, when it changed them. Each column keeps its footnotes whole at its bottom; a page
/// with notes going on from the page before, endnotes or repeated table rows is left as it is.
#[allow(clippy::too_many_arguments)]
fn balance_last_page(
    view: &mut WordView,
    host: &mut dyn Measurer,
    si: usize,
    sec_start: usize,
    columns: &[(f64, f64)],
    (ids, note_w): (&HashMap<String, usize>, f64),
    pages: &mut Vec<Page>,
    checkpoints: &mut Vec<PageCheckpoint>,
    make: &mut MakeColumn,
) -> Option<Slot> {
    // What comes before a column break stays where it is.
    let k0 = (sec_start..pages.len()).rev().find(|&k| pages[k].column == 0 || checkpoints[k - 1].ended_with_break_after)?;
    let on_page = &pages[k0..];
    let plain = |p: &Page| p.footnotes.iter().all(|n| n.top <= 0.0) && p.endnotes.is_empty() && p.repeat.is_none();
    if !on_page.iter().all(plain) || !checkpoints[k0..].iter().all(|c| c.is_body_page && c.carry_in.is_empty() && c.carry_out.is_empty()) {
        return None;
    }
    let (slot, start_block, start_sub) = (checkpoints[k0].slot, checkpoints[k0].start_block, checkpoints[k0].start_sub);
    let room = on_page.iter().map(|p| p.notes_bottom - p.body_y).fold(0.0, f64::max);
    let (total, ncols) = (view.sections[si].flow.blocks.len(), columns.len());
    let fitted = super::uneven(&view.sections[si].section);
    let mut stream = UnitStream::new((start_block, start_sub), total, fitted);
    // The blocks as they are, for when it can't be done, and the one that goes on from the page
    // before, whose width is set.
    let before = if fitted { view.sections[si].flow.blocks[start_block..].to_vec() } else { Vec::new() };
    let set = before.first().filter(|_| start_sub > 0).and_then(BlockBox::across);
    if let Some(f) = &mut stream.fitting {
        f.kept = set.map(|_| start_block);
    }
    let start = |stream: &mut UnitStream| {
        if let Some(f) = &mut stream.fitting {
            f.narrowed = set.map(|w| (start_block, w)).into_iter().collect();
            f.again = true;
        }
    };
    start(&mut stream);
    stream.start_column(view, si, 0, columns[slot.0].1);
    stream.ensure(usize::MAX - 1, view, host, si, ids);
    // All of the first paragraph, for keeping its lines together, though it can start before the page.
    let begin = start_sub;
    let mut heights: HashMap<usize, f64> = HashMap::new();
    for &n in stream.units.iter().skip(begin).flat_map(|u| &u.notes) {
        let h = view.note_cached(host, n, note_w).map_or(0.0, |c| c.flow.height);
        heights.insert(n, h);
    }
    // The notes of these lines, once each, and the room they take.
    let notes_of = |units: &[Unit]| -> (Vec<usize>, f64) {
        let mut found: Vec<usize> = Vec::new();
        for &n in units.iter().flat_map(|u| &u.notes) {
            if !found.contains(&n) {
                found.push(n);
            }
        }
        let h = if found.is_empty() { 0.0 } else { NOTE_SEPARATOR + found.iter().map(|n| heights[n]).sum::<f64>() };
        (found, h)
    };
    // The height of the header rows a column starting with this line or row repeats above it.
    let repeated = |view: &mut WordView, host: &mut dyn Measurer, first: &Unit| {
        repeated_rows(view, host, si, first, room, (ids, note_w)).map_or(0.0, |(_, height)| height)
    };
    // Starts over, with the rows cut at another height whole.
    let again = |view: &mut WordView, stream: &mut UnitStream| {
        let flow = &mut view.sections[si].flow;
        stream.finish(flow);
        if flow.blocks[start_block..].iter().any(BlockBox::is_cut) {
            let (fitting, before) = (stream.fitting.take(), std::mem::take(&mut stream.cut_before));
            *stream = UnitStream { fitting, cut_before: before, ..UnitStream::new((start_block, start_sub), total, false) };
        }
    };
    // Where each column starts, at height `h`, if the lines go in the columns there are.
    let cut_at = |view: &mut WordView, host: &mut dyn Measurer, stream: &mut UnitStream, h: f64| -> Option<Vec<usize>> {
        again(view, stream);
        start(stream);
        let mut starts = vec![begin];
        while let Some(&first) = starts.last() {
            let (_, width) = *columns.get(slot.0 + starts.len() - 1)?;
            if stream.start_column(view, si, first, width) {
                // Back to the column where the block that's too wide starts.
                starts.retain(|&s| s <= stream.units.len());
                continue;
            }
            stream.ensure(first, view, host, si, ids);
            let repeat = stream.units.get(first).map_or(0.0, |u| repeated(view, host, u));
            let top = stream.units.get(first)?.top;
            let mut i = first;
            while stream.ensure(i, view, host, si, ids) && repeat + stream.units[i].bottom - top <= h + 0.01 {
                i += 1;
            }
            if i >= stream.units.len() {
                return Some(starts);
            }
            let room = RowRoom { first, bottom: top + h - repeat, sep: 0.0, seen: &stream.units[i].notes.clone(), note_w, ids };
            if stream.units[i].row.is_some() && stream.split(view, host, si, i, &room, false) {
                i += 1;
            } else if i == first {
                // (Each line fits, but a row that can't be cut to.)
                return None;
            }
            let cut = adjust(&stream.units, i, first);
            stream.cut_above(view, si, first, cut, ids);
            starts.push(cut);
        }
        None
    };
    // Where each column starts, at height `h`, if they all fit with their notes.
    let fits = |view: &mut WordView, host: &mut dyn Measurer, stream: &mut UnitStream, h: f64| -> Option<Vec<usize>> {
        let starts = cut_at(view, host, stream, h)?;
        let fit = |c: usize| {
            let on = &stream.units[starts[c]..starts.get(c + 1).copied().unwrap_or(stream.units.len())];
            repeated(view, host, &on[0]) + lowest(on) - on[0].top + notes_of(on).1 <= room + 0.01
        };
        (0..starts.len()).all(fit).then_some(starts)
    };
    // From the tallest line to the longest column as paginated, which fits.
    let tallest = stream.units.iter().skip(begin).map(|u| least_height(view, si, u)).fold(0.0, f64::max);
    let longest = on_page.iter().map(|p| p.content_bottom - p.top).fold(0.0, f64::max);
    let mut level = |view: &mut WordView| -> Option<Vec<usize>> {
        if begin >= stream.units.len() {
            return None;
        }
        let (mut lo, mut hi) = (tallest, longest.max(tallest));
        fits(view, host, &mut stream, hi)?;
        if fits(view, host, &mut stream, lo).is_some() {
            hi = lo;
        }
        while hi - lo > 0.5 {
            let mid = (lo + hi) / 2.0;
            if fits(view, host, &mut stream, mid).is_some() {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        fits(view, host, &mut stream, hi)
    };
    let starts = level(view);
    if fitted {
        if starts.is_none() {
            view.sections[si].flow.blocks.splice(start_block.., before);
        }
        view.stack(si);
    } else if starts.is_none() {
        // The rows are cut as they were.
        again(view, &mut stream);
        stream.ensure(usize::MAX - 1, view, host, si, ids);
        stream.put_back(&mut view.sections[si].flow, start_block);
    }
    stream.finish(&mut view.sections[si].flow);
    let (starts, units) = (starts?, stream.units);
    let flow_height = view.sections[si].flow.height;
    pages.truncate(k0);
    checkpoints.truncate(k0);
    let mut next = slot;
    for (c, &a) in starts.iter().enumerate() {
        let end = starts.get(c + 1).copied();
        let on = &units[a..end.unwrap_or(units.len())];
        let at = (slot.0 + c, slot.1);
        let (top, bottom) = (units[a].top, end.map_or(flow_height.max(units[a].top), |b| units[b].top));
        let start_block_y = view.sections[si].flow.blocks[units[a].block].top_y();
        let notes = notes_of(on).0;
        let notes = notes.into_iter().map(|n| NoteSlice { note: n, top: 0.0, bottom: heights[&n] }).collect();
        let repeat = repeated_rows(view, host, si, &units[a], room, (ids, note_w));
        make(view, host, top, bottom, at, on, repeat, notes, pages);
        next = next_slot(at, ncols, false);
        checkpoints.push(PageCheckpoint {
            start_block: units[a].block,
            start_sub: units[a].sub,
            max_block_read: total.saturating_sub(1),
            next_block: end.map_or(total, |b| units[b].block),
            next_sub: end.map_or(0, |b| units[b].sub),
            ended_with_break_after: on.last().is_some_and(|u| u.break_after),
            start_block_y,
            carry_in: Vec::new(),
            carry_out: Vec::new(),
            is_body_page: true,
            is_endnote_page: false,
            slot: at,
            next,
        });
    }
    Some(next)
}

/// Header and footer story indexes for each kind a section has: (`default`, `first`, `even`).
fn section_stories(doc: &Document, section: &Section, kind: StoryKind) -> Vec<(String, usize)> {
    let Some(w) = word(doc) else { return Vec::new() };
    let Some(pkg) = &doc.package else { return Vec::new() };
    let Ok(main) = pkg.main_part() else { return Vec::new() };
    let Ok(rels) = pkg.rels(&main) else { return Vec::new() };
    let refs = if kind == StoryKind::Header { &section.headers } else { &section.footers };
    refs.iter()
        .filter_map(|(ty, rid)| {
            let rel = rels.get(rid)?;
            let part = pkg.target(&main, rel)?;
            let i = w.headers.iter().position(|s| s.part == part && s.kind == kind)?;
            Some((ty.clone(), i))
        })
        .collect()
}

fn block_may_have_raw(block: &Block) -> bool {
    match block {
        Block::Paragraph(p) => p.content.iter().any(|i| matches!(i, Inline::Raw { .. })),
        Block::Table(_) | Block::Raw { .. } => true,
    }
}

/// Whether a note reference of either kind sits in `el` or below it.
fn has_note_ref(el: &Element) -> bool {
    el.is(ns::W, FOOTNOTE) || el.is(ns::W, "endnoteReference") || el.elements().any(has_note_ref)
}

/// Whether a block references a footnote or an endnote, at any depth.
pub(super) fn block_has_note_ref(block: &Block) -> bool {
    match block {
        Block::Paragraph(p) => p.content.iter().any(|i| matches!(i, Inline::Raw { xml } if has_note_ref(xml))),
        Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).flat_map(|c| &c.blocks).any(block_has_note_ref),
        Block::Raw { xml, .. } => has_note_ref(xml),
    }
}

/// Updates `cache.block_endnote_refs` for a body edit to blocks `span` (as for
/// [`collect_endnotes`]) when the pages were kept and pagination didn't run.
pub(super) fn refresh_endnote_refs(doc: &Document, cache: &mut PaginationCache, span: (u32, u32, i64)) {
    if cache.endnote_refs_valid {
        let old = std::mem::take(&mut cache.block_endnote_refs);
        cache.block_endnote_refs = endnote_block_refs(doc, old, true, Some(span), true);
    }
}

/// Computes the ordered unique list of referenced endnotes in the body, updating
/// `block_endnote_refs` incrementally over `body_dirty_span` when `can_reuse` holds.
fn collect_endnotes(
    doc: &Document,
    old_refs: Vec<(u32, Vec<usize>)>,
    old_valid: bool,
    body_dirty_span: Option<(u32, u32, i64)>,
    can_reuse: bool,
) -> (Vec<usize>, Vec<(u32, Vec<usize>)>) {
    let block_refs = endnote_block_refs(doc, old_refs, old_valid, body_dirty_span, can_reuse);
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (_, refs) in &block_refs {
        for &n in refs {
            if seen.insert(n) {
                out.push(n);
            }
        }
    }
    (out, block_refs)
}

/// The sparse sorted `(top_level_block_idx, endnote_indices)` list for the body, updated over
/// `body_dirty_span` from `old_refs` when `can_reuse` and `old_valid` hold, else rebuilt.
fn endnote_block_refs(
    doc: &Document,
    old_refs: Vec<(u32, Vec<usize>)>,
    old_valid: bool,
    body_dirty_span: Option<(u32, u32, i64)>,
    can_reuse: bool,
) -> Vec<(u32, Vec<usize>)> {
    let has_endnote_defs = word(doc).is_some_and(|w| w.notes.iter().any(|n| n.kind == NoteKind::Endnote));
    if !has_endnote_defs {
        return Vec::new();
    }
    let body: &[Block] = match &doc.body {
        Body::Flow { blocks } => blocks,
        _ => &[],
    };
    let build_ids = || -> HashMap<String, usize> {
        word(doc)
            .map(|w| w.notes.iter().enumerate().filter(|(_, n)| n.kind == NoteKind::Endnote).map(|(i, n)| (n.id.clone(), i)).collect())
            .unwrap_or_default()
    };

    if can_reuse && old_valid {
        if let Some((d_first, d_end, d_delta)) = body_dirty_span {
            let old_end = (d_end as i64 - d_delta).max(0) as u32;
            let lo = (d_first as usize).min(body.len());
            let hi = (d_end as usize).min(body.len());
            let mut dirty_entries: Vec<(u32, Vec<usize>)> = Vec::new();
            if lo < hi && body[lo..hi].iter().any(block_may_have_raw) {
                let ids = build_ids();
                for (offset, b) in body[lo..hi].iter().enumerate() {
                    let mut refs = Vec::new();
                    block_notes(std::slice::from_ref(b), "endnoteReference", &ids, &mut refs);
                    if !refs.is_empty() {
                        dirty_entries.push(((lo + offset) as u32, refs));
                    }
                }
            }
            let mut next = Vec::with_capacity(old_refs.len() + dirty_entries.len());
            let mut inserted = false;
            for (bi, refs) in old_refs {
                if bi < d_first {
                    next.push((bi, refs));
                } else if bi >= old_end {
                    if !inserted {
                        next.extend(std::mem::take(&mut dirty_entries));
                        inserted = true;
                    }
                    if let Ok(shifted) = u32::try_from(bi as i64 + d_delta) {
                        next.push((shifted, refs));
                    }
                }
            }
            if !inserted {
                next.extend(dirty_entries);
            }
            next
        } else {
            let ids = build_ids();
            let mut next = Vec::new();
            for (bi, b) in body.iter().enumerate() {
                if !block_may_have_raw(b) {
                    continue;
                }
                let mut refs = Vec::new();
                block_notes(std::slice::from_ref(b), "endnoteReference", &ids, &mut refs);
                if !refs.is_empty() {
                    next.push((bi as u32, refs));
                }
            }
            next
        }
    } else {
        let ids = build_ids();
        let mut next = Vec::new();
        for (bi, b) in body.iter().enumerate() {
            if !block_may_have_raw(b) {
                continue;
            }
            let mut refs = Vec::new();
            block_notes(std::slice::from_ref(b), "endnoteReference", &ids, &mut refs);
            if !refs.is_empty() {
                next.push((bi as u32, refs));
            }
        }
        next
    }
}

fn non_body_checkpoint(
    total_blocks: usize,
    carry_in: Vec<(usize, f64)>,
    carry_out: Vec<(usize, f64)>,
    slot: Slot,
    next: Slot,
) -> PageCheckpoint {
    PageCheckpoint {
        start_block: usize::MAX,
        start_sub: 0,
        max_block_read: total_blocks.saturating_sub(1),
        next_block: total_blocks,
        next_sub: 0,
        ended_with_break_after: false,
        start_block_y: 0.0,
        carry_in,
        carry_out,
        is_body_page: false,
        is_endnote_page: false,
        slot,
        next,
    }
}

fn endnote_checkpoint(total_blocks: usize, slot: Slot, next: Slot) -> PageCheckpoint {
    PageCheckpoint { is_endnote_page: true, ..non_body_checkpoint(total_blocks, Vec::new(), Vec::new(), slot, next) }
}

/// Full pagination without reusing previous pages or cached story flows (used on initial layout,
/// structural changes, and equivalence verification tests).
#[cfg(test)]
pub(super) fn paginate_full(view: &mut WordView, host: &mut dyn Measurer) -> (Vec<Page>, PaginationCache) {
    let saved_story_cache = std::mem::take(&mut view.story_cache);
    let result = paginate_incremental(view, host, None, None);
    view.story_cache = saved_story_cache;
    result
}

/// Paginates all sections (see [`paginate_sections`]) and puts the ones that share a page on it.
pub(super) fn paginate_incremental(
    view: &mut WordView,
    host: &mut dyn Measurer,
    dirty_hint: Option<&[SectionDirty]>,
    body_dirty_span: Option<(u32, u32, i64)>,
) -> (Vec<Page>, PaginationCache) {
    if dirty_hint.is_some() {
        if let Some(split) = view.pagination_cache.split_pages.take() {
            view.pages = split;
        }
    }
    let (pages, mut cache) = paginate_sections(view, host, dirty_hint, body_dirty_span);
    if !pages.iter().any(|p| p.joins) {
        return (pages, cache);
    }
    let joined = join_pages(&pages);
    cache.split_pages = Some(pages);
    (joined, cache)
}

/// Paginates all sections, reusing unchanged prefix/suffix pages and endnote slices when
/// `dirty_hint` is provided. Each page shows one section: one that goes on under the section before
/// it starts with a page of its own that `joins` the last one.
fn paginate_sections(
    view: &mut WordView,
    host: &mut dyn Measurer,
    dirty_hint: Option<&[SectionDirty]>,
    body_dirty_span: Option<(u32, u32, i64)>,
) -> (Vec<Page>, PaginationCache) {
    let footnotes: HashMap<String, usize> = word(&view.doc)
        .map(|w| w.notes.iter().enumerate().filter(|(_, n)| n.kind == NoteKind::Footnote).map(|(i, n)| (n.id.clone(), i)).collect())
        .unwrap_or_default();

    let can_reuse = dirty_hint.is_some()
        && view.pagination_cache.section_page_counts.len() == view.sections.len()
        && view.pagination_cache.pages.len() == view.pages.len();

    let old_pages = if can_reuse { std::mem::take(&mut view.pages) } else { Vec::new() };
    let mut old_cache = if can_reuse { std::mem::take(&mut view.pagination_cache) } else { PaginationCache::default() };
    let old_refs = std::mem::take(&mut old_cache.block_endnote_refs);
    let (endnotes, block_endnote_refs) = collect_endnotes(&view.doc, old_refs, old_cache.endnote_refs_valid, body_dirty_span, can_reuse);

    let mut pages: Vec<Page> = Vec::with_capacity(old_pages.len().max(1));
    let mut checkpoints: Vec<PageCheckpoint> = Vec::with_capacity(old_pages.len().max(1));
    let mut section_page_counts: Vec<usize> = Vec::with_capacity(view.sections.len());
    let mut joins: Vec<Option<Join>> = Vec::with_capacity(view.sections.len());
    let mut inherited: [Vec<(String, usize)>; 2] = [Vec::new(), Vec::new()];
    let mut old_sec_offset = 0usize;
    let mut next_cached_endnotes: Option<CachedEndnotes> = None;
    #[cfg(test)]
    let mut endnote_slice_reuses = old_cache.endnote_slice_reuses;
    #[cfg(test)]
    let mut endnote_slice_rebuilds = old_cache.endnote_slice_rebuilds;

    let num_sections = view.sections.len();
    for si in 0..num_sections {
        let is_last_section = si + 1 == num_sections;
        let old_sec_count = old_cache.section_page_counts.get(si).copied().unwrap_or(0);
        let old_sec_pages = if can_reuse { &old_pages[old_sec_offset..old_sec_offset + old_sec_count] } else { &[] };
        let old_sec_cps = if can_reuse { &old_cache.pages[old_sec_offset..old_sec_offset + old_sec_count] } else { &[] };
        old_sec_offset += old_sec_count;

        let section = view.sections[si].section.clone();
        let (w, h) = (emu_px(section.page_width), emu_px(section.page_height));
        let text_w = emu_px(section.text_width()).max(24.0);
        // Its columns of text: each one's left edge and width. Notes go across the narrowest.
        let columns: Vec<(f64, f64)> = section.column_boxes().into_iter().map(|(x, w)| (emu_px(x), emu_px(w).max(24.0))).collect();
        let ncols = columns.len();
        let note_w = if ncols == 1 { text_w } else { columns.iter().map(|c| c.1).fold(f64::INFINITY, f64::min) };
        // A section without its own headers uses the previous section's (Word's "link to previous").
        let mut stories =
            [section_stories(&view.doc, &section, StoryKind::Header), section_stories(&view.doc, &section, StoryKind::Footer)];
        for k in 0..2 {
            for (ty, i) in inherited[k].clone() {
                if !stories[k].iter().any(|(t, _)| *t == ty) {
                    stories[k].push((ty, i));
                }
            }
            inherited[k] = stories[k].clone();
        }
        // Files keep even pages' headers and footers when the document stops using them.
        let has_even_hf = view.extras.even_headers;

        let endnotes_same_as_old = !is_last_section
            || match (&old_cache.endnotes, endnotes.is_empty()) {
                (None, true) => true,
                (Some(ce), false) => ce.order == endnotes && ce.text_w_bits == note_w.to_bits(),
                _ => false,
            };

        let join = join_of(view, si, &pages);
        let old_join = old_cache.joins.get(si).copied().flatten();
        let same_join = Join::same(join, old_join);
        joins.push(join);
        // The room it starts in, unless it turns out not to fit there.
        let under = std::cell::Cell::new(join);
        let shown = |pages: &[Page], joins: bool| next_shown(pages, si, section.page_start, joins);
        let start_parity_ok = old_sec_pages.first().is_some_and(|p| !has_even_hf || (shown(&pages, p.joins) ^ p.shown).is_multiple_of(2));

        let sec_start_page = pages.len();
        let sec_dirty = dirty_hint.and_then(|h| h.get(si));
        let clean_parity_ok = can_reuse && matches!(sec_dirty, Some(SectionDirty::Clean)) && same_join && start_parity_ok;

        // Fast path: completely untouched section whose starting page parity and endnotes still match.
        if clean_parity_ok && endnotes_same_as_old {
            for (old_p, old_cp) in old_sec_pages.iter().zip(old_sec_cps) {
                let mut p = old_p.clone();
                p.number = next_number(&pages, p.joins);
                p.shown = shown(&pages, p.joins);
                pages.push(p);
                checkpoints.push(old_cp.clone());
            }
            if is_last_section && !endnotes.is_empty() {
                next_cached_endnotes = old_cache.endnotes.clone();
                #[cfg(test)]
                {
                    endnote_slice_reuses += 1;
                }
            }
            section_page_counts.push(pages.len() - sec_start_page);
            continue;
        }

        let pick = |list: &[(String, usize)], first: bool, even: bool| -> Option<usize> {
            let find = |t: &str| list.iter().find(|(ty, _)| ty == t).map(|(_, i)| *i);
            if first && section.title_page {
                return find("first");
            }
            find(if even && has_even_hf { "even" } else { "default" })
        };
        let fitted = super::uneven(&section);
        let total_blocks = view.sections[si].flow.blocks.len();

        // The body's height on a page of this section (headers and footers measured on the
        // first page; they're the same height on nearly every page).
        let first_header = pick(&stories[0], true, false);
        let first_footer = pick(&stories[1], true, false);
        let hh = view.story_height_cached(host, first_header, text_w);
        let fh = view.story_height_cached(host, first_footer, text_w);
        let top_margin = emu_px(section.margin_top).max(if hh > 0.0 { emu_px(section.header) + hh } else { 0.0 });
        let bottom_margin = emu_px(section.margin_bottom).max(if fh > 0.0 { emu_px(section.footer) + fh } else { 0.0 });
        let avail = (h - top_margin - bottom_margin).max(24.0);

        // The body's height in a column on the section's page `n`: less on one it shares.
        let height_on = |n: usize| under.get().filter(|_| n == 0).map_or(avail, |j| j.bottom - j.y);
        // Where a note goes on when the next column is at `slot`: on the next page when what's
        // left of a shared page is too short for a line of it.
        let note_slot = |view: &mut WordView, host: &mut dyn Measurer, slot: Slot, (note, from): (usize, f64)| -> Slot {
            let room = (height_on(slot.1) - NOTE_SEPARATOR).max(0.0);
            let fits = |n: &super::CachedNote| n.cut(from, room).is_some_and(|cut| cut > from + 1e-6 || cut >= n.flow.height - 0.01);
            let shared = slot.1 == 0 && under.get().is_some();
            if shared && view.note_cached(host, note, note_w).is_some_and(|n| !fits(&n)) {
                (0, 1)
            } else {
                slot
            }
        };

        let make_page = |view: &mut WordView,
                         host: &mut dyn Measurer,
                         top: f64,
                         bottom: f64,
                         (col, n): Slot,
                         on_page: &[Unit],
                         repeat: Option<(f64, f64)>,
                         footnotes_out: Vec<NoteSlice>,
                         pages: &mut Vec<Page>| {
            let joined = under.get().filter(|_| n == 0);
            let joins = joined.is_some() || col > 0;
            let number = next_number(pages, joins);
            let shown = shown(pages, joins);
            let header = pick(&stories[0], n == 0, shown.is_multiple_of(2));
            let footer = pick(&stories[1], n == 0, shown.is_multiple_of(2));
            let hh = view.story_height_cached(host, header, text_w);
            let repeat_h = repeat.map_or(0.0, |(_, height)| height);
            let own_y = emu_px(section.margin_top).max(if hh > 0.0 { emu_px(section.header) + hh } else { 0.0 }) + repeat_h;
            let body_y = joined.map_or(own_y, |j| j.y + repeat_h);
            pages.push(Page {
                section: si,
                number,
                shown,
                width: w,
                height: h,
                top,
                bottom,
                body_x: emu_px(section.margin_left) + columns[col.min(ncols - 1)].0,
                body_y,
                repeat,
                header,
                footer,
                footnotes: footnotes_out,
                notes_bottom: joined.map_or(h - bottom_margin, |j| j.bottom),
                content_bottom: if on_page.is_empty() { top } else { lowest(on_page) },
                endnotes: Vec::new(),
                endnotes_y: 0.0,
                notes_w: note_w,
                column: col as u32,
                more: Vec::new(),
                joins,
            });
        };

        let mut index_in_section = 0usize;
        // The column the next stretch of the section goes in.
        let mut slot: Slot = (0, 0);
        let mut converged = false;
        let mut need_endnotes = false;

        // Clean last section whose endnote reference list changed in an earlier section:
        // keep all body/footnote pages, strip old endnotes, and only re-place endnotes.
        if clean_parity_ok && !endnotes_same_as_old {
            for (old_p, old_cp) in old_sec_pages.iter().zip(old_sec_cps) {
                if old_cp.is_endnote_page {
                    break;
                }
                let mut p = old_p.clone();
                p.number = next_number(&pages, p.joins);
                p.shown = shown(&pages, p.joins);
                p.endnotes.clear();
                p.endnotes_y = 0.0;
                pages.push(p);
                checkpoints.push(old_cp.clone());
                slot = old_cp.next;
            }
            index_in_section = pages.len() - sec_start_page;
            converged = true;
            need_endnotes = true;
            if pages.get(sec_start_page).is_some_and(|p| !p.joins) {
                under.set(None);
            }
        }

        // Determine prefix reuse and suffix convergence parameters for partial edits in this section.
        let partial = if can_reuse && !converged {
            match sec_dirty {
                Some(SectionDirty::Partial { dirty_lo, dirty_hi, delta, old_height }) => Some((*dirty_lo, *dirty_hi, *delta, *old_height)),
                // Only where it starts moved: its later pages can still come out the same.
                Some(SectionDirty::Clean) if !same_join => Some((0, 0, 0, view.sections[si].flow.height)),
                _ => None,
            }
        } else {
            None
        };

        let mut resume_block = 0usize;
        let mut resume_sub = 0usize;
        let mut carry: Vec<(usize, f64)> = Vec::new();
        let mut prev_ended_with_break = false;
        let mut prev_page_bottom = 0.0f64;

        if let Some((dirty_lo, _, _, _)) = partial {
            // Only reuse prefix pages when starting page parity of this section still matches
            // (or the section has no even header/footer).
            if start_parity_ok && same_join {
                let mut keep = 0usize;
                while keep < old_sec_cps.len() {
                    let cp = &old_sec_cps[keep];
                    if !cp.is_body_page || cp.is_endnote_page || cp.max_block_read >= dirty_lo || !old_sec_pages[keep].endnotes.is_empty() {
                        break;
                    }
                    keep += 1;
                }
                // (A block that goes on past them might have to be narrower in them.)
                while fitted && keep > 0 && old_sec_cps[keep - 1].next_sub > 0 {
                    keep -= 1;
                }
                if keep > 0 {
                    for (old_p, old_cp) in old_sec_pages[..keep].iter().zip(&old_sec_cps[..keep]) {
                        let mut p = old_p.clone();
                        p.number = next_number(&pages, p.joins);
                        p.shown = shown(&pages, p.joins);
                        p.endnotes_y = 0.0;
                        pages.push(p);
                        checkpoints.push(old_cp.clone());
                    }
                    let last_kept_cp = &old_sec_cps[keep - 1];
                    let last_kept_page = &old_sec_pages[keep - 1];
                    index_in_section = keep;
                    // It found no room under the section before.
                    if !pages[sec_start_page].joins {
                        under.set(None);
                    }
                    slot = last_kept_cp.next;
                    resume_block = last_kept_cp.next_block;
                    resume_sub = last_kept_cp.next_sub;
                    carry = last_kept_cp.carry_out.clone();
                    prev_ended_with_break = last_kept_cp.ended_with_break_after;
                    prev_page_bottom = last_kept_page.bottom;
                }
            }
        }

        let mut stream = UnitStream::new((resume_block, resume_sub), total_blocks, fitted);
        stream.keep_from = partial.map_or(usize::MAX, |p| p.1);
        stream.start_column(view, si, 0, columns[slot.0.min(ncols - 1)].1);
        let has_first = !converged && stream.ensure(resume_sub, view, host, si, &footnotes);
        let mut first_unit = if has_first { resume_sub } else { stream.units.len() };
        let mut i = first_unit;
        let mut page_top = if has_first { stream.units[first_unit].top } else { prev_page_bottom };

        // The page's footnotes so far: the height they take (separator included), their stretches
        // (the first `carried` continuing from the page before), and the notes started here.
        let mut notes_h = 0.0;
        let mut slices: Vec<NoteSlice> = Vec::new();
        let mut carried = 0;
        let mut page_notes: Vec<usize> = Vec::new();
        let mut page_carry_in: Vec<(usize, f64)> = Vec::new();
        let mut fresh = true;
        // The header rows the page repeats, and the body's height below them.
        let mut repeat = None;
        let mut below = avail;
        // The row that's cut on this page.
        let mut split: Option<usize> = None;

        // Pre-compute the slice of body-page checkpoints in `old_sec_cps` for O(log P) convergence lookup.
        let old_body_len = old_sec_cps.iter().take_while(|cp| cp.is_body_page).count();
        // Where the section's first page was shared, and its last page, whose columns were made
        // level together: they're kept or made again as one.
        let old_under = old_join.filter(|_| old_sec_pages.first().is_some_and(|p| p.joins));
        let old_level = old_sec_cps.last().map(|cp| cp.slot.1).filter(|_| balances(view, si));

        while !converged {
            if fresh && stream.start_column(view, si, i, columns[slot.0.min(ncols - 1)].1) {
                // Back to the column where the block that's too wide starts.
                while let (Some(cp), Some(_)) = (checkpoints.pop(), pages.pop()) {
                    index_in_section -= 1;
                    (slot, carry) = (cp.slot, cp.carry_in);
                    i = stream.units.partition_point(|u| (u.block, u.sub) < (cp.start_block, cp.start_sub));
                    if i < stream.units.len() || cp.start_sub == 0 {
                        break;
                    }
                }
                first_unit = i;
                continue;
            }
            if !stream.ensure(i, view, host, si, &footnotes) {
                break;
            }
            if fresh {
                page_top = stream.units[i].top;
                if fitted && index_in_section > 0 {
                    // (Out of the way of the drawings in the column before, it can start higher up.)
                    pages[sec_start_page + index_in_section - 1].bottom = page_top;
                }
                // Check suffix convergence at the start of a fresh page past `dirty_hi`.
                if let Some((_, dirty_hi, delta, old_height)) = partial {
                    let u0 = &stream.units[i];
                    if u0.block >= dirty_hi && (index_in_section > 0) && !(fitted && u0.sub > 0) {
                        if let Ok(old_start_block) = usize::try_from(u0.block as isize - delta) {
                            let target = (old_start_block, u0.sub);
                            if let Ok(old_k) =
                                old_sec_cps[..old_body_len].binary_search_by_key(&target, |cp| (cp.start_block, cp.start_sub))
                            {
                                if old_k > 0 {
                                    let old_cp = &old_sec_cps[old_k];
                                    let old_p = &old_sec_pages[old_k];
                                    let parity_ok = !has_even_hf || (shown(&pages, old_p.joins) ^ old_p.shown).is_multiple_of(2);
                                    // In the same column, on a page whose place in the section counts the same.
                                    let same_slot = old_cp.slot.0 == slot.0
                                        && (old_cp.slot.1 == 0) == (slot.1 == 0)
                                        && (slot.1 > 0 || Join::same(under.get(), old_under))
                                        && (slot.0 == 0 || old_level != Some(old_cp.slot.1));
                                    let pages_on = slot.1 as isize - old_cp.slot.1 as isize;
                                    let new_y = view.sections[si].flow.blocks[u0.block].top_y();
                                    let dy = new_y - old_cp.start_block_y;
                                    let back = stream.put_back_by(&view.sections[si].flow, u0.block);
                                    if parity_ok
                                        && same_slot
                                        && carry_eq(&carry, &old_cp.carry_in)
                                        && ((old_p.top + dy) - page_top).abs() < 1e-4
                                        && stream.same_cuts(&view.sections[si].flow, u0.block, page_top)
                                        && (fitted || ((old_height + dy) - view.sections[si].flow.height - back).abs() < 1e-4)
                                    {
                                        let from = u0.block;
                                        let flow = &mut view.sections[si].flow;
                                        stream.fitting.iter_mut().for_each(|f| f.put_back(&mut flow.blocks, from));
                                        stream.put_back(flow, from);
                                        stream.finish(flow);
                                        if fitted {
                                            view.stack(si);
                                        }
                                        debug_assert!(((old_height + dy) - view.sections[si].flow.height).abs() < 1e-4);
                                        for (sp, scp) in old_sec_pages[old_k..].iter().zip(&old_sec_cps[old_k..]) {
                                            if !endnotes_same_as_old && scp.is_endnote_page {
                                                break;
                                            }
                                            let mut p = sp.clone();
                                            p.number = next_number(&pages, p.joins);
                                            p.shown = shown(&pages, p.joins);
                                            p.top += dy;
                                            p.bottom += dy;
                                            p.content_bottom += dy;
                                            if let Some((y, _)) = &mut p.repeat {
                                                *y += dy;
                                            }
                                            if !endnotes_same_as_old {
                                                p.endnotes.clear();
                                                p.endnotes_y = 0.0;
                                            }
                                            pages.push(p);
                                            let mut cp = scp.clone();
                                            cp.slot.1 = (cp.slot.1 as isize + pages_on) as usize;
                                            cp.next.1 = (cp.next.1 as isize + pages_on) as usize;
                                            slot = cp.next;
                                            if cp.is_body_page {
                                                cp.start_block = (cp.start_block as isize + delta) as usize;
                                                cp.max_block_read = (cp.max_block_read as isize + delta) as usize;
                                                cp.next_block = (cp.next_block as isize + delta) as usize;
                                                cp.start_block_y += dy;
                                            } else {
                                                cp.max_block_read = total_blocks.saturating_sub(1);
                                                cp.next_block = total_blocks;
                                            }
                                            checkpoints.push(cp);
                                        }
                                        index_in_section = pages.len() - sec_start_page;
                                        converged = true;
                                        if endnotes_same_as_old {
                                            if is_last_section && !endnotes.is_empty() {
                                                next_cached_endnotes = old_cache.endnotes.clone();
                                                #[cfg(test)]
                                                {
                                                    endnote_slice_reuses += 1;
                                                }
                                            }
                                        } else {
                                            need_endnotes = true;
                                        }
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }

                // A new page's footnote area starts with what the page before couldn't fit.
                fresh = false;
                split = None;
                page_carry_in = carry.clone();
                let height = height_on(slot.1);
                repeat = repeated_rows(view, host, si, &stream.units[i], height, (&footnotes, note_w));
                below = height - repeat.map_or(0.0, |(_, height)| height);
                let room = below - least_height(view, si, &stream.units[i]) - NOTE_SEPARATOR;
                slices.extend(place_notes(view, host, note_w, &mut carry, room, false));
                carried = slices.len();
                if carried > 0 {
                    notes_h = NOTE_SEPARATOR + slices_height(&slices);
                }
            }

            let u = &stream.units[i];
            let (u_line, u_breaks, u_row) = (u.line, (u.break_after, u.col_break), u.row);
            // Beside a table that floats, what's on the page goes down as far as the table.
            let above = if view.sections[si].flow.may_float { lowest(&stream.units[first_unit..i]) } else { f64::MIN };
            let u_bottom = u.bottom.max(above);
            let starts_page = i == first_unit;
            // On a page of its own, or in the room under the section before.
            let joined = under.get().filter(|_| slot.1 == 0);

            // Where the page ends when it ends here: before which unit, and whether the next goes on
            // a page of its own rather than in the next column.
            let mut ends: Option<(usize, bool)> = None;
            if !starts_page && u_line == 0 && u.keep.page_break_before {
                ends = Some((i, true));
            } else {
                let new_notes: Vec<usize> = if u.notes.is_empty() {
                    Vec::new()
                } else {
                    notes_of(std::slice::from_ref(u))
                        .into_iter()
                        .filter(|n| !page_notes.contains(n) && !carry.iter().any(|(c, _)| c == n))
                        .collect()
                };
                // While an earlier note still continues past this page, new ones queue behind it.
                let mut defer = !carry.is_empty();
                let sep = if slices.is_empty() && !defer { NOTE_SEPARATOR } else { 0.0 };
                let mut add = if new_notes.is_empty() { 0.0 } else { sep };
                for &n in new_notes.iter().filter(|_| !defer) {
                    add += view.note_cached(host, n, note_w).map_or(0.0, |c| c.flow.height);
                }
                if u_bottom - page_top + notes_h + add > below + 0.01 {
                    // Word keeps a reference on the page with at least its note's first line, and
                    // continues the rest of the note on the next page.
                    let left = below - (u_bottom - page_top) - notes_h;
                    let room = left - sep;
                    let first_fits = new_notes
                        .first()
                        .is_some_and(|&n| view.note_cached(host, n, note_w).and_then(|c| c.cut(0.0, room)).is_some_and(|c| c > 0.0));
                    if carry.is_empty() && first_fits {
                        carry = new_notes.iter().map(|&n| (n, 0.0)).collect();
                        slices.extend(place_notes(view, host, note_w, &mut carry, room, false));
                        ends = Some((i + 1, u_breaks.0));
                    } else if u_row.is_some() && split != Some(i) && above - page_top + notes_h <= below + 0.01 && {
                        // What fits of a row stays, and the rest goes on on the next page.
                        let mut seen = page_notes.clone();
                        seen.extend(carry.iter().map(|c| c.0));
                        if defer {
                            seen.extend(&new_notes);
                        }
                        let bottom = page_top + below - notes_h;
                        let room = RowRoom { first: first_unit, bottom, sep, seen: &seen, note_w, ids: &footnotes };
                        stream.split(view, host, si, i, &room, starts_page && joined.is_none())
                    } {
                        split = Some(i);
                        continue;
                    } else if joined.is_some() && slot == (0, 0) && (starts_page || keep_back(&stream.units, i, first_unit) <= first_unit) {
                        // What starts the section doesn't fit under the one before: it takes a new page.
                        under.set(None);
                        slices.clear();
                        carry.clear();
                        i = first_unit;
                        (notes_h, carried, page_notes, fresh) = (0.0, 0, Vec::new(), true);
                        continue;
                    } else if joined.is_some() && starts_page {
                        // Nor does it fit in what's left of this column: it goes on to the next page.
                        slot = (0, 1);
                        slices.clear();
                        carry = std::mem::take(&mut page_carry_in);
                        (notes_h, carried, page_notes, fresh) = (0.0, 0, Vec::new(), true);
                        continue;
                    } else if !starts_page {
                        let cut = adjust(&stream.units, i, first_unit);
                        ends = Some((cut, false));
                    } else if left >= -0.01 || carried > 0 {
                        // What starts the page leaves its first note no room: it waits for the next page.
                        (defer, add) = (true, 0.0);
                    }
                }
                if ends.is_none() {
                    notes_h += add;
                    for &n in &new_notes {
                        if defer {
                            carry.push((n, 0.0));
                        } else {
                            let nh = view.note_cached(host, n, note_w).map_or(0.0, |c| c.flow.height);
                            slices.push(NoteSlice { note: n, top: 0.0, bottom: nh });
                        }
                    }
                    page_notes.extend(new_notes);
                    // A page break goes on to a new page; a column break to the next column.
                    if u_breaks.0 || u_breaks.1 {
                        ends = Some((i + 1, u_breaks.0));
                    }
                }
            }
            let Some((cut, new_page)) = ends else {
                i += 1;
                continue;
            };
            let has_next = stream.ensure(cut, view, host, si, &footnotes);
            if has_next {
                stream.cut_above(view, si, first_unit, cut, &footnotes);
            }
            // The notes of lines that go on the next page go with them, those waiting for it too.
            if !slices.is_empty() || !carry.is_empty() {
                let here = notes_of(&stream.units[first_unit..cut]);
                let stays = |n: usize| here.contains(&n) || page_carry_in.iter().any(|c| c.0 == n);
                slices.retain(|s| stays(s.note));
                carry.retain(|c| stays(c.0));
            }
            let read = stream.units.get(cut.max(i)).map_or(total_blocks.saturating_sub(1), |u| u.block);
            let next = stream.units.get(cut);
            let next_top = next.map_or(u_bottom, |u| u.top);
            let (next_block, next_sub) = next.map_or((total_blocks, 0), |u| (u.block, u.sub));
            let on_page = &stream.units[first_unit..cut];
            let start = &on_page[0];
            let start_block_y = view.sections[si].flow.blocks[start.block].top_y();
            make_page(view, host, page_top, next_top, slot, on_page, repeat.take(), std::mem::take(&mut slices), &mut pages);
            let next = next_slot(slot, ncols, new_page);
            checkpoints.push(PageCheckpoint {
                start_block: start.block,
                start_sub: start.sub,
                max_block_read: read,
                next_block,
                next_sub,
                ended_with_break_after: on_page.last().is_some_and(|u| u.break_after || u.col_break),
                start_block_y,
                carry_in: std::mem::take(&mut page_carry_in),
                carry_out: carry.clone(),
                is_body_page: true,
                is_endnote_page: false,
                slot,
                next,
            });
            slot = next;
            index_in_section += 1;
            page_top = next_top;
            (first_unit, i) = (cut, cut);
            (notes_h, carried, page_notes, fresh) = (0.0, 0, Vec::new(), true);
        }

        if !converged {
            if fitted {
                view.stack(si);
            }
            stream.finish(&mut view.sections[si].flow);
            let flow_height = view.sections[si].flow.height;
            let last_break_after = stream.units.last().map_or(prev_ended_with_break, |u| u.break_after || u.col_break);
            // (Nothing left but trailing spacing after a page that ended on the last line takes no page.)
            let rest = first_unit < stream.units.len() && page_top < flow_height - 0.01;
            if index_in_section == 0 || rest || last_break_after {
                let on_page = if first_unit < stream.units.len() { &stream.units[first_unit..] } else { &[] };
                let cp = if let Some(start_u) = on_page.first() {
                    PageCheckpoint {
                        start_block: start_u.block,
                        start_sub: start_u.sub,
                        max_block_read: total_blocks.saturating_sub(1),
                        next_block: total_blocks,
                        next_sub: 0,
                        ended_with_break_after: on_page.last().is_some_and(|u| u.break_after),
                        start_block_y: view.sections[si].flow.blocks[start_u.block].top_y(),
                        carry_in: std::mem::take(&mut page_carry_in),
                        carry_out: carry.clone(),
                        is_body_page: true,
                        is_endnote_page: false,
                        slot,
                        next: next_slot(slot, ncols, false),
                    }
                } else {
                    non_body_checkpoint(total_blocks, carry.clone(), carry.clone(), slot, next_slot(slot, ncols, false))
                };
                // (Of a flow with tables that float, as far down as this page's: one on the page
                // before can reach further.)
                let flow = &view.sections[si].flow;
                let end = match flow.blocks.last().filter(|_| !flow.floats.is_empty() && !on_page.is_empty()) {
                    Some(b) => b.hit_bottom().max(lowest(on_page)),
                    None => flow_height,
                };
                make_page(view, host, page_top, end.max(page_top), slot, on_page, repeat, std::mem::take(&mut slices), &mut pages);
                slot = cp.next;
                checkpoints.push(cp);
            }
            // Columns on the page before a continuous section break end level, as in Word.
            if carry.is_empty() && balances(view, si) {
                let mut column =
                    |view: &mut WordView, host: &mut dyn Measurer, top, bottom, at, on: &[Unit], repeat, notes, pages: &mut Vec<Page>| {
                        make_page(view, host, top, bottom, at, on, repeat, notes, pages)
                    };
                let notes = (&footnotes, note_w);
                if let Some(next) =
                    balance_last_page(view, host, si, sec_start_page, &columns, notes, &mut pages, &mut checkpoints, &mut column)
                {
                    slot = next;
                }
            }
            let flow_height = view.sections[si].flow.height;
            // Footnotes still continuing after the section's last line get pages of their own.
            while !carry.is_empty() {
                let c_in = carry.clone();
                slot = note_slot(view, host, slot, carry[0]);
                let on_page = place_notes(view, host, note_w, &mut carry, height_on(slot.1) - NOTE_SEPARATOR, true);
                make_page(view, host, flow_height, flow_height, slot, &[], None, on_page, &mut pages);
                let next = next_slot(slot, ncols, false);
                checkpoints.push(non_body_checkpoint(total_blocks, c_in, carry.clone(), slot, next));
                slot = next;
            }
            need_endnotes = true;
        }

        let flow_height = view.sections[si].flow.height;
        // Endnotes follow the document's last line, above that page's footnotes, continuing on
        // new pages when they run out of room.
        if is_last_section && need_endnotes && !endnotes.is_empty() {
            let y0 = pages.last().map_or(0.0, |p| p.body_y + p.content_bottom - p.top + NOTE_SEPARATOR);
            let first_room = pages
                .last()
                .map_or(0.0, |p| {
                    let below = if p.footnotes.is_empty() { 0.0 } else { slices_height(&p.footnotes) + NOTE_SEPARATOR };
                    p.notes_bottom - below - y0
                })
                .max(0.0);
            let next_extra_even = shown(&pages, false).is_multiple_of(2);
            let first_extra_slot = (slot.0, slot.1 == 0, under.get().filter(|_| slot.1 == 0));
            let can_reuse_slices = old_cache.endnotes.as_ref().is_some_and(|ce| {
                ce.order == endnotes
                    && ce.text_w_bits == note_w.to_bits()
                    && (ce.extra_pages.is_empty() || !has_even_hf || ce.first_extra_even == next_extra_even)
                    && (ce.extra_pages.is_empty() || ce.first_extra_slot == first_extra_slot)
                    && ((ce.first_room - first_room).abs() < 1e-4
                        || (ce.first_page_slices.is_empty()
                            && (first_room <= ce.first_room + 1e-4
                                || view
                                    .note_cached(host, endnotes[0], note_w)
                                    .is_some_and(|n| n.cut(0.0, first_room).is_none_or(|c| c <= 1e-6 && c < n.flow.height - 0.01)))))
            });

            if can_reuse_slices {
                let ce = old_cache.endnotes.as_ref().unwrap();
                if let Some(p) = pages.last_mut() {
                    p.endnotes_y = y0;
                    p.endnotes = ce.first_page_slices.clone();
                }
                for extra_slices in &ce.extra_pages {
                    slot = extra_slices.first().map_or(slot, |s| note_slot(view, host, slot, (s.note, s.top)));
                    make_page(view, host, flow_height, flow_height, slot, &[], None, Vec::new(), &mut pages);
                    if let Some(p) = pages.last_mut() {
                        p.endnotes_y = p.body_y + NOTE_SEPARATOR;
                        p.endnotes = extra_slices.clone();
                    }
                    let next = next_slot(slot, ncols, false);
                    checkpoints.push(endnote_checkpoint(total_blocks, slot, next));
                    slot = next;
                }
                next_cached_endnotes = Some(CachedEndnotes { first_room, ..ce.clone() });
                #[cfg(test)]
                {
                    endnote_slice_reuses += 1;
                }
            } else {
                let mut y = y0;
                let mut pending: Vec<(usize, f64)> = endnotes.iter().map(|&n| (n, 0.0)).collect();
                let mut fresh_en = false;
                let mut first_page_slices = Vec::new();
                let mut extra_pages = Vec::new();
                while !pending.is_empty() {
                    let Some(p) = pages.last() else { break };
                    let below = if p.footnotes.is_empty() { 0.0 } else { slices_height(&p.footnotes) + NOTE_SEPARATOR };
                    let room = p.notes_bottom - below - y;
                    let placed = place_notes(view, host, note_w, &mut pending, room, fresh_en);
                    if !fresh_en {
                        first_page_slices = placed.clone();
                    } else {
                        extra_pages.push(placed.clone());
                    }
                    if let Some(p) = pages.last_mut() {
                        if p.endnotes.is_empty() {
                            p.endnotes_y = y;
                        }
                        p.endnotes.extend(placed);
                    }
                    if pending.is_empty() {
                        break;
                    }
                    slot = note_slot(view, host, slot, pending[0]);
                    make_page(view, host, flow_height, flow_height, slot, &[], None, Vec::new(), &mut pages);
                    let next = next_slot(slot, ncols, false);
                    checkpoints.push(endnote_checkpoint(total_blocks, slot, next));
                    slot = next;
                    fresh_en = true;
                    y = pages.last().map_or(0.0, |p| p.body_y + NOTE_SEPARATOR);
                }
                next_cached_endnotes = Some(CachedEndnotes {
                    order: endnotes.clone(),
                    text_w_bits: note_w.to_bits(),
                    first_room,
                    first_page_slices,
                    extra_pages,
                    first_extra_even: next_extra_even,
                    first_extra_slot,
                });
                #[cfg(test)]
                {
                    endnote_slice_rebuilds += 1;
                }
            }
        }

        section_page_counts.push(pages.len() - sec_start_page);
    }

    if pages.is_empty() {
        let s = Section::default();
        pages.push(Page {
            section: 0,
            number: 1,
            shown: 1,
            width: emu_px(s.page_width),
            height: emu_px(s.page_height),
            top: 0.0,
            bottom: 0.0,
            body_x: emu_px(s.margin_left),
            body_y: emu_px(s.margin_top),
            repeat: None,
            header: None,
            footer: None,
            footnotes: Vec::new(),
            notes_bottom: emu_px(s.page_height - s.margin_bottom),
            content_bottom: 0.0,
            endnotes: Vec::new(),
            endnotes_y: 0.0,
            notes_w: emu_px(s.text_width()),
            column: 0,
            more: Vec::new(),
            joins: false,
        });
        checkpoints.push(non_body_checkpoint(0, Vec::new(), Vec::new(), (0, 0), (0, 1)));
        if section_page_counts.is_empty() {
            section_page_counts.push(1);
        } else {
            section_page_counts[0] = 1;
        }
    }

    let cache = PaginationCache {
        pages: checkpoints,
        section_page_counts,
        joins,
        split_pages: None,
        endnotes: next_cached_endnotes,
        block_endnote_refs,
        endnote_refs_valid: true,
        #[cfg(test)]
        endnote_slice_reuses,
        #[cfg(test)]
        endnote_slice_rebuilds,
    };
    (pages, cache)
}

#[cfg(test)]
mod tests {
    use super::super::PagePart;
    use super::*;

    fn unit(block: usize, line: usize, lines: usize, keep: Keep) -> Unit {
        let top = (block * 10 + line) as f64 * 10.0;
        Unit {
            block,
            sub: line,
            top,
            bottom: top + 10.0,
            line,
            text: (line, lines),
            keep,
            break_after: false,
            col_break: false,
            notes: Vec::new(),
            row: None,
        }
    }

    #[test]
    fn widows_and_orphans() {
        let keep = Keep { widows: true, ..Default::default() };
        let units: Vec<Unit> = (0..5).map(|l| unit(0, l, 5, keep)).collect();
        // Cutting before line 1 would orphan line 0: the whole paragraph moves (unless it starts
        // the page, where nothing can be done).
        assert_eq!(adjust(&units, 1, 0), 1);
        let mut with_prev = vec![unit(0, 0, 1, Keep::default())];
        with_prev.extend((0..5).map(|l| unit(1, l, 5, keep)));
        assert_eq!(adjust(&with_prev, 2, 0), 1);
        // Cutting before the last line would widow it: one more line goes over.
        assert_eq!(adjust(&with_prev, 5, 0), 4);
    }

    #[test]
    fn headings_stay_with_the_next_paragraph() {
        let heading = Keep { with_next: true, ..Default::default() };
        let units =
            vec![unit(0, 0, 1, Keep::default()), unit(1, 0, 1, heading), unit(2, 0, 3, Keep::default()), unit(2, 1, 3, Keep::default())];
        assert_eq!(adjust(&units, 2, 0), 1);
    }

    fn assert_pages_equal(inc: &[Page], full: &[Page], ctx: &str) {
        assert_eq!(inc.len(), full.len(), "{ctx}: page count mismatch");
        for (idx, (a, b)) in inc.iter().zip(full).enumerate() {
            assert_eq!(a.section, b.section, "{ctx}: page {idx} section");
            assert_eq!((a.number, a.shown), (b.number, b.shown), "{ctx}: page {idx} number");
            assert!((a.width - b.width).abs() < 1e-4, "{ctx}: page {idx} width {} vs {}", a.width, b.width);
            assert!((a.height - b.height).abs() < 1e-4, "{ctx}: page {idx} height {} vs {}", a.height, b.height);
            assert!((a.top - b.top).abs() < 1e-4, "{ctx}: page {idx} top {} vs {}", a.top, b.top);
            assert!((a.bottom - b.bottom).abs() < 1e-4, "{ctx}: page {idx} bottom {} vs {}", a.bottom, b.bottom);
            assert!((a.body_x - b.body_x).abs() < 1e-4, "{ctx}: page {idx} body_x");
            assert!((a.body_y - b.body_y).abs() < 1e-4, "{ctx}: page {idx} body_y");
            assert_eq!(a.repeat.is_some(), b.repeat.is_some(), "{ctx}: page {idx} repeated rows");
            if let (Some(a), Some(b)) = (a.repeat, b.repeat) {
                assert!((a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4, "{ctx}: page {idx} repeated rows {a:?} vs {b:?}");
            }
            assert_eq!(a.more.len(), b.more.len(), "{ctx}: page {idx} sections under its first");
            for (pa, pb) in a.more.iter().zip(&b.more) {
                assert_eq!(pa.section, pb.section, "{ctx}: page {idx} section under its first");
                let places = |p: &PagePart| [p.top, p.bottom, p.body_x, p.body_y, p.content_bottom];
                assert!(places(pa).iter().zip(places(pb)).all(|(x, y)| (x - y).abs() < 1e-4), "{ctx}: page {idx} {pa:?} vs {pb:?}");
            }
            assert_eq!(a.header, b.header, "{ctx}: page {idx} header");
            assert_eq!(a.footer, b.footer, "{ctx}: page {idx} footer");
            assert_eq!(a.footnotes.len(), b.footnotes.len(), "{ctx}: page {idx} footnotes len");
            for (fa, fb) in a.footnotes.iter().zip(&b.footnotes) {
                assert_eq!(fa.note, fb.note, "{ctx}: page {idx} footnote id");
                assert!((fa.top - fb.top).abs() < 1e-4, "{ctx}: page {idx} footnote top");
                assert!((fa.bottom - fb.bottom).abs() < 1e-4, "{ctx}: page {idx} footnote bottom");
            }
            assert!((a.content_bottom - b.content_bottom).abs() < 1e-4, "{ctx}: page {idx} content_bottom");
            assert_eq!(a.endnotes.len(), b.endnotes.len(), "{ctx}: page {idx} endnotes len");
            for (ea, eb) in a.endnotes.iter().zip(&b.endnotes) {
                assert_eq!(ea.note, eb.note, "{ctx}: page {idx} endnote id");
                assert!((ea.top - eb.top).abs() < 1e-4, "{ctx}: page {idx} endnote top");
                assert!((ea.bottom - eb.bottom).abs() < 1e-4, "{ctx}: page {idx} endnote bottom");
            }
            if !a.endnotes.is_empty() {
                assert!((a.endnotes_y - b.endnotes_y).abs() < 1e-4, "{ctx}: page {idx} endnotes_y");
            }
        }
    }

    fn verify_incremental_matches_full(view: &mut WordView, host: &mut dyn Measurer, label: &str) {
        view.layout(host);
        let inc = view.pages.clone();
        let (full, _) = paginate_full(view, host);
        assert_pages_equal(&inc, &full, label);
    }

    fn para_with_flags(
        text: impl Into<String>,
        keep_next: bool,
        keep_lines: bool,
        page_break_before: bool,
    ) -> office_core::model::Paragraph {
        let mut p = office_core::model::Paragraph::text(text);
        if keep_next || keep_lines || page_break_before {
            let mut ppr = Element::new(ns::W, "pPr");
            if keep_next {
                ppr.push(Element::new(ns::W, "keepNext"));
            }
            if keep_lines {
                ppr.push(Element::new(ns::W, "keepLines"));
            }
            if page_break_before {
                ppr.push(Element::new(ns::W, "pageBreakBefore"));
            }
            let mut el = Element::new(ns::W, "p");
            el.push(ppr);
            p.origin = office_core::model::Origin::new(el);
        }
        p
    }

    #[test]
    fn incremental_pagination_matches_full_across_edits_breaks_keeps_and_tables() {
        use office_core::model::{BreakKind, Cell, Kind, Paragraph, Row, Run, Table};
        use office_engine::measure::FixedMeasurer;
        use office_engine::pos::{Path, Pos, Selection};

        let mut doc = Document::new(Kind::Word);
        let mut blocks = Vec::new();
        for i in 0..130 {
            if i % 15 == 0 {
                // Heading with keep_next + keep_lines
                blocks.push(Block::Paragraph(para_with_flags(format!("Heading {i} with keep_next"), true, true, false)));
            } else if i % 20 == 7 {
                // Multi-row table
                let rows = (0..6)
                    .map(|r| Row {
                        cells: vec![
                            Cell { blocks: vec![Block::Paragraph(Paragraph::text(format!("Cell {i}-{r}-A")))], ..Default::default() },
                            Cell { blocks: vec![Block::Paragraph(Paragraph::text(format!("Cell {i}-{r}-B")))], ..Default::default() },
                        ],
                        ..Default::default()
                    })
                    .collect();
                blocks.push(Block::Table(Table { rows, ..Default::default() }));
            } else if i == 40 {
                // Explicit page break
                blocks.push(Block::Paragraph(Paragraph {
                    content: vec![
                        Inline::Text(Run::new("Before explicit break")),
                        Inline::Break { kind: BreakKind::Page, origin: Default::default() },
                        Inline::Text(Run::new("After explicit break")),
                    ],
                    ..Default::default()
                }));
            } else {
                blocks.push(Block::Paragraph(Paragraph::text(format!(
                    "Paragraph {i}: lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod tempor incididunt ut labore et dolore magna aliqua."
                ))));
            }
        }
        doc.body = Body::Flow { blocks };
        let mut view = WordView::from_document(doc);
        let mut host = FixedMeasurer::default();
        verify_incremental_matches_full(&mut view, &mut host, "initial");
        assert!(view.page_count() >= 5, "expected multi-page doc, got {}", view.page_count());

        // Edit in middle (cause line wrap)
        view.set_selection(Selection::caret(Pos::new(Path::top(30), 0)));
        view.insert_text(&"wrapped words ".repeat(30));
        verify_incremental_matches_full(&mut view, &mut host, "mid-wrap");

        // Split paragraph with Enter multiple times
        for step in 0..8 {
            view.enter();
            view.insert_text("Extra line after enter");
            verify_incremental_matches_full(&mut view, &mut host, &format!("mid-enter-{step}"));
        }

        // Insert near start (shifts entire suffix)
        view.set_selection(Selection::caret(Pos::new(Path::top(2), 0)));
        view.page_break();
        verify_incremental_matches_full(&mut view, &mut host, "early-page-break");

        // Undo & redo
        view.undo();
        verify_incremental_matches_full(&mut view, &mut host, "after-undo");
        view.redo();
        verify_incremental_matches_full(&mut view, &mut host, "after-redo");

        // Delete a large tail chunk to EOF
        let total = view.body_block_count() as u32;
        view.delete_blocks(&[], total / 2, total - 1).unwrap();
        verify_incremental_matches_full(&mut view, &mut host, "delete-to-eof");

        // Edit near the beginning after truncation
        view.set_selection(Selection::caret(Pos::new(Path::top(1), 0)));
        view.backspace(false);
        verify_incremental_matches_full(&mut view, &mut host, "backspace-merge");
    }

    #[test]
    fn incremental_pagination_matches_full_with_footnotes_and_endnotes() {
        use crate::Note;
        use office_core::model::{Kind, Paragraph, Run};
        use office_engine::measure::FixedMeasurer;
        use office_engine::pos::{Path, Pos, Selection};

        let mut doc = Document::new(Kind::Word);
        let mut fn_ref = Element::new(ns::W, "footnoteReference");
        fn_ref.set_attr(ns::W, "id", "1");
        let mut fn_ref2 = Element::new(ns::W, "footnoteReference");
        fn_ref2.set_attr(ns::W, "id", "2");
        let mut blocks = Vec::new();
        for i in 0..80 {
            let mut content = vec![Inline::Text(Run::new(format!(
                "Body paragraph {i} with several words to fill multiple lines across pages in this footnote test."
            )))];
            if i == 15 {
                content.push(Inline::Raw { xml: fn_ref.clone() });
            }
            if i == 45 {
                content.push(Inline::Raw { xml: fn_ref2.clone() });
            }
            blocks.push(Block::Paragraph(Paragraph { content, ..Default::default() }));
        }
        doc.body = Body::Flow { blocks };
        let layer = crate::word_mut(&mut doc);
        layer.notes.push(Note {
            id: "1".into(),
            kind: NoteKind::Footnote,
            blocks: (0..25)
                .map(|k| Block::Paragraph(Paragraph::text(format!("Long footnote line {k} that may split across pages."))))
                .collect(),
        });
        layer.notes.push(Note {
            id: "2".into(),
            kind: NoteKind::Footnote,
            blocks: vec![Block::Paragraph(Paragraph::text("Second footnote."))],
        });

        let mut view = WordView::from_document(doc);
        let mut host = FixedMeasurer::default();
        verify_incremental_matches_full(&mut view, &mut host, "footnotes-initial");

        // Edit before footnote 1
        view.set_selection(Selection::caret(Pos::new(Path::top(5), 0)));
        view.insert_text(&"push down ".repeat(40));
        verify_incremental_matches_full(&mut view, &mut host, "footnotes-before-1");

        // Edit between footnote 1 and footnote 2
        view.set_selection(Selection::caret(Pos::new(Path::top(30), 0)));
        view.enter();
        view.insert_text("between footnotes");
        verify_incremental_matches_full(&mut view, &mut host, "footnotes-between");

        // Edit after footnote 2
        view.set_selection(Selection::caret(Pos::new(Path::top(65), 0)));
        view.insert_text(&"tail text ".repeat(30));
        verify_incremental_matches_full(&mut view, &mut host, "footnotes-after-2");

        // Now add an endnote reference + endnote and verify endnote fallback & slices match full.
        let mut en_ref = Element::new(ns::W, "endnoteReference");
        en_ref.set_attr(ns::W, "id", "10");
        if let Body::Flow { blocks } = &mut view.doc.body {
            if let Some(Block::Paragraph(p)) = blocks.get_mut(20) {
                p.content.push(Inline::Raw { xml: en_ref });
            }
        }
        crate::word_mut(&mut view.doc).notes.push(Note {
            id: "10".into(),
            kind: NoteKind::Endnote,
            blocks: (0..10).map(|k| Block::Paragraph(Paragraph::text(format!("Endnote line {k}.")))).collect(),
        });
        view.dirty = crate::view::Dirty::Full;
        view.stale = true;
        verify_incremental_matches_full(&mut view, &mut host, "with-endnote-init");
        view.set_selection(Selection::caret(Pos::new(Path::top(10), 0)));
        view.insert_text(&"edit with endnote ".repeat(20));
        verify_incremental_matches_full(&mut view, &mut host, "with-endnote-after-edit");
    }

    #[test]
    fn queued_footnote_moved_by_keep_lines_is_not_duplicated() {
        use crate::Note;
        use office_core::model::{Kind, Paragraph, Run};
        use office_engine::measure::FixedMeasurer;

        let mut doc = Document::new(Kind::Word);
        let mut fn_ref1 = Element::new(ns::W, "footnoteReference");
        fn_ref1.set_attr(ns::W, "id", "1");
        let mut fn_ref2 = Element::new(ns::W, "footnoteReference");
        fn_ref2.set_attr(ns::W, "id", "2");

        // Page 1 has a giant footnote 1 that carries over onto page 2 (leaving page 2's slices empty
        // while `carry` holds footnote 1, then a keepLines paragraph with footnote 2 overflows page 2).
        let mut blocks = Vec::new();
        for i in 0..45 {
            let mut p = para_with_flags(
                format!("Paragraph {i}: filling space across pages to exercise queued carry cleanup on keepLines."),
                false,
                i == 35,
                false,
            );
            if i == 5 {
                p.content.push(Inline::Raw { xml: fn_ref1.clone() });
            }
            if i == 35 {
                p.content.push(Inline::Text(Run::new(" ".to_string() + &"extra ".repeat(120))));
                p.content.push(Inline::Raw { xml: fn_ref2.clone() });
                p.content.push(Inline::Text(Run::new(" ".to_string() + &"tail ".repeat(120))));
            }
            blocks.push(Block::Paragraph(p));
        }
        doc.body = Body::Flow { blocks };
        let layer = crate::word_mut(&mut doc);
        layer.notes.push(Note {
            id: "1".into(),
            kind: NoteKind::Footnote,
            blocks: (0..90).map(|k| Block::Paragraph(Paragraph::text(format!("Very long footnote one line {k}.")))).collect(),
        });
        layer.notes.push(Note {
            id: "2".into(),
            kind: NoteKind::Footnote,
            blocks: vec![Block::Paragraph(Paragraph::text("Second footnote must appear once."))],
        });
        let mut view = WordView::from_document(doc);
        let mut host = FixedMeasurer::default();
        view.layout(&mut host);
        let fn2_count: usize = view.pages.iter().flat_map(|p| &p.footnotes).filter(|s| s.note == 1 && s.top == 0.0).count();
        assert_eq!(fn2_count, 1, "footnote 2 must not be painted twice across pages");
    }

    #[test]
    fn incremental_pagination_matches_full_with_even_headers_and_multi_section() {
        use crate::Story;
        use office_core::model::{Kind, Origin, Paragraph};
        use office_engine::measure::FixedMeasurer;
        use office_engine::pos::{Path, Pos, Selection};

        let mut doc = Document::new(Kind::Word);
        let mut pkg = office_core::opc::Package::new();
        let main = "word/document.xml";
        pkg.put(
            main,
            b"<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body/></w:document>".to_vec(),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
        );
        let mut root_rels = office_core::opc::Relationships::default();
        root_rels.add(office_core::opc::rels::kind::OFFICE_DOCUMENT, main, false);
        pkg.put_rels("", &root_rels);
        let hdr_even = "word/header_even.xml";
        let hdr_def = "word/header_def.xml";
        pkg.put(
            hdr_even,
            b"<w:hdr xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"/>".to_vec(),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml",
        );
        pkg.put(
            hdr_def,
            b"<w:hdr xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"/>".to_vec(),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml",
        );
        let mut main_rels = office_core::opc::Relationships::default();
        let r_even = main_rels.add("http://schemas.openxmlformats.org/officeDocument/2006/relationships/header", "header_even.xml", false);
        let r_def = main_rels.add("http://schemas.openxmlformats.org/officeDocument/2006/relationships/header", "header_def.xml", false);
        pkg.put_rels(main, &main_rels);
        doc.package = Some(pkg);

        // Build 2 sections: section 0 ends at block 39 with sectPr, section 1 has even + default headers.
        let mut sect_el = Element::new(ns::W, "sectPr");
        let mut hr_def = Element::new(ns::W, "headerReference");
        hr_def.set_attr(ns::W, "type", "default");
        hr_def.set_attr(ns::R, "id", &r_def);
        sect_el.push(hr_def);
        let mut hr_even = Element::new(ns::W, "headerReference");
        hr_even.set_attr(ns::W, "type", "even");
        hr_even.set_attr(ns::R, "id", &r_even);
        sect_el.push(hr_even);

        let mut ppr_sect = Element::new(ns::W, "pPr");
        ppr_sect.push(sect_el.clone());
        let mut p_origin = Element::new(ns::W, "p");
        p_origin.push(ppr_sect);

        let mut doc_body = Element::new(ns::W, "body");
        doc_body.push(sect_el);
        let mut doc_origin = Element::new(ns::W, "document");
        doc_origin.push(doc_body);
        doc.origin = Origin::new(doc_origin);

        let mut blocks = Vec::new();
        for i in 0..80 {
            let mut p = Paragraph::text(format!("Section paragraph {i}: enough text to wrap across lines and fill multiple pages."));
            if i == 39 {
                p.origin = Origin::new(p_origin.clone());
            }
            blocks.push(Block::Paragraph(p));
        }
        doc.body = Body::Flow { blocks };

        let layer = crate::word_mut(&mut doc);
        layer.headers.push(Story {
            part: hdr_def.into(),
            kind: StoryKind::Header,
            blocks: vec![Block::Paragraph(Paragraph::text("Default Header"))],
        });
        layer.headers.push(Story {
            part: hdr_even.into(),
            kind: StoryKind::Header,
            blocks: (0..4).map(|k| Block::Paragraph(Paragraph::text(format!("Tall Even Header {k}")))).collect(),
        });

        let mut view = WordView::from_document(doc);
        view.extras.even_headers = true;
        let mut host = FixedMeasurer::default();
        verify_incremental_matches_full(&mut view, &mut host, "multi-sec-even-initial");
        assert_eq!(view.sections.len(), 2);

        // Insert a page break in section 0 -> flips starting page parity of section 1!
        view.set_selection(Selection::caret(Pos::new(Path::top(10), 0)));
        view.page_break();
        verify_incremental_matches_full(&mut view, &mut host, "multi-sec-parity-flip");

        // Odd and even go by the number shown, not by the page's place in the document.
        for start in [1, 2, 1] {
            let mut origin = view.doc.origin.get().unwrap().clone();
            let sect = origin.child_mut(ns::W, "body").and_then(|b| b.child_mut(ns::W, "sectPr")).unwrap();
            sect.clear(ns::W, &["pgNumType"]);
            sect.push(Element::new(ns::W, "pgNumType").with_attr(ns::W, "start", start.to_string()));
            view.doc.origin = Origin::new(origin);
            view.dirty = super::super::Dirty::Full;
            view.stale = true;
            verify_incremental_matches_full(&mut view, &mut host, &format!("numbered from {start}"));
            let first = view.pages.iter().find(|p| p.section == 1).unwrap();
            assert_eq!((first.shown, first.header), (start, Some(start as usize - 1)));
        }

        // Edit inside section 1 after parity flip
        view.set_selection(Selection::caret(Pos::new(Path::top(55), 0)));
        view.insert_text(&"section two wrap ".repeat(30));
        verify_incremental_matches_full(&mut view, &mut host, "multi-sec-edit-sec1");

        // Grow header, exit it, then edit body BEFORE calling layout(): must not reuse stale header heights.
        assert!(view.edit_header_footer(0, StoryKind::Header));
        for _ in 0..8 {
            view.enter();
            view.insert_text("Tall header growth line");
        }
        view.exit_header_footer();
        let last_block = (view.body_block_count() - 1) as u32;
        view.set_selection(Selection::caret(Pos::new(Path::top(last_block), 0)));
        view.enter();
        verify_incremental_matches_full(&mut view, &mut host, "header-grow-then-body-edit-before-layout");
    }

    #[test]
    fn incremental_pagination_randomized_edit_sequence_matches_full() {
        use office_core::model::Kind;
        use office_engine::measure::FixedMeasurer;
        use office_engine::pos::{Path, Pos, Selection};

        let mut doc = Document::new(Kind::Word);
        let blocks: Vec<Block> = (0..60)
            .map(|i| {
                Block::Paragraph(para_with_flags(
                    format!("Block {i} with multiple words for wrapping across lines and testing incremental pagination."),
                    i % 11 == 0,
                    i % 13 == 0,
                    i == 25,
                ))
            })
            .collect();
        doc.body = Body::Flow { blocks };
        let mut view = WordView::from_document(doc);
        let mut host = FixedMeasurer::default();
        verify_incremental_matches_full(&mut view, &mut host, "rand-init");

        // Deterministic PRNG covering inserts, enters, backspaces, page breaks, and undos across all positions.
        let mut seed: u64 = 0x5eed_cafe_1234_5678;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 33) as usize
        };
        for step in 0..40 {
            let n = view.body_block_count().max(1);
            let block = next() % n;
            view.set_selection(Selection::caret(Pos::new(Path::top(block as u32), 0)));
            match next() % 6 {
                0 => view.insert_text(&"word ".repeat(1 + (next() % 35))),
                1 => view.enter(),
                2 => view.backspace(false),
                3 => view.page_break(),
                4 => {
                    let _ = view.undo();
                }
                _ => {
                    let _ = view.redo();
                }
            }
            verify_incremental_matches_full(&mut view, &mut host, &format!("rand-step-{step}"));
        }
    }

    #[test]
    fn story_flow_cache_reuses_headers_footers_footnotes_and_invalidates_cleanly() {
        use crate::{Note, Story};
        use office_core::model::{Kind, Origin, Paragraph, Run};
        use office_engine::display::Item;
        use office_engine::measure::FixedMeasurer;
        use office_engine::pos::{Path, Pos, Selection};

        let mut doc = Document::new(Kind::Word);
        let mut pkg = office_core::opc::Package::new();
        let main = "word/document.xml";
        pkg.put(
            main,
            b"<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body/></w:document>".to_vec(),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
        );
        let mut root_rels = office_core::opc::Relationships::default();
        root_rels.add(office_core::opc::rels::kind::OFFICE_DOCUMENT, main, false);
        pkg.put_rels("", &root_rels);

        let hdr_part = "word/header1.xml";
        let ftr_part = "word/footer1.xml";
        pkg.put(
            hdr_part,
            b"<w:hdr xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"/>".to_vec(),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml",
        );
        pkg.put(
            ftr_part,
            b"<w:ftr xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"/>".to_vec(),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml",
        );
        let mut main_rels = office_core::opc::Relationships::default();
        let r_hdr = main_rels.add("http://schemas.openxmlformats.org/officeDocument/2006/relationships/header", "header1.xml", false);
        let r_ftr = main_rels.add("http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer", "footer1.xml", false);
        pkg.put_rels(main, &main_rels);
        doc.package = Some(pkg);

        let mut sect_el = Element::new(ns::W, "sectPr");
        let mut hr = Element::new(ns::W, "headerReference");
        hr.set_attr(ns::W, "type", "default");
        hr.set_attr(ns::R, "id", &r_hdr);
        sect_el.push(hr);
        let mut fr = Element::new(ns::W, "footerReference");
        fr.set_attr(ns::W, "type", "default");
        fr.set_attr(ns::R, "id", &r_ftr);
        sect_el.push(fr);
        let mut doc_body = Element::new(ns::W, "body");
        doc_body.push(sect_el);
        let mut doc_origin = Element::new(ns::W, "document");
        doc_origin.push(doc_body);
        doc.origin = Origin::new(doc_origin);

        let mut fn_ref = Element::new(ns::W, "footnoteReference");
        fn_ref.set_attr(ns::W, "id", "1");
        let mut blocks = Vec::new();
        for i in 0..70 {
            let mut content = vec![Inline::Text(Run::new(format!(
                "Paragraph {i} with enough words to span multiple pages and exercise cached header, footer, and footnote flows."
            )))];
            if i == 10 {
                content.push(Inline::Raw { xml: fn_ref.clone() });
            }
            blocks.push(Block::Paragraph(Paragraph { content, ..Default::default() }));
        }
        doc.body = Body::Flow { blocks };

        let page_fld = Inline::Raw {
            xml: Element::new(ns::W, "fldSimple")
                .with_attr(ns::W, "instr", " PAGE ")
                .with_child(Element::new(ns::W, "r").with_child(Element::new(ns::W, "t").with_text("1"))),
        };
        let layer = crate::word_mut(&mut doc);
        layer.headers.push(Story {
            part: hdr_part.into(),
            kind: StoryKind::Header,
            blocks: vec![Block::Paragraph(Paragraph {
                content: vec![Inline::Text(Run::new("Report page ")), page_fld],
                ..Default::default()
            })],
        });
        layer.headers.push(Story {
            part: ftr_part.into(),
            kind: StoryKind::Footer,
            blocks: vec![Block::Paragraph(Paragraph::text("Static confidential footer"))],
        });
        layer.notes.push(Note {
            id: "1".into(),
            kind: NoteKind::Footnote,
            blocks: (0..4).map(|k| Block::Paragraph(Paragraph::text(format!("Footnote detail line {k}.")))).collect(),
        });

        let mut view = WordView::from_document(doc);
        let mut host = FixedMeasurer::default();
        verify_incremental_matches_full(&mut view, &mut host, "story-cache-init");
        assert!(view.page_count() >= 3);
        let h_misses_init = view.story_cache.header_misses;
        let n_misses_init = view.story_cache.note_misses;
        assert_eq!(h_misses_init, 2, "expected header + footer laid out once initially");
        assert_eq!(n_misses_init, 1, "expected footnote laid out once initially");

        // Dynamic PAGE field in header still renders distinct page numbers per page while height stays cached.
        let header_texts = |v: &mut WordView, h: &mut FixedMeasurer, page: usize| -> String {
            let p = v.paint(h, page);
            p.items
                .iter()
                .filter_map(|item| match item {
                    Item::Group { id: Some(id), items, .. } if id == "hf-dim" || id == "hf" => Some(items),
                    _ => None,
                })
                .flat_map(|items| items.iter())
                .filter_map(|item| match item {
                    Item::Text { text, .. } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("")
        };
        assert!(header_texts(&mut view, &mut host, 0).contains("Report page 1"));
        assert!(header_texts(&mut view, &mut host, 1).contains("Report page 2"));
        assert!(header_texts(&mut view, &mut host, 2).contains("Report page 3"));

        // Body edits that force repagination must reuse cached header/footer/footnote flows (zero new misses).
        view.set_selection(Selection::caret(Pos::new(Path::top(5), 0)));
        view.enter();
        view.insert_text(&"repaginating body text ".repeat(30));
        verify_incremental_matches_full(&mut view, &mut host, "story-cache-after-body-edit");
        assert_eq!(view.story_cache.header_misses, h_misses_init, "body edit must reuse cached header/footer heights");
        assert_eq!(view.story_cache.note_misses, n_misses_init, "body edit must reuse cached footnote flow");

        // Editing the header invalidates its cached height and matches paginate_full.
        assert!(view.edit_header_footer(0, StoryKind::Header));
        for _ in 0..5 {
            view.enter();
            view.insert_text("Extra header line");
        }
        view.exit_header_footer();
        verify_incremental_matches_full(&mut view, &mut host, "story-cache-after-header-edit");
        assert!(view.story_cache.header_misses > h_misses_init, "header edit must invalidate header cache");
        assert_eq!(view.story_cache.note_misses, n_misses_init, "header edit must not invalidate footnote cache");

        // Editing the footnote invalidates its cached flow and matches paginate_full.
        let n_before = view.story_cache.note_misses;
        view.story = crate::view::StoryId::Note(0);
        view.set_selection(Selection::caret(Pos::start()));
        for _ in 0..6 {
            view.enter();
            view.insert_text("Expanded footnote line");
        }
        view.exit_header_footer();
        verify_incremental_matches_full(&mut view, &mut host, "story-cache-after-note-edit");
        assert!(view.story_cache.note_misses > n_before, "note edit must invalidate note cache");

        // Font change clears both caches.
        let (h_before_font, n_before_font) = (view.story_cache.header_misses, view.story_cache.note_misses);
        view.fonts_changed();
        verify_incremental_matches_full(&mut view, &mut host, "story-cache-after-fonts-changed");
        assert!(view.story_cache.header_misses > h_before_font);
        assert!(view.story_cache.note_misses > n_before_font);

        // Margin/page-setup change clears caches and re-lays out at the new text width.
        let (h_before_ps, n_before_ps) = (view.story_cache.header_misses, view.story_cache.note_misses);
        view.set_page_setup(&|s| {
            s.margin_left = office_core::units::Emu::from_inches(1.5);
            s.margin_right = office_core::units::Emu::from_inches(1.5);
        });
        verify_incremental_matches_full(&mut view, &mut host, "story-cache-after-page-setup");
        assert!(view.story_cache.header_misses > h_before_ps);
        assert!(view.story_cache.note_misses > n_before_ps);

        // Adding a built-in style clears caches cleanly.
        let (h_before_style, n_before_style) = (view.story_cache.header_misses, view.story_cache.note_misses);
        view.set_selection(Selection::caret(Pos::new(Path::top(0), 0)));
        view.set_style("Heading1");
        verify_incremental_matches_full(&mut view, &mut host, "story-cache-after-style");
        assert!(view.story_cache.header_misses > h_before_style);
        assert!(view.story_cache.note_misses > n_before_style);
    }

    #[test]
    fn endnote_pagination_reuses_slices_and_matches_full_across_edits() {
        use crate::Note;
        use office_core::model::{Kind, Paragraph, Run};
        use office_engine::measure::FixedMeasurer;
        use office_engine::pos::{Path, Pos, Selection};

        let mut doc = Document::new(Kind::Word);
        let mut blocks = Vec::new();
        for i in 0..90 {
            let mut content = vec![Inline::Text(Run::new(format!(
                "Body paragraph {i}: enough text across lines so the document has several body pages before trailing endnotes."
            )))];
            if i == 10 || i == 30 || i == 60 {
                let id = match i {
                    10 => "1",
                    30 => "2",
                    _ => "3",
                };
                let mut en_ref = Element::new(ns::W, "endnoteReference");
                en_ref.set_attr(ns::W, "id", id);
                content.push(Inline::Raw { xml: en_ref });
            }
            if i == 40 {
                content.push(Inline::Break { kind: office_core::model::BreakKind::Page, origin: Default::default() });
            }
            blocks.push(Block::Paragraph(Paragraph { content, ..Default::default() }));
        }
        doc.body = Body::Flow { blocks };

        let layer = crate::word_mut(&mut doc);
        for (id, lines) in [("1", 25), ("2", 30), ("3", 25)] {
            layer.notes.push(Note {
                id: id.into(),
                kind: NoteKind::Endnote,
                blocks: (0..lines)
                    .map(|k| Block::Paragraph(Paragraph::text(format!("Endnote {id} line {k}: detailed citation text."))))
                    .collect(),
            });
        }

        let mut view = WordView::from_document(doc);
        let mut host = FixedMeasurer::default();
        verify_incremental_matches_full(&mut view, &mut host, "endnote-init");
        let init_pages = view.page_count();
        assert!(init_pages >= 5, "expected body + trailing endnote pages, got {init_pages}");
        let note_misses_init = view.story_cache.note_misses;
        assert_eq!(note_misses_init, 3);

        // 1. Edit in the middle of the body (triggers repagination + convergence) -> endnote slices reused, 0 note misses.
        let reuses_before = view.pagination_cache.endnote_slice_reuses;
        view.set_selection(Selection::caret(Pos::new(Path::top(20), 0)));
        view.enter();
        view.insert_text("Inserted line in middle of document");
        verify_incremental_matches_full(&mut view, &mut host, "endnote-mid-body-edit");
        assert_eq!(view.story_cache.note_misses, note_misses_init, "body edit must not re-layout endnote flows");
        assert!(view.pagination_cache.endnote_slice_reuses > reuses_before, "converged body edit should reuse endnote slices");

        // 2. Insert a page break early (adds a full page) -> matches full with 0 note re-layouts.
        view.set_selection(Selection::caret(Pos::new(Path::top(5), 0)));
        view.page_break();
        verify_incremental_matches_full(&mut view, &mut host, "endnote-add-page");
        assert_eq!(view.story_cache.note_misses, note_misses_init);

        // 3. Undo the page break (removes a page) -> matches full with 0 note re-layouts.
        assert!(view.undo());
        verify_incremental_matches_full(&mut view, &mut host, "endnote-remove-page");
        assert_eq!(view.story_cache.note_misses, note_misses_init);

        // 4. Add lines on the last body page (changes remaining room on last body page) -> matches full with 0 note re-layouts.
        let last_block = (view.body_block_count() - 1) as u32;
        view.set_selection(Selection::caret(Pos::new(Path::top(last_block), 0)));
        for step in 0..6 {
            view.enter();
            view.insert_text(&format!("Tail expansion line {step} on the final body page."));
            verify_incremental_matches_full(&mut view, &mut host, &format!("endnote-last-page-grow-{step}"));
        }
        assert_eq!(view.story_cache.note_misses, note_misses_init, "growing last body page must still reuse cached endnote flows");

        // 5. Remove lines on the last body page -> matches full with 0 note re-layouts.
        for step in 0..6 {
            assert!(view.undo());
            verify_incremental_matches_full(&mut view, &mut host, &format!("endnote-last-page-shrink-{step}"));
        }
        assert_eq!(view.story_cache.note_misses, note_misses_init);

        // 6. Remove an endnote reference from the body (delete block containing ref "2") -> rebuilds endnotes cleanly.
        let block_with_ref2 = view
            .body()
            .iter()
            .position(|b| matches!(b, Block::Paragraph(p) if p.content.iter().any(|i| matches!(i, Inline::Raw { xml } if xml.attr_ns(ns::W, "id") == Some("2")))))
            .expect("block with endnote ref 2");
        view.delete_blocks(&[], block_with_ref2 as u32, block_with_ref2 as u32).unwrap();
        verify_incremental_matches_full(&mut view, &mut host, "endnote-ref-removed");
        assert_eq!(view.story_cache.note_misses, note_misses_init + 1, "only the endnote that got a new number is laid out again");

        // 7. Undo restoring the endnote reference -> matches full.
        assert!(view.undo());
        verify_incremental_matches_full(&mut view, &mut host, "endnote-ref-restored");

        // 8. Edit endnote text directly -> invalidates that endnote's flow cache and matches full.
        view.story = crate::view::StoryId::Note(0);
        view.set_selection(Selection::caret(Pos::start()));
        for _ in 0..8 {
            view.enter();
            view.insert_text("Newly added endnote line");
        }
        view.exit_header_footer();
        verify_incremental_matches_full(&mut view, &mut host, "endnote-text-edited");
        assert!(view.story_cache.note_misses > note_misses_init, "editing endnote text must invalidate its cached flow");
    }

    /// 90 body paragraphs, each referencing the note `id` of `kind` listed for it in `refs` at
    /// its end. Every note is `lines` paragraphs long.
    fn note_ref_view(kind: NoteKind, refs: &[(usize, &str)], lines: usize) -> WordView {
        use crate::Note;
        use office_core::model::{Kind, Paragraph, Run};

        let local = if kind == NoteKind::Endnote { "endnoteReference" } else { FOOTNOTE };
        let mut doc = Document::new(Kind::Word);
        let blocks = (0..90)
            .map(|i| {
                let mut content = vec![Inline::Text(Run::new(format!(
                    "Body paragraph {i}: enough text across lines so the document has several body pages before trailing notes."
                )))];
                if let Some((_, id)) = refs.iter().find(|(at, _)| *at == i) {
                    let mut r = Element::new(ns::W, local);
                    r.set_attr(ns::W, "id", *id);
                    content.push(Inline::Raw { xml: r });
                }
                Block::Paragraph(Paragraph { content, ..Default::default() })
            })
            .collect();
        doc.body = Body::Flow { blocks };
        let layer = crate::word_mut(&mut doc);
        for (_, id) in refs {
            layer.notes.push(Note {
                id: id.to_string(),
                kind,
                blocks: (0..lines)
                    .map(|k| Block::Paragraph(Paragraph::text(format!("Note {id} line {k}: detailed citation text."))))
                    .collect(),
            });
        }
        WordView::from_document(doc)
    }

    /// Selects the note reference at the end of body paragraph `block` and types `x` over it,
    /// which leaves the paragraph's height and line breaks as they were.
    fn replace_note_ref(view: &mut WordView, block: u32) {
        use office_engine::pos::{Path, Pos, Selection};
        let Some(Block::Paragraph(p)) = view.body().get(block as usize) else { panic!("paragraph {block}") };
        let at: u32 = p.content.iter().take_while(|i| !matches!(i, Inline::Raw { .. })).map(office_engine::text::inline_len).sum();
        let mark = p.content.iter().find(|i| matches!(i, Inline::Raw { .. })).map_or(0, office_engine::text::inline_len);
        let geometry = |view: &WordView| match &view.sections[0].flow.blocks[block as usize] {
            BlockBox::Para(b) => (b.layout.height, b.layout.lines.iter().map(|l| (l.top, l.height, l.ends)).collect::<Vec<_>>()),
            _ => panic!("paragraph {block} box"),
        };
        let before = geometry(view);
        view.set_selection(Selection { anchor: Pos::new(Path::top(block), at), focus: Pos::new(Path::top(block), at + mark) });
        view.insert_text("x");
        view.layout(&mut office_engine::measure::FixedMeasurer::default());
        assert_eq!(geometry(view), before, "replacing the reference must keep paragraph {block}'s geometry");
    }

    /// The notes on the pages, in order, without repeats from a note continuing.
    fn page_notes(view: &WordView, endnotes: bool) -> Vec<usize> {
        let mut out: Vec<usize> = Vec::new();
        for page in &view.pages {
            for slice in if endnotes { &page.endnotes } else { &page.footnotes } {
                if out.last() != Some(&slice.note) {
                    out.push(slice.note);
                }
            }
        }
        out
    }

    #[test]
    fn replacing_an_endnote_reference_in_place_drops_the_endnote() {
        use office_engine::measure::FixedMeasurer;
        use office_engine::pos::{Path, Pos, Selection};

        let mut view = note_ref_view(NoteKind::Endnote, &[(10, "1"), (30, "2"), (60, "3")], 12);
        let mut host = FixedMeasurer::default();
        verify_incremental_matches_full(&mut view, &mut host, "endnote-in-place-init");
        assert_eq!(page_notes(&view, true), [0, 1, 2]);

        replace_note_ref(&mut view, 30);
        verify_incremental_matches_full(&mut view, &mut host, "endnote-in-place-replaced");
        assert_eq!(page_notes(&view, true), [0, 2], "endnote 2 must be gone once its reference is");

        // Later edits that repaginate update only their own blocks' endnote references.
        for step in 0..3 {
            view.set_selection(Selection::caret(Pos::new(Path::top(5), 0)));
            view.enter();
            view.insert_text(&format!("Inserted paragraph {step} near the top."));
            verify_incremental_matches_full(&mut view, &mut host, &format!("endnote-in-place-later-edit-{step}"));
            assert_eq!(page_notes(&view, true), [0, 2]);
        }
    }

    #[test]
    fn replacing_the_last_endnote_reference_in_place_removes_the_endnotes() {
        use office_engine::measure::FixedMeasurer;
        use office_engine::pos::{Path, Pos, Selection};

        let mut view = note_ref_view(NoteKind::Endnote, &[(30, "1")], 40);
        let mut host = FixedMeasurer::default();
        verify_incremental_matches_full(&mut view, &mut host, "last-endnote-init");
        assert_eq!(page_notes(&view, true), [0]);
        let with_endnote = view.page_count();

        replace_note_ref(&mut view, 30);
        verify_incremental_matches_full(&mut view, &mut host, "last-endnote-replaced");
        assert!(page_notes(&view, true).is_empty(), "no endnote is referenced any more");
        assert!(view.page_count() < with_endnote, "the endnote's pages must go");

        view.set_selection(Selection::caret(Pos::new(Path::top(5), 0)));
        view.enter();
        view.insert_text("Inserted paragraph near the top.");
        verify_incremental_matches_full(&mut view, &mut host, "last-endnote-later-edit");
        assert!(page_notes(&view, true).is_empty());

        for step in 0..2 {
            assert!(view.undo());
            verify_incremental_matches_full(&mut view, &mut host, &format!("last-endnote-later-edit-undone-{step}"));
            assert!(page_notes(&view, true).is_empty());
        }

        // Undoing the replacement brings the reference, and its endnote, back.
        assert!(view.undo());
        verify_incremental_matches_full(&mut view, &mut host, "last-endnote-restored");
        assert_eq!(page_notes(&view, true), [0]);
    }

    #[test]
    fn replacing_a_footnote_reference_in_place_drops_the_footnote() {
        use office_engine::measure::FixedMeasurer;
        use office_engine::pos::{Path, Pos, Selection};

        let mut view = note_ref_view(NoteKind::Footnote, &[(10, "1"), (30, "2"), (60, "3")], 12);
        let mut host = FixedMeasurer::default();
        verify_incremental_matches_full(&mut view, &mut host, "footnote-in-place-init");
        assert_eq!(page_notes(&view, false), [0, 1, 2]);

        replace_note_ref(&mut view, 30);
        verify_incremental_matches_full(&mut view, &mut host, "footnote-in-place-replaced");
        assert_eq!(page_notes(&view, false), [0, 2], "footnote 2 must be gone once its reference is");

        view.set_selection(Selection::caret(Pos::new(Path::top(5), 0)));
        view.enter();
        view.insert_text("Inserted paragraph near the top.");
        verify_incremental_matches_full(&mut view, &mut host, "footnote-in-place-later-edit");
        assert_eq!(page_notes(&view, false), [0, 2]);

        for step in 0..2 {
            assert!(view.undo());
            verify_incremental_matches_full(&mut view, &mut host, &format!("footnote-in-place-later-edit-undone-{step}"));
            assert_eq!(page_notes(&view, false), [0, 2]);
        }
        assert!(view.undo());
        verify_incremental_matches_full(&mut view, &mut host, "footnote-in-place-restored");
        assert_eq!(page_notes(&view, false), [0, 1, 2]);
    }

    #[test]
    fn a_tables_header_rows_repeat_on_each_page_it_goes_on() {
        use super::super::StoryId;
        use office_core::model::{Cell, Kind, Paragraph, Row, Table};
        use office_engine::display::Item;
        use office_engine::measure::FixedMeasurer;
        use office_engine::pos::{Path, Pos, Selection};

        let row = |text: String, header| Row { cells: vec![Cell::text(text)], header, ..Default::default() };
        let mut rows = vec![row("Name".into(), true), row("Unit".into(), true)];
        rows.extend((0..150).map(|i| row(format!("Row {i}"), false)));
        let mut doc = Document::new(Kind::Word);
        doc.body = Body::Flow {
            blocks: vec![
                Block::Paragraph(Paragraph::text("Before")),
                Block::Table(Table { rows, columns: vec![Default::default()], ..Default::default() }),
                Block::Paragraph(Paragraph::text("After")),
            ],
        };
        let mut v = WordView::from_document(doc);
        let mut host = FixedMeasurer::default();
        verify_incremental_matches_full(&mut v, &mut host, "initial");
        assert!(v.page_count() > 2);

        let mut drawn = Vec::new();
        for page in 0..v.page_count() {
            let texts: Vec<(String, f64)> = v
                .paint(&mut host, page)
                .items
                .into_iter()
                .filter_map(|i| if let Item::Text { text, y, .. } = i { Some((text, y)) } else { None })
                .collect();
            let names: Vec<&str> = texts.iter().map(|t| t.0.as_str()).filter(|t| *t != "Before").collect();
            assert_eq!(names[..2], ["Name", "Unit"], "page {page}");
            assert!(texts.windows(2).all(|w| w[1].1 > w[0].1), "page {page} draws its rows one under another");
            assert!(texts.iter().all(|t| t.1 < v.pages[page].notes_bottom), "page {page} stays above its margin");
            drawn.extend(names[2..].iter().map(|t| t.to_string()));
        }
        let mut all: Vec<String> = (0..150).map(|i| format!("Row {i}")).collect();
        all.push("After".into());
        assert_eq!(drawn, all, "every row once");

        // A click on a repeated row isn't a click on the page's header, and lands in the row it repeats.
        let y = v.pages[1].body_y - 3.0;
        assert_eq!(v.in_header_footer(1, y), None);
        let at = v.hit(&mut host, 1, v.pages[1].body_x + 10.0, y).unwrap();
        assert_eq!(at.path.0[..2], [1, 1], "the second header row");

        // Typing above the table and in a header row keeps the pages as a full layout has them.
        for path in [Path::top(0), Path(vec![1, 0, 0, 0]), Path(vec![1, 80, 0, 0]), Path::top(2)] {
            v.set_selection(Selection::caret(Pos::new(path.clone(), 0)));
            v.insert_text(&"longer text that wraps in the cell ".repeat(6));
            verify_incremental_matches_full(&mut v, &mut host, &format!("typed at {path:?}"));
        }
        assert_eq!(v.story, StoryId::Body);
    }

    /// Sections of the given numbers of paragraphs, each after the first continuous.
    fn continuous_doc(sections: &[usize]) -> WordView {
        use office_core::model::{Kind, Origin, Paragraph};
        let sect = || {
            let mut el = Element::new(ns::W, "sectPr");
            el.push(Element::new(ns::W, "type").with_attr(ns::W, "val", "continuous"));
            el
        };
        let mut doc = Document::new(Kind::Word);
        let mut blocks = Vec::new();
        for (si, &n) in sections.iter().enumerate() {
            for i in 0..n {
                let mut p =
                    Paragraph::text(format!("Section {si}, paragraph {i}: enough text to wrap across a couple of lines of the page."));
                if i + 1 == n && si + 1 < sections.len() {
                    p.origin = Origin::new(Element::new(ns::W, "p").with_child(Element::new(ns::W, "pPr").with_child(sect())));
                }
                blocks.push(Block::Paragraph(p));
            }
        }
        doc.body = Body::Flow { blocks };
        doc.origin = Origin::new(Element::new(ns::W, "document").with_child(Element::new(ns::W, "body").with_child(sect())));
        WordView::from_document(doc)
    }

    #[test]
    fn a_continuous_section_goes_on_under_the_one_before() {
        use office_engine::measure::FixedMeasurer;
        use office_engine::pos::{Path, Pos, Selection};

        let mut host = FixedMeasurer::default();
        let mut v = continuous_doc(&[3, 4, 2]);
        v.layout(&mut host);
        assert_eq!(v.page_count(), 1);
        let parts: Vec<PagePart> = v.pages[0].parts().collect();
        assert_eq!(parts.iter().map(|p| p.section).collect::<Vec<_>>(), [0, 1, 2]);
        for pair in parts.windows(2) {
            assert_eq!(pair[1].body_y, pair[0].body_y + pair[0].bottom - pair[0].top);
        }
        // Every paragraph's text is drawn once, and clicking where a caret shows puts it back there.
        for block in 0..9 {
            v.set_selection(Selection::caret(Pos::new(Path::top(block), 3)));
            let (page, x, y, h) = v.overlay(&mut host).caret.unwrap();
            assert_eq!(v.hit(&mut host, page, x, y + h / 2.0), Some(Pos::new(Path::top(block), 3)));
        }
        assert_eq!(v.page_block_range(0, 0), Some((0, 9)));

        // Edits that move a later section, grow it onto new pages, or push its start to one.
        let mut v = continuous_doc(&[8, 60, 5, 90, 3]);
        verify_incremental_matches_full(&mut v, &mut host, "initial");
        assert!(v.pages.iter().any(|p| !p.more.is_empty()) && v.page_count() >= 3);
        for (step, block) in [2u32, 30, 70, 80, 165, 2, 2, 60, 66, 1].into_iter().enumerate() {
            v.set_selection(Selection::caret(Pos::new(Path::top(block), 5)));
            v.insert_text("a longer stretch of text that wraps onto another line of the page, and then one more ");
            verify_incremental_matches_full(&mut v, &mut host, &format!("typed, step {step}"));
            v.enter();
            verify_incremental_matches_full(&mut v, &mut host, &format!("return, step {step}"));
        }
        for step in 0..12 {
            v.undo();
            verify_incremental_matches_full(&mut v, &mut host, &format!("undo {step}"));
        }
    }

    #[test]
    fn a_continuous_section_that_doesnt_fit_starts_a_page() {
        use office_engine::measure::FixedMeasurer;

        let mut host = FixedMeasurer::default();
        // Longer and longer first sections, so the second starts at every place down the page.
        for n in 1..60 {
            let mut v = continuous_doc(&[n, 6]);
            v.layout(&mut host);
            for p in &v.pages {
                for part in p.parts() {
                    assert!(part.content_bottom > part.top, "{n}: nothing of section {} on its page", part.section);
                    assert!(part.body_y + part.content_bottom - part.top <= p.notes_bottom + 0.02, "{n}: runs off the page");
                }
            }
            let drawn: f64 = v.pages.iter().flat_map(Page::parts).map(|p| p.bottom - p.top).sum();
            let laid_out: f64 = v.sections.iter().map(|s| s.flow.height).sum();
            assert!((drawn - laid_out).abs() < 0.01, "{n}: {drawn} of {laid_out} drawn");
        }
    }

    #[test]
    fn a_table_in_a_continuous_section_repeats_its_header_rows() {
        use office_core::model::{Cell, Paragraph, Row, Table};
        use office_engine::measure::FixedMeasurer;
        use office_engine::pos::{Path, Pos, Selection};

        let mut host = FixedMeasurer::default();
        let mut v = continuous_doc(&[5, 4, 3]);
        let row = |i: usize| Row { cells: vec![Cell::text(format!("Row {i}"))], header: i == 0, ..Default::default() };
        let table = Table { rows: (0..120).map(row).collect(), columns: vec![Default::default()], ..Default::default() };
        let Body::Flow { blocks } = &mut v.doc.body else { unreachable!() };
        blocks.insert(6, Block::Table(table));
        blocks.insert(6, Block::Paragraph(Paragraph::text("Above")));
        let mut v = WordView::from_document(v.doc);
        verify_incremental_matches_full(&mut v, &mut host, "initial");
        assert!(v.pages[0].repeat.is_none() && v.pages[0].more.len() == 1);
        assert!(v.pages[1].repeat.is_some());
        for path in [Path::top(0), Path(vec![7, 60, 0, 0]), Path::top(11)] {
            v.set_selection(Selection::caret(Pos::new(path.clone(), 0)));
            v.insert_text(&"longer text that wraps ".repeat(8));
            verify_incremental_matches_full(&mut v, &mut host, &format!("typed at {path:?}"));
        }
    }
}
