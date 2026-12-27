//! WordArt: text bent into a shape (`a:prstTxWarp`). The text is laid out as any other, then its
//! letters' outlines are bent along the shape's curves and drawn as paths. The host gives the
//! outlines ([`Outlines`]), since only it can read the fonts. Until it has, and while the text is
//! edited, the text shows flat. Letters it has no outline of (Chinese, where no file has the font the
//! screen falls back on) are placed along the curves as text, turned and sized but not stretched.

use std::collections::HashMap;
use std::fmt::Write;
use std::sync::Arc;

use office_core::xml::{ns, Element};
use office_engine::display::{r, Item};
use office_engine::flow::BlockBox;
use office_engine::geometry::{self, Curve};
use office_engine::measure::Font;
use office_engine::para::{Align, Ctx, FragKind, StyleId};
use serde::{Deserialize, Serialize};

use super::text::TextFlow;

/// A text body's warp.
pub struct Warp {
    name: String,
    adjust: Vec<(String, String)>,
    /// Text along a curve fills it, as older versions' WordArt does (`fromWordArt`).
    fills: bool,
}

/// The warp in the body settings a text has (`a:bodyPr`, least specific first), if any.
pub fn of(bodies: &[&Element]) -> Option<Warp> {
    let (body, warp) = bodies.iter().rev().find_map(|b| Some((b, b.child(ns::A, "prstTxWarp")?)))?;
    let name = warp.attr("prst").filter(|n| *n != "textNoShape")?.to_string();
    let guides = warp.child(ns::A, "avLst").into_iter().flat_map(|l| l.children_named(ns::A, "gd"));
    let adjust = guides.filter_map(|g| Some((g.attr("name")?.to_string(), g.attr("fmla")?.to_string()))).collect();
    Some(Warp { name, adjust, fills: body.attr("fromWordArt").and_then(office_core::units::parse_bool) == Some(true) })
}

/// A text the host is asked the outlines of.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Request {
    font: String,
    text: String,
    rtl: bool,
}

/// The host's answer: how wide the text is and its letters, at 1000 pixels to the em.
#[derive(Debug, Deserialize)]
pub struct Answer {
    width: f64,
    d: String,
}

#[derive(Clone, Copy, Debug)]
enum Seg {
    Move([f64; 2]),
    Line([f64; 2]),
    Quad([[f64; 2]; 2]),
    Cubic([[f64; 2]; 3]),
    Close,
}

/// Letters' outlines, in ems with the baseline at 0 and y down.
#[derive(Debug)]
struct Outline {
    width: f64,
    /// Each letter's middle and its outline.
    letters: Vec<(f64, Vec<Seg>)>,
    bytes: usize,
}

impl Outline {
    fn read(a: &Answer) -> Option<Outline> {
        let mut out = Outline { width: a.width / 1000.0, letters: Vec::new(), bytes: a.d.len() * 3 };
        let mut rest = a.d.as_str();
        while let Some(letter) = rest.chars().next() {
            let end = rest[1..].find(|c: char| c.is_ascii_alphabetic()).map_or(rest.len(), |i| i + 1);
            let mut numbers = rest[1..end].split_ascii_whitespace().map(|n| n.parse::<f64>().ok().map(|n| n / 1000.0));
            let mut number = || numbers.next()?;
            if letter == 'G' {
                out.letters.push((number()?, Vec::new()));
            } else {
                let mut point = || Some([number()?, number()?]);
                let seg = match letter {
                    'M' => Seg::Move(point()?),
                    'L' => Seg::Line(point()?),
                    'Q' => Seg::Quad([point()?, point()?]),
                    'C' => Seg::Cubic([point()?, point()?, point()?]),
                    'Z' => Seg::Close,
                    _ => return None,
                };
                out.letters.last_mut()?.1.push(seg);
            }
            rest = &rest[end..];
        }
        Some(out)
    }
}

/// The outlines the host has given, up to a limit, and the ones it's still to give.
#[derive(Default)]
pub struct Outlines {
    known: HashMap<Request, (Option<Arc<Outline>>, u64)>,
    bytes: usize,
    clock: u64,
    /// The clock when the last answers came: what was drawn since is showing.
    given: u64,
    wanted: Vec<Request>,
}

/// How much of a document's outlines stays. The ones drawn longest ago go first, but not one that's
/// showing, which would only be asked for again: past the limit, new ones count as having none.
const MAX_BYTES: usize = 8 * 1024 * 1024;

