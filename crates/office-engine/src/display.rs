//! The display list: what the app paints. Pages, slides and grids are lists of items in pixels,
//! text referring to a [`crate::style::PaintStyle`] by number, pictures to a media id. The app
//! turns them into DOM, so text stays real text (selectable by assistive tech, crisp at any
//! zoom), and the engine never touches the DOM.

use std::collections::HashMap;

use office_core::model::{Block, Image, Inline};
use office_core::sort::sort_by;
use serde::Serialize;

use crate::borders::{self, Out};
use crate::flow::{BlockBox, BorderLine, CellBox, FlowLayout, ParaBox, TableBox};
use crate::para::{self, Ctx, FragKind, LineEnd, StyleId};
use crate::text::SOFT_HYPHEN;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "t", rename_all = "camelCase")]
pub enum Item {
    /// Text on a baseline at (`x`, `y`), `w` wide, in style `s`. `ws` is extra space after each
    /// space character (justified text).
    Text {
        x: f64,
        y: f64,
        w: f64,
        s: u32,
        text: String,
        #[serde(skip_serializing_if = "is_zero")]
        ws: f64,
        /// A hyperlink's address, for ⌘-click.
        #[serde(skip_serializing_if = "Option::is_none")]
        link: Option<String>,
        /// Right-to-left text: the host draws it with that base direction. The engine has
        /// already split and ordered mixed text, so each piece runs one way.
        #[serde(skip_serializing_if = "is_false")]
        rtl: bool,
    },
    Rect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        #[serde(skip_serializing_if = "Option::is_none")]
        fill: Option<String>,
    },
    Line {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        color: String,
        w: f64,
        #[serde(skip_serializing_if = "is_solid")]
        dash: &'static str,
    },
    /// A picture: `crop` is the share cut off each side (left, top, right, bottom), 0 to 1.
    Image {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        media: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        crop: Option<[f64; 4]>,
        /// Which object this is, for selecting it: the paragraph path and offset in Word, the
        /// frame id on a slide.
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    /// An SVG path at (`x`, `y`).
    Path {
        x: f64,
        y: f64,
        d: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        fill: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        stroke: Option<String>,
        #[serde(skip_serializing_if = "is_zero")]
        sw: f64,
        #[serde(skip_serializing_if = "is_solid")]
        dash: &'static str,
        /// Drawn as text (an equation's glyphs): on a dark page its fill turns light as text does,
        /// rather than dark as a shape's fill does.
        #[serde(skip_serializing_if = "is_false")]
        ink: bool,
    },
    /// Items placed, rotated and flipped together: a shape and its text, a group.
    Group {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        #[serde(skip_serializing_if = "is_zero")]
        rot: f64,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        fh: bool,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        fv: bool,
        /// Clip children to the box (text that overflows a table cell).
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        clip: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        items: Vec<Item>,
    },
    /// A picture `tw` by `th` big, repeated over a box, with one at (`tx`, `ty`) from its corner.
    Tile {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        media: String,
        #[serde(skip_serializing_if = "is_zero")]
        tx: f64,
        #[serde(skip_serializing_if = "is_zero")]
        ty: f64,
        tw: f64,
        th: f64,
    },
    /// Items drawn through something. The app gets it as a group with more to it, so whatever only
    /// looks for what's in groups finds what's in it too.
    #[serde(rename = "group")]
    Layer(Box<Layer>),
}

/// Items at (`x`, `y`) that show only in part.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Layer {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// They show only inside this outline, in the layer's own coordinates.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// They show only on a line this wide along `path` instead, which has to stay within the layer.
    #[serde(skip_serializing_if = "is_zero")]
    pub sw: f64,
    #[serde(skip_serializing_if = "is_solid")]
    pub dash: &'static str,
    /// They show inside `path` over and over instead, in squares this big.
    #[serde(skip_serializing_if = "is_zero")]
    pub tile: f64,
    /// It's (part of) a line, not a shape's fill: a dark page turns it light as it does other lines.
    #[serde(skip_serializing_if = "is_false")]
    pub line: bool,
    /// How solid they are together, from 0 to 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alpha: Option<f64>,
    /// They're drawn in this color, whatever theirs are: a shadow or a glow.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tint: Option<String>,
    /// They're blurred, by this standard deviation.
    #[serde(skip_serializing_if = "is_zero")]
    pub blur: f64,
    /// Together they fill a box this far in from the layer's edges, with corners rounded this much
    /// across and down. Chromium draws a box's own shadow with much less memory than one of an outline.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub round: Option<[f64; 3]>,
    /// Text in them is filled with this CSS gradient, which covers the layer. The line it's worked out for
    /// is this far in from the layer's edges, as letters can reach past their line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ink: Option<(String, f64)>,
    /// Text in them is filled with a pattern instead: this color, and `path` over it in `ink`'s, over and
    /// over in squares as big as `tile`. The first starts where `ink`'s line does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub behind: Option<String>,
    /// The edges of `path` fade out over this far inside it.
    #[serde(skip_serializing_if = "is_zero")]
    pub soft: f64,
    /// They fade in one direction (as a CSS gradient's angle): how far across and how solid that
    /// starts, and ends, from 0 to 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fade: Option<[f64; 5]>,
    /// They're laid over the page by this matrix, about the layer's top left corner.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub m: Option<[f64; 6]>,
    pub items: Vec<Item>,
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

