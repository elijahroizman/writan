//! Why a page is blank or ends early, for the layout check. It's read from the pages as they were
//! filled: where each one ends, what starts the next, and how much room there was for that. A page
//! whose end these don't explain isn't listed, nor one with something floating on it, which can push
//! text in ways this doesn't follow.
//!
//! Nothing here runs while pages are filled, only when it's asked for.

use std::cell::RefCell;
use std::collections::HashMap;

use office_core::model::{Block, BreakKind, Inline, Paragraph};
use office_core::units::Emu;
use office_core::xml::{ns, Element};
use office_engine::flow::{BlockBox, ParaBox};
use office_engine::measure::Measurer;
use office_engine::para::FragKind;
use office_engine::pos::{self, Path, Pos, Selection};
use office_engine::text;
use serde::Serialize;

use super::controls::{has_marks, keys};
use super::drawings::floating_runs;
use super::fields::whole_fields;
use super::paginate::{doc_blocks, notes_height};
use super::para_make::ParaFormat;
use super::resolve::emu_px;
use super::section_edit::ends_section;
use super::units::{keep_back, push_block_units, Unit};
use super::{Page, PagePart, ParaIndents, StoryId, WordView};
use crate::revisions::mark_changes;
use crate::word;

/// How much of the room for text has to be empty for it to be a large gap.
const LARGE: f64 = 0.25;
/// How much of a page artwork in its header or footer covers when the page is there for that.
const ARTWORK: f64 = 0.25;
/// The least room an empty paragraph can be shrunk into, in pixels.
const SHRUNK: f64 = 4.0;
/// How many blocks before a page are looked at for the empty paragraphs that lead to it.
const MOST_BEFORE: usize = 200;

#[derive(Copy, Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Why {
    /// The next section starts on an odd, or an even, page.
    OddPage,
    EvenPage,
    EmptyParagraphs,
    /// The empty paragraph a document has to have after a table at its end.
    AfterTable,
    PageBreak,
    /// A page break that didn't fit on the page before, which is full.
    PushedBreak,
    SectionBreak,
    /// A section with nothing in it but what the document has to end with.
    NewSection,
    /// The next paragraph is set to start a page.
    StartsPage,
    KeepNext,
    KeepLines,
    Picture,
    /// One that has to stay with the text after it, such as its caption.
    KeptPicture,
    TableRow,
}

/// A blank page, or a large gap on one.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageGap {
    pub page: usize,
    pub blank: bool,
    pub why: Why,
    /// Where the gap is on the page.
    pub top: f64,
    pub bottom: f64,
    /// The paragraph that explains it.
    pub path: Vec<u32>,
    /// How many paragraphs cause it.
    pub count: usize,
    /// Whether [`WordView::close_page_gap`] can close it and change nothing else.
    pub fixable: bool,
    #[serde(skip)]
    fix: Fix,
}

/// What closes a gap. Paths are as they are before any of it.
#[derive(Clone, Debug, Default, PartialEq)]
struct Fix {
    /// Top-level paragraphs to delete, in order.
    delete: Vec<u32>,
    /// Page breaks to take out of a paragraph that stays, each by where it is.
    cut: Vec<(Path, u32)>,
    /// A paragraph that starts a page from now on, in place of the break before it.
    starts_page: Option<Path>,
    /// Paragraphs that needn't stay with the next one, or in one piece, any more.
    loosen: Vec<Path>,
    /// An empty paragraph to make as small as it goes.
    shrink: Option<Path>,
}

/// A table, by its section and block there, and its rows.
type Rows = ((usize, usize), Vec<Unit>);

/// What's the same for every page a long table is on, kept while the pages are looked at.
#[derive(Default)]
struct Memo {
    /// The last table looked at.
    rows: RefCell<Option<Rows>>,
    /// Whether something floats from a table, by its block in the text.
    floats: RefCell<HashMap<u32, bool>>,
}

/// The lines and rows around one stretch of a section: those on it are `units[first..end]`.
struct Stretch {
    section: usize,
    units: Vec<Unit>,
    first: usize,
    end: usize,
}

impl Stretch {
    fn on(&self) -> &[Unit] {
        &self.units[self.first..self.end]
    }

    fn before(&self) -> Option<&Unit> {
        self.units[..self.first].last()
    }

    fn next(&self) -> Option<&Unit> {
        self.units.get(self.end)
    }
}

/// How a blank page started.
#[derive(PartialEq)]
enum Started {
    /// With the document or a section.
    Anyway,
    /// With a paragraph set to start a page.
    Set,
    AfterBreak,
    /// The page before was full.
    Full,
}