impl Outlines {
    /// A text's outline: `None` when the host has yet to answer, `Some(None)` when it has none.
    fn get(&mut self, key: Request) -> Option<Option<Arc<Outline>>> {
        self.clock += 1;
        if let Some((outline, used)) = self.known.get_mut(&key) {
            *used = self.clock;
            return Some(outline.clone());
        }
        if !self.wanted.contains(&key) {
            self.wanted.push(key);
        }
        None
    }

    pub fn take_wanted(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.wanted)
    }

    pub fn give(&mut self, requests: Vec<Request>, answers: Vec<Option<Answer>>) {
        let mut answers = answers.into_iter();
        for request in requests {
            let mut outline = answers.next().flatten().and_then(|a| Outline::read(&a)).map(Arc::new);
            self.forget(&request);
            while self.bytes + size(&request, outline.as_deref()) > MAX_BYTES {
                let oldest = self.known.iter().min_by_key(|(_, (_, used))| *used).filter(|(_, (_, used))| *used <= self.given);
                let Some(oldest) = oldest.map(|(k, _)| k.clone()) else {
                    outline = None;
                    break;
                };
                self.forget(&oldest);
            }
            self.bytes += size(&request, outline.as_deref());
            self.clock += 1;
            self.known.insert(request, (outline, self.clock));
        }
        self.given = self.clock;
    }

    fn forget(&mut self, request: &Request) {
        if let Some((old, _)) = self.known.remove(request) {
            self.bytes -= size(request, old.as_deref());
        }
    }
}

fn size(request: &Request, outline: Option<&Outline>) -> usize {
    200 + request.text.len() + request.font.len() + outline.map_or(0, |o| o.bytes)
}

enum Letters {
    Outlined(Arc<Outline>),
    /// Each letter and its left and right, for text without an outline.
    Plain(Vec<(char, f64, f64)>),
}

/// Letters in one style on one line, as laid out flat.
struct Piece {
    letters: Letters,
    style: StyleId,
    para: usize,
    line: usize,
    x: f64,
    /// The baseline.
    y: f64,
    /// An em, across and down.
    size: [f64; 2],
    color: String,
    look: u32,
}

/// How much of a letter's square is above the baseline.
const TOP: f64 = 0.88;

impl Piece {
    fn place(&self, p: [f64; 2]) -> [f64; 2] {
        [self.x + p[0] * self.size[0], self.y + p[1] * self.size[1]]
    }

    /// Points around what it draws.
    fn points<'a>(&'a self) -> Box<dyn Iterator<Item = [f64; 2]> + 'a> {
        let outline = match &self.letters {
            Letters::Outlined(outline) => outline,
            Letters::Plain(letters) => {
                let [top, bottom] = [self.y - TOP * self.size[1], self.y + (1.0 - TOP) * self.size[1]];
                return Box::new(letters.iter().flat_map(move |(_, l, r)| [[*l, top], [*r, bottom]]));
            }
        };
        Box::new(outline.letters.iter().flat_map(move |(_, segs)| {
            let mut at = [0.0; 2];
            segs.iter().flat_map(move |s| {
                let from = at;
                at = end(s).unwrap_or(at);
                (1..=8).filter(move |i| *i == 8 || matches!(s, Seg::Quad(_) | Seg::Cubic(_))).map(move |i| {
                    let (_, p) = part(from, s, 0.0, i as f64 / 8.0);
                    self.place(p)
                })
            })
        }))
    }
}

fn end(s: &Seg) -> Option<[f64; 2]> {
    match s {
        Seg::Move(p) | Seg::Line(p) | Seg::Quad([_, p]) | Seg::Cubic([_, _, p]) => Some(*p),
        Seg::Close => None,
    }
}

fn mix(a: [f64; 2], b: [f64; 2], t: f64) -> [f64; 2] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

/// The stretch of a segment starting at `from` between `t0` and `t1` (0 to 1), and where it ends.
fn part(from: [f64; 2], s: &Seg, t0: f64, t1: f64) -> (Seg, [f64; 2]) {
    match s {
        Seg::Quad([a, b]) => {
            let at = |t: f64, u: f64| mix(mix(from, *a, t), mix(*a, *b, t), u);
            let p = at(t1, t1);
            (Seg::Quad([at(t0, t1), p]), p)
        }
        Seg::Cubic([a, b, c]) => {
            let at = |t: f64, u: f64, v: f64| {
                let quad = |p, q, r| mix(mix(p, q, t), mix(q, r, t), u);
                mix(quad(from, *a, *b), quad(*a, *b, *c), v)
            };
            let p = at(t1, t1, t1);
            (Seg::Cubic([at(t0, t0, t1), at(t0, t1, t1), p]), p)
        }
        Seg::Line(p) => {
            let p = mix(from, *p, t1);
            (Seg::Line(p), p)
        }
        Seg::Move(p) => (*s, *p),
        Seg::Close => (*s, from),
    }
}

