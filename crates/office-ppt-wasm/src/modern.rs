//! What PowerPoint 2007 and later keep in a `.ppt` beside the old records: each shape as
//! DrawingML, in a small zip of its own, with its letters replaced by lines.
//!
//! The old records have one margin for each level of a text, so a text whose paragraphs differ lost
//! that when it was saved, and PowerPoint takes the margins from here. So does this, and nothing
//! else: the old records are the ones every version kept up to date.

use std::io::{Cursor, Read};

/// The most one shape's DrawingML may come to unpacked.
const LARGEST: u64 = 4 << 20;

/// Each paragraph's margin and where its first line starts, in master units.
pub type Margins = Vec<Option<(i16, i16)>>;

/// The margins of a text's paragraphs, if this is the same text.
pub fn margins(zipped: &[u8], units: &[u16], budget: &mut u64) -> Option<Margins> {
    let mut zip = zip::ZipArchive::new(Cursor::new(zipped)).ok()?;
    let part = zip.by_name("drs/shapexml.xml").ok()?;
    let mut xml = Vec::new();
    let limit = LARGEST.min(*budget);
    let read = part.take(limit).read_to_end(&mut xml);
    *budget -= xml.len() as u64;
    read.ok().filter(|&n| (n as u64) < limit)?;
    let xml = String::from_utf8(xml).ok()?;

    let mut out = Vec::new();
    let mut lengths = units.split(|&u| u == 13).map(|p| String::from_utf16_lossy(p).chars().count());
    for (_, p) in elements(elements(&xml, "p:txBody").next()?.1, "a:p") {
        // Each entity is one character, and so is a line's end.
        let len: usize = elements(p, "a:t")
            .map(|(_, t)| t.chars().count().saturating_sub(t.split('&').skip(1).filter_map(|e| e.find(';')).sum()))
            .chain(elements(p, "a:br").map(|_| 1))
            .sum();
        if lengths.next() != Some(len) {
            return None;
        }
        let tag = elements(p, "a:pPr").next().map_or("", |e| e.0);
        let attr = |name: &str| tag.split_once(&format!(" {name}=\""))?.1.split_once('"')?.0.parse::<i32>().ok();
        // Rounded: a unit is 1587.5 of DrawingML's.
        let units = |emu: i32| i16::try_from((emu as i64 * 2 + 1587).div_euclid(3175)).ok();
        out.push(attr("marL").zip(attr("indent")).and_then(|(m, i)| Some((units(m)?, units(m.checked_add(i)?)?))));
    }
    lengths.next().is_none().then_some(out)
}

/// The elements with this name, none inside another: what's in each one's tag, and between its tags.
/// PowerPoint's own writer made this XML, so it has no comments, and quotes hold no brackets.
fn elements<'a>(xml: &'a str, name: &'a str) -> impl Iterator<Item = (&'a str, &'a str)> {
    let mut rest = xml;
    std::iter::from_fn(move || loop {
        let (_, after) = rest.split_once('<')?;
        rest = after;
        let Some(tag) = after.strip_prefix(name).filter(|t| t.starts_with([' ', '>', '/'])) else { continue };
        let (tag, inside) = tag.split_once('>')?;
        rest = inside;
        if tag.ends_with('/') {
            return Some((tag, ""));
        }
        let end = inside.match_indices("</").find(|(at, _)| inside[at + 2..].strip_prefix(name).is_some_and(|t| t.starts_with('>')))?.0;
        rest = &inside[end..];
        return Some((tag, &inside[..end]));
    })
}
