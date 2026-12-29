//! Direct HTML rendering of display lists inside Rust/WASM, avoiding JSON display-list
//! serialization, `JSON.parse`, intermediate JS item objects, and JS string concatenation on
//! the DOM paint hot path while preserving byte-for-byte HTML escaping and geometry parity with
//! `src/engine/paint.ts`.

use std::fmt::Write as _;

use crate::display::{Item, Layer};
use crate::measure::{Measure, Measurer};
use crate::para::{StyleId, Styles};
use crate::style::SMALL_CAPS_SCALE;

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
    /// Text filled with this layer's `ink`, which leaves this much room around its line.
    Ink(&'a Layer, &'a str, f64),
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
                let (ascent, shift, scale) = if (*s as usize) < styles.len() {
                    let id = StyleId(*s);
                    let ascent = measure.metrics(host, styles.font(id)).drawn;
                    let shift = (styles.get(id).baseline_shift() * 100.0).round() / 100.0;
                    (ascent, shift, styles.get(id).scale)
                } else {
                    (0.0, 0.0, 1.0)
                };
                let mut at = [*x, *y - ascent - shift];
                if let Role::Ink(_, _, past) = role {
                    // The ink shows in the text's own box, so that has room for what reaches past it.
                    at = at.map(|v| v - past);
                }
                let href = link.as_deref().filter(|l| !l.is_empty());
                out.push_str("<span class=\"");
                out.push_str(prefix);
                let _ = write!(out, "{s}");
                if href.is_some() {
                    out.push_str(" ln");
                }
                out.push_str("\" style=\"left:");
                push_num(out, at[0]);
                out.push_str("px;top:");
                push_num(out, at[1]);
                out.push_str("px");
                if *ws != 0.0 {
                    out.push_str(";word-spacing:");
                    // The spaces aren't stretched with the letters.
                    push_num(out, *ws / scale);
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
                if let Role::Ink(l, css, past) = role {
                    put(out, ";box-sizing:content-box;padding:~px;color:transparent;background:", &[past], &[]);
                    if let (Some(behind), Some(d)) = (&l.behind, &l.path) {
                        let [behind, front] = [behind, css].map(|c| c.replace('#', "%23"));
                        let size = l.tile;
                        put(out, SVG, &[size; 2], &[]);
                        put(out, "%3Cpath fill=%22^%22 d=%22M0 0H~V~H0Z%22/%3E", &[size; 2], &[&behind]);
                        put(
                            out,
                            "%3Cpath fill=%22^%22 d=%22^%22/%3E%3C/svg%3E') ~px ~px/~px ~px",
                            &[past - at[0], past - at[1], size, size],
                            &[&front, d],
                        );
                    } else {
                        put(out, "^ ~px ~px/~px ~px no-repeat", &[-at[0], -at[1], l.w, l.h], &[css]);
                    }
                    out.push_str(";-webkit-background-clip:text");
                }
                out.push('"');
                if let Some(href) = href {
                    out.push_str(" data-link=\"");
                    push_esc(out, href);
                    out.push('"');
                }
                out.push('>');
                // Emoji's own colors don't follow the text's: they'd be clear too, or show in the shadow. So they're solid
                // over their outline, and only an outline in a shadow.
                let look = match role {
                    Role::Ink(..) => "color:#000",
                    Role::Tint(_) => "-webkit-text-fill-color:transparent;-webkit-text-stroke:0;text-shadow:0 0 currentcolor",
                    _ => "",
                };
                let style = ((*s as usize) < styles.len()).then(|| styles.get(StyleId(*s)));
                if style.is_some_and(|s| s.small_caps && !s.caps) {
                    // At the size they were measured at. CSS's own (`font-variant`) rounds it to whole pixels, or uses the
                    // font's small capitals, which are other widths. paint.ts does the same.
                    for (part, small) in crate::style::by_case(text) {
                        if small {
                            put(
                                out,
                                "<span style=\"font-size:~%;text-transform:uppercase\">^</span>",
                                &[SMALL_CAPS_SCALE * 100.0],
                                &[part],
                            );
                        } else {
                            push_esc(out, part);
                        }
                    }
                // Emoji have a character past U+2000, whose first byte is this or more.
                } else if look.is_empty() || (*s as usize) >= styles.len() || text.bytes().all(|b| b < 0xe2) {
                    push_esc(out, text);
                } else {
                    for (i, part) in host.colored(measure.font(styles.font(StyleId(*s))), text).iter().enumerate() {
                        if i % 2 == 0 {
                            push_esc(out, part);
                        } else {
                            put(out, "<span style=\"^\">^</span>", &[], &[look, part]);
                        }
                    }
                }
                out.push_str("</span>");
            }
            Item::Rect { x, y, w, h, fill } => {
                let class = if role == Role::Line { " ik" } else { "" };
                put(out, "<div class=\"rc^\" style=\"left:~px;top:~px;width:~px;height:~px", &[*x, *y, *w, *h], &[class]);
                if let Some(bg) = fill.as_deref().filter(|f| !f.is_empty()) {
                    put(out, ";background:^", &[], &[bg]);
                }
                out.push_str("\"></div>");
            }
            Item::Line { x1, y1, x2, y2, color, w, dash } => {
                // A border has only CSS's dashes. DrawingML's are drawn as SVG.
                let border = match *dash {
                    "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset" | "none" | "hidden" => Some(*dash),
                    _ => dashes(dash).is_empty().then_some("solid"),
                };
                // CSS draws a double line thinner than this as one.
                let w = &if border == Some("double") { w.max(3.0) } else { *w };
                if let Some(dash) = border.filter(|_| (*y1 - *y2).abs() < 0.01) {
                    let at = [x1.min(*x2), *y1 - *w / 2.0, (*x2 - *x1).abs(), *w];
                    put(out, "<div class=\"ln-h\" style=\"left:~px;top:~px;width:~px;border-top:~px ^ ^\"></div>", &at, &[dash, color]);
                } else if let Some(dash) = border.filter(|_| (*x1 - *x2).abs() < 0.01) {
                    let at = [*x1 - *w / 2.0, y1.min(*y2), (*y2 - *y1).abs(), *w];
                    put(out, "<div class=\"ln-v\" style=\"left:~px;top:~px;height:~px;border-left:~px ^ ^\"></div>", &at, &[dash, color]);
                } else {
                    let line = "<svg class=\"pa\"><line x1=\"~\" y1=\"~\" x2=\"~\" y2=\"~\" stroke=\"^\" stroke-width=\"~\"";
                    put(out, line, &[*x1, *y1, *x2, *y2, *w], &[color]);
                    push_dashes(out, dash, *w, "\"");
                    out.push_str("/></svg>");
                }
            }
            Item::Image { x, y, w, h, media: media_id, crop, .. } if role.tint().is_some() => {
                // The color, where the picture isn't clear.
                let (Some(src), Some(tint)) = (media(media_id), role.tint()) else { continue };
                let [l, t, r, b] = crop.unwrap_or_default();
                let (iw, ih) = (*w / (1.0 - l - r).max(0.01), *h / (1.0 - t - b).max(0.01));
                put(
                    out,
                    "<div class=\"rc\" style=\"left:~px;top:~px;width:~px;height:~px;-webkit-mask:url('^') ~px ~px/~px ~px no-repeat;background:^\"></div>",
                    &[*x, *y, *w, *h, -l * iw, -t * ih, iw, ih],
                    &[&src, tint],
                );
            }
            Item::Image { x, y, w, h, media: media_id, crop, id } => {
                let src = media(media_id);
                let missing = if src.is_some() { "" } else { " missing" };
                put(out, "<div class=\"im^\" style=\"left:~px;top:~px;width:~px;height:~px\"", &[*x, *y, *w, *h], &[missing]);
                if let Some(id) = id.as_deref().filter(|s| !s.is_empty()) {
                    put(out, " data-id=\"^\"", &[], &[id]);
                }
                out.push('>');
                if let Some(src) = src {
                    let [l, t, r, b] = crop.unwrap_or_default();
                    let (iw, ih) = (*w / (1.0 - l - r).max(0.01), *h / (1.0 - t - b).max(0.01));
                    let img = "<img src=\"^\" draggable=\"false\" style=\"left:~px;top:~px;width:~px;height:~px\" alt=\"\">";
                    put(out, img, &[-l * iw, -t * ih, iw, ih], &[&src]);
                }
                out.push_str("</div>");
            }
            Item::Path { x, y, d, fill, stroke, sw, dash, ink } => {
                let own = |c: &'_ Option<String>| c.as_deref().map(|c| role.tint().unwrap_or(c).to_string());
                let (fill, stroke) = (own(fill), own(stroke));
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
                push_dashes(out, dash, *sw, "\"");
                out.push_str("/></svg>");
            }
            Item::Group { x, y, w, h, rot, fh, fv, clip, id, items: children } => {
                let clip = if *clip { " clip" } else { "" };
                let dim = if id.as_deref() == Some("hf-dim") { " dim" } else { "" };
                put(out, "<div class=\"gr^^\" style=\"left:~px;top:~px;width:~px;height:~px", &[*x, *y, *w, *h], &[clip, dim]);
                if *rot != 0.0 || *fh || *fv {
                    out.push_str(";transform:");
                    if *rot != 0.0 {
                        put(out, "rotate(~deg)", &[*rot], &[]);
                    }
                    if *fh || *fv {
                        let flip = |f: bool| if f { -1.0 } else { 1.0 };
                        put(out, if *rot != 0.0 { " scale(~,~)" } else { "scale(~,~)" }, &[flip(*fh), flip(*fv)], &[]);
                    }
                }
                out.push('"');
                if let Some(id) = id.as_deref().filter(|s| !s.is_empty()) {
                    put(out, " data-id=\"^\"", &[], &[id]);
                }
                out.push('>');
                write_items(children, role, prefix, styles, measure, host, media, out);
                out.push_str("</div>");
            }
            Item::Tile { x, y, w, h, media: media_id, tx, ty, tw, th } => {
                let src = media(media_id);
                put(
                    out,
                    "<div class=\"im^\" style=\"left:~px;top:~px;width:~px;height:~px",
                    &[*x, *y, *w, *h],
                    &[if src.is_some() { "" } else { " missing" }],
                );
                if let Some(src) = src {
                    put(out, ";background:url('^') ~px ~px/~px ~px", &[*tx, *ty, *tw, *th], &[&src]);
                }
                out.push_str("\"></div>");
            }
            Item::Layer(l) if l.tint.is_some() && l.blur > 0.0 && l.items.iter().all(|i| matches!(i, Item::Path { .. })) => {
                cast(out, l, host.box_shadows(), media)
            }
            Item::Layer(l) => {
                put(out, "<div class=\"gr\" style=\"left:~px;top:~px;width:~px;height:~px", &[l.x, l.y, l.w, l.h], &[]);
                push_layer(out, l);
                out.push_str("\">");
                let role = match &l.tint {
                    Some(tint) => Role::Tint(tint),
                    None if role.tint().is_some() => role,
                    None if l.ink.is_some() => l.ink.as_ref().map_or(role, |(css, past)| Role::Ink(l, css, *past)),
                    None if l.line && role == Role::Own => Role::Line,
                    None => role,
                };
                write_items(&l.items, role, prefix, styles, measure, host, media, out);
                out.push_str("</div>");
            }
        }
    }
}

