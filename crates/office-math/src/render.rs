//! Draws a layout as SVG path data: glyph outlines from the font, rules as rectangles and lines
//! as thin quadrilaterals, so a page, an SVG and a PDF all fill the same shapes.
//!
//! Because a glyph's relative SVG path commands (`c`, `l`, `h`, `v`, `m`, `z`) depend only on
//! `(gid, scale)` and not on `(x, y)`, each `(gid, scale)` is formatted once into a compact
//! translation-invariant byte slice and blitted with `M x y` + `memcpy` on every reuse.

use std::cell::RefCell;
use std::collections::HashMap;

use crate::font::{font, GlyphCache, MathFont, OP_CLOSE, OP_CUBIC, OP_LINE, OP_MOVE, OP_QUAD};
use crate::layout::{Layout, Prim};

const DIGIT_PAIRS: &[u8; 200] = b"00010203040506070809101112131415161718192021222324252627282930313233343536373839404142434445464748495051525354555657585960616263646566676869707172737475767778798081828384858687888990919293949596979899";

const MAX_GLYPH_PATHS: usize = 512;

/// A translation-invariant scaled glyph outline: initial move offset in centipixels relative to
/// the glyph origin, plus the slice range in [`GlyphPathCache::bytes`].
#[derive(Copy, Clone)]
struct CachedGlyphPath {
    x0: i32,
    y0: i32,
    start: u32,
    len: u32,
}

#[derive(Default)]
struct GlyphPathCache {
    map: HashMap<(u16, u32), CachedGlyphPath>,
    bytes: Vec<u8>,
}

impl GlyphPathCache {
    fn clear(&mut self) {
        self.map.clear();
        self.bytes.clear();
    }

    fn get_or_build(&mut self, f: &MathFont, font_cache: &mut GlyphCache, gid: u16, scale: f64) -> CachedGlyphPath {
        // Quantise scale*100 to 1e-4 centipixels per font unit (sub-0.001px accuracy).
        let sk = (scale * 1_000_000.0).round().clamp(0.0, u32::MAX as f64) as u32;
        if let Some(&entry) = self.map.get(&(gid, sk)) {
            return entry;
        }
        if self.map.len() >= MAX_GLYPH_PATHS {
            self.clear();
        }
        let slot = font_cache.slot(f, gid);
        let (ops, coords) = font_cache.outline(slot);
        let start = self.bytes.len() as u32;
        let (x0, y0) = build_relative_glyph(&mut self.bytes, ops, coords, scale * 100.0);
        let len = self.bytes.len() as u32 - start;
        let entry = CachedGlyphPath { x0, y0, start, len };
        self.map.insert((gid, sk), entry);
        entry
    }
}

thread_local! {
    static GLYPH_PATHS: RefCell<GlyphPathCache> = RefCell::new(GlyphPathCache::default());
}

/// Drops every cached scaled glyph path string (called by [`crate::clear_cache`]).
pub(crate) fn clear_glyph_paths() {
    GLYPH_PATHS.with(|c| c.borrow_mut().clear());
}

/// A layout's drawing as SVG path data with its origin at the left end of the baseline, one
/// path per run of one colour, in paint order. `None` is the text colour. [`Prim::Text`] isn't in
/// it: the host draws those in a text font.
pub fn paths(l: &Layout) -> Vec<(Option<u32>, String)> {
    paths_scaled(l, 1.0)
}

