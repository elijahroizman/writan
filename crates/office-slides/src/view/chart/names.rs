//! The names along a chart's category axis. A name is never left out for being long: it wraps, a
//! row of them that still doesn't fit tilts, and only what's left over is shortened.
use super::*;
use office_engine::para::Align;
use text::{block, Block};

/// Names are measured one by one, so a long axis is judged by this many of them.
const SAMPLE: usize = 64;
/// How much of the chart the names may take.
const SHARE: f64 = 0.4;

pub(super) struct Names {
    /// Each name drawn: its category and its text, laid out.
    blocks: Vec<(usize, Block)>,
    /// Clockwise, in degrees.
    turn: f64,
    /// The room they take beside the plot.
    pub room: f64,
}

/// The text's own turn, if the file sets one. PowerPoint writes -1000 degrees for "automatic".
pub(super) fn turn_of(part: Option<&Element>) -> Option<f64> {
    let body = part?.child(ns::C, "txPr")?.child(ns::A, "bodyPr")?;
    match body.attr("vert") {
        Some("vert270") => return Some(-90.),
        Some("vert") => return Some(90.),
        _ => {}
    }
    body.attr("rot")?.parse::<f64>().ok().map(|v| v / 60_000.).filter(|v| v.abs() <= 90.)
}

/// `text` in at most `width` by `height`, shortened with an ellipsis if it needs more.
fn fit(ctx: &mut Ctx, style: StyleId, text: &str, width: f64, height: f64) -> Option<Block> {
    // More than any axis has room for.
    let text: String = text.trim().chars().take(300).collect();
    let whole = block(ctx, &[(text, style)], Align::Center, width)?;
    let row = whole.h / whole.lines() as f64;
    let rows = ((height / row) as usize).max(1);
    if whole.lines() <= rows {
        return Some(whole);
    }
    let kept: Vec<char> = whole.text_through(rows).trim_end().chars().collect();
    let (mut fits, mut low, mut high) = (None, 0, kept.len());
    while low < high {
        let mid = (low + high) / 2;
        let start: String = kept[..mid].iter().collect();
        match block(ctx, &[(format!("{}…", start.trim_end()), style)], Align::Center, width).filter(|b| b.lines() <= rows) {
            Some(cut) => {
                fits = Some(cut);
                low = mid + 1;
            }
            None => high = mid,
        }
    }
    fits
}

impl Names {
    /// Names beside horizontal bars, `row` pixels apart, in at most a share of `width`.
    pub fn beside(ctx: &mut Ctx, style: StyleId, n: usize, name: impl Fn(usize) -> String, skip: usize, row: f64, width: f64) -> Names {
        let px = ctx.styles.get(style).full_px;
        let step = skip.max((px * 1.15 / row).ceil() as usize).max(1);
        let blocks: Vec<_> =
            (0..n).step_by(step).filter_map(|j| Some((j, fit(ctx, style, &name(j), width * SHARE, row * step as f64)?))).collect();
        let room = blocks.iter().map(|(_, b)| b.w).fold(0., f64::max) + px * 0.5;
        Names { blocks, turn: 0., room }
    }

