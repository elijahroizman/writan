//! What text goes around: tables that float (Word's `w:tblpPr`) and drawings. Each sits where its
//! layer says and takes no room of its own in the flow; the text beside it goes around it.
//!
//! Text that's cut into pages is placed a block at a time as its pages fill ([`place`]), since what's
//! placed on the page goes where that page is. The rest (cells, headers, notes) is placed at once
//! ([`settle`]).

use std::sync::Arc;

use crate::flow::{cap_beside, placed_above, space_above, space_before, BlockBox, Cache, FlowLayout, ParaBox, TableBox};
use crate::para::{Ctx, Float, FragKind, Gap, Line, LineEnd, ParaSpec};
use crate::text::{COLUMN_BREAK, PAGE_BREAK};

/// How a table floats, as its layer resolves it.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct TableFloat {
    /// Its left edge: from its column's, or from the paper's.
    pub x: f64,
    pub x_on_paper: bool,
    /// Its top: from that of the block after it, which it's anchored to, or from the paper's.
    pub y: f64,
    pub y_on_paper: bool,
    /// On the paper, how much of the room it doesn't fill goes above it, and that room.
    pub align: (f64, f64),
    /// Room to keep between it and the text: top, right, bottom, left.
    pub gaps: [f64; 4],
    /// Text goes through it, as if it weren't there.
    pub through: bool,
}

impl TableFloat {
    /// Its top, for a table this tall.
    pub fn y_on(&self, height: f64) -> f64 {
        self.y + self.align.0 * (self.align.1 - height)
    }
}

/// What a paragraph goes around in the text before it and on its page, and the columns it goes on in:
/// see [`ParaSpec::around`] and [`ParaSpec::columns`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Around {
    pub gaps: Vec<Gap>,
    pub columns: Vec<(f64, f64, u32, f64)>,
    pub stays: Vec<(usize, f64, f64)>,
}

/// A column of text that's being filled: where its first line is in the flow, where its room ends,
/// and where the two are on the paper.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Column {
    pub top: f64,
    pub bottom: f64,
    pub x: f64,
    pub y: f64,
    pub width: f64,
}

impl Column {
    /// Where a place on the paper is in the flow.
    pub fn flow(&self, y: f64) -> f64 {
        y - self.y + self.top
    }

    /// What's in the way on the paper, as it is for the text in this column.
    pub fn gap(&self, g: &Gap) -> Gap {
        let y = (self.flow(g.y.0).max(self.top), self.flow(g.y.1).min(self.bottom.max(self.top)));
        Gap { x: (g.x.0 - self.x, g.x.1 - self.x), y, table: true, at: None, after: 0 }
    }

    /// What's in the way in this column, on the paper.
    pub fn on_paper(&self, g: &Gap) -> Gap {
        Gap { x: (g.x.0 + self.x, g.x.1 + self.x), y: (g.y.0 - self.top + self.y, g.y.1 - self.top + self.y), ..*g }
    }
}

impl Gap {
    pub fn meets(&self, x: (f64, f64), y: (f64, f64)) -> bool {
        self.x.0 < x.1 - 0.01 && self.x.1 > x.0 + 0.01 && self.y.0 < y.1 - 0.01 && self.y.1 > y.0 + 0.01
    }
}

/// Whether something in these floats that text goes around, or did and text still does.
pub fn any(blocks: &[BlockBox]) -> bool {
    blocks.iter().any(|b| match b {
        BlockBox::Table(t) => t.floats.is_some(),
        BlockBox::Para(p) => p.around.is_some() || p.spec.goes_around(),
        _ => false,
    })
}

impl ParaSpec {
    fn goes_around(&self) -> bool {
        !self.drawings.is_empty() || !self.on_paper.is_empty()
    }
}

/// The first place at or below `y` for something this wide and tall that's clear of the gaps.
pub fn below<'a>(gaps: impl IntoIterator<Item = &'a Gap> + Clone, x: (f64, f64), mut y: f64, height: f64) -> f64 {
    while let Some(g) = gaps.clone().into_iter().find(|g| g.meets(x, (y, y + height))) {
        y = g.y.1;
    }
    y
}

