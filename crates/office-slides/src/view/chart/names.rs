//! The names along a chart's category axis. A name is never left out for being long: it wraps, a
//! row of them that still doesn't fit tilts, and only what's left over is shortened.
use super::*;
use office_engine::para::Align;
use text::{block, Block};

/// Names are measured one by one, so a long axis is judged by this many of them.
const SAMPLE: usize = 64;
/// How much of the chart the names may take, when the plot has no place of its own.
pub(super) const SHARE: f64 = 0.4;

pub(super) struct Names {
    /// Each name drawn: its category and its text, laid out.
    blocks: Vec<(usize, Block)>,
    /// Clockwise, in degrees.
    turn: f64,
    /// The room they take beside the plot, with their groups.
    pub room: f64,
    /// The groups the categories are in past their names, the narrowest first.
    groups: Vec<Level>,
}

/// Groups side by side: the first and last category of each, and its name.
struct Level {
    spans: Vec<(usize, usize, Option<Block>)>,
    room: f64,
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
    /// Names beside horizontal bars, `row` pixels apart, in at most `most` pixels.
    pub fn beside(ctx: &mut Ctx, style: StyleId, n: usize, name: impl Fn(usize) -> String, skip: usize, row: f64, most: f64) -> Names {
        let px = ctx.styles.get(style).full_px;
        let step = skip.max((px * 1.15 / row).ceil() as usize).max(1);
        let blocks: Vec<_> = (0..n).step_by(step).filter_map(|j| Some((j, fit(ctx, style, &name(j), most, row * step as f64)?))).collect();
        let room = blocks.iter().map(|(_, b)| b.w).fold(0., f64::max) + px * 0.5;
        Names { blocks, turn: 0., room, groups: Vec::new() }
    }

    /// Names under (or over) a plot, `slot` pixels apart, in at most `most` pixels.
    pub fn along(
        ctx: &mut Ctx,
        style: StyleId,
        axis: Option<&Element>,
        n: usize,
        name: impl Fn(usize) -> String,
        slot: f64,
        most: f64,
    ) -> Names {
        let px = ctx.styles.get(style).full_px;
        let gap = px * 0.35;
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
            return Names { blocks, turn, room, groups: Vec::new() };
        }
        step = step.max((px * 1.15 / sin.max(0.2) / slot).ceil() as usize);
        let blocks: Vec<_> =
            (0..n).step_by(step).filter_map(|j| Some((j, fit(ctx, style, &name(j), (most / sin.max(0.05)).min(most * 5.), 0.)?))).collect();
        let room = blocks.iter().map(|(_, b)| b.w * sin + b.h * cos).fold(px, f64::max) + gap;
        Names { blocks, turn, room, groups: Vec::new() }
    }

    /// Puts the groups of `n` categories past their names, the widest of `groups` last. Categories are `slot` pixels
    /// apart.
    pub fn grouped(mut self, ctx: &mut Ctx, style: StyleId, groups: &[Vec<String>], n: usize, slot: f64) -> Names {
        let px = ctx.styles.get(style).full_px;
        for level in groups.iter().rev() {
            let starts: Vec<usize> = (0..n).filter(|i| *i == 0 || level.get(*i).is_some_and(|t| !t.is_empty())).collect();
            let ends = starts.iter().skip(1).copied().chain([n]);
            let spans: Vec<_> = starts
                .iter()
                .zip(ends)
                .map(|(from, end)| {
                    let width = (end - from) as f64 * slot - px * 0.3;
                    (*from, end - 1, level.get(*from).filter(|t| !t.is_empty()).and_then(|t| fit(ctx, style, t, width.max(px), px * 2.6)))
                })
                .collect();
            let room = spans.iter().filter_map(|s| s.2.as_ref()).map(|b| b.h).fold(px, f64::max) + px * 0.35;
            self.room += room;
            self.groups.push(Level { spans, room });
        }
        self
    }

    /// Draws the groups of the names, and what's between them with `rule`. It's all as for [`Names::draw`].
    pub fn draw_groups(
        &self,
        ctx: &mut Ctx,
        (side, edge, after): (bool, f64, bool),
        at: impl Fn(usize) -> Option<f64>,
        rule: &Rule,
        out: &mut Vec<Item>,
    ) {
        let way = if after { 1. } else { -1. };
        let mut from = self.own_room();
        let point = |along: f64, away: f64| if side { (edge + away * way, along) } else { (along, edge + away * way) };
        for level in &self.groups {
            let last = level.spans.last().map_or(0, |s| s.1);
            let half = at(0).zip(at(last)).filter(|_| last > 0).map_or(0., |(a, z)| (z - a) / last as f64 / 2.);
            for (first, end, name) in &level.spans {
                let Some((a, z)) = at(*first).zip(at(*end)) else { continue };
                for line in std::iter::once(a - half).chain((*end == last).then_some(z + half)) {
                    rule.draw(out, point(line, 0.), point(line, from + level.room));
                }
                let Some(b) = name else { continue };
                let (x, y) = point((a + z) / 2., from + level.room / 2.);
                if side {
                    let mut items = Vec::new();
                    b.draw(ctx, -(b.width - b.w) / 2., 0., &mut items);
                    let (x, y, w, h) = (r(x - b.w / 2.), r(y - b.h / 2.), r(b.w), r(b.h));
                    out.push(Item::Group { x, y, w, h, rot: 270., fh: false, fv: false, clip: false, id: None, items });
                } else {
                    b.draw(ctx, x - b.width / 2., y - b.h / 2., out);
                }
            }
            from += level.room;
        }
    }

    /// The room without the groups.
    fn own_room(&self) -> f64 {
        self.room - self.groups.iter().map(|g| g.room).sum::<f64>()
    }

    /// Draws the names next to the plot's edge. `at` is each category's place on the slide along
    /// the axis, and `edge` the plot's edge; `after` puts them past it (below, or to the right).
    pub fn draw(&self, ctx: &mut Ctx, side: bool, edge: f64, after: bool, at: impl Fn(usize) -> Option<f64>, out: &mut Vec<Item>) {
        for (j, b) in &self.blocks {
            let Some(at) = at(*j) else { continue };
            let gap = self.own_room() - self.blocks.iter().map(|(_, b)| if side { b.w } else { b.h }).fold(0., f64::max);
            if side {
                let gap = gap.max(0.);
                let left = if after { edge + gap } else { edge - gap - b.w };
                b.draw(ctx, left - (b.width - b.w) / 2., at - b.h / 2., out);
            } else if self.turn == 0. {
                let y = if after { edge + self.own_room() - self.tallest() } else { edge - self.own_room() + self.tallest() - b.h };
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