fn is_solid(d: &&str) -> bool {
    d.is_empty() || *d == "solid"
}

/// Rounds to hundredths of a pixel: plenty for painting, and it keeps the JSON short.
pub fn r(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// Draws what a layer owns inside text: pictures and other objects in paragraphs.
pub trait Objects {
    /// Draws the object at inline `inline` of the paragraph at `para` into `out`, in the box
    /// `rect` (x, y, width, height).
    fn object(&mut self, ctx: &mut Ctx, para: &crate::pos::Path, inline: u32, rect: Rect, out: &mut Vec<Item>);

    /// Draws a table cell's fill over `rect`, when it isn't one CSS value.
    fn cell(&mut self, _cell: &CellBox, _rect: Rect, _out: &mut Vec<Item>) {}

    /// Draws an image in preserved markup, without an editable object id.
    fn preview_image(&mut self, _image: &Image, _rect: Rect, _out: &mut Vec<Item>) {}

    /// Draws an object kept as raw markup (a SmartArt diagram) in preserved markup.
    fn preview_raw(&mut self, _ctx: &mut Ctx, _xml: &office_core::xml::Element, _rect: Rect, _out: &mut Vec<Item>) {}
}

/// A link's address for the text at an offset of a paragraph, if it's linked.
pub type Links<'a> = &'a dyn Fn(&crate::pos::Path, u32) -> Option<String>;

/// Where painting goes: the items drawn, and the layer's help with objects and links.
pub struct Sink<'a> {
    pub objects: &'a mut dyn Objects,
    pub links: Links<'a>,
    pub out: &'a mut Vec<Item>,
}

/// No objects to draw.
pub struct NoObjects;

impl Objects for NoObjects {
    fn object(&mut self, _: &mut Ctx, _: &crate::pos::Path, _: u32, _: Rect, _: &mut Vec<Item>) {}
}

struct PreviewObjects<'a> {
    blocks: &'a [Block],
    objects: &'a mut dyn Objects,
}

impl Objects for PreviewObjects<'_> {
    fn object(&mut self, ctx: &mut Ctx, para: &crate::pos::Path, inline: u32, rect: Rect, out: &mut Vec<Item>) {
        match crate::pos::para(self.blocks, para).and_then(|p| p.content.get(inline as usize)) {
            Some(Inline::Image(img)) => self.objects.preview_image(img, rect, out),
            Some(Inline::Raw { xml }) => self.objects.preview_raw(ctx, xml, rect, out),
            _ => {}
        }
    }
}

/// Paints a flow with its top left at (`x`, `y`), drawing only what's within `rows` (from the
/// flow's top), so a page can paint its share of a flow cut across pages.
pub fn paint_flow(ctx: &mut Ctx, flow: &FlowLayout, x: f64, y: f64, rows: (f64, f64), sink: &mut Sink) {
    let start = if rows.0 > f64::MIN / 2.0 { flow.blocks.partition_point(|b| b.bottom_y() <= rows.0 - 0.01) } else { 0 };
    // The box a paragraph is in goes on through the space after it.
    if let Some(BlockBox::Para(p)) = start.checked_sub(1).map(|i| &flow.blocks[i]) {
        paint_frame(p, flow.blocks.get(start), x, y, rows, sink.out);
    }
    // All the boxes and highlights first: where lines are close, one mustn't cover the text above it.
    for (i, b) in flow.blocks.iter().enumerate().skip(start) {
        if rows.1 < f64::MAX / 2.0 && b.top_y() >= rows.1 + 0.01 {
            break;
        }
        if let BlockBox::Para(p) = b {
            paint_frame(p, flow.blocks.get(i + 1), x, y, rows, sink.out);
            paint_highlights(ctx, p, x, y, rows, sink.out);
        }
    }
    // Over the shading of the text that goes around them.
    for &i in &flow.floats {
        let BlockBox::Table(t) = &flow.blocks[i] else { continue };
        if let Some((top, bottom)) = t.piece_in(rows) {
            let header = t.repeats_above(top);
            if header > 0.0 {
                paint_table(ctx, t, x, y + top - header - t.y, (t.y, t.y + header), sink);
            }
            paint_table(ctx, t, x, y, (top, bottom), sink);
        }
    }
    for b in &flow.blocks[start..] {
        if rows.1 < f64::MAX / 2.0 && b.top_y() >= rows.1 + 0.01 {
            break;
        }
        match b {
            BlockBox::Para(p) => paint_lines(ctx, p, x, y, rows, sink),
            BlockBox::Table(t) if t.anchor.is_none() => paint_table(ctx, t, x, y, rows, sink),
            BlockBox::Table(_) => {}
            BlockBox::Preview { path, y: top, flow, blocks, .. } if *top < rows.1 && *top + flow.height > rows.0 => {
                let mut objects = PreviewObjects { blocks, objects: sink.objects };
                // Paths in it start from its own blocks.
                let outer = sink.links;
                let links = |inner: &crate::pos::Path, offset: u32| outer(&crate::pos::Path([&path.0[..], &inner.0[..]].concat()), offset);
                paint_flow(
                    ctx,
                    flow,
                    x,
                    y + top,
                    (rows.0 - top, rows.1 - top),
                    &mut Sink { objects: &mut objects, links: &links, out: sink.out },
                );
            }
            BlockBox::Preview { .. } => {}
            BlockBox::Empty { .. } => {}
        }
    }
}

