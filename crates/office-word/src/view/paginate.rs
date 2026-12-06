//! Cutting each section's flow into pages: lines and table rows fill a page's body, and a page
//! ends early for a page break, to keep a heading with what follows it, or to avoid a
//! paragraph's first or last line alone on a page (widow and orphan control).
//!
//! Each pagination pass records per-page checkpoints (`PaginationCache`) so body edits only
//! build units for and repaginate the dirty span, reusing unchanged prefix pages and stopping as
//! soon as a downstream page boundary converges with the previous pagination.

use std::collections::HashMap;
use std::rc::Rc;

use office_core::model::{Block, Body, Document, Inline};
use office_core::xml::{ns, Element};
use office_engine::flow::{BlockBox, FlowLayout, Keep};
use office_engine::measure::Measurer;
use office_engine::para::LineEnd;

use super::resolve::emu_px;
use super::{NoteSlice, Page, WordView, NOTE_SEPARATOR};
use crate::sections::Section;
use crate::{word, NoteKind, StoryKind};

/// Something a page can't be cut inside: a line of a paragraph, or a table row.
#[derive(Clone, Debug)]
struct Unit {
    /// Local index into `SectionFlow.flow.blocks`.
    block: usize,
    /// Sub-unit index within `block` (0-based line or table row).
    sub: usize,
    top: f64,
    bottom: f64,
    /// Its line in the paragraph (rows count as line 0 of a one-line paragraph).
    line: usize,
    lines: usize,
    keep: Keep,
    /// A page break ends this line.
    break_after: bool,
    /// The footnotes referenced in it, by index in the layer's `notes`.
    notes: Vec<usize>,
}

/// Checkpoint saved for each page so incremental pagination can reuse unchanged prefix/suffix pages.
#[derive(Clone, Debug)]
pub(crate) struct PageCheckpoint {
    pub(crate) start_block: usize,
    pub(crate) start_sub: usize,
    /// Highest local block index inspected while forming this page (including lookahead overflow).
    pub(crate) max_block_read: usize,
    /// Where the next page after this one starts (block, sub-unit).
    pub(crate) next_block: usize,
    pub(crate) next_sub: usize,
    /// Whether the final unit on this page ended with an explicit page break.
    pub(crate) ended_with_break_after: bool,
    /// `blocks[start_block].top_y()` when this page was formed, for O(1) vertical shift on suffix reuse.
    pub(crate) start_block_y: f64,
    /// Footnote carry entering this page.
    pub(crate) carry_in: Vec<(usize, f64)>,
    /// Footnote carry leaving this page.
    pub(crate) carry_out: Vec<(usize, f64)>,
    /// True for normal body-flowing pages; false for trailing notes-only or empty-section pages.
    pub(crate) is_body_page: bool,
}

/// Cached pagination state from the previous layout pass.
#[derive(Clone, Debug, Default)]
pub(crate) struct PaginationCache {
    pub(crate) pages: Vec<PageCheckpoint>,
    pub(crate) section_page_counts: Vec<usize>,
    pub(crate) had_endnotes: bool,
}

/// Per-section dirty hint from `WordView::layout_inner` for incremental pagination.
#[derive(Clone, Debug)]
pub(crate) enum SectionDirty {
    Clean,
    Partial { dirty_lo: usize, dirty_hi: usize, delta: isize, old_height: f64 },
}

const FOOTNOTE: &str = "footnoteReference";

/// The note ids referenced inside a raw inline, by `local` (`footnoteReference` or
/// `endnoteReference`).
fn note_refs(el: &Element, local: &str, out: &mut Vec<String>) {
    if el.is(ns::W, local) {
        if let Some(id) = el.attr_ns(ns::W, "id") {
            out.push(id.to_string());
        }
    }
    for c in el.elements() {
        note_refs(c, local, out);
    }
}

/// The notes referenced in some blocks, at any depth, by `local` as for [`note_refs`].
fn block_notes(blocks: &[Block], local: &str, ids: &HashMap<String, usize>, out: &mut Vec<usize>) {
    for b in blocks {
        match b {
            Block::Paragraph(p) => {
                for inline in &p.content {
                    if let Inline::Raw { xml } = inline {
                        let mut refs = Vec::new();
                        note_refs(xml, local, &mut refs);
                        out.extend(refs.iter().filter_map(|r| ids.get(r.as_str())));
                    }
                }
            }
            Block::Table(t) => {
                for row in &t.rows {
                    for cell in &row.cells {
                        block_notes(&cell.blocks, local, ids, out);
                    }
                }
            }
            Block::Raw { xml, .. } => {
                let mut refs = Vec::new();
                note_refs(xml, local, &mut refs);
                out.extend(refs.iter().filter_map(|r| ids.get(r.as_str())));
            }
        }
    }
}

fn push_block_units(
    block: &BlockBox,
    block_idx: usize,
    sub: &mut usize,
    y: f64,
    body: &[Block],
    ids: &HashMap<String, usize>,
    out: &mut Vec<Unit>,
) {
    match block {
        BlockBox::Para(p) => {
            // Each reference's offset in the paragraph, for finding the line it's on.
            let mut refs: Vec<(u32, usize)> = Vec::new();
            if !ids.is_empty() {
                if let Some(para) = office_engine::pos::para(body, &p.path) {
                    let mut offset = 0;
                    for inline in &para.content {
                        if let Inline::Raw { xml } = inline {
                            let mut found = Vec::new();
                            note_refs(xml, FOOTNOTE, &mut found);
                            refs.extend(found.iter().filter_map(|r| ids.get(r.as_str())).map(|&n| (offset, n)));
                        }
                        offset += office_engine::text::inline_len(inline);
                    }
                }
            }
            let n = p.layout.lines.len();
            for (i, l) in p.layout.lines.iter().enumerate() {
                let last = i + 1 == n;
                let notes = if refs.is_empty() {
                    Vec::new()
                } else {
                    let found: Vec<usize> = refs.iter().filter(|(o, _)| *o >= l.start && (*o < l.end || last)).map(|(_, n)| *n).collect();
                    refs.retain(|(o, _)| *o >= l.end || last);
                    found
                };
                out.push(Unit {
                    block: block_idx,
                    sub: *sub,
                    notes,
                    top: y + p.y + l.top,
                    bottom: y + p.y + l.top + l.height,
                    line: i,
                    lines: n,
                    keep: p.keep,
                    break_after: l.ends == LineEnd::PageBreak,
                });
                *sub += 1;
            }
        }
        BlockBox::Table(t) => {
            let table = if ids.is_empty() {
                None
            } else {
                office_engine::pos::blocks_at(body, t.path.container()).and_then(|b| b.get(t.path.block() as usize))
            };
            for (ri, r) in t.rows.iter().enumerate() {
                let mut notes = Vec::new();
                if let Some(Block::Table(table)) = table {
                    for cell in table.rows.get(ri).map(|row| row.cells.as_slice()).unwrap_or(&[]) {
                        block_notes(&cell.blocks, FOOTNOTE, ids, &mut notes);
                    }
                }
                out.push(Unit {
                    block: block_idx,
                    sub: *sub,
                    notes,
                    top: y + t.y + r.y,
                    bottom: y + t.y + r.y + r.height,
                    line: 0,
                    lines: 1,
                    keep: Keep::default(),
                    break_after: false,
                });
                *sub += 1;
            }
        }
        BlockBox::Preview { y: top, flow, blocks, .. } => {
            for inner in &flow.blocks {
                push_block_units(inner, block_idx, sub, y + top, blocks, ids, out);
            }
        }
        BlockBox::Empty { .. } => {}
    }
}