impl WordView {
    /// The blank pages and large gaps, in order, at most one a page.
    pub(super) fn find_page_gaps(&self) -> Vec<PageGap> {
        let memo = Memo::default();
        let mut out: Vec<PageGap> = (0..self.pages.len()).filter_map(|i| self.page_gap(i, &memo)).collect();
        let closed = self.closed();
        for gap in &mut out {
            // (Deleting here isn't tracked, so it's left to the person who tracks changes.)
            let untracked = self.tracking() && !(gap.fix.delete.is_empty() && gap.fix.cut.is_empty());
            gap.fixable = gap.fix != Fix::default() && !closed && !untracked && self.is_safe(&gap.fix);
        }
        out
    }

    /// Whether a fix takes nothing along, and can be made whole.
    fn is_safe(&self, fix: &Fix) -> bool {
        let blocks = doc_blocks(&self.doc);
        // A control can be locked, and goes with the last paragraph in it.
        let free = |path: &Path| {
            let block = blocks.get(path.0.first().map_or(usize::MAX, |&b| b as usize));
            path.0.len() == 1 && block.is_some_and(|b| keys(b).is_empty() && !matches!(b, Block::Paragraph(p) if has_marks(p)))
        };
        let changed = fix.cut.iter().map(|c| &c.0).chain(&fix.starts_page).chain(&fix.loosen).chain(&fix.shrink);
        // A break can be all a field shows, which goes with it, or a tracked change.
        let alone = |(path, at): &(Path, u32)| {
            pos::para(blocks, path).is_some_and(|p| {
                let here = text::flat(p).spans.iter().position(|s| *s == (*at, at + 1)).map(|i| &p.content[i]);
                here.is_some_and(|i| matches!(i, Inline::Break { kind: BreakKind::Page, .. }) && !in_change(i))
                    && whole_fields(p, *at, at + 1) == (*at, at + 1)
            })
        };
        // Two tables with nothing between them are one, and the text can't end with one.
        let table = |k: Option<u32>| k.and_then(|k| blocks.get(k as usize)).is_some_and(|b| matches!(b, Block::Table(_)));
        let apart = |run: &[u32]| {
            let (before, after) = (run[0].checked_sub(1), run[run.len() - 1] + 1);
            !table(before) || (after as usize) < blocks.len() && !table(Some(after))
        };
        fix.delete.len() < blocks.len()
            && changed.into_iter().all(free)
            && fix.delete.iter().all(|&b| free(&Path::top(b)))
            && fix.cut.iter().all(alone)
            && fix.delete.chunk_by(|a, b| a + 1 == *b).all(apart)
    }

    fn page_gap(&self, i: usize, memo: &Memo) -> Option<PageGap> {
        let page = &self.pages[i];
        if page.blank {
            let next = self.pages.get(i + 1)?;
            let section = self.sections.get(next.section)?;
            let why = match section.section.start.as_str() {
                "oddPage" => Why::OddPage,
                "evenPage" => Why::EvenPage,
                _ => return None,
            };
            return Some(blank(i, page, why, self.first_path(section.first)?, 1, Fix::default()));
        }
        let parts: Vec<PagePart> = page.parts().collect();
        // (Looked at last, as it goes through all of a table that's on many pages.)
        self.gap_on(i, &parts, memo).filter(|_| !parts.iter().any(|p| self.floats_on(p, memo)))
    }

    fn gap_on(&self, i: usize, parts: &[PagePart], memo: &Memo) -> Option<PageGap> {
        let page = &self.pages[i];
        let last = *parts.last()?;
        let s = self.stretch(&last, memo);
        let shows = |s: &Stretch| s.on().iter().any(|u| !self.is_empty(s.section, u));
        if !shows(&s) && parts[..parts.len() - 1].iter().all(|p| !shows(&self.stretch(p, memo))) {
            let alone = parts.len() == 1 && page.footnotes.is_empty() && page.endnotes.is_empty() && !self.has_artwork(page);
            return if alone && self.pages.len() > 1 { self.blank_page(i, &s) } else { None };
        }
        if self.sections[s.section].section.column_boxes().len() > 1 || !shows(&s) {
            return None;
        }
        self.early_end(i, &last, &s, memo).or_else(|| self.empty_middle(i, &last, &s))
    }

    // ---- what's on a page ----

