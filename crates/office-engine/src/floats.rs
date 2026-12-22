//! Tables that float (Word's `w:tblpPr`): each sits where its layer says, takes no room of its own
//! in the flow, and the text beside it goes around it, on whichever side has more room. So does the
//! text after a drawing it's to go around ([`ParaSpec::drawings`]).
//!
//! A flow without any is stacked by [`crate::flow::restack`] alone. One with some goes through
//! [`place`] after, which lays out again only the paragraphs something is in the way of.

use crate::flow::{cap_beside, placed_above, BlockBox, Cache, ParaBox, TableBox};
use crate::para::{Ctx, Gap, LineEnd, ParaSpec};
use crate::text::{COLUMN_BREAK, PAGE_BREAK};

/// How a table floats, as its layer resolves it.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct TableFloat {
    /// How far it is below the top of the block after it, which it's anchored to.
    pub down: f64,
    /// Room to keep between it and the text: top, right, bottom, left.
    pub gaps: [f64; 4],
    /// The height of a page's text. A taller table can't float: it goes on over pages in the text.
    pub most: f64,
    /// Its layer places it on the page, once the pages are known ([`Fixed`]).
    pub on_page: bool,
}

/// What's known of a table's place once the pages are cut.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Fixed {
    /// Its place in the flow, for one that's placed on the page.
    pub y: Option<f64>,
    /// The stretch of the flow on its page: text elsewhere doesn't go around it.
    pub page: (f64, f64),
    /// It has no place it can keep, and sits in the text instead.
    pub in_text: bool,
}

impl Gap {
    fn meets(&self, x: (f64, f64), y: (f64, f64)) -> bool {
        self.x.0 < x.1 - 0.01 && self.x.1 > x.0 + 0.01 && self.y.0 < y.1 - 0.01 && self.y.1 > y.0 + 0.01
    }
}

/// Whether [`place`] has work to do: something floats, or did and text still goes around it.
pub fn any(blocks: &[BlockBox]) -> bool {
    blocks.iter().any(|b| match b {
        BlockBox::Table(t) => t.floats.is_some(),
        BlockBox::Para(p) => p.wrapped || !p.spec.drawings.is_empty(),
        _ => false,
    })
}

/// Places the blocks as [`crate::flow::restack`] does, with the text going around the tables that
/// float. `fixed` has what's known of the ones whose pages are cut, by index. Answers the flow's
/// height and which blocks float.
pub fn place(
    ctx: &mut Ctx,
    cache: &mut Cache,
    blocks: &mut [BlockBox],
    width: f64,
    larger_spacing: bool,
    fixed: &[(usize, Fixed)],
) -> (f64, Vec<usize>) {
    let mut sits: Vec<usize> = Vec::new();
    'again: loop {
        let mut p = Placer { fixed, larger_spacing, width, sits: std::mem::take(&mut sits), ..Placer::default() };
        for (i, b) in blocks.iter().enumerate() {
            if let (BlockBox::Table(t), Some(y)) = (b, p.fixed(i).and_then(|f| f.y)) {
                if t.floats.is_some() {
                    p.gaps.push(p.around(i, t, y));
                }
            }
        }
        for i in 0..blocks.len() {
            p.step(ctx, cache, blocks, i);
            if p.anchors_moved(blocks, i) {
                p.sits.push(i);
                sits = p.sits;
                continue 'again;
            }
        }
        return ((p.y + p.after).max(p.lowest), p.floats);
    }
}

/// Places block `i` under the ones before it, as [`place`] does in text without tables that float.
/// Only the drawings anchored from block `from` on are in its way: the ones before are in another
/// column.
pub fn place_block(ctx: &mut Ctx, cache: &mut Cache, blocks: &mut [BlockBox], from: usize, i: usize, larger_spacing: bool) {
    let (y, after, cap) = placed_above(blocks, i);
    let width = blocks[i].across().unwrap_or(0.0);
    let mut p = Placer { larger_spacing, width, y, after, cap, ..Placer::default() };
    for b in &blocks[from.min(i)..i] {
        if let BlockBox::Para(b) = b {
            p.drawn = p.drawn.max(push_drawings(b, &mut p.gaps));
        }
    }
    p.step(ctx, cache, blocks, i);
}