/// [`paths`] with everything `k` times as big.
pub fn paths_scaled(l: &Layout, k: f64) -> Vec<(Option<u32>, String)> {
    let mut out: Vec<(Option<u32>, Vec<u8>)> = Vec::new();
    let Some(f) = font() else { return Vec::new() };
    let mut font_cache = f.lock_cache();
    let est = l.prims.len().saturating_mul(112).max(64);
    GLYPH_PATHS.with(|gp| {
        let mut gp = gp.borrow_mut();
        for p in l.prims.iter().filter(|p| !matches!(p, Prim::Text { .. })) {
            let color = prim_color(p);
            // Runs of one colour share a path; a new run keeps paint order (a coloured box under text).
            let buf = match out.last_mut().filter(|(c, _)| *c == color) {
                Some((_, d)) => d,
                None => {
                    let cap = if out.is_empty() { est } else { 128 };
                    out.push((color, Vec::with_capacity(cap)));
                    &mut out.last_mut().unwrap().1
                }
            };
            emit_prim(buf, f, &mut font_cache, &mut gp, p, k);
        }
    });
    // Every byte pushed by emit_prim is ASCII.
    out.into_iter().map(|(c, b)| (c, unsafe { String::from_utf8_unchecked(b) })).collect()
}

/// A standalone SVG of the layout drawn in `color` (any SVG colour: `#1E40AF`, `currentColor`),
/// with `pad` pixels round the ink. Answers the SVG, its width and height in pixels, and its
/// depth: how far its bottom edge is below the baseline, for lining it up with text.
pub fn svg(l: &Layout, color: &str, pad: f64) -> (String, f64, f64, f64) {
    svg_styled(l, color, pad, None)
}