fn flow_units(flow: &FlowLayout, y: f64, body: &[Block], ids: &HashMap<String, usize>, out: &mut Vec<Unit>) {
    for (bi, block) in flow.blocks.iter().enumerate() {
        let mut sub = 0;
        push_block_units(block, bi, &mut sub, y, body, ids, out);
    }
}

/// Lazily builds `Unit`s one `BlockBox` at a time starting from `start_block`, so incremental
/// pagination never materializes units for reused prefix or converged suffix blocks.
struct UnitStream {
    units: Vec<Unit>,
    next_block: usize,
    total_blocks: usize,
}

impl UnitStream {
    fn new(start_block: usize, total_blocks: usize) -> Self {
        Self { units: Vec::new(), next_block: start_block.min(total_blocks), total_blocks }
    }

    fn ensure(&mut self, idx: usize, view: &WordView, si: usize, footnotes: &HashMap<String, usize>) -> bool {
        if idx < self.units.len() {
            return true;
        }
        let body: &[Block] = match &view.doc.body {
            Body::Flow { blocks } => blocks,
            _ => &[],
        };
        let blocks = &view.sections[si].flow.blocks;
        while self.units.len() <= idx && self.next_block < self.total_blocks {
            let bi = self.next_block;
            let mut sub = 0;
            push_block_units(&blocks[bi], bi, &mut sub, 0.0, body, footnotes, &mut self.units);
            self.next_block += 1;
        }
        idx < self.units.len()
    }
}

/// A note's height at a width, and the top and bottom of each of its lines and rows, for
/// splitting it across pages.
struct NoteSize {
    height: f64,
    lines: Vec<(f64, f64)>,
}

impl NoteSize {
    /// Where a stretch of the note from `from` that fits in `room` ends: after its last whole
    /// line that fits, or `None` when not even its first line does. A cut always moves past
    /// `from`, so a line or row with no height can't leave the note where it was.
    fn cut(&self, from: f64, room: f64) -> Option<f64> {
        if self.height - from <= room + 0.01 {
            return Some(self.height);
        }
        let mut cut = None;
        for (k, &(top, bottom)) in self.lines.iter().enumerate() {
            if top < from - 0.01 {
                continue;
            }
            if bottom - from > room + 0.01 {
                break;
            }
            let end = self.lines.get(k + 1).map_or(self.height, |l| l.0);
            if end > from + 1e-6 {
                cut = Some(end);
            }
        }
        cut
    }
}

#[derive(Default)]
struct NoteSizes(HashMap<(usize, u64), Rc<NoteSize>>);

impl NoteSizes {
    fn get(&mut self, view: &mut WordView, host: &mut dyn Measurer, note: usize, w: f64) -> Rc<NoteSize> {
        self.0
            .entry((note, w.to_bits()))
            .or_insert_with(|| {
                let Some(flow) = view.note_flow(host, note, w) else { return Rc::new(NoteSize { height: 0.0, lines: Vec::new() }) };
                let mut units = Vec::new();
                flow_units(&flow, 0.0, &[], &HashMap::new(), &mut units);
                Rc::new(NoteSize { height: flow.height, lines: units.iter().map(|u| (u.top, u.bottom)).collect() })
            })
            .clone()
    }

    /// The stretches of `pending` (notes, each from where it continues) that fit in `room`, in
    /// order; the rest stays in `pending`. With `force`, the first is placed whole
    /// even when not even its first line fits, so a page always takes something.
    fn place(
        &mut self,
        view: &mut WordView,
        host: &mut dyn Measurer,
        w: f64,
        pending: &mut Vec<(usize, f64)>,
        mut room: f64,
        force: bool,
    ) -> Vec<NoteSlice> {
        let mut out = Vec::new();
        let queue = std::mem::take(pending);
        for (k, &(note, from)) in queue.iter().enumerate() {
            let size = self.get(view, host, note, w);
            let cut = match size.cut(from, room.max(0.0)) {
                Some(cut) if cut > from + 1e-6 || cut >= size.height - 0.01 => cut,
                // A page that must take something takes the rest of the note, so pagination
                // always gets further.
                _ if force && k == 0 => size.height,
                _ => {
                    pending.extend_from_slice(&queue[k..]);
                    return out;
                }
            };
            out.push(NoteSlice { note, top: from, bottom: cut });
            room -= cut - from;
            if cut < size.height - 0.01 {
                pending.push((note, cut));
                pending.extend_from_slice(&queue[k + 1..]);
                return out;
            }
        }
        out
    }
}

fn slices_height(slices: &[NoteSlice]) -> f64 {
    slices.iter().map(|s| s.bottom - s.top).sum()
}

fn carry_eq(a: &[(usize, f64)], b: &[(usize, f64)]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|((na, fa), (nb, fb))| na == nb && (fa - fb).abs() < 1e-6)
}

/// Where to start a new page, wanting to start it at unit `i` with the page starting at unit
/// `first`: moved back to keep lines and headings together, never back to `first` itself.
fn adjust(units: &[Unit], i: usize, first: usize) -> usize {
    let mut cut = i;
    let u = &units[cut];
    if u.keep.together && u.line > 0 {
        cut -= u.line;
    } else if u.keep.widows && u.lines >= 2 {
        if u.line == 1 {
            // An orphan: the paragraph's first line alone at the bottom of the page.
            cut -= 1;
        } else if u.line + 1 == u.lines && u.lines >= 3 && u.line >= 2 {
            // A widow: its last line alone at the top of the next.
            cut -= 1;
        }
    }
    // Headings stay with the paragraph after them.
    let mut guard = 0;
    while cut > first && units[cut].line == 0 && guard < 16 {
        let prev = &units[cut - 1];
        if !prev.keep.with_next {
            break;
        }
        cut -= prev.line + 1;
        guard += 1;
    }
    if cut <= first {
        i
    } else {
        cut
    }
}

/// Header and footer story indexes for each kind a section has: (`default`, `first`, `even`).
fn section_stories(doc: &Document, section: &Section, kind: StoryKind) -> Vec<(String, usize)> {
    let Some(w) = word(doc) else { return Vec::new() };
    let Some(pkg) = &doc.package else { return Vec::new() };
    let Ok(main) = pkg.main_part() else { return Vec::new() };
    let Ok(rels) = pkg.rels(&main) else { return Vec::new() };
    let refs = if kind == StoryKind::Header { &section.headers } else { &section.footers };
    refs.iter()
        .filter_map(|(ty, rid)| {
            let rel = rels.get(rid)?;
            let part = pkg.target(&main, rel)?;
            let i = w.headers.iter().position(|s| s.part == part && s.kind == kind)?;
            Some((ty.clone(), i))
        })
        .collect()
}

/// The height a header or footer takes, laid out at width `w`.
fn story_height(view: &mut WordView, host: &mut dyn Measurer, story: Option<usize>, w: f64) -> f64 {
    let Some(i) = story else { return 0.0 };
    let blocks = word(&view.doc).and_then(|wd| wd.headers.get(i)).map(|s| s.blocks.clone()).unwrap_or_default();
    let labels = Default::default();
    let mut ctx = office_engine::para::Ctx { host, measure: &mut view.measure, styles: &mut view.styles };
    let mut r = super::resolve::WordResolver {
        doc: &view.doc,
        extras: &view.extras,
        story: &blocks,
        labels: &labels,
        label_prefix: &[],
        fields: Some(super::resolve::PageFields { page: 1, pages: 1 }),
        note: None,
        specs: &mut view.specs,
    };
    office_engine::flow::layout(&mut ctx, &mut view.cache, &mut r, &blocks, &[], w).height
}

fn non_body_checkpoint(total_blocks: usize, carry_in: Vec<(usize, f64)>, carry_out: Vec<(usize, f64)>) -> PageCheckpoint {
    PageCheckpoint {
        start_block: usize::MAX,
        start_sub: 0,
        max_block_read: total_blocks.saturating_sub(1),
        next_block: total_blocks,
        next_sub: 0,
        ended_with_break_after: false,
        start_block_y: 0.0,
        carry_in,
        carry_out,
        is_body_page: false,
    }
}