/// Text bent into a shape.
#[derive(Default)]
pub struct Bent {
    /// A path for each look in a paragraph, with the paragraph's place in the text and the look's number
    /// (`TextStyle::look`), and letters without an outline.
    pub items: Vec<(usize, Item, u32)>,
    /// It's spread between curves over the whole box, not set along one.
    pub spread: bool,
}

/// The laid-out text bent into its shape, `w` by `h` pixels. `None` while an outline is missing.
#[inline(never)]
pub fn draw(ctx: &mut Ctx, flow: &TextFlow, warp: &Warp, w: f64, h: f64, outlines: &mut Outlines) -> Option<Bent> {
    let curves = geometry::warp(&warp.name, w, h, &warp.adjust)?;
    let (pieces, aligns) = pieces(ctx, flow, outlines)?;
    let mut out = Bent { spread: curves.len() % 2 == 0, ..Default::default() };
    if out.spread {
        between(ctx, &pieces, aligns.len(), &curves, &mut out.items);
    } else {
        along(ctx, &pieces, &aligns, &curves, warp.fills, &mut out.items);
    }
    Some(out)
}

/// The path that takes the letters of `piece`: the last one while the look and paragraph are the same.
fn path<'a>(out: &'a mut Vec<(usize, Item, u32)>, piece: &Piece) -> &'a mut String {
    let same = matches!(out.last(), Some((para, Item::Path { fill: Some(color), .. }, look))
        if (*para, *look) == (piece.para, piece.look) && *color == piece.color);
    if !same {
        let fill = Some(piece.color.clone());
        let path = Item::Path { x: 0.0, y: 0.0, d: String::new(), fill, stroke: None, sw: 0.0, dash: "solid", ink: true };
        out.push((piece.para, path, piece.look));
    }
    match out.last_mut() {
        Some((_, Item::Path { d, .. }, _)) => d,
        _ => unreachable!("a path was just added"),
    }
}

/// Places a letter as text where `to` moves its square, turned with it and as big as fits.
fn letter(
    ctx: &mut Ctx,
    piece: &Piece,
    (c, left, right): (char, f64, f64),
    to: &dyn Fn([f64; 2]) -> [f64; 2],
    out: &mut Vec<(usize, Item, u32)>,
) {
    let (em, middle) = (piece.size[1], (left + right) / 2.0);
    let center = piece.y + (0.5 - TOP) * em;
    let away = |a: [f64; 2], b: [f64; 2]| (b[0] - a[0], b[1] - a[1]);
    let across = away(to([left, center]), to([right, center]));
    let down = away(to([middle, center - em / 2.0]), to([middle, center + em / 2.0]));
    let scale = (across.0.hypot(across.1) / (right - left).max(1e-6)).min(down.0.hypot(down.1) / em.max(1e-6));
    let mut style = ctx.styles.get(piece.style).clone();
    // In whole pixels, for few styles.
    style.font.size = ((style.font.size as f64 * scale / 100.0).round().max(1.0) * 100.0) as u32;
    style.full_px = style.font.size as f64 / 100.0;
    let size = style.full_px;
    let s = ctx.styles.add(ctx.measure, style);
    let width = ctx.width(s, c.encode_utf8(&mut [0; 4]));
    let at = to([middle, center]);
    let text = Item::Text {
        x: r((size - width) / 2.0),
        y: r(size * TOP),
        w: r(width),
        s: s.0,
        text: c.to_string(),
        ws: 0.0,
        link: None,
        rtl: false,
    };
    out.push((
        piece.para,
        Item::Group {
            x: r(at[0] - size / 2.0),
            y: r(at[1] - size / 2.0),
            w: r(size),
            h: r(size),
            rot: r(across.1.atan2(across.0).to_degrees()),
            fh: false,
            fv: false,
            clip: false,
            id: None,
            items: vec![text],
        },
        0,
    ));
}