/// [`svg`] with an optional inline `style="..."` attribute on the root `<svg>` element.
pub fn svg_styled(l: &Layout, color: &str, pad: f64, style: Option<&str>) -> (String, f64, f64, f64) {
    let [x0, y0, x1, y1] = l.ink;
    let left = x0.min(0.0) - pad;
    let top = y0.min(-l.ascent) - pad;
    let right = x1.max(l.width) + pad;
    let bottom = y1.max(l.descent) + pad;
    let (w, h) = (right - left, bottom - top);

    let est = 128 + l.prims.len().saturating_mul(112);
    let mut s = Vec::with_capacity(est);
    s.extend_from_slice(br#"<svg xmlns="http://www.w3.org/2000/svg""#);
    if let Some(st) = style {
        s.extend_from_slice(br#" style=""#);
        s.extend_from_slice(st.as_bytes());
        s.push(b'"');
    }
    s.extend_from_slice(br#" width=""#);
    push_centi(&mut s, to_centi(w), false);
    s.extend_from_slice(br#"" height=""#);
    push_centi(&mut s, to_centi(h), false);
    s.extend_from_slice(br#"" viewBox=""#);
    push_centi(&mut s, to_centi(left), false);
    s.push(b' ');
    push_centi(&mut s, to_centi(top), false);
    s.push(b' ');
    push_centi(&mut s, to_centi(w), false);
    s.push(b' ');
    push_centi(&mut s, to_centi(h), false);
    s.extend_from_slice(br#"">"#);

    if let Some(f) = font() {
        let mut font_cache = f.lock_cache();
        GLYPH_PATHS.with(|gp| {
            let mut gp = gp.borrow_mut();
            let mut cur_color: Option<Option<u32>> = None;
            for p in &l.prims {
                let c = prim_color(p);
                if let Prim::Text { x, y, ch, size, .. } = *p {
                    if cur_color.take().is_some() {
                        s.extend_from_slice(br#""/>"#);
                    }
                    let fill = c.map(|c| format!("#{c:06X}")).unwrap_or_else(|| color.replace(['"', '<', '&'], ""));
                    let (x, y, size) = (round2(x), round2(y), round2(size));
                    // The font has every character XML would need escaped, so none gets here.
                    s.extend_from_slice(
                        format!(
                            r#"<text x="{x}" y="{y}" font-family="Cambria, Caladea, serif" font-size="{size}" fill="{fill}">{ch}</text>"#
                        )
                        .as_bytes(),
                    );
                    continue;
                }
                if cur_color != Some(c) {
                    if cur_color.is_some() {
                        s.extend_from_slice(br#""/>"#);
                    }
                    s.extend_from_slice(br#"<path fill=""#);
                    match c {
                        Some(rgb) => push_hex_color(&mut s, rgb),
                        None => {
                            for &b in color.as_bytes() {
                                if !matches!(b, b'"' | b'<' | b'&') {
                                    s.push(b);
                                }
                            }
                        }
                    }
                    s.extend_from_slice(br#"" d=""#);
                    cur_color = Some(c);
                }
                emit_prim(&mut s, f, &mut font_cache, &mut gp, p, 1.0);
            }
            if cur_color.is_some() {
                s.extend_from_slice(br#""/>"#);
            }
        });
    }
    s.extend_from_slice(b"</svg>");
    // `color` and `style` are valid UTF-8 `&str`s; every other byte pushed is ASCII.
    let svg = unsafe { String::from_utf8_unchecked(s) };
    (svg, round2(w), round2(h), round2(bottom))
}

#[inline]
fn prim_color(p: &Prim) -> Option<u32> {
    match p {
        Prim::Glyph { color, .. }
        | Prim::Rect { color, .. }
        | Prim::Line { color, .. }
        | Prim::Ellipse { color, .. }
        | Prim::Text { color, .. } => *color,
    }
}

#[inline]
fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

#[inline]
fn to_centi(v: f64) -> i32 {
    (v * 100.0).round() as i32
}

/// Formats `v` rounded to hundredths into `out` as ASCII without pulling in `core::fmt` floats.
pub fn push_number(out: &mut String, v: f64) {
    let mut buf = Vec::with_capacity(12);
    push_centi(&mut buf, to_centi(v), false);
    // Every byte pushed by push_centi is ASCII.
    out.push_str(unsafe { std::str::from_utf8_unchecked(&buf) });
}

fn push_hex_color(out: &mut Vec<u8>, rgb: u32) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    out.push(b'#');
    for shift in (0..6).rev() {
        out.push(HEX[((rgb >> (shift * 4)) & 0xF) as usize]);
    }
}

fn emit_prim(d: &mut Vec<u8>, f: &MathFont, font_cache: &mut GlyphCache, gp: &mut GlyphPathCache, p: &Prim, k: f64) {
    match *p {
        Prim::Glyph { x, y, gid, scale, .. } => {
            let entry = gp.get_or_build(f, font_cache, gid, scale * k);
            if entry.len == 0 {
                return;
            }
            let ox = to_centi(x * k);
            let oy = to_centi(y * k);
            d.push(b'M');
            push_pair(d, ox + entry.x0, oy + entry.y0);
            let start = entry.start as usize;
            d.extend_from_slice(&gp.bytes[start..start + entry.len as usize]);
        }
        Prim::Rect { x, y, w, h, .. } => {
            let (x, y, w, h) = (x * k, y * k, w * k, h * k);
            d.push(b'M');
            push_pair(d, to_centi(x), to_centi(y));
            d.push(b'H');
            push_centi(d, to_centi(x + w), false);
            d.push(b'V');
            push_centi(d, to_centi(y + h), false);
            d.push(b'H');
            push_centi(d, to_centi(x), false);
            d.push(b'Z');
        }
        Prim::Line { x1, y1, x2, y2, width, .. } => {
            let (x1, y1, x2, y2, width) = (x1 * k, y1 * k, x2 * k, y2 * k, width * k);
            let (dx, dy) = (x2 - x1, y2 - y1);
            let len = (dx * dx + dy * dy).sqrt().max(1e-6);
            let (nx, ny) = (-dy / len * width / 2.0, dx / len * width / 2.0);
            d.push(b'M');
            push_pair(d, to_centi(x1 + nx), to_centi(y1 + ny));
            d.push(b'L');
            push_pair(d, to_centi(x2 + nx), to_centi(y2 + ny));
            push_pair_sep(d, to_centi(x2 - nx), to_centi(y2 - ny));
            push_pair_sep(d, to_centi(x1 - nx), to_centi(y1 - ny));
            d.push(b'Z');
        }
        Prim::Ellipse { cx, cy, rx, ry, width, .. } => {
            let (cx, cy, rx, ry, width) = (cx * k, cy * k, rx * k, ry * k, width * k);
            // Outer ellipse one way round and inner the other, so it fills as a ring.
            emit_ellipse(d, cx, cy, rx + width / 2.0, ry + width / 2.0, false);
            emit_ellipse(d, cx, cy, (rx - width / 2.0).max(0.0), (ry - width / 2.0).max(0.0), true);
        }
        Prim::Text { .. } => {}
    }
}

/// Encodes a glyph's scaled outline into translation-invariant relative SVG commands (`c`, `l`,
/// `h`, `v`, `m`, `z`). Returns `(x0, y0)`, the centipixel offset of the first `M` from the glyph
/// origin. All vertices are quantised before differencing so contours never accumulate drift.
fn build_relative_glyph(d: &mut Vec<u8>, ops: &[u8], coords: &[i16], s100: f64) -> (i32, i32) {
    if ops.first() != Some(&OP_MOVE) {
        return (0, 0);
    }
    let x0 = (coords[0] as f64 * s100).round() as i32;
    let y0 = (-(coords[1] as f64) * s100).round() as i32;
    let mut ci = 2usize;
    let mut cx = x0;
    let mut cy = y0;
    let mut sub_x = x0;
    let mut sub_y = y0;
    let mut last_cmd = 0u8;

    for &op in &ops[1..] {
        match op {
            OP_MOVE => {
                let nx = (coords[ci] as f64 * s100).round() as i32;
                let ny = (-(coords[ci + 1] as f64) * s100).round() as i32;
                ci += 2;
                d.push(b'm');
                push_pair(d, nx - cx, ny - cy);
                cx = nx;
                cy = ny;
                sub_x = nx;
                sub_y = ny;
                last_cmd = b'l';
            }
            OP_LINE => {
                let nx = (coords[ci] as f64 * s100).round() as i32;
                let ny = (-(coords[ci + 1] as f64) * s100).round() as i32;
                ci += 2;
                let (dx, dy) = (nx - cx, ny - cy);
                if dx == 0 && dy == 0 {
                    continue;
                }
                if dy == 0 {
                    d.push(b'h');
                    push_centi(d, dx, false);
                    last_cmd = 0;
                } else if dx == 0 {
                    d.push(b'v');
                    push_centi(d, dy, false);
                    last_cmd = 0;
                } else if last_cmd == b'l' {
                    push_pair_sep(d, dx, dy);
                } else {
                    d.push(b'l');
                    push_pair(d, dx, dy);
                    last_cmd = b'l';
                }
                cx = nx;
                cy = ny;
            }
            OP_QUAD => {
                let x1 = (coords[ci] as f64 * s100).round() as i32;
                let y1 = (-(coords[ci + 1] as f64) * s100).round() as i32;
                let nx = (coords[ci + 2] as f64 * s100).round() as i32;
                let ny = (-(coords[ci + 3] as f64) * s100).round() as i32;
                ci += 4;
                if last_cmd == b'q' {
                    push_pair_sep(d, x1 - cx, y1 - cy);
                } else {
                    d.push(b'q');
                    push_pair(d, x1 - cx, y1 - cy);
                    last_cmd = b'q';
                }
                push_pair_sep(d, nx - cx, ny - cy);
                cx = nx;
                cy = ny;
            }
            OP_CUBIC => {
                let x1 = (coords[ci] as f64 * s100).round() as i32;
                let y1 = (-(coords[ci + 1] as f64) * s100).round() as i32;
                let x2 = (coords[ci + 2] as f64 * s100).round() as i32;
                let y2 = (-(coords[ci + 3] as f64) * s100).round() as i32;
                let nx = (coords[ci + 4] as f64 * s100).round() as i32;
                let ny = (-(coords[ci + 5] as f64) * s100).round() as i32;
                ci += 6;
                if last_cmd == b'c' {
                    push_pair_sep(d, x1 - cx, y1 - cy);
                } else {
                    d.push(b'c');
                    push_pair(d, x1 - cx, y1 - cy);
                    last_cmd = b'c';
                }
                push_pair_sep(d, x2 - cx, y2 - cy);
                push_pair_sep(d, nx - cx, ny - cy);
                cx = nx;
                cy = ny;
            }
            OP_CLOSE => {
                d.push(b'z');
                cx = sub_x;
                cy = sub_y;
                last_cmd = 0;
            }
            _ => {}
        }
    }
    (x0, y0)
}

fn emit_ellipse(d: &mut Vec<u8>, cx: f64, cy: f64, rx: f64, ry: f64, reverse: bool) {
    // Four cubic quarters; k places the control points.
    const K: f64 = 0.552_284_75;
    const PTS: [(f64, f64); 4] = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)];
    let order: [usize; 5] = if reverse { [0, 3, 2, 1, 0] } else { [0, 1, 2, 3, 0] };
    let sgn = if reverse { -1.0 } else { 1.0 };
    d.push(b'M');
    push_pair(d, to_centi(cx + PTS[0].0 * rx), to_centi(cy + PTS[0].1 * ry));
    d.push(b'C');
    for (i, w) in order.windows(2).enumerate() {
        let (a, b) = (PTS[w[0]], PTS[w[1]]);
        let c1 = (a.0 - sgn * a.1 * K, a.1 + sgn * a.0 * K);
        let c2 = (b.0 + sgn * b.1 * K, b.1 - sgn * b.0 * K);
        if i == 0 {
            push_pair(d, to_centi(cx + c1.0 * rx), to_centi(cy + c1.1 * ry));
        } else {
            push_pair_sep(d, to_centi(cx + c1.0 * rx), to_centi(cy + c1.1 * ry));
        }
        push_pair_sep(d, to_centi(cx + c2.0 * rx), to_centi(cy + c2.1 * ry));
        push_pair_sep(d, to_centi(cx + b.0 * rx), to_centi(cy + b.1 * ry));
    }
    d.push(b'Z');
}

#[inline]
fn push_pair(d: &mut Vec<u8>, x: i32, y: i32) {
    push_centi(d, x, false);
    push_centi(d, y, true);
}

#[inline]
fn push_pair_sep(d: &mut Vec<u8>, x: i32, y: i32) {
    push_centi(d, x, true);
    push_centi(d, y, true);
}

/// Writes `n` (hundredths of a pixel) without trailing zeros. Omits the separator space before
/// a negative sign, which SVG path syntax allows.
#[inline]
fn push_centi(d: &mut Vec<u8>, n: i32, sep: bool) {
    if n < 0 {
        d.push(b'-');
    } else if sep {
        d.push(b' ');
    }
    let a = n.unsigned_abs();
    let int = a / 100;
    let frac = (a % 100) as usize;
    if int != 0 || frac == 0 {
        if int < 10 {
            d.push(b'0' + int as u8);
        } else if int < 100 {
            let idx = (int as usize) * 2;
            d.push(DIGIT_PAIRS[idx]);
            d.push(DIGIT_PAIRS[idx + 1]);
        } else if int < 10_000 {
            let hi = (int / 100) as usize;
            let lo = (int % 100) as usize;
            if hi < 10 {
                d.push(b'0' + hi as u8);
            } else {
                d.push(DIGIT_PAIRS[hi * 2]);
                d.push(DIGIT_PAIRS[hi * 2 + 1]);
            }
            d.push(DIGIT_PAIRS[lo * 2]);
            d.push(DIGIT_PAIRS[lo * 2 + 1]);
        } else {
            push_u32_large(d, int);
        }
    }
    if frac != 0 {
        d.push(b'.');
        if frac.is_multiple_of(10) {
            d.push(b'0' + (frac / 10) as u8);
        } else {
            let idx = frac * 2;
            d.push(DIGIT_PAIRS[idx]);
            d.push(DIGIT_PAIRS[idx + 1]);
        }
    }
}

#[cold]
fn push_u32_large(d: &mut Vec<u8>, mut v: u32) {
    let mut buf = [0u8; 10];
    let mut i = buf.len();
    while v > 0 {
        i -= 1;
        buf[i] = b'0' + (v % 10) as u8;
        v /= 10;
    }
    d.extend_from_slice(&buf[i..]);
}
