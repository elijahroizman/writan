//! What pages are filled with: the lines and table rows of a section's flow, a block at a time as
//! pagination comes to it ([`UnitStream`]). It cuts the rows that go on on the next page, and in a
//! section with something that floats or with columns of different widths, it places each block in
//! the column that's being filled, clear of what's on that page ([`Sheet`]).

use std::collections::HashMap;
use std::sync::Arc;

use office_core::model::{Block, Body, Inline, Table};
use office_core::xml::{ns, Element};
use office_engine::cuts::Stop;
use office_engine::floats::{self, below, Across, Column};
use office_engine::flow::{cap_beside, BlockBox, Cache, CellBox, FlowLayout, Keep, ParaBox, TableBox};
use office_engine::measure::Measurer;
use office_engine::para::{Ctx, Gap, LineEnd, Spacing};
use office_engine::pos::Path;

use super::drawings::{self, Paper};
use super::paginate::doc_blocks;
use super::{PagePart, WordView};

/// Something that goes on one page: a line of a paragraph, or a table row, which is cut in two when
/// it doesn't fit ([`UnitStream::split`]).
#[derive(Clone, Debug)]
pub(super) struct Unit {
    /// Local index into `SectionFlow.flow.blocks`.
    pub(super) block: usize,
    /// Sub-unit index within `block` (0-based line or table row).
    pub(super) sub: usize,
    pub(super) top: f64,
    pub(super) bottom: f64,
    /// How much of that is only line spacing below its text, which can go past the end of the page, as in Word.
    pub(super) spare: f64,
    /// Which of its paragraph's units it is (0 for a row). The floats a line moved down past are a
    /// unit of their own before it.
    pub(super) line: usize,
    /// The line of text it is, or that its floats are above, of how many.
    pub(super) text: (usize, usize),
    pub(super) keep: Keep,
    /// A page break ends this line.
    pub(super) break_after: bool,
    /// A column break ends this line.
    pub(super) col_break: bool,
    /// The footnotes referenced in it, by index in the layer's `notes`.
    pub(super) notes: Vec<usize>,
    /// The row of a table in the text it is, or is the part of on a page.
    pub(super) row: Option<usize>,
}

pub(super) const FOOTNOTE: &str = "footnoteReference";