/// How far outside the indents Word draws a paragraph's shading and side borders (1.44 pt).
const FRAME_OUTSET: f64 = 1.92;

/// Paints a paragraph's shading and borders within `rows`; `next` is the block after it.
fn paint_frame(p: &ParaBox, next: Option<&BlockBox>, x: f64, y: f64, rows: (f64, f64), out: &mut Vec<Item>) {
    let Some(frame) = &p.spec.frame else { return };
    let spec = &p.spec;
    let top = p.y;
    let end = p.y + p.layout.height;
    // Through the space between this paragraph and the next one in the same box.
    let joined = if frame.joins_next { next.map_or(end, BlockBox::top_y).max(end) } else { end };
    let (from, to) = (top.max(rows.0), joined.min(rows.1));
    if to <= from + 0.01 {
        return;
    }
    // The box holds a hanging first line too.
    let start = spec.indent_start.min(spec.indent_start + spec.first_line);
    let (left, right) = if spec.rtl { (spec.indent_end, start) } else { (start, spec.indent_end) };
    let [over, end_side, under, start_side] = &frame.sides;
    let reach = |side: &Option<para::FrameSide>| FRAME_OUTSET + side.as_ref().map_or(0.0, |s| s.space + s.line.width);
    let x0 = x + left - reach(start_side);
    // (Each column it's in has a width of its own.)
    let columns = p.around.as_ref().map_or(&[][..], |a| &a.columns);
    let (width, by) = columns.iter().rev().find(|c| p.y + c.0 <= rows.0.max(p.y) + 0.01).map_or((p.layout.width, 0.0), |c| (c.1, c.3));
    let (x0, x) = (x0 + by, x + by);
    let x1 = x + width - right + reach(end_side);
    if x1 <= x0 {
        return;
    }
    if let Some(fill) = &frame.fill {
        let to = if frame.fills_gap { to } else { end.min(rows.1) };
        if to > from {
            out.push(Item::Rect { x: r(x0), y: r(y + from), w: r(x1 - x0), h: r(to - from), fill: Some(fill.clone()) });
        }
    }
    let beside = [start_side.is_some(), end_side.is_some()];
    let over = over.as_ref().filter(|_| top >= rows.0 - 0.01);
    let under = under.as_ref().filter(|_| end <= rows.1 + 0.01 && end > rows.0);
    let mut line = |b: &BorderLine, x1: f64, y1: f64, x2: f64, y2: f64, side: Out| {
        let corners = if y1 == y2 { beside } else { [over.is_some(), under.is_some()] };
        borders::draw(b, (x1, y1, x2, y2), side, corners, out);
    };
    if let Some(s) = over {
        let at = y + top + s.line.width / 2.0;
        line(&s.line, x0, at, x1, at, Out::Back);
    }
    if let Some(s) = under {
        let at = y + end - s.line.width / 2.0;
        line(&s.line, x0, at, x1, at, Out::On);
    }
    if let Some(b) = &frame.closing {
        if top < rows.0 - 0.01 || (frame.joins_previous && top <= rows.0 + 0.01) {
            line(b, x0, y + rows.0 - b.width / 2.0, x1, y + rows.0 - b.width / 2.0, Out::Back);
        }
        if end > rows.1 + 0.01 || (frame.joins_next && joined >= rows.1 - 0.01) {
            line(b, x0, y + rows.1 + b.width / 2.0, x1, y + rows.1 + b.width / 2.0, Out::On);
        }
    }
    if let Some(s) = start_side {
        let at = x0 + s.line.width / 2.0;
        line(&s.line, at, y + from, at, y + to, Out::Back);
    }
    if let Some(s) = end_side {
        let at = x1 - s.line.width / 2.0;
        line(&s.line, at, y + from, at, y + to, Out::On);
    }
}

