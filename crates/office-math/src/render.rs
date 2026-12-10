//! Draws a layout as SVG path data: glyph outlines from the font, rules as rectangles and lines
//! as thin quadrilaterals, so a page, an SVG and a PDF all fill the same shapes.

use std::fmt::Write as _;

use crate::font::{font, Seg};
use crate::layout::{Layout, Prim};

/// A layout's drawing as SVG path data with its origin at the left end of the baseline, one
/// path per run of one colour, in paint order. `None` is the text colour.
pub fn paths(l: &Layout) -> Vec<(Option<u32>, String)> {
    paths_scaled(l, 1.0)
}

/// [`paths`] with everything `k` times as big.
pub fn paths_scaled(l: &Layout, k: f64) -> Vec<(Option<u32>, String)> {
    let mut out: Vec<(Option<u32>, String)> = Vec::new();
    let Some(f) = font() else { return out };
    for p in &l.prims {
        let color = match p {
            Prim::Glyph { color, .. } | Prim::Rect { color, .. } | Prim::Line { color, .. } | Prim::Ellipse { color, .. } => *color,
        };
        // Runs of one colour share a path; a new run keeps paint order (a coloured box under text).
        let d = match out.last_mut().filter(|(c, _)| *c == color) {
            Some((_, d)) => d,
            None => {
                out.push((color, String::new()));
                &mut out.last_mut().unwrap().1
            }
        };
        let mut p = p.clone();
        if k != 1.0 {
            scale(&mut p, k);
        }
        match p {
            Prim::Glyph { x, y, gid, scale, .. } => f.with_glyph(gid, |segs, _| glyph(d, segs, x, y, scale)),
            Prim::Rect { x, y, w, h, .. } => {
                d.push('M');
                pair(d, x, y);
                d.push('H');
                num(d, x + w);
                d.push('V');
                num(d, y + h);
                d.push('H');
                num(d, x);
                d.push('Z');
            }
            Prim::Line { x1, y1, x2, y2, width, .. } => {
                let (dx, dy) = (x2 - x1, y2 - y1);
                let len = (dx * dx + dy * dy).sqrt().max(1e-6);
                let (nx, ny) = (-dy / len * width / 2.0, dx / len * width / 2.0);
                d.push('M');
                pair(d, x1 + nx, y1 + ny);
                d.push('L');
                pair(d, x2 + nx, y2 + ny);
                d.push('L');
                pair(d, x2 - nx, y2 - ny);
                d.push('L');
                pair(d, x1 - nx, y1 - ny);
                d.push('Z');
            }
            Prim::Ellipse { cx, cy, rx, ry, width, .. } => {
                // Outer ellipse one way round and inner the other, so it fills as a ring.
                ellipse(d, cx, cy, rx + width / 2.0, ry + width / 2.0, false);
                ellipse(d, cx, cy, (rx - width / 2.0).max(0.0), (ry - width / 2.0).max(0.0), true);
            }
        }
    }
    out
}

/// A standalone SVG of the layout drawn in `color` (any SVG colour: `#1E40AF`, `currentColor`),
/// with `pad` pixels round the ink. Answers the SVG, its width and height in pixels, and its
/// depth: how far its bottom edge is below the baseline, for lining it up with text.
pub fn svg(l: &Layout, color: &str, pad: f64) -> (String, f64, f64, f64) {
    let [x0, y0, x1, y1] = l.ink;
    let left = x0.min(0.0) - pad;
    let top = y0.min(-l.ascent) - pad;
    let right = x1.max(l.width) + pad;
    let bottom = y1.max(l.descent) + pad;
    let (w, h) = (right - left, bottom - top);
    let mut s = String::with_capacity(256);
    let _ = write!(
        s,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}" viewBox="{} {} {} {}">"#,
        r(w),
        r(h),
        r(left),
        r(top),
        r(w),
        r(h)
    );
    for (c, d) in paths(l) {
        match c {
            Some(c) => {
                let _ = write!(s, "<path fill=\"#{c:06X}\" d=\"{d}\"/>");
            }
            None => {
                let _ = write!(s, "<path fill=\"{}\" d=\"{d}\"/>", color.replace(['"', '<', '&'], ""));
            }
        }
    }
    s.push_str("</svg>");
    (s, r(w), r(h), r(bottom))
}