/// Dashes and gaps in turn, in line widths: DrawingML's presets, and CSS's two for a line that isn't a
/// border. As src/engine/dashes.ts has them, and `set_dash` in crates/office-pdf/src/writer.rs.
fn dashes(dash: &str) -> &'static [f64] {
    match dash {
        "dash" => &[4.0, 3.0],
        "lgDash" => &[8.0, 3.0],
        "dashDot" => &[4.0, 3.0, 1.0, 3.0],
        "lgDashDot" => &[8.0, 3.0, 1.0, 3.0],
        "lgDashDotDot" => &[8.0, 3.0, 1.0, 3.0, 1.0, 3.0],
        "dot" => &[1.0, 3.0],
        "sysDash" => &[3.0, 1.0],
        "sysDot" => &[1.0, 1.0],
        "sysDashDot" => &[3.0, 1.0, 1.0, 1.0],
        "sysDashDotDot" => &[3.0, 1.0, 1.0, 1.0, 1.0, 1.0],
        "dashed" => &[3.0, 2.0],
        "dotted" => &[1.0, 1.0],
        _ => &[],
    }
}

/// The dashes of a line `width` wide, as an attribute in quotes `q`. SVG draws a line with no width
/// given 1 wide.
fn push_dashes(out: &mut String, dash: &str, width: f64, q: &str) {
    let lengths = dashes(dash);
    if lengths.is_empty() {
        return;
    }
    let width = if width == 0.0 { 1.0 } else { width };
    out.push_str(" stroke-dasharray=");
    out.push_str(q);
    for (i, length) in lengths.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        push_num(out, length * width);
    }
    out.push_str(q);
}