/// Paints the boxes around the text on a line that has one. Text next to each other in the same
/// box shares it.
fn paint_text_frames(ctx: &mut Ctx, line: &crate::para::Line, x: f64, baseline: f64, out: &mut Vec<Item>) {
    let framed = |f: &para::Frag| match &f.kind {
        FragKind::Text(s) | FragKind::Tab(s, _) | FragKind::Atomic { style: s, .. } => Some(*s),
        _ => None,
    };
    if !line.frags.iter().any(|f| framed(f).is_some_and(|s| ctx.styles.get(s).frame.is_some())) {
        return;
    }
    let mut frags: Vec<(&para::Frag, para::StyleId)> = line.frags.iter().filter_map(|f| Some((f, framed(f)?))).collect();
    sort_by(&mut frags, |a, b| a.0.x.total_cmp(&b.0.x));
    let mut i = 0;
    while i < frags.len() {
        let Some(border) = ctx.styles.get(frags[i].1).frame.clone() else {
            i += 1;
            continue;
        };
        let (x0, mut x1) = (frags[i].0.x, frags[i].0.x);
        let (mut up, mut down) = (0.0f64, 0.0f64);
        while i < frags.len() && frags[i].0.x <= x1 + 0.5 && ctx.styles.get(frags[i].1).frame.as_ref() == Some(&border) {
            let (m, _) = ctx.metrics(frags[i].1);
            (up, down) = (up.max(m.ascent), down.max(m.descent));
            x1 = frags[i].0.x + frags[i].0.width;
            i += 1;
        }
        let (l, t, rt, b) = (r(x + x0), r(baseline - up), r(x + x1), r(baseline + down));
        for (at, side) in [((l, t, rt, t), Out::Back), ((rt, t, rt, b), Out::On), ((l, b, rt, b), Out::On), ((l, t, l, b), Out::Back)] {
            borders::draw(&border, at, side, [true; 2], out);
        }
    }
}

/// Paints a paragraph's highlights and lines that fall within `rows`.
pub fn paint_para(ctx: &mut Ctx, p: &ParaBox, x: f64, y: f64, rows: (f64, f64), sink: &mut Sink) {
    paint_highlights(ctx, p, x, y, rows, sink.out);
    paint_lines(ctx, p, x, y, rows, sink);
}

/// The lines of a paragraph that fall within `rows`.
fn lines_in(p: &ParaBox, rows: (f64, f64)) -> impl Iterator<Item = &crate::para::Line> {
    let start = if p.layout.lines.len() > 8 && rows.0 > f64::MIN / 2.0 {
        p.layout.lines.partition_point(|line| p.y + line.top + line.height <= rows.0 + 0.01)
    } else {
        0
    };
    p.layout.lines[start..]
        .iter()
        .take_while(move |line| p.y + line.top < rows.1 - 0.01)
        .filter(move |line| p.y + line.top + line.height > rows.0 + 0.01)
}

fn paint_lines(ctx: &mut Ctx, p: &ParaBox, x: f64, y: f64, rows: (f64, f64), sink: &mut Sink) {
    for line in lines_in(p, rows) {
        paint_line(ctx, p, line, x, y + p.y + line.top, sink);
    }
}

/// Paints the color behind a paragraph's highlighted text.
fn paint_highlights(ctx: &mut Ctx, p: &ParaBox, x: f64, y: f64, rows: (f64, f64), out: &mut Vec<Item>) {
    let label = p.spec.label.iter().map(|l| l.style);
    let highlighted = |s: StyleId| ctx.styles.get(s).highlight.is_some();
    if !p.spec.items.iter().filter_map(|i| i.kind.style()).chain(label).any(highlighted) {
        return;
    }
    for line in lines_in(p, rows) {
        let baseline = y + p.y + line.top + line.baseline;
        // Where the last one ended, to carry on with the same color.
        let mut last: Option<(f64, usize)> = None;
        for f in &line.frags {
            let (FragKind::Text(s) | FragKind::Tab(s, _) | FragKind::Atomic { style: s, .. } | FragKind::Label { style: s, .. }) = &f.kind
            else {
                continue;
            };
            let style = ctx.styles.get(*s);
            let Some(color) = style.highlight else { continue };
            let baseline = baseline - style.baseline_shift();
            let m = ctx.measure.metrics(ctx.host, ctx.styles.font(*s));
            let (left, fill) = (x + f.x, Some(color.css()));
            let (top, height) = (r(baseline - m.ascent), r(m.ascent + m.descent));
            if let Some((end, at)) = last {
                if let Item::Rect { y: t, h, w, x: from, fill: was } = &mut out[at] {
                    if (end - left).abs() < 0.1 && *t == top && *h == height && *was == fill {
                        *w = r(left + f.width - *from);
                        last = Some((left + f.width, at));
                        continue;
                    }
                }
            }
            last = Some((left + f.width, out.len()));
            out.push(Item::Rect { x: r(left), y: top, w: r(f.width), h: height, fill });
        }
    }
}