fn scale(p: &mut Prim, k: f64) {
    match p {
        Prim::Glyph { x, y, scale, .. } => {
            *x *= k;
            *y *= k;
            *scale *= k;
        }
        Prim::Rect { x, y, w, h, .. } => {
            *x *= k;
            *y *= k;
            *w *= k;
            *h *= k;
        }
        Prim::Line { x1, y1, x2, y2, width, .. } => {
            *x1 *= k;
            *y1 *= k;
            *x2 *= k;
            *y2 *= k;
            *width *= k;
        }
        Prim::Ellipse { cx, cy, rx, ry, width, .. } => {
            *cx *= k;
            *cy *= k;
            *rx *= k;
            *ry *= k;
            *width *= k;
        }
    }
}

fn r(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn glyph(d: &mut String, segs: &[Seg], x: f64, y: f64, s: f64) {
    let px = |v: f32| x + v as f64 * s;
    let py = |v: f32| y - v as f64 * s;
    for seg in segs {
        match *seg {
            Seg::Move(a, b) => {
                d.push('M');
                pair(d, px(a), py(b));
            }
            Seg::Line(a, b) => {
                d.push('L');
                pair(d, px(a), py(b));
            }
            Seg::Quad(a, b, c, e) => {
                d.push('Q');
                pair(d, px(a), py(b));
                d.push(' ');
                pair(d, px(c), py(e));
            }
            Seg::Cubic(a, b, c, e, g, h) => {
                d.push('C');
                pair(d, px(a), py(b));
                d.push(' ');
                pair(d, px(c), py(e));
                d.push(' ');
                pair(d, px(g), py(h));
            }
            Seg::Close => d.push('Z'),
        }
    }
}

fn ellipse(d: &mut String, cx: f64, cy: f64, rx: f64, ry: f64, reverse: bool) {
    // Four cubic quarters; k places the control points.
    const K: f64 = 0.552_284_75;
    let pts: [(f64, f64); 4] = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)];
    let order: Vec<usize> = if reverse { vec![0, 3, 2, 1, 0] } else { vec![0, 1, 2, 3, 0] };
    d.push('M');
    pair(d, cx + pts[0].0 * rx, cy + pts[0].1 * ry);
    for w in order.windows(2) {
        let (a, b) = (pts[w[0]], pts[w[1]]);
        // The tangent at a point (cos, sin) runs along (-sin, cos), turned by the direction.
        let sgn = if reverse { -1.0 } else { 1.0 };
        let c1 = (a.0 - sgn * a.1 * K, a.1 + sgn * a.0 * K);
        let c2 = (b.0 + sgn * b.1 * K, b.1 - sgn * b.0 * K);
        d.push('C');
        pair(d, cx + c1.0 * rx, cy + c1.1 * ry);
        d.push(' ');
        pair(d, cx + c2.0 * rx, cy + c2.1 * ry);
        d.push(' ');
        pair(d, cx + b.0 * rx, cy + b.1 * ry);
    }
    d.push('Z');
}

fn pair(d: &mut String, x: f64, y: f64) {
    num(d, x);
    d.push(' ');
    num(d, y);
}

/// Writes a number rounded to hundredths, without trailing zeros.
fn num(d: &mut String, v: f64) {
    let n = (v * 100.0).round() as i64;
    if n < 0 {
        d.push('-');
    }
    let a = n.unsigned_abs();
    let _ = write!(d, "{}", a / 100);
    let frac = a % 100;
    if frac != 0 {
        if frac.is_multiple_of(10) {
            let _ = write!(d, ".{}", frac / 10);
        } else {
            let _ = write!(d, ".{:02}", frac);
        }
    }
}
