//! Laying out a list of blocks (paragraphs and tables, tables holding more blocks) down a
//! column of a given width. Word pages are cut from this flow; a slide's table and a shape's
//! text are drawn from it whole.
//!
//! The layer says how each paragraph and table looks through a [`Resolver`]; laid-out
//! paragraphs are cached by their [`ParaSpec::key`], so after an edit only the paragraphs that
//! changed are laid out again.

use std::sync::Arc;

use office_core::model::{Block, Paragraph, Table};

use crate::cuts::Cut;
use crate::display::Rect;
use crate::floats::{self, Around, TableFloat};
use crate::para::{self, Ctx, ParaLayout, ParaSpec};
use crate::pos::Path;
use crate::FxHashMap;

/// What decides where a paragraph may be cut across pages or columns.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Keep {
    /// Stay on the same page as the next paragraph (headings).
    pub with_next: bool,
    /// Don't split the paragraph's lines across pages.
    pub together: bool,
    /// Start on a new page.
    pub page_break_before: bool,
    /// Avoid a paragraph's first or last line alone on a page.
    pub widows: bool,
    /// Its lines aren't counted where lines are numbered.
    pub uncounted: bool,
}

/// A line around a table cell.
#[derive(Clone, Debug, PartialEq)]
pub struct BorderLine {
    pub width: f64,
    pub color: String,
    /// `solid`, `dashed`, `dotted`, one of DrawingML's dashes, or Word's name for one `borders` draws.
    pub style: &'static str,
}

/// How a table looks, as its layer resolves it (table style, direct formatting, theme).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TableLook {
    /// Each grid column's width, in pixels.
    pub columns: Vec<f64>,
    /// Shift from the column's start edge.
    pub indent: f64,
    /// Per row, per grid column: the cell's look (covered slots are ignored).
    pub cells: Vec<Vec<CellLook>>,
    /// Per row: (height, exact?) where the row has one.
    pub heights: Vec<Option<(f64, bool)>>,
    /// The rows that stay on one page if they fit on one.
    pub whole: Vec<bool>,
    /// The first column is at the right (Word's `w:bidiVisual`). Each cell's look is mirrored
    /// with it: its start margin and border go on the right.
    pub rtl: bool,
    /// It floats, with text around it ([`crate::floats`]), rather than sitting in the text.
    pub float: Option<TableFloat>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CellLook {
    pub fill: Option<String>,
    /// Top, right, bottom, left.
    pub borders: [Option<BorderLine>; 4],
    /// The sides of a cell over several rows or columns whose line isn't the same all along: which one, and the line
    /// beside each of those rows or columns.
    pub splits: Vec<(usize, Vec<Option<BorderLine>>)>,
    /// Lines across the cell: from its top left corner, and from its top right.
    pub diagonals: [Option<BorderLine>; 2],
    /// Top, right, bottom, left padding.
    pub margins: [f64; 4],
    /// 0 top, 1 middle, 2 bottom.
    pub valign: u8,
    /// Its text turned a quarter: 1 clockwise, reading down (Word's `tbRl`), -1 the other way,
    /// reading up (`btLr`). Its lines run along the cell's height.
    pub turn: i8,
}

/// Where the text of a cell with turned text is drawn: turned a quarter about (`cx`, `cy`),
/// clockwise for 1 and the other way for -1.
#[derive(Copy, Clone)]
struct Turn {
    cx: f64,
    cy: f64,
    quarter: i8,
}

impl Turn {
    /// Where a point of the unturned text goes.
    fn point(&self, x: f64, y: f64) -> (f64, f64) {
        let q = f64::from(self.quarter);
        (self.cx - q * (y - self.cy), self.cy + q * (x - self.cx))
    }

    /// Where a point of the page is in the unturned text.
    fn back(&self, x: f64, y: f64) -> (f64, f64) {
        let q = f64::from(self.quarter);
        (self.cx + q * (y - self.cy), self.cy - q * (x - self.cx))
    }

    /// Where a rectangle (x, y, width, height) of the unturned text goes.
    fn rect(&self, (x, y, w, h): (f64, f64, f64, f64)) -> (f64, f64, f64, f64) {
        let (ax, ay) = self.point(x, y);
        let (bx, by) = self.point(x + w, y + h);
        (ax.min(bx), ay.min(by), (ax - bx).abs(), (ay - by).abs())
    }
}

/// What a layer tells the flow about its blocks.
pub trait Resolver {
    /// How the paragraph at `path` looks, laid out at `width`. Shared, so a layer can keep and
    /// hand back the same spec while the paragraph doesn't change.
    fn para(&mut self, ctx: &mut Ctx, path: &Path, p: &Paragraph, width: f64) -> (Arc<ParaSpec>, Keep);
    /// How the table at `path` looks in a column `width` wide.
    fn table(&mut self, path: &Path, t: &Table, width: f64) -> TableLook;
    /// Skip a hidden row without shifting the paths of the following cells.
    fn hide_row(&self, _row: &office_core::model::Row) -> bool {
        false
    }
    /// The same for one cell.
    fn hide_cell(&self, _cell: &office_core::model::Cell) -> bool {
        false
    }
    /// The box of a block that's in a frame (Word's `w:framePr`): for the first one there a table that
    /// floats, with all of them in its one cell ([`TableBox::framed`]), and for the others nothing.
    fn frame(&mut self, _ctx: &mut Ctx, _cache: &mut Cache, _path: &Path, _block: &Block, _width: f64) -> Option<BlockBox> {
        None
    }
    /// Layout for preserved markup with a read-only preview. Its paths are local to the preview.
    fn preview(&mut self, _ctx: &mut Ctx, _cache: &mut Cache, _path: &Path, _blocks: &[Block], _width: f64) -> FlowLayout {
        FlowLayout::default()
    }
    /// Where the text's top left is on the paper, for what's placed there, when it's all on one page.
    fn paper(&self) -> Option<(f64, f64)> {
        None
    }
    /// Between two paragraphs, the larger of the space after the first and the space before the
    /// second (Word), rather than both (PowerPoint).
    fn larger_spacing(&self) -> bool {
        false
    }
    /// Whether `para()` constructs a fresh transient `Arc<ParaSpec>` on every call instead of
    /// reusing shared specs across passes. When true, [`Cache`] skips pointer-keyed `by_spec`
    /// retention and caches only by content hash (`paras`).
    fn ephemeral_specs(&self) -> bool {
        false
    }
}

/// Hard caps for [`Cache`] tables so callers that never call [`Cache::next_pass`] (such as
/// Slides) never leak WASM heap while scrolling or editing large decks.
const MAX_PARAS: usize = 4096;
const MAX_BY_SPEC: usize = 4096;

/// Laid-out paragraphs: by spec (a layer hands back the same shared spec while a paragraph
/// doesn't change, so most lookups are a pointer), and by what decided their layout (for a spec
/// made again, or two paragraphs alike).
/// A spec, its layout, the pass that last used them, and an access timestamp for bounded eviction.
type SpecLayout = (Arc<ParaSpec>, Arc<ParaLayout>, u32, u64);

#[derive(Default)]
pub struct Cache {
    by_spec: FxHashMap<(usize, u64), SpecLayout>,
    paras: FxHashMap<u64, (Arc<ParaLayout>, u32, u64)>,
    generation: u32,
    clock: u64,
}

impl Cache {
    pub fn new() -> Cache {
        Cache::default()
    }

    /// Starts a layout pass; layouts no pass has used for a while are dropped.
    pub fn next_pass(&mut self) {
        self.generation += 1;
        if self.generation.is_multiple_of(8) {
            let keep = self.generation.saturating_sub(8);
            self.paras.retain(|_, (_, g, _)| *g >= keep);
            self.by_spec.retain(|_, (_, _, g, _)| *g >= keep);
        }
    }

    /// Forgets everything (fonts changed: every measurement may be different now).
    pub fn clear(&mut self) {
        self.paras.clear();
        self.by_spec.clear();
    }

    /// Lays out `spec` caching only by its content hash, without retaining `Arc<ParaSpec>` in
    /// `by_spec`. Use when the caller builds ephemeral `ParaSpec`s per layout pass.
    pub fn layout_by_key(&mut self, ctx: &mut Ctx, spec: &ParaSpec, width: f64) -> Arc<ParaLayout> {
        self.clock += 1;
        let generation = self.generation;
        let stamp = self.clock;
        let key = spec.key(width);
        if let Some((l, g, last)) = self.paras.get_mut(&key) {
            *g = generation;
            *last = stamp;
            return l.clone();
        }
        let l = Arc::new(para::layout(ctx, spec, width));
        if self.paras.len() >= MAX_PARAS {
            let cutoff = stamp.saturating_sub((MAX_PARAS / 2) as u64);
            self.paras.retain(|_, (_, _, last)| *last > cutoff);
        }
        self.paras.insert(key, (l.clone(), generation, stamp));
        l
    }

    pub fn layout(&mut self, ctx: &mut Ctx, spec: &Arc<ParaSpec>, width: f64) -> Arc<ParaLayout> {
        self.clock += 1;
        let generation = self.generation;
        let stamp = self.clock;
        // The entry holds the spec, so its address can't be reused by another while it's here.
        let ptr = (Arc::as_ptr(spec) as usize, width.to_bits());
        if let Some((s, l, g, last)) = self.by_spec.get_mut(&ptr) {
            if Arc::ptr_eq(s, spec) {
                *g = generation;
                *last = stamp;
                return l.clone();
            }
        }
        let key = spec.key(width);
        let l = match self.paras.get_mut(&key) {
            Some((l, g, last)) => {
                *g = generation;
                *last = stamp;
                l.clone()
            }
            None => {
                let l = Arc::new(para::layout(ctx, spec, width));
                if self.paras.len() >= MAX_PARAS {
                    let cutoff = stamp.saturating_sub((MAX_PARAS / 2) as u64);
                    self.paras.retain(|_, (_, _, last)| *last > cutoff);
                }
                self.paras.insert(key, (l.clone(), generation, stamp));
                l
            }
        };
        if self.by_spec.len() >= MAX_BY_SPEC {
            let cutoff = stamp.saturating_sub((MAX_BY_SPEC / 2) as u64);
            self.by_spec.retain(|_, (_, _, _, last)| *last > cutoff);
        }
        self.by_spec.insert(ptr, (spec.clone(), l.clone(), generation, stamp));
        l
    }
}

#[derive(Clone, Debug)]
pub enum BlockBox {
    Para(ParaBox),
    Table(TableBox),
    Preview {
        path: Path,
        y: f64,
        flow: FlowLayout,
        blocks: Arc<[Block]>,
        /// The width it was given to lay out in.
        across: f64,
        /// As [`TableBox::from`].
        from: f64,
        /// It goes on in another column, and is laid out for that from there on ([`floats::go_on_in`]).
        parted: bool,
    },
    /// Markup with nothing to lay out.
    Empty {
        path: Path,
        y: f64,
    },
}