/// How far across a drop cap's letters go.
pub fn letters(p: &ParaBox) -> (f64, f64) {
    let frags = p.layout.lines.iter().flat_map(|l| &l.frags);
    frags.fold((f64::MAX, f64::MIN), |(a, b), f| (a.min(f.x), b.max(f.x + f.width)))
}

/// Where the block after the ones before `i` starts with nothing in its way, and the drop cap waiting
/// for it, if one is.
pub fn start_of(blocks: &[BlockBox], i: usize, larger_spacing: bool) -> (f64, Option<usize>) {
    let (y, after, cap) = placed_above(blocks, i);
    let space = if cap_beside(blocks, i) { after } else { space_above(&blocks[i], after, larger_spacing) };
    (y + space, cap)
}

/// Places block `i` under the ones before it, clear of `gaps`; `start` says where it would go without
/// them when that isn't under the block before. A table that floats goes where `float` says, with the
/// top of what it's anchored to at the start: it's the caller's to work out. One without a place sits
/// in the text.
#[allow(clippy::too_many_arguments)]
pub fn place(
    ctx: &mut Ctx,
    cache: &mut Cache,
    blocks: &mut [BlockBox],
    i: usize,
    start: Option<f64>,
    larger_spacing: bool,
    gaps: &[Gap],
    float: Option<(f64, f64)>,
    width: f64,
) {
    let beside = cap_beside(blocks, i);
    let (at, cap) = start_of(blocks, i, larger_spacing);
    let at = start.unwrap_or(at);
    let (mut top, mut cap_gaps) = (at, gaps);
    // A cap goes with its paragraph, clear of what's in the way of either: one in the margin too.
    if let Some(BlockBox::Para(p)) =
        Some(&mut blocks[cap.unwrap_or(i)]).filter(|b| !beside && matches!(b, BlockBox::Para(p) if p.spec.floats))
    {
        if let Some(clear) = clear_in_margin(ctx, cache, p, top, gaps) {
            // What's in the way in the text isn't in the margin's.
            (top, cap_gaps) = (clear, &[]);
        }
    }
    let lead = space_before(&blocks[i]);
    match &mut blocks[i] {
        // (It goes around things once its paragraph has its place.)
        BlockBox::Para(p) if beside => {
            wrap(ctx, cache, p, at, &[]);
            p.y = at;
        }
        BlockBox::Para(p) => {
            wrap(ctx, cache, p, top, if p.spec.floats { cap_gaps } else { gaps });
            p.y = top;
        }
        BlockBox::Table(t) => {
            t.anchor = float.map(|_| at);
            t.from = at;
            (t.x, t.y) = match (float, t.floats.as_deref()) {
                (Some(place), _) => place,
                (None, Some(f)) if !f.x_on_paper => (f.x, below(gaps, (f.x, f.x + t.width), at, t.height)),
                _ => (t.x, below(gaps, (t.x, t.x + t.width), at, t.height)),
            };
        }
        BlockBox::Preview { y, flow, from, .. } => {
            *from = at;
            // (What only reaches the space above its text isn't in its way.)
            *y = below(gaps, (0.0, width), at + lead, flow.height - lead) - lead;
        }
        BlockBox::Empty { y, .. } => *y = at,
    }
    if let Some(BlockBox::Para(p)) = cap.map(|c| &mut blocks[c]) {
        wrap(ctx, cache, p, top, cap_gaps);
        p.y = top;
    }
}

/// Where a drop cap in the margin goes to be clear of `gaps`, from `top` down, if it's one.
fn clear_in_margin(ctx: &mut Ctx, cache: &mut Cache, p: &mut ParaBox, top: f64, gaps: &[Gap]) -> Option<f64> {
    // (Where its letters are with nothing around.)
    wrap(ctx, cache, p, top, &[]);
    let (left, right) = letters(p);
    // (Not of its paragraph's own that go down along with it: it would never get past them.)
    (left < 0.0).then(|| below(gaps.iter().filter(|g| g.at.is_none()), (left, right), top, p.layout.height))
}