/// Paints one line with its top at `top`.
pub fn paint_line(ctx: &mut Ctx, p: &ParaBox, line: &crate::para::Line, x: f64, top: f64, sink: &mut Sink) {
    let Sink { objects, links, out } = sink;
    let baseline = top + line.baseline;
    for f in &line.frags {
        match &f.kind {
            FragKind::Text(s) => {
                let mut text = &p.spec.text[f.start as usize..f.end as usize];
                // A line ending in a break keeps the break out of its text.
                if line.ends != LineEnd::Wrap && f.end == line.end {
                    text = text.trim_end_matches(['\n', crate::text::PAGE_BREAK, crate::text::COLUMN_BREAK]);
                }
                if text.is_empty() {
                    continue;
                }
                let style = ctx.styles.get(*s);
                let mut shown = style.transform(text).into_owned();
                // A soft hyphen shows only where a word is broken at it.
                let broken = line.ends == LineEnd::Wrap && f.end == line.end && text.ends_with(SOFT_HYPHEN);
                shown.retain(|c| c != SOFT_HYPHEN);
                let link = if style.link { links(&p.path, f.start) } else { None };
                let over = style.stroked();
                let drawn = |s: StyleId, text: String, link| {
                    let (x, y, w) = (r(x + f.x), r(baseline), r(f.width));
                    Item::Text { x, y, w, s: s.0, text, ws: r(f.space), link, rtl: f.rtl }
                };
                let line = over.map(|style| (ctx.styles.add(ctx.measure, style), shown.clone()));
                out.push(drawn(*s, shown, link));
                // The line around letters that have one in another color.
                out.extend(line.map(|(s, text)| drawn(s, text, None)));
                if broken {
                    let w = ctx.width(*s, "-");
                    let left = if f.rtl { x + f.x - w } else { x + f.x + f.width };
                    out.push(Item::Text { x: r(left), y: r(baseline), w: r(w), s: s.0, text: "-".into(), ws: 0.0, link: None, rtl: false });
                }
            }
            FragKind::Label { style, picture: Some(media), .. } => {
                let h = ctx.styles.get(*style).font.px();
                out.push(Item::Image {
                    x: r(x + f.x),
                    y: r(baseline - h),
                    w: r(f.width),
                    h: r(h),
                    media: media.clone(),
                    crop: None,
                    id: None,
                });
            }
            FragKind::Label { text, style, .. } => {
                out.push(Item::Text {
                    x: r(x + f.x),
                    y: r(baseline),
                    w: r(f.width),
                    s: style.0,
                    text: text.clone(),
                    ws: 0.0,
                    link: None,
                    rtl: f.rtl,
                });
            }
            FragKind::Atomic { text, style, inline } => {
                // A phonetic guide goes over the piece that holds the text, when it wraps.
                let ruby = p.spec.rubies.iter().find(|ruby| ruby.inline == *inline).filter(|_| f.end > f.start);
                let link = if ctx.styles.get(*style).link { links(&p.path, f.end) } else { None };
                let mut add = |s: StyleId, text: &str, at: f64, y: f64, w: f64, link: Option<String>, rtl: bool| {
                    out.push(Item::Text { x: r(x + f.x + at), y: r(y), w: r(w), s: s.0, text: text.to_string(), ws: 0.0, link, rtl });
                };
                let rtl = f.rtl && !text.is_ascii();
                let Some(ruby) = ruby else {
                    add(*style, text, 0.0, baseline, f.width, link, rtl);
                    continue;
                };
                for (s, text, y) in [(*style, text, baseline), (ruby.style, &ruby.text, baseline - ruby.raise)] {
                    let w = ctx.width(s, text);
                    let pieces = ruby.align.place(text, w, f.width);
                    let each = w / pieces.len() as f64;
                    let link = link.as_ref().filter(|_| s == *style);
                    pieces.into_iter().for_each(|(at, text)| add(s, text, at, y, each, link.cloned(), rtl && s == *style));
                }
            }
            FragKind::Object { inline, height, depth } => {
                objects.object(ctx, &p.path, *inline, (r(x + f.x), r(baseline - height), r(f.width), r(height + depth)), out)
            }
            FragKind::Tab(s, leader) => {
                // On one grid, so the dots of one line are under those of the line before.
                let step = leader.map_or(0.0, |c| ctx.width(*s, c.encode_utf8(&mut [0; 4])));
                if step > 0.5 {
                    let from = (f.x / step).ceil() * step;
                    let n = ((f.x + f.width - from) / step + 0.01).floor();
                    if n >= 1.0 {
                        out.push(Item::Text {
                            x: r(x + from),
                            y: r(baseline),
                            w: r(n * step),
                            s: s.0,
                            text: leader.map(String::from).unwrap_or_default().repeat(n as usize),
                            ws: 0.0,
                            link: None,
                            rtl: false,
                        });
                    }
                }
                // Underlined tabs show their line.
                let style = ctx.styles.get(*s);
                if style.underline.is_some() {
                    out.push(Item::Text {
                        x: r(x + f.x),
                        y: r(baseline),
                        w: r(f.width),
                        s: s.0,
                        text: "\u{a0}".repeat(((f.width / 4.0).ceil() as usize).max(1)),
                        ws: 0.0,
                        link: None,
                        rtl: false,
                    });
                }
            }
        }
    }
    paint_text_frames(ctx, line, x, baseline, out);
}

/// A group of `items` at (`x`, `y`), `w` by `h`, turned `rot` degrees and cut to its box if `clip`.
pub fn group(x: f64, y: f64, w: f64, h: f64, rot: f64, clip: bool, items: Vec<Item>) -> Item {
    Item::Group { x: r(x), y: r(y), w: r(w), h: r(h), rot, fh: false, fv: false, clip, id: None, items }
}

/// The text of each text item in `items`, in order, groups included.
pub fn texts(items: &[Item]) -> Vec<String> {
    let mut out = Vec::new();
    for i in items {
        match i {
            Item::Text { text, .. } => out.push(text.clone()),
            Item::Group { items, .. } => out.extend(texts(items)),
            _ => {}
        }
    }
    out
}

