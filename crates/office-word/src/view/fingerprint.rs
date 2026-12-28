//! Quick hashes of model paragraphs, for reusing what was worked out about one the last time it
//! was laid out (its spec: styles resolved, runs turned into items) when nothing about it changed.

use std::hash::Hash;

use office_core::model::{Inline, LineSpacing, ParaProps, Paragraph, RunProps};
use office_core::xml::{Element, Node};
pub use office_engine::Fnv;

pub fn run_props(h: &mut Fnv, r: &RunProps) {
    (&r.font, &r.font_east_asian, &r.font_complex, r.size.map(|s| s.0), r.bold, r.italic, &r.underline).hash(h);
    (r.strike.map(|s| s as u8), r.caps, r.small_caps, r.baseline.map(|b| b as u8), &r.style, &r.lang).hash(h);
    (r.size_complex.map(|s| s.0), r.bold_complex, r.italic_complex, r.rtl, r.spacing.map(|e| e.0)).hash(h);
    r.color.hash(h);
    r.highlight.hash(h);
}

pub fn para_props(h: &mut Fnv, p: &ParaProps) {
    (&p.style, p.align.map(|a| a as u8), p.level, p.indent_start.map(|e| e.0), p.indent_end.map(|e| e.0), p.indent_first_line.map(|e| e.0))
        .hash(h);
    (p.space_before.map(|e| e.0), p.space_after.map(|e| e.0), p.rtl).hash(h);
    match p.line_spacing {
        Some(LineSpacing::Multiple(m)) => (1u8, m.0 as i64).hash(h),
        Some(LineSpacing::Exactly(e)) => (2u8, e.0).hash(h),
        Some(LineSpacing::AtLeast(e)) => (3u8, e.0).hash(h),
        None => 0u8.hash(h),
    }
}

/// What a paragraph says: its properties, its content (text, formatting, links, objects) and the
/// markup it came from. That counts by its identity, as it's replaced and never changed in place. Raw markup
/// counts by what it says as far as [`RAW`] goes: what replaces it can end up where it was in memory.
pub fn paragraph(h: &mut Fnv, p: &Paragraph) {
    para_props(h, &p.props);
    match &p.mark {
        Some(m) => run_props(h, m),
        None => 0u8.hash(h),
    }
    p.origin.id().hash(h);
    p.content.len().hash(h);
    for inline in &p.content {
        match inline {
            Inline::Text(r) => {
                0u8.hash(h);
                r.text.hash(h);
                run_props(h, &r.props);
                r.link.as_ref().map(|l| (&l.url, &l.anchor)).hash(h);
                r.tracked.hash(h);
                r.origin.id().hash(h);
            }
            Inline::Break { kind, origin } => (1u8, *kind as u8, origin.id()).hash(h),
            Inline::Image(img) => (2u8, &img.media, img.width.0, img.height.0, img.origin.id()).hash(h),
            Inline::Raw { xml } => {
                3u8.hash(h);
                raw(h, xml, &mut { RAW });
            }
        }
    }
}

/// How many elements of a piece of raw markup are read: all of a field's or a tracked change's few runs, and not
/// all of a drawing's many.
const RAW: usize = 256;

fn raw(h: &mut Fnv, e: &Element, left: &mut usize) {
    (&e.local, e.children.as_ptr() as usize, e.children.len()).hash(h);
    if *left == 0 {
        return e.attrs.len().hash(h);
    }
    *left -= 1;
    for a in &e.attrs {
        (&a.local, &a.value).hash(h);
    }
    for n in &e.children {
        match n {
            Node::Element(e) => raw(h, e, left),
            Node::Text(t) => t.hash(h),
            _ => {}
        }
    }
}