/// Places the drop cap in block `i` higher up than the paragraph it's beside, clear of `gaps`.
pub fn place_cap(ctx: &mut Ctx, cache: &mut Cache, blocks: &mut [BlockBox], i: usize, top: f64, gaps: &[Gap]) {
    if let BlockBox::Para(p) = &mut blocks[i] {
        let (top, gaps) = clear_in_margin(ctx, cache, p, top, gaps).map_or((top, gaps), |top| (top, &[]));
        wrap(ctx, cache, p, top, gaps);
        p.y = top;
    }
}

/// How far down the text before block `i` goes, without the space after it.
pub fn end_of(blocks: &[BlockBox], i: usize) -> f64 {
    placed_above(blocks, i).0
}

/// How far down placed blocks go, with the space after the last.
pub fn height(blocks: &[BlockBox]) -> f64 {
    let (y, after, _) = placed_above(blocks, blocks.len());
    y + after
}

/// The bottom of line `i` of a placed paragraph.
pub fn bottom_of(p: &ParaBox, i: usize) -> f64 {
    p.y + p.layout.lines[i].top + p.layout.lines[i].height
}

/// Where line `l` of a paragraph has text, from and to: more than one place where it goes on past something. A space
/// at the end hangs past that.
pub fn stretches(ctx: &mut Ctx, spec: &ParaSpec, l: &Line) -> Vec<(f64, f64)> {
    let ends = l.splits.iter().copied().chain([l.frags.len()]);
    let mut from = 0;
    let mut out = Vec::new();
    for to in ends {
        let frags = &l.frags[std::mem::replace(&mut from, to)..to];
        let last = frags.iter().map(|f| f.end).max();
        let mut x = (f64::MAX, f64::MIN);
        for f in frags {
            let (mut a, mut b) = (f.x, f.x + f.width);
            if let (FragKind::Text(s), true) = (&f.kind, Some(f.end) == last) {
                let text = &spec.text[f.start as usize..f.end as usize];
                let spaces = (text.len() - text.trim_end_matches(' ').len()) as f64 * ctx.text_width(*s, " ");
                *(if f.rtl { &mut a } else { &mut b }) += if f.rtl { spaces } else { -spaces };
            }
            x = (x.0.min(a), x.1.max(b));
        }
        out.extend(Some(x).filter(|x| x.0 < x.1));
    }
    out
}

/// What a table that floats with its top at `y` puts in the way, down to `bottom`.
pub fn around_table(t: &TableBox, y: f64, bottom: f64) -> Gap {
    let [above, right, below, left] = t.floats.as_deref().map_or([0.0; 4], |f| f.gaps);
    Gap { x: (t.x - left, t.x + t.width + right), y: (y - above, bottom + below), table: true, at: None, after: 0 }
}

/// Moves the rows of a table that goes on at `top`, from `from` down in it on, below what's in their way there, each as
/// far as it has to go. The room ends at `bottom`.
pub fn clear_rows(t: &mut TableBox, from: f64, top: f64, bottom: f64, gaps: &[Gap]) {
    let Some(first) = t.rows.iter().position(|r| r.y + r.height > from + 0.01) else { return };
    let across = t.across_at(from + 0.02);
    for r in first..t.rows.len() {
        let row = &t.rows[r];
        let (at, height) = if r == first { (from.max(row.y), row.y + row.height - from.max(row.y)) } else { (row.y, row.height) };
        let start = if r == first { top } else { t.y + at };
        if start > bottom {
            break;
        }
        // (One that's taller than the room is cut where that ends.)
        let mut to = start;
        while let Some(g) = gaps.iter().find(|g| g.meets(across, (to, (to + height).min(bottom)))) {
            to = g.y.1;
        }
        let least = height.min(48.0);
        if r == first && to + least > bottom {
            to = below(gaps, across, start, least);
        }
        if to > t.y + at + 1e-6 {
            t.move_rest(r, at, to - t.y);
        }
    }
}