/// The note ids referenced inside a raw inline, by `local` (`footnoteReference` or
/// `endnoteReference`).
pub(super) fn note_refs(el: &Element, local: &str, out: &mut Vec<String>) {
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
pub(super) fn block_notes(blocks: &[Block], local: &str, ids: &HashMap<String, usize>, out: &mut Vec<usize>) {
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

/// How much of line `i` is only spacing below what's on it: not inside the paragraph's borders, nor beside a
/// drawing that goes down into it.
pub(super) fn spare(p: &ParaBox, i: usize) -> f64 {
    let l = &p.layout.lines[i];
    match p.spec.spacing {
        Spacing::Multiple(m) if m > 1.0 && p.spec.frame.is_none() => {
            (l.top + l.height - p.line_reach(i)).clamp(0.0, l.height * (1.0 - 1.0 / m))
        }
        _ => 0.0,
    }
}

pub(super) fn push_block_units(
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
                    spare: spare(p, i),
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
                        spare: 0.0,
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
            block_notes(own_blocks(t, body), FOOTNOTE, ids, &mut notes);
            let bottom = if float.y_on_paper { at } else { t.y + t.height };
            let keep = Keep { with_next: true, ..Keep::default() };
            out.push(Unit {
                block: block_idx,
                sub: *sub,
                notes,
                top: y + at,
                bottom: y + bottom,
                spare: 0.0,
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
                    } else if k == 0 && t.frame().is_some() {
                        // (A frame with no room to float.)
                        block_notes(own_blocks(t, body), FOOTNOTE, ids, &mut notes);
                    }
                    out.push(Unit {
                        block: block_idx,
                        sub: *sub,
                        notes,
                        top: y + t.y + top,
                        bottom: y + t.y + bottom,
                        spare: 0.0,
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
            if !ids.is_empty() {
                place_notes_of(t, 0, y + t.y, body, ids, &mut out[first..]);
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

/// The space above the first line in a content control, which a page or column that starts there leaves out as it
/// does a paragraph's.
fn lead(block: &BlockBox) -> f64 {
    let BlockBox::Preview { flow, .. } = block else { return 0.0 };
    match flow.blocks.first() {
        Some(BlockBox::Para(p)) => p.y,
        Some(inner @ BlockBox::Preview { y, .. }) => y + lead(inner),
        _ => 0.0,
    }
}

/// The blocks of a story that `t` shows: the table itself, or those in a frame.
fn own_blocks<'a>(t: &TableBox, story: &'a [Block]) -> &'a [Block] {
    let first = t.path.block() as usize;
    let end = first + t.frame().map_or(1, |f| f.blocks.len());
    office_engine::pos::blocks_at(story, t.path.container()).and_then(|b| b.get(first..end)).unwrap_or_default()
}

/// The table at `path` in a story.
pub(super) fn table_at<'a>(story: &'a [Block], path: &Path) -> Option<&'a Table> {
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
        BlockBox::Table(t) => each_note(t, y + t.y, story, ids, out),
        BlockBox::Preview { y: top, flow, blocks, .. } => {
            flow.blocks.iter().for_each(|b| notes_in(b, y + top, blocks, ids, out));
        }
        BlockBox::Empty { .. } => {}
    }
}

/// Gives the pieces of the rows of a table from `row` on, `units`, the footnotes referenced in each:
/// those of cells that go on over several of them by the lines they're on. The table is at `y`.
pub(super) fn place_notes_of(t: &TableBox, row: usize, y: f64, story: &[Block], ids: &HashMap<String, usize>, units: &mut [Unit]) {
    if units.iter().all(|u| u.notes.is_empty()) {
        return;
    }
    let split = |c: &CellBox| c.row_span > 1 || t.pieces(c.row as usize).nth(1).is_some();
    let mut found = Vec::new();
    for (i, _) in t.cells.iter().enumerate().filter(|(_, c)| (c.row + c.row_span) as usize > row && split(c)) {
        let before = found.len();
        cell_notes(t, i, y, story, ids, &mut found);
        let notes = &found[before..];
        if !notes.is_empty() {
            units.iter_mut().for_each(|u| u.notes.retain(|n| !notes.iter().any(|f| f.1 == *n)));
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

pub(super) fn flow_units(flow: &FlowLayout, y: f64, body: &[Block], ids: &HashMap<String, usize>, out: &mut Vec<Unit>) {
    for (bi, block) in flow.blocks.iter().enumerate() {
        let mut sub = 0;
        push_block_units(block, bi, &mut sub, y, body, ids, out);
    }
}

/// Lazily builds `Unit`s one `BlockBox` at a time starting from `start_block`, so incremental
/// pagination never materializes units for reused prefix or converged suffix blocks.
pub struct UnitStream {
    pub(super) units: Vec<Unit>,
    pub(super) next_block: usize,
    total_blocks: usize,
    /// How far the blocks from `next_block` on have to move yet, for the rows cut before them.
    moved: f64,
    /// The first unit's place in its block, when the stream starts inside one: what's before stays cut
    /// as it is.
    resume: (usize, usize),
    spot: Option<Spot>,
    /// The blocks that are cut or placed again, as they were: put back where the pages come out the same.
    before: Vec<(usize, BlockBox)>,
    /// The first block worth keeping there: those before were edited.
    pub(super) keep_from: usize,
    /// For a section whose blocks are placed as their columns fill.
    pub(super) sheet: Option<Box<Sheet>>,
}

/// What floats: its block, and which of the paragraph's drawings it is.
type Key = (usize, usize);

/// A table that floats. (Each part of it after the first counts down from here.)
pub(super) const TABLE: usize = usize::MAX;

/// The drawings of a paragraph that count from its place, after the ones placed on the page.
pub(super) const OWN: usize = 1 << 20;
const OWNS: std::ops::Range<usize> = OWN..TABLE / 2;

/// Something in the way of text on a page, on the paper, and the line of its paragraph it goes with.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct InWay {
    key: Key,
    pub(super) line: usize,
    gaps: Vec<Gap>,
    /// For a drawing: how far across it goes. Where text doesn't go beside it is all of the columns it's
    /// in, and a section it shares the page with can have others.
    across: Option<(f64, f64)>,
    /// It stays where it is on the page when its text moves.
    fixed: bool,
    /// How often it has moved since it was first found to be in the way of text before it, and the left
    /// edge of the last column it has been in.
    moves: usize,
    from: f64,
}

/// A table that floats and goes on in the next column: its block, where its part before that starts,
/// and the row the rest starts with, as [`Stop::row`] has it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Going {
    pub(super) block: usize,
    /// How many parts are before it.
    parts: usize,
    from: f64,
    row: (usize, Option<(f64, bool)>),
    /// The left edge of its column.
    x: f64,
    /// Where that part ends in the flow: the next is below it there.
    pub(super) end: f64,
}

/// Where a column starts inside a paragraph: its line, whether only the text of that goes there, its
/// drawings being on the page before, and the place in the flow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    line: usize,
    text: bool,
    y: f64,
}

/// The page that's being filled: what's in the way of its text.
#[derive(Default)]
pub struct Sheet {
    pub(super) column: Column,
    /// What's in the way in that column, in the flow.
    gaps: Vec<Gap>,
    /// How far into the margin its drop caps go.
    margin: f64,
    placed: Vec<InWay>,
    /// What turned out to be in the way of text that was there before it: known from the start when
    /// the page is filled again.
    known: Vec<InWay>,
    /// Blocks that go on the next page: what floats from them pushed them there.
    stop: Vec<usize>,
    /// Those of them that go there however often the page is filled.
    stopped: Vec<usize>,
    /// Blocks, and lines of them, that don't go in a column before the one at this left edge.
    pins: Vec<((usize, usize), f64)>,
    /// Tables that float from here but start in the next column, for want of room.
    later: Vec<usize>,
    /// The page has to be filled again, and how often it was.
    pub(super) again: bool,
    pub(super) tries: usize,
    /// The columns filled before this one on the page, on the paper.
    pub(super) others: Vec<Gap>,
    pub(super) going: Vec<Going>,
    /// The bottom of the parts of tables that go on in this column, and the notes in them.
    pub(super) floor: f64,
    /// Where the lowest of those starts.
    pub(super) lowest: f64,
    pub(super) float_notes: Vec<usize>,
    /// The tables placed on the paper that keep clear of its notes: how far down each goes.
    pub(super) low: Vec<Gap>,
    /// How much room those leave for the notes.
    pub(super) notes: f64,
    /// The last block that was looked at for this page.
    pub(super) read: usize,
    /// The last of the blocks that start at the column's top, with what floats beside it.
    start: Option<usize>,
    pub(super) paper: PaperSize,
    /// The column is what's left of a page under another section: what doesn't fit there needn't be cut.
    pub(super) shared: bool,
    /// How far across the paper a table that goes on in the column can be: up to the next column, or the edge.
    pub(super) right: f64,
    /// The block it was last asked for, laid out for the widths of the columns it goes on in.
    laid: Vec<(usize, f64, Arc<BlockBox>)>,
    /// The section has several columns.
    pub(super) columns: bool,
    /// Where they are on the paper, from left to right.
    pub(super) across: Vec<(f64, f64)>,
    /// Places text keeps clear of, since a drawing ended up over it there, and how much lower paragraphs start for
    /// theirs to be clear of the text before them.
    kept: Vec<Gap>,
    lower: Vec<(usize, f64)>,
    /// Drawings the text before them makes room for, where they were last: their paragraph starts low enough for them to
    /// be there again. With how often each has moved further.
    held: Vec<(InWay, usize)>,
    /// Those that went back and forth all the same.
    unheld: Vec<Key>,
    /// How often one of those was added.
    pub(super) rounds: usize,
}

/// A line of text on a page, or a table row: where it is on the paper, its section, block and line, and the left edge
/// of its column.
#[derive(Clone, Debug)]
pub(super) struct Line {
    at: Gap,
    section: usize,
    block: usize,
    line: usize,
    column: f64,
}

/// The text on a part of a page, which has blocks `on`: its lines, and the rows of its tables that don't float.
pub(super) fn lines_on(view: &mut WordView, host: &mut dyn Measurer, part: &PagePart, on: std::ops::RangeInclusive<usize>) -> Vec<Line> {
    fn add(ctx: &mut Ctx, b: &BlockBox, dy: f64, (top, bottom): (f64, f64), out: &mut Vec<(Gap, usize)>) {
        let mut push = |x, (from, to): (f64, f64), line| {
            if from >= top - 0.01 && from < bottom - 0.01 {
                out.push((Gap { x, y: (from, to), table: true, at: None, after: 0 }, line));
            }
        };
        match b {
            BlockBox::Para(p) => {
                for (i, l) in p.layout.lines.iter().enumerate() {
                    let (y, found) = (dy + p.y + l.top, floats::stretches(ctx, &p.spec, l));
                    // (Without text it's there all the same, and in no one's way.)
                    let none = found.is_empty().then_some((f64::MAX, f64::MIN));
                    found.into_iter().chain(none).for_each(|x| push(x, (y, y + l.height), i));
                }
            }
            BlockBox::Table(t) if t.anchor.is_none() => {
                let pieces = (0..t.rows.len()).flat_map(|r| t.pieces(r));
                pieces.for_each(|(from, to)| push(t.across_at(from + 0.02), (dy + t.y + from, dy + t.y + to), 0));
            }
            BlockBox::Preview { y, flow, .. } => flow.blocks.iter().for_each(|b| add(ctx, b, dy + y, (top, bottom), out)),
            _ => {}
        }
    }
    let WordView { sections, measure, styles, .. } = view;
    let mut ctx = Ctx { host, measure, styles };
    let blocks = &sections[part.section].flow.blocks;
    let paper = Column { top: part.top, bottom: part.bottom, x: part.body_x, y: part.body_y, width: 0.0 };
    let mut out = Vec::new();
    for (block, b) in blocks.iter().enumerate().take(*on.end() + 1).skip(*on.start()) {
        let mut lines = Vec::new();
        add(&mut ctx, b, 0.0, (part.top, part.bottom), &mut lines);
        if let (Some((_, height)), BlockBox::Table(t), Some((_, 0))) = (part.repeat, b, lines.first().filter(|_| out.is_empty())) {
            // With the header rows it repeats there.
            let y = (part.top - height, part.top);
            lines.push((Gap { x: t.across_at(part.top - t.y + 0.02), y, table: true, at: None, after: 0 }, 0));
        }
        let line = |(g, line)| Line { at: paper.on_paper(&g), section: part.section, block, line, column: part.body_x };
        out.extend(lines.into_iter().map(line));
    }
    out
}

/// The paper and what's inside its margins: left, top, width and height; and whether its number is odd.
#[derive(Clone, Copy, Default)]
pub struct PaperSize {
    pub(super) size: (f64, f64),
    pub(super) margins: (f64, f64, f64, f64),
    pub(super) odd: bool,
}

/// How often a page is filled again before things stay where they are, and how often for one of them.
pub(super) const MOST_TRIES: usize = 24;
const MOST_MOVES: usize = 2;

/// The places kept clear of what doesn't stay where it is.
const KEPT: Key = (usize::MAX, 2);

/// How often a drawing the text makes room for can move further, and how often a page is filled again to keep more
/// places clear.
const MOST_HELD: usize = 6;
const MOST_KEPT: usize = 48;

/// How often a paragraph and its drawings on the page are placed again for each other.
const MOST_ROUNDS: usize = 4;

/// A drawing of a paragraph that's placed on the page: which it is, the line it's anchored on, and what it
/// puts in the way.
type Placed = (usize, usize, What);

/// What something puts in the way of text, as [`InWay`] has it.
#[derive(Clone, Default)]
struct What {
    gaps: Vec<Gap>,
    across: Option<(f64, f64)>,
    fixed: bool,
}

/// Lays a block out clear of what's in its way.
type Lay<'a> = &'a mut dyn FnMut(&mut Ctx, &mut Cache, &mut [BlockBox], &[Gap]);

/// Whether these are in the same places.
fn same_gaps(a: &[Gap], b: &[Gap]) -> bool {
    let near = |(a, b): (&Gap, &Gap)| {
        let pairs = [(a.x.0, b.x.0), (a.x.1, b.x.1), (a.y.0, b.y.0), (a.y.1, b.y.1)];
        pairs.iter().all(|(a, b)| (a - b).abs() < 0.5 || a == b)
    };
    a.len() == b.len() && a.iter().zip(b).all(near)
}

/// Whether row `r` of a table at `y` is where flow y `at` is.
pub(super) fn holds(t: &TableBox, y: f64, r: usize, at: f64) -> bool {
    t.rows.get(r).is_some_and(|row| (y + row.y - 0.01..=y + row.y + row.height + 0.01).contains(&at))
}

/// The room a row has on a page.
pub(super) struct RowRoom<'a> {
    /// The page's first unit.
    pub(super) first: usize,
    /// Where the page's room ends in the flow, above the notes it has.
    pub(super) bottom: f64,
    /// What the line above the notes takes when there isn't one yet.
    pub(super) sep: f64,
    /// The notes that take no more room: on the page already, or waiting for the next.
    pub(super) seen: &'a [usize],
    pub(super) note_w: f64,
    pub(super) ids: &'a HashMap<String, usize>,
}

impl InWay {
    /// Whether some of it is below `y` on the paper.
    pub(super) fn reaches(&self, y: f64) -> bool {
        self.gaps.iter().any(|g| g.y.1 > y + 0.01)
    }

    pub(super) fn meets(&self, x: (f64, f64), y: (f64, f64)) -> bool {
        self.gaps.iter().any(|g| g.meets(x, y))
    }

    /// Whether it's the same thing in the same place.
    pub(super) fn same(&self, other: &InWay) -> bool {
        self.key == other.key && same_gaps(&self.gaps, &other.gaps)
    }
}

impl Sheet {
    /// Whether a drawing is in the way on the page, and how far up those of this section go that go along with its text.
    pub(super) fn draws(&self) -> (bool, f64) {
        let drawings = self.placed.iter().filter(|w| w.across.is_some());
        let moves = drawings.clone().filter(|w| !w.fixed && w.key.0 != usize::MAX);
        (drawings.clone().next().is_some(), moves.flat_map(|w| &w.gaps).map(|g| g.y.0).fold(f64::MAX, f64::min))
    }

    /// Whether block `b` was taken to the next page by what floats from it.
    pub(super) fn stops(&self, b: usize) -> bool {
        self.stop.contains(&b)
    }

    /// Whether line `line` of block `b` belongs in a column after this one.
    pub(super) fn pinned_later(&self, b: usize, line: usize) -> bool {
        self.pins.iter().any(|p| p.0 == (b, line) && p.1 > self.column.x + 0.01)
    }

    /// What a drawing puts in the way on the page, given what that is on the paper and how far across the
    /// drawing goes: where text doesn't go beside it, all of the columns it's in. One placed from its text
    /// (`own`) is in the way of that.
    fn in_way(&self, gaps: impl Iterator<Item = Gap>, across: (f64, f64), own: bool) -> Vec<Gap> {
        let here = |c: &(f64, f64)| (c.0 - self.column.x).abs() < 0.01;
        let meets = |c: &(f64, f64)| c.0 < across.1 && across.0 < c.1 || own && here(c);
        // (One that's in none of them is by the nearest, whichever is being filled.)
        let apart = |i: &usize| (self.across[*i].0 - across.1).max(across.0 - self.across[*i].1);
        let nearest = || (0..self.across.len()).min_by(|a, b| apart(a).total_cmp(&apart(b)));
        let first = self.across.iter().position(meets).or_else(nearest);
        let last = self.across.iter().rposition(meets).or(first);
        // (Up to the middle of the room between two columns, or past it where the drawing goes further: a section it
        // shares the page with can have text there.)
        let middle = |i: usize| (self.across[i].1 + self.across[i + 1].0) / 2.0;
        let from = first.filter(|&i| i > 0).map_or(f64::MIN, |i| middle(i - 1).min(across.0 - 1.0));
        let to = last.filter(|&i| i + 1 < self.across.len()).map_or(f64::MAX, |i| middle(i).max(across.1 + 1.0));
        let within = |(a, b): (f64, f64)| (if a < -1e12 { from } else { a }, if b > 1e12 { to } else { b });
        gaps.map(|g| Gap { x: within(g.x), table: true, ..g }).collect()
    }

    /// Whether something other than what's anchored in block `k` is in the way in this column above `y`.
    pub(super) fn others_above(&self, k: usize, y: f64) -> bool {
        let (c, y) = (&self.column, y - self.column.top + self.column.y);
        let across = (c.x, c.x + c.width);
        self.placed.iter().any(|w| w.key.0 != k && w.meets(across, (c.y, y)))
    }

    /// What the blocks before `k` put in the way.
    fn before(&self, k: usize) -> Vec<Gap> {
        let earlier = |w: &&InWay| w.key.0 < k || w.key.0 == usize::MAX;
        self.placed.iter().filter(earlier).flat_map(|w| &w.gaps).map(|g| self.column.gap(g)).collect()
    }
}

impl UnitStream {
    /// A stream from a unit of a block on. `columns` is for a section whose blocks are placed as their
    /// columns fill: whether it has several.
    pub(super) fn new(resume: (usize, usize), total_blocks: usize, columns: Option<bool>) -> Self {
        let next_block = resume.0.min(total_blocks);
        let sheet = columns.map(|columns| Box::new(Sheet { columns, ..Sheet::default() }));
        Self { units: Vec::new(), next_block, total_blocks, moved: 0.0, resume, spot: None, before: Vec::new(), keep_from: 0, sheet }
    }

    /// Makes block `bi`'s tables whole again, to be cut anew: from where the stream starts, in the
    /// block it starts in.
    fn uncut(&mut self, flow: &mut FlowLayout, bi: usize, body: &[Block]) {
        let block = &mut flow.blocks[bi];
        if !block.is_cut() {
            return;
        }
        if bi >= self.keep_from && !self.before.iter().any(|b| b.0 == bi) {
            self.before.push((bi, block.clone()));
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
        if self.sheet.is_none() {
            self.moved += by;
            flow.height += by;
        }
    }

    /// Moves the blocks the stream didn't come to where they go now.
    pub(super) fn finish(&mut self, flow: &mut FlowLayout) {
        let by = std::mem::take(&mut self.moved);
        if by != 0.0 {
            flow.blocks[self.next_block..].iter_mut().for_each(|b| b.move_by(by));
        }
    }

    /// How much taller the blocks from `from` on get when they're put back as they were cut before.
    pub(super) fn put_back_by(&self, flow: &FlowLayout, from: usize) -> f64 {
        let was = self.before.iter().filter(|b| b.0 >= from && b.0 < self.next_block);
        let height = |b: &BlockBox| b.bottom_y() - b.top_y();
        was.map(|(i, b)| height(b) - height(&flow.blocks[*i])).sum()
    }

    /// Puts the blocks from `from` on back as they were cut before.
    pub(super) fn put_back(&mut self, flow: &mut FlowLayout, from: usize) {
        for (i, mut was) in std::mem::take(&mut self.before).into_iter().filter(|b| b.0 >= from) {
            let now = &flow.blocks[i];
            was.move_by(now.top_y() - was.top_y());
            let by = was.bottom_y() - now.bottom_y();
            flow.blocks[i] = was;
            // (Columns of different widths can have gone back to before it.)
            flow.blocks[i + 1..self.next_block.max(i + 1)].iter_mut().for_each(|b| b.move_by(by));
            self.move_after(flow, by);
        }
    }

    /// [`Self::put_back`], for blocks placed as their columns fill, which are `dy` further down now.
    pub(super) fn put_back_placed(&mut self, flow: &mut FlowLayout, from: usize, dy: f64) {
        // (With the drop cap that's beside the first, which can be the last block of the page before.)
        let from = from - usize::from(from > 0 && from < flow.blocks.len() && cap_beside(&flow.blocks, from - 1));
        for (i, was) in std::mem::take(&mut self.before).into_iter().filter(|b| b.0 >= from) {
            flow.blocks[i] = was;
        }
        flow.blocks[from..].iter_mut().for_each(|b| b.move_by(dy));
    }

    /// Whether block `bi` is cut the same way as it was up to the start of its unit `sub`, which is at
    /// `y` in the flow.
    pub(super) fn same_cuts(&self, flow: &FlowLayout, bi: usize, y: f64) -> bool {
        let Some((_, was)) = self.before.iter().find(|b| b.0 == bi) else { return !flow.blocks[bi].is_cut() };
        let y = y - flow.blocks[bi].top_y() + 0.01;
        let cuts = |b: &BlockBox| {
            let mut out = Vec::new();
            b.clone().each_table(&mut |t, dy, _| {
                out.extend(t.cuts.iter().map(|c| (dy + c.end, dy + c.y)).filter(|c| c.1 <= y));
                true
            });
            out
        };
        let (a, b) = (cuts(was), cuts(&flow.blocks[bi]));
        a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4)
    }

    /// Changes the table of the row at unit `i` with `change`, given the row and where the table is
    /// in the flow, which answers whether it did. Then it brings the units after that up to date, and the
    /// notes of all from unit `first` on. With `new`, the row is one piece more.
    #[allow(clippy::too_many_arguments)]
    fn change_row(
        &mut self,
        view: &mut WordView,
        si: usize,
        (first, i): (usize, usize),
        ids: &HashMap<String, usize>,
        new: bool,
        change: &mut dyn FnMut(&mut TableBox, usize, f64) -> bool,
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
        let mut rows = units.len();
        flow.blocks[k].each_table(&mut |t, dy, own| {
            let body = own.unwrap_or(body);
            let y = y0 + dy;
            if !holds(t, y, r, at) {
                return true;
            }
            // (Most pages end between two rows of a long table, with nothing to move.)
            if !change(t, r, y) {
                return false;
            }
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
            if !ids.is_empty() {
                // (A cell that runs on from a row before can have its note in that one, on this page.)
                let first = units[first..i].iter().rposition(|u| u.block != k || u.top < y - 0.01).map_or(first, |n| first + n + 1);
                place_notes_of(t, units[first].row.unwrap_or(r), y, body, ids, &mut units[first..rows]);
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
    pub(super) fn split(&mut self, view: &mut WordView, host: &mut dyn Measurer, si: usize, i: usize, room: &RowRoom, force: bool) -> bool {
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
                                cell_notes(t, i, y, own.unwrap_or(body), ids, &mut found);
                            }
                        }
                        found.retain(|f| unit.notes.contains(&f.1) && !room.seen.contains(&f.1));
                        for (end, n) in found {
                            notes.insert(notes.partition_point(|m| m.0 <= end), (end, n, 0.0, 0.0));
                        }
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
                for n in &mut notes {
                    if let Some(c) = view.note_cached(host, n.1, room.note_w) {
                        (n.2, n.3) = (c.flow.height, c.lines.first().map_or(0.0, |l| l.1));
                    }
                }
            }
        }
        let Some(end) = cut else { return false };
        self.change_row(view, si, (room.first, i), ids, true, &mut |t, r, y| {
            t.cut_row(r, unit.top - y, end, end, forced);
            true
        });
        true
    }

    /// Moves what the cells that run on into the row at unit `i` have left to the page it starts, when
    /// the page before started with unit `first`.
    pub(super) fn cut_above(&mut self, view: &mut WordView, si: usize, first: usize, i: usize, ids: &HashMap<String, usize>) {
        let top = self.units[first].top;
        if let Some(at) = self.units.get(i).filter(|u| u.row.is_some()).map(|u| u.top) {
            self.change_row(view, si, (first, i), ids, false, &mut |t, r, y| {
                // (A row that's cut there is dealt with.)
                at <= y + t.rows[r].y + 0.01 && t.cut_above(r, top - y)
            });
        }
    }

    /// Starts over at unit `at.1` of block `at.0`, in the column that comes next.
    pub(super) fn restart(&mut self, flow: &mut FlowLayout, at: (usize, usize)) {
        self.finish(flow);
        self.units.clear();
        (self.next_block, self.resume, self.spot) = (at.0.min(self.total_blocks), at, None);
    }

    /// The unit at a place in a block, that is or comes next.
    pub(super) fn index(&self, at: (usize, usize)) -> usize {
        // (One that starts over there, or places its blocks column by column, starts with that block.)
        if self.sheet.is_some() || self.units.is_empty() {
            at.1
        } else {
            self.units.partition_point(|u| (u.block, u.sub) < at)
        }
    }

    /// The unit the column starts with, once it's entered.
    pub(super) fn first(&self) -> usize {
        self.resume.1
    }

    /// Goes to the next page: nothing of this one's is in the way there.
    /// `inherited` and `later` are in the way there: from the section before this one on the page, and from
    /// those after.
    pub(super) fn new_page(&mut self, paper: PaperSize, inherited: &[InWay], later: &[InWay]) {
        let Some(s) = &mut self.sheet else { return };
        (s.placed, s.known, s.stop, s.others, s.low) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        (s.paper, s.tries, s.notes, s.again, s.later, s.read) = (paper, 0, 0.0, false, Vec::new(), 0);
        s.pins.clear();
        s.stopped.clear();
        s.unheld.clear();
        (s.kept, s.lower, s.held, s.rounds) = (Vec::new(), Vec::new(), Vec::new(), 0);
        for (k, w) in inherited.iter().map(|w| (0, w)).chain(later.iter().map(|w| (1, w))) {
            let gaps = match w.across {
                Some(across) => {
                    // (Its edges are its own, or where the text beside it ends in that section.)
                    let open =
                        |(a, b): (f64, f64)| (if a < across.0 - 0.5 { f64::MIN } else { a }, if b > across.1 + 0.5 { f64::MAX } else { b });
                    s.in_way(w.gaps.iter().map(|g| Gap { x: open(g.x), ..*g }), across, false)
                }
                None => w.gaps.clone(),
            };
            s.known.push(InWay { key: (usize::MAX, k), gaps, ..w.clone() });
        }
        s.placed = s.known.clone();
    }

    /// Fills the page again, with what's known of it now.
    pub(super) fn fill_again(&mut self) {
        let Some(s) = &mut self.sheet else { return };
        s.placed = s.known.iter().chain(s.held.iter().map(|h| &h.0)).cloned().collect();
        if !s.kept.is_empty() {
            s.placed.push(InWay { key: KEPT, line: 0, gaps: s.kept.clone(), across: None, fixed: true, moves: 0, from: 0.0 });
        }
        (s.others, s.low, s.again) = (Vec::new(), Vec::new(), false);
        s.tries += 1;
    }

    /// Works out where in the flow the column that starts at `at` starts, across `width`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn open(
        &mut self,
        view: &mut WordView,
        host: &mut dyn Measurer,
        si: usize,
        at: (usize, usize),
        spot: Option<Spot>,
        width: f64,
        ids: &HashMap<String, usize>,
    ) -> f64 {
        self.restart(&mut view.sections[si].flow, at);
        let (b, sub) = at;
        if b >= self.total_blocks {
            let flow = &view.sections[si].flow;
            return floats::end_of(&flow.blocks, b);
        }
        if sub == 0 {
            // At the first block that takes room there, with what floats beside it.
            let k = self.lay_beside(view, host, si, b, width);
            if let Some(s) = &mut self.sheet {
                s.start = Some(k);
            }
            let blocks = &view.sections[si].flow.blocks;
            return floats::start_of(blocks, k, !view.extras.adds_spacing).0 + lead(&blocks[k]);
        }
        if let Some(s) = &mut self.sheet {
            s.start = None;
        }
        self.keep(&view.sections[si].flow, b);
        self.push_units(view, si, b, ids);
        if let (Some(u), BlockBox::Table(t)) = (self.units.get(sub), &mut view.sections[si].flow.blocks[b]) {
            // From where the page before ended, not from below what was in its way here the last time.
            let (row, at) = (u.row.unwrap_or(0), u.top - t.y);
            let moved = t.cuts.iter().find(|c| (c.y - at).abs() < 0.01 && c.y > c.end + 0.01).map(|c| c.end);
            if let Some(end) = moved.filter(|_| t.anchor.is_none()) {
                t.move_rest(row, at, end);
                self.units.clear();
                self.push_units(view, si, b, ids);
            }
        }
        self.spot = spot;
        // (By its place where there is one: it can have fewer units now, as in `enter`.)
        let top = spot.map(|s| s.y).or_else(|| self.units.get(sub).map(|u| u.top));
        top.unwrap_or_else(|| floats::end_of(&view.sections[si].flow.blocks, b + 1))
    }

    /// Where unit `i` starts, when that's inside a paragraph.
    pub(super) fn spot(&self, flow: &FlowLayout, i: usize) -> Option<Spot> {
        let u = self.units.get(i).filter(|u| u.sub > 0)?;
        let BlockBox::Para(p) = &flow.blocks[u.block] else { return None };
        // A line goes on right under the one before, whatever was in its way there.
        let line = u.text.0;
        let text = i > 0 && self.units[i - 1].text.0 == line;
        let y = if text || line == 0 { p.y + p.layout.lines[line].page_from } else { floats::bottom_of(p, line - 1) };
        Some(Spot { line, text, y })
    }

    /// Whether a table that goes on in the column keeps its width there: unless that's narrower than the one it
    /// starts in, and it would cover the next or go off the paper.
    fn fits(&self, t: &TableBox) -> bool {
        self.sheet.as_ref().is_none_or(|s| s.column.width > t.across - 0.5 || s.column.x + t.x + t.width <= s.right + 0.5)
    }

    /// Block `b` laid out for a column of another width than the one it starts in.
    fn laid(&mut self, view: &mut WordView, host: &mut dyn Measurer, si: usize, b: usize, width: f64) -> Arc<BlockBox> {
        let Some(s) = &mut self.sheet else { return Arc::new(view.lay_block(host, si, b, width)) };
        s.laid.retain(|l| l.0 == b);
        if let Some(l) = s.laid.iter().find(|l| l.1 == width) {
            return l.2.clone();
        }
        let block = Arc::new(view.lay_block(host, si, b, width));
        s.laid.push((b, width, block.clone()));
        block
    }

    /// Lays the table in block `b` out for `column`, where that goes on with it `top` down the flow, and answers
    /// how high its header rows are above it when that's not as they are in the table. (First of all: whether
    /// they fit there depends on it.)
    pub(super) fn head(
        &mut self,
        view: &mut WordView,
        host: &mut dyn Measurer,
        si: usize,
        (b, top): (usize, f64),
        column: Column,
        ids: &HashMap<String, usize>,
    ) -> Option<f64> {
        self.sheet.as_mut()?.column = column;
        let BlockBox::Table(t) = &view.sections[si].flow.blocks[b] else { return None };
        let (fits, across, from) = (self.fits(t), t.across, top - t.y);
        if t.anchor.is_some() || fits && !t.spliced {
            return None;
        }
        let next = self.laid(view, host, si, b, if fits { across } else { column.width });
        let larger = !view.extras.adds_spacing;
        let WordView { sections, measure, styles, cache, .. } = &mut *view;
        let (BlockBox::Table(t), BlockBox::Table(next)) = (&mut sections[si].flow.blocks[b], &*next) else { return None };
        t.go_on_as(&mut Ctx { host, measure, styles }, cache, next, next.x - t.x, from, column.bottom - column.top, larger);
        let head = (!fits).then(|| {
            let known = t.heads.iter().find_map(|h| h.1.as_ref().filter(|h| h.across == next.across).cloned());
            known.unwrap_or_else(|| Arc::new(next.head(next.rows.iter().take_while(|r| r.header).count())))
        });
        t.heads.retain(|h| h.0 < from - 0.01);
        t.heads.push((from, head.clone()));
        self.units.clear();
        self.push_units(view, si, b, ids);
        head.map(|h| h.height)
    }

    /// Fills `column`, from where it was opened: goes on with the tables that float and with the block
    /// it starts in, clear of what's on the page.
    pub(super) fn enter(&mut self, view: &mut WordView, host: &mut dyn Measurer, si: usize, column: Column, ids: &HashMap<String, usize>) {
        let (b, sub) = self.resume;
        let Some(mut s) = self.sheet.as_mut() else { return };
        (s.column, s.margin) = (column, 0.0);
        (s.floor, s.lowest, s.gaps) = (f64::MIN, f64::MIN, s.placed.iter().flat_map(|w| &w.gaps).map(|g| column.gap(g)).collect());
        s.float_notes.clear();
        let body = doc_blocks(&view.doc);
        for g in std::mem::take(&mut s.going) {
            let BlockBox::Table(t) = &mut view.sections[si].flow.blocks[g.block] else { continue };
            let on_paper = t.float().is_some_and(|f| f.x_on_paper);
            if on_paper && (g.x - column.x).abs() > 0.01 {
                // It goes on in the same column of the next page.
                s.going.push(g);
                continue;
            }
            t.join_to(g.parts);
            let height = column.bottom - column.top;
            let header = Some(t.headers_over(g.row.0)).filter(|h| *h * 2.0 < height).unwrap_or(0.0);
            let x = (t.x, t.x + t.width);
            let top = below(&s.before(g.block), x, column.top, (header + 24.0).min(height));
            let top = if top + header + 24.0 > column.bottom { column.top } else { top };
            // (One that goes back and forth stays at its lowest.)
            let stays = s.known.iter().find(|w| w.key == (g.block, TABLE - g.parts - 1) && w.moves >= MOST_MOVES);
            let own = floats::around_table(t, 0.0, 0.0).y.0;
            let top = stays.map_or(top, |w| top.max(column.flow(w.gaps[0].y.0) - own));
            t.go_on(g.row, g.from, top + header - t.y, header);
            let from = top + header - t.y;
            let stop = t.stop(from, column.bottom - t.y, true);
            let bottom = t.y + stop.end.unwrap_or(from);
            s.floor = s.floor.max(bottom);
            s.lowest = s.lowest.max(top + header);
            if !ids.is_empty() {
                let mut found = Vec::new();
                if let BlockBox::Table(t) = &view.sections[si].flow.blocks[g.block] {
                    each_note(t, t.y, body, ids, &mut found);
                }
                s.float_notes.extend(found.iter().filter(|f| f.0 > top + header && f.0 <= bottom + 0.01).map(|f| f.1));
            }
            let BlockBox::Table(t) = &view.sections[si].flow.blocks[g.block] else { continue };
            s.going.extend(stop.row.map(|row| Going { row, from, parts: g.parts + 1, end: bottom, ..g }));
            let gap = floats::around_table(t, top, bottom);
            let (part, through) = (t.cuts.len(), t.float().is_some_and(|f| f.through));
            self.register((g.block, TABLE - part), 0, if through { Vec::new() } else { vec![gap] }, f64::MIN);
            let Some(back) = self.sheet.as_mut() else { return };
            s = back;
        }
        if sub == 0 || b >= self.total_blocks {
            return;
        }
        // The block it goes on with: its drawings on this page, then its text around everything.
        let spot = self.spot;
        let line = spot.map_or_else(|| self.units.get(sub).map_or(0, |u| u.text.0), |s| s.line);
        let text = spot.is_some_and(|s| s.text);
        // (With only the text of that line, its drawings are on the page before.)
        let from = line + usize::from(text);
        self.clear_of_paper(view, host, si, b, line, from, &mut |ctx, cache, blocks, gaps| {
            if let BlockBox::Para(p) = &mut blocks[b] {
                floats::go_on(ctx, cache, p, line, text, column.top, (column.width, 0.0), gaps);
            }
        });
        // What's in a content control, laid out for this column.
        let next = matches!(view.sections[si].flow.blocks[b], BlockBox::Preview { .. }).then_some(column.width);
        let next = next.map(|width| self.laid(view, host, si, b, width));
        let Some(s) = &mut self.sheet else { return };
        let larger = !view.extras.adds_spacing;
        let WordView { sections, measure, styles, cache, .. } = view;
        let blocks = &mut sections[si].flow.blocks;
        let mut ctx = Ctx { host, measure, styles };
        match &mut blocks[b] {
            BlockBox::Para(_) => self.own_drawings(&blocks[b], b, line, from),
            BlockBox::Table(t) if t.anchor.is_none() => {
                // (The column can start further down than it ended in the one before.)
                let from = self.units.get(sub).map_or(column.top, |u| u.top) - t.y;
                floats::clear_rows(t, from, column.top, column.bottom, &s.gaps);
            }
            BlockBox::Preview { y, flow, across, parted, .. } => {
                let at = self.units.get(sub).map_or(column.top, |u| u.top);
                let clear = s.gaps.iter().all(|g| !g.meets((0.0, column.width), (column.top, *y + flow.height)));
                if *parted || !clear || (*across - column.width).abs() > 0.01 || (column.top - at).abs() > 0.01 {
                    let gaps: Vec<Gap> = s.gaps.iter().map(|g| g.down(-*y)).collect();
                    let across = Across { width: column.width, x: 0.0, most: s.right - column.x, larger, bottom: column.bottom - *y };
                    if let Some(BlockBox::Preview { flow: next, .. }) = next.as_deref() {
                        floats::go_on_in(&mut ctx, cache, flow, next, (at - *y, column.top - *y), &across, &gaps);
                    }
                    *parted = true;
                }
            }
            _ => {}
        }
        self.units.clear();
        // (As it is now: its rows can be moved down past what's in their way.)
        push_block_units(&view.sections[si].flow.blocks[b], b, &mut 0, 0.0, doc_blocks(&view.doc), ids, &mut self.units);
        // (Its line can have fewer units now: what floats from it was on the page before.)
        if let Some(s) = spot {
            let at = |u: &Unit| u.text.0 == s.line;
            let i = if s.text { self.units.iter().rposition(at) } else { self.units.iter().position(at) };
            self.resume.1 = i.unwrap_or(sub);
        }
    }

    /// Lays block `k` out across the column, and what it floats beside: answers which block that is.
    fn lay_beside(&mut self, view: &mut WordView, host: &mut dyn Measurer, si: usize, mut k: usize, width: f64) -> usize {
        self.lay(view, host, si, k, width);
        while k + 1 < self.total_blocks {
            let floats = match &view.sections[si].flow.blocks[k] {
                BlockBox::Table(t) => t.float().is_some(),
                BlockBox::Para(p) => p.spec.floats,
                BlockBox::Empty { .. } => true,
                BlockBox::Preview { .. } => false,
            };
            if !floats {
                break;
            }
            self.lay(view, host, si, k + 1, width);
            let blocks = &view.sections[si].flow.blocks;
            if matches!(blocks[k], BlockBox::Para(_)) && !cap_beside(blocks, k) {
                break;
            }
            k += 1;
        }
        k
    }

    /// Lays block `k` out across the column.
    fn lay(&mut self, view: &mut WordView, host: &mut dyn Measurer, si: usize, k: usize, width: f64) {
        self.keep(&view.sections[si].flow, k);
        if let Some(s) = &mut self.sheet {
            s.read = s.read.max(k);
        }
        let block = &view.sections[si].flow.blocks[k];
        // (One that went on in another column is laid out for that from there on.)
        if matches!(block, BlockBox::Preview { parted: true, .. }) || block.across().is_none_or(|w| (w - width).abs() > 0.01) {
            view.lay_across(host, si, k, width);
        }
        // (It takes no room until it turns out to sit in the text.)
        if let BlockBox::Table(t) = &mut view.sections[si].flow.blocks[k] {
            if t.float().is_some() && t.anchor.is_none() {
                t.anchor = Some(0.0);
            }
        }
    }

    /// Keeps block `k` as it was, for when the pages come out the same.
    fn keep(&mut self, flow: &FlowLayout, k: usize) {
        if k >= self.keep_from && !self.before.iter().any(|b| b.0 == k) {
            self.before.push((k, flow.blocks[k].clone()));
        }
    }

    /// Builds block `k`'s units, the next ones.
    fn push_units(&mut self, view: &mut WordView, si: usize, k: usize, ids: &HashMap<String, usize>) {
        let WordView { sections, doc, .. } = view;
        let body = doc_blocks(doc);
        self.next_block = k + 1;
        self.uncut(&mut sections[si].flow, k, body);
        push_block_units(&sections[si].flow.blocks[k], k, &mut 0, 0.0, body, ids, &mut self.units);
    }

    pub(super) fn ensure(
        &mut self,
        idx: usize,
        view: &mut WordView,
        host: &mut dyn Measurer,
        si: usize,
        ids: &HashMap<String, usize>,
    ) -> bool {
        while self.units.len() <= idx && self.next_block < self.total_blocks {
            let k = self.next_block;
            if self.sheet.is_some() {
                self.place(view, host, si, k, ids);
                continue;
            }
            if self.moved != 0.0 {
                view.sections[si].flow.blocks[k].move_by(self.moved);
            }
            self.push_units(view, si, k, ids);
        }
        idx < self.units.len()
    }

    /// Places block `k` in the column, under the ones before it, clear of what's in the way there.
    fn place(&mut self, view: &mut WordView, host: &mut dyn Measurer, si: usize, k: usize, ids: &HashMap<String, usize>) {
        let Some(column) = self.sheet.as_ref().map(|s| s.column) else { return };
        // With what it floats beside.
        let on = self.lay_beside(view, host, si, k, column.width);
        let flow = &mut view.sections[si].flow;
        if let BlockBox::Table(t) = &mut flow.blocks[k] {
            if t.float().is_some() {
                t.join(f64::MIN);
            }
        }
        let larger = !view.extras.adds_spacing;
        let flow = &view.sections[si].flow;
        // (Under a table that turned out to sit in the text, it doesn't start the column.)
        let floats = |b: &BlockBox| !matches!(b, BlockBox::Table(t) if t.anchor.is_none());
        let first = |s: usize| k <= s && flow.blocks[self.resume.0.min(k)..k].iter().all(floats);
        let start = self.sheet.as_ref().and_then(|s| s.start).filter(|&s| first(s)).map(|_| column.top - lead(&flow.blocks[k]));
        let above = floats::end_of(&flow.blocks, k);
        // What starts the next page can't have a table beside it.
        let breaks = |b: &BlockBox| matches!(b, BlockBox::Para(p) if p.keep.page_break_before);
        let mut float = None;
        let mut bottom = None;
        if let BlockBox::Table(t) = &flow.blocks[k] {
            if t.float().is_some() && !(on > k && breaks(&flow.blocks[on])) {
                let at = start.unwrap_or_else(|| floats::anchor(&flow.blocks, k, larger));
                let (x, y, stop, low) = self.float_place(t, k, at);
                float = Some((x, y));
                bottom = Some((at, y, stop, low));
            }
        }
        let lower = self.sheet.as_ref().and_then(|s| s.lower.iter().find(|l| l.0 == on)).map(|l| l.1);
        let start = lower.map(|by| start.unwrap_or_else(|| floats::start_of(&flow.blocks, k, larger).0) + by).or(start);
        let starts = start.unwrap_or_else(|| floats::start_of(&flow.blocks, k, larger).0);
        if let BlockBox::Para(p) = &mut view.sections[si].flow.blocks[k] {
            p.y = starts;
        }
        // (What it goes clear of counts from how tall it is whole.)
        self.uncut(&mut view.sections[si].flow, k, doc_blocks(&view.doc));
        // (A table that can't float in its own place goes in the text.)
        let start = if float.is_some() { bottom.map(|b| b.0) } else { start };
        self.clear_of_paper(view, host, si, k, 0, 0, &mut |ctx, cache, blocks, gaps| {
            floats::place(ctx, cache, blocks, k, start, larger, gaps, float, column.width);
            if let (Some(by), true) = (lower, k > 0 && cap_beside(blocks, k - 1)) {
                // (Its drawings go down with it, clear of the drop cap too.)
                floats::place_cap(ctx, cache, blocks, k - 1, starts - by, gaps);
            }
        });
        let flow = &mut view.sections[si].flow;
        flow.may_float |= floats::any(std::slice::from_ref(&flow.blocks[k]));
        self.push_units(view, si, k, ids);
        let body = doc_blocks(&view.doc);
        let flow = &view.sections[si].flow;
        if let (Some((_, y, stop, low)), BlockBox::Table(t)) = (bottom, &flow.blocks[k]) {
            let end = y + stop.end.unwrap_or(t.height);
            let gap = floats::around_table(t, y, end);
            let on_paper = t.float().is_some_and(|f| f.y_on_paper);
            if let Some(u) = self.units.last_mut() {
                if !on_paper {
                    u.bottom = end;
                }
                if stop.row.is_some() && !ids.is_empty() {
                    let mut found = Vec::new();
                    each_note(t, t.y, body, ids, &mut found);
                    u.notes = found.into_iter().filter(|f| f.0 <= end + 0.01).map(|f| f.1).collect();
                }
            }
            if let Some(s) = &mut self.sheet {
                s.going.retain(|g| g.block != k);
                s.going.extend(stop.row.map(|row| Going { block: k, parts: 0, from: 0.0, row, x: column.x, end }));
                if low {
                    s.low.push(column.on_paper(&Gap { y: (y, end), ..gap }));
                }
            }
            // (One that was taken to the next page is in no one's way on this one.)
            // (Nor one with no room here: it's about to be.)
            let room = on_paper || end <= column.bottom + 0.1;
            let through = t.float().is_some_and(|f| f.through);
            if !through && (self.resume.0 == k || room) && !self.sheet.as_ref().is_some_and(|s| s.stops(k) || s.pinned_later(k, 0)) {
                self.register((k, TABLE), 0, vec![gap], above);
            }
        }
        // A drop cap's drawings go with its paragraph.
        if let BlockBox::Para(p) = &flow.blocks[k] {
            if let Some(s) = self.sheet.as_mut().filter(|_| p.spec.floats) {
                s.margin = s.margin.max(-p.spec.indent_start);
            }
            if !p.spec.floats {
                self.own_drawings(&flow.blocks[k], k, 0, 0);
            }
        }
        if self.sheet.as_ref().is_some_and(|s| s.stop.contains(&k)) {
            self.units.iter_mut().filter(|u| u.block == k && u.sub == 0).for_each(|u| u.keep.page_break_before = true);
        }
    }

    /// Where table `t` in block `k`, anchored at `at`, floats: its left edge and top in the flow, how much of it
    /// goes in this column, and whether it's to keep clear of the page's notes.
    fn float_place(&self, t: &TableBox, k: usize, at: f64) -> (f64, f64, Stop, bool) {
        let whole = Stop { end: None, row: None };
        let (Some(s), Some(f)) = (&self.sheet, t.float()) else { return (t.x, at, whole, false) };
        let c = &s.column;
        // (Clear of what came before it, not of those after it or of itself, as the page was before.)
        let gaps = s.before(k);
        // One that goes back and forth, as it pushes the text it's anchored to, stays where it was.
        if let Some(w) = s
            .known
            .iter()
            .find(|w| w.key == (k, TABLE) && w.moves >= MOST_MOVES)
            .filter(|w| s.pins.iter().all(|p| p.0 .0 != k) || w.moves > MOST_MOVES + 2 && (w.from - c.x).abs() < 0.01)
        {
            let (own, was) = (floats::around_table(t, 0.0, 0.0), &w.gaps[0]);
            let (x, y) = (t.x + was.x.0 - c.x - own.x.0, c.flow(was.y.0) - own.y.0);
            let low = f.y_on_paper && f.y_on(t.height) + t.height > s.paper.size.1 + 0.01;
            let room = c.flow(was.y.1) - own.y.1 - y;
            let room = if low { room.min(c.flow(s.paper.margins.1 + s.paper.margins.3 - s.notes) - y) } else { room };
            let stop = match room {
                r if r > t.height - 0.01 => whole,
                r if r < 2.0 => Stop { end: Some(0.0), row: Some((0, None)) },
                r => t.stop(0.0, r, true),
            };
            return (x, y, stop, low);
        }
        let x = if f.x_on_paper { f.x - c.x } else { f.x };
        let across = (x, x + t.width);
        // From where on nothing's in its way down to `bottom`.
        let clear = |mut y: f64, bottom: f64| {
            while let Some(g) = gaps.iter().find(|g| y < bottom && g.meets(across, (y, bottom))) {
                y = g.y.1;
            }
            y
        };
        if !f.y_on_paper {
            let y = below(&gaps, across, at + f.y, t.height);
            if y + t.height <= c.bottom + 0.01 {
                return (x, y, whole, false);
            }
            let later = Stop { end: Some(0.0), row: Some((0, None)) };
            if s.later.contains(&k) && at > c.top + 0.01 {
                return (x, c.bottom, later, false);
            }
            let y = clear(at + f.y, c.bottom);
            let stop = t.stop(0.0, c.bottom - y, false);
            if stop.end.is_some() {
                return (x, y, stop, false);
            }
            // Not even a row fits so far down: it goes as far as it fits, or on the next page with its
            // paragraph. (What starts a page has to go on it.)
            let up = below(&gaps, across, (c.bottom - t.height).max(at), t.height);
            if up + t.height <= c.bottom + 0.01 {
                return (x, up, whole, false);
            }
            let first = at <= c.top + 0.01 && !s.shared;
            let y = Some(clear(at, c.bottom)).filter(|y| !first || *y + 24.0 < c.bottom).unwrap_or(at);
            let stop = t.stop(0.0, c.bottom - y, first);
            return (x, y, if stop.end.is_some() { stop } else { whole }, false);
        }
        let from = f.y_on(t.height);
        let y = below(&gaps, across, c.flow(from), t.height);
        if from >= -0.01 && y + t.height <= c.flow(s.paper.size.1) + 0.01 {
            return (x, y, whole, false);
        }
        // It would run off the paper, or into another there: it goes on on the next page, from where the text's room ends.
        let (_, top, _, height) = s.paper.margins;
        let (top, bottom) = (c.flow(top), c.flow(top + height - s.notes));
        let y = clear(c.flow(from).max(top), bottom);
        let stop = t.stop(0.0, bottom - y, false);
        if y < bottom && (stop.end.is_some() || stop.row.is_none()) {
            return (x, y, stop, true);
        }
        // Without room for a row there, it moves up, clear of the others.
        let mut y = bottom - t.height;
        while let Some(g) = gaps.iter().find(|g| g.meets(across, (y, y + t.height))) {
            y = g.y.0 - t.height;
        }
        if y >= top - 0.01 {
            return (x, y, whole, true);
        }
        // Or all of it goes on the next page.
        (x, bottom, Stop { end: Some(0.0), row: Some((0, None)) }, true)
    }

    /// Lays block `k` out from line `line` on with `lay`, clear of what's in the way in the column and of
    /// its own drawings that are placed on the page, and puts those in the way: the ones anchored from line `from` on.
    #[allow(clippy::too_many_arguments)]
    fn clear_of_paper(&mut self, view: &mut WordView, host: &mut dyn Measurer, si: usize, k: usize, line: usize, from: usize, lay: Lay) {
        let mut own = Vec::new();
        // Where a drawing goes can depend on where its line is, and that on what the line goes around: the
        // text goes clear of the rest first, however it was before.
        for round in 0..=MOST_ROUNDS {
            let Some(s) = &self.sheet else { return };
            // (One that goes with a later line, in another column, is where it was found to be.)
            let own_of = |n: usize| own.iter().any(|o: &Placed| o.0 == n);
            // (Those that count from its place are in its layout already, and don't move it or its drop cap. One
            // from the column before can be over this one too.)
            let mine = |w: &InWay| w.key.0 == k && (own_of(w.key.1) || OWNS.contains(&w.key.1) && w.line >= from);
            let others = s.placed.iter().filter(|w| !mine(w)).flat_map(|w| &w.gaps);
            // (Those that go down with the paragraph say they're its own.)
            let own_gap = |o: &Placed, g: &Gap| Gap { at: (!o.2.fixed).then_some(0), ..s.column.gap(g) };
            let own_gaps = own.iter().flat_map(|o| o.2.gaps.iter().map(move |g| own_gap(o, g)));
            let gaps: Vec<Gap> = others.map(|g| s.column.gap(g)).chain(own_gaps).collect();
            let WordView { sections, measure, styles, cache, .. } = &mut *view;
            lay(&mut Ctx { host, measure, styles }, cache, &mut sections[si].flow.blocks, &gaps);
            let now = self.on_paper(view, si, k, line, from);
            if own.len() == now.len() && own.iter().zip(&now).all(|(a, b)| a.1 == b.1 && same_gaps(&a.2.gaps, &b.2.gaps)) {
                break;
            }
            let was = std::mem::replace(&mut own, now);
            if round + 1 == MOST_ROUNDS {
                // It goes back and forth: text stays clear of both places.
                for o in &mut own {
                    o.2.gaps.extend(was.iter().filter(|w| w.0 == o.0).flat_map(|w| &w.2.gaps));
                }
            }
        }
        for (n, on, what) in own {
            let BlockBox::Para(p) = &view.sections[si].flow.blocks[k] else { return };
            self.register_on_paper((k, n), on, what, if line > 0 { f64::MIN } else { p.y });
        }
    }

    /// The drawings of paragraph `k` that are placed on the page and anchored from line `from` on, with the column
    /// starting at `line`.
    fn on_paper(&self, view: &WordView, si: usize, k: usize, line: usize, from: usize) -> Vec<Placed> {
        let mut out = Vec::new();
        let (Some(s), BlockBox::Para(p)) = (&self.sheet, &view.sections[si].flow.blocks[k]) else { return out };
        let model = doc_blocks(&view.doc).get(view.sections[si].first as usize + k);
        let Some(Block::Paragraph(model)) = model.filter(|_| !p.spec.on_paper.is_empty()) else { return out };
        if self.goes_on(k, line) {
            return out;
        }
        let (c, size) = (s.column, s.paper);
        let y = |y: f64| y - c.top + c.y;
        for (n, f) in p.spec.on_paper.iter().enumerate() {
            let on = p.layout.line_of(f.at, false);
            if on < from || !self.in_column(p, line, on) || s.pinned_later(k, on) {
                continue;
            }
            let top = y(p.y.max(c.top));
            let text = (top, if line > 0 && on == line { c.y } else { y(p.y + p.layout.lines[on].top) });
            let paper = Paper { odd: size.odd, size: size.size, margins: size.margins, column: (c.x, c.width), text };
            let placed = drawings::on_paper(model, s.columns, &paper).into_iter().nth(n);
            let what = placed.map(|(f, fixed)| What { gaps: s.in_way(f.gaps(), f.across, false), across: Some(f.across), fixed });
            out.push((n, on, what.unwrap_or_default()));
        }
        out
    }

    /// Puts the drawings of the paragraph in block `k` that count from its place in the way, from line
    /// `from` on, with the column starting at `line`.
    fn own_drawings(&mut self, block: &BlockBox, k: usize, line: usize, from: usize) {
        let BlockBox::Para(p) = block else { return };
        if self.goes_on(k, line) {
            return;
        }
        for (n, (on, f)) in floats::own_floats(p).enumerate().filter(|(_, (on, _))| *on >= from) {
            // (One that doesn't fit takes its line to the next column.)
            let first = on == line && (line > 0 || self.resume.0 == k);
            if self.sheet.as_ref().is_some_and(|s| s.pinned_later(k, on)) {
                continue;
            }
            if first || self.in_column(p, line, on) && self.sheet.as_ref().is_some_and(|s| f.bottom <= s.column.bottom + 0.1) {
                let above = if line > 0 { f64::MIN } else { p.y };
                let Some(s) = &self.sheet else { return };
                let across = (f.across.0 + s.column.x, f.across.1 + s.column.x);
                let gaps = s.in_way(f.gaps().map(|g| s.column.on_paper(&g)), across, true);
                self.register_on_paper((k, OWN + n), on, What { gaps, across: Some(across), fixed: false }, above);
            }
        }
    }

    /// Whether block `k` is to start the next page, and what floats from it with it.
    fn goes_on(&self, k: usize, line: usize) -> bool {
        line == 0 && self.resume.0 != k && self.sheet.as_ref().is_some_and(|s| s.stops(k))
    }

    /// Whether line `on` of a paragraph that's in this column from line `line` on can be too: with no
    /// break before it, and above the column's end.
    fn in_column(&self, p: &ParaBox, line: usize, on: usize) -> bool {
        let Some(s) = &self.sheet else { return true };
        let l = &p.layout.lines;
        on <= line || !l[line..on].iter().any(|l| floats::ends_page(l.ends)) && p.y + l[on].page_from < s.column.bottom
    }

    /// Puts something in the way of the text on the page, in the flow of this column. `above` is where
    /// the text before it ends.
    fn register(&mut self, key: Key, line: usize, gaps: Vec<Gap>, above: f64) {
        let Some(s) = &self.sheet else { return };
        let gaps = gaps.iter().map(|g| s.column.on_paper(g)).collect();
        self.register_on_paper(key, line, What { gaps, across: None, fixed: false }, above);
    }

    fn register_on_paper(&mut self, key: Key, line: usize, what: What, above: f64) {
        let Some(s) = &mut self.sheet else { return };
        let c = s.column;
        let What { gaps, across, fixed } = what;
        if s.held.iter().any(|h| h.0.key == key) {
            // (Whether that's where the text made room is seen once the page is full.)
            s.placed.retain(|w| w.key != key);
            s.placed.push(InWay { key, line, gaps, across, fixed, moves: 0, from: c.x });
            s.gaps = s.placed.iter().flat_map(|w| &w.gaps).map(|g| c.gap(g)).collect();
            return;
        }
        let known = s.known.iter().position(|w| w.key == key);
        let moves = known.map_or(0, |i| s.known[i].moves + 1);
        if let Some(w) = known.map(|i| &mut s.known[i]).filter(|w| same_gaps(&w.gaps, &gaps)) {
            w.line = line;
            let w = w.clone();
            s.placed.iter_mut().filter(|w| w.key == key).for_each(|w| w.line = line);
            // (It can have been tried in the column before since, where it didn't stay.)
            if s.placed.iter().any(|p| p.key == key && !same_gaps(&p.gaps, &w.gaps)) {
                s.placed.retain(|p| p.key != key);
                s.placed.push(w);
                s.gaps = s.placed.iter().flat_map(|w| &w.gaps).map(|g| c.gap(g)).collect();
            }
            return;
        }
        if moves > MOST_MOVES + 2 && OWNS.contains(&key.1) {
            // It moves along with the text before it that it's in the way of: that goes through it then.
            if let Some(w) = known.map(|i| &mut s.known[i]).filter(|w| !w.gaps.is_empty() && s.tries < MOST_TRIES) {
                (w.gaps, w.moves, s.again) = (Vec::new(), moves, true);
            }
            s.gaps.extend(gaps.iter().map(|g| c.gap(g)));
            s.placed.retain(|w| w.key != key);
            s.placed.push(InWay { key, line, gaps, across, fixed, moves, from: c.x });
            return;
        }
        // Text that's on the page already goes around it too: the page is filled again.
        let text = [Gap { x: (c.x - s.margin, c.x + c.width), y: (c.y, above - c.top + c.y), table: true, at: None, after: 0 }];
        let meets = |g: &Gap| s.others.iter().chain(&text).any(|t| t.meets(g.x, g.y) && t.y.1 > g.y.0 + 0.5);
        let from = known.map_or(c.x, |i| c.x.max(s.known[i].from));
        let way = InWay { key, line, gaps, across, fixed, moves, from };
        if moves == MOST_MOVES + 1 {
            s.pins.push(((key.0, line), from));
        }
        if s.tries < MOST_TRIES && moves <= MOST_MOVES + 4 && (known.is_some() || way.gaps.iter().any(meets)) {
            s.known.retain(|w| w.key != key);
            s.known.push(way.clone());
            s.again = true;
        }
        let moved = s.placed.iter().any(|w| w.key == key);
        s.gaps.extend(way.gaps.iter().map(|g| c.gap(g)));
        s.placed.retain(|w| w.key != key);
        s.placed.push(way);
        if moved {
            s.gaps = s.placed.iter().flat_map(|w| &w.gaps).map(|g| c.gap(g)).collect();
        }
    }

    /// Ends the column before `cut`, a block and a line of it, where the next one starts: what floats from there on goes
    /// with it.
    pub(super) fn leave(&mut self, cut: Option<(usize, usize)>, bottom: f64) {
        let Some(s) = &mut self.sheet else { return };
        if let Some(cut) = cut {
            // (`known` stays, to see whether it's still so at the page's end.)
            let here = |key: Key, line: usize| (key.0, line) < cut || key.0 == usize::MAX;
            s.placed.retain(|w| here(w.key, w.line) || s.known.iter().chain(s.held.iter().map(|h| &h.0)).any(|k| k.key == w.key));
            s.going.retain(|g| g.block < cut.0);
        }
        let c = s.column;
        let end = |y: f64| y - c.top + c.y;
        s.others.push(Gap { x: (c.x - s.margin, c.x + c.width), y: (c.y, end(bottom)), table: true, at: None, after: 0 });
    }

    /// Where a table's rows that a page repeats can start, from `y` on the paper down, clear of what's known to be in the
    /// way there: `x` is the table in its column, and `height` how much has to fit.
    pub(super) fn clear_from(&self, x: (f64, f64), y: f64, height: f64) -> f64 {
        let gaps = self.sheet.iter().flat_map(|s| &s.placed).filter(|w| w.across.is_some() || w.key == KEPT).flat_map(|w| &w.gaps);
        below(gaps, x, y, height)
    }

    /// Whether a drawing ended up over text on the page that's been filled, which has to be filled anew clear of it.
    pub(super) fn covers(&mut self, si: usize, lines: &[Line]) -> bool {
        let Some(s) = self.sheet.as_mut().filter(|s| s.rounds < MOST_KEPT) else { return false };
        let (mut kept, mut lower) = (Vec::new(), Vec::<(usize, f64)>::new());
        let mut start = |k: usize, by: f64| match lower.iter_mut().find(|l| l.0 == k) {
            Some(l) => l.1 = l.1.max(by),
            None => lower.push((k, by)),
        };
        let (mut hold, mut changed) = (Vec::<InWay>::new(), false);
        for w in s.placed.iter().filter(|w| w.across.is_some()) {
            let k = w.key.0;
            let top = |w: &InWay| w.gaps.iter().map(|g| g.y.0).fold(f64::MAX, f64::min);
            if let Some((was, _)) = s.held.iter().find(|h| h.0.key == w.key) {
                let by = top(was) - top(w);
                let moved: Vec<Gap> = w.gaps.iter().map(|g| g.down(by)).collect();
                if by > 0.5 && same_gaps(&moved, &was.gaps) {
                    start(k, by);
                    continue;
                }
                if !same_gaps(&w.gaps, &was.gaps) {
                    hold.push(w.clone());
                    continue;
                }
            }
            let column = lines.iter().find(|l| l.section == si && (l.block, l.line) >= (k, w.line)).map(|l| l.column);
            for g in &w.gaps {
                let (x, y) = ((g.x.0 + 0.5, g.x.1 - 0.5), (g.y.0 + 1.0, g.y.1 - 1.0));
                for l in lines.iter().filter(|l| l.at.meets(x, y)) {
                    let before = l.section < si;
                    if before && (w.fixed || k == usize::MAX) {
                        // (That's for the section before to keep clear of.)
                    } else if before || !w.fixed && l.block < k && Some(l.column) == column {
                        // (It would go down with that text, over and over.)
                        start(k, l.at.y.1 - g.y.0);
                    } else if !w.fixed && l.block < k && !s.unheld.contains(&w.key) {
                        hold.push(w.clone());
                    } else {
                        kept.push(*g);
                    }
                }
            }
        }
        for w in hold {
            match s.held.iter().position(|h| h.0.key == w.key) {
                // It goes back and forth all the same: the text stays clear of both places.
                Some(i) if s.held[i].1 >= MOST_HELD => {
                    let (was, _) = s.held.swap_remove(i);
                    s.unheld.push(w.key);
                    kept.extend(was.gaps.into_iter().chain(w.gaps));
                }
                Some(i) => {
                    s.held[i] = (w, s.held[i].1 + 1);
                    changed = true;
                }
                None => {
                    s.held.push((w, 0));
                    changed = true;
                }
            }
        }
        kept.retain(|g| !s.kept.contains(g));
        kept.dedup();
        if kept.is_empty() && lower.is_empty() && !changed {
            return false;
        }
        s.kept.extend(kept);
        for (k, by) in lower {
            match s.lower.iter_mut().find(|l| l.0 == k) {
                Some(l) => l.1 += by,
                None => s.lower.push((k, by)),
            }
        }
        // (What's in the way from other sections is known from the start.)
        s.known.retain(|w| w.key.0 == usize::MAX);
        s.stop = s.stopped.clone();
        s.pins.clear();
        s.later.clear();
        (s.tries, s.rounds) = (0, s.rounds + 1);
        true
    }

    /// Has the table that floats in block `k` start on the next page, though it's anchored on this one.
    /// Answers whether it can.
    pub(super) fn postpone(&mut self, flow: &FlowLayout, k: usize) -> bool {
        let floats = matches!(&flow.blocks[k], BlockBox::Table(t) if t.anchor.is_some());
        let Some(s) = self.sheet.as_mut().filter(|s| floats && !s.later.contains(&k)) else { return false };
        s.later.push(k);
        true
    }

    /// Whether the page that ends before `cut` has to be filled again: something that text went around
    /// went on the next page after all.
    pub(super) fn left_page(&mut self, cut: Option<(usize, usize)>) -> bool {
        let Some(s) = &mut self.sheet else { return false };
        let Some(cut) = cut else { return false };
        let gone = |w: &InWay| w.key.0 != usize::MAX && (w.key.0, w.line) >= cut;
        let blocks: Vec<usize> = s.known.iter().filter(|w| gone(w)).map(|w| w.key.0).collect();
        s.known.retain(|w| !gone(w));
        s.placed.retain(|w| !gone(w));
        let held: Vec<usize> = s.held.iter().filter(|h| gone(&h.0)).map(|h| h.0.key.0).collect();
        s.held.retain(|h| !gone(&h.0));
        if !held.is_empty() {
            // It's on the next page now, and no text has to make room for it here.
            s.stopped.extend(held);
            s.stop.extend(&s.stopped);
            return true;
        }
        if blocks.is_empty() || s.tries >= MOST_TRIES + 2 {
            return false;
        }
        // What it floats from starts the next page, so it isn't pushed there again.
        s.stop.extend(blocks);
        true
    }

    /// What's placed on the page, on the paper, for a section that goes on under this one.
    pub(super) fn on_page(&self) -> Vec<InWay> {
        // (Those of the section after are its own.)
        let mine = |w: &&InWay| w.key != (usize::MAX, 1) && w.key != KEPT;
        self.sheet
            .iter()
            .flat_map(|s| &s.placed)
            .filter(mine)
            .map(|w| InWay { key: (usize::MAX, 0), line: 0, moves: 0, from: 0.0, ..w.clone() })
            .collect()
    }

    /// The drawings of this section that stay where they are on the page, whatever its text does.
    pub(super) fn fixed(&self) -> Vec<InWay> {
        let fixed = |w: &&InWay| w.fixed && w.key.0 != usize::MAX;
        self.sheet.iter().flat_map(|s| &s.placed).filter(fixed).cloned().collect()
    }
}