    fn stretch(&self, part: &PagePart, memo: &Memo) -> Stretch {
        let blocks = &self.sections[part.section].flow.blocks;
        let (story, ids) = (doc_blocks(&self.doc), HashMap::new());
        let mut from = blocks.partition_point(|b| b.bottom_y() <= part.top + 0.01);
        // From the last thing before it that shows.
        for _ in 0..MOST_BEFORE {
            let Some(before) = from.checked_sub(1) else { break };
            from = before;
            if !matches!(&blocks[before], BlockBox::Para(p) if self.empty_para(p)) && !matches!(blocks[before], BlockBox::Empty { .. }) {
                break;
            }
        }
        let mut units: Vec<Unit> = Vec::new();
        let limit = part.bottom + part.notes_bottom;
        for (k, b) in blocks.iter().enumerate().skip(from) {
            if matches!(b, BlockBox::Table(_)) {
                // (Only those near the page.)
                let mut kept = memo.rows.borrow_mut();
                if kept.as_ref().is_none_or(|m| m.0 != (part.section, k)) {
                    let mut rows = Vec::new();
                    push_block_units(b, k, &mut 0, 0.0, story, &ids, &mut rows);
                    *kept = Some(((part.section, k), rows));
                }
                let rows = kept.as_ref().map_or(&[][..], |m| &m.1);
                let near = rows.partition_point(|u| u.top < part.top - 0.01).saturating_sub(1);
                let past = rows.partition_point(|u| u.top <= limit);
                units.extend_from_slice(&rows[near.min(past)..(past + 1).min(rows.len())]);
            } else {
                push_block_units(b, k, &mut 0, 0.0, story, &ids, &mut units);
            }
            if units.last().is_some_and(|u| u.top > limit) {
                break;
            }
        }
        let first = units.partition_point(|u| u.top < part.top - 0.01);
        let end = units.partition_point(|u| u.top < part.bottom - 0.01).max(first);
        Stretch { section: part.section, units, first, end }
    }

    fn block(&self, si: usize, u: &Unit) -> &BlockBox {
        &self.sections[si].flow.blocks[u.block]
    }

    fn para_of(&self, si: usize, u: &Unit) -> Option<&ParaBox> {
        match self.block(si, u) {
            BlockBox::Para(p) => Some(p),
            _ => None,
        }
    }

    /// Whether a line has nothing that shows: one of an empty paragraph, or only a page break, with text after it.
    fn is_empty(&self, si: usize, u: &Unit) -> bool {
        self.para_of(si, u).is_some_and(|p| self.empty_para(p) || u.break_after && self.only_break(p, u.text.0))
    }

    fn only_break(&self, p: &ParaBox, k: usize) -> bool {
        let line = &p.layout.lines[k];
        let plain = p.path.0.len() == 1 && p.spec.label.is_none() && p.spec.frame.is_none() && !p.spec.floats;
        let said = || {
            Some(text::flat(pos::para(doc_blocks(&self.doc), &p.path)?).text.get(line.start as usize..line.end as usize)?.trim().is_empty())
        };
        plain && said() == Some(true)
    }

    /// A paragraph of the text with nothing in it that shows: at most spaces and breaks.
    fn empty_para(&self, p: &ParaBox) -> bool {
        p.path.0.len() == 1
            && p.spec.label.is_none()
            && p.spec.frame.is_none()
            && !p.spec.floats
            && pos::para(doc_blocks(&self.doc), &p.path).is_some_and(|q| says_nothing(q, false))
    }

    /// Whether anything floats from some text on a page.
    fn floats_on(&self, part: &PagePart, memo: &Memo) -> bool {
        let sf = &self.sections[part.section];
        let blocks = &sf.flow.blocks;
        let from = blocks.partition_point(|b| b.bottom_y() <= part.top + 0.01);
        let on = blocks[from..].iter().take_while(|b| b.top_y() < part.bottom + 0.01);
        on.into_iter().any(|b| self.floats_from(b, memo))
    }

    fn floats_from(&self, b: &BlockBox, memo: &Memo) -> bool {
        match b {
            BlockBox::Table(t) if t.float().is_some() => return true,
            BlockBox::Para(p) if p.around.is_some() || p.spec.floats || !p.spec.drawings.is_empty() || !p.spec.on_paper.is_empty() => {
                return true;
            }
            _ => {}
        }
        // (One that text doesn't go around isn't in the layout.)
        let Some(&k) = b.path().0.first() else { return false };
        *memo.floats.borrow_mut().entry(k).or_insert_with(|| {
            let mut found = Vec::new();
            floating_runs(doc_blocks(&self.doc).get(k as usize).map_or(&[], std::slice::from_ref), &mut found);
            !found.is_empty()
        })
    }

    /// Whether a page's header or footer has something large, such as a cover's picture.
    fn has_artwork(&self, page: &Page) -> bool {
        let Some(w) = word(&self.doc) else { return false };
        let stories = [page.header, page.footer].into_iter().flatten().filter_map(|s| w.headers.get(s));
        let mut found = Vec::new();
        stories.for_each(|s| floating_runs(&s.blocks, &mut found));
        let area = |run: &Element| {
            let extent = run.descendant(ns::WP, "extent")?;
            let side = |name: &str| Some(emu_px(Emu(extent.attr(name)?.parse().ok()?)));
            Some(side("cx")? * side("cy")?)
        };
        found.iter().filter_map(area).any(|a| a >= ARTWORK * page.width * page.height)
    }