/// Places text that isn't cut into pages: its blocks one under another, going around what floats in
/// it. `paper` says where its top left is on the paper, for what's placed there. Answers its height
/// and the tables that float.
pub fn settle(
    ctx: &mut Ctx,
    cache: &mut Cache,
    blocks: &mut [BlockBox],
    width: f64,
    larger_spacing: bool,
    paper: Option<(f64, f64)>,
) -> (f64, Vec<usize>) {
    let (mut gaps, mut floats, mut lowest) = (Vec::<Gap>::new(), Vec::new(), 0.0f64);
    for i in 0..blocks.len() {
        let mut float = None;
        if let BlockBox::Table(t) = &blocks[i] {
            if let Some(f) = t.floats.as_deref() {
                let at = anchor(blocks, i, larger_spacing);
                let x = if f.x_on_paper { f.x - paper.map_or(0.0, |p| p.0) } else { f.x };
                let y = match paper {
                    Some(p) if f.y_on_paper => f.y_on(t.height) - p.1,
                    _ => below(&gaps, (x, x + t.width), at + if f.y_on_paper { 0.0 } else { f.y }, t.height),
                };
                float = Some((x, y));
                floats.push(i);
            }
        }
        if let (Some(paper), BlockBox::Para(p)) = (paper, &blocks[i]) {
            let on = p.spec.on_paper.iter().flat_map(Float::gaps);
            gaps.extend(on.map(|g| Gap { x: (g.x.0 - paper.0, g.x.1 - paper.0), y: (g.y.0 - paper.1, g.y.1 - paper.1), ..g }));
        }
        place(ctx, cache, blocks, i, None, larger_spacing, &gaps, float, width);
        match &blocks[i] {
            BlockBox::Table(t) if t.anchor.is_some() => {
                if t.floats.as_deref().is_some_and(|f| !f.through) {
                    gaps.push(around_table(t, t.y, t.y + t.height));
                }
                if t.floats.as_deref().is_some_and(|f| !f.y_on_paper) {
                    lowest = lowest.max(t.y + t.height);
                }
            }
            BlockBox::Para(_) => {
                for k in placed_above(blocks, i + 1).2.into_iter().chain([i]) {
                    if let BlockBox::Para(p) = &blocks[k] {
                        own_gaps(p, &mut gaps);
                    }
                }
            }
            _ => {}
        }
    }
    let (y, after, _) = placed_above(blocks, blocks.len());
    ((y + after).max(lowest), floats)
}

/// The top of what table `i` is anchored to, when it floats there: the next block that doesn't.
pub fn anchor(blocks: &[BlockBox], i: usize, larger_spacing: bool) -> f64 {
    let (y, after, _) = placed_above(blocks, i);
    let on =
        blocks[i + 1..].iter().find(|b| !matches!(b, BlockBox::Table(t) if t.floats.is_some()) && !matches!(b, BlockBox::Empty { .. }));
    let before = if let Some(BlockBox::Para(p)) = on { p.spec.space_before } else { 0.0 };
    y + if larger_spacing { after.max(before) } else { after + before }
}

/// Puts the drawings anchored in a placed paragraph in the way of the text after it.
pub fn own_gaps(p: &ParaBox, gaps: &mut Vec<Gap>) {
    for f in p.spec.placed_floats(&p.layout.anchor_lines) {
        gaps.extend(f.down(p.y).gaps());
    }
}

/// The drawings of a placed paragraph that count from its place, each with its line.
pub fn own_floats(p: &ParaBox) -> impl Iterator<Item = (usize, Float)> + '_ {
    let placed = p.spec.placed_floats(&p.layout.anchor_lines).enumerate();
    placed.map(|(k, f)| (p.layout.float_line(k, &p.spec.drawings[k]), f.down(p.y)))
}