/// The text's letters as laid out, and each line's alignment.
fn pieces(ctx: &mut Ctx, flow: &TextFlow, outlines: &mut Outlines) -> Option<(Vec<Piece>, Vec<Align>)> {
    let (mut pieces, mut aligns, mut missing) = (Vec::new(), Vec::new(), false);
    for (para, block) in flow.flow.blocks.iter().enumerate() {
        let BlockBox::Para(p) = block else { continue };
        for l in &p.layout.lines {
            let line = aligns.len();
            aligns.push(p.spec.align);
            for f in &l.frags {
                let (s, text) = match &f.kind {
                    FragKind::Text(s) => (*s, p.spec.text[f.start as usize..f.end as usize].trim_end_matches(['\n', '\u{b}'])),
                    FragKind::Atomic { text, style, .. } | FragKind::Label { text, style, .. } => (*style, text.as_str()),
                    _ => continue,
                };
                if text.trim().is_empty() {
                    continue;
                }
                let style = ctx.styles.get(s);
                let px = style.font.size as f64 / 100.0;
                let font = Font { size: 100_000, ..style.font.clone() }.css();
                let (color, shift, look) = (style.color.css(), style.baseline_shift(), style.look);
                let request = Request { font, text: style.transform(text).into_owned(), rtl: f.rtl };
                let plain = request.text.clone();
                let y = p.y + l.top + l.baseline - shift;
                let (letters, across) = match outlines.get(request) {
                    None => {
                        missing = true;
                        continue;
                    }
                    Some(Some(outline)) => {
                        let across = if outline.width > 0.0 { f.width / outline.width } else { px };
                        (Letters::Outlined(outline), across)
                    }
                    Some(None) => {
                        let mut x = f.x;
                        let mut place = |c: char| {
                            let left = x;
                            x += ctx.width(s, c.encode_utf8(&mut [0; 4]));
                            (c, left, x)
                        };
                        let letters: Vec<_> = plain.chars().map(&mut place).filter(|(c, l, r)| !c.is_whitespace() && r > l).collect();
                        (Letters::Plain(letters), px)
                    }
                };
                pieces.push(Piece { letters, style: s, para, line, x: f.x, y, size: [across, px], color, look });
            }
        }
    }
    (!missing && !pieces.is_empty()).then_some((pieces, aligns))
}

/// The smallest box around what `pieces` draw: left, top, right, bottom.
fn ink<'a>(pieces: impl Iterator<Item = &'a Piece>) -> [f64; 4] {
    pieces
        .flat_map(Piece::points)
        .fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])])
}

/// Text between pairs of curves, as ECMA-376 (20.1.9.19) has it: a point some way across the text and
/// down it goes as far along both curves, and as far from the top one to the bottom one. With several
/// pairs and as many lines, the lines share them; otherwise the text goes through all of them.
fn between(ctx: &mut Ctx, pieces: &[Piece], lines: usize, curves: &[Curve], out: &mut Vec<(usize, Item, u32)>) {
    let bands = curves.len() / 2;
    let all = ink(pieces.iter());
    let shared = bands > 1 && lines >= bands;
    let band_of = |line: usize| line * bands / lines.max(1);
    let boxes: Vec<[f64; 4]> = (0..bands).map(|b| if shared { ink(pieces.iter().filter(|p| band_of(p.line) == b)) } else { all }).collect();
    // Short enough that a straight side follows the curve.
    let step = ((all[2] - all[0]) / 60.0).max(0.5);
    for piece in pieces {
        let band = band_of(piece.line);
        let bounds = boxes[if shared { band } else { 0 }];
        let bend = |p: [f64; 2]| {
            let across = (p[0] - all[0]) / (all[2] - all[0]).max(1e-6);
            let down = (p[1] - bounds[1]) / (bounds[3] - bounds[1]).max(1e-6);
            let (band, down) = if shared {
                (band, down)
            } else {
                let at = down * bands as f64;
                let band = (at.floor().max(0.0) as usize).min(bands - 1);
                (band, at - band as f64)
            };
            let (top, bottom) = (&curves[band * 2], &curves[band * 2 + 1]);
            mix(top.at(across * top.length()).0, bottom.at(across * bottom.length()).0, down)
        };
        let outline = match &piece.letters {
            Letters::Outlined(outline) => outline,
            Letters::Plain(letters) => {
                letters.iter().for_each(|l| letter(ctx, piece, *l, &bend, out));
                continue;
            }
        };
        let d = path(out, piece);
        for (_, segs) in &outline.letters {
            let mut from = [0.0; 2];
            for s in segs {
                let to = end(s).unwrap_or(from);
                let long = (piece.size[0] * (to[0] - from[0])).hypot(piece.size[1] * (to[1] - from[1]));
                let n = if matches!(s, Seg::Move(_) | Seg::Close) { 1.0 } else { (long / step).ceil().clamp(1.0, 24.0) };
                for i in 0..n as usize {
                    write(d, &part(from, s, i as f64 / n, (i + 1) as f64 / n).0, &|p| bend(piece.place(p)));
                }
                from = to;
            }
        }
    }
}

