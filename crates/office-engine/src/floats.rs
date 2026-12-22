//! Tables that float (Word's `w:tblpPr`): each sits where its layer says, takes no room of its own
//! in the flow, and the text beside it goes around it, on whichever side has more room.
//!
//! A flow without any is stacked by [`crate::flow::restack`] alone. One with some goes through
//! [`place`] after, which lays out again only the paragraphs a table is in the way of.

use crate::flow::{BlockBox, Cache, ParaBox};
use crate::para::{Ctx, LineEnd, ParaSpec};
use crate::FxHashMap;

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
}

/// Something in the way of text: left, right, top, bottom, in the flow.
#[derive(Copy, Clone, Debug)]
struct Gap {
    x: (f64, f64),
    y: (f64, f64),
}

impl Gap {
    fn meets(&self, x: (f64, f64), y: (f64, f64)) -> bool {
        self.x.0 < x.1 - 0.01 && self.x.1 > x.0 + 0.01 && self.y.0 < y.1 - 0.01 && self.y.1 > y.0 + 0.01
    }
}

/// Whether [`place`] has work to do: a table floats, or did and text still goes around it.
pub fn any(blocks: &[BlockBox]) -> bool {
    blocks.iter().any(|b| match b {
        BlockBox::Table(t) => t.float.is_some(),
        BlockBox::Para(p) => p.wrapped,
        _ => false,
    })
}

/// Places the blocks as [`crate::flow::restack`] does, with the text going around the tables that
/// float. `fixed` has the places of those placed on their page, by index. Answers the flow's
/// height and which blocks float.
pub fn place(
    ctx: &mut Ctx,
    cache: &mut Cache,
    blocks: &mut [BlockBox],
    width: f64,
    larger_spacing: bool,
    fixed: &FxHashMap<usize, Fixed>,
) -> (f64, Vec<usize>) {
    let around = |i: usize, t: &crate::flow::TableBox, y: f64| {
        let page = fixed.get(&i).map_or((f64::MIN, f64::MAX), |f| f.page);
        let [above, right, below, left] = t.float.map_or([0.0; 4], |(f, _)| f.gaps);
        Gap { x: (t.x - left, t.x + t.width + right), y: ((y - above).max(page.0), (y + t.height + below).min(page.1)) }
    };
    let mut gaps: Vec<Gap> = Vec::new();
    for (i, b) in blocks.iter().enumerate() {
        if let (BlockBox::Table(t), Some(y)) = (b, fixed.get(&i).and_then(|f| f.y)) {
            if t.float.is_some() {
                gaps.push(around(i, t, y));
            }
        }
    }
    let mut floats = Vec::new();
    let (mut y, mut prev_after) = (0.0f64, 0.0f64);
    // The lowest any table reaches. A page that ends early is as long as the tables on it.
    let mut lowest = 0.0f64;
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
        let next_before = blocks[i + 1..].iter().find_map(|b| match b {
            BlockBox::Table(t) if t.float.is_some() => None,
            BlockBox::Para(p) if p.spec.floats => None,
            BlockBox::Para(p) => Some(space(prev_after, p.spec.space_before)),
            _ => Some(prev_after),
        });
        let top = match &mut blocks[i] {
            BlockBox::Table(t) if t.float.is_some() => {
                let at = y + next_before.unwrap_or(prev_after);
                t.y = match fixed.get(&i).and_then(|f| f.y) {
                    Some(y) => y,
                    None => {
                        let down = t.float.map_or(0.0, |(f, _)| f.down.min(f.most - t.height).max(0.0));
                        let y = below(&gaps, (t.x, t.x + t.width), at + down, t.height);
                        gaps.push(around(i, t, y));
                        y
                    }
                };
                if let Some((_, anchor)) = &mut t.float {
                    *anchor = at;
                }
                // (Past its anchor, so that's on a page even with nothing after it.)
                lowest = lowest.max(at + 0.1);
                if !t.float.is_some_and(|(f, _)| f.on_page) {
                    lowest = lowest.max(t.y + t.height);
                }
                floats.push(i);
                continue;
            }
            BlockBox::Para(p) if p.spec.floats && next_before.is_some() => {
                p.y = y + prev_after;
                cap = Some(i);
                continue;
            }
            BlockBox::Para(p) => {
                if p.keep.page_break_before && lowest > y {
                    (y, prev_after) = (lowest, 0.0);
                }
                y += space(prev_after, p.spec.space_before);
                prev_after = p.spec.space_after;
                wrap(ctx, cache, p, y, &gaps);
                p.y = y;
                y += p.layout.height;
                if lowest > y && p.layout.lines.last().is_some_and(|l| l.ends == LineEnd::PageBreak) {
                    (y, prev_after) = (lowest, 0.0);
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
            y = y.max(top + p.layout.height);
        }
    }
    ((y + prev_after).max(lowest), floats)
}

/// Lays the paragraph out around what's in its way with its first line at `top`, or as it is when
/// nothing is.
fn wrap(ctx: &mut Ctx, cache: &mut Cache, p: &mut ParaBox, top: f64, gaps: &[Gap]) {
    let width = p.layout.width;
    if p.wrapped {
        p.layout = cache.layout(ctx, &p.spec, width);
        p.wrapped = false;
    }
    let mut met: Vec<[f64; 4]> = Vec::new();
    // Going around one makes it longer, so it can meet the next.
    for _ in 0..8 {
        let now: Vec<[f64; 4]> = gaps
            .iter()
            .filter(|g| g.meets((0.0, width), (top, top + p.layout.height)))
            .map(|g| [g.x.0, g.x.1, g.y.0 - top, g.y.1 - top])
            .collect();
        if now.len() <= met.len() {
            break;
        }
        p.layout = cache.layout_by_key(ctx, &ParaSpec { around: now.clone(), ..(*p.spec).clone() }, width);
        p.wrapped = true;
        met = now;
    }
}