/// Writes `text` with the next of `numbers` for each `~` and the next of `strings`, escaped, for each
/// `^`. Each use is much smaller than pushing the pieces one by one, which is what text and paths, most
/// of what's drawn, still do.
#[inline(never)]
pub fn put(out: &mut String, text: &str, numbers: &[f64], strings: &[&str]) {
    let (mut numbers, mut strings) = (numbers.iter(), strings.iter());
    let mut from = 0;
    for (i, b) in text.bytes().enumerate() {
        if b != b'~' && b != b'^' {
            continue;
        }
        out.push_str(&text[from..i]);
        from = i + 1;
        if b == b'~' {
            number(out, numbers.next().copied().unwrap_or(0.0));
        } else {
            escaped(out, strings.next().unwrap_or(&""));
        }
    }
    out.push_str(&text[from..]);
}

#[inline(never)]
fn number(out: &mut String, v: f64) {
    push_num(out, v);
}

#[inline(never)]
fn escaped(out: &mut String, s: &str) {
    push_esc(out, s);
}

/// An SVG picture in a style, as the start of what draws it.
const SVG: &str = "url('data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22 width=%22~%22 height=%22~%22%3E";

/// What a layer does to its items, in CSS. Nothing here refers to an element by id: a slide's HTML
/// is in the page several times (the slide, its thumbnail, a hidden tab's), and a hidden copy's
/// gradient or clip path would be the one found.
fn push_layer(out: &mut String, l: &Layer) {
    if let Some(alpha) = l.alpha {
        put(out, ";opacity:~", &[alpha], &[]);
    }
    push_matrix(out, l, 0.0);
    if l.blur > 0.0 {
        put(out, ";filter:blur(~px)", &[l.blur], &[]);
    }
    if let Some([angle, from, solid, to, clear]) = l.fade {
        let numbers = [angle, solid, from * 100.0, clear, to * 100.0];
        put(out, ";-webkit-mask:linear-gradient(~deg,rgba(0,0,0,~) ~%,rgba(0,0,0,~) ~%)", &numbers, &[]);
        return;
    }
    let Some(d) = l.path.as_deref().filter(|_| l.behind.is_none()) else { return };
    let (w, h) = if l.tile > 0.0 { (l.tile, l.tile) } else { (l.w, l.h) };
    if l.tile > 0.0 || l.soft > 0.0 || l.sw > 0.0 {
        out.push_str(";-webkit-mask:");
        put(out, SVG, &[w, h], &[]);
    }
    if l.tile > 0.0 {
        put(out, "%3Cpath d=%22^%22/%3E%3C/svg%3E') 0 0/~px ~px", &[w, h], &[d]);
    } else if l.soft > 0.0 {
        // The outline drawn in by half of that far, then blurred out to it. (Chromium prints a line at the edge of
        // the box, where there's nothing left of it.)
        put(
            out,
            "%3Cfilter id=%22f%22%3E%3CfeGaussianBlur stdDeviation=%22~%22/%3E%3C/filter%3E%3Cmask id=%22m%22%3E%3Cpath fill=%22%23fff%22 stroke=%22%23000%22 stroke-width=%22~%22 d=%22^%22/%3E%3C/mask%3E%3Cg filter=%22url(%23f)%22%3E%3Cpath mask=%22url(%23m)%22 fill=%22%23fff%22 d=%22^%22/%3E%3C/g%3E%3C/svg%3E') 0 0/~px ~px no-repeat;clip-path:inset(1px)",
            &[l.soft / 4.0, l.soft, w, h],
            &[d, d],
        );
    } else if l.sw > 0.0 {
        put(out, "%3Cpath fill=%22none%22 stroke=%22%23fff%22 stroke-width=%22~%22", &[l.sw], &[]);
        push_dashes(out, l.dash, l.sw, "%22");
        put(out, " d=%22^%22/%3E%3C/svg%3E') 0 0/~px ~px no-repeat", &[w, h], &[d]);
    } else {
        put(out, ";clip-path:path('^')", &[], &[d]);
    }
}

