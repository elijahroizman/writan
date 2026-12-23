//! East Asian vertical text (`vert="eaVert"`): the text is laid out and turned like any that runs
//! down the page, and the characters of East Asian writing then stand upright in it.

use office_engine::display::{r, Item};
use office_engine::para::{Ctx, StyleId};

/// Whether a character stands upright in vertical text (Unicode's Vertical_Orientation), leaving
/// out brackets, dashes and the long vowel mark, which turn with the line.
fn stands(c: char) -> bool {
    match c {
        '\u{3008}'..='\u{3011}' | '\u{3014}'..='\u{301F}' | '\u{3030}' | '\u{30A0}' | '\u{30FC}' => false,
        '\u{FF08}' | '\u{FF09}' | '\u{FF0D}' | '\u{FF1A}'..='\u{FF1E}' | '\u{FF3B}' | '\u{FF3D}' | '\u{FF3F}' | '\u{FF5B}'..='\u{FF60}' => {
            false
        }
        '\u{2E80}'..='\u{A4CF}' | '\u{A960}'..='\u{A97F}' | '\u{AC00}'..='\u{D7FF}' | '\u{F900}'..='\u{FAFF}' => c != '\u{3000}',
        '\u{FF01}'..='\u{FF60}' | '\u{FFE0}'..='\u{FFE6}' | '\u{1F200}'..='\u{1F2FF}' | '\u{20000}'..='\u{3FFFD}' => true,
        _ => false,
    }
}

/// Turns the upright characters in `items` back by a quarter, each in its own place.
pub fn stand(ctx: &mut Ctx, items: Vec<Item>) -> Vec<Item> {
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        match item {
            Item::Group { x, y, w, h, rot, fh, fv, clip, id, items } => {
                out.push(Item::Group { x, y, w, h, rot, fh, fv, clip, id, items: stand(ctx, items) })
            }
            // The text's shadow.
            Item::Layer(mut l) => {
                l.items = stand(ctx, l.items);
                out.push(Item::Layer(l));
            }
            Item::Text { x, y, s, text, ws, link, rtl: false, .. } if text.contains(stands) => {
                let style = StyleId(s);
                let em = ctx.styles.get(style).full_px;
                let mut at = x;
                let mut from = 0;
                while from < text.len() {
                    let rest = &text[from..];
                    let first = rest.chars().next().unwrap_or_default();
                    let len = if stands(first) { first.len_utf8() } else { rest.find(stands).unwrap_or(rest.len()) };
                    let part = &rest[..len];
                    let width = ctx.width(style, part) + ws * part.matches(' ').count() as f64;
                    let piece = |x: f64, y: f64, ws: f64| Item::Text {
                        x: r(x),
                        y: r(y),
                        w: r(width),
                        s,
                        text: part.to_string(),
                        ws,
                        link: link.clone(),
                        rtl: false,
                    };
                    out.push(if stands(first) {
                        // A character's middle is 0.38 em above its baseline. In vertical text a comma or
                        // full stop is at the top right of its square, not the bottom left.
                        let off = if matches!(first, '\u{3001}' | '\u{3002}' | '\u{FF0C}' | '\u{FF0E}') { em * 0.6 } else { 0.0 };
                        Item::Group {
                            x: r(at + (width - em) / 2.0),
                            y: r(y - em * 0.88),
                            w: r(em),
                            h: r(em),
                            rot: 270.0,
                            fh: false,
                            fv: false,
                            clip: false,
                            id: None,
                            items: vec![piece((em - width) / 2.0 + off, em * 0.88 - off, 0.0)],
                        }
                    } else {
                        piece(at, y, ws)
                    });
                    at += width;
                    from += len;
                }
            }
            other => out.push(other),
        }
    }
    out
}