#[derive(Clone, Debug)]
pub struct ParaBox {
    pub path: Path,
    pub spec: Arc<ParaSpec>,
    pub layout: Arc<ParaLayout>,
    pub keep: Keep,
    /// From the flow's top to the first line's top (the space before is above it).
    pub y: f64,
    /// What it's laid out around, when `layout` isn't what `spec` alone gives.
    pub around: Option<Arc<Around>>,
}

#[derive(Clone, Debug)]
pub struct TableBox {
    pub path: Path,
    pub x: f64,
    pub y: f64,
    /// Grid lines' x, from the table's left: one more than there are columns.
    pub cols: Vec<f64>,
    /// Its columns go from the right.
    pub rtl: bool,
    pub rows: Vec<RowBox>,
    pub cells: Vec<CellBox>,
    /// Start offset in `cells` for each row (length `rows.len() + 1`). Cells starting on row `r`
    /// live at `cells[row_cell_starts[r]..row_cell_starts[r + 1]]` in ascending `col` order.
    pub(crate) row_cell_starts: Vec<usize>,
    /// Indices into `cells` of cells with `row_span > 1`, in ascending cell (row-major) order.
    pub(crate) spanning_cells: Vec<usize>,
    /// Prefix maximum of `cells[ci].row + cells[ci].row_span` across `spanning_cells`, enabling
    /// O(log S) pruning of vertically merged cells that end before a visible row range.
    pub(crate) spanning_max_end: Vec<u32>,
    /// The width it was given to lay out in.
    pub across: f64,
    /// Laid out whole after a change: it has turned text, whose layout depends on its rows'
    /// heights.
    pub(crate) whole: bool,
    /// Where it goes on on other pages, from the top down ([`crate::cuts`]).
    pub cuts: Vec<Cut>,
    /// Some of it is laid out for a column of another width ([`TableBox::go_on_as`]).
    pub spliced: bool,
    /// The header rows repeated above the pages from there on, where they have another width.
    pub heads: Vec<(f64, Option<Arc<TableBox>>)>,
    /// How it floats when there's room for that, as its layer says. (Boxed: few tables do.)
    pub(crate) floats: Option<Box<TableFloat>>,
    /// Where in the flow it's anchored while it floats: the top of the block after it.
    pub anchor: Option<f64>,
    /// Where it would start if no table floated, when it was placed among what does.
    pub from: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Debug)]
pub struct RowBox {
    /// From the table's top.
    pub y: f64,
    pub height: f64,
    pub header: bool,
    /// Configured minimum/exact row height from `TableLook::heights` (0.0 for hidden rows).
    pub(crate) min_height: f64,
    /// Row height from `min_height` and `row_span == 1` cells before spanning-cell stretches.
    pub(crate) natural_height: f64,
    /// True when the row has an exact height rule or is hidden.
    pub(crate) exact: bool,
    /// It's kept on one page if it fits on one (Word's `w:cantSplit`).
    pub(crate) whole: bool,
}

#[derive(Clone, Debug)]
pub struct CellBox {
    pub row: u32,
    pub col: u32,
    pub row_span: u32,
    pub col_span: u32,
    /// From the table's top left.
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub look: CellLook,
    /// The cell's blocks, laid out inside its margins.
    pub content: FlowLayout,
    /// From the cell's top to the content's top (vertical alignment and the top margin).
    pub content_y: f64,
    /// Once a page ends in it, how much of it is on its first one, and whether its text goes on after.
    pub(crate) room: Option<f64>,
    pub(crate) goes_on: bool,
    /// Where it goes on in a column of another width, from the table's top, and where it is across that and
    /// how wide.
    pub(crate) parts: Vec<(f64, f64, f64)>,
}

impl CellBox {
    /// Where it is across the table, and how wide, `y` down that.
    pub fn across(&self, y: f64) -> (f64, f64) {
        self.parts.iter().rev().find(|p| p.0 <= y + 0.01).map_or((self.x, self.width), |p| (p.1, p.2))
    }

    #[inline]
    pub(crate) fn need(&self) -> f64 {
        self.content.height + self.look.margins[0] + self.look.margins[2]
    }

    /// For turned text: the room inside the margins, (along its lines, across them).
    pub(crate) fn turned_room(&self) -> (f64, f64) {
        let m = &self.look.margins;
        ((self.room.unwrap_or(self.height) - m[0] - m[2]).max(1.0), (self.width - m[1] - m[3]).max(1.0))
    }

    /// How long the lines of turned text are.
    pub(crate) fn turned_length(&self) -> f64 {
        longest_line(&self.content).min(self.turned_room().0)
    }

    /// For turned text: its frame's top left as if it weren't turned, from the table's top left,
    /// and the center it turns about.
    pub(crate) fn turned_frame(&self) -> ((f64, f64), (f64, f64)) {
        let (along, across) = self.turned_room();
        let m = &self.look.margins;
        let (cx, cy) = (self.x + m[3] + across / 2.0, self.y + m[0] + along / 2.0);
        ((cx - along / 2.0, cy - across / 2.0 + self.content_y), (cx, cy))
    }
}

/// How far a flow's lines need to run so none of them wraps, with their indents.
pub fn longest_line(flow: &FlowLayout) -> f64 {
    let of = |b: &BlockBox| match b {
        BlockBox::Para(p) => {
            // From where each line starts, wherever its alignment puts it in all that room.
            let long = |l: &para::Line| {
                let (from, to) = l.frags.iter().fold((f64::MAX, f64::MIN), |(a, b), f| (a.min(f.x), b.max(f.x + f.width)));
                (to - from).max(0.0)
            };
            let first = p.spec.first_line.max(0.0);
            p.layout.lines.iter().map(long).fold(0.0, f64::max) + (p.spec.indent_start + first + p.spec.indent_end).max(0.0)
        }
        BlockBox::Table(t) => t.x + t.width,
        BlockBox::Preview { flow, .. } => longest_line(flow),
        BlockBox::Empty { .. } => 0.0,
    };
    flow.blocks.iter().map(of).fold(0.0, f64::max)
}

/// Whether a line of the flow ends inside a word, for want of room.
fn cuts_a_word(flow: &FlowLayout) -> bool {
    flow.blocks.iter().any(|b| match b {
        BlockBox::Para(p) => {
            let wraps = || p.layout.lines.iter().filter(|l| l.ends == para::LineEnd::Wrap).map(|l| l.end as usize);
            wraps().next().is_some() && {
                let breaks = para::break_offsets(&p.spec.text);
                wraps().any(|end| !breaks.contains(&end))
            }
        }
        _ => false,
    })
}

/// How long the lines of turned text are when its rows give them `have`: that, or as much more as
/// it takes for the lines to fit `across` the cell without cutting a word.
#[allow(clippy::too_many_arguments)]
fn turned_length(
    ctx: &mut Ctx,
    cache: &mut Cache,
    resolver: &mut dyn Resolver,
    blocks: &[Block],
    container: &[u32],
    have: f64,
    across: f64,
) -> f64 {
    let mut lay = |along: f64| layout(ctx, cache, resolver, blocks, container, along);
    let fits = |flow: &FlowLayout| flow.height <= across + 0.5 && !cuts_a_word(flow);
    if have > 1.0 && fits(&lay(have)) {
        return have;
    }
    let (mut short, mut long) = (have.max(1.0), (longest_line(&lay(MOST_TURNED)).min(MOST_TURNED) + 0.5).max(have));
    while long - short > 2.0 {
        let middle = (short + long) / 2.0;
        if fits(&lay(middle)) {
            long = middle;
        } else {
            short = middle;
        }
    }
    long
}

/// The longest a line of turned text makes its row (9 inches: about a page).
const MOST_TURNED: f64 = 864.0;

#[inline]
pub(crate) fn cell_content_y(cell_height: f64, need: f64, look: &CellLook) -> f64 {
    let room = cell_height - need;
    look.margins[0]
        + match look.valign {
            1 => room / 2.0,
            2 => room,
            _ => 0.0,
        }
        .max(0.0)
}

impl TableBox {
    /// A frame's text as a table that floats, with one cell. `height` is how tall it is, and whether
    /// that's all it can be.
    pub fn framed(path: Path, across: f64, width: f64, height: (f64, bool), float: TableFloat, content: FlowLayout) -> TableBox {
        let tall = if height.1 { height.0 } else { height.0.max(content.height) };
        let row = RowBox { y: 0.0, height: tall, header: false, min_height: height.0, natural_height: tall, exact: height.1, whole: false };
        let cell = CellBox {
            row: 0,
            col: 0,
            row_span: 1,
            col_span: 1,
            x: 0.0,
            y: 0.0,
            width,
            height: tall,
            look: CellLook::default(),
            content,
            content_y: 0.0,
            room: None,
            goes_on: false,
            parts: Vec::new(),
        };
        TableBox {
            path,
            x: if float.x_on_paper { 0.0 } else { float.x },
            y: 0.0,
            rtl: false,
            cols: vec![0.0, width],
            rows: vec![row],
            cells: vec![cell],
            row_cell_starts: vec![0, 1],
            spanning_cells: Vec::new(),
            spanning_max_end: Vec::new(),
            across,
            whole: false,
            cuts: Vec::new(),
            spliced: false,
            heads: Vec::new(),
            floats: Some(Box::new(float)),
            anchor: None,
            from: 0.0,
            width,
            height: tall,
        }
    }

    /// The blocks in it, when it's a frame: they're in its story, beside it.
    pub fn frame(&self) -> Option<&FlowLayout> {
        let content = &self.cells.first()?.content;
        content.blocks.first().filter(|b| b.path().0.len() == self.path.0.len()).map(|_| content)
    }

    /// How it floats when it does, as its layer says.
    pub fn float(&self) -> Option<&TableFloat> {
        self.floats.as_deref()
    }

    /// How it floats and where in the flow it's anchored, if it does.
    pub fn floating(&self) -> Option<(&TableFloat, f64)> {
        Some((self.floats.as_deref()?, self.anchor?))
    }

