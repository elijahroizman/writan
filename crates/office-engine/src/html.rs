//! Direct HTML rendering of display lists inside Rust/WASM, avoiding JSON display-list
//! serialization, `JSON.parse`, intermediate JS item objects, and JS string concatenation on
//! the DOM paint hot path while preserving byte-for-byte HTML escaping and geometry parity with
//! `src/engine/paint.ts`.

use std::fmt::Write as _;

use crate::display::{Item, Layer};
use crate::measure::{Measure, Measurer};
use crate::para::{StyleId, Styles};

/// Renders `items` directly to an escaped HTML fragment matching `itemsHtml()` in `src/engine/paint.ts`.
/// Font metrics are read lazily from `measure`'s O(1) cache only for styles actually drawn,
/// avoiding O(total_styles) work per paint and invalidating automatically on `measure.clear()`.
pub fn render_items_html<F>(
    items: &[Item],
    prefix: &str,
    styles: &Styles,
    measure: &mut Measure,
    host: &mut dyn Measurer,
    media: &mut F,
) -> String
where
    F: FnMut(&str) -> Option<String>,
{
    let mut out = String::with_capacity(items.len().saturating_mul(96));
    write_items(items, Role::Own, prefix, styles, measure, host, media, &mut out);
    out
}

/// What items are part of, which decides how their colors are written.
#[derive(Copy, Clone, PartialEq)]
enum Role<'a> {
    /// Themselves: in their own colors.
    Own,
    /// A line: a rectangle's color says it's one, so a dark page turns it light as it does other
    /// lines (pageColors.ts).
    Line,
    /// A shadow or a glow, all of it in this color.
    Tint(&'a str),
}