/// Lays the paragraph out around what's in its way with its first line at `top`, or as it is when
/// nothing is.
fn wrap(ctx: &mut Ctx, cache: &mut Cache, p: &mut ParaBox, top: f64, gaps: &[Gap]) {
    let width = p.layout.width;
    if p.around.take().is_some() {
        p.layout = cache.layout(ctx, &p.spec, width);
    }
    go_around(ctx, cache, p, top, gaps, Around::default());
}

/// Goes on with a paragraph's line `k` at the top of another column, which has other things in the
/// way of its text and can have another width, and be `x` further across. Its lines before that stay as
/// they are, and with `text` so do that line's drawings.
#[allow(clippy::too_many_arguments)]
pub fn go_on(ctx: &mut Ctx, cache: &mut Cache, p: &mut ParaBox, k: usize, text: bool, top: f64, (width, x): (f64, f64), gaps: &[Gap]) {
    let mut own = p.around.as_deref().cloned().unwrap_or_default();
    let at = top - p.y;
    let mut under: Vec<Gap> = own.gaps.extract_if(.., |g| g.y.0 >= at - 0.01).collect();
    own.gaps.iter_mut().for_each(|g| g.y.1 = g.y.1.min(at));
    let k = k.min(p.layout.lines.len() - 1);
    let lines = |p: &ParaBox| p.layout.lines.iter().take(k).map(|l| (l.start, l.top)).collect::<Vec<_>>();
    let before = if cfg!(debug_assertions) { lines(p) } else { Vec::new() };
    // (Only from that line on: one before it can reach down that far while it's laid out, and would go
    // along, with the page counting on it being where it was.)
    let after = p.layout.lines[k].start;
    let gaps: Vec<Gap> = gaps.iter().map(|g| Gap { after, ..*g }).collect();
    let natural = p.layout.lines[k].page_from.min(k.checked_sub(1).map_or(f64::MAX, |k| p.layout.lines[k].top + p.layout.lines[k].height));
    if at > natural + 0.01 {
        // It starts further down: the page before had no room beside what floats there.
        own.gaps.push(Gap { x: (f64::MIN, f64::MAX), y: (natural, at), table: true, at: None, after });
    }
    let same = at <= natural + 0.01 && own.columns.last().map_or((p.layout.width, 0.0), |c| (c.1, c.3)) == (width, x);
    let clear = |g: &Gap| !g.meets((0.0, width), (top, p.y + p.layout.height));
    // (One of its drawings can be in the way of the lines before the column's end only.)
    let stay = |(i, f): &(usize, &Float)| p.layout.float_line(*i, f) < k + usize::from(text);
    let own_after = p.spec.drawings.iter().enumerate().any(|(i, f)| p.layout.float_line(i, f) < k);
    let from = p.spec.drawings.iter().enumerate().filter(stay).map(|(_, f)| f.at + 1).fold(after, u32::max);
    let place = |i: usize| p.layout.anchor_lines.iter().zip(&p.layout.page_tops).find(|(a, _)| a.0 == i).map(|(a, top)| (i, a.1, *top));
    let stays: Vec<(usize, f64, f64)> = p.spec.drawings.iter().enumerate().filter(stay).filter_map(|(i, _)| place(i)).collect();
    if same && !own_after && p.around.is_none() && gaps.iter().all(clear) {
        return;
    }
    own.columns.retain(|c| c.0 < at - 0.01);
    own.columns.push((at, width, from, x));
    own.stays = stays;
    p.layout = cache.layout_by_key(ctx, &own.of(&p.spec), p.layout.width);
    if let Some(l) = k.checked_sub(1).and_then(|k| p.layout.lines.get(k)).filter(|l| l.end > after) {
        // The line before took text from this one. What it would reach down into kept it short, and still does.
        // (A line can end 0.01 into something without meeting it.)
        under.retain(|g| g.y.0 < l.top + l.height - 0.01);
        if !under.is_empty() {
            own.gaps.extend(under.iter().map(|g| Gap { y: (at - 0.02, at), ..*g }));
            p.layout = cache.layout_by_key(ctx, &own.of(&p.spec), p.layout.width);
        }
    }
    p.around = Some(Arc::new(own.clone()));
    go_around(ctx, cache, p, p.y, &gaps, own);
    debug_assert!(
        !p.spec.drawings.is_empty() || lines(p).iter().zip(&before).all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() < 0.02),
        "lines moved to the next page: {before:?} {:?}",
        lines(p)
    );
}

