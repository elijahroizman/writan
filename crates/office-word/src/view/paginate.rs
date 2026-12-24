//! Cutting each section's flow into pages: lines and table rows fill a page's body, and a page
//! ends early for a page break, to keep a heading with what follows it, or to avoid a
//! paragraph's first or last line alone on a page (widow and orphan control).
//!
//! A section with columns of text is cut into columns the same way, each one a page of its own
//! here (a [`Slot`]) that `joins` the page before it, as a continuous section does; footnotes go
//! at the foot of their column. Before a continuous section break, the last page's columns are
//! made level ([`balance_last_page`]).
//!
//! What floats goes on its page as that fills ([`super::units`]): a page is filled again when something
//! turns out to go above text that's on it already.
//!
//! Each pagination pass records per-page checkpoints (`PaginationCache`) so body edits only
//! build units for and repaginate the dirty span, reusing unchanged prefix pages and stopping as
//! soon as a downstream page boundary converges with the previous pagination.

use std::collections::HashMap;

use office_core::model::{Block, Body, Document, Inline};
use office_core::xml::{ns, Element};
use office_engine::floats::{self, Column};
use office_engine::flow::{cap_beside, BlockBox, FlowLayout};
use office_engine::measure::Measurer;
use office_engine::para::Gap;

use super::resolve::emu_px;
use super::units::*;
use super::{NoteSlice, Page, PagePart, SectionFlow, WordView, NOTE_SEPARATOR};
use crate::sections::Section;
use crate::{word, NoteKind, StoryKind};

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
    /// How wide the first of those was laid out before this page ([`super::note_widths`]).
    pub(crate) widths: Vec<(f64, f64)>,
    /// Footnote carry leaving this page.
    pub(crate) carry_out: Vec<(usize, f64)>,
    /// The tables that float and go on in this page from the one before, and in the next from this one.
    pub(crate) going_in: Vec<Going>,
    pub(crate) going_out: Vec<Going>,
    /// See [`Spot`].
    pub(crate) spot_out: Option<Spot>,
    /// The least place in the flow for it.
    pub(crate) least: f64,
    pub(crate) least_out: f64,
    /// What the page's header could show from the text before the page.
    pub(crate) refs: String,
    /// The page was filled again: something on it was in the way of text before it.
    pub(crate) again: bool,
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
    /// What was in the way on the last page of each section, for one that goes on under it.
    placed: Vec<Vec<InWay>>,
    /// The drawings on the first page of each section that goes on under another, which can be over that
    /// one's text.
    over: Vec<Vec<InWay>>,
    /// Those of them that are in the way of the text of a section before.
    pub(crate) later: Vec<Later>,
    /// How often the pages were made again to find those.
    steps: usize,
    /// Whether each section has drawings that go along with its text, and reach into the section before on a page the two
    /// share: where they go depends on the text there.
    loose: Vec<bool>,
    /// The pages as paginated, each showing one section, when some page shows several.
    split_pages: Option<Vec<Page>>,
    pub(crate) endnotes: Option<CachedEndnotes>,
    /// Sparse sorted `(top_level_block_idx, endnote_indices)` for incremental endnote-reference updates.
    pub(crate) block_endnote_refs: Vec<(u32, Vec<usize>)>,
    pub(crate) endnote_refs_valid: bool,
    /// How many columns were filled, some of them more than once.
    #[cfg(test)]
    pub(crate) filled: usize,
    #[cfg(test)]
    pub(crate) endnote_slice_reuses: usize,
    #[cfg(test)]
    pub(crate) endnote_slice_rebuilds: usize,
}

/// What the sections after this one put in the way of its text on a page they share: the section, which of
/// its pages, the drawings, and the last section one of those is from.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Later {
    si: usize,
    page: usize,
    drawings: Vec<InWay>,
    from: usize,
}

impl PaginationCache {
    /// Whether `later` still holds after an edit: nothing changed up to the first page of the last section it comes
    /// from.
    fn later_stands(&self, dirty: &[SectionDirty]) -> bool {
        if self.later.is_empty() {
            return true;
        }
        let last = self.later.iter().map(|l| l.from).max().unwrap_or(0);
        if last >= dirty.len().min(self.section_page_counts.len()) {
            return false;
        }
        let from: usize = self.section_page_counts[..last].iter().sum();
        let first = self.pages[from..from + self.section_page_counts[last]].iter().take_while(|cp| cp.slot.1 == 0);
        let read = first.map(|cp| cp.max_block_read).max().unwrap_or(usize::MAX);
        dirty[..last].iter().all(|d| matches!(d, SectionDirty::Clean))
            && match &dirty[last] {
                SectionDirty::Clean => true,
                SectionDirty::Partial { dirty_lo, .. } => read < *dirty_lo,
            }
    }