/// Paints a table's cells, fills and borders within `rows`.
pub fn paint_table(ctx: &mut Ctx, t: &TableBox, x: f64, y: f64, rows: (f64, f64), sink: &mut Sink) {
    let tx = x + t.x;
    let ty = y + t.y;
    // Each border, from where to where, and which side of its cell it is.
    let mut lines: Vec<(&BorderLine, borders::Ends, Out)> = Vec::new();
    t.for_each_cell_in_y_range(rows.0 - t.y, rows.1 - t.y, |cell| {
        let top = t.y + cell.y;
        let bottom = top + cell.height;
        if bottom <= rows.0 + 0.01 || top >= rows.1 - 0.01 {
            return;
        }
        // (Where it is in this column. Its text is moved there already.)
        let (at, width) = cell.across(top.max(rows.0) - t.y);
        let (cx, cy) = (tx + at, ty + cell.y);
        // Only the part of the cell on this page.
        let vis_top = top.max(rows.0) - t.y;
        let vis_bottom = bottom.min(rows.1) - t.y;
        if let Some(fill) = &cell.look.fill {
            sink.out.push(Item::Rect { x: r(cx), y: r(ty + vis_top), w: r(width), h: r(vis_bottom - vis_top), fill: Some(fill.clone()) });
        } else {
            sink.objects.cell(cell, (cx, ty + vis_top, width, vis_bottom - vis_top), sink.out);
        }
        if cell.look.turn != 0 {
            // Drawn unturned in a frame along the cell's height, which turns a quarter about the
            // middle of the cell's room.
            let (along, across) = cell.turned_room();
            let ((fx, fy), _) = cell.turned_frame();
            let mut items = Vec::new();
            let all = (f64::MIN, f64::MAX);
            paint_flow(
                ctx,
                &cell.content,
                0.0,
                cell.content_y,
                all,
                &mut Sink { objects: sink.objects, links: sink.links, out: &mut items },
            );
            if cell.look.turn > 0 {
                upright(ctx, &mut items);
            }
            let rot = 90.0 * f64::from(cell.look.turn);
            // One that's cut has all its text on its first page.
            let cut = cell.room.is_some();
            let whole = top >= rows.0 - 0.01 && (cut || bottom <= rows.1 + 0.01);
            if cut && !whole {
                items.clear();
            }
            if whole && cell.content.height <= across + 0.5 {
                sink.out.push(group(tx + fx, ty + fy - cell.content_y, along, across, rot, false, items));
            } else {
                // Only what's in the part of the cell on this page.
                let (x, y) = (cx, ty + vis_top);
                let inner = group(tx + fx - x, ty + fy - cell.content_y - y, along, across, rot, false, items);
                sink.out.push(group(x, y, width, vis_bottom - vis_top, 0.0, true, vec![inner]));
            }
        } else {
            let inner_x = tx + cell.x + cell.look.margins[3];
            let inner_y = cy + cell.content_y;
            let inner_rows = (rows.0 - (t.y + cell.y + cell.content_y), rows.1 - (t.y + cell.y + cell.content_y));
            paint_flow(ctx, &cell.content, inner_x, inner_y, inner_rows, sink);
        }
        let (x0, x1) = (cx, cx + width);
        let (y0, y1) = (ty + vis_top, ty + vis_bottom);
        // Beside each row and column it's over, so cells that meet have the same stretches of line. A border cut by a
        // page break is drawn at the cut too, as Word does.
        let (r0, c0, down, over) = (cell.row as usize, cell.col as usize, cell.row_span.max(1) as usize, cell.col_span.max(1) as usize);
        for (side, line) in cell.look.borders.iter().enumerate() {
            let split = cell.look.splits.iter().find(|s| s.0 == side).map(|s| &s.1);
            let out = if matches!(side, 0 | 3) { Out::Back } else { Out::On };
            for k in 0..if side % 2 == 0 { over } else { down } {
                let Some(b) = split.and_then(|s| s.get(k)).unwrap_or(line) else { continue };
                if side % 2 == 1 {
                    let (from, to) = match t.rows.get(r0 + k).filter(|_| down > 1) {
                        Some(row) => (y0.max(ty + row.y), y1.min(ty + row.y + row.height)),
                        None => (y0, y1),
                    };
                    if to > from {
                        let x = if side == 1 { x1 } else { x0 };
                        lines.push((b, (x, from, x, to), out));
                    }
                } else {
                    // (It can be narrower in another column of the page.)
                    let col = |i: usize| t.cols.get(i).or(t.cols.last()).copied().unwrap_or(0.0);
                    let all = (col(c0 + over) - col(c0)).max(0.01);
                    let grid = |k: usize| if t.rtl { col(c0 + over) - col(c0 + over - k) } else { col(c0 + k) - col(c0) };
                    let y = if side == 0 { y0 } else { y1 };
                    lines.push((b, (x0 + grid(k) * width / all, y, x0 + grid(k + 1) * width / all, y), out));
                }
            }
        }
        // Of a diagonal, the part between the page's cuts.
        for (b, from, to) in [(&cell.look.diagonals[0], x0, x1), (&cell.look.diagonals[1], x1, x0)] {
            let at = |y: f64| from + (to - from) * (y - cy) / cell.height.max(0.01);
            lines.extend(b.as_ref().map(|b| (b, (at(y0), y0, at(y1), y1), Out::Back)));
        }
    });
    // Over every cell's fill, which would cover half of the line beside it. Two cells that share one have it once.
    let mut drawn: HashMap<[i64; 4], &BorderLine> = HashMap::new();
    for (b, at, side) in lines {
        let key = [at.0, at.1, at.2, at.3].map(|v| (v * 100.0).round() as i64);
        if drawn.insert(key, b) != Some(b) {
            borders::draw(b, at, side, [false; 2], sink.out);
        }
    }
}