/// Where the next block goes, and what's in its way.
#[derive(Default)]
struct Placer<'a> {
    fixed: &'a [(usize, Fixed)],
    larger_spacing: bool,
    width: f64,
    y: f64,
    /// The space after the last paragraph.
    after: f64,
    gaps: Vec<Gap>,
    floats: Vec<usize>,
    /// The lowest any table reaches. A page that ends early is as long as the tables on it.
    lowest: f64,
    /// And the lowest any drawing does.
    drawn: f64,
    /// A drop cap, waiting for the top of the paragraph it's beside.
    cap: Option<usize>,
    /// Tables known to sit in the text for want of room to float.
    sits: Vec<usize>,
}

/// The first place at or below `y` for something this wide and tall that's clear of the gaps.
fn below<'a>(gaps: impl IntoIterator<Item = &'a Gap> + Clone, x: (f64, f64), mut y: f64, height: f64) -> f64 {
    while let Some(g) = gaps.clone().into_iter().find(|g| g.meets(x, (y, y + height))) {
        y = g.y.1;
    }
    y
}

impl Placer<'_> {
    fn fixed(&self, i: usize) -> Option<Fixed> {
        self.fixed.iter().find(|f| f.0 == i).map(|f| f.1)
    }

    fn space(&self, before: f64) -> f64 {
        if self.larger_spacing {
            self.after.max(before)
        } else {
            self.after + before
        }
    }

    /// Whether table `i` turned out to sit in the text, below a drawing, with a floating one before
    /// it that's anchored to it and was placed as if it floated too.
    fn anchors_moved(&self, blocks: &[BlockBox], i: usize) -> bool {
        let floated = |b: &BlockBox| matches!(b, BlockBox::Table(TableBox { anchor: Some(_), .. }));
        let BlockBox::Table(t) = &blocks[i] else { return false };
        let new = t.floats.is_some() && t.anchor.is_none() && !self.in_text(i);
        new && i > 0 && floated(&blocks[i - 1]) && self.gaps.iter().any(|g| !g.table)
    }

    fn in_text(&self, i: usize) -> bool {
        self.sits.contains(&i) || self.fixed(i).is_some_and(|f| f.in_text)
    }

    /// Where a block that isn't text goes if no table floats.
    fn under_drawings(&self, x: (f64, f64), height: f64) -> f64 {
        below(self.gaps.iter().filter(|g| !g.table), x, self.y + self.after, height)
    }

    /// What a table that floats at `y` puts in the way.
    fn around(&self, i: usize, t: &TableBox, y: f64) -> Gap {
        let page = self.fixed(i).map_or((f64::MIN, f64::MAX), |f| f.page);
        let [above, right, below, left] = t.floats.as_deref().map_or([0.0; 4], |f| f.gaps);
        Gap {
            x: (t.x - left, t.x + t.width + right),
            y: ((y - above).max(page.0), (y + t.height + below).min(page.1)),
            table: true,
            at: None,
            after: 0,
        }
    }

    fn step(&mut self, ctx: &mut Ctx, cache: &mut Cache, blocks: &mut [BlockBox], i: usize) {
        let beside = cap_beside(blocks, i);
        // What it's anchored to, and the space above that. A table can't float beside what starts
        // the next page.
        let anchor = blocks.iter().enumerate().skip(i + 1).find_map(|(k, b)| match b {
            BlockBox::Table(t) if t.floats.is_some() && !self.in_text(k) => None,
            BlockBox::Para(p) => Some((!p.keep.page_break_before).then(|| self.space(p.spec.space_before))),
            BlockBox::Table(t) => Some(Some(self.under_drawings((t.x, t.x + t.width), t.height) - self.y)),
            BlockBox::Preview { flow, .. } => Some(Some(self.under_drawings((0.0, self.width), flow.height) - self.y)),
            BlockBox::Empty { .. } => Some(Some(self.after)),
        });
        if let BlockBox::Table(t) = &mut blocks[i] {
            let place = |f: TableFloat, space: f64| {
                if self.in_text(i) {
                    return None;
                }
                let at = self.y + space;
                if f.on_page {
                    return Some((f, at, self.fixed(i).and_then(|f| f.y).unwrap_or(at)));
                }
                let top = below(&self.gaps, (t.x, t.x + t.width), at + f.down.min(f.most - t.height).max(0.0), t.height);
                // Under others that float from the same place, it can be too far down for one page.
                (top + t.height - at <= f.most + 0.01).then_some((f, at, top))
            };
            let placed = t.floats.as_deref().copied().zip(anchor.unwrap_or(Some(self.after))).and_then(|(f, space)| place(f, space));
            t.anchor = placed.map(|(_, at, _)| at);
            if let Some((f, at, top)) = placed {
                t.y = top;
                // (Past its anchor, so that's on a page even with nothing after it.)
                self.lowest = self.lowest.max(at + 0.1);
                if !f.on_page {
                    self.gaps.push(self.around(i, t, top));
                    self.lowest = self.lowest.max(top + t.height);
                }
                self.floats.push(i);
                return;
            }
        }
        let top = match &mut blocks[i] {
            BlockBox::Para(p) if beside => {
                p.y = self.y + self.after;
                self.cap = Some(i);
                return;
            }
            BlockBox::Para(p) => {
                if p.keep.page_break_before && self.lowest.max(self.drawn) > self.y {
                    (self.y, self.after) = (self.lowest.max(self.drawn), 0.0);
                }
                self.y += self.space(p.spec.space_before);
                self.after = p.spec.space_after;
                wrap(ctx, cache, p, self.y, &self.gaps);
                p.y = self.y;
                self.y += p.layout.height;
                self.drawn = self.drawn.max(push_drawings(p, &mut self.gaps));
                if self.lowest.max(self.drawn) > self.y && p.layout.lines.last().is_some_and(|l| l.ends == LineEnd::PageBreak) {
                    (self.y, self.after) = (self.lowest.max(self.drawn), 0.0);
                }
                p.y
            }
            BlockBox::Table(t) => {
                t.from = self.under_drawings((t.x, t.x + t.width), t.height);
                t.y = below(&self.gaps, (t.x, t.x + t.width), self.y + self.after, t.height);
                (self.y, self.after) = (t.y + t.height, 0.0);
                t.y
            }
            BlockBox::Preview { y: top, flow, from, .. } => {
                *from = self.under_drawings((0.0, self.width), flow.height);
                *top = below(&self.gaps, (0.0, self.width), self.y + self.after, flow.height);
                (self.y, self.after) = (*top + flow.height, 0.0);
                *top
            }
            BlockBox::Empty { y: top, .. } => {
                *top = self.y;
                return;
            }
        };
        if let Some(BlockBox::Para(p)) = self.cap.take().map(|c| &mut blocks[c]) {
            wrap(ctx, cache, p, top, &self.gaps);
            p.y = top;
            self.drawn = self.drawn.max(push_drawings(p, &mut self.gaps));
            self.y = self.y.max(top + p.layout.height);
        }
    }
}