    /// The first paragraph in a block of the text, to go to.
    fn first_path(&self, block: u32) -> Option<Vec<u32>> {
        let blocks = doc_blocks(&self.doc);
        let first = pos::story_start(blocks.get(block as usize..)?)?;
        let mut path = first.path.0;
        path[0] += block;
        Some(path)
    }

    fn path_of(&self, si: usize, u: &Unit) -> Option<Vec<u32>> {
        let block = *self.block(si, u).path().0.first()?;
        // (A row's first cell, when the file has one there.)
        let cell = u.row.map(|r| vec![block, r as u32, 0, 0]).filter(|p| pos::para(doc_blocks(&self.doc), &Path(p.clone())).is_some());
        cell.or_else(|| self.first_path(block))
    }

    /// Running text: a paragraph of more than one line that isn't a heading. Between two of those a page that someone
    /// chose to end is worth a word. Anywhere else it's the end of a chapter, a title page or the like.
    fn running(&self, si: usize, u: Option<&Unit>) -> bool {
        let Some(p) = u.and_then(|u| self.para_of(si, u)).filter(|p| !self.empty_para(p)) else { return false };
        p.layout.lines.iter().filter(|l| !l.frags.is_empty()).count() > 1 && !p.keep.with_next && !self.heads(p)
    }

    /// A heading or a caption, by what its style is called: a file's own are often "Chart Heading" and the like.
    fn heads(&self, p: &ParaBox) -> bool {
        let style = || pos::para(doc_blocks(&self.doc), &p.path)?.props.style.as_ref().and_then(|id| word(&self.doc)?.styles.get(id));
        style().is_some_and(|s| {
            let name = s.name.to_ascii_lowercase();
            ["heading", "title", "caption"].iter().any(|n| name.contains(n))
        })
    }

    // ---- blank pages ----

    fn blank_page(&self, i: usize, s: &Stretch) -> Option<PageGap> {
        let (si, page) = (s.section, &self.pages[i]);
        if self.sections[si].section.column_boxes().len() > 1 {
            return None;
        }
        let found = |why, at: &Unit, count: usize, fix| Some(blank(i, page, why, self.path_of(si, at)?, count, fix));
        let before = i.checked_sub(1).map(|k| &self.pages[k]);
        let same = before.is_some_and(|p| !p.blank && p.last_part().section == si);
        let broke = s.before().filter(|u| same && u.break_after);
        let on = s.on();
        if same && s.before().is_some_and(|u| u.col_break) || on.iter().any(|u| u.col_break) {
            return None;
        }
        let Some((first, last)) = on.first().zip(on.last()) else {
            // Nothing but the end of the text after a break.
            let u = broke?;
            return found(Why::PageBreak, u, 1, self.without_break(si, u));
        };
        let started = match broke {
            Some(_) => Started::AfterBreak,
            None if !same => Started::Anyway,
            None if first.line == 0 && first.keep.page_break_before => Started::Set,
            None => Started::Full,
        };
        // The empty paragraphs at the foot of the page before, and only there.
        let top = before.map_or(f64::MAX, |p| p.last_part().top - 0.01);
        let empty = |u: &&Unit| same && u.top >= top && !u.break_after && !u.col_break && self.is_empty(si, u);
        let run = s.units[..s.first].iter().rev().take_while(empty).count();
        let run = &s.units[s.first - run..s.first];
        // The space before and after a line's paragraph, which a page's first line doesn't show.
        let space = |u: &Unit| self.para_of(si, u).map_or((0.0, 0.0), |p| (p.spec.space_before, p.spec.space_after));
        // Whether the last line here has room on the page before once what's from `y` down to it is gone.
        let fits = |y: f64, units: &[Unit]| {
            let room = before.map_or(f64::MIN, |p| room_end(p, &p.last_part()) - y);
            units.first().is_some_and(|u| space(u).0 + last.bottom - last.spare - u.top <= room + 0.01)
        };
        // The same without the break before the page, which can have a line of its own.
        // (A paragraph here that's set to start a page would do so still.)
        let unbroken = |u: &Unit| {
            let fix = self.without_break(si, u);
            let starts = on.iter().any(|u| u.line == 0 && u.keep.page_break_before);
            if !starts && fits(if fix.delete.is_empty() { u.bottom + space(u).1 } else { u.top }, on) {
                fix
            } else {
                Fix::default()
            }
        };
        let unrun = || {
            let from = &s.units[s.first - run.len()];
            if fits(from.top, &on[on.len() - 1..]) {
                self.without(s, &s.units[s.first - run.len()..s.end - 1])
            } else {
                Fix::default()
            }
        };
        let ends = self.ends_section(si, last);
        let more = i + 1 < self.pages.len();

        if last.break_after {
            if matches!(started, Started::Anyway | Started::AfterBreak) {
                // It would start a page without this break.
                return found(Why::PageBreak, last, 1, self.without(s, on));
            }
            if started == Started::Full && !run.is_empty() {
                return found(Why::PushedBreak, last, 1, unrun());
            }
            // What comes after goes on starting a page.
            let why = if started == Started::Set { Why::PageBreak } else { Why::PushedBreak };
            return found(why, last, 1, self.without_start(s));
        }
        if s.next().is_none() && (more || ends) {
            // The page has the end of its section.
            let fix = match (&started, broke) {
                (Started::AfterBreak, Some(u)) => {
                    return found(Why::PageBreak, u, 1, unbroken(u));
                }
                (Started::Full, _) if !run.is_empty() => unrun(),
                (Started::Full, _) => self.shrunk(i, s),
                _ => Fix::default(),
            };
            return found(Why::SectionBreak, last, 1, fix);
        }
        if s.next().is_none() {
            // The document ends here.
            if let Some(u) = broke {
                return found(Why::PageBreak, u, 1, unbroken(u));
            }
            if started == Started::Anyway {
                // (One that goes on on the same page is only here for want of room, or on other paper.)
                if !matches!(self.sections[si].section.start.as_str(), "nextPage" | "oddPage" | "evenPage") {
                    return None;
                }
                let path = self.first_path(self.sections[si].first.checked_sub(1)?)?;
                return Some(blank(i, page, Why::NewSection, path, 1, Fix::default()));
            }
            if started == Started::Full && s.before().is_some_and(|u| u.row.is_some()) {
                // It has to end with a paragraph.
                if on.len() == 1 {
                    return found(Why::AfterTable, first, 1, self.shrunk(i, s));
                }
                return found(Why::EmptyParagraphs, first, self.paragraphs(on), self.shrunk(i, s));
            }
        }
        let fix = if started == Started::Set && s.next().is_some() { self.without_start(s) } else { self.without(s, on) };
        found(Why::EmptyParagraphs, first, self.paragraphs(on), fix)
    }