    /// Names under (or over) a plot, `slot` pixels apart, in at most a share of `height`.
    pub fn along(
        ctx: &mut Ctx,
        style: StyleId,
        axis: Option<&Element>,
        n: usize,
        name: impl Fn(usize) -> String,
        slot: f64,
        height: f64,
    ) -> Names {
        let px = ctx.styles.get(style).full_px;
        let gap = px * 0.35;
        let most = height * SHARE;
        let skip = axis.and_then(|a| number(a, "tickLblSkip")).filter(|v| *v >= 1.).map(|v| v as usize);
        let sample: Vec<String> = (0..n).step_by((n / SAMPLE).max(1) * skip.unwrap_or(1)).map(&name).collect();
        let own = turn_of(axis);
        // Numbers and dates skip some; names tilt to all fit.
        let countable = sample.iter().all(|s| !s.chars().any(char::is_alphabetic));
        let widest = |ctx: &mut Ctx, whole: bool| {
            let font = ctx.styles.font(style);
            let pieces = sample.iter().flat_map(|s| s.split(move |c: char| !whole && c.is_whitespace()));
            pieces.map(|t| ctx.measure.width(ctx.host, font, t)).fold(0., f64::max)
        };
        let mut step = skip.unwrap_or(1);
        let mut turn = own.unwrap_or(0.);
        if own.is_none() {
            if countable {
                if skip.is_none() {
                    step = ((widest(ctx, true) + gap) / slot).ceil().max(1.) as usize;
                }
            } else {
                let room = slot * step as f64 - 2.;
                let wraps = room >= px && {
                    let long = widest(ctx, false) > room;
                    // Text without spaces, such as Japanese, breaks anywhere.
                    let breaks = |s: &String| s.chars().any(|c| c as u32 >= 0x2E80);
                    (!long || sample.iter().all(breaks) && room >= px * 3.)
                        && sample.iter().all(|s| {
                            s.trim().is_empty() || block(ctx, &[(s.clone(), style)], Align::Center, room).is_some_and(|b| b.h <= most)
                        })
                };
                if !wraps {
                    turn = -45.;
                }
            }
        }
        let radians = turn.to_radians();
        let (sin, cos) = (radians.sin().abs(), radians.cos());
        if turn == 0. {
            if skip.is_none() && slot * (step as f64) < px {
                step = (px * 2. / slot).ceil() as usize;
            }
            let room = slot * step as f64 - 2.;
            let blocks: Vec<_> = (0..n).step_by(step).filter_map(|j| Some((j, fit(ctx, style, &name(j), room, most)?))).collect();
            let room = blocks.iter().map(|(_, b)| b.h).fold(px, f64::max) + gap;
            return Names { blocks, turn, room };
        }
        step = step.max((px * 1.15 / sin.max(0.2) / slot).ceil() as usize);
        let blocks: Vec<_> = (0..n)
            .step_by(step)
            .filter_map(|j| Some((j, fit(ctx, style, &name(j), (most / sin.max(0.05)).min(height * 2.), 0.)?)))
            .collect();
        let room = blocks.iter().map(|(_, b)| b.w * sin + b.h * cos).fold(px, f64::max) + gap;
        Names { blocks, turn, room }
    }

    /// Draws the names next to the plot's edge. `at` is each category's place on the slide along
    /// the axis, and `edge` the plot's edge; `after` puts them past it (below, or to the right).
    pub fn draw(&self, ctx: &mut Ctx, side: bool, edge: f64, after: bool, at: impl Fn(usize) -> Option<f64>, out: &mut Vec<Item>) {
        for (j, b) in &self.blocks {
            let Some(at) = at(*j) else { continue };
            let gap = self.room - self.blocks.iter().map(|(_, b)| if side { b.w } else { b.h }).fold(0., f64::max);
            if side {
                let gap = gap.max(0.);
                let left = if after { edge + gap } else { edge - gap - b.w };
                b.draw(ctx, left - (b.width - b.w) / 2., at - b.h / 2., out);
            } else if self.turn == 0. {
                let y = if after { edge + self.room - self.tallest() } else { edge - self.room + self.tallest() - b.h };
                b.draw(ctx, at - b.width / 2., y, out);
            } else {
                // The end nearer the plot sits at the category: the last letter when the text climbs.
                let angle = self.turn.to_radians();
                let (dx, dy) = (b.w / 2. * angle.cos(), b.w / 2. * angle.sin().abs() + b.h / 2. * angle.cos() + b.h * 0.2);
                let cx = if (self.turn < 0.) == after { at - dx } else { at + dx };
                let cy = if after { edge + dy } else { edge - dy };
                let mut items = Vec::new();
                b.draw(ctx, -(b.width - b.w) / 2., 0., &mut items);
                out.push(Item::Group {
                    x: r(cx - b.w / 2.),
                    y: r(cy - b.h / 2.),
                    w: r(b.w),
                    h: r(b.h),
                    rot: r((self.turn + 360.) % 360.),
                    fh: false,
                    fv: false,
                    clip: false,
                    id: None,
                    items,
                });
            }
        }
    }

    fn tallest(&self) -> f64 {
        self.blocks.iter().map(|(_, b)| b.h).fold(0., f64::max)
    }
}