impl<'a> Role<'a> {
    fn tint(self) -> Option<&'a str> {
        match self {
            Role::Tint(c) => Some(c),
            _ => None,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn write_items<F>(
    items: &[Item],
    role: Role<'_>,
    prefix: &str,
    styles: &Styles,
    measure: &mut Measure,
    host: &mut dyn Measurer,
    media: &mut F,
    out: &mut String,
) where
    F: FnMut(&str) -> Option<String>,
{
    for it in items {
        match it {
            Item::Text { x, y, s, text, ws, link, rtl, .. } => {
                let (ascent, shift) = if (*s as usize) < styles.len() {
                    let id = StyleId(*s);
                    let ascent = measure.metrics(host, styles.font(id)).ascent;
                    let shift = (styles.get(id).baseline_shift() * 100.0).round() / 100.0;
                    (ascent, shift)
                } else {
                    (0.0, 0.0)
                };
                let top = *y - ascent - shift;
                let href = link.as_deref().filter(|l| !l.is_empty());
                out.push_str("<span class=\"");
                out.push_str(prefix);
                let _ = write!(out, "{s}");
                if href.is_some() {
                    out.push_str(" ln");
                }
                out.push_str("\" style=\"left:");
                push_num(out, *x);
                out.push_str("px;top:");
                push_num(out, top);
                out.push_str("px");
                if *ws != 0.0 {
                    out.push_str(";word-spacing:");
                    push_num(out, *ws);
                    out.push_str("px");
                }
                if *rtl {
                    out.push_str(";direction:rtl");
                }
                if let Some(tint) = role.tint() {
                    out.push_str(";color:");
                    push_esc(out, tint);
                    out.push_str(";background:none");
                }
                out.push('"');
                if let Some(href) = href {
                    out.push_str(" data-link=\"");
                    push_esc(out, href);
                    out.push('"');
                }
                out.push('>');
                push_esc(out, text);
                out.push_str("</span>");
            }
            Item::Rect { x, y, w, h, fill } => {
                out.push_str(if role == Role::Line { "<div class=\"rc ik\" style=\"left:" } else { "<div class=\"rc\" style=\"left:" });
                push_num(out, *x);
                out.push_str("px;top:");
                push_num(out, *y);
                out.push_str("px;width:");
                push_num(out, *w);
                out.push_str("px;height:");
                push_num(out, *h);
                out.push_str("px");
                if let Some(bg) = fill.as_deref().filter(|f| !f.is_empty()) {
                    out.push_str(";background:");
                    push_esc(out, bg);
                }
                out.push_str("\"></div>");
            }
            Item::Line { x1, y1, x2, y2, color, w, dash } => {
                let dash = match *dash {
                    "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset" | "none" | "hidden" => *dash,
                    _ => "solid",
                };
                if (*y1 - *y2).abs() < 0.01 {
                    let x = x1.min(*x2);
                    out.push_str("<div class=\"ln-h\" style=\"left:");
                    push_num(out, x);
                    out.push_str("px;top:");
                    push_num(out, *y1 - *w / 2.0);
                    out.push_str("px;width:");
                    push_num(out, (*x2 - *x1).abs());
                    out.push_str("px;border-top:");
                    push_num(out, *w);
                    out.push_str("px ");
                    out.push_str(dash);
                    out.push(' ');
                    push_esc(out, color);
                    out.push_str("\"></div>");
                } else if (*x1 - *x2).abs() < 0.01 {
                    let y = y1.min(*y2);
                    out.push_str("<div class=\"ln-v\" style=\"left:");
                    push_num(out, *x1 - *w / 2.0);
                    out.push_str("px;top:");
                    push_num(out, y);
                    out.push_str("px;height:");
                    push_num(out, (*y2 - *y1).abs());
                    out.push_str("px;border-left:");
                    push_num(out, *w);
                    out.push_str("px ");
                    out.push_str(dash);
                    out.push(' ');
                    push_esc(out, color);
                    out.push_str("\"></div>");
                } else {
                    out.push_str("<svg class=\"pa\"><line x1=\"");
                    push_num(out, *x1);
                    out.push_str("\" y1=\"");
                    push_num(out, *y1);
                    out.push_str("\" x2=\"");
                    push_num(out, *x2);
                    out.push_str("\" y2=\"");
                    push_num(out, *y2);
                    out.push_str("\" stroke=\"");
                    push_esc(out, color);
                    out.push_str("\" stroke-width=\"");
                    push_num(out, *w);
                    out.push_str("\"/></svg>");
                }
            }
            Item::Image { x, y, w, h, media: media_id, crop, .. } if role.tint().is_some() => {
                // The color, where the picture isn't clear.
                let (Some(src), Some(tint)) = (media(media_id), role.tint()) else { continue };
                let [l, t, r, b] = crop.unwrap_or([0.0, 0.0, 0.0, 0.0]);
                let iw = *w / (1.0 - l - r).max(0.01);
                let ih = *h / (1.0 - t - b).max(0.01);
                out.push_str("<div class=\"rc\" style=\"left:");
                push_num(out, *x);
                out.push_str("px;top:");
                push_num(out, *y);
                out.push_str("px;width:");
                push_num(out, *w);
                out.push_str("px;height:");
                push_num(out, *h);
                out.push_str("px;-webkit-mask:url('");
                push_esc(out, &src);
                out.push_str("') ");
                push_num(out, -l * iw);
                out.push_str("px ");
                push_num(out, -t * ih);
                out.push_str("px/");
                push_num(out, iw);
                out.push_str("px ");
                push_num(out, ih);
                out.push_str("px no-repeat;background:");
                push_esc(out, tint);
                out.push_str("\"></div>");
            }
            Item::Image { x, y, w, h, media: media_id, crop, id } => {
                let src = media(media_id);
                out.push_str(if src.is_some() { "<div class=\"im\" style=\"left:" } else { "<div class=\"im missing\" style=\"left:" });
                push_num(out, *x);
                out.push_str("px;top:");
                push_num(out, *y);
                out.push_str("px;width:");
                push_num(out, *w);
                out.push_str("px;height:");
                push_num(out, *h);
                out.push_str("px\"");
                if let Some(obj_id) = id.as_deref().filter(|s| !s.is_empty()) {
                    out.push_str(" data-id=\"");
                    push_esc(out, obj_id);
                    out.push('"');
                }
                out.push('>');
                if let Some(src) = src {
                    let [l, t, r, b] = crop.unwrap_or([0.0, 0.0, 0.0, 0.0]);
                    let iw = *w / (1.0 - l - r).max(0.01);
                    let ih = *h / (1.0 - t - b).max(0.01);
                    out.push_str("<img src=\"");
                    push_esc(out, &src);
                    out.push_str("\" draggable=\"false\" style=\"left:");
                    push_num(out, -l * iw);
                    out.push_str("px;top:");
                    push_num(out, -t * ih);
                    out.push_str("px;width:");
                    push_num(out, iw);
                    out.push_str("px;height:");
                    push_num(out, ih);
                    out.push_str("px\" alt=\"\">");
                }
                out.push_str("</div>");
            }
            Item::Path { x, y, d, fill, stroke, sw, dash, ink } => {
                let own = |c: &'_ Option<String>| c.as_deref().map(|c| role.tint().unwrap_or(c).to_string());
                let (fill, stroke) = (own(fill), own(stroke));
                let dash_attr = match *dash {
                    "dash" | "dashed" => " stroke-dasharray=\"6 4\"",
                    "dot" | "sysDot" | "dotted" => " stroke-dasharray=\"1.5 3\"",
                    _ => "",
                };
                out.push_str("<svg class=\"pa\" style=\"left:");
                push_num(out, *x);
                out.push_str("px;top:");
                push_num(out, *y);
                if role.tint().is_some() {
                    // A line's shadow is a shadow, which a dark page doesn't turn light.
                    out.push_str("px\"><path class=\"sh\" fill=\"");
                    push_esc(out, fill.as_deref().unwrap_or("none"));
                    out.push_str("\" d=\"");
                    push_esc(out, d);
                } else if *ink {
                    // A path drawn as text says so before its fill, for dark pages (pageColors.ts).
                    out.push_str("px\"><path class=\"ik\" fill=\"");
                    push_esc(out, fill.as_deref().unwrap_or("none"));
                    out.push_str("\" d=\"");
                    push_esc(out, d);
                } else {
                    out.push_str("px\"><path d=\"");
                    push_esc(out, d);
                    out.push_str("\" fill=\"");
                    push_esc(out, fill.as_deref().unwrap_or("none"));
                }
                out.push_str("\" stroke=\"");
                push_esc(out, stroke.as_deref().unwrap_or("none"));
                out.push('"');
                if *sw != 0.0 {
                    out.push_str(" stroke-width=\"");
                    push_num(out, *sw);
                    out.push('"');
                }
                out.push_str(dash_attr);
                out.push_str("/></svg>");
            }
            Item::Group { x, y, w, h, rot, fh, fv, clip, id, items: children } => {
                out.push_str("<div class=\"gr");
                if *clip {
                    out.push_str(" clip");
                }
                if id.as_deref() == Some("hf-dim") {
                    out.push_str(" dim");
                }
                out.push_str("\" style=\"left:");
                push_num(out, *x);
                out.push_str("px;top:");
                push_num(out, *y);
                out.push_str("px;width:");
                push_num(out, *w);
                out.push_str("px;height:");
                push_num(out, *h);
                out.push_str("px");
                if *rot != 0.0 || *fh || *fv {
                    out.push_str(";transform:");
                    if *rot != 0.0 {
                        out.push_str("rotate(");
                        push_num(out, *rot);
                        out.push_str("deg)");
                        if *fh || *fv {
                            out.push(' ');
                        }
                    }
                    if *fh || *fv {
                        out.push_str("scale(");
                        out.push_str(if *fh { "-1" } else { "1" });
                        out.push(',');
                        out.push_str(if *fv { "-1" } else { "1" });
                        out.push(')');
                    }
                }
                out.push('"');
                if let Some(gid) = id.as_deref().filter(|s| !s.is_empty()) {
                    out.push_str(" data-id=\"");
                    push_esc(out, gid);
                    out.push('"');
                }
                out.push('>');
                write_items(children, role, prefix, styles, measure, host, media, out);
                out.push_str("</div>");
            }
            Item::Tile { x, y, w, h, media: media_id, tx, ty, tw, th } => {
                let src = media(media_id);
                out.push_str(if src.is_some() { "<div class=\"im\" style=\"left:" } else { "<div class=\"im missing\" style=\"left:" });
                push_num(out, *x);
                out.push_str("px;top:");
                push_num(out, *y);
                out.push_str("px;width:");
                push_num(out, *w);
                out.push_str("px;height:");
                push_num(out, *h);
                out.push_str("px");
                if let Some(src) = src {
                    out.push_str(";background:url('");
                    push_esc(out, &src);
                    out.push_str("') ");
                    push_num(out, *tx);
                    out.push_str("px ");
                    push_num(out, *ty);
                    out.push_str("px/");
                    push_num(out, *tw);
                    out.push_str("px ");
                    push_num(out, *th);
                    out.push_str("px");
                }
                out.push_str("\"></div>");
            }
            Item::Layer(l) => {
                out.push_str("<div class=\"gr\" style=\"left:");
                push_num(out, l.x);
                out.push_str("px;top:");
                push_num(out, l.y);
                out.push_str("px;width:");
                push_num(out, l.w);
                out.push_str("px;height:");
                push_num(out, l.h);
                out.push_str("px");
                push_layer(out, l);
                out.push_str("\">");
                let role = match &l.tint {
                    Some(tint) => Role::Tint(tint),
                    None if l.line && role == Role::Own => Role::Line,
                    None => role,
                };
                write_items(&l.items, role, prefix, styles, measure, host, media, out);
                out.push_str("</div>");
            }
        }
    }
}

/// A path's dashes, as an attribute in quotes `q`.
fn dash_attr(dash: &str, q: &str) -> String {
    match dash {
        "dash" | "dashed" => format!(" stroke-dasharray={q}6 4{q}"),
        "dot" | "sysDot" | "dotted" => format!(" stroke-dasharray={q}1.5 3{q}"),
        _ => String::new(),
    }
}

/// What a layer does to its items, in CSS. Nothing here refers to an element by id: a slide's HTML
/// is in the page several times (the slide, its thumbnail, a hidden tab's), and a hidden copy's
/// gradient or clip path would be the one found.
fn push_layer(out: &mut String, l: &Layer) {
    if let Some(alpha) = l.alpha {
        out.push_str(";opacity:");
        push_num(out, alpha);
    }
    if let Some(m) = l.m {
        out.push_str(";transform-origin:0 0;transform:matrix(");
        for (i, v) in m.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            // A share of the size needs more than hundredths.
            let _ = write!(out, "{}", (v * 1e4).round() / 1e4 + 0.0);
        }
        out.push(')');
    }
    if l.blur > 0.0 {
        out.push_str(";filter:blur(");
        push_num(out, l.blur);
        out.push_str("px)");
    }
    if let Some([angle, from, solid, to, clear]) = l.fade {
        out.push_str(";-webkit-mask:linear-gradient(");
        push_num(out, angle);
        for (at, alpha) in [(from, solid), (to, clear)] {
            out.push_str(if at == from && alpha == solid { "deg,rgba(0,0,0," } else { ",rgba(0,0,0," });
            push_num(out, alpha);
            out.push_str(") ");
            push_num(out, at * 100.0);
            out.push('%');
        }
        out.push(')');
        return;
    }
    let Some(d) = l.path.as_deref() else { return };
    if l.tile > 0.0 {
        out.push_str(";-webkit-mask:url('data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22 width=%22");
        push_num(out, l.tile);
        out.push_str("%22 height=%22");
        push_num(out, l.tile);
        out.push_str("%22%3E%3Cpath d=%22");
        push_esc(out, d);
        out.push_str("%22/%3E%3C/svg%3E') 0 0/");
        push_num(out, l.tile);
        out.push_str("px ");
        push_num(out, l.tile);
        out.push_str("px");
        return;
    }
    if l.soft > 0.0 {
        // The outline drawn in by half of that far, then blurred out to it.
        push_mask(out, l, |out| {
            out.push_str("%3Cfilter id=%22f%22%3E%3CfeGaussianBlur stdDeviation=%22");
            push_num(out, l.soft / 4.0);
            out.push_str("%22/%3E%3C/filter%3E%3Cmask id=%22m%22%3E%3Cpath fill=%22%23fff%22 stroke=%22%23000%22 stroke-width=%22");
            push_num(out, l.soft);
            out.push_str("%22 d=%22");
            push_esc(out, d);
            out.push_str("%22/%3E%3C/mask%3E%3Cg filter=%22url(%23f)%22%3E%3Cpath mask=%22url(%23m)%22 fill=%22%23fff%22 d=%22");
            push_esc(out, d);
            out.push_str("%22/%3E%3C/g%3E");
        });
    } else if l.sw > 0.0 {
        push_mask(out, l, |out| {
            out.push_str("%3Cpath fill=%22none%22 stroke=%22%23fff%22 stroke-width=%22");
            push_num(out, l.sw);
            out.push_str("%22");
            out.push_str(&dash_attr(l.dash, "%22"));
            out.push_str(" d=%22");
            push_esc(out, d);
            out.push_str("%22/%3E");
        });
    } else {
        out.push_str(";clip-path:path('");
        push_esc(out, d);
        out.push_str("')");
    }
}

/// A mask over a layer, drawn as SVG.
fn push_mask(out: &mut String, l: &Layer, draw: impl FnOnce(&mut String)) {
    out.push_str(";-webkit-mask:url('data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22 width=%22");
    push_num(out, l.w);
    out.push_str("%22 height=%22");
    push_num(out, l.h);
    out.push_str("%22%3E");
    draw(out);
    out.push_str("%3C/svg%3E') 0 0/");
    push_num(out, l.w);
    out.push_str("px ");
    push_num(out, l.h);
    out.push_str("px no-repeat");
}

/// Escapes `&`, `<`, `>`, and `"` for HTML text and double-quoted attribute values.
#[inline]
fn push_esc(out: &mut String, s: &str) {
    let bytes = s.as_bytes();
    let mut start = 0;
    for (i, &b) in bytes.iter().enumerate() {
        let rep = match b {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            _ => continue,
        };
        if i > start {
            out.push_str(&s[start..i]);
        }
        out.push_str(rep);
        start = i + 1;
    }
    if start < s.len() {
        out.push_str(&s[start..]);
    }
}

/// Formats `v` rounded to hundredths of a pixel, matching JS `(Math.round(v * 100) / 100).toString()`.
#[inline]
fn push_num(out: &mut String, v: f64) {
    if !v.is_finite() {
        out.push('0');
        return;
    }
    // Exact ECMAScript `Math.round(x)`: avoid `(x + 0.5).floor()` rounding `0.5 - 1 ULP` up.
    let x = v * 100.0;
    let fl = x.floor();
    let scaled_f = if x - fl >= 0.5 { fl + 1.0 } else { fl };
    if scaled_f.abs() > 9.0e15 {
        let _ = write!(out, "{}", scaled_f / 100.0);
        return;
    }
    let scaled = scaled_f as i64;
    if scaled == 0 {
        out.push('0');
        return;
    }
    let abs = scaled.unsigned_abs();
    if scaled < 0 {
        out.push('-');
    }
    let int_part = abs / 100;
    let frac = (abs % 100) as u8;
    let _ = write!(out, "{int_part}");
    if frac != 0 {
        out.push('.');
        let d1 = b'0' + (frac / 10);
        let d2 = b'0' + (frac % 10);
        out.push(d1 as char);
        if d2 != b'0' {
            out.push(d2 as char);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_hundredths_like_js() {
        let fmt = |v: f64| {
            let mut s = String::new();
            push_num(&mut s, v);
            s
        };
        assert_eq!(fmt(0.0), "0");
        assert_eq!(fmt(-0.001), "0");
        assert_eq!(fmt(12.0), "12");
        assert_eq!(fmt(12.3), "12.3");
        assert_eq!(fmt(12.346), "12.35");
        assert_eq!(fmt(-12.346), "-12.35");
        assert_eq!(fmt(-0.05), "-0.05");
        assert_eq!(fmt(f64::NAN), "0");
        // Value just below half a hundredth must round down like JS `Math.round`, not up.
        assert_eq!(fmt((0.5_f64 - f64::EPSILON / 4.0) / 100.0), "0");
    }

    #[test]
    fn renders_all_item_kinds_and_escapes_xss() {
        let items = vec![
            Item::Text {
                x: 10.25,
                y: 25.0,
                w: 50.0,
                s: 0,
                text: "<script>&\"hi\"</script>".into(),
                ws: 1.5,
                link: Some("https://a.test/?x=1&y=\"2\"".into()),
                rtl: true,
            },
            Item::Text { x: 0.0, y: 239.1, w: 10.0, s: 1, text: "empty-link".into(), ws: 0.0, link: Some(String::new()), rtl: false },
            Item::Rect { x: 1.0, y: 2.0, w: 30.0, h: 40.0, fill: Some("#fff".into()) },
            Item::Line { x1: 0.0, y1: 10.0, x2: 100.0, y2: 10.0, color: "#000".into(), w: 2.0, dash: "dashed" },
            Item::Line { x1: 10.0, y1: 0.0, x2: 10.0, y2: 50.0, color: "#000".into(), w: 1.0, dash: "bad;evil" },
            Item::Line { x1: 0.0, y1: 0.0, x2: 10.0, y2: 10.0, color: "#f00".into(), w: 1.5, dash: "solid" },
            Item::Image { x: 5.0, y: 6.0, w: 100.0, h: 50.0, media: "m1".into(), crop: Some([0.1, 0.0, 0.1, 0.0]), id: Some("i1".into()) },
            Item::Image { x: 5.0, y: 6.0, w: 20.0, h: 20.0, media: "missing".into(), crop: None, id: None },
            Item::Path {
                x: 0.0,
                y: 0.0,
                d: "M0 0L10 10".into(),
                fill: None,
                stroke: Some("#111".into()),
                sw: 2.0,
                dash: "dot",
                ink: false,
            },
            Item::Group {
                x: 1.0,
                y: 2.0,
                w: 3.0,
                h: 4.0,
                rot: 45.0,
                fh: true,
                fv: false,
                clip: true,
                id: Some("hf-dim".into()),
                items: vec![Item::Rect { x: 0.0, y: 0.0, w: 1.0, h: 1.0, fill: None }],
            },
            Item::Layer(Box::new(Layer {
                w: 9.0,
                h: 9.0,
                tint: Some("#abcdef".into()),
                blur: 2.5,
                m: Some([1.02, 0.0, 0.0, 1.0, 3.0, 4.0]),
                items: vec![
                    Item::Path {
                        x: 0.0,
                        y: 0.0,
                        d: "M0 0L9 9".into(),
                        fill: Some("#000".into()),
                        stroke: None,
                        sw: 0.0,
                        dash: "solid",
                        ink: false,
                    },
                    Item::Text { x: 0.0, y: 239.1, w: 10.0, s: 1, text: "cast".into(), ws: 0.0, link: None, rtl: false },
                    Item::Image { x: 1.0, y: 2.0, w: 80.0, h: 50.0, media: "m1".into(), crop: Some([0.2, 0.0, 0.0, 0.0]), id: None },
                ],
                ..Default::default()
            })),
            Item::Layer(Box::new(Layer { w: 9.0, h: 9.0, path: Some("M0 0H1V1H0Z".into()), tile: 8.0, ..Default::default() })),
            Item::Layer(Box::new(Layer { w: 9.0, h: 9.0, fade: Some([0.0, 0.0, 0.5, 0.35, 0.0]), ..Default::default() })),
            Item::Layer(Box::new(Layer { w: 9.0, h: 9.0, path: Some("M0 0L9 9Z".into()), soft: 8.0, ..Default::default() })),
            Item::Tile { x: 1.0, y: 2.0, w: 30.0, h: 40.0, media: "m1".into(), tx: -5.0, ty: 0.0, tw: 10.0, th: 8.0 },
            Item::Layer(Box::new(Layer {
                x: 1.0,
                y: 2.0,
                w: 3.0,
                h: 4.0,
                path: Some("M0 0L3 4Z".into()),
                items: vec![Item::Rect { x: 0.0, y: 0.0, w: 3.0, h: 4.0, fill: Some("linear-gradient(90deg,#fff,#000)".into()) }],
                ..Default::default()
            })),
            Item::Layer(Box::new(Layer {
                w: 3.0,
                h: 4.0,
                path: Some("M0 0L3 4".into()),
                sw: 1.5,
                dash: "dash",
                line: true,
                alpha: Some(0.5),
                items: vec![Item::Rect { x: 0.0, y: 0.0, w: 3.0, h: 4.0, fill: Some("#123456".into()) }],
                ..Default::default()
            })),
        ];
        struct StubMeasurer;
        impl Measurer for StubMeasurer {
            fn width(&mut self, _font: &crate::measure::Font, _text: &str) -> f64 {
                0.0
            }
            fn metrics(&mut self, font: &crate::measure::Font) -> crate::measure::Metrics {
                if font.size == 1000 {
                    crate::measure::Metrics { ascent: 12.5, descent: 3.0, gap: 0.0 }
                } else {
                    crate::measure::Metrics { ascent: 6.375, descent: 2.0, gap: 0.0 }
                }
            }
        }
        let mut measure = Measure::new();
        let mut styles = Styles::new();
        let mut host = StubMeasurer;
        let base_style = |size: u32, baseline: Option<office_core::model::Baseline>, full_px: f64| crate::style::TextStyle {
            font: crate::measure::Font { family: "A".into(), bold: false, italic: false, size },
            color: office_core::drawing::Rgba { rgb: office_core::drawing::Rgb::BLACK, alpha: 1.0 },
            highlight: None,
            frame: None,
            underline: None,
            strike: None,
            baseline,
            caps: false,
            small_caps: false,
            symbols: None,
            link: false,
            full_px,
            rtl: false,
            letter_spacing: 0.0,
            shadow: None,
        };
        styles.add(&mut measure, base_style(1000, None, 10.0));
        // baseline_shift = full_px * 0.33 = 2.86 -> full_px = 2.86 / 0.33
        styles.add(&mut measure, base_style(800, Some(office_core::model::Baseline::Superscript), 2.86 / 0.33));
        let html =
            render_items_html(&items, "w0_", &styles, &mut measure, &mut host, &mut |id| (id == "m1").then(|| "blob:ok".to_string()));
        assert!(html.contains(
            "<span class=\"w0_0 ln\" style=\"left:10.25px;top:12.5px;word-spacing:1.5px;direction:rtl\" data-link=\"https://a.test/?x=1&amp;y=&quot;2&quot;\">&lt;script&gt;&amp;&quot;hi&quot;&lt;/script&gt;</span>"
        ));
        assert!(html.contains("<span class=\"w0_1\" style=\"left:0px;top:229.86px\">empty-link</span>"));
        assert!(html.contains("<div class=\"rc\" style=\"left:1px;top:2px;width:30px;height:40px;background:#fff\"></div>"));
        assert!(html.contains("<div class=\"ln-h\" style=\"left:0px;top:9px;width:100px;border-top:2px dashed #000\"></div>"));
        assert!(html.contains("<div class=\"ln-v\" style=\"left:9.5px;top:0px;height:50px;border-left:1px solid #000\"></div>"));
        assert!(html.contains("<svg class=\"pa\"><line x1=\"0\" y1=\"0\" x2=\"10\" y2=\"10\" stroke=\"#f00\" stroke-width=\"1.5\"/></svg>"));
        assert!(html.contains("<div class=\"im\" style=\"left:5px;top:6px;width:100px;height:50px\" data-id=\"i1\"><img src=\"blob:ok\" draggable=\"false\" style=\"left:-12.5px;top:0px;width:125px;height:50px\" alt=\"\"></div>"));
        assert!(html.contains("<div class=\"im missing\" style=\"left:5px;top:6px;width:20px;height:20px\"></div>"));
        assert!(html.contains("stroke-dasharray=\"1.5 3\""));
        assert!(html.contains("<div class=\"gr clip dim\" style=\"left:1px;top:2px;width:3px;height:4px;transform:rotate(45deg) scale(-1,1)\" data-id=\"hf-dim\"><div class=\"rc\" style=\"left:0px;top:0px;width:1px;height:1px\"></div></div>"));
        assert!(html.contains(
            "<div class=\"im\" style=\"left:1px;top:2px;width:30px;height:40px;background:url('blob:ok') -5px 0px/10px 8px\"></div>"
        ));
        assert!(html.contains("<div class=\"gr\" style=\"left:1px;top:2px;width:3px;height:4px;clip-path:path('M0 0L3 4Z')\"><div class=\"rc\" style=\"left:0px;top:0px;width:3px;height:4px;background:linear-gradient(90deg,#fff,#000)\"></div></div>"));
        assert!(html.contains("<div class=\"gr\" style=\"left:0px;top:0px;width:3px;height:4px;opacity:0.5;-webkit-mask:url('data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22 width=%223%22 height=%224%22%3E%3Cpath fill=%22none%22 stroke=%22%23fff%22 stroke-width=%221.5%22 stroke-dasharray=%226 4%22 d=%22M0 0L3 4%22/%3E%3C/svg%3E') 0 0/3px 4px no-repeat\"><div class=\"rc ik\" style=\"left:0px;top:0px;width:3px;height:4px;background:#123456\"></div></div>"));
        // As tests/properties/frontend.test.mjs has them from paint.ts.
        assert!(html.contains(EFFECTS), "{html}");
    }

    const EFFECTS: &str = concat!(
        "<div class=\"gr\" style=\"left:0px;top:0px;width:9px;height:9px;transform-origin:0 0;transform:matrix(1.02,0,0,1,3,4);filter:blur(2.5px)\">",
        "<svg class=\"pa\" style=\"left:0px;top:0px\"><path class=\"sh\" fill=\"#abcdef\" d=\"M0 0L9 9\" stroke=\"none\"/></svg>",
        "<span class=\"w0_1\" style=\"left:0px;top:229.86px;color:#abcdef;background:none\">cast</span>",
        "<div class=\"rc\" style=\"left:1px;top:2px;width:80px;height:50px;-webkit-mask:url('blob:ok') -20px 0px/100px 50px no-repeat;background:#abcdef\"></div></div>",
        "<div class=\"gr\" style=\"left:0px;top:0px;width:9px;height:9px;-webkit-mask:url('data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22 width=%228%22 height=%228%22%3E%3Cpath d=%22M0 0H1V1H0Z%22/%3E%3C/svg%3E') 0 0/8px 8px\"></div>",
        "<div class=\"gr\" style=\"left:0px;top:0px;width:9px;height:9px;-webkit-mask:linear-gradient(0deg,rgba(0,0,0,0.5) 0%,rgba(0,0,0,0) 35%)\"></div>",
        "<div class=\"gr\" style=\"left:0px;top:0px;width:9px;height:9px;-webkit-mask:url('data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22 width=%229%22 height=%229%22%3E",
        "%3Cfilter id=%22f%22%3E%3CfeGaussianBlur stdDeviation=%222%22/%3E%3C/filter%3E%3Cmask id=%22m%22%3E%3Cpath fill=%22%23fff%22 stroke=%22%23000%22 stroke-width=%228%22 d=%22M0 0L9 9Z%22/%3E%3C/mask%3E",
        "%3Cg filter=%22url(%23f)%22%3E%3Cpath mask=%22url(%23m)%22 fill=%22%23fff%22 d=%22M0 0L9 9Z%22/%3E%3C/g%3E%3C/svg%3E') 0 0/9px 9px no-repeat\"></div>",
    );
}