    /// The parts a table that floats is in, one a page: the place in the flow that says which page
    /// it's on, and its top and bottom in the flow.
    fn parts(&self) -> impl Iterator<Item = (f64, f64, f64)> + '_ {
        let cuts = self.cuts.iter().filter(|c| c.header.is_some());
        let from = cuts.clone().map(|c| (self.y + c.y, self.y + c.y));
        let ends = cuts.map(|c| self.y + c.end);
        let starts = std::iter::once((self.anchor.unwrap_or(self.y), self.y)).chain(from);
        starts.zip(ends.chain([self.y + self.height])).map(|((at, top), bottom)| (at, top, bottom))
    }

    /// The top and bottom in the flow of the part of a table that floats on the page showing `rows`.
    pub fn piece_in(&self, rows: (f64, f64)) -> Option<(f64, f64)> {
        self.anchor?;
        self.parts().find(|p| p.0 >= rows.0 - 0.01 && p.0 < rows.1 - 0.01).map(|p| (p.1, p.2))
    }

    /// The place in the flow that says which page `y` of it is on: `y`, or for one that floats, where
    /// it's anchored, or where its part there starts.
    pub fn page_y(&self, y: f64) -> f64 {
        match self.anchor {
            Some(at) => self.parts().filter(|p| p.1 <= y + 0.01).last().map_or(at, |p| p.0),
            None => y,
        }
    }

    /// The header rows a part of a table that floats repeats above it: their height.
    pub fn repeats_above(&self, top: f64) -> f64 {
        self.cuts.iter().find(|c| (self.y + c.y - top).abs() < 0.01).and_then(|c| c.header).unwrap_or(0.0)
    }

    /// Cells whose top row is `row` (in ascending `col` order).
    pub fn row_cells(&self, row: usize) -> &[CellBox] {
        let Some(&start) = self.row_cell_starts.get(row) else { return &[] };
        let Some(&end) = self.row_cell_starts.get(row + 1) else { return &[] };
        &self.cells[start..end]
    }

    /// Index in `self.cells` of the cell at `(row, col)` in O(1) typical / O(log C) worst case.
    pub fn cell_index(&self, row: u32, col: u32) -> Option<usize> {
        let r = row as usize;
        let &start = self.row_cell_starts.get(r)?;
        let &end = self.row_cell_starts.get(r + 1)?;
        let slice = &self.cells[start..end];
        if let Some(c) = slice.get(col as usize) {
            if c.col == col {
                return Some(start + col as usize);
            }
        }
        slice.binary_search_by_key(&col, |c| c.col).ok().map(|i| start + i)
    }

    /// The cell at `(row, col)` in O(1) typical / O(log C) worst case.
    pub fn cell(&self, row: u32, col: u32) -> Option<&CellBox> {
        self.cell_index(row, col).map(|i| &self.cells[i])
    }

    /// Row range `[r_start, r_end)` overlapping `[local_top, local_bottom]` in table-local y.
    pub fn rows_in_y_range(&self, local_top: f64, local_bottom: f64) -> (usize, usize) {
        if self.rows.is_empty() || local_bottom <= local_top {
            return (0, 0);
        }
        let r_start = if local_top > f64::MIN / 2.0 { self.rows.partition_point(|r| r.y + r.height <= local_top - 0.01) } else { 0 };
        let r_end = if local_bottom < f64::MAX / 2.0 { self.rows.partition_point(|r| r.y < local_bottom + 0.01) } else { self.rows.len() };
        (r_start, r_end.max(r_start))
    }

    /// Where the rows at `y` down in it are across: a part of it that goes on in another column can be laid out for
    /// that.
    pub fn across_at(&self, y: f64) -> (f64, f64) {
        let mut x = (f64::MAX, f64::MIN);
        self.for_each_cell_in_y_range(y, y + 0.1, |c| {
            let (left, width) = c.across(y);
            x = (x.0.min(left), x.1.max(left + width));
        });
        let (left, right) = if x.0 < x.1 { x } else { (0.0, self.width) };
        (self.x + left, self.x + right)
    }

    /// Visits every cell that may overlap `[local_top, local_bottom]` in table-local y, in exact
    /// `self.cells` order (ascending row, then ascending col), including vertically merged cells
    /// (`row_span > 1`) that started above `local_top`.
    pub fn for_each_cell_in_y_range<'a>(&'a self, local_top: f64, local_bottom: f64, mut f: impl FnMut(&'a CellBox)) {
        if self.cells.is_empty() || local_bottom <= local_top || local_top >= self.height + 0.01 || local_bottom <= -0.01 {
            return;
        }
        let (r_start, r_end) = self.rows_in_y_range(local_top, local_bottom);
        if r_start > 0 && !self.spanning_cells.is_empty() {
            let r_start_u32 = r_start as u32;
            let hi = self.spanning_cells.partition_point(|&ci| self.cells[ci].row < r_start_u32);
            let lo = self.spanning_max_end[..hi].partition_point(|&max_end| max_end <= r_start_u32);
            for &ci in &self.spanning_cells[lo..hi] {
                let cell = &self.cells[ci];
                if cell.row + cell.row_span > r_start_u32 {
                    f(cell);
                }
            }
        }
        if r_start < r_end {
            let c_start = self.row_cell_starts[r_start];
            let c_end = self.row_cell_starts[r_end];
            for cell in &self.cells[c_start..c_end] {
                f(cell);
            }
        }
    }

    /// Visits every cell covering row `row` (vertically merged cells from earlier rows, then cells
    /// starting in `row`) in exact `self.cells` order.
    fn for_each_cell_at_row<'a>(&'a self, row: usize, mut f: impl FnMut(&'a CellBox)) {
        if row >= self.rows.len() {
            return;
        }
        if row > 0 && !self.spanning_cells.is_empty() {
            let row_u32 = row as u32;
            let hi = self.spanning_cells.partition_point(|&ci| self.cells[ci].row < row_u32);
            let lo = self.spanning_max_end[..hi].partition_point(|&max_end| max_end <= row_u32);
            for &ci in &self.spanning_cells[lo..hi] {
                let cell = &self.cells[ci];
                if cell.row + cell.row_span > row_u32 {
                    f(cell);
                }
            }
        }
        for cell in self.row_cells(row) {
            f(cell);
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct FlowLayout {
    pub blocks: Vec<BlockBox>,
    pub height: f64,
    /// The tables that float, by index. Each is drawn from the page it's anchored on.
    pub floats: Vec<usize>,
    /// Some of them could, whether or not any does now: where they go is worked out on each layout.
    pub may_float: bool,
}

/// Lays out `blocks` (at `container` in the story) across `width`.
pub fn layout(
    ctx: &mut Ctx,
    cache: &mut Cache,
    resolver: &mut dyn Resolver,
    blocks: &[Block],
    container: &[u32],
    width: f64,
) -> FlowLayout {
    layout_from(ctx, cache, resolver, blocks, container, 0, width)
}

/// Lays out `blocks`, the story's blocks from index `first` on (a Word section's share of the body).
pub fn layout_from(
    ctx: &mut Ctx,
    cache: &mut Cache,
    resolver: &mut dyn Resolver,
    blocks: &[Block],
    container: &[u32],
    first: u32,
    width: f64,
) -> FlowLayout {
    let mut out = Vec::with_capacity(blocks.len());
    for (i, block) in blocks.iter().enumerate() {
        let mut path = container.to_vec();
        path.push(first + i as u32);
        out.push(layout_block(ctx, cache, resolver, block, Path(path), width));
    }
    let paper = if container.is_empty() { resolver.paper() } else { None };
    let (height, floats) = settle(ctx, cache, &mut out, width, resolver.larger_spacing(), paper);
    FlowLayout { blocks: out, height, floats, ..Default::default() }
}

/// Lays out a single borrowed [`Table`] at `path` (e.g. `Path::top(0)`) without cloning it into
/// a `Block::Table`.
pub fn layout_table(ctx: &mut Ctx, cache: &mut Cache, resolver: &mut dyn Resolver, t: &Table, path: Path, width: f64) -> FlowLayout {
    let look = resolver.table(&path, t, width);
    let boxed = table(ctx, cache, resolver, t, &look, &path, 0.0);
    let height = boxed.height;
    FlowLayout { blocks: vec![BlockBox::Table(boxed)], height, ..Default::default() }
}

/// Lays out one block at `path`, at the top of the flow (see [`restack`] for placing it).
pub fn layout_block(ctx: &mut Ctx, cache: &mut Cache, resolver: &mut dyn Resolver, block: &Block, path: Path, width: f64) -> BlockBox {
    match resolver.frame(ctx, cache, &path, block, width) {
        Some(framed) => framed,
        None => layout_own(ctx, cache, resolver, block, path, width),
    }
}

/// [`layout_block`], whatever frame it's in.
pub fn layout_own(ctx: &mut Ctx, cache: &mut Cache, resolver: &mut dyn Resolver, block: &Block, path: Path, width: f64) -> BlockBox {
    match block {
        Block::Paragraph(p) => {
            let (spec, keep) = resolver.para(ctx, &path, p, width);
            let layout = if resolver.ephemeral_specs() { cache.layout_by_key(ctx, &spec, width) } else { cache.layout(ctx, &spec, width) };
            BlockBox::Para(ParaBox { path, spec, layout, keep, y: 0.0, around: None })
        }
        Block::Table(t) => {
            let look = resolver.table(&path, t, width);
            BlockBox::Table(TableBox { across: width, ..table(ctx, cache, resolver, t, &look, &path, 0.0) })
        }
        Block::Raw { preview, .. } if !preview.is_empty() => {
            let flow = resolver.preview(ctx, cache, &path, preview, width);
            BlockBox::Preview { path, y: 0.0, flow, blocks: preview.clone(), across: width, from: 0.0, parted: false }
        }
        Block::Raw { .. } => BlockBox::Empty { path, y: 0.0 },
    }
}

/// [`restack`], with text placed around what floats in it: see [`floats::settle`].
pub fn settle(
    ctx: &mut Ctx,
    cache: &mut Cache,
    blocks: &mut [BlockBox],
    width: f64,
    larger_spacing: bool,
    paper: Option<(f64, f64)>,
) -> (f64, Vec<usize>) {
    if floats::any(blocks) {
        floats::settle(ctx, cache, blocks, width, larger_spacing, paper)
    } else {
        (restack(blocks, larger_spacing), Vec::new())
    }
}

/// Whether block `i` is a drop cap that sits beside the next one: a paragraph on the same page.
pub fn cap_beside(blocks: &[BlockBox], i: usize) -> bool {
    matches!(&blocks[i], BlockBox::Para(p) if p.spec.floats)
        && matches!(blocks.get(i + 1), Some(BlockBox::Para(p)) if !p.spec.floats && !p.keep.page_break_before)
}

/// Places laid-out blocks one under another, with the space between two paragraphs as
/// [`Resolver::larger_spacing`] says, and answers the flow's height.
pub fn restack(blocks: &mut [BlockBox], larger_spacing: bool) -> f64 {
    let mut stack = Stack::default();
    for i in 0..blocks.len() {
        stack.place(blocks, i, larger_spacing);
    }
    stack.y + stack.after
}

/// How far down the placed blocks before `i` go, the space after them, and the drop cap waiting for
/// block `i`, if one is.
pub fn placed_above(blocks: &[BlockBox], i: usize) -> (f64, f64, Option<usize>) {
    let Stack { y, after, cap } = Stack::under(blocks, i);
    (y, after, cap)
}

/// The space a block has above its first line: for a content control, that of what's in it.
pub(crate) fn space_before(b: &BlockBox) -> f64 {
    match b {
        BlockBox::Para(p) => p.spec.space_before,
        BlockBox::Preview { flow, .. } => {
            // (A drop cap has none: it's at the top of the paragraph it's beside.)
            let first = (0..flow.blocks.len()).find(|&i| in_text(&flow.blocks[i]) && !cap_beside(&flow.blocks, i));
            first.map_or(0.0, |i| space_before(&flow.blocks[i]))
        }
        _ => 0.0,
    }
}

/// How far below what's above it a block's top goes, with `after` for the space that has under it. A content
/// control's own top is above the space before its first paragraph, which counts as that paragraph's would without it.
pub(crate) fn space_above(b: &BlockBox, after: f64, larger_spacing: bool) -> f64 {
    let before = space_before(b);
    let space = if larger_spacing { after.max(before) } else { after + before };
    if matches!(b, BlockBox::Preview { .. }) {
        space - before
    } else {
        space
    }
}

/// Where a content control's text ends in its flow, and the space after that.
fn end_in(flow: &FlowLayout) -> (f64, f64) {
    let Stack { y, after, .. } = Stack::under(&flow.blocks, flow.blocks.len());
    // (What floats in it can go down further than its text.)
    if (y + after - flow.height).abs() < 0.01 {
        (y, after)
    } else {
        (flow.height, 0.0)
    }
}

/// Whether a block takes room in the text.
fn in_text(b: &BlockBox) -> bool {
    !matches!(b, BlockBox::Empty { .. }) && !matches!(b, BlockBox::Table(t) if t.anchor.is_some())
}

/// How far down blocks placed one under another go.
#[derive(Default)]
struct Stack {
    y: f64,
    /// The space after the last paragraph.
    after: f64,
    /// A drop cap, waiting for the top of the paragraph it's beside.
    cap: Option<usize>,
}

impl Stack {
    /// The blocks before `i`, which are placed.
    fn under(blocks: &[BlockBox], i: usize) -> Stack {
        let cap = i.checked_sub(1).filter(|&k| cap_beside(blocks, k));
        let last = blocks[..cap.unwrap_or(i)].iter().rposition(in_text);
        let Some(last) = last else { return Stack { cap, ..Stack::default() } };
        let (mut y, after) = match &blocks[last] {
            BlockBox::Preview { y, flow, .. } => {
                let (end, after) = end_in(flow);
                (y + end, after)
            }
            b => (b.bottom_y(), if let BlockBox::Para(p) = b { p.spec.space_after } else { 0.0 }),
        };
        if let Some(BlockBox::Para(f)) = last.checked_sub(1).filter(|&k| cap_beside(blocks, k)).map(|k| &blocks[k]) {
            y = y.max(f.y + f.layout.height);
        }
        Stack { y, after, cap }
    }

    fn place(&mut self, blocks: &mut [BlockBox], i: usize, larger_spacing: bool) {
        let beside = cap_beside(blocks, i);
        let space = space_above(&blocks[i], self.after, larger_spacing);
        let top = match &mut blocks[i] {
            BlockBox::Para(p) if beside => {
                p.y = self.y + self.after;
                self.cap = Some(i);
                return;
            }
            BlockBox::Para(p) => {
                self.y += space;
                self.after = p.spec.space_after;
                p.y = self.y;
                self.y += p.layout.height;
                p.y
            }
            BlockBox::Table(t) => {
                self.y += std::mem::take(&mut self.after);
                t.y = self.y;
                self.y += t.height;
                t.y
            }
            BlockBox::Preview { y: top, flow, .. } => {
                self.y += space;
                *top = self.y;
                let (end, after) = end_in(flow);
                self.y += end;
                self.after = after;
                *top
            }
            BlockBox::Empty { y: top, .. } => {
                *top = self.y;
                return;
            }
        };
        if let Some(BlockBox::Para(f)) = self.cap.take().map(|f| &mut blocks[f]) {
            // It sits at the top of the block it floats beside, and what comes after starts
            // below it even when that block is shorter.
            f.y = top;
            self.y = self.y.max(top + f.layout.height);
        }
    }
}

impl BlockBox {
    pub fn path(&self) -> &Path {
        match self {
            BlockBox::Para(p) => &p.path,
            BlockBox::Table(t) => &t.path,
            BlockBox::Preview { path, .. } | BlockBox::Empty { path, .. } => path,
        }
    }

    /// The width it was given to lay out in: none without anything to lay out.
    pub fn across(&self) -> Option<f64> {
        match self {
            BlockBox::Para(p) => Some(p.layout.width),
            BlockBox::Table(t) => Some(t.across),
            BlockBox::Preview { across, .. } => Some(*across),
            BlockBox::Empty { .. } => None,
        }
    }

    /// Top y of this block within its flow. Monotonically non-decreasing across [`FlowLayout::blocks`].
    /// A table that floats counts as a point where it's anchored.
    pub fn top_y(&self) -> f64 {
        match self {
            BlockBox::Para(p) => p.y,
            BlockBox::Table(t) => t.anchor.unwrap_or(t.y),
            BlockBox::Preview { y, .. } | BlockBox::Empty { y, .. } => *y,
        }
    }

    /// Bottom y of this block within its flow (excluding trailing spacing).
    /// A table that floats ends just past its anchor, to be on the page that starts there.
    pub fn bottom_y(&self) -> f64 {
        match self {
            BlockBox::Para(p) => p.y + p.layout.height,
            BlockBox::Table(t) => t.anchor.map_or(t.y + t.height, |at| at + 0.1),
            BlockBox::Preview { y, flow, .. } => *y + flow.height,
            BlockBox::Empty { y, .. } => *y,
        }
    }

    /// Extent bottom used by [`hit`] (includes `space_after`).
    pub fn hit_bottom(&self) -> f64 {
        match self {
            BlockBox::Para(p) => p.y + p.layout.height + p.spec.space_after,
            BlockBox::Table(t) => t.anchor.map_or(t.y + t.height, |at| at + 0.1),
            BlockBox::Preview { y, flow, .. } => *y + flow.height,
            BlockBox::Empty { y, .. } => *y,
        }
    }

    /// Moves the block `delta` places in its story: the first number of its path, and of every
    /// path inside it, changes by `delta`.
    pub fn shift(&mut self, delta: i64) {
        fn shift_path(p: &mut Path, delta: i64) {
            if let Some(first) = p.0.first_mut() {
                *first = (*first as i64 + delta).max(0) as u32;
            }
        }
        match self {
            BlockBox::Para(p) => shift_path(&mut p.path, delta),
            BlockBox::Preview { path, .. } | BlockBox::Empty { path, .. } => shift_path(path, delta),
            BlockBox::Table(t) => {
                shift_path(&mut t.path, delta);
                // (And in what its cuts changed, which can come back.)
                let was = t.cuts.iter_mut().flat_map(|c| &mut c.cells).map(|(_, cell)| cell);
                for cell in t.cells.iter_mut().chain(was) {
                    for b in &mut cell.content.blocks {
                        b.shift(delta);
                    }
                }
            }
        }
    }
}

fn table(ctx: &mut Ctx, cache: &mut Cache, resolver: &mut dyn Resolver, t: &Table, look: &TableLook, path: &Path, y: f64) -> TableBox {
    let ncols = t.columns.len().max(t.rows.iter().map(|r| r.cells.len()).max().unwrap_or(0));
    let mut cols = Vec::with_capacity(ncols + 1);
    let mut x = 0.0;
    cols.push(0.0);
    for c in 0..ncols {
        x += look.columns.get(c).copied().unwrap_or(48.0);
        cols.push(x);
    }
    // Lay out each cell's content at its width; rows grow to their tallest cell.
    let mut cells = Vec::new();
    let mut row_cell_starts = Vec::with_capacity(t.rows.len() + 1);
    let mut spanning_cells = Vec::new();
    let mut spanning_max_end = Vec::new();
    let mut max_span_end = 0u32;
    let mut turned = false;
    let mut min_heights = Vec::with_capacity(t.rows.len());
    let mut exacts = Vec::with_capacity(t.rows.len());
    let mut heights = Vec::with_capacity(t.rows.len());
    for (r, row) in t.rows.iter().enumerate() {
        row_cell_starts.push(cells.len());
        if resolver.hide_row(row) {
            min_heights.push(0.0);
            exacts.push(true);
            heights.push(0.0);
            continue;
        }
        let (min_h, exact) = look.heights.get(r).copied().flatten().unwrap_or((0.0, false));
        min_heights.push(min_h);
        exacts.push(exact);
        let mut row_h = min_h;
        for (c, cell) in row.cells.iter().enumerate() {
            if cell.covered || resolver.hide_cell(cell) {
                continue;
            }
            let cs = (cell.col_span.max(1) as usize).min(ncols.saturating_sub(c).max(1));
            let rs = (cell.row_span.max(1) as usize).min(t.rows.len() - r);
            let mut cl = look.cells.get(r).and_then(|row| row.get(c)).cloned().unwrap_or_default();
            if look.rtl {
                cl.margins.swap(1, 3);
                cl.borders.swap(1, 3);
                for (side, along) in &mut cl.splits {
                    if *side % 2 == 1 {
                        *side = 4 - *side;
                    }
                    if *side % 2 == 0 {
                        along.reverse();
                    }
                }
            }
            let width = cols[(c + cs).min(ncols)] - cols[c];
            let inner = (width - cl.margins[1] - cl.margins[3]).max(1.0);
            let mut container = path.0.clone();
            container.extend([r as u32, c as u32]);
            // Turned text is laid out below, when the height the other cells give its rows is known.
            let (content, need) = if cl.turn != 0 {
                turned = true;
                (FlowLayout::default(), 0.0)
            } else {
                let content = layout(ctx, cache, resolver, &cell.blocks, &container, inner);
                let need = content.height + cl.margins[0] + cl.margins[2];
                (content, need)
            };
            if rs == 1 && !exact {
                row_h = row_h.max(need);
            }
            if rs > 1 {
                spanning_cells.push(cells.len());
                max_span_end = max_span_end.max((r + rs) as u32);
                spanning_max_end.push(max_span_end);
            }
            cells.push(CellBox {
                row: r as u32,
                col: c as u32,
                row_span: rs as u32,
                col_span: cs as u32,
                x: if look.rtl { cols[ncols] - cols[c] - width } else { cols[c] },
                y: 0.0,
                width,
                height: need,
                look: cl,
                content,
                content_y: 0.0,
                room: None,
                goes_on: false,
                parts: Vec::new(),
            });
        }
        heights.push(row_h);
    }
    row_cell_starts.push(cells.len());
    let mut natural_heights = if spanning_cells.is_empty() { None } else { Some(heights.clone()) };
    // A cell spanning rows that needs more room than they have stretches the last of them.
    for &ci in &spanning_cells {
        let cell = &cells[ci];
        let (r0, r1) = (cell.row as usize, (cell.row + cell.row_span) as usize);
        let have: f64 = heights[r0..r1].iter().sum();
        if cell.height > have {
            heights[r1 - 1] += cell.height - have;
        }
    }
    for cell in cells.iter_mut().filter(|c| c.look.turn != 0) {
        let (r0, r1) = (cell.row as usize, (cell.row + cell.row_span) as usize);
        let margins = cell.look.margins[0] + cell.look.margins[2];
        let have = heights[r0..r1].iter().sum::<f64>() - margins;
        if exacts[r1 - 1] {
            continue;
        }
        let mut container = path.0.clone();
        container.extend([cell.row, cell.col]);
        let blocks = &t.rows[r0].cells[cell.col as usize].blocks;
        let across = (cell.width - cell.look.margins[1] - cell.look.margins[3]).max(1.0);
        let along = turned_length(ctx, cache, resolver, blocks, &container, have, across);
        heights[r1 - 1] += (along - have).max(0.0);
        // (The row stays that high when the table is cut.)
        if let Some(natural) = natural_heights.as_mut().filter(|_| along > have) {
            natural[r1 - 1] = heights[r1 - 1];
        }
    }
    let mut rows = Vec::with_capacity(t.rows.len());
    let mut ry = 0.0;
    for (r, h) in heights.iter().enumerate() {
        let nat = natural_heights.as_ref().map_or(*h, |nh| nh[r]);
        rows.push(RowBox {
            y: ry,
            height: *h,
            header: t.rows[r].header,
            min_height: min_heights[r],
            natural_height: nat,
            exact: exacts[r],
            whole: look.whole.get(r) == Some(&true),
        });
        ry += h;
    }
    for cell in &mut cells {
        let (r0, r1) = (cell.row as usize, (cell.row + cell.row_span) as usize);
        cell.y = rows[r0].y;
        let need = cell.height;
        cell.height = heights[r0..r1].iter().sum();
        if cell.look.turn != 0 {
            let (along, across) = cell.turned_room();
            let mut container = path.0.clone();
            container.extend([cell.row, cell.col]);
            let blocks = &t.rows[r0].cells[cell.col as usize].blocks;
            cell.content = layout(ctx, cache, resolver, blocks, &container, along);
            let room = across - cell.content.height;
            cell.content_y = match cell.look.valign {
                1 => room / 2.0,
                2 => room,
                _ => 0.0,
            }
            .max(0.0);
            continue;
        }
        cell.content_y = cell_content_y(cell.height, need, &cell.look);
    }
    TableBox {
        rtl: look.rtl,
        path: path.clone(),
        x: look.indent,
        y,
        width: *cols.last().unwrap_or(&0.0),
        cols,
        rows,
        cells,
        row_cell_starts,
        spanning_cells,
        spanning_max_end,
        cuts: Vec::new(),
        spliced: false,
        heads: Vec::new(),
        across: 0.0,
        whole: turned,
        floats: look.float.map(Box::new),
        anchor: None,
        from: 0.0,
        height: ry,
    }
}

/// Incrementally updates a single cell `(row, col)` of an existing [`TableBox`] whose table
/// structure and look (`TableLook`) did not change.
///
/// Returns `Some(geometry_unchanged)` on success, where `geometry_unchanged` is `true` iff
/// `tbox.height` and every row's `(y, height)` stayed identical.
/// Returns `None` if incremental update does not apply (caller should fall back to full layout).
#[allow(clippy::too_many_arguments)]
pub fn update_table_cell(
    ctx: &mut Ctx,
    cache: &mut Cache,
    resolver: &mut dyn Resolver,
    tbox: &mut TableBox,
    t: &Table,
    row: u32,
    col: u32,
    inner_dirty: Option<(u32, u32)>,
) -> Option<bool> {
    if tbox.rows.len() != t.rows.len() || tbox.whole || tbox.spliced {
        return None;
    }
    let r = row as usize;
    let c = col as usize;
    let cell_model = t.rows.get(r)?.cells.get(c)?;
    if cell_model.covered || resolver.hide_row(&t.rows[r]) {
        return None;
    }
    let cell_idx = tbox.cell_index(row, col)?;
    // One a page ends in is laid out whole, and its pages cut anew, unless its lines stay where they are.
    let cut = tbox.cuts.iter().flat_map(|c| &c.cells).any(|c| c.0 == cell_idx);
    if let Some((from, end)) = inner_dirty.filter(|_| cut && tbox.cells[cell_idx].content.blocks.len() == cell_model.blocks.len()) {
        let len = cell_model.blocks.len() as u32;
        let width = (tbox.cells[cell_idx].width - tbox.cells[cell_idx].look.margins[1] - tbox.cells[cell_idx].look.margins[3]).max(1.0);
        let same = (from.saturating_sub(1)..end.saturating_add(1).min(len)).all(|k| {
            let block = &cell_model.blocks[k as usize];
            if !matches!(block, Block::Paragraph(_)) {
                return k < from || k >= end;
            }
            let mut path = tbox.path.0.clone();
            path.extend([row, col, k]);
            matches!(layout_block(ctx, cache, resolver, block, Path(path), width), BlockBox::Para(p) if tbox.swap_para(cell_idx, k as usize, &p))
        });
        if same {
            return Some(true);
        }
    }
    if cut {
        tbox.join(f64::MIN);
    }
    let (inner_width, old_need, row_span) = {
        let cell = &tbox.cells[cell_idx];
        let inner_width = (cell.width - cell.look.margins[1] - cell.look.margins[3]).max(1.0);
        (inner_width, cell.need(), cell.row_span)
    };
    let mut container = tbox.path.0.clone();
    container.extend([row, col]);

    // Re-layout only this cell's content (in-place when inner block count did not change).
    // (Where its lines are decides where a page can end in it.)
    let mut same_lines = false;
    {
        let cell = &mut tbox.cells[cell_idx];
        let in_place = inner_dirty.filter(|&(b_from, _)| {
            cell.content.blocks.len() == cell_model.blocks.len()
                && !cell_model.blocks.is_empty()
                && (b_from as usize) < cell_model.blocks.len()
        });
        if let Some((b_from, b_end)) = in_place {
            let len = cell_model.blocks.len() as u32;
            let lo = b_from.saturating_sub(1).min(len - 1);
            let hi = b_end.min(len - 1);
            let mut same_inner = true;
            // (What was clear of a drawing that's gone now moves back.)
            let floated = floats::any(&cell.content.blocks);
            same_lines = !floated;
            for k in lo..=hi {
                let block = &cell_model.blocks[k as usize];
                if (k < b_from || k >= b_end) && !matches!(block, Block::Paragraph(_)) {
                    continue;
                }
                let mut p = container.clone();
                p.push(k);
                let mut new_box = layout_block(ctx, cache, resolver, block, Path(p), inner_width);
                let prev = &mut cell.content.blocks[k as usize];
                if same_inner {
                    same_inner = match (&*prev, &new_box) {
                        (BlockBox::Para(op), BlockBox::Para(np)) => {
                            op.spec.space_before == np.spec.space_before
                                && op.spec.space_after == np.spec.space_after
                                && op.layout.height == np.layout.height
                        }
                        _ => false,
                    };
                }
                match (&*prev, &mut new_box) {
                    (BlockBox::Para(op), BlockBox::Para(np)) => {
                        np.y = op.y;
                        let (a, b) = (&op.layout.lines, &np.layout.lines);
                        same_lines &= op.keep == np.keep && a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.top == b.top);
                    }
                    _ => same_lines = false,
                }
                *prev = new_box;
            }
            if !same_inner || floated || floats::any(&cell.content.blocks) {
                let larger = resolver.larger_spacing();
                (cell.content.height, cell.content.floats) = settle(ctx, cache, &mut cell.content.blocks, inner_width, larger, None);
            }
        } else {
            cell.content = layout(ctx, cache, resolver, &cell_model.blocks, &container, inner_width);
        }
    }

    // (A row of a set height isn't cut.)
    let same_lines = same_lines || row_span == 1 && tbox.rows[r].exact;
    let new_need = tbox.cells[cell_idx].need();
    if new_need == old_need {
        return Some(!cut && same_lines);
    }
    let cuts = tbox.cuts.len();
    tbox.join(f64::MIN);

    // Recompute row `r`'s natural height if this is a non-spanning cell on a non-exact row.
    let mut natural_changed = false;
    if row_span == 1 && !tbox.rows[r].exact {
        let mut nat = tbox.rows[r].min_height;
        let c_start = tbox.row_cell_starts[r];
        let c_end = tbox.row_cell_starts[r + 1];
        for rc in &tbox.cells[c_start..c_end] {
            if rc.row_span == 1 {
                nat = nat.max(rc.need());
            }
        }
        if nat != tbox.rows[r].natural_height {
            tbox.rows[r].natural_height = nat;
            natural_changed = true;
        }
    }

    // Fast path: no vertically merged cells in the table.
    let was_cut = cut || tbox.cuts.len() < cuts;
    if tbox.spanning_cells.is_empty() {
        if !natural_changed {
            let cell = &mut tbox.cells[cell_idx];
            cell.content_y = cell_content_y(cell.height, new_need, &cell.look);
            return Some(!was_cut && same_lines);
        }
        let new_h = tbox.rows[r].natural_height;
        tbox.rows[r].height = new_h;
        let c_start = tbox.row_cell_starts[r];
        let c_end = tbox.row_cell_starts[r + 1];
        for rc in &mut tbox.cells[c_start..c_end] {
            rc.height = new_h;
            rc.content_y = cell_content_y(new_h, rc.need(), &rc.look);
        }
        let mut ry = tbox.rows[r].y + new_h;
        for rr in &mut tbox.rows[r + 1..] {
            rr.y = ry;
            ry += rr.height;
        }
        for rc in &mut tbox.cells[c_end..] {
            rc.y = tbox.rows[rc.row as usize].y;
        }
        tbox.height = ry;
        return Some(false);
    }

    // General path when the table contains vertically merged cells (`row_span > 1`):
    // recompute row heights from stored `natural_height` + spanning cells without re-laying out
    // any untouched cell.
    let mut heights: Vec<f64> = tbox.rows.iter().map(|rb| rb.natural_height).collect();
    for &si in &tbox.spanning_cells {
        let sc = &tbox.cells[si];
        let (r0, r1) = (sc.row as usize, (sc.row + sc.row_span) as usize);
        let have: f64 = heights[r0..r1].iter().sum();
        let need = sc.need();
        if need > have {
            heights[r1 - 1] += need - have;
        }
    }
    let mut ry = 0.0;
    let mut first_changed: Option<usize> = None;
    for (k, &h) in heights.iter().enumerate() {
        if first_changed.is_none() && (tbox.rows[k].y != ry || tbox.rows[k].height != h) {
            first_changed = Some(k);
        }
        tbox.rows[k].y = ry;
        tbox.rows[k].height = h;
        ry += h;
    }
    let Some(first_changed) = first_changed else {
        let cell = &mut tbox.cells[cell_idx];
        cell.content_y = cell_content_y(cell.height, new_need, &cell.look);
        return Some(!was_cut && same_lines);
    };
    let c_from = tbox.row_cell_starts[first_changed];
    for rc in &mut tbox.cells[c_from..] {
        let (r0, r1) = (rc.row as usize, (rc.row + rc.row_span) as usize);
        rc.y = tbox.rows[r0].y;
        rc.height = heights[r0..r1].iter().sum();
        rc.content_y = cell_content_y(rc.height, rc.need(), &rc.look);
    }
    let fc_u32 = first_changed as u32;
    let hi = tbox.spanning_cells.partition_point(|&ci| tbox.cells[ci].row < fc_u32);
    let lo = tbox.spanning_max_end[..hi].partition_point(|&max_end| max_end <= fc_u32);
    for &si in &tbox.spanning_cells[lo..hi] {
        let rc = &mut tbox.cells[si];
        if rc.row + rc.row_span > fc_u32 {
            let (r0, r1) = (rc.row as usize, (rc.row + rc.row_span) as usize);
            rc.y = tbox.rows[r0].y;
            rc.height = heights[r0..r1].iter().sum();
            rc.content_y = cell_content_y(rc.height, rc.need(), &rc.look);
        }
    }
    {
        let rc = &mut tbox.cells[cell_idx];
        let (r0, r1) = (rc.row as usize, (rc.row + rc.row_span) as usize);
        rc.y = tbox.rows[r0].y;
        rc.height = heights[r0..r1].iter().sum();
        rc.content_y = cell_content_y(rc.height, rc.need(), &rc.look);
    }
    tbox.height = ry;
    Some(false)
}

impl FlowLayout {
    /// The paragraph box for `path`, searching into table cells, with its offset from this
    /// flow's top left.
    pub fn find(&self, path: &Path) -> Option<(&ParaBox, f64, f64)> {
        self.find_from(path, 0.0, 0.0)
    }

    fn find_from(&self, path: &Path, dx: f64, dy: f64) -> Option<(&ParaBox, f64, f64)> {
        match self.block_of(path)? {
            BlockBox::Para(p) if p.path == *path => Some((p, dx, dy)),
            BlockBox::Table(t) => {
                let cell = self.cell_in(t, path)?;
                if cell.look.turn != 0 {
                    let ((fx, fy), _) = cell.turned_frame();
                    return cell.content.find_from(path, dx + t.x + fx, dy + t.y + fy);
                }
                cell.content.find_from(path, dx + t.x + cell.x + cell.look.margins[3], dy + t.y + cell.y + cell.content_y)
            }
            _ => None,
        }
    }

    /// The line at the side of a table's columns within `near` of (`x`, `y`), on the page showing `rows`: the table, where
    /// its top left is, and which line, from 0 before the first column.
    pub fn table_edge_at(&self, x: f64, y: f64, near: f64, rows: (f64, f64)) -> Option<(&TableBox, (f64, f64), usize)> {
        let at = self.blocks.partition_point(|b| b.top_y() <= y + 0.01).checked_sub(1)?;
        let floating = |t: &&TableBox| t.piece_in(rows).is_some_and(|(top, bottom)| (top..bottom).contains(&y));
        let table = |i: usize| if let BlockBox::Table(t) = &self.blocks[i] { Some(t) } else { None };
        let floats = self.floats.iter().filter_map(|&i| table(i)).filter(floating);
        let under = table(at).filter(|t| t.anchor.is_none() && y < t.y + t.height);
        floats.chain(under).find_map(|t| {
            // (Part of it is laid out for a column of another width.)
            if t.frame().is_some() || t.spliced {
                return None;
            }
            let (dx, dy) = (x - t.x, y - t.y);
            let mut edge = None;
            t.for_each_cell_in_y_range(dy, dy + 0.1, |cell| {
                let (inner_x, inner_y) = (cell.x + cell.look.margins[3], cell.y + cell.content_y);
                if cell.look.turn == 0 && dx > cell.x + near && dx < cell.x + cell.width - near {
                    let inside = cell.content.table_edge_at(dx - inner_x, dy - inner_y, near, (f64::MIN, f64::MAX));
                    edge = edge.or(inside.map(|(inner, (ix, iy), i)| (inner, (t.x + inner_x + ix, t.y + inner_y + iy), i)));
                    return;
                }
                let (start, end) = (cell.col as usize, (cell.col + cell.col_span) as usize);
                let sides =
                    if t.rtl { [(cell.x, end), (cell.x + cell.width, start)] } else { [(cell.x, start), (cell.x + cell.width, end)] };
                let side = sides.iter().find(|(at, _)| (dx - at).abs() <= near);
                edge = edge.or(side.map(|(_, i)| (t, (t.x, t.y), *i)));
            });
            edge
        })
    }

    /// Where a cell of the table at `table` is in the flow. `None` for one in turned text.
    pub fn cell_rect(&self, table: &Path, row: u32, col: u32) -> Option<Rect> {
        let BlockBox::Table(t) = self.block_of(table)? else { return None };
        if t.path == *table {
            let cell = t.cell(row, col)?;
            let (x, width) = cell.across(cell.y);
            return Some((t.x + x, t.y + cell.y, width, cell.height));
        }
        let cell = self.cell_in(t, table).filter(|c| c.look.turn == 0)?;
        let (x, y, w, h) = cell.content.cell_rect(table, row, col)?;
        Some((t.x + cell.x + cell.look.margins[3] + x, t.y + cell.y + cell.content_y + y, w, h))
    }

    /// Where `rect` is drawn, one that [`Self::find`]'s box for `path` gives with the flow's top
    /// left at (`x`, `y`): the same place, unless the text is turned.
    pub fn placed(&self, path: &Path, x: f64, y: f64, rect: Rect) -> Rect {
        let Some((t, cell)) = self.cell_of(path) else { return rect };
        let (cx, cy) = (x + t.x, y + t.y);
        if cell.look.turn == 0 {
            return cell.content.placed(path, cx + cell.x + cell.look.margins[3], cy + cell.y + cell.content_y, rect);
        }
        let ((fx, fy), (mx, my)) = cell.turned_frame();
        let turn = Turn { cx: cx + mx, cy: cy + my, quarter: cell.look.turn };
        turn.rect(cell.content.placed(path, cx + fx, cy + fy, rect))
    }

    /// Which way the text at `path` is turned ([`CellLook::turn`]), 0 when it isn't.
    pub fn turn_of(&self, path: &Path) -> i8 {
        self.cell_of(path).map_or(0, |(_, cell)| if cell.look.turn != 0 { cell.look.turn } else { cell.content.turn_of(path) })
    }

    /// The outermost table and cell of this flow that `path` is in.
    fn cell_of(&self, path: &Path) -> Option<(&TableBox, &CellBox)> {
        let BlockBox::Table(t) = self.block_of(path)? else { return None };
        Some((t, self.cell_in(t, path)?))
    }

    /// The cell of table `t` of this flow that `path` is in.
    fn cell_in<'a>(&self, t: &'a TableBox, path: &Path) -> Option<&'a CellBox> {
        if t.frame().is_some() {
            return t.cells.first();
        }
        let at = &path.0[self.depth() + 1..];
        t.cell(*at.first()?, *at.get(1)?)
    }

    /// The block of this flow that `path` is in: for one in a frame, the frame's.
    fn block_of(&self, path: &Path) -> Option<&BlockBox> {
        let at = (*path.0.get(self.depth())? as usize).checked_sub(self.first_index())?;
        let block = self.blocks.get(at)?;
        if !matches!(block, BlockBox::Empty { .. }) {
            return Some(block);
        }
        let from = self.blocks[..at].iter().rposition(|b| !matches!(b, BlockBox::Empty { .. }))?;
        let holds = |t: &TableBox| t.frame().is_some_and(|f| f.blocks.len() > at - from);
        Some(&self.blocks[from]).filter(|b| matches!(b, BlockBox::Table(t) if holds(t)))
    }

    /// The position at (`x`, `y`) in a table that floats, on the page showing `rows`.
    pub fn hit_float(&self, ctx: &mut Ctx, x: f64, y: f64, rows: (f64, f64)) -> Option<crate::pos::Pos> {
        let on =
            |t: &&TableBox| (t.x..t.x + t.width).contains(&x) && t.piece_in(rows).is_some_and(|(top, bottom)| (top..bottom).contains(&y));
        let tables = self.floats.iter().rev().filter_map(|&i| if let BlockBox::Table(t) = &self.blocks[i] { Some(t) } else { None });
        tables.into_iter().find(on).and_then(|t| hit_table(ctx, t, x, y, f64::MAX))
    }

    /// The place in the flow that says which page `y` of the block holding `path` is on: `y`, or for
    /// a table that floats, what [`TableBox::page_y`] says.
    pub fn page_y(&self, path: &Path, y: f64) -> f64 {
        match if self.floats.is_empty() { None } else { self.block_of(path) } {
            Some(BlockBox::Table(t)) => t.page_y(y),
            _ => y,
        }
    }

    /// The story index of this flow's first block.
    fn first_index(&self) -> usize {
        let depth = self.depth();
        self.blocks.first().map(|b| b.path().0[depth] as usize).unwrap_or(0)
    }

    /// How deep in the story this flow's blocks are, from their paths.
    fn depth(&self) -> usize {
        self.blocks.first().map(|b| b.path().0.len() - 1).unwrap_or(0)
    }
}