    /// Deletes all of a blank page that the text after it has to go on starting a page below.
    fn without_start(&self, s: &Stretch) -> Fix {
        let (fix, next) = (self.without(s, s.on()), s.next().and_then(|u| Some((u, self.para_of(s.section, u)?))));
        let (Some((u, p)), false) = (next, fix.nothing()) else { return Fix::default() };
        // (A paragraph with some of it on the page before would take that along.)
        let all = u.sub == 0 || s.on().first().is_some_and(|f| f.block == u.block && f.line == 0);
        if all {
            Fix { starts_page: Some(p.path.clone()), ..fix }
        } else {
            Fix::default()
        }
    }

    fn ends_section(&self, si: usize, u: &Unit) -> bool {
        let block = self.block(si, u).path().0.first().and_then(|&k| doc_blocks(&self.doc).get(k as usize));
        block.is_some_and(|b| ends_section(b).is_some())
    }

    fn paragraphs(&self, units: &[Unit]) -> usize {
        units.chunk_by(|a, b| a.block == b.block).count()
    }

    /// Deletes what's in `units`, a part of `s` with nothing that shows: whole paragraphs, and only the page breaks in one
    /// that goes on around them. Nothing, if that wouldn't be all of it.
    fn without(&self, s: &Stretch, units: &[Unit]) -> Fix {
        let mut fix = Fix::default();
        for of in units.chunk_by(|a, b| a.block == b.block) {
            let Some(p) = self.para_of(s.section, &of[0]) else { return Fix::default() };
            let Some(q) = pos::para(doc_blocks(&self.doc), &p.path) else { return Fix::default() };
            if of.len() == p.layout.lines.len() {
                if !says_nothing(q, true) || self.ends_section(s.section, &of[0]) {
                    return Fix::default();
                }
                fix.delete.push(p.path.block());
            } else {
                for u in of {
                    let Some(at) = break_at(p, q, u) else { return Fix::default() };
                    fix.cut.push((p.path.clone(), at));
                }
            }
        }
        fix
    }