/// The column that text goes on in: how wide it is, how far across from where the text was, and how far a
/// table that keeps its own width can go. `larger` is as [`place`] has it.
pub struct Across {
    pub width: f64,
    pub x: f64,
    pub most: f64,
    pub larger: bool,
    /// Where its room ends in the flow.
    pub bottom: f64,
}

/// Goes on with the text of a content control or a cell, `flow`, from `at` down in it, at the top of another
/// column as [`go_on`] does with a paragraph's: `top` is that in the flow, and `gaps` are too. `next` is the
/// same flow laid out for that column.
pub fn go_on_in(
    ctx: &mut Ctx,
    cache: &mut Cache,
    flow: &mut FlowLayout,
    next: &FlowLayout,
    (at, top): (f64, f64),
    column: &Across,
    gaps: &[Gap],
) {
    let blocks = &mut flow.blocks;
    let Some(i) = blocks.iter().position(|b| b.bottom_y() > at + 0.01).filter(|_| next.blocks.len() == blocks.len()) else { return };
    let inside = blocks[i].top_y() < at - 0.01;
    match (&mut blocks[i], &next.blocks[i]) {
        (BlockBox::Para(p), _) if inside => {
            let line = (0..p.layout.lines.len()).find(|k| p.y + p.line_extent(*k).1 > at + 0.01).unwrap_or(0);
            let text = p.y + p.line_extent(line).0 < at - 0.01;
            keep_moves(ctx, cache, p, line);
            go_on(ctx, cache, p, line, text, top, (column.width, column.x), gaps);
        }
        (BlockBox::Preview { y, flow, .. }, BlockBox::Preview { flow: next, .. }) if inside => {
            let gaps: Vec<Gap> = gaps.iter().map(|g| g.down(-*y)).collect();
            go_on_in(ctx, cache, flow, next, (at - *y, top - *y), &Across { bottom: column.bottom - *y, ..*column }, &gaps);
        }
        (BlockBox::Table(t), BlockBox::Table(next)) if inside => {
            let narrower = t.x + t.width > column.most + 0.5 && (column.width < t.across - 0.5 || column.most == f64::MIN);
            if t.spliced || narrower {
                t.go_on_as(ctx, cache, next, next.x + column.x - t.x, at - t.y, f64::MAX, column.larger);
            }
            if !gaps.is_empty() {
                clear_rows(t, at - t.y, at, column.bottom, gaps);
            }
        }
        _ => {}
    }
    for k in i + usize::from(inside)..blocks.len() {
        blocks[k] = next.blocks[k].clone();
        place(ctx, cache, blocks, k, (k == i).then_some(top), column.larger, gaps, None, column.width);
        if column.x != 0.0 {
            move_across(ctx, cache, &mut blocks[k], column.x);
        }
    }
    flow.height = height(blocks);
}

/// Lines a cut moved down to another page are only moved there. Before the paragraph is laid out again, notes
/// that as gaps above them, for those up to line `k`.
fn keep_moves(ctx: &mut Ctx, cache: &mut Cache, p: &mut ParaBox, k: usize) {
    let mut own = p.around.as_deref().cloned().unwrap_or_default();
    let plain = cache.layout_by_key(ctx, &own.of(&p.spec), p.layout.width);
    let mut moved = 0.0;
    for (now, was) in p.layout.lines.iter().zip(&plain.lines).take(k + 1) {
        let by = now.top - was.top;
        if by > moved + 0.01 {
            own.gaps.push(Gap {
                x: (f64::MIN, f64::MAX),
                y: (was.page_from + moved, was.page_from + by),
                table: true,
                at: None,
                after: now.start,
            });
            moved = by;
        }
    }
    if moved > 0.0 {
        p.around = Some(Arc::new(own));
    }
}