    /// Whether body blocks `from..to` are on a page that was filled again, or were tried in a column
    /// before the one they're in, by the first block of each section, and whether its blocks are placed as
    /// their columns fill. How the lines broke there counts too, so they can't just be swapped.
    pub(crate) fn tried_elsewhere(&self, sections: &[(u32, bool)], (from, to): (u32, u32)) -> bool {
        // Nor can the text before a section whose drawings go along with it, over that: they keep clear of its lines as
        // long as those are. And what's in the way of the section before can have been so in other places at first.
        let loose = self.loose.iter().zip(sections).any(|(loose, s)| *loose && from < s.0);
        let last = self.later.iter().map(|l| l.from + 1).max().unwrap_or(0);
        if loose || self.steps > 1 && sections.get(last).is_none_or(|s| from < s.0) {
            return true;
        }
        let mut pages = self.pages.iter();
        sections.iter().zip(&self.section_page_counts).any(|((first, placing), n)| {
            let holds = |a: usize, b: usize| first + (a as u32) < to && first + b as u32 >= from;
            let on = |p: &PageCheckpoint| {
                *placing && (p.again && holds(p.start_block, p.max_block_read) || holds(p.next_block, p.max_block_read))
            };
            pages.by_ref().take(*n).filter(|p| on(p)).count() > 0
        })
    }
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
/// its numbers afresh, or on an odd or an even page. Odd and even pages go by it, as in Word.
fn next_shown(pages: &[Page], si: usize, section: &Section, joins: bool) -> u32 {
    // Whose page the last one is: what goes on it, in its next column or under it, joins it.
    let own = pages.iter().rev().find(|p| !p.joins).is_some_and(|p| p.section == si);
    match pages.last() {
        Some(p) if joins => p.shown,
        Some(p) if own => p.shown + 1,
        last => {
            let next = section.page_start.unwrap_or(last.map_or(0, |p| p.shown) + 1);
            next + u32::from(last.is_some() && starts_on(section).is_some_and(|odd| next % 2 != odd))
        }
    }
}

/// What the number of a section's first page is by twos: 1 for an odd page, 0 for an even one.
fn starts_on(section: &Section) -> Option<u32> {
    match section.start.as_str() {
        "oddPage" => Some(1),
        "evenPage" => Some(0),
        _ => None,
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
    let y = on_page.iter().map(|p| p.body_y + (p.bottom.max(p.content_bottom) - p.top).max(0.0)).fold(f64::NEG_INFINITY, f64::max);
    let bottom = on_page.iter().map(|p| p.notes_bottom - notes_height(p)).fold(f64::INFINITY, f64::min);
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

/// Puts an empty page before a section that starts on an odd or an even page when the one before it has a
/// number of the same kind, as Word prints it.
fn add_blanks(pages: Vec<Page>, view: &WordView) -> Vec<Page> {
    let mut out: Vec<Page> = Vec::with_capacity(pages.len());
    for mut p in pages {
        let starts = |last: &&Page| last.last_part().section != p.section && starts_on(&view.sections[p.section].section).is_some();
        if let Some(last) = out.last().filter(starts).filter(|last| last.shown % 2 == p.shown % 2) {
            let part = last.last_part();
            out.push(Page {
                section: part.section,
                number: last.number + 1,
                shown: last.shown + 1,
                top: part.bottom,
                bottom: part.bottom,
                content_bottom: part.bottom,
                repeat: None,
                lead: 0.0,
                header: None,
                footer: None,
                footnotes: Vec::new(),
                endnotes: Vec::new(),
                more: Vec::new(),
                blank: true,
                ..last.clone()
            });
        }
        p.number = out.last().map_or(1, |l| l.number + 1);
        out.push(p);
    }
    out
}

/// Per-section dirty hint from `WordView::layout_inner` for incremental pagination.
#[derive(Clone, Debug)]
pub(crate) enum SectionDirty {
    Clean,
    Partial { dirty_lo: usize, dirty_hi: usize, delta: isize, old_height: f64 },
}

/// Adds to `out` the stretches of `pending` (notes, each from where it continues) that fit in `room` in the
/// column at `x`, `w` wide, after what's on `pages` and in `out`, in order; the rest stays in `pending`.
/// With `force`, the first is placed whole even when not even its first line fits, so a page always takes
/// something.
#[allow(clippy::too_many_arguments)]
fn place_notes(
    view: &mut WordView,
    host: &mut dyn Measurer,
    pages: &[Page],
    (x, w): (f64, f64),
    pending: &mut Vec<(usize, f64)>,
    mut room: f64,
    force: bool,
    out: &mut Vec<NoteSlice>,
) {
    let queue = std::mem::take(pending);
    for (k, &(note, from)) in queue.iter().enumerate() {
        let slice = |bottom: f64| NoteSlice { note, top: from, bottom, x, width: w };
        let mut widths = if from > 0.01 { super::note_widths(pages, out, note) } else { Vec::new() };
        if widths.last().is_none_or(|l| l.1 != w) {
            widths.push((if widths.is_empty() { 0.0 } else { from }, w));
        }
        let Some(size) = view.note_across(host, note, &widths) else {
            out.push(slice(from));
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
                return;
            }
        };
        out.push(slice(cut));
        room -= cut - from;
        if cut < height - 0.01 {
            pending.push((note, cut));
            pending.extend_from_slice(&queue[k + 1..]);
            return;
        }
    }
}

fn slices_height(slices: &[NoteSlice]) -> f64 {
    slices.iter().map(|s| s.bottom - s.top).sum()
}

/// The room a page's footnotes take, with the line above them: that of their tallest column.
fn notes_height(p: &Page) -> f64 {
    let columns = p.footnotes.chunk_by(|a, b| a.x == b.x).map(slices_height);
    columns.reduce(f64::max).map_or(0.0, |h| h + NOTE_SEPARATOR)
}

fn carry_eq(a: &[(usize, f64)], b: &[(usize, f64)]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|((na, fa), (nb, fb))| na == nb && (fa - fb).abs() < 1e-6)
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
    head: Option<f64>,
) -> Option<(f64, f64)> {
    let WordView { sections, doc, .. } = &*view;
    let BlockBox::Table(t) = sections[si].flow.blocks.get(first.block)? else { return None };
    let headers = t.rows.iter().take_while(|r| r.header).count();
    let row = first.row?;
    if headers == 0 || t.anchor.is_some() || row < headers {
        return None;
    }
    let (y, height) = (t.y, head.unwrap_or_else(|| t.rows[..headers].iter().map(|r| r.height).sum()));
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

pub(super) fn doc_blocks(doc: &Document) -> &[Block] {
    match &doc.body {
        Body::Flow { blocks } => blocks,
        _ => &[],
    }
}

/// Notes which of a section's tables float.
fn find_floats(flow: &mut FlowLayout) {
    if flow.may_float {
        let floats = flow.blocks.iter().enumerate().filter(|(_, b)| matches!(b, BlockBox::Table(t) if t.anchor.is_some()));
        flow.floats = floats.map(|(i, _)| i).collect();
    }
}

/// How many of the section's last columns ended where they started, at `at`. Those on a page it shares
/// (`under`) don't count: they have less room. Nor do those that a table goes on in, which ends.
fn empty_before(columns: &[PageCheckpoint], at: (usize, usize), under: bool) -> usize {
    let whole = |c: &PageCheckpoint| c.is_body_page && c.going_in.is_empty() && !(under && c.slot.1 == 0);
    let empty = |c: &&PageCheckpoint| whole(c) && (c.start_block, c.start_sub) == at && (c.next_block, c.next_sub) == at;
    columns.iter().rev().take_while(empty).count()
}

/// Whether section `si`'s columns end level on its last page: when the section after it goes on
/// under it (a continuous break), as in Word. The document's last section's columns don't.
fn balances(view: &WordView, si: usize) -> bool {
    let (Some(this), Some(next)) = (view.sections.get(si), view.sections.get(si + 1)) else { return false };
    let paper = |s: &Section| (s.page_width, s.page_height);
    this.section.column_boxes().len() > 1 && next.section.start == "continuous" && paper(&next.section) == paper(&this.section)
}

/// The headers and footers a section's pages can have, by kind: (`default`, `first`, `even`).
type Stories = [Vec<(String, usize)>; 2];

/// Cuts a section into its pages, a column at a time.
struct Cutter<'a> {
    view: &'a mut WordView,
    host: &'a mut dyn Measurer,
    si: usize,
    /// The document's footnotes, by id.
    ids: &'a HashMap<String, usize>,
    section: Section,
    stories: Stories,
    /// Its columns of text: each one's left edge from the margin, and width.
    columns: Vec<(f64, f64)>,
    /// The columns its footnotes go in when that's across the page, on the paper, and the room they have on
    /// the page that's being filled.
    across: Vec<(f64, f64)>,
    reserve: f64,
    /// Where the text can start and end on that page, for its header and footer as they are there, when they show
    /// text from the page, and how often that has changed.
    heads: Option<(f64, f64)>,
    head_tries: u32,
    /// What its header could show from the text before it ([`WordView::style_refs_before`]).
    before: String,
    /// The last block that was looked at for that page, however often it's filled.
    read: usize,
    total: usize,
    pages: Vec<Page>,
    checkpoints: Vec<PageCheckpoint>,
    /// Its first page.
    from: usize,
    /// The room its first page has under the section before, unless it turns out not to fit there, and
    /// what's in the way on that page.
    under: Option<Join>,
    inherited: Vec<InWay>,
    /// What the sections after it have in the way of its text.
    later: Vec<Later>,
    /// The drawings on its first page that stay where they are there, when that's shared.
    over: Vec<InWay>,
    /// Some that go along with its text reach into the section before there.
    loose: bool,
    /// It turned out not to.
    moved_on: bool,
    /// The last block that was read for a page that was given up for the next one.
    tried: usize,
    stream: UnitStream,
    /// The column to fill next.
    next: Start,
    /// The page being filled: which of the section's, its first column's place in `pages`, and how that started.
    page: Option<(usize, usize, Start)>,
    /// The height the columns of a page from one on end at, when they're made level.
    most: Option<(Slot, f64)>,
    /// The last column ended with a page or column break.
    broke: bool,
}

/// Where a column starts.
#[derive(Clone, Debug, Default)]
struct Start {
    slot: Slot,
    /// The block, and its unit.
    at: (usize, usize),
    spot: Option<Spot>,
    carry: Vec<(usize, f64)>,
    going: Vec<Going>,
    /// The least place in the flow for it, below a page with nothing but parts of tables that float.
    least: f64,
}

/// What came of filling a column.
#[derive(PartialEq)]
enum Filled {
    Column,
    /// Something turned out otherwise: the column at `next` is to be filled again.
    Again,
    /// The section's text ends there, or before it.
    End,
}

/// A page's header and footer, and the room its text has between them.
struct Frame {
    joins: bool,
    number: u32,
    shown: u32,
    header: Option<usize>,
    footer: Option<usize>,
    top: f64,
    bottom: f64,
    /// The same without the section before it on the page, if one is.
    own: (f64, f64),
    under: bool,
}

#[cfg(test)]
thread_local!(static FILLED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

const NO_PART: PagePart = PagePart {
    section: 0,
    top: 0.0,
    bottom: 0.0,
    body_x: 0.0,
    body_y: 0.0,
    content_bottom: 0.0,
    repeat: None,
    lead: 0.0,
    notes_bottom: 0.0,
    column: 0,
    footnotes: (0, 0),
    endnotes: (0, 0),
    endnotes_y: 0.0,
};

impl Cutter<'_> {
    /// The frame of the page that `slot` is on.
    fn frame(&mut self, (col, n): Slot) -> Frame {
        let joined = self.under.filter(|_| n == 0);
        let joins = joined.is_some() || col > 0;
        let s = &self.section;
        let shown = next_shown(&self.pages, self.si, s, joins);
        // Files keep even pages' headers and footers when the document stops using them.
        let even = shown.is_multiple_of(2) && self.view.extras.even_headers;
        let kind = if n == 0 && s.title_page {
            "first"
        } else if even {
            "even"
        } else {
            "default"
        };
        let [header, footer] = [0, 1].map(|k| self.stories[k].iter().find(|(ty, _)| ty == kind).map(|(_, i)| *i));
        let own = match self.heads.filter(|_| self.page.as_ref().is_some_and(|p| p.0 == n)) {
            Some(heads) => heads,
            None => {
                // What they show there isn't known yet: what the text before it says.
                let section = self.section.clone();
                let top = self.pages[self.from..].last().map_or(0.0, |p| p.bottom);
                let part = PagePart { section: self.si, top, bottom: top, ..self.pages.last().map_or(NO_PART, Page::part) };
                self.between(&section, [header, footer], &[part], self.next.at.0 + usize::from(self.next.at.1 > 0))
            }
        };
        let (top, bottom) = joined.map_or(own, |j| (j.y, j.bottom));
        Frame { joins, number: next_number(&self.pages, joins), shown, header, footer, top, bottom, own, under: joined.is_some() }
    }

    /// Where the text can start and end between this header and footer on a page made of `parts`, with this many of
    /// the section's blocks in their place.
    fn between(&mut self, s: &Section, [header, footer]: [Option<usize>; 2], parts: &[PagePart], placed: usize) -> (f64, f64) {
        // (A page has the header and footer of the section it starts with.)
        let si = parts.first().map_or(self.si, |p| p.section);
        let (top, header_y) = (emu_px(s.margin_top), emu_px(s.header));
        let (bottom, footer_y, height) = (emu_px(s.margin_bottom), emu_px(s.footer), emu_px(s.page_height));
        let mut reach = |story: Option<usize>, margin: f64, from: f64| {
            let h = self.view.story_height_on(self.host, story, si, parts, placed);
            margin.max(if h > 0.0 { from + h } else { 0.0 })
        };
        let top = reach(header, top, header_y);
        (top, (height - reach(footer, bottom, footer_y)).max(top + 24.0))
    }

    /// Whether the header and footer of the page that's been filled are as high as its text left room for, with what
    /// they say there. If not, it has to be filled again.
    fn heads_fit(&mut self, frame: &Frame) -> bool {
        let Some(at) = self.page.as_ref().map(|p| p.1).filter(|_| self.head_tries < 3) else { return true };
        if frame.under {
            // It's the header of the section before. When what's under that makes it higher than there's room for, it
            // takes a page of its own.
            let first = self.pages[..at].iter().rposition(|p| !p.joins).unwrap_or(0);
            let Some(page) = self.pages.get(first).filter(|_| first < at) else { return true };
            let (section, stories) = (page.section, [page.header, page.footer]);
            if !stories.iter().flatten().any(|&s| self.view.style_index.has(s)) {
                return true;
            }
            let room = (page.part().band(), page.notes_bottom);
            let parts: Vec<PagePart> = self.pages[first..].iter().map(Page::part).collect();
            let section = self.view.sections[section].section.clone();
            let now = self.between(&section, stories, &parts, self.stream.next_block);
            if now.0 <= room.0 + 0.01 && now.1 >= room.1 - 0.01 {
                return true;
            }
            (self.under, self.moved_on, self.tried) = (None, true, self.read);
            return false;
        }
        if ![frame.header, frame.footer].iter().flatten().any(|&s| self.view.style_index.has(s)) {
            return true;
        }
        let parts: Vec<PagePart> = self.pages[at..].iter().map(Page::part).collect();
        let section = self.section.clone();
        let now = self.between(&section, [frame.header, frame.footer], &parts, self.stream.next_block);
        if (now.0 - frame.own.0).abs() < 0.01 && (now.1 - frame.own.1).abs() < 0.01 {
            return true;
        }
        self.head_tries += 1;
        // (When less room takes away the text that needed it, the room stays.)
        let most = (now.0.max(frame.own.0), now.1.min(frame.own.1));
        if self.head_tries > 1 && most == frame.own {
            return true;
        }
        self.heads = Some(if self.head_tries > 1 { most } else { now });
        false
    }

    /// What the text before the page that starts at `next` says that its header can show.
    fn refs(&self) -> String {
        let top = self.pages[self.from..].last().map_or(0.0, |p| p.bottom);
        let part = PagePart { section: self.si, top, bottom: top, ..self.pages.last().map_or(NO_PART, Page::part) };
        self.view.style_refs_before(part, self.next.at.0 + usize::from(self.next.at.1 > 0))
    }

    fn flow(&self) -> &FlowLayout {
        &self.view.sections[self.si].flow
    }

    /// Makes one column of a page, showing the section's flow from `top` to `bottom`.
    fn make_page(
        &mut self,
        frame: &Frame,
        slot: Slot,
        (top, bottom): (f64, f64),
        content: f64,
        (repeat, lead): (Option<(f64, f64)>, f64),
        notes: Vec<NoteSlice>,
    ) {
        self.pages.push(Page {
            section: self.si,
            number: frame.number,
            shown: frame.shown,
            width: emu_px(self.section.page_width),
            height: emu_px(self.section.page_height),
            top,
            bottom,
            body_x: self.column(slot).0,
            body_y: frame.top + lead + repeat.map_or(0.0, |(_, height)| height),
            repeat,
            lead,
            header: frame.header,
            footer: frame.footer,
            footnotes: notes,
            notes_bottom: frame.bottom,
            content_bottom: content,
            endnotes: Vec::new(),
            endnotes_y: 0.0,
            column: slot.0 as u32,
            more: Vec::new(),
            joins: frame.joins,
            blank: false,
        });
    }

    /// A page of notes only, at `next`.
    fn notes_page(&mut self, notes: Vec<NoteSlice>, carry_in: Vec<(usize, f64)>, endnotes: bool) {
        let slot = self.next.slot;
        let (frame, end) = (self.frame(slot), self.flow().height);
        self.make_page(&frame, slot, (end, end), end, (None, 0.0), notes);
        let next = next_slot(slot, self.columns.len(), false);
        let cp = non_body_checkpoint(self.total, carry_in, self.next.carry.clone(), slot, next);
        self.checkpoints.push(PageCheckpoint { is_endnote_page: endnotes, ..cp });
        self.next.slot = next;
    }

    /// Where a note goes on when the next column is at `slot`: on the next page when what's left of a
    /// shared page is too short for a line of it.
    fn note_slot(&mut self, slot: Slot, (note, from): (usize, f64)) -> Slot {
        let Some(join) = self.under.filter(|_| slot.1 == 0) else { return slot };
        let room = (join.bottom - join.y - NOTE_SEPARATOR).max(0.0);
        let column = self.across.first().copied().unwrap_or_else(|| self.column(slot));
        let mut out = Vec::new();
        place_notes(self.view, self.host, &self.pages, column, &mut vec![(note, from)], room, false, &mut out);
        if out.is_empty() {
            (0, 1)
        } else {
            slot
        }
    }

    /// How wide the note that goes on on the next page is on the ones before.
    fn widths_before(&self, carry: &[(usize, f64)]) -> Vec<(f64, f64)> {
        carry.first().filter(|c| c.1 > 0.01).map_or(Vec::new(), |c| super::note_widths(&self.pages, &[], c.0))
    }

    /// The column at `slot`, on the paper.
    fn column(&self, slot: Slot) -> (f64, f64) {
        let c = self.columns[slot.0.min(self.columns.len() - 1)];
        (emu_px(self.section.margin_left) + c.0, c.1)
    }

    /// Goes back to where the page being filled starts.
    fn back_to_page(&mut self) {
        let Some((_, at, start)) = &self.page else { return };
        self.pages.truncate(*at);
        self.checkpoints.truncate(*at);
        self.next = start.clone();
        self.broke = *at > self.from && self.checkpoints[*at - 1].ended_with_break_after;
        self.stream.restart(&mut self.view.sections[self.si].flow, self.next.at);
    }

    /// Fills the column at `next`.
    fn fill(&mut self) -> Filled {
        #[cfg(test)]
        FILLED.with(|n| n.set(n.get() + 1));
        let start = self.next.clone();
        let (slot, ncols) = (start.slot, self.columns.len());
        if self.page.as_ref().is_none_or(|p| p.0 != slot.1) {
            (self.heads, self.head_tries) = (None, 0);
        }
        let frame = self.frame(slot);
        // (Its other columns have the same.)
        self.heads = Some(frame.own);
        let placing = self.stream.sheet.is_some();
        if self.page.as_ref().is_none_or(|p| p.0 != slot.1) {
            self.page = Some((slot.1, self.pages.len(), start.clone()));
            let s = &self.section;
            let (width, height) = (emu_px(s.page_width), emu_px(s.page_height));
            let margins = (emu_px(s.margin_left), frame.own.0, emu_px(s.text_width()).max(24.0), frame.own.1 - frame.own.0);
            let paper = PaperSize { size: (width, height), margins, odd: !frame.shown.is_multiple_of(2) };
            let inherited = if slot.1 == 0 && self.under.is_some() { &self.inherited[..] } else { &[] };
            let later = self.later.iter().find(|l| l.page == slot.1).map_or(&[][..], |l| &l.drawings);
            self.stream.new_page(paper, inherited, later);
            (self.reserve, self.read) = (0.0, std::mem::take(&mut self.tried));
            self.before = self.refs();
        }
        let across = !self.across.is_empty();
        let column = self.column(slot);
        let (x, width) = column;
        let (view, host, si, ids, note_w) = (&mut *self.view, &mut *self.host, self.si, self.ids, width);
        // The first unit, and where in the flow the column starts.
        if let Some(s) = &mut self.stream.sheet {
            s.going = start.going.clone();
            s.shared = self.under.is_some() && slot.1 == 0;
            let next = (0..ncols).map(|k| self.columns[k].0 - self.columns[slot.0].0).filter(|x| *x > 0.01).fold(f64::MAX, f64::min);
            s.right = (x + next).min(emu_px(self.section.page_width));
        }
        let mut first = self.stream.index(start.at);
        let mut top = if placing {
            let top = self.stream.open(view, host, si, start.at, start.spot, width, ids);
            // (Each column has some of the flow to itself.)
            self.pages[self.from..].last().map_or(top, |p| top.max(p.top + 0.2)).max(start.least)
        } else if self.stream.ensure(first, view, host, si, ids) {
            self.stream.units[first].top
        } else {
            self.pages[self.from..].last().map_or(0.0, |p| p.bottom)
        };
        if self.pages.len() > self.from && placing {
            // (Out of the way of what the column before goes around, it can start higher up.)
            let at = self.pages.len() - 1;
            self.pages[at].bottom = top;
        }
        let mut height = frame.bottom - frame.top - self.reserve;
        let mut lead = 0.0;
        let mut repeat = match self.stream.units.get(first) {
            Some(u) => {
                let mut u = u.clone();
                let mut head = None;
                if placing && u.row.is_some() {
                    let column = Column { top, bottom: top + height, x, y: frame.top, width };
                    head = self.stream.head(view, host, si, (u.block, u.top), column, ids);
                    u = self.stream.units.get(first).cloned().unwrap_or(u);
                }
                repeated_rows(view, host, si, &u, height, (ids, note_w), head)
            }
            None => None,
        };
        if let (Some((_, repeated)), Some(u), true) = (repeat, self.stream.units.get(first), placing) {
            // Clear of what floats at the page's top, or not repeated when there's no room for that.
            if let BlockBox::Table(t) = &view.sections[si].flow.blocks[u.block] {
                let across = t.across_at(u.top - t.y + 0.02);
                let across = (x + across.0, x + across.1);
                let least = repeated + (u.bottom - u.top).min(48.0);
                lead = self.stream.clear_from(across, frame.top, least) - frame.top;
                if lead + least > height + 0.01 {
                    (lead, repeat) = (0.0, None);
                }
            }
        }
        height -= lead;
        let repeat_h = repeat.map_or(0.0, |(_, height)| height);
        // The body's height below the header rows the page repeats.
        let below = height - repeat_h;
        // (Notes across the page are placed once all of it is filled.)
        let mut carry = if across { Vec::new() } else { start.carry.clone() };
        let mut page_notes: Vec<usize> = Vec::new();
        let mut floor = f64::MIN;
        if placing {
            let column = Column { top, bottom: top + below, x, y: frame.top + lead + repeat_h, width };
            self.stream.enter(view, host, si, column, ids);
            first = self.stream.first();
            if let Some(s) = &self.stream.sheet {
                floor = s.floor;
                if across {
                    page_notes.extend(&s.float_notes);
                } else {
                    carry.extend(s.float_notes.iter().map(|&n| (n, 0.0)));
                }
            }
        }
        let some = self.stream.ensure(first, view, host, si, ids);
        // (A table that floats can go on in another column than this one.)
        let going = self.stream.sheet.as_ref().is_some_and(|s| !s.going.is_empty());
        if !some && floor == f64::MIN && !going {
            return Filled::End;
        }
        if !placing && some {
            top = self.stream.units[first].top;
        }
        // Level columns end sooner.
        let most = self.most.filter(|m| m.0 .1 == slot.1 && m.0 .0 <= slot.0).map_or(f64::INFINITY, |m| m.1 - lead - repeat_h);

        // The page's footnotes: the ones going on from the page before first.
        let least = if some { least_height(view, si, &self.stream.units[first]) } else { 0.0 };
        let room = below - least.max(floor - top) - NOTE_SEPARATOR;
        let mut slices = Vec::new();
        place_notes(view, host, &self.pages, column, &mut carry, room, false, &mut slices);
        let carried = slices.len();
        let mut notes_h = if carried > 0 { NOTE_SEPARATOR + slices_height(&slices) } else { 0.0 };
        // The row that's cut on this page.
        let mut split: Option<usize> = None;
        let mut i = first;
        // Before which unit the page ends, and whether the next goes on a page of its own rather than
        // in the next column.
        let ends: Option<(usize, bool)> = loop {
            let more = self.stream.ensure(i, view, host, si, ids);
            if self.stream.sheet.as_ref().is_some_and(|s| s.again) {
                self.stream.fill_again();
                self.back_to_page();
                return Filled::Again;
            }
            if !more {
                break None;
            }
            let units = &self.stream.units;
            let u = &units[i];
            let breaks = (u.break_after, u.col_break);
            // Beside a table that floats, what's on the page goes down as far as the table.
            let above = if view.sections[si].flow.may_float { lowest(&units[first..i]).max(floor) } else { f64::MIN };
            let u_bottom = u.bottom.max(above);
            let starts_page = i == first;
            // On a page of its own, or in the room under the section before.
            let joined = self.under.is_some() && slot.1 == 0;
            if self.stream.sheet.as_ref().is_some_and(|s| s.pinned_later(u.block, u.text.0)) {
                // What floats there would go back and forth between two columns: it's in the later one.
                break Some((if starts_page || u.line > 0 { i } else { adjust(units, i, first) }, false));
            }
            if starts_page && slot.0 > 0 && self.stream.sheet.as_ref().is_some_and(|s| s.stops(u.block)) {
                // It's to start the next page, not a column of this one.
                break Some((i, true));
            }
            if !starts_page && u.line == 0 && u.keep.page_break_before {
                // (Headings go with what floats beside the text after them, taken there.)
                let taken = self.stream.sheet.as_ref().is_some_and(|s| s.stops(u.block));
                break Some((if taken { adjust(units, i, first) } else { i }, true));
            }
            let mut new_notes = notes_of(std::slice::from_ref(u));
            new_notes.retain(|n| !page_notes.contains(n) && !carry.iter().any(|(c, _)| c == n));
            let row_notes = if across { std::mem::take(&mut new_notes) } else { Vec::new() };
            // While an earlier note still continues past this page, new ones queue behind it.
            let mut defer = !carry.is_empty();
            let sep = if slices.is_empty() && !defer { NOTE_SEPARATOR } else { 0.0 };
            let mut add = if new_notes.is_empty() { 0.0 } else { sep };
            for &n in new_notes.iter().filter(|_| !defer) {
                add += view.note_cached(host, n, note_w).map_or(0.0, |c| c.flow.height);
            }
            let used = u_bottom - top;
            let over = used + notes_h + add > below + 0.01;
            // (Level columns end sooner. What starts one that's too tall stays: they can't be this short.)
            if over || used > most + 0.01 {
                // Word keeps a reference on the page with at least its note's first line, and
                // continues the rest of the note on the next page.
                let left = below - used - notes_h;
                let room = left - sep;
                let first_fits = used <= most + 0.01
                    && new_notes
                        .first()
                        .is_some_and(|&n| view.note_cached(host, n, note_w).and_then(|c| c.cut(0.0, room)).is_some_and(|c| c > 0.0));
                if carry.is_empty() && first_fits {
                    carry = new_notes.iter().map(|&n| (n, 0.0)).collect();
                    place_notes(view, host, &self.pages, column, &mut carry, room, false, &mut slices);
                    break Some((i + 1, breaks.0));
                }
                // What starts the page can be below what floats at its top.
                let u = &self.stream.units[i];
                let (at, empty) = match &view.sections[si].flow.blocks[u.block] {
                    BlockBox::Para(p) => p.layout.lines.get(u.text.0).map_or((p.y, true), |l| (p.y + l.top, l.frags.is_empty())),
                    _ => (u.top, false),
                };
                let block = u.block;
                let down = placing && starts_page && at > top + 0.01;
                if u.row.is_some() && split != Some(i) && above - top + notes_h <= below + 0.01 {
                    // What fits of a row stays, and the rest goes on on the next page.
                    let mut seen = page_notes.clone();
                    seen.extend(carry.iter().map(|c| c.0).chain(row_notes.iter().copied()));
                    if defer {
                        seen.extend(&new_notes);
                    }
                    // (One that starts the page is cut wherever it has to be, but not to level the columns.)
                    let force = over && starts_page && !joined && !down;
                    let bottom = top + (below - notes_h).min(if force { f64::INFINITY } else { most });
                    let room = RowRoom { first, bottom, sep, seen: &seen, note_w, ids };
                    if self.stream.split(view, host, si, i, &room, force) {
                        split = Some(i);
                        continue;
                    }
                }
                if over && joined {
                    let read = self.stream.units.last().map_or(block, |u| u.block);
                    self.tried = self.read.max(self.stream.sheet.as_ref().map_or(read, |s| s.read.max(read)));
                }
                if over && joined && slot == (0, 0) && (starts_page || keep_back(&self.stream.units, i, first) <= first) {
                    // What starts the section doesn't fit under the one before: it takes a new page.
                    (self.under, self.moved_on) = (None, true);
                    self.page = None;
                    self.stream.restart(&mut self.view.sections[self.si].flow, start.at);
                    return Filled::Again;
                }
                if over && joined && starts_page {
                    // Nor does it fit in what's left of this column: it goes on to the next page.
                    let u = &self.stream.units[first];
                    let cut = (u.block, if u.sub == 0 { 0 } else { u.text.0 });
                    let filled = self.page.as_ref().is_some_and(|p| self.pages.len() > p.1);
                    if filled && !self.close(&frame, Some(cut)) {
                        return Filled::Again;
                    }
                    self.over = self.stream.fixed();
                    self.next.slot = (0, 1);
                    self.stream.restart(&mut self.view.sections[self.si].flow, start.at);
                    return Filled::Again;
                }
                if !starts_page {
                    let units = &self.stream.units;
                    let mut cut = adjust(units, i, first);
                    // (A drop cap goes with its paragraph even when all before them belongs together.)
                    let beside =
                        |c: usize| units[c].sub == 0 && c > first && cap_beside(&view.sections[si].flow.blocks, units[c].block - 1);
                    if cut == i && beside(cut) && (cut > first + 1 || carried > 0 || joined) {
                        cut -= 1;
                    }
                    if cut == i && self.stream.postpone(&view.sections[si].flow, self.stream.units[i].block) {
                        // It can't take what it floats beside along.
                        self.stream.fill_again();
                        self.back_to_page();
                        return Filled::Again;
                    }
                    break Some((cut, false));
                }
                // (What's there can be gone on the next page, or in the next column. An empty line's own drawings
                // go along with it, though, and it can be below the page's room without anything getting lost.)
                let own = down && floor == f64::MIN && self.stream.sheet.as_ref().is_some_and(|s| !s.others_above(block, at));
                let tries = if own && empty { ncols - 1 } else { 2 * ncols };
                let stuck = start.going.is_empty()
                    && !joined
                    && empty_before(&self.checkpoints[self.from..], start.at, self.under.is_some()) >= tries;
                if over && (floor > f64::MIN || down) && !stuck && used + notes_h > below + 0.01 {
                    // What floats there leaves it no room: the page has only that.
                    break Some((first, false));
                }
                if over && (left >= -0.01 || carried > 0) {
                    // What starts the page leaves its first note no room: it waits for the next page.
                    (defer, add) = (true, 0.0);
                }
            }
            notes_h += add;
            for &n in &new_notes {
                if defer {
                    carry.push((n, 0.0));
                } else {
                    let nh = view.note_cached(host, n, note_w).map_or(0.0, |c| c.flow.height);
                    slices.push(NoteSlice { note: n, top: 0.0, bottom: nh, x, width });
                }
            }
            page_notes.extend(new_notes.into_iter().chain(row_notes));
            // A page break goes on to a new page; a column break to the next column.
            if breaks.0 || breaks.1 {
                break Some((i + 1, breaks.0));
            }
            i += 1;
        };

        let cut = ends.map_or(self.stream.units.len(), |e| e.0);
        let has_next = ends.is_some() && self.stream.ensure(cut, view, host, si, ids);
        if has_next && cut > first {
            self.stream.cut_above(view, si, first, cut, ids);
        }
        let on_page = &self.stream.units[first.min(cut)..cut];
        // The notes of lines that go on the next page go with them, those waiting for it too.
        if !slices.is_empty() || !carry.is_empty() {
            let here = notes_of(on_page);
            let floating = self.stream.sheet.as_ref().map_or(&[][..], |s| &s.float_notes);
            let stays = |n: usize| here.contains(&n) || start.carry.iter().any(|c| c.0 == n) || floating.contains(&n);
            slices.retain(|s| stays(s.note));
            carry.retain(|c| stays(c.0));
        }
        if across {
            // Kept with the column until the page is full.
            let floating = self.stream.sheet.as_ref().map_or(&[][..], |s| &s.float_notes);
            let here = notes_of(on_page).into_iter().chain(floating.iter().copied());
            slices = here.map(|note| NoteSlice { note, top: 0.0, bottom: 0.0, x, width }).collect();
            carry = start.carry.clone();
        }
        let last = on_page.last();
        let content = last.map_or(top, |_| lowest(on_page)).max(floor);
        let broke = last.is_some_and(|u| u.break_after || u.col_break);
        let next = self.stream.units.get(cut).filter(|_| has_next);
        let read = self.stream.units.get(cut.max(i)).map_or(self.total.saturating_sub(1), |u| u.block);
        self.read = self.read.max(self.stream.sheet.as_ref().map_or(read, |s| s.read.max(read)));
        let end = if placing { floats::height(&self.flow().blocks) } else { self.flow().height };
        // (A table that floats is on the page its anchor is on: the next starts below that.)
        // (With a drop cap that's left after it, too.)
        let anchor = on_page.iter().rev().map(|u| &self.flow().blocks[u.block]).find(|b| !matches!(b, BlockBox::Para(p) if p.spec.floats));
        let anchor = anchor.and_then(|b| if let BlockBox::Table(t) = b { t.anchor } else { None });
        let next_top = match next {
            Some(u) => u.top,
            None if ends.is_some() => last.map_or(top, |u| u.bottom),
            // (A frame can be the last of a section, with nothing after it.)
            None => anchor.map_or(end, |a| end.max(a + 0.2)).max(content),
        };
        let at = next.map_or((self.total, 0), |u| (u.block, u.sub));
        let spot = if placing && has_next { self.stream.spot(&self.view.sections[self.si].flow, cut) } else { None };
        // (Drawings above the line they're placed from can be on this page without it.)
        let same = |u: &Unit| cut > 0 && u.sub > 0 && self.stream.units[cut - 1].text.0 == u.text.0;
        let line = next.map(|u| (u.block, if u.sub == 0 { 0 } else { u.text.0 + usize::from(same(u)) }));
        if ends.is_none()
            && some
            && self.pages.len() > self.from
            && next_top <= top + 0.01
            && top >= end - 0.01
            && !self.broke
            && floor == f64::MIN
        {
            // (Nothing left but trailing spacing after a page that ended on the last line takes no page.)
            return Filled::End;
        }
        let (start_block, start_sub) = start.at;
        let before = self.widths_before(&start.carry);
        let start_block_y = if placing { top } else { self.flow().blocks.get(start_block).map_or(0.0, BlockBox::top_y) };
        self.stream.leave(line, content);
        let going = self.stream.sheet.as_ref().map_or(Vec::new(), |s| s.going.clone());
        if cut <= first {
            // (What floats there left the rows no room, and a heading needs one under it.)
            (repeat, lead) = (None, lead + repeat_h);
        }
        // (Its room for notes is the frame's; what floats low on the page keeps clear of them.)
        self.make_page(&frame, slot, (top, next_top.max(top)), content, (repeat, lead), slices);
        let to = next_slot(slot, ncols, ends.is_some_and(|e| e.1));
        // Below a page with only parts of tables that float, the text goes on below those. (A page with
        // only a table's anchor has some of the flow too.)
        let least = if cut <= first {
            floor.max(top + 0.2)
        } else if placing && next_top < top + 0.2 {
            top + 0.2
        } else {
            0.0
        };
        let least = going.iter().map(|g| g.end).fold(least, f64::max);
        let least = anchor.map_or(least, |a| least.max(a + 0.2));
        let least = self.stream.sheet.as_ref().map_or(least, |s| least.max(s.lowest + 0.2));
        self.checkpoints.push(PageCheckpoint {
            start_block,
            start_sub,
            max_block_read: self.read,
            next_block: at.0,
            next_sub: at.1,
            ended_with_break_after: broke,
            start_block_y,
            widths: before,
            carry_in: start.carry,
            carry_out: carry.clone(),
            going_in: start.going,
            going_out: going.clone(),
            spot_out: spot,
            least: start.least,
            least_out: least,
            refs: self.before.clone(),
            again: self.stream.sheet.as_ref().is_some_and(|s| s.tries + s.rounds > 0) || self.moved_on && slot.1 == 0,
            is_body_page: true,
            is_endnote_page: false,
            slot,
            next: to,
        });
        self.next = Start { slot: to, at, spot, carry, going, least };
        self.broke = broke;
        if (to.1 != slot.1 || ends.is_none()) && !self.close(&frame, line.filter(|_| ends.is_some())) {
            return Filled::Again;
        }
        if (to.1 != slot.1 || ends.is_none()) && slot.1 == 0 {
            self.over = if self.under.is_some() { self.stream.fixed() } else { Vec::new() };
        }
        if ends.is_none() && self.next.going.is_empty() {
            Filled::End
        } else {
            Filled::Column
        }
    }

    /// Finishes the page being filled, which ends before `cut`, a block and a line of it. Answers whether it's
    /// right: with the room its header and its notes turned out to take, it can have to be filled again.
    fn close(&mut self, frame: &Frame, cut: Option<(usize, usize)>) -> bool {
        let heads = self.heads_fit(frame);
        if heads && (self.across.is_empty() || self.notes_across(frame)) {
            // What its text goes around has to be on it, and clear of its notes.
            let low = self.covers_notes();
            if !low && !self.stream.left_page(cut) && !self.covers_text() {
                return true;
            }
        }
        self.stream.fill_again();
        self.back_to_page();
        if !heads && frame.under {
            self.page = None;
        }
        false
    }

    /// Places the notes of the page that's been filled in their columns across it. Answers whether they had the
    /// room: if not, it has to be filled again with less text.
    fn notes_across(&mut self, frame: &Frame) -> bool {
        let Some((_, at, start)) = &self.page else { return true };
        let (at, mut queue) = (*at, start.carry.clone());
        let carried = queue.len();
        queue.extend(self.pages[at..].iter().flat_map(|p| &p.footnotes).map(|s| (s.note, 0.0)));
        let column = |p: &mut Page| std::mem::take(&mut p.footnotes);
        self.pages[at..].iter_mut().for_each(|p| drop(column(p)));
        if queue.is_empty() {
            return true;
        }
        let bottom = |p: &Page| p.body_y + p.content_bottom - p.top;
        let text = self.pages[at..].iter().map(bottom).fold(frame.top, f64::max);
        let place = |c: &mut Self, room: f64| {
            let (mut rest, mut out) = (queue.clone(), Vec::new());
            for k in 0..c.across.len() {
                place_notes(c.view, c.host, &c.pages[..at], c.across[k], &mut rest, room, false, &mut out);
            }
            (out, rest)
        };
        // As in a column: every note starts on its reference's page, and only the last goes on on the next.
        let last = queue.len() - 1;
        let enough = |rest: &[(usize, f64)]| rest.is_empty() || last >= carried && rest.len() == 1 && rest[0].1 > 0.0;
        // (A few lines of text stay, whatever the notes.)
        let most = frame.bottom - frame.top - NOTE_SEPARATOR - 48.0;
        let mut room = frame.bottom - text - NOTE_SEPARATOR;
        let (mut out, mut rest) = place(self, room);
        if !enough(&rest) && self.reserve < most {
            let (mut lo, mut hi) = (room.max(0.0), most);
            while hi - lo > 1.0 {
                let mid = (lo + hi) / 2.0;
                let fits = enough(&place(self, mid).1);
                (lo, hi) = if fits { (lo, mid) } else { (mid, hi) };
            }
            self.reserve = (hi + NOTE_SEPARATOR).max(self.reserve + 1.0);
            return false;
        }
        if rest.is_empty() && self.across.len() > 1 {
            // Level.
            let mut lo = 0.0;
            while room - lo > 1.0 {
                let mid = (lo + room) / 2.0;
                if place(self, mid).1.is_empty() {
                    room = mid;
                } else {
                    lo = mid;
                }
            }
            (out, rest) = place(self, room);
        }
        if let Some(p) = self.pages.get_mut(at) {
            p.footnotes = out;
        }
        if let Some(cp) = self.checkpoints.last_mut() {
            cp.carry_out = rest.clone();
        }
        self.next.carry = rest;
        true
    }

    /// Whether a drawing on the page that's been filled ended up over text there: then it's filled anew clear of that.
    fn covers_text(&mut self) -> bool {
        let (any, top) = self.stream.sheet.as_ref().map_or((false, f64::MAX), |s| s.draws());
        if !any {
            return false;
        }
        let from = self.pages.iter().rposition(|p| !p.joins).unwrap_or(0);
        let start = self.pages[from..].iter().find(|p| p.section == self.si).filter(|_| self.pages[from].section != self.si);
        self.loose |= start.is_some_and(|p| top < p.part().band());
        let mut lines = Vec::new();
        for (p, cp) in self.pages[from..].iter().zip(&self.checkpoints[from..]).filter(|p| p.1.is_body_page) {
            // (With a drop cap that's left after them.)
            lines.extend(lines_on(self.view, self.host, &p.part(), cp.start_block.saturating_sub(1)..=cp.next_block));
        }
        self.stream.covers(self.si, &lines)
    }

    /// Whether a table placed on the paper that keeps clear of the page's notes covers some, and has to
    /// leave them more room.
    fn covers_notes(&mut self) -> bool {
        let (Some(s), Some((_, at, _))) = (&mut self.stream.sheet, &self.page) else { return false };
        let mut more = s.notes;
        for p in self.pages[*at..].iter().filter(|p| !p.footnotes.is_empty()) {
            let height = notes_height(p);
            let over = |t: &Gap| p.footnotes.iter().any(|n| t.x.0 < n.x + n.width && n.x < t.x.1);
            if s.low.iter().any(|t| over(t) && t.y.1 > p.notes_bottom - height + 0.01) {
                more = more.max(height);
            }
        }
        let grew = more > s.notes + 0.01;
        s.notes = more;
        grew
    }

    /// Keeps a page and what's known of it from the last time.
    fn reuse(&mut self, page: &Page, cp: &PageCheckpoint, endnotes: bool) {
        let mut p = page.clone();
        p.number = next_number(&self.pages, p.joins);
        p.shown = next_shown(&self.pages, self.si, &self.section, p.joins);
        if !endnotes {
            p.endnotes.clear();
        }
        if !endnotes || cp.is_body_page && p.endnotes.is_empty() {
            p.endnotes_y = 0.0;
        }
        if self.pages.len() == self.from && !p.joins {
            // It found no room under the section before.
            self.under = None;
        }
        self.pages.push(p);
        self.checkpoints.push(cp.clone());
        self.next = Start {
            slot: cp.next,
            at: (cp.next_block, cp.next_sub),
            carry: cp.carry_out.clone(),
            going: cp.going_out.clone(),
            spot: cp.spot_out,
            least: cp.least_out,
        };
        self.broke = cp.ended_with_break_after;
    }

    /// Whether the pages from `old` on would come out as they did, as far as the page before them goes.
    fn same_from(&self, old: &PageCheckpoint, page: &Page, under: Option<Join>, level: Option<usize>, even: bool) -> bool {
        let (start, slot) = (&self.next, self.next.slot);
        let shown = next_shown(&self.pages, self.si, &self.section, page.joins);
        (!even || (shown ^ page.shown).is_multiple_of(2))
            // In the same column, on a page whose place in the section counts the same.
            && old.slot.0 == slot.0
            && (old.slot.1 == 0) == (slot.1 == 0)
            && (slot.1 > 0 || Join::same(self.under, under))
            && (slot.0 == 0 || level != Some(old.slot.1))
            && carry_eq(&start.carry, &old.carry_in)
            && (self.across.is_empty() || slot.0 == 0)
            // (What a note goes on from can be laid out another way.)
            && self.widths_before(&start.carry) == old.widths
            && self.refs() == old.refs
            && (slot.0 == 0 || old.refs.is_empty())
            // (Text that goes on from the column before depends on what was in its way there.)
            && (self.stream.sheet.is_none() || start.at.1 == 0 && start.going.is_empty() && old.going_in.is_empty() && slot.0 == 0)
            && start.least == 0.0
            && old.least == 0.0
    }

    /// Puts the blocks from `next` on back as they were, for the pages from `old` on. Answers how far
    /// down they moved, or nothing when they aren't the same after all.
    fn put_back(&mut self, old: &PageCheckpoint, page: &Page, old_height: f64) -> Option<f64> {
        let (block, sub) = self.next.at;
        let (view, host, si) = (&mut *self.view, &mut *self.host, self.si);
        if self.stream.sheet.is_some() {
            let blocks = &view.sections[si].flow.blocks;
            if block > 0 && block < blocks.len() && cap_beside(blocks, block - 1) && block <= self.stream.keep_from {
                // (A drop cap that was edited isn't kept as it was, and it's placed with this block.)
                return None;
            }
            let width = self.columns[self.next.slot.0].1;
            let top = self.stream.open(view, host, si, (block, sub), self.next.spot, width, self.ids);
            if self.pages.last().is_some_and(|p| top < p.top + 0.2) {
                return None;
            }
            let dy = top - page.top;
            let flow = &mut view.sections[si].flow;
            self.stream.put_back_placed(flow, block, dy);
            flow.height = old_height + dy;
            if let Some(p) = self.pages.last_mut() {
                p.bottom = top;
            }
            return Some(dy);
        }
        let i = self.stream.index((block, sub));
        if !self.stream.ensure(i, view, host, si, self.ids) {
            return None;
        }
        let top = self.stream.units[i].top;
        let flow = &mut view.sections[si].flow;
        let dy = flow.blocks[block].top_y() - old.start_block_y;
        let back = self.stream.put_back_by(flow, block);
        let same = ((page.top + dy) - top).abs() < 1e-4
            && self.stream.same_cuts(flow, block, top)
            && ((old_height + dy) - flow.height - back).abs() < 1e-4;
        if !same {
            return None;
        }
        self.stream.put_back(flow, block);
        self.stream.finish(flow);
        Some(dy)
    }

    /// Ends the section after its text: a page for a break at its end, level columns, and pages for
    /// the notes still going on.
    fn finish(&mut self) {
        let placing = self.stream.sheet.is_some();
        let flow = &mut self.view.sections[self.si].flow;
        self.stream.finish(flow);
        if placing {
            flow.height = floats::height(&flow.blocks);
        }
        if self.pages.len() == self.from || self.broke {
            let (slot, carry) = (self.next.slot, self.next.carry.clone());
            let (frame, end) = (self.frame(slot), self.flow().height);
            let top = self.pages[self.from..].last().map_or(0.0, |p| p.bottom).min(end);
            self.make_page(&frame, slot, (top, end), top, (None, 0.0), Vec::new());
            let next = next_slot(slot, self.columns.len(), false);
            self.checkpoints.push(non_body_checkpoint(self.total, carry.clone(), carry, slot, next));
            self.next.slot = next;
            self.page = None;
        }
        // Columns on the page before a continuous section break end level, as in Word.
        if self.balances() {
            self.level();
            let flow = &mut self.view.sections[self.si].flow;
            self.stream.finish(flow);
            if placing {
                flow.height = floats::height(&flow.blocks);
            }
        }
        // Footnotes still continuing after the section's last line get pages of their own.
        while !self.next.carry.is_empty() {
            let carry_in = self.next.carry.clone();
            if !self.across.is_empty() && self.next.slot.0 > 0 {
                // Across the page, they need one of their own.
                self.next.slot = (0, self.next.slot.1 + 1);
            }
            self.next.slot = self.note_slot(self.next.slot, carry_in[0]);
            let frame = self.frame(self.next.slot);
            let room = frame.bottom - frame.top - NOTE_SEPARATOR;
            let columns = if self.across.is_empty() { vec![self.column(self.next.slot)] } else { self.across.clone() };
            let mut notes = Vec::new();
            for (k, column) in columns.into_iter().enumerate() {
                place_notes(self.view, self.host, &self.pages, column, &mut self.next.carry, room, k == 0, &mut notes);
            }
            self.notes_page(notes, carry_in, false);
        }
    }

    /// Whether the section's columns end level on its last page: when the section after it goes on
    /// under it (a continuous break), as in Word. The document's last section's columns don't.
    fn balances(&self) -> bool {
        balances(self.view, self.si)
    }

    /// Makes the columns on the section's last page as level as they go: the shortest height all that's
    /// on it fits in. What comes before a column break stays where it is.
    fn level(&mut self) {
        let Some((n, page, start)) = self.page.clone() else { return };
        let body = |k: &usize| self.checkpoints[*k].is_body_page;
        if !(page..self.pages.len()).all(|k| body(&k)) || page >= self.pages.len() {
            return;
        }
        let k0 = (page + 1..self.pages.len()).rev().find(|&k| self.checkpoints[k - 1].ended_with_break_after).unwrap_or(page);
        let from = self.checkpoints[k0].slot;
        let heights = |c: &Self| -> Vec<f64> {
            let on = |p: &Page| p.content_bottom - p.top + p.body_y - p.part().band();
            c.pages[page..].iter().filter(|p| p.column as usize >= from.0).map(on).collect()
        };
        let was = heights(self);
        // (Notes that don't fit go on past the page all the same, as far as before.)
        let rest = self.next.carry.clone();
        let longest = was.iter().copied().fold(0.0, f64::max);
        let fits = |c: &mut Self, h: f64| {
            c.most = Some((from, h));
            c.page = Some((n, page, start.clone()));
            c.back_to_page();
            c.page = None;
            loop {
                match c.fill() {
                    Filled::End => break,
                    _ if c.next.slot.1 != n && c.pages.len() > page => return false,
                    _ => {}
                }
            }
            carry_eq(&c.next.carry, &rest) && c.next.going.is_empty() && heights(c).iter().all(|on| *on <= h + 0.01)
        };
        if was.len() > self.columns.len() - from.0 || !self.next.going.is_empty() {
            return;
        }
        let (mut lo, mut hi) = (was.iter().sum::<f64>() / (self.columns.len() - from.0) as f64 / 2.0, longest);
        while hi - lo > 0.5 {
            let mid = (lo + hi) / 2.0;
            if fits(self, mid) {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        if !fits(self, hi) {
            // As they were, then.
            fits(self, f64::INFINITY);
        }
        self.most = None;
        // (Their blocks can have been tried in columns of other widths.)
        let placing = self.stream.sheet.is_some();
        self.checkpoints[page..].iter_mut().for_each(|c| c.again |= placing);
    }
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
        widths: Vec::new(),
        carry_in,
        carry_out,
        going_in: Vec::new(),
        going_out: Vec::new(),
        spot_out: None,
        least: 0.0,
        least_out: 0.0,
        refs: String::new(),
        again: false,
        is_body_page: false,
        is_endnote_page: false,
        slot,
        next,
    }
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
    #[cfg(test)]
    FILLED.with(|n| n.set(0));
    // (When the edit can change which drawings are in the way of the section before theirs, that's found out afresh.)
    let was = &view.pagination_cache;
    let mut steps = if dirty_hint.is_some() { was.steps } else { 0 };
    let (mut later, mut hints) = match dirty_hint {
        Some(h) if was.later_stands(h) => (was.later.clone(), (dirty_hint, body_dirty_span)),
        Some(_) => {
            let was = was.later.clone();
            let last = was.iter().map(|l| l.from).max().unwrap_or(0).min(view.sections.len().saturating_sub(1));
            let now;
            (now, steps) = later_up_to(view, host, last);
            let same = now == was;
            (now, if same { (dirty_hint, body_dirty_span) } else { (None, None) })
        }
        None => (Vec::new(), (None, body_dirty_span)),
    };
    let (pages, mut cache) = loop {
        match paginate_sections(view, host, hints.0, hints.1, &later, None) {
            Ok(done) => break done,
            Err(more) => (later, steps) = (more, steps + 1),
        }
        hints = (None, None);
    };
    (cache.later, cache.steps) = (later, steps);
    #[cfg(test)]
    (cache.filled = FILLED.with(|n| n.get()));
    if !pages.iter().any(|p| p.joins) && !view.sections.iter().any(|s| starts_on(&s.section).is_some()) {
        return (pages, cache);
    }
    let joined = add_blanks(join_pages(&pages), view);
    cache.split_pages = Some(pages);
    (joined, cache)
}

/// The drawings that are in the way of a section before theirs, up to section `last`, found by filling the pages up to its
/// first one. The blocks stay where they are.
fn later_up_to(view: &mut WordView, host: &mut dyn Measurer, last: usize) -> (Vec<Later>, usize) {
    let was: Vec<FlowLayout> = view.sections[..=last].iter().map(|s| s.flow.clone()).collect();
    let (mut later, mut steps) = (Vec::new(), 0);
    while let Err(more) = paginate_sections(view, host, None, None, &later, Some(last)) {
        if more == later {
            break;
        }
        (later, steps) = (more, steps + 1);
    }
    view.sections.iter_mut().zip(was).for_each(|(s, flow)| s.flow = flow);
    (later, steps)
}

/// How many drawings can be in the way of a section before theirs.
const MOST_LATER: usize = 64;

/// How many pages one drawing can follow the section before it down. From then on it starts a page.
const MOST_FOLLOWED: usize = 2;

/// Of a [`Later`]: its section starts a page of its own.
const ALONE: usize = usize::MAX;

/// Where the drop caps on a page are on the paper: one in the margin is beside the column its text is in.
fn caps_on(blocks: &[BlockBox], page: &Page, cp: &PageCheckpoint) -> Vec<((f64, f64), (f64, f64))> {
    let on = blocks.iter().take(cp.next_block + 1).skip(cp.start_block.saturating_sub(1)).filter(|_| cp.is_body_page);
    let place = |b: &BlockBox| match b {
        BlockBox::Para(p) if p.spec.floats && p.y >= page.top - 0.01 && p.y < page.bottom - 0.01 => {
            let ((left, right), y) = (floats::letters(p), page.body_y + p.y - page.top);
            Some(((page.body_x + left, page.body_x + right), (y, y + p.layout.height)))
        }
        _ => None,
    };
    on.filter_map(place).collect()
}

/// The drawings in `over`, on the page the section that starts at `first` shares, that are over the text of a
/// section before it where that doesn't go around them yet: `later` with those, when there are any.
fn over_before(
    sections: &[SectionFlow],
    pages: &[Page],
    checkpoints: &[PageCheckpoint],
    (si, first): (usize, usize),
    over: &[InWay],
    later: &[Later],
) -> Option<Vec<Later>> {
    if over.is_empty() || !pages.get(first)?.joins || later.iter().map(|l| l.drawings.len()).sum::<usize>() >= MOST_LATER {
        return None;
    }
    let mut more = later.to_vec();
    let mut found = false;
    // The columns before it on the page.
    let from = pages[..first].iter().rposition(|p| !p.joins).unwrap_or(0);
    for (p, cp) in pages[from..first].iter().zip(&checkpoints[from..first]) {
        let text = ((p.body_x, p.body_x + p.width), (p.part().band(), p.body_y + p.content_bottom - p.top));
        let caps = caps_on(&sections[p.section].flow.blocks, p, cp);
        for drawing in over.iter().filter(|d| d.meets(text.0, text.1) || caps.iter().any(|c| d.meets(c.0, c.1))) {
            let same = |d: &InWay| d.same(drawing);
            let before = |l: &&Later| l.si == p.section && l.page < cp.slot.1 && l.drawings.iter().any(same);
            if more.iter().filter(before).count() >= MOST_FOLLOWED {
                // It pushes what's before it to the next page, and goes there with its section, on and on.
                more.iter_mut().for_each(|l| l.drawings.retain(|d| !over.iter().any(|o| o.same(d))));
                more.retain(|l| l.page == ALONE || !l.drawings.is_empty());
                more.push(Later { si, page: ALONE, drawings: Vec::new(), from: si });
                return Some(more);
            }
            let at = more.iter().position(|l| (l.si, l.page) == (p.section, cp.slot.1)).unwrap_or_else(|| {
                more.push(Later { si: p.section, page: cp.slot.1, drawings: Vec::new(), from: si });
                more.len() - 1
            });
            if !more[at].drawings.iter().any(|d| d.same(drawing)) {
                more[at].drawings.push(drawing.clone());
                more[at].from = more[at].from.max(si);
                found = true;
            }
        }
    }
    found.then_some(more)
}

/// Paginates all sections, reusing unchanged prefix/suffix pages and endnote slices when
/// `dirty_hint` is provided. Each page shows one section: one that goes on under the section before
/// it starts with a page of its own that `joins` the last one. With `until`, it stops at that section's first page, and
/// answers `later` when nothing more is in the way.
fn paginate_sections(
    view: &mut WordView,
    host: &mut dyn Measurer,
    dirty_hint: Option<&[SectionDirty]>,
    body_dirty_span: Option<(u32, u32, i64)>,
    later: &[Later],
    until: Option<usize>,
) -> Result<(Vec<Page>, PaginationCache), Vec<Later>> {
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
    let (mut placed, mut over): (Vec<Vec<InWay>>, Vec<Vec<InWay>>) = (Vec::new(), Vec::new());
    let mut loose = Vec::new();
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

        let alone = later.iter().any(|l| (l.si, l.page) == (si, ALONE));
        let join = join_of(view, si, &pages).filter(|_| !alone);
        let old_join = old_cache.joins.get(si).copied().flatten();
        let same_join = Join::same(join, old_join);
        joins.push(join);
        let old_placed = old_cache.placed.get(si).cloned().unwrap_or_default();
        let old_over = old_cache.over.get(si).cloned().unwrap_or_default();
        let old_loose = old_cache.loose.get(si).copied().unwrap_or_default();
        // The first page's header can show text from before the section.
        let refs = || view.style_refs_before(PagePart { section: si, ..NO_PART }, 0);
        let same_join = same_join && (view.style_index.is_empty() || old_sec_cps.first().is_some_and(|cp| cp.refs == refs()));
        let same_join = same_join && (join.is_none() || si == 0 || old_cache.placed.get(si - 1) == placed.last());
        let clean_before = || dirty_hint.is_some_and(|h| h[..si].iter().all(|d| matches!(d, SectionDirty::Clean)));
        let same_join = same_join && (!old_loose || clean_before());
        let shown = |pages: &[Page], joins: bool| next_shown(pages, si, &section, joins);
        let start_parity_ok = old_sec_pages.first().is_some_and(|p| !has_even_hf || (shown(&pages, p.joins) ^ p.shown).is_multiple_of(2));

        let sec_start_page = pages.len();
        let sec_dirty = dirty_hint.and_then(|h| h.get(si));
        let clean_parity_ok = can_reuse && matches!(sec_dirty, Some(SectionDirty::Clean)) && same_join && start_parity_ok;

        // Fast path: completely untouched section whose starting page parity and endnotes still match.
        if clean_parity_ok && endnotes_same_as_old {
            find_floats(&mut view.sections[si].flow);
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
            if let Some(more) = over_before(&view.sections, &pages, &checkpoints, (si, sec_start_page), &old_over, later) {
                return Err(more);
            }
            placed.push(old_placed);
            over.push(old_over);
            loose.push(old_loose);
            section_page_counts.push(pages.len() - sec_start_page);
            continue;
        }

        // (What ends above where this one starts isn't in its way.)
        let mut inherited = placed.last().filter(|_| join.is_some()).cloned().unwrap_or_default();
        inherited.retain(|w| join.is_some_and(|j| w.reaches(j.y)));
        let own_later: Vec<Later> = later.iter().filter(|l| l.si == si && l.page != ALONE).cloned().collect();
        let shared = !own_later.is_empty() || !inherited.is_empty();
        view.sections[si].flow.may_float |= shared;
        let placing = super::uneven(&section) || view.sections[si].flow.may_float;
        let total_blocks = view.sections[si].flow.blocks.len();
        let mut stream = UnitStream::new((0, 0), total_blocks, placing.then_some(ncols > 1));
        if let Some(s) = &mut stream.sheet {
            let left = emu_px(section.margin_left);
            s.across = columns.iter().map(|c| (left + c.0, left + c.0 + c.1)).collect();
            if section.rtl {
                s.across.reverse();
            }
        }
        let mut c = Cutter {
            si,
            ids: &footnotes,
            stories,
            columns,
            across: section.note_boxes().into_iter().map(|(x, w)| (emu_px(section.margin_left + x), emu_px(w).max(24.0))).collect(),
            reserve: 0.0,
            heads: None,
            head_tries: 0,
            before: String::new(),
            read: 0,
            total: total_blocks,
            pages: std::mem::take(&mut pages),
            checkpoints: std::mem::take(&mut checkpoints),
            from: sec_start_page,
            under: join,
            inherited,
            later: own_later,
            over: old_over,
            loose: false,
            moved_on: false,
            tried: 0,
            stream,
            next: Start::default(),
            page: None,
            most: None,
            broke: false,
            section,
            view: &mut *view,
            host: &mut *host,
        };
        let mut converged = false;
        let mut need_endnotes = false;

        // Clean last section whose endnote reference list changed in an earlier section:
        // keep all body/footnote pages, strip old endnotes, and only re-place endnotes.
        if clean_parity_ok && !endnotes_same_as_old {
            for (old_p, old_cp) in old_sec_pages.iter().zip(old_sec_cps).take_while(|p| !p.1.is_endnote_page) {
                c.reuse(old_p, old_cp, false);
            }
            (converged, need_endnotes) = (true, true);
        }

        // Determine prefix reuse and suffix convergence parameters for partial edits in this section.
        let partial = if can_reuse && !converged {
            match sec_dirty {
                Some(SectionDirty::Partial { dirty_lo, dirty_hi, delta, old_height }) => Some((*dirty_lo, *dirty_hi, *delta, *old_height)),
                // Only where it starts moved: its later pages can still come out the same.
                Some(SectionDirty::Clean) if !same_join => Some((0, 0, 0, c.flow().height)),
                _ => None,
            }
        } else {
            None
        };
        c.stream.keep_from = partial.map_or(usize::MAX, |p| p.1);

        if let Some((dirty_lo, _, _, _)) = partial {
            // Only reuse prefix pages when starting page parity of this section still matches
            // (or the section has no even header/footer).
            if start_parity_ok && same_join {
                let read = |(cp, p): &(&PageCheckpoint, &Page)| cp.is_body_page && cp.max_block_read < dirty_lo && p.endnotes.is_empty();
                let mut keep = old_sec_cps.iter().zip(old_sec_pages).take_while(read).count();
                // (What's placed on a page is known only from its first column on, and level columns are
                // made as one. In a paragraph with drawings of its own, the lines before a page depend on
                // what's on it too.)
                let whole = placing || c.balances() || !c.across.is_empty() || !c.view.style_index.is_empty();
                let blocks = &c.view.sections[si].flow.blocks;
                let drawn = |b: usize| matches!(blocks.get(b), Some(BlockBox::Para(p)) if !p.spec.drawings.is_empty());
                let inside = |cp: &PageCheckpoint| whole && cp.next.0 > 0 || placing && cp.next_sub > 0 && drawn(cp.next_block);
                while keep > 0 && inside(&old_sec_cps[keep - 1]) {
                    keep -= 1;
                }
                for (old_p, old_cp) in old_sec_pages[..keep].iter().zip(&old_sec_cps[..keep]) {
                    c.reuse(old_p, old_cp, true);
                }
                let at = c.next.at;
                c.stream.restart(&mut c.view.sections[si].flow, at);
            }
        }

        // Where the section's first page was shared, and its last page, whose columns were made
        // level together: they're kept or made again as one.
        let old_under = old_join.filter(|_| old_sec_pages.first().is_some_and(|p| p.joins));
        let old_level = old_sec_cps.last().map(|cp| cp.slot.1).filter(|_| c.balances());
        let old_body_len = old_sec_cps.iter().take_while(|cp| cp.is_body_page).count();

        while !converged {
            // Check suffix convergence at the start of a fresh page past `dirty_hi`.
            if let Some((_, _, delta, old_height)) = partial.filter(|p| c.next.at.0 >= p.1 && c.pages.len() > sec_start_page) {
                let (block, sub) = c.next.at;
                let target = (block as isize - delta, sub);
                let start = |cp: &PageCheckpoint| (cp.start_block as isize, cp.start_sub);
                let found =
                    old_sec_cps[..old_body_len].binary_search_by_key(&target, start).ok().filter(|k| *k > 0 && block < total_blocks);
                if let Some(old_k) = found.filter(|k| c.same_from(&old_sec_cps[*k], &old_sec_pages[*k], old_under, old_level, has_even_hf))
                {
                    if let Some(dy) = c.put_back(&old_sec_cps[old_k], &old_sec_pages[old_k], old_height) {
                        let pages_on = c.next.slot.1 as isize - old_sec_cps[old_k].slot.1 as isize;
                        for (sp, scp) in old_sec_pages[old_k..].iter().zip(&old_sec_cps[old_k..]) {
                            if !endnotes_same_as_old && scp.is_endnote_page {
                                break;
                            }
                            let mut p = sp.clone();
                            p.top += dy;
                            p.bottom += dy;
                            p.content_bottom += dy;
                            if let Some((y, _)) = &mut p.repeat {
                                *y += dy;
                            }
                            let mut cp = scp.clone();
                            cp.slot.1 = (cp.slot.1 as isize + pages_on) as usize;
                            cp.next.1 = (cp.next.1 as isize + pages_on) as usize;
                            if cp.is_body_page {
                                cp.start_block = (cp.start_block as isize + delta) as usize;
                                cp.max_block_read = (cp.max_block_read as isize + delta) as usize;
                                cp.next_block = (cp.next_block as isize + delta) as usize;
                                cp.start_block_y += dy;
                            } else {
                                cp.max_block_read = total_blocks.saturating_sub(1);
                                cp.next_block = total_blocks;
                            }
                            if !cp.going_in.is_empty() || !cp.going_out.is_empty() {
                                let moved = |g: &mut Going| g.block = (g.block as isize + delta) as usize;
                                cp.going_in.iter_mut().chain(&mut cp.going_out).for_each(moved);
                            }
                            c.reuse(&p, &cp, endnotes_same_as_old);
                        }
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
            let filled = c.fill();
            // (Found out as soon as its first page is full.)
            if c.pages.len() > sec_start_page && c.next.slot.1 == 1 {
                let more = over_before(&c.view.sections, &c.pages, &c.checkpoints, (si, sec_start_page), &c.over, later);
                if let Some(more) = more.or_else(|| (until == Some(si)).then(|| later.to_vec())) {
                    c.stream.finish(&mut c.view.sections[si].flow);
                    return Err(more);
                }
            }
            if filled == Filled::End {
                break;
            }
        }
        if !converged {
            c.finish();
            need_endnotes = true;
        }
        if placing {
            find_floats(&mut c.view.sections[si].flow);
        }
        if let Some(more) = over_before(&c.view.sections, &c.pages, &c.checkpoints, (si, sec_start_page), &c.over, later) {
            return Err(more);
        }
        if until == Some(si) {
            return Err(later.to_vec());
        }
        over.push(std::mem::take(&mut c.over));
        loose.push(c.loose || converged && old_loose);
        placed.push(if converged && c.stream.sheet.is_some() { old_placed } else { c.stream.on_page() });
        // Endnotes follow the document's last line, above that page's footnotes, continuing on
        // new pages when they run out of room.
        if is_last_section && need_endnotes && !endnotes.is_empty() {
            let y0 = c.pages.last().map_or(0.0, |p| p.body_y + p.content_bottom - p.top + NOTE_SEPARATOR);
            let first_room = c.pages.last().map_or(0.0, |p| p.notes_bottom - notes_height(p) - y0).max(0.0);
            let next_extra_even = next_shown(&c.pages, si, &c.section, false).is_multiple_of(2);
            let first_extra_slot = (c.next.slot.0, c.next.slot.1 == 0, c.under.filter(|_| c.next.slot.1 == 0));
            let can_reuse_slices = old_cache.endnotes.as_ref().is_some_and(|ce| {
                !super::uneven(&c.section)
                    && ce.order == endnotes
                    && ce.text_w_bits == note_w.to_bits()
                    && (ce.extra_pages.is_empty() || !has_even_hf || ce.first_extra_even == next_extra_even)
                    && (ce.extra_pages.is_empty() || ce.first_extra_slot == first_extra_slot)
                    && ((ce.first_room - first_room).abs() < 1e-4
                        || (ce.first_page_slices.is_empty()
                            && (first_room <= ce.first_room + 1e-4
                                || c.view
                                    .note_cached(c.host, endnotes[0], note_w)
                                    .is_some_and(|n| n.cut(0.0, first_room).is_none_or(|c| c <= 1e-6 && c < n.flow.height - 0.01)))))
            });

            if can_reuse_slices {
                let ce = old_cache.endnotes.as_ref().unwrap();
                if let Some(p) = c.pages.last_mut() {
                    p.endnotes_y = y0;
                    p.endnotes = ce.first_page_slices.clone();
                }
                for extra_slices in &ce.extra_pages {
                    if let Some(s) = extra_slices.first() {
                        c.next.slot = c.note_slot(c.next.slot, (s.note, s.top));
                    }
                    c.notes_page(Vec::new(), Vec::new(), true);
                    if let Some(p) = c.pages.last_mut() {
                        p.endnotes_y = p.body_y + NOTE_SEPARATOR;
                        p.endnotes = extra_slices.clone();
                    }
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
                    let Some(p) = c.pages.last() else { break };
                    let room = p.notes_bottom - notes_height(p) - y;
                    let column = c.column((p.column as usize, 0));
                    let mut placed = Vec::new();
                    place_notes(c.view, c.host, &c.pages, column, &mut pending, room, fresh_en, &mut placed);
                    if !fresh_en {
                        first_page_slices = placed.clone();
                    } else {
                        extra_pages.push(placed.clone());
                    }
                    if let Some(p) = c.pages.last_mut() {
                        if p.endnotes.is_empty() {
                            p.endnotes_y = y;
                        }
                        p.endnotes.extend(placed);
                    }
                    if pending.is_empty() {
                        break;
                    }
                    c.next.slot = c.note_slot(c.next.slot, pending[0]);
                    c.notes_page(Vec::new(), Vec::new(), true);
                    fresh_en = true;
                    y = c.pages.last().map_or(0.0, |p| p.body_y + NOTE_SEPARATOR);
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

        (pages, checkpoints) = (c.pages, c.checkpoints);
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
            lead: 0.0,
            header: None,
            footer: None,
            footnotes: Vec::new(),
            notes_bottom: emu_px(s.page_height - s.margin_bottom),
            content_bottom: 0.0,
            endnotes: Vec::new(),
            endnotes_y: 0.0,
            column: 0,
            more: Vec::new(),
            joins: false,
            blank: false,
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
        placed,
        over,
        loose,
        later: Vec::new(),
        steps: 0,
        split_pages: None,
        endnotes: next_cached_endnotes,
        block_endnote_refs,
        endnote_refs_valid: true,
        #[cfg(test)]
        filled: 0,
        #[cfg(test)]
        endnote_slice_reuses,
        #[cfg(test)]
        endnote_slice_rebuilds,
    };
    Ok((pages, cache))
}

#[cfg(test)]
mod tests {
    use office_engine::flow::Keep;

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