    /// Takes out the break that ends line `u`, with its paragraph when that has nothing else.
    fn without_break(&self, si: usize, u: &Unit) -> Fix {
        let Some(p) = self.para_of(si, u).filter(|p| p.path.0.len() == 1) else { return Fix::default() };
        let Some(q) = pos::para(doc_blocks(&self.doc), &p.path) else { return Fix::default() };
        if p.layout.lines.len() == 1 && says_nothing(q, true) && !self.ends_section(si, u) {
            return Fix { delete: vec![p.path.block()], ..Fix::default() };
        }
        Fix { cut: break_at(p, q, u).map(|at| (p.path.clone(), at)).into_iter().collect(), ..Fix::default() }
    }

    /// Makes the last empty paragraph on page `i`, `s`, small enough for the page before, if it has the room, and deletes the
    /// others.
    fn shrunk(&self, i: usize, s: &Stretch) -> Fix {
        let (Some(page), Some(before)) = (i.checked_sub(1).map(|k| &self.pages[k]), s.before()) else { return Fix::default() };
        let Some(p) = s.on().last().and_then(|u| self.para_of(s.section, u)) else { return Fix::default() };
        let only = p.layout.lines.len() == 1 && pos::para(doc_blocks(&self.doc), &p.path).is_some_and(|p| text::len(p) == 0);
        // (On a grid, a line is never less than one step of it.)
        let after = self.para_of(s.section, before).map_or(0.0, |p| p.spec.space_after);
        if !only || p.spec.grid.is_some() || room_end(page, &page.last_part()) - before.bottom - after < SHRUNK - 0.01 {
            return Fix::default();
        }
        let others = &s.on()[..s.on().len() - 1];
        let fix = self.without(s, others);
        if fix.nothing() && !others.is_empty() {
            return Fix::default();
        }
        Fix { shrink: Some(p.path.clone()), ..fix }
    }

    // ---- gaps ----

    /// Why page `i` ends well above its foot, if it does.
    fn early_end(&self, i: usize, part: &PagePart, s: &Stretch, memo: &Memo) -> Option<PageGap> {
        let (si, page) = (s.section, &self.pages[i]);
        let next = self.pages.get(i + 1).filter(|p| !p.blank)?;
        let end = room_end(page, part);
        let shown = s.first + s.on().iter().rposition(|u| !self.is_empty(si, u))?;
        let (u, last) = (&s.units[shown], &s.units[s.end - 1]);
        let bottom = u.bottom - u.spare;
        if end - bottom < LARGE * (page.notes_bottom - page.body_y) || self.floats_on(&next.part(), memo) {
            return None;
        }
        let y = |at: f64| part.body_y + at - part.top;
        let found = |why, path, count, loosen| {
            let fix = Fix { loosen, ..Fix::default() };
            Some(PageGap { page: i, blank: false, why, top: y(bottom), bottom: y(end), path, count, fixable: false, fix })
        };
        // What someone chose is only said, as they may want it so.
        if next.section != si {
            let after = self.stretch(&next.part(), memo);
            let (this, other) = (&self.sections[si].section, &self.sections[next.section].section);
            let paper = (this.page_width, this.page_height) == (other.page_width, other.page_height);
            let chosen = paper && matches!(other.start.as_str(), "nextPage" | "oddPage" | "evenPage");
            let text = self.running(si, Some(u)) && self.running(next.section, after.on().first());
            return if chosen && text {
                found(Why::SectionBreak, self.path_of(next.section, after.on().first()?)?, 1, Vec::new())
            } else {
                None
            };
        }
        let start = s.next()?;
        // (Not past a blank page, which says enough.)
        let foot = next.part().bottom;
        let after = s.units[s.end..].iter().take_while(|u| u.top < foot - 0.01).find(|u| !self.is_empty(si, u));
        let text = self.running(si, Some(u)) && self.running(si, after);
        if last.break_after {
            return if text { found(Why::PageBreak, self.path_of(si, last)?, 1, Vec::new()) } else { None };
        }
        if last.col_break {
            return None;
        }
        if start.line == 0 && start.keep.page_break_before {
            return if text { found(Why::StartsPage, self.path_of(si, start)?, 1, Vec::new()) } else { None };
        }
        // The page had no room for something. What's in it below the last thing that shows is empty paragraphs.
        let room = end - last.bottom;
        if end - bottom > 2.0 * room {
            let empty = &s.units[shown + 1..s.end];
            return if text {
                found(Why::EmptyParagraphs, self.path_of(si, empty.first()?)?, self.paragraphs(empty), Vec::new())
            } else {
                None
            };
        }
        // What didn't fit: the first that would have ended below the foot of the page.
        let above = if self.sections[si].flow.may_float { 0.0 } else { (start.top - last.bottom).max(0.0) };
        let over = s.end + s.units[s.end..].iter().position(|u| above + u.bottom - u.spare - start.top > room + 0.01)?;
        // And that the page ends where it does for that.
        if keep_back(&s.units, over, s.first) != s.end
            || s.units[s.end..=over].iter().any(|u| matches!(self.block(si, u), BlockBox::Preview { .. }))
        {
            return None;
        }
        let u = &s.units[over];
        let whole = self.para_of(si, u).filter(|_| u.keep.together && u.line > 0);
        // What of it has to be there at the least: it, the lines of its paragraph before it, or the paragraphs before that.
        let own = if whole.is_some() { over - u.line } else { over };
        let chain = &s.units[s.end..own.max(s.end)];
        let kept: Vec<&ParaBox> = chain
            .chunk_by(|a, b| a.block == b.block)
            .filter_map(|of| self.para_of(si, &of[0]).filter(|p| p.keep.with_next && !self.heads(p) && !self.empty_para(p)))
            .collect();
        let tall = |units: &[Unit]| units.first().zip(units.last()).map_or(0.0, |(a, b)| b.bottom - a.top);
        let (held, lines) = (tall(chain), if whole.is_some() { tall(&s.units[own..over]) } else { 0.0 });
        let half = room / 2.0;
        // (Without what keeps it there, a picture would be on another page than its caption.)
        let object = |u: &&Unit| self.para_of(si, u).is_some_and(|p| has_object(p, u.text.0));
        if let Some(u) = chain.iter().filter(object).max_by(|a, b| (a.bottom - a.top).total_cmp(&(b.bottom - b.top))) {
            let p = self.para_of(si, u).filter(|p| held >= half && self.has_picture(p, u.text.0))?;
            return found(Why::KeptPicture, p.path.0.clone(), 1, Vec::new());
        }
        if let Some(p) = kept.first().filter(|_| held >= half) {
            let paths: Vec<Path> = kept.iter().map(|p| p.path.clone()).collect();
            return found(Why::KeepNext, p.path.0.clone(), paths.len(), paths);
        }
        if let Some(p) = whole.filter(|p| lines >= half && !(own..over).any(|k| has_object(p, s.units[k].text.0))) {
            return found(Why::KeepLines, p.path.0.clone(), 1, vec![p.path.clone()]);
        }
        if u.bottom - u.spare - u.top < half {
            return None;
        }
        if u.row.is_some() {
            return found(Why::TableRow, self.path_of(si, u)?, 1, Vec::new());
        }
        let p = self.para_of(si, u)?;
        self.has_picture(p, u.text.0).then(|| found(Why::Picture, p.path.0.clone(), 1, Vec::new()))?
    }