/// Moves a block that's laid out for its column across to that.
fn move_across(ctx: &mut Ctx, cache: &mut Cache, block: &mut BlockBox, by: f64) {
    match block {
        BlockBox::Para(p) => {
            let mut own = p.around.as_deref().cloned().unwrap_or_default();
            own.columns = vec![(0.0, p.layout.width, 0, by)];
            p.layout = cache.layout_by_key(ctx, &own.of(&p.spec), p.layout.width);
            p.around = Some(Arc::new(own));
        }
        BlockBox::Table(t) => t.x += by,
        BlockBox::Preview { flow, .. } => flow.blocks.iter_mut().for_each(|b| move_across(ctx, cache, b, by)),
        BlockBox::Empty { .. } => {}
    }
}

impl Around {
    /// A paragraph's spec with this in its way.
    fn of(&self, spec: &ParaSpec) -> ParaSpec {
        let mut out = spec.copy();
        (out.around, out.columns, out.stays) = (self.gaps.clone(), self.columns.clone(), self.stays.clone());
        out
    }
}

/// Lays the paragraph out around what's in its way, more than what's in `own`, until it meets nothing new.
fn go_around(ctx: &mut Ctx, cache: &mut Cache, p: &mut ParaBox, top: f64, gaps: &[Gap], own: Around) {
    let width = own.columns.iter().map(|c| c.1).fold(p.layout.width, f64::max);
    // Without pages, the text after a break in it goes below every float before, even one below all
    // of the paragraph.
    let breaks = p.spec.text.contains([PAGE_BREAK, COLUMN_BREAK]);
    let mut met = 0;
    // Going around one makes it longer, so it can meet the next.
    for _ in 0..8 {
        // (All of an outline it reaches into, which is many gaps one under another.)
        let mut end = top + p.layout.height;
        while let Some(g) = gaps.iter().find(|g| g.y.0 < end + 0.01 && g.y.1 > end + 0.02 && g.meets((0.0, width), g.y)) {
            end = g.y.1;
        }
        let meets = |g: &&Gap| g.meets((0.0, width), (top, end)) || breaks && !g.table && g.y.1 > top;
        let now: Vec<Gap> = gaps.iter().filter(meets).map(|g| g.down(-top)).collect();
        if now.len() <= met {
            break;
        }
        met = now.len();
        let around = Around { gaps: [&own.gaps[..], &now[..]].concat(), columns: own.columns.clone(), stays: own.stays.clone() };
        p.layout = cache.layout_by_key(ctx, &around.of(&p.spec), p.layout.width);
        p.around = Some(Arc::new(around));
    }
}

/// Puts a block's new box where its old one `was`, going around the same: for an edit that can turn
/// out to change nothing around it.
pub fn place_as(ctx: &mut Ctx, cache: &mut Cache, new: &mut BlockBox, was: &BlockBox) {
    let (p, around) = match (new, was) {
        (BlockBox::Table(t), BlockBox::Table(was)) => {
            (t.x, t.y, t.anchor, t.from) = (was.x, was.y, was.anchor, was.from);
            return;
        }
        (BlockBox::Para(p), BlockBox::Para(was)) => (p, &was.around),
        _ => return,
    };
    let Some(around) = around else { return };
    p.layout = cache.layout_by_key(ctx, &around.of(&p.spec), p.layout.width);
    p.around = Some(around.clone());
}

/// Whether a line ends a page or a column.
pub fn ends_page(end: LineEnd) -> bool {
    matches!(end, LineEnd::PageBreak | LineEnd::ColumnBreak)
}