/// A rectangle on screen: (x, y, width, height).
pub type Rect = (f64, f64, f64, f64);

/// The rectangles covering offsets `from..to` of a laid-out paragraph whose box is at
/// (`x`, `y`), one per line, for drawing a selection. `to_end` extends the last line's
/// rectangle a little past its text (the paragraph mark is selected too).
pub fn selection_rects(ctx: &mut Ctx, p: &ParaBox, x: f64, y: f64, from: u32, to: u32, to_end: bool) -> Vec<Rect> {
    let mut out = Vec::new();
    for line in &p.layout.lines {
        // An object that wraps shows on lines it takes up no text of.
        let parts = if from < to { line.parts_in(from, to - 1) } else { None };
        if to < line.start || from > line.end || (from == line.end && line.ends == LineEnd::Wrap && from != to) {
            if let Some((x0, x1)) = parts {
                let (top, h) = line.bar();
                out.push((r(x + x0), r(y + p.y + line.top + top), r(x1 - x0), r(h)));
            }
            continue;
        }
        let a = from.max(line.start);
        let b = to.min(line.end);
        if line.bidi || !line.splits.is_empty() {
            out.extend(bidi_line_rects(ctx, p, line, (x, y), (a, b), (from, to, to_end)));
            continue;
        }
        let x0 = crate::para::x_in_line(ctx, &p.spec, line, a);
        let mut x1 = crate::para::x_in_line(ctx, &p.spec, line, b);
        x1 = x1.max(parts.map_or(x1, |(_, right)| right));
        let through_end = to > line.end || (to == line.end && line.ends == LineEnd::Wrap);
        if through_end || (to_end && b == line.end) {
            x1 += 5.0;
        }
        if x1 > x0 || from != to {
            let (top, h) = line.bar();
            out.push((r(x + x0), r(y + p.y + line.top + top), r((x1 - x0).max(2.0)), r(h)));
        }
    }
    out
}

/// [`selection_rects`] for a line with right-to-left text, or one that goes on past something in its
/// way: a selection in text order covers pieces scattered across the line, so each frag gets its own rectangle (merged where they
/// touch).
fn bidi_line_rects(
    ctx: &mut Ctx,
    p: &ParaBox,
    line: &crate::para::Line,
    (x, y): (f64, f64),
    (a, b): (u32, u32),
    (from, to, to_end): (u32, u32, bool),
) -> Vec<Rect> {
    let mut spans: Vec<(f64, f64)> = Vec::new();
    for f in &line.frags {
        // Part of an object that wraps: it takes up no text on this line.
        if matches!(f.kind, FragKind::Atomic { .. }) && f.start == f.end && from <= f.start && f.start < to {
            spans.push((f.x, f.x + f.width));
            continue;
        }
        if matches!(f.kind, FragKind::Label { .. }) || f.end <= a || f.start >= b {
            continue;
        }
        let x0 = crate::para::frag_x(ctx, &p.spec, f, a.max(f.start));
        let x1 = if b >= f.end { f.end_x() } else { crate::para::frag_x(ctx, &p.spec, f, b) };
        spans.push((x0.min(x1), x0.max(x1)));
    }
    // Through the end of the line: a little past it, on its end side.
    let through_end = to > line.end || (to == line.end && line.ends == LineEnd::Wrap);
    if through_end || (to_end && b == line.end) {
        let end = crate::para::x_in_line(ctx, &p.spec, line, line.end);
        let end = if p.spec.rtl { spans.iter().map(|s| s.0).fold(end, f64::min) } else { spans.iter().map(|s| s.1).fold(end, f64::max) };
        spans.push(if p.spec.rtl { (end - 5.0, end) } else { (end, end + 5.0) });
    }
    if spans.is_empty() {
        if from == to {
            return Vec::new();
        }
        // Nothing but the line's end selected: a sliver at the caret.
        let at = crate::para::x_in_line(ctx, &p.spec, line, a);
        spans.push(if p.spec.rtl { (at - 2.0, at) } else { (at, at + 2.0) });
    }
    sort_by(&mut spans, |l, r| l.0.total_cmp(&r.0));
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for s in spans {
        match merged.last_mut() {
            Some(last) if s.0 <= last.1 + 0.5 => last.1 = last.1.max(s.1),
            _ => merged.push(s),
        }
    }
    let (top, h) = line.bar();
    merged.into_iter().map(|(x0, x1)| (r(x + x0), r(y + p.y + line.top + top), r((x1 - x0).max(2.0)), r(h))).collect()
}

