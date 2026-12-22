//! Tables that float (Word's `w:tblpPr`): each sits where its layer says, takes no room of its own
//! in the flow, and the text beside it goes around it, on whichever side has more room. So does the
//! text after a drawing it's to go around ([`ParaSpec::drawings`]).
//!
//! A flow without any is stacked by [`crate::flow::restack`] alone. One with some goes through
//! [`place`] after, which lays out again only the paragraphs something is in the way of.

use crate::flow::{cap_beside, BlockBox, Cache, ParaBox};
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
    let fixed = |i: usize| fixed.iter().find(|f| f.0 == i).map(|f| f.1);
    let around = |i: usize, t: &crate::flow::TableBox, y: f64| {
        let page = fixed(i).map_or((f64::MIN, f64::MAX), |f| f.page);
        let [above, right, below, left] = t.floats.as_deref().map_or([0.0; 4], |f| f.gaps);
        Gap {
            x: (t.x - left, t.x + t.width + right),
            y: ((y - above).max(page.0), (y + t.height + below).min(page.1)),
            table: true,
            at: None,
        }
    };
    let mut gaps: Vec<Gap> = Vec::new();
    for (i, b) in blocks.iter().enumerate() {
        if let (BlockBox::Table(t), Some(y)) = (b, fixed(i).and_then(|f| f.y)) {
            if t.floats.is_some() {
                gaps.push(around(i, t, y));
            }
        }
    }
    let mut floats = Vec::new();
    let (mut y, mut prev_after) = (0.0f64, 0.0f64);
    // The lowest any table reaches. A page that ends early is as long as the tables on it.
    let mut lowest = 0.0f64;
    // And the lowest any drawing does.
    let mut drawn = 0.0f64;
    // A drop cap, waiting for the top of the paragraph it's beside.
    let mut cap: Option<usize> = None;
    let space = |after: f64, before: f64| if larger_spacing { after.max(before) } else { after + before };
    let below = |gaps: &[Gap], x: (f64, f64), mut y: f64, height: f64| {
        while let Some(g) = gaps.iter().find(|g| g.meets(x, (y, y + height))) {
            y = g.y.1;
        }
        y
    };
    for i in 0..blocks.len() {
        let beside = cap_beside(blocks, i);
        // What it's anchored to, and the space above that. A table can't float beside what starts
        // the next page.
        let anchor = blocks[i + 1..].iter().find_map(|b| match b {
            BlockBox::Table(t) if t.floats.is_some() => None,
            BlockBox::Para(p) => Some((!p.keep.page_break_before).then(|| space(prev_after, p.spec.space_before))),
            _ => Some(Some(prev_after)),
        });
        if let BlockBox::Table(t) = &mut blocks[i] {
            let place = |f: TableFloat, space: f64| {
                if fixed(i).is_some_and(|f| f.in_text) {
                    return None;
                }
                let at = y + space;
                if f.on_page {
                    return Some((f, at, fixed(i).and_then(|f| f.y).unwrap_or(at)));
                }
                let top = below(&gaps, (t.x, t.x + t.width), at + f.down.min(f.most - t.height).max(0.0), t.height);
                // Under others that float from the same place, it can be too far down for one page.
                (top + t.height - at <= f.most + 0.01).then_some((f, at, top))
            };
            let placed = t.floats.as_deref().copied().zip(anchor.unwrap_or(Some(prev_after))).and_then(|(f, space)| place(f, space));
            t.anchor = placed.map(|(_, at, _)| at);
            if let Some((f, at, top)) = placed {
                t.y = top;
                // (Past its anchor, so that's on a page even with nothing after it.)
                lowest = lowest.max(at + 0.1);
                if !f.on_page {
                    gaps.push(around(i, t, top));
                    lowest = lowest.max(top + t.height);
                }
                floats.push(i);
                continue;
            }
        }
        let top = match &mut blocks[i] {
            BlockBox::Para(p) if beside => {
                p.y = y + prev_after;
                cap = Some(i);
                continue;
            }
            BlockBox::Para(p) => {
                if p.keep.page_break_before && lowest.max(drawn) > y {
                    (y, prev_after) = (lowest.max(drawn), 0.0);
                }
                y += space(prev_after, p.spec.space_before);
                prev_after = p.spec.space_after;
                wrap(ctx, cache, p, y, &gaps);
                p.y = y;
                y += p.layout.height;
                drawn = drawn.max(push_drawings(p, &mut gaps));
                if lowest.max(drawn) > y && p.layout.lines.last().is_some_and(|l| l.ends == LineEnd::PageBreak) {
                    (y, prev_after) = (lowest.max(drawn), 0.0);
                }
                p.y
            }
            BlockBox::Table(t) => {
                t.y = below(&gaps, (t.x, t.x + t.width), y + prev_after, t.height);
                (y, prev_after) = (t.y + t.height, 0.0);
                t.y
            }
            BlockBox::Preview { y: top, flow, .. } => {
                *top = below(&gaps, (0.0, width), y + prev_after, flow.height);
                (y, prev_after) = (*top + flow.height, 0.0);
                *top
            }
            BlockBox::Empty { y: top, .. } => {
                *top = y;
                continue;
            }
        };
        if let Some(BlockBox::Para(p)) = cap.take().map(|c| &mut blocks[c]) {
            wrap(ctx, cache, p, top, &gaps);
            p.y = top;
            drawn = drawn.max(push_drawings(p, &mut gaps));
            y = y.max(top + p.layout.height);
        }
    }
    ((y + prev_after).max(lowest), floats)
}

/// Puts the drawings anchored in a placed paragraph in the way of the text after it. Answers the
/// lowest any reaches.
fn push_drawings(p: &ParaBox, gaps: &mut Vec<Gap>) -> f64 {
    let from = gaps.len();
    gaps.extend(
        p.spec
            .placed_floats(&p.layout.anchor_lines)
            .map(|f| Gap { x: (f.left, f.right), y: (f.top, f.bottom), table: false, at: None }.down(p.y)),
    );
    gaps[from..].iter().map(|g| g.y.1).fold(0.0, f64::max)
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
        let meets = |g: &&Gap| g.meets((0.0, width), (top, top + p.layout.height)) || breaks && !g.table && g.y.1 > top;
        let now: Vec<Gap> = gaps.iter().filter(meets).map(|g| g.down(-top)).collect();
        if now.len() <= met {
            break;
        }
        p.layout = cache.layout_by_key(ctx, &ParaSpec { around: now.clone(), ..(*p.spec).clone() }, width);
        p.wrapped = true;
        met = now.len();
    }
}