/// The notes in a table, each with where its line ends. The table is at `y`.
pub(super) fn each_note(t: &TableBox, y: f64, story: &[Block], ids: &HashMap<String, usize>, out: &mut Vec<(f64, usize)>) {
    (0..t.cells.len()).for_each(|i| cell_notes(t, i, y, story, ids, out));
}

/// The notes in cell `i` of a table at `y`, each with where its line ends.
fn cell_notes(t: &TableBox, i: usize, y: f64, story: &[Block], ids: &HashMap<String, usize>, out: &mut Vec<(f64, usize)>) {
    let first = out.len();
    // (From the top of the cell, where its text goes when a page is cut in it.)
    t.cells[i].content.blocks.iter().for_each(|b| notes_in(b, y + t.text_top(i), story, ids, out));
    // Turned text is all on the page its cell starts on, wherever its lines are. Other text can go on below
    // its cell, in a row of an exact height, where it doesn't show.
    let c = &t.cells[i];
    out[first..].iter_mut().for_each(|n| n.0 = if c.look.turn != 0 { y + c.y + 1.0 } else { n.0 }.min(y + c.y + c.height));
}

/// Top and bottom y-offsets of each line or table row inside a laid-out note flow.
pub(super) fn note_flow_lines(flow: &FlowLayout) -> Vec<(f64, f64)> {
    let mut units = Vec::new();
    flow_units(flow, 0.0, &[], &HashMap::new(), &mut units);
    units.into_iter().map(|u| (u.top, u.bottom)).collect()
}

/// The notes referenced in these, once each.
pub(super) fn notes_of(units: &[Unit]) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::new();
    for &n in units.iter().flat_map(|u| &u.notes) {
        if !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

/// The least room a page starting with `unit` has to have for it: for a row that's cut, not all of it.
pub(super) fn least_height(view: &mut WordView, si: usize, unit: &Unit) -> f64 {
    let mut least = unit.bottom - unit.spare - unit.top;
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
pub(super) fn lowest(units: &[Unit]) -> f64 {
    units.iter().map(|u| u.bottom).fold(f64::MIN, f64::max)
}

/// Where to start a new page, wanting to start it at unit `i` with the page starting at unit
/// `first`: moved back to keep lines and headings together, never back to `first` itself.
pub(super) fn adjust(units: &[Unit], i: usize, first: usize) -> usize {
    match keep_back(units, i, first) {
        cut if cut <= first => i,
        cut => cut,
    }
}

/// As [`adjust`], but it can be `first` or before it, when everything from there on belongs
/// together.
pub(super) fn keep_back(units: &[Unit], i: usize, first: usize) -> usize {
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