/// The caret for `offset` in a laid-out paragraph whose box is at (`x`, `y`): a vertical bar
/// as (x, top, height).
pub fn caret_rect(ctx: &mut Ctx, p: &ParaBox, x: f64, y: f64, offset: u32, before: bool) -> (f64, f64, f64) {
    caret_rect_near(ctx, p, x, y, offset, before, None)
}

/// [`caret_rect`], where the offset shows in two places (text changing direction), at the one
/// nearer `near` (where it was clicked).
pub fn caret_rect_near(ctx: &mut Ctx, p: &ParaBox, x: f64, y: f64, offset: u32, before: bool, near: Option<f64>) -> (f64, f64, f64) {
    let (mut cx, li) = p.layout.caret(ctx, &p.spec, offset, before);
    let line = &p.layout.lines[li];
    if let Some(near) = near {
        if let Some(other) = crate::para::other_x_in_line(ctx, &p.spec, line, offset) {
            if (x + other - near).abs() < (x + cx - near).abs() {
                cx = other;
            }
        }
    }
    let (top, h) = line.bar();
    (r(x + cx), r(y + p.y + line.top + top), r(h))
}

/// How a character stands in Japanese and Chinese text that runs down the page. `None` for one that lies
/// on its side with the line, as Latin letters, brackets and dashes do. Otherwise how far it's moved
/// from the middle of its square, right and up, as a share of that.
fn stands(c: char) -> Option<f64> {
    match c {
        // Marks at the lower left of their square go to the upper right.
        '、' | '。' | '，' | '．' => Some(0.6),
        'ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ' | 'っ' | 'ゃ' | 'ゅ' | 'ょ' | 'ゎ' => Some(0.12),
        'ァ' | 'ィ' | 'ゥ' | 'ェ' | 'ォ' | 'ッ' | 'ャ' | 'ュ' | 'ョ' | 'ヮ' | 'ヵ' | 'ヶ' => Some(0.12),
        'ー' | '\u{3008}'..='\u{3011}' | '\u{3014}'..='\u{301F}' | '\u{30A0}' => None,
        '（' | '）' | '－' | '：' | '；' | '＜'..='＞' | '［' | '］' | '＿' | '｛'..='｠' => None,
        '\u{1100}'..='\u{11FF}' | '\u{2E80}'..='\u{A4CF}' | '\u{A960}'..='\u{A97F}' | '\u{AC00}'..='\u{D7FF}' => Some(0.0),
        '\u{F900}'..='\u{FAFF}' | '\u{FF01}'..='\u{FF60}' | '\u{1F200}'..='\u{1F2FF}' | '\u{20000}'..='\u{3FFFF}' => Some(0.0),
        _ => None,
    }
}

/// Stands the characters up that do in text that runs down the page: `items` are drawn along lines that
/// are turned a quarter clockwise, and each such character is turned back.
pub fn upright(ctx: &mut Ctx, items: &mut Vec<Item>) {
    let any = |i: &Item| match i {
        Item::Text { text, .. } => text.chars().any(|c| stands(c).is_some()),
        Item::Group { .. } => true,
        _ => false,
    };
    if !items.iter().any(any) {
        return;
    }
    for item in std::mem::take(items) {
        let Item::Text { x, y, w, s, text, ws, link, rtl } = item else {
            items.push(item);
            continue;
        };
        if rtl || !text.chars().any(|c| stands(c).is_some()) {
            items.push(Item::Text { x, y, w, s, text, ws, link, rtl });
            continue;
        }
        let style = StyleId(s);
        let (m, _) = ctx.metrics(style);
        let shift = ctx.styles.get(style).baseline_shift();
        let mut at = x;
        let mut lying = String::new();
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if stands(c).is_none() {
                lying.push(c);
            }
            if !lying.is_empty() && chars.peek().is_none_or(|n| stands(*n).is_some()) {
                let wide = ctx.text_width(style, &lying) + ws * lying.matches(' ').count() as f64;
                let text = std::mem::take(&mut lying);
                items.push(Item::Text { x: r(at), y, w: r(wide), s, text, ws, link: link.clone(), rtl });
                at += wide;
            }
            let Some(off) = stands(c) else { continue };
            let wide = ctx.text_width(style, c.encode_utf8(&mut [0; 4]));
            // Turned about the middle of its square, which is the middle of the line's letters.
            let middle = y - shift - (m.ascent - m.descent) / 2.0;
            let own = Item::Text {
                x: r(off * wide),
                y: r((wide + m.ascent - m.descent) / 2.0 + shift - off * wide),
                w: r(wide),
                s,
                text: c.to_string(),
                ws: 0.0,
                link: link.clone(),
                rtl: false,
            };
            let (x, y, w, h) = (r(at), r(middle - wide / 2.0), r(wide), r(wide));
            items.push(Item::Group { x, y, w, h, rot: 270.0, fh: false, fv: false, clip: false, id: None, items: vec![own] });
            at += wide;
        }
    }
}

/// Paint styles the host hasn't been sent yet.
pub fn styles_since(styles: &crate::para::Styles, sent: usize) -> Vec<crate::style::PaintStyle> {
    styles.iter().skip(sent).map(|s| s.paint()).collect()
}