/// Full pagination without reusing previous pages (used on initial layout, structural changes,
/// and equivalence verification tests).
#[cfg(test)]
pub(super) fn paginate_full(view: &mut WordView, host: &mut dyn Measurer) -> (Vec<Page>, PaginationCache) {
    paginate_incremental(view, host, None)
}

/// Paginates all sections, reusing unchanged prefix/suffix pages when `dirty_hint` is provided.
pub(super) fn paginate_incremental(
    view: &mut WordView,
    host: &mut dyn Measurer,
    dirty_hint: Option<&[SectionDirty]>,
) -> (Vec<Page>, PaginationCache) {
    let mut heights: HashMap<(Option<usize>, u64), f64> = Default::default();
    let mut story_height_cached = |view: &mut WordView, host: &mut dyn Measurer, story: Option<usize>, w: f64| -> f64 {
        *heights.entry((story, w.to_bits())).or_insert_with(|| story_height(view, host, story, w))
    };
    let mut sizes = NoteSizes::default();

    let footnotes: HashMap<String, usize> = word(&view.doc)
        .map(|w| w.notes.iter().enumerate().filter(|(_, n)| n.kind == NoteKind::Footnote).map(|(i, n)| (n.id.clone(), i)).collect())
        .unwrap_or_default();
    let has_endnote_defs = word(&view.doc).is_some_and(|w| w.notes.iter().any(|n| n.kind == NoteKind::Endnote));
    let endnotes: Vec<usize> = if has_endnote_defs {
        let endnote_ids: HashMap<String, usize> = word(&view.doc)
            .map(|w| w.notes.iter().enumerate().filter(|(_, n)| n.kind == NoteKind::Endnote).map(|(i, n)| (n.id.clone(), i)).collect())
            .unwrap_or_default();
        let body: &[Block] = match &view.doc.body {
            Body::Flow { blocks } => blocks,
            _ => &[],
        };
        let mut out = Vec::new();
        block_notes(body, "endnoteReference", &endnote_ids, &mut out);
        let mut seen = std::collections::HashSet::new();
        out.retain(|n| seen.insert(*n));
        out
    } else {
        Vec::new()
    };

    let can_reuse = dirty_hint.is_some()
        && endnotes.is_empty()
        && !view.pagination_cache.had_endnotes
        && view.pagination_cache.section_page_counts.len() == view.sections.len()
        && view.pagination_cache.pages.len() == view.pages.len();

    let old_pages = if can_reuse { std::mem::take(&mut view.pages) } else { Vec::new() };
    let old_cache = if can_reuse { std::mem::take(&mut view.pagination_cache) } else { PaginationCache::default() };

    let mut pages: Vec<Page> = Vec::with_capacity(old_pages.len().max(1));
    let mut checkpoints: Vec<PageCheckpoint> = Vec::with_capacity(old_pages.len().max(1));
    let mut section_page_counts: Vec<usize> = Vec::with_capacity(view.sections.len());
    let mut inherited: [Vec<(String, usize)>; 2] = [Vec::new(), Vec::new()];
    let mut old_sec_offset = 0usize;

    let num_sections = view.sections.len();
    for si in 0..num_sections {
        let old_sec_count = old_cache.section_page_counts.get(si).copied().unwrap_or(0);
        let old_sec_pages = if can_reuse { &old_pages[old_sec_offset..old_sec_offset + old_sec_count] } else { &[] };
        let old_sec_cps = if can_reuse { &old_cache.pages[old_sec_offset..old_sec_offset + old_sec_count] } else { &[] };
        old_sec_offset += old_sec_count;

        let section = view.sections[si].section.clone();
        let (w, h) = (emu_px(section.page_width), emu_px(section.page_height));
        // A section without its own headers uses the previous section's (Word's "link to previous").
        let mut stories =
            [section_stories(&view.doc, &section, StoryKind::Header), section_stories(&view.doc, &section, StoryKind::Footer)];
        for k in 0..2 {
            for (ty, i) in inherited[k].clone() {
                if !stories[k].iter().any(|(t, _)| *t == ty) {
                    stories[k].push((ty, i));
                }
            }
            inherited[k] = stories[k].clone();
        }
        let has_even_hf = stories[0].iter().any(|(ty, _)| ty == "even") || stories[1].iter().any(|(ty, _)| ty == "even");

        let sec_start_page = pages.len();
        let sec_dirty = dirty_hint.and_then(|h| h.get(si));

        // Fast path: completely untouched section whose starting page parity still matches (or no even header/footer).
        if can_reuse
            && matches!(sec_dirty, Some(SectionDirty::Clean))
            && !old_sec_pages.is_empty()
            && (!has_even_hf || (pages.len() as u32 + 1).is_multiple_of(2) == old_sec_pages[0].number.is_multiple_of(2))
        {
            for (old_p, old_cp) in old_sec_pages.iter().zip(old_sec_cps) {
                let mut p = old_p.clone();
                p.number = pages.len() as u32 + 1;
                pages.push(p);
                checkpoints.push(old_cp.clone());
            }
            section_page_counts.push(pages.len() - sec_start_page);
            continue;
        }

        let pick = |list: &[(String, usize)], first: bool, even: bool| -> Option<usize> {
            let find = |t: &str| list.iter().find(|(ty, _)| ty == t).map(|(_, i)| *i);
            if first && section.title_page {
                return find("first");
            }
            if even {
                if let Some(i) = find("even") {
                    return Some(i);
                }
            }
            find("default")
        };
        let text_w = emu_px(section.text_width()).max(24.0);
        let flow_height = view.sections[si].flow.height;
        let total_blocks = view.sections[si].flow.blocks.len();

        // The body's height on a page of this section (headers and footers measured on the
        // first page; they're the same height on nearly every page).
        let first_header = pick(&stories[0], true, false);
        let first_footer = pick(&stories[1], true, false);
        let hh = story_height_cached(view, host, first_header, text_w);
        let fh = story_height_cached(view, host, first_footer, text_w);
        let top_margin = emu_px(section.margin_top).max(if hh > 0.0 { emu_px(section.header) + hh } else { 0.0 });
        let bottom_margin = emu_px(section.margin_bottom).max(if fh > 0.0 { emu_px(section.footer) + fh } else { 0.0 });
        let avail = (h - top_margin - bottom_margin).max(24.0);

        let notes_in = |units: &[Unit]| -> Vec<usize> {
            let mut out: Vec<usize> = Vec::new();
            for &n in units.iter().flat_map(|u| &u.notes) {
                if !out.contains(&n) {
                    out.push(n);
                }
            }
            out
        };

        let mut make_page = |view: &mut WordView,
                             host: &mut dyn Measurer,
                             top: f64,
                             bottom: f64,
                             n: usize,
                             on_page: &[Unit],
                             footnotes_out: Vec<NoteSlice>,
                             pages: &mut Vec<Page>| {
            let number = pages.len() as u32 + 1;
            let header = pick(&stories[0], n == 0, number.is_multiple_of(2));
            let footer = pick(&stories[1], n == 0, number.is_multiple_of(2));
            let hh = story_height_cached(view, host, header, text_w);
            let body_y = emu_px(section.margin_top).max(if hh > 0.0 { emu_px(section.header) + hh } else { 0.0 });
            pages.push(Page {
                section: si,
                number,
                width: w,
                height: h,
                top,
                bottom,
                body_x: emu_px(section.margin_left),
                body_y,
                header,
                footer,
                footnotes: footnotes_out,
                notes_bottom: h - bottom_margin,
                content_bottom: on_page.last().map_or(top, |u| u.bottom),
                endnotes: Vec::new(),
                endnotes_y: 0.0,
            });
        };

        // Determine prefix reuse and suffix convergence parameters for partial edits in this section.
        let partial = if can_reuse {
            match sec_dirty {
                Some(SectionDirty::Partial { dirty_lo, dirty_hi, delta, old_height }) => Some((*dirty_lo, *dirty_hi, *delta, *old_height)),
                _ => None,
            }
        } else {
            None
        };

        let mut index_in_section = 0usize;
        let mut resume_block = 0usize;
        let mut resume_sub = 0usize;
        let mut carry: Vec<(usize, f64)> = Vec::new();
        let mut prev_ended_with_break = false;
        let mut prev_page_bottom = 0.0f64;

        if let Some((dirty_lo, _, _, _)) = partial {
            // Only reuse prefix pages when starting page parity of this section still matches
            // (or the section has no even header/footer).
            let parity_ok = old_sec_pages.is_empty()
                || !has_even_hf
                || (pages.len() as u32 + 1).is_multiple_of(2) == old_sec_pages[0].number.is_multiple_of(2);
            if parity_ok {
                let mut keep = 0usize;
                while keep < old_sec_cps.len() {
                    let cp = &old_sec_cps[keep];
                    if !cp.is_body_page || cp.max_block_read >= dirty_lo {
                        break;
                    }
                    keep += 1;
                }
                if keep > 0 {
                    for (old_p, old_cp) in old_sec_pages[..keep].iter().zip(&old_sec_cps[..keep]) {
                        let mut p = old_p.clone();
                        p.number = pages.len() as u32 + 1;
                        pages.push(p);
                        checkpoints.push(old_cp.clone());
                    }
                    let last_kept_cp = &old_sec_cps[keep - 1];
                    let last_kept_page = &old_sec_pages[keep - 1];
                    index_in_section = keep;
                    resume_block = last_kept_cp.next_block;
                    resume_sub = last_kept_cp.next_sub;
                    carry = last_kept_cp.carry_out.clone();
                    prev_ended_with_break = last_kept_cp.ended_with_break_after;
                    prev_page_bottom = last_kept_page.bottom;
                }
            }
        }

        let mut stream = UnitStream::new(resume_block, total_blocks);
        let has_first = stream.ensure(resume_sub, view, si, &footnotes);
        let mut first_unit = if has_first { resume_sub } else { stream.units.len() };
        let mut i = first_unit;
        let mut page_top = if has_first { stream.units[first_unit].top } else { prev_page_bottom };

        // The page's footnotes so far: the height they take (separator included), their stretches
        // (the first `carried` continuing from the page before), and the notes started here.
        let mut notes_h = 0.0;
        let mut slices: Vec<NoteSlice> = Vec::new();
        let mut carried = 0;
        let mut page_notes: Vec<usize> = Vec::new();
        let mut page_carry_in: Vec<(usize, f64)> = Vec::new();
        let mut fresh = true;
        let mut converged = false;

        // Pre-compute the slice of body-page checkpoints in `old_sec_cps` for O(log P) convergence lookup.
        let old_body_len = old_sec_cps.iter().take_while(|cp| cp.is_body_page).count();

        while stream.ensure(i, view, si, &footnotes) {
            if fresh {
                // Check suffix convergence at the start of a fresh page past `dirty_hi`.
                if let Some((_, dirty_hi, delta, old_height)) = partial {
                    let u0 = &stream.units[i];
                    if u0.block >= dirty_hi && (index_in_section > 0) {
                        if let Ok(old_start_block) = usize::try_from(u0.block as isize - delta) {
                            let target = (old_start_block, u0.sub);
                            if let Ok(old_k) =
                                old_sec_cps[..old_body_len].binary_search_by_key(&target, |cp| (cp.start_block, cp.start_sub))
                            {
                                if old_k > 0 {
                                    let old_cp = &old_sec_cps[old_k];
                                    let old_p = &old_sec_pages[old_k];
                                    let next_num = pages.len() as u32 + 1;
                                    let parity_ok = !has_even_hf || next_num.is_multiple_of(2) == old_p.number.is_multiple_of(2);
                                    let new_y = view.sections[si].flow.blocks[u0.block].top_y();
                                    let dy = new_y - old_cp.start_block_y;
                                    if parity_ok
                                        && carry_eq(&carry, &old_cp.carry_in)
                                        && ((old_p.top + dy) - page_top).abs() < 1e-4
                                        && ((old_height + dy) - flow_height).abs() < 1e-4
                                    {
                                        for (sp, scp) in old_sec_pages[old_k..].iter().zip(&old_sec_cps[old_k..]) {
                                            let mut p = sp.clone();
                                            p.number = pages.len() as u32 + 1;
                                            p.top += dy;
                                            p.bottom += dy;
                                            p.content_bottom += dy;
                                            pages.push(p);
                                            let mut cp = scp.clone();
                                            if cp.is_body_page {
                                                cp.start_block = (cp.start_block as isize + delta) as usize;
                                                cp.max_block_read = (cp.max_block_read as isize + delta) as usize;
                                                cp.next_block = (cp.next_block as isize + delta) as usize;
                                                cp.start_block_y += dy;
                                            } else {
                                                cp.max_block_read = total_blocks.saturating_sub(1);
                                                cp.next_block = total_blocks;
                                            }
                                            checkpoints.push(cp);
                                        }
                                        converged = true;
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }

                // A new page's footnote area starts with what the page before couldn't fit.
                fresh = false;
                page_carry_in = carry.clone();
                let u_h = stream.units[i].bottom - stream.units[i].top;
                let room = avail - u_h - NOTE_SEPARATOR;
                slices.extend(sizes.place(view, host, text_w, &mut carry, room, false));
                carried = slices.len();
                if carried > 0 {
                    notes_h = NOTE_SEPARATOR + slices_height(&slices);
                }
            }

            let u_top = stream.units[i].top;
            let u_bottom = stream.units[i].bottom;
            let u_line = stream.units[i].line;
            let u_page_break_before = stream.units[i].keep.page_break_before;
            let u_break_after = stream.units[i].break_after;
            let u_block = stream.units[i].block;
            let u_sub = stream.units[i].sub;
            let starts_page = i == first_unit;

            if !starts_page && u_line == 0 && u_page_break_before {
                let start_u = &stream.units[first_unit];
                let start_block = start_u.block;
                let start_sub = start_u.sub;
                let start_block_y = view.sections[si].flow.blocks[start_block].top_y();
                let ended_break = stream.units[i - 1].break_after;
                make_page(
                    view,
                    host,
                    page_top,
                    u_top,
                    index_in_section,
                    &stream.units[first_unit..i],
                    std::mem::take(&mut slices),
                    &mut pages,
                );
                checkpoints.push(PageCheckpoint {
                    start_block,
                    start_sub,
                    max_block_read: u_block,
                    next_block: u_block,
                    next_sub: u_sub,
                    ended_with_break_after: ended_break,
                    start_block_y,
                    carry_in: std::mem::take(&mut page_carry_in),
                    carry_out: carry.clone(),
                    is_body_page: true,
                });
                index_in_section += 1;
                page_top = u_top;
                first_unit = i;
                (notes_h, carried, page_notes, fresh) = (0.0, 0, Vec::new(), true);
                continue;
            }

            let new_notes: Vec<usize> = if stream.units[i].notes.is_empty() {
                Vec::new()
            } else {
                notes_in(std::slice::from_ref(&stream.units[i]))
                    .into_iter()
                    .filter(|n| !page_notes.contains(n) && !carry.iter().any(|(c, _)| c == n))
                    .collect()
            };
            // While an earlier note still continues past this page, new ones queue behind it.
            let defer = !carry.is_empty();
            let sep = if slices.is_empty() && !new_notes.is_empty() && !defer { NOTE_SEPARATOR } else { 0.0 };
            let mut add = sep;
            for &n in new_notes.iter().filter(|_| !defer) {
                add += sizes.get(view, host, n, text_w).height;
            }
            if u_bottom - page_top + notes_h + add > avail + 0.01 {
                // Word keeps a reference on the page with at least its note's first line, and
                // continues the rest of the note on the next page.
                let room = avail - (u_bottom - page_top) - notes_h - sep;
                let first_fits =
                    new_notes.first().is_some_and(|&n| sizes.get(view, host, n, text_w).cut(0.0, room).is_some_and(|c| c > 0.0));
                if carry.is_empty() && first_fits {
                    carry = new_notes.iter().map(|&n| (n, 0.0)).collect();
                    slices.extend(sizes.place(view, host, text_w, &mut carry, room, false));
                    page_notes.extend(new_notes);
                    let has_next = stream.ensure(i + 1, view, si, &footnotes);
                    let (next_top, next_block, next_sub, max_block_read) = if has_next {
                        let nu = &stream.units[i + 1];
                        (nu.top, nu.block, nu.sub, nu.block)
                    } else {
                        (u_bottom, total_blocks, 0, total_blocks.saturating_sub(1))
                    };
                    let start_u = &stream.units[first_unit];
                    let start_block = start_u.block;
                    let start_sub = start_u.sub;
                    let start_block_y = view.sections[si].flow.blocks[start_block].top_y();
                    make_page(
                        view,
                        host,
                        page_top,
                        next_top,
                        index_in_section,
                        &stream.units[first_unit..=i],
                        std::mem::take(&mut slices),
                        &mut pages,
                    );
                    checkpoints.push(PageCheckpoint {
                        start_block,
                        start_sub,
                        max_block_read,
                        next_block,
                        next_sub,
                        ended_with_break_after: u_break_after,
                        start_block_y,
                        carry_in: std::mem::take(&mut page_carry_in),
                        carry_out: carry.clone(),
                        is_body_page: true,
                    });
                    index_in_section += 1;
                    page_top = next_top;
                    first_unit = i + 1;
                    (notes_h, carried, page_notes, fresh) = (0.0, 0, Vec::new(), true);
                    i += 1;
                    continue;
                }
                if !starts_page {
                    let cut = adjust(&stream.units, i, first_unit);
                    // The notes of lines moved to the next page go with them (including deferred notes in `carry`).
                    let on_page = if slices.is_empty() && carry.is_empty() {
                        Vec::new()
                    } else {
                        let keep = notes_in(&stream.units[first_unit..cut]);
                        let moved = notes_in(&stream.units[cut..i]);
                        carry.retain(|(n, from)| *from > 0.0 || !moved.contains(n) || keep.contains(n));
                        slices.iter().enumerate().filter(|(k, s)| *k < carried || keep.contains(&s.note)).map(|(_, s)| *s).collect()
                    };
                    let cut_top = stream.units[cut].top;
                    let cut_block = stream.units[cut].block;
                    let cut_sub = stream.units[cut].sub;
                    let ended_break = stream.units[cut - 1].break_after;
                    let start_u = &stream.units[first_unit];
                    let start_block = start_u.block;
                    let start_sub = start_u.sub;
                    let start_block_y = view.sections[si].flow.blocks[start_block].top_y();
                    make_page(view, host, page_top, cut_top, index_in_section, &stream.units[first_unit..cut], on_page, &mut pages);
                    checkpoints.push(PageCheckpoint {
                        start_block,
                        start_sub,
                        max_block_read: u_block,
                        next_block: cut_block,
                        next_sub: cut_sub,
                        ended_with_break_after: ended_break,
                        start_block_y,
                        carry_in: std::mem::take(&mut page_carry_in),
                        carry_out: carry.clone(),
                        is_body_page: true,
                    });
                    slices.clear();
                    index_in_section += 1;
                    page_top = cut_top;
                    first_unit = cut;
                    i = cut;
                    (notes_h, carried, page_notes, fresh) = (0.0, 0, Vec::new(), true);
                    continue;
                }
            }
            notes_h += add;
            for &n in &new_notes {
                if defer {
                    carry.push((n, 0.0));
                } else {
                    slices.push(NoteSlice { note: n, top: 0.0, bottom: sizes.get(view, host, n, text_w).height });
                }
            }
            page_notes.extend(new_notes);
            if u_break_after {
                let has_next = stream.ensure(i + 1, view, si, &footnotes);
                let (next_top, next_block, next_sub, max_block_read) = if has_next {
                    let nu = &stream.units[i + 1];
                    (nu.top, nu.block, nu.sub, nu.block)
                } else {
                    (u_bottom, total_blocks, 0, total_blocks.saturating_sub(1))
                };
                let start_u = &stream.units[first_unit];
                let start_block = start_u.block;
                let start_sub = start_u.sub;
                let start_block_y = view.sections[si].flow.blocks[start_block].top_y();
                make_page(
                    view,
                    host,
                    page_top,
                    next_top,
                    index_in_section,
                    &stream.units[first_unit..=i],
                    std::mem::take(&mut slices),
                    &mut pages,
                );
                checkpoints.push(PageCheckpoint {
                    start_block,
                    start_sub,
                    max_block_read,
                    next_block,
                    next_sub,
                    ended_with_break_after: true,
                    start_block_y,
                    carry_in: std::mem::take(&mut page_carry_in),
                    carry_out: carry.clone(),
                    is_body_page: true,
                });
                index_in_section += 1;
                page_top = next_top;
                first_unit = i + 1;
                (notes_h, carried, page_notes, fresh) = (0.0, 0, Vec::new(), true);
            }
            i += 1;
        }

        if !converged {
            let last_break_after = stream.units.last().map_or(prev_ended_with_break, |u| u.break_after);
            // (Nothing left but trailing spacing after a page that ended on the last line takes no page.)
            let rest = first_unit < stream.units.len() && page_top < flow_height - 0.01;
            if index_in_section == 0 || rest || last_break_after {
                let on_page = if first_unit < stream.units.len() { &stream.units[first_unit..] } else { &[] };
                let cp = if let Some(start_u) = on_page.first() {
                    PageCheckpoint {
                        start_block: start_u.block,
                        start_sub: start_u.sub,
                        max_block_read: total_blocks.saturating_sub(1),
                        next_block: total_blocks,
                        next_sub: 0,
                        ended_with_break_after: on_page.last().is_some_and(|u| u.break_after),
                        start_block_y: view.sections[si].flow.blocks[start_u.block].top_y(),
                        carry_in: std::mem::take(&mut page_carry_in),
                        carry_out: carry.clone(),
                        is_body_page: true,
                    }
                } else {
                    non_body_checkpoint(total_blocks, carry.clone(), carry.clone())
                };
                make_page(
                    view,
                    host,
                    page_top,
                    flow_height.max(page_top),
                    index_in_section,
                    on_page,
                    std::mem::take(&mut slices),
                    &mut pages,
                );
                checkpoints.push(cp);
                index_in_section += 1;
            }
            // Footnotes still continuing after the section's last line get pages of their own.
            while !carry.is_empty() {
                let c_in = carry.clone();
                let on_page = sizes.place(view, host, text_w, &mut carry, avail - NOTE_SEPARATOR, true);
                make_page(view, host, flow_height, flow_height, index_in_section, &[], on_page, &mut pages);
                checkpoints.push(non_body_checkpoint(total_blocks, c_in, carry.clone()));
                index_in_section += 1;
            }
            // Endnotes follow the document's last line, above that page's footnotes, continuing on
            // new pages when they run out of room.
            if si + 1 == num_sections && !endnotes.is_empty() {
                let mut y = pages.last().map_or(0.0, |p| p.body_y + p.content_bottom - p.top + NOTE_SEPARATOR);
                let mut pending: Vec<(usize, f64)> = endnotes.iter().map(|&n| (n, 0.0)).collect();
                let mut fresh_en = false;
                while !pending.is_empty() {
                    let Some(p) = pages.last() else { break };
                    let below = if p.footnotes.is_empty() { 0.0 } else { slices_height(&p.footnotes) + NOTE_SEPARATOR };
                    let room = p.notes_bottom - below - y;
                    let placed = sizes.place(view, host, text_w, &mut pending, room, fresh_en);
                    if let Some(p) = pages.last_mut() {
                        if p.endnotes.is_empty() {
                            p.endnotes_y = y;
                        }
                        y += slices_height(&placed);
                        p.endnotes.extend(placed);
                    }
                    if pending.is_empty() {
                        break;
                    }
                    make_page(view, host, flow_height, flow_height, index_in_section, &[], Vec::new(), &mut pages);
                    checkpoints.push(non_body_checkpoint(total_blocks, Vec::new(), Vec::new()));
                    index_in_section += 1;
                    fresh_en = true;
                    y = pages.last().map_or(0.0, |p| p.body_y + NOTE_SEPARATOR);
                }
            }
        }

        section_page_counts.push(pages.len() - sec_start_page);
    }

    if pages.is_empty() {
        let s = Section::default();
        pages.push(Page {
            section: 0,
            number: 1,
            width: emu_px(s.page_width),
            height: emu_px(s.page_height),
            top: 0.0,
            bottom: 0.0,
            body_x: emu_px(s.margin_left),
            body_y: emu_px(s.margin_top),
            header: None,
            footer: None,
            footnotes: Vec::new(),
            notes_bottom: emu_px(s.page_height - s.margin_bottom),
            content_bottom: 0.0,
            endnotes: Vec::new(),
            endnotes_y: 0.0,
        });
        checkpoints.push(non_body_checkpoint(0, Vec::new(), Vec::new()));
        if section_page_counts.is_empty() {
            section_page_counts.push(1);
        } else {
            section_page_counts[0] = 1;
        }
    }

    let cache = PaginationCache { pages: checkpoints, section_page_counts, had_endnotes: !endnotes.is_empty() };
    (pages, cache)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(block: usize, line: usize, lines: usize, keep: Keep) -> Unit {
        let top = (block * 10 + line) as f64 * 10.0;
        Unit { block, sub: line, top, bottom: top + 10.0, line, lines, keep, break_after: false, notes: Vec::new() }
    }

    #[test]
    fn widows_and_orphans() {
        let keep = Keep { widows: true, ..Default::default() };
        let units: Vec<Unit> = (0..5).map(|l| unit(0, l, 5, keep)).collect();
        // Cutting before line 1 would orphan line 0: the whole paragraph moves (unless it starts
        // the page, where nothing can be done).
        assert_eq!(adjust(&units, 1, 0), 1);
        let mut with_prev = vec![unit(0, 0, 1, Keep::default())];
        with_prev.extend((0..5).map(|l| unit(1, l, 5, keep)));
        assert_eq!(adjust(&with_prev, 2, 0), 1);
        // Cutting before the last line would widow it: one more line goes over.
        assert_eq!(adjust(&with_prev, 5, 0), 4);
    }

    #[test]
    fn headings_stay_with_the_next_paragraph() {
        let heading = Keep { with_next: true, ..Default::default() };
        let units =
            vec![unit(0, 0, 1, Keep::default()), unit(1, 0, 1, heading), unit(2, 0, 3, Keep::default()), unit(2, 1, 3, Keep::default())];
        assert_eq!(adjust(&units, 2, 0), 1);
    }

    fn assert_pages_equal(inc: &[Page], full: &[Page], ctx: &str) {
        assert_eq!(inc.len(), full.len(), "{ctx}: page count mismatch");
        for (idx, (a, b)) in inc.iter().zip(full).enumerate() {
            assert_eq!(a.section, b.section, "{ctx}: page {idx} section");
            assert_eq!(a.number, b.number, "{ctx}: page {idx} number");
            assert!((a.width - b.width).abs() < 1e-4, "{ctx}: page {idx} width {} vs {}", a.width, b.width);
            assert!((a.height - b.height).abs() < 1e-4, "{ctx}: page {idx} height {} vs {}", a.height, b.height);
            assert!((a.top - b.top).abs() < 1e-4, "{ctx}: page {idx} top {} vs {}", a.top, b.top);
            assert!((a.bottom - b.bottom).abs() < 1e-4, "{ctx}: page {idx} bottom {} vs {}", a.bottom, b.bottom);
            assert!((a.body_x - b.body_x).abs() < 1e-4, "{ctx}: page {idx} body_x");
            assert!((a.body_y - b.body_y).abs() < 1e-4, "{ctx}: page {idx} body_y");
            assert_eq!(a.header, b.header, "{ctx}: page {idx} header");
            assert_eq!(a.footer, b.footer, "{ctx}: page {idx} footer");
            assert_eq!(a.footnotes.len(), b.footnotes.len(), "{ctx}: page {idx} footnotes len");
            for (fa, fb) in a.footnotes.iter().zip(&b.footnotes) {
                assert_eq!(fa.note, fb.note, "{ctx}: page {idx} footnote id");
                assert!((fa.top - fb.top).abs() < 1e-4, "{ctx}: page {idx} footnote top");
                assert!((fa.bottom - fb.bottom).abs() < 1e-4, "{ctx}: page {idx} footnote bottom");
            }
            assert!((a.content_bottom - b.content_bottom).abs() < 1e-4, "{ctx}: page {idx} content_bottom");
            assert_eq!(a.endnotes.len(), b.endnotes.len(), "{ctx}: page {idx} endnotes len");
            for (ea, eb) in a.endnotes.iter().zip(&b.endnotes) {
                assert_eq!(ea.note, eb.note, "{ctx}: page {idx} endnote id");
                assert!((ea.top - eb.top).abs() < 1e-4, "{ctx}: page {idx} endnote top");
                assert!((ea.bottom - eb.bottom).abs() < 1e-4, "{ctx}: page {idx} endnote bottom");
            }
            if !a.endnotes.is_empty() {
                assert!((a.endnotes_y - b.endnotes_y).abs() < 1e-4, "{ctx}: page {idx} endnotes_y");
            }
        }
    }

    fn verify_incremental_matches_full(view: &mut WordView, host: &mut dyn Measurer, label: &str) {
        view.layout(host);
        let inc = view.pages.clone();
        let (full, _) = paginate_full(view, host);
        assert_pages_equal(&inc, &full, label);
    }

    fn para_with_flags(
        text: impl Into<String>,
        keep_next: bool,
        keep_lines: bool,
        page_break_before: bool,
    ) -> office_core::model::Paragraph {
        let mut p = office_core::model::Paragraph::text(text);
        if keep_next || keep_lines || page_break_before {
            let mut ppr = Element::new(ns::W, "pPr");
            if keep_next {
                ppr.push(Element::new(ns::W, "keepNext"));
            }
            if keep_lines {
                ppr.push(Element::new(ns::W, "keepLines"));
            }
            if page_break_before {
                ppr.push(Element::new(ns::W, "pageBreakBefore"));
            }
            let mut el = Element::new(ns::W, "p");
            el.push(ppr);
            p.origin = office_core::model::Origin::new(el);
        }
        p
    }

    #[test]
    fn incremental_pagination_matches_full_across_edits_breaks_keeps_and_tables() {
        use office_core::model::{BreakKind, Cell, Kind, Paragraph, Row, Run, Table};
        use office_engine::measure::FixedMeasurer;
        use office_engine::pos::{Path, Pos, Selection};

        let mut doc = Document::new(Kind::Word);
        let mut blocks = Vec::new();
        for i in 0..130 {
            if i % 15 == 0 {
                // Heading with keep_next + keep_lines
                blocks.push(Block::Paragraph(para_with_flags(format!("Heading {i} with keep_next"), true, true, false)));
            } else if i % 20 == 7 {
                // Multi-row table
                let rows = (0..6)
                    .map(|r| Row {
                        cells: vec![
                            Cell { blocks: vec![Block::Paragraph(Paragraph::text(format!("Cell {i}-{r}-A")))], ..Default::default() },
                            Cell { blocks: vec![Block::Paragraph(Paragraph::text(format!("Cell {i}-{r}-B")))], ..Default::default() },
                        ],
                        ..Default::default()
                    })
                    .collect();
                blocks.push(Block::Table(Table { rows, ..Default::default() }));
            } else if i == 40 {
                // Explicit page break
                blocks.push(Block::Paragraph(Paragraph {
                    content: vec![
                        Inline::Text(Run::new("Before explicit break")),
                        Inline::Break { kind: BreakKind::Page, origin: Default::default() },
                        Inline::Text(Run::new("After explicit break")),
                    ],
                    ..Default::default()
                }));
            } else {
                blocks.push(Block::Paragraph(Paragraph::text(format!(
                    "Paragraph {i}: lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod tempor incididunt ut labore et dolore magna aliqua."
                ))));
            }
        }
        doc.body = Body::Flow { blocks };
        let mut view = WordView::from_document(doc);
        let mut host = FixedMeasurer::default();
        verify_incremental_matches_full(&mut view, &mut host, "initial");
        assert!(view.page_count() >= 5, "expected multi-page doc, got {}", view.page_count());

        // Edit in middle (cause line wrap)
        view.set_selection(Selection::caret(Pos::new(Path::top(30), 0)));
        view.insert_text(&"wrapped words ".repeat(30));
        verify_incremental_matches_full(&mut view, &mut host, "mid-wrap");

        // Split paragraph with Enter multiple times
        for step in 0..8 {
            view.enter();
            view.insert_text("Extra line after enter");
            verify_incremental_matches_full(&mut view, &mut host, &format!("mid-enter-{step}"));
        }

        // Insert near start (shifts entire suffix)
        view.set_selection(Selection::caret(Pos::new(Path::top(2), 0)));
        view.page_break();
        verify_incremental_matches_full(&mut view, &mut host, "early-page-break");

        // Undo & redo
        view.undo();
        verify_incremental_matches_full(&mut view, &mut host, "after-undo");
        view.redo();
        verify_incremental_matches_full(&mut view, &mut host, "after-redo");

        // Delete a large tail chunk to EOF
        let total = view.body_block_count() as u32;
        view.delete_blocks(&[], total / 2, total - 1).unwrap();
        verify_incremental_matches_full(&mut view, &mut host, "delete-to-eof");

        // Edit near the beginning after truncation
        view.set_selection(Selection::caret(Pos::new(Path::top(1), 0)));
        view.backspace(false);
        verify_incremental_matches_full(&mut view, &mut host, "backspace-merge");
    }

    #[test]
    fn incremental_pagination_matches_full_with_footnotes_and_endnotes() {
        use crate::Note;
        use office_core::model::{Kind, Paragraph, Run};
        use office_engine::measure::FixedMeasurer;
        use office_engine::pos::{Path, Pos, Selection};

        let mut doc = Document::new(Kind::Word);
        let mut fn_ref = Element::new(ns::W, "footnoteReference");
        fn_ref.set_attr(ns::W, "id", "1");
        let mut fn_ref2 = Element::new(ns::W, "footnoteReference");
        fn_ref2.set_attr(ns::W, "id", "2");
        let mut blocks = Vec::new();
        for i in 0..80 {
            let mut content = vec![Inline::Text(Run::new(format!(
                "Body paragraph {i} with several words to fill multiple lines across pages in this footnote test."
            )))];
            if i == 15 {
                content.push(Inline::Raw { xml: fn_ref.clone() });
            }
            if i == 45 {
                content.push(Inline::Raw { xml: fn_ref2.clone() });
            }
            blocks.push(Block::Paragraph(Paragraph { content, ..Default::default() }));
        }
        doc.body = Body::Flow { blocks };
        let layer = crate::word_mut(&mut doc);
        layer.notes.push(Note {
            id: "1".into(),
            kind: NoteKind::Footnote,
            blocks: (0..25)
                .map(|k| Block::Paragraph(Paragraph::text(format!("Long footnote line {k} that may split across pages."))))
                .collect(),
        });
        layer.notes.push(Note {
            id: "2".into(),
            kind: NoteKind::Footnote,
            blocks: vec![Block::Paragraph(Paragraph::text("Second footnote."))],
        });

        let mut view = WordView::from_document(doc);
        let mut host = FixedMeasurer::default();
        verify_incremental_matches_full(&mut view, &mut host, "footnotes-initial");

        // Edit before footnote 1
        view.set_selection(Selection::caret(Pos::new(Path::top(5), 0)));
        view.insert_text(&"push down ".repeat(40));
        verify_incremental_matches_full(&mut view, &mut host, "footnotes-before-1");

        // Edit between footnote 1 and footnote 2
        view.set_selection(Selection::caret(Pos::new(Path::top(30), 0)));
        view.enter();
        view.insert_text("between footnotes");
        verify_incremental_matches_full(&mut view, &mut host, "footnotes-between");

        // Edit after footnote 2
        view.set_selection(Selection::caret(Pos::new(Path::top(65), 0)));
        view.insert_text(&"tail text ".repeat(30));
        verify_incremental_matches_full(&mut view, &mut host, "footnotes-after-2");

        // Now add an endnote reference + endnote and verify endnote fallback & slices match full.
        let mut en_ref = Element::new(ns::W, "endnoteReference");
        en_ref.set_attr(ns::W, "id", "10");
        if let Body::Flow { blocks } = &mut view.doc.body {
            if let Some(Block::Paragraph(p)) = blocks.get_mut(20) {
                p.content.push(Inline::Raw { xml: en_ref });
            }
        }
        crate::word_mut(&mut view.doc).notes.push(Note {
            id: "10".into(),
            kind: NoteKind::Endnote,
            blocks: (0..10).map(|k| Block::Paragraph(Paragraph::text(format!("Endnote line {k}.")))).collect(),
        });
        view.dirty = crate::view::Dirty::Full;
        view.stale = true;
        verify_incremental_matches_full(&mut view, &mut host, "with-endnote-init");
        view.set_selection(Selection::caret(Pos::new(Path::top(10), 0)));
        view.insert_text(&"edit with endnote ".repeat(20));
        verify_incremental_matches_full(&mut view, &mut host, "with-endnote-after-edit");
    }

    #[test]
    fn queued_footnote_moved_by_keep_lines_is_not_duplicated() {
        use crate::Note;
        use office_core::model::{Kind, Paragraph, Run};
        use office_engine::measure::FixedMeasurer;

        let mut doc = Document::new(Kind::Word);
        let mut fn_ref1 = Element::new(ns::W, "footnoteReference");
        fn_ref1.set_attr(ns::W, "id", "1");
        let mut fn_ref2 = Element::new(ns::W, "footnoteReference");
        fn_ref2.set_attr(ns::W, "id", "2");

        // Page 1 has a giant footnote 1 that carries over onto page 2 (leaving page 2's slices empty
        // while `carry` holds footnote 1, then a keepLines paragraph with footnote 2 overflows page 2).
        let mut blocks = Vec::new();
        for i in 0..45 {
            let mut p = para_with_flags(
                format!("Paragraph {i}: filling space across pages to exercise queued carry cleanup on keepLines."),
                false,
                i == 35,
                false,
            );
            if i == 5 {
                p.content.push(Inline::Raw { xml: fn_ref1.clone() });
            }
            if i == 35 {
                p.content.push(Inline::Text(Run::new(" ".to_string() + &"extra ".repeat(120))));
                p.content.push(Inline::Raw { xml: fn_ref2.clone() });
                p.content.push(Inline::Text(Run::new(" ".to_string() + &"tail ".repeat(120))));
            }
            blocks.push(Block::Paragraph(p));
        }
        doc.body = Body::Flow { blocks };
        let layer = crate::word_mut(&mut doc);
        layer.notes.push(Note {
            id: "1".into(),
            kind: NoteKind::Footnote,
            blocks: (0..90).map(|k| Block::Paragraph(Paragraph::text(format!("Very long footnote one line {k}.")))).collect(),
        });
        layer.notes.push(Note {
            id: "2".into(),
            kind: NoteKind::Footnote,
            blocks: vec![Block::Paragraph(Paragraph::text("Second footnote must appear once."))],
        });
        let mut view = WordView::from_document(doc);
        let mut host = FixedMeasurer::default();
        view.layout(&mut host);
        let fn2_count: usize = view.pages.iter().flat_map(|p| &p.footnotes).filter(|s| s.note == 1 && s.top == 0.0).count();
        assert_eq!(fn2_count, 1, "footnote 2 must not be painted twice across pages");
    }

    #[test]
    fn incremental_pagination_matches_full_with_even_headers_and_multi_section() {
        use crate::Story;
        use office_core::model::{Kind, Origin, Paragraph};
        use office_engine::measure::FixedMeasurer;
        use office_engine::pos::{Path, Pos, Selection};

        let mut doc = Document::new(Kind::Word);
        let mut pkg = office_core::opc::Package::new();
        let main = "word/document.xml";
        pkg.put(
            main,
            b"<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body/></w:document>".to_vec(),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
        );
        let mut root_rels = office_core::opc::Relationships::default();
        root_rels.add(office_core::opc::rels::kind::OFFICE_DOCUMENT, main, false);
        pkg.put_rels("", &root_rels);
        let hdr_even = "word/header_even.xml";
        let hdr_def = "word/header_def.xml";
        pkg.put(
            hdr_even,
            b"<w:hdr xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"/>".to_vec(),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml",
        );
        pkg.put(
            hdr_def,
            b"<w:hdr xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"/>".to_vec(),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml",
        );
        let mut main_rels = office_core::opc::Relationships::default();
        let r_even = main_rels.add("http://schemas.openxmlformats.org/officeDocument/2006/relationships/header", "header_even.xml", false);
        let r_def = main_rels.add("http://schemas.openxmlformats.org/officeDocument/2006/relationships/header", "header_def.xml", false);
        pkg.put_rels(main, &main_rels);
        doc.package = Some(pkg);

        // Build 2 sections: section 0 ends at block 39 with sectPr, section 1 has even + default headers.
        let mut sect_el = Element::new(ns::W, "sectPr");
        let mut hr_def = Element::new(ns::W, "headerReference");
        hr_def.set_attr(ns::W, "type", "default");
        hr_def.set_attr(ns::R, "id", &r_def);
        sect_el.push(hr_def);
        let mut hr_even = Element::new(ns::W, "headerReference");
        hr_even.set_attr(ns::W, "type", "even");
        hr_even.set_attr(ns::R, "id", &r_even);
        sect_el.push(hr_even);

        let mut ppr_sect = Element::new(ns::W, "pPr");
        ppr_sect.push(sect_el.clone());
        let mut p_origin = Element::new(ns::W, "p");
        p_origin.push(ppr_sect);

        let mut doc_body = Element::new(ns::W, "body");
        doc_body.push(sect_el);
        let mut doc_origin = Element::new(ns::W, "document");
        doc_origin.push(doc_body);
        doc.origin = Origin::new(doc_origin);

        let mut blocks = Vec::new();
        for i in 0..80 {
            let mut p = Paragraph::text(format!("Section paragraph {i}: enough text to wrap across lines and fill multiple pages."));
            if i == 39 {
                p.origin = Origin::new(p_origin.clone());
            }
            blocks.push(Block::Paragraph(p));
        }
        doc.body = Body::Flow { blocks };

        let layer = crate::word_mut(&mut doc);
        layer.headers.push(Story {
            part: hdr_def.into(),
            kind: StoryKind::Header,
            blocks: vec![Block::Paragraph(Paragraph::text("Default Header"))],
        });
        layer.headers.push(Story {
            part: hdr_even.into(),
            kind: StoryKind::Header,
            blocks: (0..4).map(|k| Block::Paragraph(Paragraph::text(format!("Tall Even Header {k}")))).collect(),
        });

        let mut view = WordView::from_document(doc);
        let mut host = FixedMeasurer::default();
        verify_incremental_matches_full(&mut view, &mut host, "multi-sec-even-initial");
        assert_eq!(view.sections.len(), 2);

        // Insert a page break in section 0 -> flips starting page parity of section 1!
        view.set_selection(Selection::caret(Pos::new(Path::top(10), 0)));
        view.page_break();
        verify_incremental_matches_full(&mut view, &mut host, "multi-sec-parity-flip");

        // Edit inside section 1 after parity flip
        view.set_selection(Selection::caret(Pos::new(Path::top(55), 0)));
        view.insert_text(&"section two wrap ".repeat(30));
        verify_incremental_matches_full(&mut view, &mut host, "multi-sec-edit-sec1");

        // Grow header, exit it, then edit body BEFORE calling layout(): must not reuse stale header heights.
        assert!(view.edit_header_footer(0, StoryKind::Header));
        for _ in 0..8 {
            view.enter();
            view.insert_text("Tall header growth line");
        }
        view.exit_header_footer();
        let last_block = (view.body_block_count() - 1) as u32;
        view.set_selection(Selection::caret(Pos::new(Path::top(last_block), 0)));
        view.enter();
        verify_incremental_matches_full(&mut view, &mut host, "header-grow-then-body-edit-before-layout");
    }

    #[test]
    fn incremental_pagination_randomized_edit_sequence_matches_full() {
        use office_core::model::Kind;
        use office_engine::measure::FixedMeasurer;
        use office_engine::pos::{Path, Pos, Selection};

        let mut doc = Document::new(Kind::Word);
        let blocks: Vec<Block> = (0..60)
            .map(|i| {
                Block::Paragraph(para_with_flags(
                    format!("Block {i} with multiple words for wrapping across lines and testing incremental pagination."),
                    i % 11 == 0,
                    i % 13 == 0,
                    i == 25,
                ))
            })
            .collect();
        doc.body = Body::Flow { blocks };
        let mut view = WordView::from_document(doc);
        let mut host = FixedMeasurer::default();
        verify_incremental_matches_full(&mut view, &mut host, "rand-init");

        // Deterministic PRNG covering inserts, enters, backspaces, page breaks, and undos across all positions.
        let mut seed: u64 = 0x5eed_cafe_1234_5678;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 33) as usize
        };
        for step in 0..40 {
            let n = view.body_block_count().max(1);
            let block = next() % n;
            view.set_selection(Selection::caret(Pos::new(Path::top(block as u32), 0)));
            match next() % 6 {
                0 => view.insert_text(&"word ".repeat(1 + (next() % 35))),
                1 => view.enter(),
                2 => view.backspace(false),
                3 => view.page_break(),
                4 => {
                    let _ = view.undo();
                }
                _ => {
                    let _ = view.redo();
                }
            }
            verify_incremental_matches_full(&mut view, &mut host, &format!("rand-step-{step}"));
        }
    }
}