/// The position nearest (`x`, `y`) in a laid-out flow.
pub fn hit(ctx: &mut Ctx, flow: &FlowLayout, x: f64, y: f64) -> Option<crate::pos::Pos> {
    hit_above(ctx, flow, x, y, f64::MAX)
}

/// [`hit`], on a page that ends at `end`: under a cell's last line there, it's that line, not the
/// next, which is on another page.
pub fn hit_above(ctx: &mut Ctx, flow: &FlowLayout, x: f64, y: f64, end: f64) -> Option<crate::pos::Pos> {
    // The block whose extent (with its spacing) holds y, or the nearest non-Empty one.
    let mut idx = flow.blocks.partition_point(|b| match b {
        BlockBox::Empty { y: ey, .. } => *ey <= y,
        _ => b.hit_bottom() <= y,
    });
    // A drop cap can go on below the paragraph beside it, which the search takes to be past both.
    if let Some(cap) = idx.checked_sub(2).filter(|&i| cap_beside(&flow.blocks, i) && flow.blocks[i].hit_bottom() > y) {
        idx = cap;
    }
    if idx >= flow.blocks.len() {
        idx = flow.blocks.len().checked_sub(1)?;
    }
    // Beside a drop cap is the paragraph it floats beside.
    if let Some(BlockBox::Para(p)) = flow.blocks.get(idx).filter(|_| cap_beside(&flow.blocks, idx)) {
        let right = p.layout.lines.iter().flat_map(|l| &l.frags).map(|f| f.x + f.width).fold(f64::MIN, f64::max);
        let left = p.layout.lines.iter().flat_map(|l| &l.frags).map(|f| f.x).fold(f64::MAX, f64::min);
        if x > right || x < left {
            idx += 1;
        }
    }
    // Skip any Empty blocks forward, or fall back backward to the nearest non-Empty block.
    let next = flow.blocks[idx..].iter().find(|b| in_text(b));
    let best = next.filter(|b| b.top_y() < end - 0.01).or_else(|| flow.blocks[..idx].iter().rev().find(|b| in_text(b))).or(next)?;
    match best {
        BlockBox::Para(p) => {
            let ly = y - p.y;
            let li = p.layout.lines.iter().position(|l| ly < l.top + l.height).unwrap_or(p.layout.lines.len().saturating_sub(1));
            let li = if li > 0 && p.y + p.layout.lines[li].top >= end - 0.01 { li - 1 } else { li };
            let off = p.layout.offset_at(ctx, &p.spec, li, x);
            Some(crate::pos::Pos::new(p.path.clone(), off))
        }
        BlockBox::Table(t) => hit_table(ctx, t, x, y, end),
        BlockBox::Preview { .. } | BlockBox::Empty { .. } => None,
    }
}

