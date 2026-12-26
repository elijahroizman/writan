//! Roughly how much room text takes, for what Word wants to know before it has laid anything out: how
//! tall a header is, or a text box that grows with its text.

use std::collections::HashMap;

use crate::word::model::{Block, Doc, Inline, LineHeight};

/// The height of blocks in a space this wide, in twips. `styles` is where each style is, by its id.
pub fn height(doc: &Doc, styles: &HashMap<String, usize>, blocks: &[Block], width: i32) -> i32 {
    let mut out = 0i64;
    for b in blocks {
        out += match b {
            Block::Paragraph(p) => {
                // Direct formatting, then the styles it's based on.
                let mut layers = vec![(&p.para, None)];
                let mut next = p.para.style.as_deref();
                while let Some(style) = next.and_then(|id| doc.styles.get(*styles.get(id)?)).filter(|_| layers.len() < 16) {
                    layers.push((&style.para, Some(&style.chars)));
                    next = style.based_on.as_deref();
                }
                layers.push((&doc.default_para, Some(&doc.default_chars)));
                let size = p.mark.size.or_else(|| layers.iter().find_map(|l| l.1?.size)).unwrap_or(24);
                let get = |f: fn(&crate::word::model::Para) -> Option<i32>| layers.iter().find_map(|l| f(l.0)).unwrap_or(0) as i64;
                let room = (width as i64 - get(|p| p.left) - get(|p| p.right)).max(200);
                let (mut across, mut lines, mut tallest, mut largest) = (0i64, 1i64, 0i64, 0i64);
                walk(&p.content, &mut |i| match i {
                    Inline::Text(c, text) => {
                        let size = c.size.unwrap_or(size) as i64;
                        largest = largest.max(size);
                        for c in text.chars() {
                            // Letters are about half as wide as they're tall.
                            across += if c > '\u{2E7F}' { size * 10 } else { size * 24 / 5 };
                            if c == '\n' || across > room {
                                lines += 1;
                                across = 0;
                            }
                        }
                    }
                    Inline::Drawing(_, d) if d.anchor.is_none() => tallest = tallest.max(d.height / 635),
                    // A header's picture that text goes under takes up its own height.
                    _ => {}
                });
                let size = if largest > 0 { largest } else { size as i64 };
                // A line is a little taller than its letters.
                let single = size * 23 / 2;
                let line = match layers.iter().find_map(|l| l.0.line) {
                    Some(LineHeight::Lines(n)) => single * n as i64 / 240,
                    Some(LineHeight::AtLeast(n)) => single.max(n as i64),
                    Some(LineHeight::Exactly(n)) => n as i64,
                    None => single,
                };
                get(|p| p.before) + get(|p| p.after) + (line * lines).max(tallest + line * (lines - 1))
            }
            Block::Table(t) => {
                let across = t.grid.iter().map(|w| *w as i64).sum::<i64>().max(1);
                t.rows
                    .iter()
                    .map(|r| {
                        let share = |span: u32| (across * span.max(1) as i64 / t.grid.len().max(1) as i64).clamp(200, 30_000) as i32;
                        let text = r.cells.iter().map(|c| height(doc, styles, &c.blocks, share(c.span)) as i64).max().unwrap_or(0);
                        text.max(r.height.unwrap_or(0) as i64)
                    })
                    .sum()
            }
        };
    }
    out.min(20_000) as i32
}

fn walk<'d>(content: &'d [Inline], each: &mut impl FnMut(&'d Inline)) {
    for i in content {
        match i {
            Inline::Link { content, .. } => content.iter().for_each(&mut *each),
            Inline::Field(_, _, shown) => shown.iter().for_each(&mut *each),
            _ => each(i),
        }
    }
}