/// Puts the drawings anchored in a placed paragraph in the way of the text after it. Answers the
/// lowest any reaches.
fn push_drawings(p: &ParaBox, gaps: &mut Vec<Gap>) -> f64 {
    let mut lowest: f64 = 0.0;
    for f in p.spec.placed_floats(&p.layout.anchor_lines) {
        gaps.extend(f.down(p.y).gaps());
        lowest = lowest.max(p.y + f.bottom);
    }
    lowest
}

/// Lays the paragraph out around what's in its way with its first line at `top`, or as it is when
/// nothing is.
fn wrap(ctx: &mut Ctx, cache: &mut Cache, p: &mut ParaBox, top: f64, gaps: &[Gap]) {
    let width = p.layout.width;
    if p.wrapped {
        p.layout = cache.layout(ctx, &p.spec, width);
        p.wrapped = false;
    }
    // After a break in it the text goes below every float before, even one below all of the
    // paragraph. (A table's gap ends with its page or column: see [`Fixed::page`].)
    let breaks = p.spec.text.contains([PAGE_BREAK, COLUMN_BREAK]);
    let mut met = 0;
    // Going around one makes it longer, so it can meet the next.
    for _ in 0..8 {
        // (All of an outline it reaches into, which is many gaps one under another.)
        let mut end = top + p.layout.height;
        while let Some(g) = gaps.iter().find(|g| !g.table && g.y.0 < end + 0.01 && g.y.1 > end + 0.02) {
            end = g.y.1;
        }
        let meets = |g: &&Gap| g.meets((0.0, width), (top, end)) || breaks && !g.table && g.y.1 > top;
        let now: Vec<Gap> = gaps.iter().filter(meets).map(|g| g.down(-top)).collect();
        if now.len() <= met {
            break;
        }
        p.layout = cache.layout_by_key(ctx, &ParaSpec { around: now.clone(), ..(*p.spec).clone() }, width);
        p.wrapped = true;
        met = now.len();
    }
}