/// The position nearest (`x`, `y`) of a flow in a table of it.
pub fn hit_table(ctx: &mut Ctx, t: &TableBox, x: f64, y: f64, end: f64) -> Option<crate::pos::Pos> {
    let tx = x - t.x;
    let ty = y - t.y;
    let mut exact: Option<&CellBox> = None;
    let mut nearest: Option<(&CellBox, f64)> = None;
    if ty >= 0.0 && ty < t.height && !t.rows.is_empty() {
        let r = t.rows.partition_point(|row| row.y + row.height <= ty);
        if r < t.rows.len() {
            t.for_each_cell_at_row(r, |c| {
                if exact.is_some() {
                    return;
                }
                if ty >= c.y && ty < c.y + c.height {
                    let (x, width) = c.across(ty);
                    if tx >= x && tx < x + width {
                        exact = Some(c);
                    } else {
                        let dist = (x - tx).abs();
                        if nearest.is_none_or(|(_, best)| dist < best) {
                            nearest = Some((c, dist));
                        }
                    }
                }
            });
        }
    }
    let cell = exact.or_else(|| nearest.map(|(c, _)| c)).or_else(|| t.cells.last())?;
    if cell.look.turn != 0 {
        let ((fx, fy), (cx, cy)) = cell.turned_frame();
        let (ux, uy) = Turn { cx, cy, quarter: cell.look.turn }.back(tx, ty);
        return hit(ctx, &cell.content, ux - fx, uy - fy);
    }
    let top = cell.y + cell.content_y;
    hit_above(ctx, &cell.content, tx - cell.x - cell.look.margins[3], ty - top, end - t.y - top)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::measure::{FixedMeasurer, Measure};
    use crate::para::{StyleId, Styles};
    use crate::style::TextStyle;
    use office_core::drawing::{Rgb, Rgba};
    use office_core::model::{Cell, Row, RunProps};
    use office_core::units::FontSize;

    #[test]
    fn layout_by_key_does_not_retain_by_spec_and_bounds_paras() {
        let mut host = FixedMeasurer::default();
        let mut measure = Measure::new();
        let mut styles = Styles::new();
        let s = styles.add(
            &mut measure,
            TextStyle::from_props(&RunProps { size: Some(FontSize::from_points(12.0)), ..Default::default() }, 16.0, &|_| Rgba {
                rgb: Rgb::BLACK,
                alpha: 1.0,
            }),
        );
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        let mut cache = Cache::new();
        for i in 0..(MAX_PARAS + 500) {
            let spec = ParaSpec::plain(&format!("paragraph {i}"), s);
            let _ = cache.layout_by_key(&mut ctx, &spec, 300.0);
        }
        assert!(cache.by_spec.is_empty(), "layout_by_key must never retain specs in by_spec");
        assert!(cache.paras.len() <= MAX_PARAS, "paras cache must stay bounded (got {})", cache.paras.len());
    }

    struct FancyResolver {
        style: StyleId,
        rtl: bool,
        heights: Vec<Option<(f64, bool)>>,
        valigns: Vec<Vec<u8>>,
        hidden_row: Option<usize>,
    }

    impl Resolver for FancyResolver {
        fn para(&mut self, _: &mut Ctx, _: &Path, p: &Paragraph, _: f64) -> (Arc<ParaSpec>, Keep) {
            let mut spec = ParaSpec::plain(&p.plain_text(), self.style);
            spec.space_after = 2.0;
            (Arc::new(spec), Keep::default())
        }
        fn table(&mut self, _: &Path, t: &Table, _: f64) -> TableLook {
            TableLook {
                columns: vec![40.0; t.columns.len()],
                cells: t
                    .rows
                    .iter()
                    .enumerate()
                    .map(|(r, row)| {
                        row.cells
                            .iter()
                            .enumerate()
                            .map(|(c, _)| CellLook {
                                margins: [2.0, 3.0, 2.0, 3.0],
                                valign: self.valigns.get(r).and_then(|v| v.get(c)).copied().unwrap_or(0),
                                ..Default::default()
                            })
                            .collect()
                    })
                    .collect(),
                heights: self.heights.clone(),
                rtl: self.rtl,
                ..Default::default()
            }
        }
        fn hide_row(&self, row: &Row) -> bool {
            self.hidden_row.is_some_and(|hr| {
                row.cells.first().is_some_and(|c| {
                    c.blocks.first().is_some_and(|b| matches!(b, Block::Paragraph(p) if p.plain_text() == format!("hidden-{hr}")))
                })
            })
        }
    }

    fn make_style(measure: &mut Measure, styles: &mut Styles) -> StyleId {
        styles.add(
            measure,
            TextStyle::from_props(&RunProps { size: Some(FontSize::from_points(7.5)), ..Default::default() }, 10.0, &|_| Rgba {
                rgb: Rgb::BLACK,
                alpha: 1.0,
            }),
        )
    }

    fn assert_tables_eq(a: &TableBox, b: &TableBox, ctx_msg: &str) {
        assert!((a.height - b.height).abs() < 1e-9, "{ctx_msg}: table height {} != {}", a.height, b.height);
        assert_eq!(a.rows.len(), b.rows.len(), "{ctx_msg}: row count");
        for (i, (ra, rb)) in a.rows.iter().zip(&b.rows).enumerate() {
            assert!((ra.y - rb.y).abs() < 1e-9, "{ctx_msg}: row {i} y {} != {}", ra.y, rb.y);
            assert!((ra.height - rb.height).abs() < 1e-9, "{ctx_msg}: row {i} height {} != {}", ra.height, rb.height);
        }
        assert_eq!(a.cells.len(), b.cells.len(), "{ctx_msg}: cell count");
        for (i, (ca, cb)) in a.cells.iter().zip(&b.cells).enumerate() {
            assert_eq!((ca.row, ca.col, ca.row_span, ca.col_span), (cb.row, cb.col, cb.row_span, cb.col_span), "{ctx_msg}: cell {i} grid");
            assert!((ca.x - cb.x).abs() < 1e-9, "{ctx_msg}: cell {i} x {} != {}", ca.x, cb.x);
            assert!((ca.y - cb.y).abs() < 1e-9, "{ctx_msg}: cell {i} y {} != {}", ca.y, cb.y);
            assert!((ca.width - cb.width).abs() < 1e-9, "{ctx_msg}: cell {i} w {} != {}", ca.width, cb.width);
            assert!((ca.height - cb.height).abs() < 1e-9, "{ctx_msg}: cell {i} h {} != {}", ca.height, cb.height);
            assert!((ca.content_y - cb.content_y).abs() < 1e-9, "{ctx_msg}: cell {i} content_y {} != {}", ca.content_y, cb.content_y);
        }
    }

    #[test]
    fn update_table_cell_unchanged_grow_shrink_and_exact_match_full_layout() {
        let mut host = FixedMeasurer::default();
        let mut measure = Measure::new();
        let mut styles = Styles::new();
        let style = make_style(&mut measure, &mut styles);
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        let mut resolver = FancyResolver {
            style,
            rtl: false,
            heights: vec![None, Some((30.0, true)), Some((25.0, false)), None],
            valigns: vec![vec![0, 1, 2], vec![1, 2, 0], vec![0, 1, 2], vec![0, 0, 0]],
            hidden_row: None,
        };
        let mut tbl = Table {
            columns: vec![Default::default(); 3],
            rows: vec![
                Row { cells: vec![Cell::text("r0c0"), Cell::text("r0c1"), Cell::text("r0c2")], ..Default::default() },
                Row { cells: vec![Cell::text("exact"), Cell::text("b"), Cell::text("c")], ..Default::default() },
                Row {
                    cells: vec![Cell { col_span: 2, ..Cell::text("merged") }, Cell { covered: true, ..Cell::text("") }, Cell::text("x")],
                    ..Default::default()
                },
                Row { cells: vec![Cell::text("last0"), Cell::text("last1"), Cell::text("last2")], ..Default::default() },
            ],
            ..Default::default()
        };
        let mut cache = Cache::new();
        let mut flow = layout_table(&mut ctx, &mut cache, &mut resolver, &tbl, Path::top(0), 300.0);

        // 1. Unchanged height edit in row 0.
        tbl.rows[0].cells[0].blocks[0] = Block::Paragraph(Paragraph::text("r0c0!"));
        let BlockBox::Table(tbox) = &mut flow.blocks[0] else { panic!() };
        assert_eq!(update_table_cell(&mut ctx, &mut cache, &mut resolver, tbox, &tbl, 0, 0, Some((0, 1))), Some(true));
        let full = layout_table(&mut ctx, &mut cache, &mut resolver, &tbl, Path::top(0), 300.0);
        let BlockBox::Table(fbox) = &full.blocks[0] else { panic!() };
        assert_tables_eq(tbox, fbox, "unchanged height");

        // 2. Grow row 0 (wrap to 3 lines) -> row 0 grows, rows 1..3 shift down, valign on r0c1/r0c2 updates.
        tbl.rows[0].cells[0].blocks[0] = Block::Paragraph(Paragraph::text("w w w w w w w w w w w w w w"));
        assert_eq!(update_table_cell(&mut ctx, &mut cache, &mut resolver, tbox, &tbl, 0, 0, Some((0, 1))), Some(false));
        let full = layout_table(&mut ctx, &mut cache, &mut resolver, &tbl, Path::top(0), 300.0);
        let BlockBox::Table(fbox) = &full.blocks[0] else { panic!() };
        assert_tables_eq(tbox, fbox, "row 0 grew");

        // 3. Shrink row 0 back to 1 line.
        tbl.rows[0].cells[0].blocks[0] = Block::Paragraph(Paragraph::text("hi"));
        assert_eq!(update_table_cell(&mut ctx, &mut cache, &mut resolver, tbox, &tbl, 0, 0, Some((0, 1))), Some(false));
        let full = layout_table(&mut ctx, &mut cache, &mut resolver, &tbl, Path::top(0), 300.0);
        let BlockBox::Table(fbox) = &full.blocks[0] else { panic!() };
        assert_tables_eq(tbox, fbox, "row 0 shrank");

        // 4. Exact-height row 1: wrapping updates content_y but row geometry stays unchanged.
        tbl.rows[1].cells[0].blocks[0] = Block::Paragraph(Paragraph::text("a a a a a a a a"));
        assert_eq!(update_table_cell(&mut ctx, &mut cache, &mut resolver, tbox, &tbl, 1, 0, Some((0, 1))), Some(true));
        let full = layout_table(&mut ctx, &mut cache, &mut resolver, &tbl, Path::top(0), 300.0);
        let BlockBox::Table(fbox) = &full.blocks[0] else { panic!() };
        assert_tables_eq(tbox, fbox, "exact height row");

        // 5. Multi-paragraph edit inside merged cell on row 2 (`inner_dirty = None`).
        tbl.rows[2].cells[0].blocks.push(Block::Paragraph(Paragraph::text("second para")));
        tbl.rows[2].cells[0].blocks.push(Block::Paragraph(Paragraph::text("third para")));
        assert_eq!(update_table_cell(&mut ctx, &mut cache, &mut resolver, tbox, &tbl, 2, 0, None), Some(false));
        let full = layout_table(&mut ctx, &mut cache, &mut resolver, &tbl, Path::top(0), 300.0);
        let BlockBox::Table(fbox) = &full.blocks[0] else { panic!() };
        assert_tables_eq(tbox, fbox, "multi-para merged cell");
    }

    #[test]
    fn update_table_cell_with_vertical_merges_matches_full_layout() {
        let mut host = FixedMeasurer::default();
        let mut measure = Measure::new();
        let mut styles = Styles::new();
        let style = make_style(&mut measure, &mut styles);
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        let mut resolver = FancyResolver {
            style,
            rtl: false,
            heights: vec![None; 4],
            valigns: vec![vec![1, 0], vec![0, 2], vec![0, 1], vec![0, 0]],
            hidden_row: None,
        };
        let mut tbl = Table {
            columns: vec![Default::default(); 2],
            rows: vec![
                Row { cells: vec![Cell { row_span: 3, ..Cell::text("span") }, Cell::text("r0")], ..Default::default() },
                Row { cells: vec![Cell { covered: true, ..Cell::text("") }, Cell::text("r1")], ..Default::default() },
                Row { cells: vec![Cell { covered: true, ..Cell::text("") }, Cell::text("r2")], ..Default::default() },
                Row { cells: vec![Cell::text("r3c0"), Cell::text("r3c1")], ..Default::default() },
            ],
            ..Default::default()
        };
        let mut cache = Cache::new();
        let mut flow = layout_table(&mut ctx, &mut cache, &mut resolver, &tbl, Path::top(0), 300.0);
        let BlockBox::Table(tbox) = &mut flow.blocks[0] else { panic!() };

        // Grow spanning cell (0, 0) so it stretches row 2 substantially.
        tbl.rows[0].cells[0].blocks[0] = Block::Paragraph(Paragraph::text("w ".repeat(60).trim()));
        assert_eq!(update_table_cell(&mut ctx, &mut cache, &mut resolver, tbox, &tbl, 0, 0, Some((0, 1))), Some(false));
        let full = layout_table(&mut ctx, &mut cache, &mut resolver, &tbl, Path::top(0), 300.0);
        let BlockBox::Table(fbox) = &full.blocks[0] else { panic!() };
        assert_tables_eq(tbox, fbox, "spanning cell stretched last row");

        // Grow non-spanning cell (1, 1) -> row 1 grows, so row 2 shrinks (while still stretched).
        tbl.rows[1].cells[1].blocks[0] = Block::Paragraph(Paragraph::text("x ".repeat(18).trim()));
        assert_eq!(update_table_cell(&mut ctx, &mut cache, &mut resolver, tbox, &tbl, 1, 1, Some((0, 1))), Some(false));
        let full = layout_table(&mut ctx, &mut cache, &mut resolver, &tbl, Path::top(0), 300.0);
        let BlockBox::Table(fbox) = &full.blocks[0] else { panic!() };
        assert_tables_eq(tbox, fbox, "covered row grew and eased stretched last row");

        // Shrink spanning cell (0, 0) back to 1 line -> row 2 shrinks all the way back to natural height.
        tbl.rows[0].cells[0].blocks[0] = Block::Paragraph(Paragraph::text("short"));
        assert_eq!(update_table_cell(&mut ctx, &mut cache, &mut resolver, tbox, &tbl, 0, 0, Some((0, 1))), Some(false));
        let full = layout_table(&mut ctx, &mut cache, &mut resolver, &tbl, Path::top(0), 300.0);
        let BlockBox::Table(fbox) = &full.blocks[0] else { panic!() };
        assert_tables_eq(tbox, fbox, "spanning cell shrank");
    }

    #[test]
    fn row_indexed_table_lookup_hit_and_y_range_match_linear_for_ltr_and_rtl() {
        let mut host = FixedMeasurer::default();
        let mut measure = Measure::new();
        let mut styles = Styles::new();
        let style = make_style(&mut measure, &mut styles);
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };

        for rtl in [false, true] {
            let mut resolver = FancyResolver { style, rtl, heights: vec![None; 6], valigns: Vec::new(), hidden_row: Some(2) };
            let tbl = Table {
                columns: vec![Default::default(); 3],
                rows: vec![
                    Row {
                        cells: vec![Cell { row_span: 4, ..Cell::text("vspan") }, Cell::text("r0c1"), Cell::text("r0c2")],
                        ..Default::default()
                    },
                    Row {
                        cells: vec![
                            Cell { covered: true, ..Cell::text("") },
                            Cell { col_span: 2, ..Cell::text("hspan") },
                            Cell { covered: true, ..Cell::text("") },
                        ],
                        ..Default::default()
                    },
                    Row { cells: vec![Cell::text("hidden-2"), Cell::text("h"), Cell::text("h")], ..Default::default() },
                    Row {
                        cells: vec![
                            Cell { covered: true, ..Cell::text("") },
                            Cell::text("r3c1"),
                            Cell { row_span: 2, ..Cell::text("vspan2") },
                        ],
                        ..Default::default()
                    },
                    Row {
                        cells: vec![Cell::text("r4c0"), Cell::text("r4c1"), Cell { covered: true, ..Cell::text("") }],
                        ..Default::default()
                    },
                    Row { cells: vec![Cell::text("r5c0"), Cell::text("r5c1"), Cell::text("r5c2")], ..Default::default() },
                ],
                ..Default::default()
            };
            let mut cache = Cache::new();
            let flow = layout_table(&mut ctx, &mut cache, &mut resolver, &tbl, Path::top(0), 300.0);
            let BlockBox::Table(tbox) = &flow.blocks[0] else { panic!() };

            // Every non-covered cell is found by `tbox.cell(r, c)` and `flow.find`.
            for cell in &tbox.cells {
                let got = tbox.cell(cell.row, cell.col).expect("indexed cell");
                assert_eq!((got.row, got.col), (cell.row, cell.col));
                assert!(flow.find(&Path(vec![0, cell.row, cell.col, 0])).is_some());
            }
            assert!(tbox.cell(1, 0).is_none());
            assert!(tbox.cell(1, 2).is_none());
            assert!(tbox.cell(2, 0).is_none());

            // `for_each_cell_in_y_range` visits every overlapping cell in exact `tbox.cells` order.
            let step = 7.0;
            let mut y0 = -10.0;
            while y0 < tbox.height + 10.0 {
                let y1 = y0 + 22.0;
                let mut got = Vec::new();
                tbox.for_each_cell_in_y_range(y0, y1, |c| {
                    if c.y + c.height > y0 + 0.01 && c.y < y1 - 0.01 {
                        got.push((c.row, c.col));
                    }
                });
                let expected: Vec<(u32, u32)> =
                    tbox.cells.iter().filter(|c| c.y + c.height > y0 + 0.01 && c.y < y1 - 0.01).map(|c| (c.row, c.col)).collect();
                assert_eq!(got, expected, "rtl={rtl}, y={y0}..{y1}");
                y0 += step;
            }

            // `flow::hit` matches linear cell search across a dense (x, y) grid.
            for xi in -1..=14 {
                let x = xi as f64 * 10.0;
                for yi in -1..=((tbox.height / 5.0) as i32 + 2) {
                    let y = yi as f64 * 5.0;
                    let actual = hit(&mut ctx, &flow, x, y);
                    let expected_cell = tbox
                        .cells
                        .iter()
                        .find(|c| x >= c.x && x < c.x + c.width && y >= c.y && y < c.y + c.height)
                        .or_else(|| {
                            tbox.cells
                                .iter()
                                .filter(|c| y >= c.y && y < c.y + c.height)
                                .min_by(|a, b| (a.x - x).abs().total_cmp(&(b.x - x).abs()))
                        })
                        .or_else(|| tbox.cells.last())
                        .unwrap();
                    let expected = hit(
                        &mut ctx,
                        &expected_cell.content,
                        x - expected_cell.x - expected_cell.look.margins[3],
                        y - expected_cell.y - expected_cell.content_y,
                    );
                    assert_eq!(actual, expected, "rtl={rtl} hit at ({x}, {y})");
                }
            }
        }
    }
}