    /// Whether the tallest thing in line `k` of a paragraph is a picture.
    fn has_picture(&self, p: &ParaBox, k: usize) -> bool {
        let Some(q) = pos::para(doc_blocks(&self.doc), &p.path) else { return false };
        let tall = p.layout.lines[k].frags.iter().filter_map(|f| match f.kind {
            FragKind::Object { inline, height, depth } => Some((height + depth, inline)),
            _ => None,
        });
        let tallest = tall.max_by(|a, b| a.0.total_cmp(&b.0));
        tallest.and_then(|t| q.content.get(t.1 as usize)).is_some_and(|i| match i {
            Inline::Image(_) => true,
            Inline::Raw { xml } => xml.descendant(ns::PIC, "pic").is_some(),
            _ => false,
        })
    }

    /// The tallest run of empty paragraphs between running text on page `i`, when that's a large gap.
    fn empty_middle(&self, i: usize, part: &PagePart, s: &Stretch) -> Option<PageGap> {
        let (si, page, on) = (s.section, &self.pages[i], s.on());
        let shown: Vec<usize> = (0..on.len()).filter(|&k| !self.is_empty(si, &on[k])).collect();
        let tall = |w: &[usize]| on[w[1]].top - (on[w[0]].bottom - on[w[0]].spare);
        let w = shown.windows(2).filter(|w| w[1] - w[0] > 2).max_by(|a, b| tall(a).total_cmp(&tall(b)))?;
        let (a, b) = (&on[w[0]], &on[w[1]]);
        if tall(w) < LARGE * (page.notes_bottom - page.body_y) || !self.running(si, Some(a)) || !self.running(si, Some(b)) {
            return None;
        }
        let empty = &on[w[0] + 1..w[1]];
        let y = |at: f64| part.body_y + at - part.top;
        Some(PageGap {
            page: i,
            blank: false,
            why: Why::EmptyParagraphs,
            top: y(a.bottom - a.spare),
            bottom: y(b.top),
            path: self.path_of(si, &empty[0])?,
            count: self.paragraphs(empty),
            fixable: false,
            fix: Fix::default(),
        })
    }

    // ---- closing one ----