/// Text along curves, one for each line: its baseline follows the curve, and its letters turn with it
/// but keep their shape. Lines past the last curve go below its first.
fn along(ctx: &mut Ctx, pieces: &[Piece], aligns: &[Align], curves: &[Curve], fills: bool, out: &mut Vec<(usize, Item, u32)>) {
    let on = |line: usize| line.min(curves.len() - 1);
    let spans: Vec<[f64; 4]> = (0..aligns.len()).map(|l| ink(pieces.iter().filter(|p| p.line == l))).collect();
    let room = |l: usize| curves[on(l)].length() / (spans[l][2] - spans[l][0]).max(1e-6);
    let fit = (0..aligns.len()).filter(|l| spans[*l][2] > spans[*l][0]).map(room).fold(f64::MAX, f64::min);
    let scale = if fills { fit } else { fit.min(1.0) };
    for piece in pieces {
        let (curve, span) = (&curves[on(piece.line)], spans[piece.line]);
        let free = curve.length() - (span[2] - span[0]) * scale;
        let start = match aligns[piece.line] {
            Align::Center => free / 2.0,
            Align::Right => free,
            _ => 0.0,
        };
        // How far below the curve's own line this one is.
        let first = pieces.iter().find(|p| on(p.line) == on(piece.line)).map_or(piece.y, |p| p.y);
        // Around a letter whose middle is at `middle`.
        let turn = |middle: f64| {
            let (at, way) = curve.at(start + (middle - span[0]) * scale);
            move |p: [f64; 2]| {
                let (x, y) = ((p[0] - middle) * scale, (p[1] - first) * scale);
                [at[0] + way[0] * x - way[1] * y, at[1] + way[1] * x + way[0] * y]
            }
        };
        match &piece.letters {
            Letters::Outlined(outline) => {
                let d = path(out, piece);
                for (middle, segs) in &outline.letters {
                    let turn = turn(piece.x + middle * piece.size[0]);
                    segs.iter().for_each(|s| write(d, s, &|p| turn(piece.place(p))));
                }
            }
            Letters::Plain(letters) => letters.iter().for_each(|l| letter(ctx, piece, *l, &turn((l.1 + l.2) / 2.0), out)),
        }
    }
}

/// Adds a segment to an SVG path, with its points moved.
fn write(out: &mut String, s: &Seg, to: &dyn Fn([f64; 2]) -> [f64; 2]) {
    let (letter, points): (char, &[[f64; 2]]) = match s {
        Seg::Move(p) => ('M', std::slice::from_ref(p)),
        Seg::Line(p) => ('L', std::slice::from_ref(p)),
        Seg::Quad(p) => ('Q', p),
        Seg::Cubic(p) => ('C', p),
        Seg::Close => ('Z', &[]),
    };
    out.push(letter);
    for (i, p) in points.iter().enumerate() {
        let p = to(*p);
        let _ = write!(out, "{}{} {}", if i > 0 { " " } else { "" }, r(p[0]), r(p[1]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outlines_that_show_are_never_let_go_for_others() {
        let ask = |i: usize| Request { font: String::new(), text: i.to_string(), rtl: false };
        let big = || Some(Answer { width: 1.0, d: format!("G 0{}", "M 0 0".repeat(MAX_BYTES / 40)) });
        let mut o = Outlines::default();
        let shown = |o: &mut Outlines| (0..4).map(|i| o.get(ask(i))).collect::<Vec<_>>();
        // Four texts that don't fit together are each asked for once, however often they're drawn.
        shown(&mut o);
        let wanted = o.take_wanted();
        o.give(wanted, (0..4).map(|_| big()).collect());
        assert!(shown(&mut o).iter().any(|x| matches!(x, Some(None))) && o.bytes <= MAX_BYTES);
        assert!(shown(&mut o).iter().all(Option::is_some) && o.take_wanted().is_empty());
        // One that isn't drawn any more makes room.
        o.get(ask(9));
        let wanted = o.take_wanted();
        o.give(wanted, vec![big()]);
        o.get(ask(10));
        let wanted = o.take_wanted();
        o.give(wanted, vec![big()]);
        assert!(matches!(o.get(ask(10)), Some(Some(_))) && o.bytes <= MAX_BYTES);
    }
}