/// A layer's matrix, about the point `past` in from its element's corner both ways.
fn push_matrix(out: &mut String, l: &Layer, past: f64) {
    let Some(m) = l.m else { return };
    put(
        out,
        if past > 0.0 { ";transform-origin:~px ~px;transform:matrix(" } else { ";transform-origin:0 0;transform:matrix(" },
        &[past; 2],
        &[],
    );
    for (i, v) in m.iter().enumerate() {
        // A share of the size needs more than hundredths.
        let _ = write!(out, "{}{}", if i > 0 { "," } else { "" }, (v * 1e4).round() / 1e4 + 0.0);
    }
    out.push(')');
}

/// A shadow or glow of outlines alone, which most are: a box's own shadow, or a picture of the
/// outlines blurred. Chromium draws both fast, but each picture takes it memory.
/// WebKit without a graphics card, which is how it is on some Linux computers, draws only pictures
/// fast: a box's is one `media` makes (src/engine/shadows.ts), and SVG is the next best.
fn cast(out: &mut String, l: &Layer, box_shadows: bool, media: &mut dyn FnMut(&str) -> Option<String>) {
    let round = l.round.filter(|_| box_shadows);
    // Room for the blur on each side.
    let past = (l.blur * 3.0).ceil() + 1.0;
    let (w, h) = (l.w + 2.0 * past, l.h + 2.0 * past);
    // The style sheets place what's in a `gr`.
    let class = if round.is_some() { "gr" } else { "rc" };
    put(out, "<div class=\"^\" style=\"left:~px;top:~px;width:~px;height:~px", &[l.x - past, l.y - past, w, h], &[class]);
    push_matrix(out, l, past);
    let tint = l.tint.as_deref().unwrap_or("#000000");
    let alpha = l.alpha.unwrap_or(1.0);
    if let Some([inset, rx, ry]) = round {
        // CSS leaves a shadow out where its box is, so the box is out of sight on the left. How solid
        // the shadow is is in its color, as `opacity` would have it drawn apart first.
        let (at, side) = (past + inset, 2.0 * inset);
        let a = (alpha * 255.0).round() as u8;
        let clear: String = [a >> 4, a & 15].iter().map(|d| char::from(b"0123456789abcdef"[*d as usize])).collect();
        put(
            out,
            ";overflow:hidden\"><div class=\"rc\" style=\"left:~px;top:~px;width:~px;height:~px;border-radius:~px/~px;box-shadow:~px 0 ~px;color:^^\"></div></div>",
            &[at - w, at, l.w - side, l.h - side, rx, ry, w, 2.0 * l.blur],
            &[tint, &clear],
        );
        return;
    }
    if let Some([inset, rx, ry]) = l.round {
        let inset = past + inset;
        // How far each corner's curve and blur reach. Between them it's the same all along.
        let [cx, cy] = [rx, ry].map(|v| (inset + v + 3.0 * l.blur).ceil());
        let nine = w >= 2.0 * cx && h >= 2.0 * cy;
        let [pw, ph] = if nine { [2.5 * cx, 2.5 * cy] } else { [w, h] };
        let mut id = String::new();
        put(&mut id, "shadow:^,~,~,~,~,~,~,~", &[alpha, pw, ph, inset, rx, ry, l.blur], &[tint.trim_start_matches('#')]);
        if let Some(url) = media(&id) {
            if nine {
                put(
                    out,
                    ";box-sizing:border-box;border:solid transparent;border-width:~px ~px;border-image:url('^#^') 40% fill\"></div>",
                    &[cy, cx],
                    &[&url, &id],
                );
            } else {
                put(out, ";background:url('^#^') 0 0/100% 100%\"></div>", &[], &[&url, &id]);
            }
            return;
        }
    }
    out.push_str(";background:");
    put(out, SVG, &[w, h], &[]);
    put(
        out,
        "%3Cfilter id=%22f%22 filterUnits=%22userSpaceOnUse%22 x=%22~%22 y=%22~%22 width=%22~%22 height=%22~%22%3E%3CfeGaussianBlur stdDeviation=%22~%22/%3E%3C/filter%3E%3Cg filter=%22url(%23f)%22 transform=%22translate(~ ~)%22 stroke-linejoin=%22round%22 ^opacity=%22~%22 fill=%22currentColor%22 color=%22%23^%22%3E",
        &[-past, -past, w, h, l.blur, past, past, alpha],
        // One rectangle needs no drawing apart first either.
        &[if l.round.is_some() { "fill-" } else { "" }, tint.trim_start_matches('#')],
    );
    if let Some([inset, rx, ry]) = l.round {
        let side = 2.0 * inset;
        put(
            out,
            "%3Crect x=%22~%22 y=%22~%22 width=%22~%22 height=%22~%22 rx=%22~%22 ry=%22~%22/%3E",
            &[inset, inset, l.w - side, l.h - side, rx, ry],
            &[],
        );
    }
    for item in l.items.iter().filter(|_| l.round.is_none()) {
        let Item::Path { x, y, d, fill, stroke, sw, dash, .. } = item else { continue };
        put(out, "%3Cpath transform=%22translate(~ ~)%22 d=%22^%22", &[*x, *y], &[d]);
        if fill.is_none() {
            out.push_str(" fill=%22none%22");
        }
        if stroke.is_some() {
            put(out, " stroke=%22currentColor%22 stroke-width=%22~%22", &[*sw], &[]);
            push_dashes(out, dash, *sw, "%22");
        }
        out.push_str("/%3E");
    }
    put(out, "%3C/g%3E%3C/svg%3E') 0 0/~px ~px no-repeat\"></div>", &[w, h], &[]);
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
    let (mut digits, mut at, mut rest) = ([0u8; 20], 20, int_part);
    while rest > 0 || at == 20 {
        at -= 1;
        digits[at] = b'0' + (rest % 10) as u8;
        rest /= 10;
    }
    digits[at..].iter().for_each(|d| out.push(char::from(*d)));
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
        assert_eq!(fmt(0.5), "0.5");
        assert_eq!(fmt(-9_007_199_254.75), "-9007199254.75");
        assert_eq!(fmt(12.3), "12.3");
        assert_eq!(fmt(12.346), "12.35");
        assert_eq!(fmt(-12.346), "-12.35");
        assert_eq!(fmt(-0.05), "-0.05");
        assert_eq!(fmt(f64::NAN), "0");
        // Value just below half a hundredth must round down like JS `Math.round`, not up.
        assert_eq!(fmt((0.5_f64 - f64::EPSILON / 4.0) / 100.0), "0");
    }

    #[test]
    fn small_capitals_are_drawn_at_the_size_they_were_measured_at() {
        let (mut measure, mut styles) = (Measure::new(), Styles::new());
        let props = office_core::model::RunProps { small_caps: Some(true), ..Default::default() };
        let black = |_: &_| office_core::drawing::Rgba { rgb: office_core::drawing::Rgb::BLACK, alpha: 1.0 };
        let s = styles.add(&mut measure, crate::style::TextStyle::from_props(&props, 10.0, &black)).0;
        let items = [Item::Text { x: 0.0, y: 0.0, w: 9.0, s, text: "R&d É é".into(), ws: 0.0, link: None, rtl: false }];
        let mut host = crate::measure::FixedMeasurer::default();
        let html = render_items_html(&items, "w", &styles, &mut measure, &mut host, &mut |_| None);
        let small = |t: &str| format!("<span style=\"font-size:70%;text-transform:uppercase\">{t}</span>");
        assert!(html.ends_with(&format!("\">R&amp;{} É {}</span>", small("d"), small("é"))), "{html}");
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
                    Item::Text { x: 0.0, y: 239.1, w: 10.0, s: 1, text: "cast😀".into(), ws: 0.0, link: None, rtl: false },
                    Item::Image { x: 1.0, y: 2.0, w: 80.0, h: 50.0, media: "m1".into(), crop: Some([0.2, 0.0, 0.0, 0.0]), id: None },
                ],
                ..Default::default()
            })),
            Item::Layer(Box::new(Layer {
                x: 1.0,
                w: 9.0,
                h: 9.0,
                tint: Some("#abcdef".into()),
                blur: 2.5,
                alpha: Some(0.4),
                m: Some([1.0, 0.0, 0.0, 1.0, 3.0, 4.0]),
                items: vec![
                    Item::Path {
                        x: 0.0,
                        y: 0.0,
                        d: "M0 0L9 9".into(),
                        fill: Some("#111".into()),
                        stroke: None,
                        sw: 0.0,
                        dash: "solid",
                        ink: false,
                    },
                    Item::Path {
                        x: 1.0,
                        y: 2.0,
                        d: "M0 0".into(),
                        fill: None,
                        stroke: Some("#111".into()),
                        sw: 1.5,
                        dash: "dash",
                        ink: false,
                    },
                ],
                ..Default::default()
            })),
            Item::Layer(Box::new(Layer {
                x: 2.0,
                w: 90.0,
                h: 40.5,
                tint: Some("#abcdef".into()),
                blur: 1.78,
                alpha: Some(0.4),
                round: Some([0.67, 8.67, 6.67]),
                m: Some([1.02, 0.0, 0.0, 1.0, 3.0, 4.0]),
                ..Default::default()
            })),
            Item::Layer(Box::new(Layer {
                w: 90.0,
                h: 40.0,
                ink: Some(("linear-gradient(90deg,#fff 10%,#000 90%)".into(), 9.0)),
                items: vec![Item::Text { x: 9.0, y: 29.1, w: 10.0, s: 1, text: "in😀&k".into(), ws: 0.0, link: None, rtl: false }],
                ..Default::default()
            })),
            Item::Layer(Box::new(Layer {
                w: 90.0,
                h: 40.0,
                ink: Some(("#f00".into(), 9.0)),
                behind: Some("rgba(0, 0, 255, 0.5)".into()),
                path: Some("M0 0H1V1H0Z".into()),
                tile: 32.0,
                items: vec![Item::Text { x: 12.0, y: 29.1, w: 10.0, s: 1, text: "dots".into(), ws: 0.0, link: None, rtl: false }],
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
            // As tests/properties/frontend.test.mjs has it.
            fn colored(&mut self, _font: &crate::measure::Font, text: &str) -> Vec<String> {
                text.replace('😀', "\0😀\0").split('\0').map(String::from).collect()
            }
            fn metrics(&mut self, font: &crate::measure::Font) -> crate::measure::Metrics {
                if font.size == 1000 {
                    crate::measure::Metrics { ascent: 12.5, descent: 3.0, gap: 0.0, drawn: 12.5 }
                } else {
                    crate::measure::Metrics { ascent: 6.375, descent: 2.0, gap: 0.0, drawn: 6.375 }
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
            raise: 0.0,
            scale: 1.0,
            outline: false,
            line: None,
            stroke: None,
            shadows: Vec::new(),
            shadow: None,
            look: 0,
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
        assert!(html.contains("stroke-dasharray=\"2 6\""));
        assert!(html.contains("<div class=\"gr clip dim\" style=\"left:1px;top:2px;width:3px;height:4px;transform:rotate(45deg) scale(-1,1)\" data-id=\"hf-dim\"><div class=\"rc\" style=\"left:0px;top:0px;width:1px;height:1px\"></div></div>"));
        assert!(html.contains(
            "<div class=\"im\" style=\"left:1px;top:2px;width:30px;height:40px;background:url('blob:ok') -5px 0px/10px 8px\"></div>"
        ));
        assert!(html.contains("<div class=\"gr\" style=\"left:1px;top:2px;width:3px;height:4px;clip-path:path('M0 0L3 4Z')\"><div class=\"rc\" style=\"left:0px;top:0px;width:3px;height:4px;background:linear-gradient(90deg,#fff,#000)\"></div></div>"));
        assert!(html.contains("<div class=\"gr\" style=\"left:0px;top:0px;width:3px;height:4px;opacity:0.5;-webkit-mask:url('data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22 width=%223%22 height=%224%22%3E%3Cpath fill=%22none%22 stroke=%22%23fff%22 stroke-width=%221.5%22 stroke-dasharray=%226 4.5%22 d=%22M0 0L3 4%22/%3E%3C/svg%3E') 0 0/3px 4px no-repeat\"><div class=\"rc ik\" style=\"left:0px;top:0px;width:3px;height:4px;background:#123456\"></div></div>"));
        // As tests/properties/frontend.test.mjs has them from paint.ts.
        assert!(html.contains(EFFECTS), "{html}");
        let boxed = items.iter().find_map(|i| if let Item::Layer(l) = i { l.round.map(|_| l) } else { None }).unwrap();
        let mut picture = String::new();
        cast(&mut picture, boxed, false, &mut |_| None);
        assert_eq!(picture, BOX_PICTURE);
        // Its picture is only of the corners, unless there's nothing between them.
        let mut asked = Vec::new();
        let mut made = |l: &Layer| {
            let mut out = String::new();
            cast(&mut out, l, false, &mut |id| {
                asked.push(id.to_string());
                Some("blob:s".into())
            });
            out
        };
        assert_eq!(made(boxed), BOX_MADE);
        assert_eq!(made(&Layer { h: 20.0, ..(**boxed).clone() }), BOX_MADE_WHOLE);
        assert_eq!(asked, ["shadow:abcdef,0.4,55,50,7.67,8.67,6.67,1.78", "shadow:abcdef,0.4,104,34,7.67,8.67,6.67,1.78"]);
    }

    #[test]
    fn dashes_grow_with_the_line() {
        let presets = [
            "dash",
            "lgDash",
            "dashDot",
            "lgDashDot",
            "lgDashDotDot",
            "dot",
            "sysDash",
            "sysDot",
            "sysDashDot",
            "sysDashDotDot",
            "dashed",
            "dotted",
        ];
        let line = |y2: f64, w: f64, dash| Item::Line { x1: 0.0, y1: 0.0, x2: 9.0, y2, color: "#000".into(), w, dash };
        // Slanted, as a level "dashed" or "dotted" one is a border.
        let mut items: Vec<_> = presets.map(|dash| line(9.0, 1.33, dash)).into();
        items.extend([line(0.0, 6.0, "dash"), line(0.0, 6.0, "dashed"), line(0.0, 2.0, "double")]);
        let (mut measure, mut host) = (Measure::new(), crate::measure::FixedMeasurer::default());
        let html = render_items_html(&items, "w0_", &Styles::default(), &mut measure, &mut host, &mut |_| None);
        // As tests/properties/frontend.test.mjs has them from paint.ts.
        assert_eq!(html, DASHED);
    }

    const DASHED: &str = concat!(
        "<svg class=\"pa\"><line x1=\"0\" y1=\"0\" x2=\"9\" y2=\"9\" stroke=\"#000\" stroke-width=\"1.33\" stroke-dasharray=\"5.32 3.99\"/></svg>",
        "<svg class=\"pa\"><line x1=\"0\" y1=\"0\" x2=\"9\" y2=\"9\" stroke=\"#000\" stroke-width=\"1.33\" stroke-dasharray=\"10.64 3.99\"/></svg>",
        "<svg class=\"pa\"><line x1=\"0\" y1=\"0\" x2=\"9\" y2=\"9\" stroke=\"#000\" stroke-width=\"1.33\" stroke-dasharray=\"5.32 3.99 1.33 3.99\"/></svg>",
        "<svg class=\"pa\"><line x1=\"0\" y1=\"0\" x2=\"9\" y2=\"9\" stroke=\"#000\" stroke-width=\"1.33\" stroke-dasharray=\"10.64 3.99 1.33 3.99\"/></svg>",
        "<svg class=\"pa\"><line x1=\"0\" y1=\"0\" x2=\"9\" y2=\"9\" stroke=\"#000\" stroke-width=\"1.33\" stroke-dasharray=\"10.64 3.99 1.33 3.99 1.33 3.99\"/></svg>",
        "<svg class=\"pa\"><line x1=\"0\" y1=\"0\" x2=\"9\" y2=\"9\" stroke=\"#000\" stroke-width=\"1.33\" stroke-dasharray=\"1.33 3.99\"/></svg>",
        "<svg class=\"pa\"><line x1=\"0\" y1=\"0\" x2=\"9\" y2=\"9\" stroke=\"#000\" stroke-width=\"1.33\" stroke-dasharray=\"3.99 1.33\"/></svg>",
        "<svg class=\"pa\"><line x1=\"0\" y1=\"0\" x2=\"9\" y2=\"9\" stroke=\"#000\" stroke-width=\"1.33\" stroke-dasharray=\"1.33 1.33\"/></svg>",
        "<svg class=\"pa\"><line x1=\"0\" y1=\"0\" x2=\"9\" y2=\"9\" stroke=\"#000\" stroke-width=\"1.33\" stroke-dasharray=\"3.99 1.33 1.33 1.33\"/></svg>",
        "<svg class=\"pa\"><line x1=\"0\" y1=\"0\" x2=\"9\" y2=\"9\" stroke=\"#000\" stroke-width=\"1.33\" stroke-dasharray=\"3.99 1.33 1.33 1.33 1.33 1.33\"/></svg>",
        "<svg class=\"pa\"><line x1=\"0\" y1=\"0\" x2=\"9\" y2=\"9\" stroke=\"#000\" stroke-width=\"1.33\" stroke-dasharray=\"3.99 2.66\"/></svg>",
        "<svg class=\"pa\"><line x1=\"0\" y1=\"0\" x2=\"9\" y2=\"9\" stroke=\"#000\" stroke-width=\"1.33\" stroke-dasharray=\"1.33 1.33\"/></svg>",
        "<svg class=\"pa\"><line x1=\"0\" y1=\"0\" x2=\"9\" y2=\"0\" stroke=\"#000\" stroke-width=\"6\" stroke-dasharray=\"24 18\"/></svg>",
        "<div class=\"ln-h\" style=\"left:0px;top:-3px;width:9px;border-top:6px dashed #000\"></div>",
        "<div class=\"ln-h\" style=\"left:0px;top:-1.5px;width:9px;border-top:3px double #000\"></div>",
    );

    const BOX_MADE: &str = concat!(
        "<div class=\"rc\" style=\"left:-5px;top:-7px;width:104px;height:54.5px;transform-origin:7px 7px;transform:matrix(1.02,0,0,1,3,4);box-sizing:border-box;border:solid transparent;border-width:20px 22px;",
        "border-image:url('blob:s#shadow:abcdef,0.4,55,50,7.67,8.67,6.67,1.78') 40% fill\"></div>",
    );
    const BOX_MADE_WHOLE: &str = concat!(
        "<div class=\"rc\" style=\"left:-5px;top:-7px;width:104px;height:34px;transform-origin:7px 7px;transform:matrix(1.02,0,0,1,3,4);",
        "background:url('blob:s#shadow:abcdef,0.4,104,34,7.67,8.67,6.67,1.78') 0 0/100% 100%\"></div>",
    );
    const BOX_PICTURE: &str = concat!(
        "<div class=\"rc\" style=\"left:-5px;top:-7px;width:104px;height:54.5px;transform-origin:7px 7px;transform:matrix(1.02,0,0,1,3,4);background:url('data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22 width=%22104%22 height=%2254.5%22%3E",
        "%3Cfilter id=%22f%22 filterUnits=%22userSpaceOnUse%22 x=%22-7%22 y=%22-7%22 width=%22104%22 height=%2254.5%22%3E%3CfeGaussianBlur stdDeviation=%221.78%22/%3E%3C/filter%3E%3Cg filter=%22url(%23f)%22 transform=%22translate(7 7)%22 stroke-linejoin=%22round%22 fill-opacity=%220.4%22 fill=%22currentColor%22 color=%22%23abcdef%22%3E",
        "%3Crect x=%220.67%22 y=%220.67%22 width=%2288.66%22 height=%2239.16%22 rx=%228.67%22 ry=%226.67%22/%3E%3C/g%3E%3C/svg%3E') 0 0/104px 54.5px no-repeat\"></div>",
    );

    const EFFECTS: &str = concat!(
        "<div class=\"gr\" style=\"left:0px;top:0px;width:9px;height:9px;transform-origin:0 0;transform:matrix(1.02,0,0,1,3,4);filter:blur(2.5px)\">",
        "<svg class=\"pa\" style=\"left:0px;top:0px\"><path class=\"sh\" fill=\"#abcdef\" d=\"M0 0L9 9\" stroke=\"none\"/></svg>",
        "<span class=\"w0_1\" style=\"left:0px;top:229.86px;color:#abcdef;background:none\">cast<span style=\"-webkit-text-fill-color:transparent;-webkit-text-stroke:0;text-shadow:0 0 currentcolor\">😀</span></span>",
        "<div class=\"rc\" style=\"left:1px;top:2px;width:80px;height:50px;-webkit-mask:url('blob:ok') -20px 0px/100px 50px no-repeat;background:#abcdef\"></div></div>",
        "<div class=\"rc\" style=\"left:-8px;top:-9px;width:27px;height:27px;transform-origin:9px 9px;transform:matrix(1,0,0,1,3,4);background:url('data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22 width=%2227%22 height=%2227%22%3E",
        "%3Cfilter id=%22f%22 filterUnits=%22userSpaceOnUse%22 x=%22-9%22 y=%22-9%22 width=%2227%22 height=%2227%22%3E%3CfeGaussianBlur stdDeviation=%222.5%22/%3E%3C/filter%3E%3Cg filter=%22url(%23f)%22 transform=%22translate(9 9)%22 stroke-linejoin=%22round%22 opacity=%220.4%22 fill=%22currentColor%22 color=%22%23abcdef%22%3E",
        "%3Cpath transform=%22translate(0 0)%22 d=%22M0 0L9 9%22/%3E%3Cpath transform=%22translate(1 2)%22 d=%22M0 0%22 fill=%22none%22 stroke=%22currentColor%22 stroke-width=%221.5%22 stroke-dasharray=%226 4.5%22/%3E",
        "%3C/g%3E%3C/svg%3E') 0 0/27px 27px no-repeat\"></div>",
        "<div class=\"gr\" style=\"left:-5px;top:-7px;width:104px;height:54.5px;transform-origin:7px 7px;transform:matrix(1.02,0,0,1,3,4);overflow:hidden\">",
        "<div class=\"rc\" style=\"left:-96.33px;top:7.67px;width:88.66px;height:39.16px;border-radius:8.67px/6.67px;box-shadow:104px 0 3.56px;color:#abcdef66\"></div></div>",
        "<div class=\"gr\" style=\"left:0px;top:0px;width:90px;height:40px\"><span class=\"w0_1\" style=\"left:0px;top:10.87px;box-sizing:content-box;padding:9px;color:transparent;",
        "background:linear-gradient(90deg,#fff 10%,#000 90%) 0px -10.87px/90px 40px no-repeat;-webkit-background-clip:text\">in<span style=\"color:#000\">😀</span>&amp;k</span></div>",
        "<div class=\"gr\" style=\"left:0px;top:0px;width:90px;height:40px\"><span class=\"w0_1\" style=\"left:3px;top:10.87px;box-sizing:content-box;padding:9px;color:transparent;",
        "background:url('data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22 width=%2232%22 height=%2232%22%3E%3Cpath fill=%22rgba(0, 0, 255, 0.5)%22 d=%22M0 0H32V32H0Z%22/%3E",
        "%3Cpath fill=%22%23f00%22 d=%22M0 0H1V1H0Z%22/%3E%3C/svg%3E') 6px -1.87px/32px 32px;-webkit-background-clip:text\">dots</span></div>",
        "<div class=\"gr\" style=\"left:0px;top:0px;width:9px;height:9px;-webkit-mask:url('data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22 width=%228%22 height=%228%22%3E%3Cpath d=%22M0 0H1V1H0Z%22/%3E%3C/svg%3E') 0 0/8px 8px\"></div>",
        "<div class=\"gr\" style=\"left:0px;top:0px;width:9px;height:9px;-webkit-mask:linear-gradient(0deg,rgba(0,0,0,0.5) 0%,rgba(0,0,0,0) 35%)\"></div>",
        "<div class=\"gr\" style=\"left:0px;top:0px;width:9px;height:9px;-webkit-mask:url('data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22 width=%229%22 height=%229%22%3E",
        "%3Cfilter id=%22f%22%3E%3CfeGaussianBlur stdDeviation=%222%22/%3E%3C/filter%3E%3Cmask id=%22m%22%3E%3Cpath fill=%22%23fff%22 stroke=%22%23000%22 stroke-width=%228%22 d=%22M0 0L9 9Z%22/%3E%3C/mask%3E",
        "%3Cg filter=%22url(%23f)%22%3E%3Cpath mask=%22url(%23m)%22 fill=%22%23fff%22 d=%22M0 0L9 9Z%22/%3E%3C/g%3E%3C/svg%3E') 0 0/9px 9px no-repeat;clip-path:inset(1px)\"></div>",
    );
}