    /// Closes the gap on a page as one change, when nothing else changes with it. Answers whether it did.
    pub(super) fn close_gap(&mut self, host: &mut dyn Measurer, page: usize) -> bool {
        self.layout(host);
        let found = self.find_page_gaps().into_iter().find(|g| g.page == page && g.fixable);
        let Some(gap) = found.filter(|_| self.story == StoryId::Body) else { return false };
        let (fix, was, refused) = (gap.fix, self.sel.clone(), self.refused());
        let caret = |path: &Path| Selection::caret(Pos::new(path.clone(), 0));
        self.history.seal();
        self.begin_group();
        for path in &fix.loosen {
            self.sel = caret(path);
            let off = Some(false);
            let next = gap.why == Why::KeepNext;
            self.set_para_format(&ParaFormat { keep_next: off.filter(|_| next), keep_lines: off.filter(|_| !next), ..Default::default() });
        }
        if let Some(path) = &fix.starts_page {
            self.sel = caret(path);
            self.set_para_format(&ParaFormat { page_break_before: Some(true), ..Default::default() });
        }
        if let Some(path) = &fix.shrink {
            self.sel = caret(path);
            self.set_size(2);
            self.line_spacing(1.0);
            self.set_indents(ParaIndents { before: Some(0), after: Some(0), ..Default::default() });
            self.pending = None;
        }
        self.sel = was;
        for (path, at) in fix.cut.iter().rev() {
            self.sel = Selection { anchor: Pos::new(path.clone(), *at), focus: Pos::new(path.clone(), at + 1) };
            self.delete_forward(false);
        }
        let mut done = true;
        // From the last one on, so the others stay where they are.
        for run in fix.delete.chunk_by(|a, b| a + 1 == *b).rev() {
            done &= self.delete_blocks(&[], run[0], run[run.len() - 1]).is_ok();
        }
        self.end_group();
        done && self.refused() == refused
    }
}

impl Fix {
    fn nothing(&self) -> bool {
        self.delete.is_empty() && self.cut.is_empty()
    }
}

/// All of page `i` as a gap.
fn blank(i: usize, page: &Page, why: Why, path: Vec<u32>, count: usize, fix: Fix) -> PageGap {
    PageGap { page: i, blank: true, why, top: 0.0, bottom: page.height, path, count, fixable: false, fix }
}

/// Where the page break that ends a line is in its paragraph.
fn break_at(p: &ParaBox, q: &Paragraph, u: &Unit) -> Option<u32> {
    let line = p.layout.lines.get(u.text.0).filter(|_| u.break_after)?;
    let at = text::flat(q).text.get(line.text_end as usize..line.end as usize)?.find(text::PAGE_BREAK)?;
    Some(line.text_end + at as u32)
}

/// Whether line `k` of a paragraph has something in it that isn't text.
fn has_object(p: &ParaBox, k: usize) -> bool {
    p.layout.lines[k].frags.iter().any(|f| matches!(f.kind, FragKind::Object { .. }))
}

/// Where a page's room for text ends, above its footnotes, in the flow.
fn room_end(page: &Page, part: &PagePart) -> f64 {
    part.top + part.notes_bottom - notes_height(page) - part.body_y
}

/// Whether text or a break is a tracked change.
fn in_change(i: &Inline) -> bool {
    match i {
        Inline::Text(r) => !r.tracked.is_empty(),
        Inline::Break { origin, .. } => origin.get().is_some_and(|o| !o.is(ns::W, "r")),
        _ => false,
    }
}

/// Whether a paragraph has at most spaces, breaks and marks that don't show in it. With `loses`, none of those marks can be
/// one that something else refers to, nor anything there a tracked change, which someone has yet to settle.
fn says_nothing(p: &Paragraph, loses: bool) -> bool {
    let mut back = None;
    let (added, gone) = mark_changes(p);
    if loses && (added || gone || p.content.iter().any(in_change)) {
        return false;
    }
    p.content.iter().all(|i| match i {
        Inline::Text(r) => r.text.chars().all(char::is_whitespace),
        Inline::Break { .. } => true,
        Inline::Image(_) => false,
        Inline::Raw { xml } if !xml.in_ns(ns::W) => false,
        Inline::Raw { xml } => match xml.local.as_str() {
            "proofErr" => true,
            // (Word's own, for where the caret was.)
            "bookmarkStart" if xml.attr_ns(ns::W, "name") == Some("_GoBack") => {
                back = xml.attr_ns(ns::W, "id");
                true
            }
            "bookmarkEnd" if back.is_some() && xml.attr_ns(ns::W, "id") == back => true,
            "bookmarkStart" | "bookmarkEnd" => !loses,
            _ => false,
        },
    })
}
