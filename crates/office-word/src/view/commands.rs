//! Editing commands: moving the caret, typing, formatting, lists, tables, pictures, links,
//! page setup, headers and footers, find and replace, undo.

use office_core::drawing::{said, Color, ColorBase, Rgb};
use office_core::formats::docx::{cell_mark, read_blocks_in};
use office_core::model::{Block, Cell, Image, Inline, Link, Origin, Paragraph, Row, RunProps, Strike, Table};
use office_core::units::{Emu, FontSize, Percent};
use office_core::xml::{ns, Element};
use office_engine::collab::{self, Stays};
use office_engine::edit::{self, Edit, Splice};
use office_engine::flow::ParaBox;
use office_engine::measure::Measurer;
use office_engine::para::{self, Ctx, LineEnd};
use office_engine::pos::{self, Path, Pos, Press, Selection};
use office_engine::text;
use serde::{Deserialize, Serialize};

use super::drawing_edit::Change;
use super::resolve::emu_px;
use super::section_edit::{ends_section, set_section_end};
use super::state::ImageState;
use super::{StoryId, WStep, WordView};
use crate::{word, word_mut, ListKind, NoteKind, StoryKind};

/// The resolver also removes move boundaries and repairs table spans. Neither appears
/// in the list of revisions. Keep those blocks in its input even at the edges of a story.
fn review_candidate(block: &Block) -> bool {
    match block {
        Block::Paragraph(p) => {
            if p.origin
                .get()
                .and_then(|o| o.path(ns::W, &["pPr", "rPr"]))
                .is_some_and(|r| r.elements().any(|e| e.local.starts_with("move")))
                || p.content.iter().any(|i| matches!(i, Inline::Raw { .. }))
            {
                return true;
            }
        }
        Block::Table(_) | Block::Raw { .. } => return true,
    }
    !crate::revisions::list_in(std::slice::from_ref(block)).is_empty()
}

/// Whether two blocks are the same, markup kept from the file included (which the model's
/// comparison leaves out). Origins count by identity: a hyperlink's wrapper is found by its
/// runs' origins, so a copy of one isn't the same.
pub(crate) fn same_block(a: &Block, b: &Block) -> bool {
    fn origin(a: &Origin, b: &Origin) -> bool {
        a.id() == b.id()
    }
    // Origins first: a block that changed has a new one, and comparing them is cheap.
    let quick = match (a, b) {
        (Block::Paragraph(x), Block::Paragraph(y)) => origin(&x.origin, &y.origin) && x.content.len() == y.content.len(),
        (Block::Table(x), Block::Table(y)) => origin(&x.origin, &y.origin) && x.rows.len() == y.rows.len(),
        _ => true,
    };
    if !quick || a != b {
        return false;
    }
    match (a, b) {
        (Block::Paragraph(a), Block::Paragraph(b)) => {
            origin(&a.origin, &b.origin)
                && a.content.iter().zip(&b.content).all(|(x, y)| match (x, y) {
                    (Inline::Text(x), Inline::Text(y)) => origin(&x.origin, &y.origin),
                    (Inline::Break { origin: x, .. }, Inline::Break { origin: y, .. }) => origin(x, y),
                    (Inline::Image(x), Inline::Image(y)) => origin(&x.origin, &y.origin),
                    _ => true,
                })
        }
        (Block::Table(a), Block::Table(b)) => {
            origin(&a.origin, &b.origin)
                && a.rows.iter().zip(&b.rows).all(|(x, y)| {
                    origin(&x.origin, &y.origin)
                        && x.cells
                            .iter()
                            .zip(&y.cells)
                            .all(|(c, d)| origin(&c.origin, &d.origin) && c.blocks.iter().zip(&d.blocks).all(|(e, f)| same_block(e, f)))
                })
        }
        _ => true,
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Move {
    Left,
    Right,
    Up,
    Down,
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
    DocStart,
    DocEnd,
    PageUp,
    PageDown,
}

/// A line at the side of a table's columns, in pixels on its page.
#[derive(Clone, Debug, Serialize)]
pub struct TableEdge {
    /// The table's path.
    pub table: Vec<u32>,
    /// Which line, from 0 before the first column.
    pub edge: usize,
    /// How wide the columns show.
    pub widths: Vec<f64>,
    /// How far from the text's edge the table starts.
    pub indent: f64,
    /// Its columns go from the right.
    pub rtl: bool,
    pub x: f64,
    pub top: f64,
    pub bottom: f64,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Toggle {
    Bold,
    Italic,
    Underline,
    Strike,
    SmallCaps,
    Superscript,
    Subscript,
}

/// Where `query` is in a paragraph's text.
fn matches_in(p: &Paragraph, query: &str, match_case: bool, whole_word: bool) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    if query.is_empty() {
        return out;
    }
    let q = query.as_bytes();
    let flat = text::flat(p);
    // Text deleted with tracking on is still in the paragraph, struck through; it isn't
    // there to find (or to replace again).
    let deleted: Vec<(u32, u32)> = p
        .content
        .iter()
        .zip(&flat.spans)
        .filter(|(inline, _)| matches!(inline, Inline::Text(r) if r.tracked.deleted.is_some()))
        .map(|(_, &span)| span)
        .collect();
    let live = |a: usize, b: usize| !deleted.iter().any(|&(da, db)| (da as usize) < b && a < db as usize);
    // "Figure 1" has a field's marks in it, which don't show.
    let mut cuts: Vec<(usize, u32)> = Vec::new();
    let mut shown = std::borrow::Cow::Borrowed(flat.text.as_str());
    if p.content.iter().any(super::fields::is_mark) {
        let mut text = String::new();
        for (inline, &(a, b)) in p.content.iter().zip(&flat.spans) {
            if super::fields::is_mark(inline) {
                cuts.push((text.len(), b - a));
            } else {
                text.push_str(&flat.text[a as usize..b as usize]);
            }
        }
        shown = text.into();
    }
    let whole =
        |at: usize, end: bool| at + cuts.iter().take_while(|c| if end { c.0 < at } else { c.0 <= at }).map(|c| c.1 as usize).sum::<usize>();
    let word = |a: usize, b: usize| {
        let before = shown[..a].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
        let after = shown[b..].chars().next().is_none_or(|c| !c.is_alphanumeric());
        before && after
    };
    let mut done = 0;
    let mut check = |a: usize, b: usize| {
        if a >= done && (!whole_word || word(a, b)) && live(whole(a, false), whole(b, true)) {
            out.push((whole(a, false) as u32, whole(b, true) as u32));
            done = b;
        }
    };
    if match_case || query.is_ascii() && shown.is_ascii() {
        for (a, t) in shown.as_bytes().windows(q.len()).enumerate() {
            if if match_case { t == q } else { t.eq_ignore_ascii_case(q) } {
                check(a, a + q.len());
            }
        }
    } else {
        for (a, b) in text::find_ci(&shown, query) {
            check(a, b);
        }
    }
    out
}

impl WordView {
    // ---- selection ----

    pub fn selection(&self) -> &Selection {
        &self.sel
    }

    pub fn story(&self) -> StoryId {
        self.story
    }

    /// The body's blocks.
    pub fn body(&self) -> &[Block] {
        self.blocks(StoryId::Body)
    }

    /// The blocks of the story the caret is in.
    pub fn current_blocks(&self) -> &[Block] {
        self.blocks(self.story)
    }

    pub fn set_selection(&mut self, sel: Selection) {
        self.sel = self.clamp(sel);
        self.pending = None;
        self.goal_x = None;
        self.caret_near = None;
        self.pressed = None;
        self.history.seal();
    }

    /// `pos`, or an edge of the form field it's inside: the marks that make up the field aren't
    /// places to edit.
    fn off_field(&self, pos: Pos, forward: bool) -> Pos {
        let Some(p) = pos::para(self.blocks(self.story), &pos.path) else { return pos };
        match super::resolve::form_fields(p).iter().find(|f| f.start < pos.offset && pos.offset < f.end) {
            Some(f) => Pos::new(pos.path, if forward { f.end } else { f.start }),
            None => pos,
        }
    }

    /// A selection with both ends on paragraphs that exist, at offsets they have.
    pub(crate) fn clamp(&self, sel: Selection) -> Selection {
        let blocks = self.blocks(self.story);
        let fix = |p: Pos| -> Pos {
            match pos::para(blocks, &p.path) {
                Some(para) => {
                    let len = text::len(para);
                    let mut off = p.offset.min(len);
                    let flat = text::flat(para);
                    while off > 0 && !flat.text.is_char_boundary(off as usize) {
                        off -= 1;
                    }
                    Pos::new(p.path, off)
                }
                None => pos::story_start(blocks).unwrap_or(Pos::start()),
            }
        };
        Selection { anchor: fix(sel.anchor), focus: fix(sel.focus) }
    }

    /// A click on a page: places the caret (or extends the selection with shift), selects a word
    /// on a double click and a paragraph on a triple click. A click on a picture selects it.
    pub fn click(&mut self, host: &mut dyn Measurer, page: usize, x: f64, y: f64, extend: bool, count: u32) -> bool {
        self.story_page = self.story_page_at(page);
        if !extend && self.click_drawing(host, page, x, y) {
            return true;
        }
        let Some(at) = self.hit(host, page, x, y) else { return false };
        if extend {
            let anchor = self.sel.anchor.clone();
            let sel = pos::whole_cells(self.blocks(self.story), Selection { anchor, focus: at });
            self.set_selection(sel);
            return true;
        }
        let blocks = self.blocks(self.story);
        let Some(p) = pos::para(blocks, &at.path) else { return false };
        let flat = text::flat(p);
        match count {
            2 => {
                // Double-clicking a picture keeps only the picture selected instead of expanding
                // into adjacent punctuation via word selection.
                if let Some(sel) = self.image_at(host, page, x, y) {
                    self.set_selection(sel);
                    self.pick_selected();
                    self.pressed = Some(Press::new(self.sel.clone(), 1));
                    return true;
                }
                let (a, b) = para::word_at(&flat.text, at.offset);
                self.set_selection(Selection { anchor: Pos::new(at.path.clone(), a), focus: Pos::new(at.path, b) });
            }
            n if n >= 3 => {
                let len = flat.text.len() as u32;
                self.set_selection(Selection { anchor: Pos::new(at.path.clone(), 0), focus: Pos::new(at.path, len) });
            }
            _ => {
                // A picture under the pointer is selected whole.
                if let Some(sel) = self.image_at(host, page, x, y) {
                    self.set_selection(sel);
                    self.pick_selected();
                    self.pressed = Some(Press::new(self.sel.clone(), 1));
                    return true;
                }
                self.set_selection(Selection::caret(at));
                self.caret_near = Some((page, x));
                self.pick_prompt();
            }
        }
        self.pressed = Some(Press::new(self.sel.clone(), count));
        true
    }

    /// The page a header or footer is edited on after a click on `page`: that one, if it's there too.
    pub(super) fn story_page_at(&self, page: usize) -> usize {
        let shows = |p: &super::Page| [p.header, p.footer].into_iter().flatten().any(|i| self.story == StoryId::Story(i));
        if self.pages.get(page).is_some_and(shows) {
            page
        } else {
            self.story_page
        }
    }

    /// The selection for a picture under a point, if there is one.
    pub(super) fn image_at(&mut self, host: &mut dyn Measurer, page: usize, x: f64, y: f64) -> Option<Selection> {
        let at = self.hit(host, page, x, y)?;
        if self.turn_of(host, &at.path) != 0 {
            return None;
        }
        let p = pos::para(self.blocks(self.story), &at.path)?.clone();
        let p = &p;
        let (pb, dx, dy) = self.find_box(host, &at.path)?;
        // (All of a header or footer is in one place, which can take laying it out to know.)
        let story = matches!(self.story, StoryId::Story(_)).then(|| self.box_page_origin(host, &at.path, 0.0));
        for line in &pb.layout.lines {
            // The paragraph can go on in another column or on another page.
            let (at_page, px0, py0) = match story {
                Some(at) => at,
                None => self.box_page_origin(host, &at.path, dy + pb.y + line.top + line.height / 2.0),
            };
            if at_page != page {
                continue;
            }
            let fx = x - px0 - dx;
            let fy = y - py0 - dy - pb.y;
            for f in &line.frags {
                if let para::FragKind::Object { inline, height, depth } = f.kind {
                    let top = line.top + line.baseline - height;
                    if fx >= f.x && fx <= f.x + f.width && fy >= top && fy <= top + height + depth {
                        let (_, start) = text::inline_at(p, f.start)?;
                        let _ = inline;
                        return Some(Selection { anchor: Pos::new(at.path.clone(), start), focus: Pos::new(at.path.clone(), f.end) });
                    }
                }
            }
        }
        None
    }

    /// The top left of the flow containing `path` on the page showing flow y `y`: (page, page x
    /// and y of the flow's x and y 0).
    pub(super) fn box_page_origin(&mut self, host: &mut dyn Measurer, path: &Path, y: f64) -> (usize, f64, f64) {
        match self.story {
            StoryId::Body => {
                let si = self.sections.iter().position(|s| path.0[0] >= s.first && path.0[0] <= s.last).unwrap_or(0);
                let (page, p) = self.part_at(si, self.sections[si].flow.page_y(path, y));
                (page, p.body_x, p.body_y - p.top)
            }
            StoryId::Story(i) => {
                let page = self.story_page;
                let height = self.story_flow(host, i, page).map(|f| f.height);
                let (x, y) = height.map_or((0.0, 0.0), |height| self.story_origin(page, i, height));
                (page, x, y)
            }
            StoryId::Note(note) => {
                let places = self
                    .pages
                    .iter()
                    .enumerate()
                    .flat_map(|(i, p)| super::note_places(p).into_iter().filter(|n| n.slice.note == note).map(move |n| (i, n)));
                let mut best = (self.story_page, 0.0, 0.0);
                for (i, n) in places {
                    best = (i, n.x, n.y);
                    if y < n.slice.bottom - 0.01 {
                        break;
                    }
                }
                best
            }
            StoryId::Box(_) => self.last_area.unwrap_or((self.story_page, 0.0, 0.0)),
        }
    }

    /// Drags the selection's focus to a point.
    pub fn drag(&mut self, host: &mut dyn Measurer, page: usize, x: f64, y: f64) {
        if let Some(at) = self.hit(host, page, x, y) {
            let text = pos::para(self.blocks(self.story), &at.path).map(|p| text::flat(p).text).unwrap_or_default();
            let sel = Press::drag(&mut self.pressed, &self.sel, at, &text);
            self.sel = pos::whole_cells(self.blocks(self.story), sel);
            Press::settle(&mut self.pressed, &self.sel);
            self.caret_near = None;
            self.pending = None;
        }
    }

    pub fn select_all(&mut self) {
        let blocks = self.blocks(self.story);
        if let (Some(a), Some(b)) = (pos::story_start(blocks), pos::story_end(blocks)) {
            self.set_selection(Selection { anchor: a, focus: b });
        }
    }

    /// A paragraph's laid-out box in the current story, with its offset in its flow.
    pub(crate) fn find_box(&mut self, host: &mut dyn Measurer, path: &Path) -> Option<(ParaBox, f64, f64)> {
        self.layout(host);
        match self.story {
            StoryId::Body => {
                let si = self.sections.iter().position(|s| path.0[0] >= s.first && path.0[0] <= s.last)?;
                self.sections[si].flow.find(path).map(|(p, x, y)| (p.clone(), x, y))
            }
            StoryId::Story(i) => {
                let flow = self.story_flow(host, i, self.story_page)?;
                flow.find(path).map(|(p, x, y)| (p.clone(), x, y))
            }
            StoryId::Note(i) => {
                let cached = self.note_shown(host, i, None)?;
                cached.flow.find(path).map(|(p, x, y)| (p.clone(), x, y))
            }
            StoryId::Box(_) => self.find_in_box(host, path),
        }
    }

    /// Which way the text at `path` in the current story is turned (see `FlowLayout::turn_of`).
    pub(super) fn turn_of(&mut self, host: &mut dyn Measurer, path: &Path) -> i8 {
        if path.cell().is_none() {
            return 0;
        }
        self.layout(host);
        match self.story {
            StoryId::Body => self.sections.iter().find(|s| path.0[0] >= s.first && path.0[0] <= s.last).map_or(0, |s| s.flow.turn_of(path)),
            StoryId::Story(i) => self.story_flow(host, i, self.story_page).map_or(0, |f| f.turn_of(path)),
            StoryId::Note(i) => self.note_shown(host, i, None).map_or(0, |n| n.flow.turn_of(path)),
            StoryId::Box(_) => self.turn_in_box(host, path),
        }
    }

    /// Moves the caret, or the selection's focus with `extend`.
    pub fn move_caret(&mut self, host: &mut dyn Measurer, m: Move, extend: bool) {
        let focus = self.sel.focus.clone();
        // In turned text the arrows go the way they point: along the lines is up and down.
        let m = match (m, self.turn_of(host, &focus.path)) {
            (Move::Down, 1) | (Move::Up, -1) => Move::Right,
            (Move::Up, 1) | (Move::Down, -1) => Move::Left,
            (Move::Left, 1) | (Move::Right, -1) => Move::Down,
            (Move::Right, 1) | (Move::Left, -1) => Move::Up,
            (m, _) => m,
        };
        // In a right-to-left paragraph the text goes on to the left: the arrows swap.
        let rtl = pos::para(self.blocks(self.story), &focus.path).is_some_and(|p| self.is_rtl(&p.props));
        let m = match (m, rtl) {
            (Move::Left, true) => Move::Right,
            (Move::Right, true) => Move::Left,
            (Move::WordLeft, true) => Move::WordRight,
            (Move::WordRight, true) => Move::WordLeft,
            (m, _) => m,
        };
        if extend && self.extend_cells(m) {
            return;
        }
        let collapse = !extend && !self.sel.is_collapsed();
        let goal = self.goal_x;
        let target = match m {
            Move::Left if collapse => self.sel.start().clone(),
            Move::Right if collapse => self.sel.end().clone(),
            Move::Left => step_char(self.blocks(self.story), &focus, false),
            Move::Right => step_char(self.blocks(self.story), &focus, true),
            Move::WordLeft | Move::WordRight => {
                let forward = m == Move::WordRight;
                let blocks = self.blocks(self.story);
                let flat = pos::para(blocks, &focus.path).map(text::flat).unwrap_or_default();
                let at_edge = if forward { focus.offset as usize >= flat.text.len() } else { focus.offset == 0 };
                if at_edge {
                    step_char(blocks, &focus, forward)
                } else {
                    Pos::new(focus.path.clone(), para::word_move(&flat.text, focus.offset, forward))
                }
            }
            Move::Up | Move::Down => {
                let Some(t) = self.vertical(host, &focus, m == Move::Down, goal) else { return };
                let keep_goal = self.goal_x;
                self.apply_move(t, extend);
                self.goal_x = keep_goal;
                return;
            }
            Move::LineStart | Move::LineEnd => {
                let Some((pb, _, _)) = self.find_box(host, &focus.path) else { return };
                let li = pb.layout.line_of(focus.offset, false);
                let line = &pb.layout.lines[li];
                let off = if m == Move::LineStart {
                    line.start
                } else {
                    let mut ctx = Ctx { host, measure: &mut self.measure, styles: &mut self.styles };
                    if line.ends == LineEnd::Wrap {
                        pb.layout.offset_at(&mut ctx, &pb.spec, li, f64::MAX)
                    } else {
                        line.text_end
                    }
                };
                Pos::new(focus.path.clone(), off)
            }
            Move::DocStart => pos::story_start(self.blocks(self.story)).unwrap_or(focus.clone()),
            Move::DocEnd => pos::story_end(self.blocks(self.story)).unwrap_or(focus.clone()),
            Move::PageUp | Move::PageDown => {
                let ov = self.overlay_core(host);
                let Some((page, x, y, _)) = ov.caret else { return };
                let n = self.pages.len();
                let target = if m == Move::PageDown { (page + 1).min(n.saturating_sub(1)) } else { page.saturating_sub(1) };
                match self.hit(host, target, x, y) {
                    Some(p) => p,
                    None => return,
                }
            }
        };
        self.apply_move(target, extend);
    }

    /// Moves the end of a selection of cells to the next one over. False when it isn't one, or goes on out of the table.
    fn extend_cells(&mut self, m: Move) -> bool {
        let Some((table, _)) = self.cells_selected() else { return false };
        let blocks = self.blocks(self.story);
        let Some(Block::Table(t)) = pos::blocks_at(blocks, table.container()).and_then(|b| b.get(table.block() as usize)) else {
            return false;
        };
        let n = table.0.len();
        let (r, c) = (self.sel.focus.path.0[n] as usize, self.sel.focus.path.0[n + 1] as usize);
        let cell = &t.rows[r].cells[c];
        let to = match m {
            Move::Left | Move::WordLeft => c.checked_sub(1).map(|c| (r, c)),
            Move::Right | Move::WordRight => Some((r, c + cell.col_span.max(1) as usize)),
            Move::Up => r.checked_sub(1).map(|r| (r, c)),
            Move::Down => Some((r + cell.row_span.max(1) as usize, c)),
            _ => return false,
        };
        let Some((r, c)) = to.and_then(|(r, c)| t.owner(r, c)) else { return !matches!(m, Move::Up | Move::Down) };
        let cell = [&table.0[..], &[r as u32, c as u32]].concat();
        let Some(first) = pos::first_para_from(blocks, &cell, 0) else { return true };
        let back = self.sel.anchor.path.0.starts_with(&cell);
        // Back in the cell it started in, that whole one is selected.
        let at = if back && self.sel.anchor.offset == 0 && self.sel.anchor.path == first {
            let last = pos::last_para_upto(blocks, &cell, u32::MAX - 1).unwrap_or(first);
            let len = pos::para(blocks, &last).map_or(0, text::len);
            Pos::new(last, len)
        } else {
            Pos::new(first, 0)
        };
        self.apply_move(at, true);
        true
    }

    fn apply_move(&mut self, target: Pos, extend: bool) {
        let forward = target > self.sel.focus;
        let target = self.off_field(target, forward);
        let anchor = if extend { self.sel.anchor.clone() } else { target.clone() };
        self.sel = pos::whole_cells(self.blocks(self.story), Selection { anchor, focus: target });
        self.pending = None;
        self.goal_x = None;
        self.caret_near = None;
        self.history.seal();
    }

    /// The position a line up or down from `at`, aiming at the same x.
    fn vertical(&mut self, host: &mut dyn Measurer, at: &Pos, down: bool, goal: Option<f64>) -> Option<Pos> {
        let (pb, dx, _) = self.find_box(host, &at.path)?;
        let mut ctx = Ctx { host, measure: &mut self.measure, styles: &mut self.styles };
        let (cx, li) = pb.layout.caret(&mut ctx, &pb.spec, at.offset, false);
        let x = goal.unwrap_or(dx + cx);
        self.goal_x = Some(x);
        let mut next_line = if down { li + 1 } else { li.wrapping_sub(1) };
        while next_line < pb.layout.lines.len() {
            let off = pb.layout.offset_at(&mut ctx, &pb.spec, next_line, x - dx);
            // A content control can go over lines without a place for the caret in it.
            if !down || off > at.offset {
                return Some(Pos::new(at.path.clone(), off));
            }
            next_line += 1;
        }
        let blocks = self.blocks(self.story);
        let other = if down { pos::next_para(blocks, &at.path) } else { pos::prev_para(blocks, &at.path) };
        let Some(other) = other else {
            return if down { pos::story_end(blocks) } else { pos::story_start(blocks) };
        };
        let (ob, odx, _) = self.find_box(host, &other)?;
        let line = if down { 0 } else { ob.layout.lines.len() - 1 };
        let mut ctx = Ctx { host, measure: &mut self.measure, styles: &mut self.styles };
        let off = ob.layout.offset_at(&mut ctx, &ob.spec, line, x - odx);
        Some(Pos::new(other, off))
    }

    // ---- applying changes ----

    pub(crate) fn record(&mut self, mut splices: Vec<Splice>, selection: Option<Selection>, kind: Option<&'static str>) {
        if let StoryId::Box(_) = self.story {
            if self.refuse(self.story, &mut splices) {
                return;
            }
            return if splices.is_empty() { self.sel = selection.unwrap_or(self.sel.clone()) } else { self.record_in_box(selection, kind) };
        }
        let before = (self.story, self.sel.clone());
        if let Some(sel) = selection {
            self.sel = sel;
        }
        self.record_as(self.story, splices, before, kind);
    }

    /// Records what was changed in a story, with where the caret was before.
    pub(super) fn record_as(&mut self, story: StoryId, mut splices: Vec<Splice>, before: (StoryId, Selection), kind: Option<&'static str>) {
        if self.refuse(story, &mut splices) {
            (self.story, self.sel) = before;
            return;
        }
        let steps = self.made(story, splices);
        self.history.record(steps, before, (self.story, self.sel.clone()), kind);
    }

    /// Records it as more of the last change.
    pub(super) fn record_more(&mut self, story: StoryId, mut splices: Vec<Splice>) {
        if self.refuse(story, &mut splices) {
            return;
        }
        let steps = self.made(story, splices);
        self.history.join(steps);
    }

    /// Takes back an edit that what it's in doesn't allow. Answers whether it did. If not, the edit keeps the controls
    /// it's in right.
    fn refuse(&mut self, story: StoryId, splices: &mut Vec<Splice>) -> bool {
        // (A paragraph that's split off is in its control only after that.)
        let locked = self.locked_out(story, splices);
        if !locked && (self.checked || !self.closed() || super::on_demand::restriction_allows(self, story, splices)) {
            return false;
        }
        let root = self.blocks_mut(story);
        splices.iter().rev().for_each(|s| s.undo(root));
        self.refused += 1;
        true
    }

    /// Goes up when an edit isn't made because what it's in doesn't allow it.
    pub fn refused(&self) -> u32 {
        self.refused
    }

    /// Notes what was changed in a story everywhere but in the history.
    fn made(&mut self, story: StoryId, mut splices: Vec<Splice>) -> Vec<WStep> {
        // New paragraphs get their ids now, so undo and the others keep them (history.rs).
        self.give_new_paragraphs_ids(story, &mut splices);
        if story == StoryId::Body {
            for s in &splices {
                self.dirty.note(s, false);
                self.spell_dirty.note(s, false);
            }
            self.unrecorded = false;
        }
        for s in &splices {
            self.note_revisions(s);
        }
        self.revisions_unchecked = false;
        let sections = if story == StoryId::Body { self.keep_sections(&splices) } else { Vec::new() };
        let mut steps: Vec<WStep> = splices.into_iter().map(|s| WStep::Text(story, s)).collect();
        steps.extend(sections);
        self.shared_made(&steps);
        self.stale = true;
        self.goal_x = None;
        self.caret_near = None;
        steps
    }

    /// Removes the body's blocks `from..=to` from the list at `container` (the body, `[]`, or a
    /// table cell's) as one change, leaving the blocks around them as they were. Refuses, saying
    /// why: `missing` (the blocks aren't there, or the caret isn't in the body), `section` (one
    /// ends a section, so deleting it would join two), or `all` (they're the whole list, which is
    /// never emptied).
    pub fn delete_blocks(&mut self, container: &[u32], from: u32, to: u32) -> Result<(), &'static str> {
        if self.story != StoryId::Body || from > to {
            return Err("missing");
        }
        let Some(list) = pos::blocks_at_mut(self.blocks_mut(StoryId::Body), container) else { return Err("missing") };
        if to as usize >= list.len() {
            return Err("missing");
        }
        // A paragraph that ends a section holds that section's page setup.
        if list[from as usize..=to as usize].iter().any(|b| ends_section(b).is_some()) {
            return Err("section");
        }
        if list.len() == (to - from + 1) as usize {
            return Err("all");
        }
        let removed: Vec<Block> = list.drain(from as usize..=to as usize).collect();
        // A story and a cell end with a paragraph: one after a table that's now last takes the
        // place of what's deleted.
        let mut inserted = Vec::new();
        if from as usize == list.len() && matches!(list.last(), Some(Block::Table(_))) {
            list.push(Block::Paragraph(Paragraph::default()));
            inserted.push(Block::Paragraph(Paragraph::default()));
        }
        let splice = Splice { container: container.to_vec(), index: from, removed, inserted, sides: None };
        // The caret goes where the blocks were.
        let mut at = container.to_vec();
        at.push(from.min(list.len() as u32 - 1));
        let sel = self.clamp(Selection::caret(Pos::new(Path(at), 0)));
        self.record(vec![splice], Some(sel), None);
        Ok(())
    }

    /// Puts new paragraphs in at `index` of the body's block list `container`, each with its text
    /// and style id, replacing nothing, so two people adding paragraphs at the same place both
    /// keep theirs. Each has the paragraph properties of the paragraph at `like`, and is in its
    /// list, as Enter after it would make it; one with a style of its own isn't in the list.
    /// `index` past the list's end puts them at its end.
    pub fn insert_paragraphs(
        &mut self,
        container: &[u32],
        index: u32,
        like: &[u32],
        paras: &[(String, Option<String>)],
    ) -> Result<(), &'static str> {
        if self.story != StoryId::Body || paras.is_empty() {
            return Err("missing");
        }
        let mut styled = false;
        for id in paras.iter().filter_map(|(_, s)| s.as_deref()) {
            if !self.closed() && crate::ensure_style(&mut self.doc, id) {
                self.shared_extra(serde_json::json!({ "style": id }));
                styled = true;
            }
        }
        if styled {
            self.reread_extras();
            self.specs.clear();
            self.story_cache.clear();
            self.dirty = super::Dirty::Full;
        }
        let template = pos::para(self.blocks(StoryId::Body), &Path(like.to_vec())).ok_or("missing")?;
        let base = template.props.clone();
        let num_pr = template.origin.get().and_then(|o| o.path(ns::W, &["pPr", "numPr"])).cloned();
        let inserted: Vec<Block> = paras
            .iter()
            .map(|(t, style)| {
                let mut p = Paragraph { props: base.clone(), ..Default::default() };
                match (style, &num_pr) {
                    (Some(s), _) => {
                        p.props.style = Some(s.clone());
                        p.props.level = None;
                    }
                    (None, Some(n)) => {
                        p.origin = Origin::new(Element::new(ns::W, "p").with_child(Element::new(ns::W, "pPr").with_child(n.clone())))
                    }
                    (None, None) => {}
                }
                // Right-to-left text in a paragraph with no direction of its own makes it a
                // right-to-left paragraph, as typing it would.
                if p.props.rtl.is_none() && !self.is_rtl(&p.props) && para::first_strong_rtl(t) == Some(true) {
                    p.props.rtl = Some(true);
                }
                text::insert_text(&mut p, 0, t, None);
                Block::Paragraph(p)
            })
            .collect();
        let list = pos::blocks_at_mut(self.blocks_mut(StoryId::Body), container).ok_or("missing")?;
        let index = index.min(list.len() as u32);
        let n = inserted.len() as u32;
        list.splice(index as usize..index as usize, inserted.iter().cloned());
        let splice = Splice { container: container.to_vec(), index, removed: Vec::new(), inserted, sides: None };
        let mut at = container.to_vec();
        at.push(index + n - 1);
        let len = paras.last().map(|(t, _)| t.len() as u32).unwrap_or(0);
        let sel = self.clamp(Selection::caret(Pos::new(Path(at), len)));
        self.record(vec![splice], Some(sel), None);
        Ok(())
    }

    pub(super) fn apply_edit(&mut self, e: Edit, kind: Option<&'static str>) {
        self.record(e.splices, e.selection, kind);
    }

    /// Records a host-owned change in the document's undo history. The document itself is
    /// untouched; undo/redo hand the payload back through [`WordView::take_external_steps`].
    pub fn record_external(&mut self, payload: String) {
        let before = (self.story, self.sel.clone());
        let steps = vec![WStep::External(payload)];
        self.shared_made(&steps);
        self.history.record(steps, before.clone(), before, None);
        self.stale = true;
    }

    /// Host-owned step payloads from the last successful undo or redo.
    pub fn take_external_steps(&mut self) -> Vec<String> {
        std::mem::take(&mut self.external_steps)
    }

    /// Undoes the last change made here that can be. One that can't, since someone else changed
    /// the same thing after it, is let go for the one before it (see [`Self::undo_stays`]).
    pub fn undo(&mut self) -> bool {
        self.step_until_done(true)
    }

    /// Redoes the last change undone that can be, as [`Self::undo`] undoes.
    pub fn redo(&mut self) -> bool {
        self.step_until_done(false)
    }

    fn step_until_done(&mut self, undo: bool) -> bool {
        self.undo_stays = Stays::Nothing;
        let member = self.member();
        let done = loop {
            match self.step_back(undo) {
                Some(false) => {}
                done => break done.is_some(),
            }
        };
        self.follow_member(member);
        done
    }

    /// What the last undo or redo left as it is, since someone else changed it after.
    pub fn undo_stays(&self) -> Stays {
        self.undo_stays
    }

    /// Undoes (or redoes) the last entry: `None` when there's none, `Some(false)` when nothing of
    /// it could be.
    fn step_back(&mut self, undo: bool) -> Option<bool> {
        self.caret_near = None;
        let e = if undo { self.history.undo() } else { self.history.redo() }?;
        let (outside, mut steps): (Vec<WStep>, Vec<WStep>) = e.steps.iter().cloned().partition(|s| matches!(s, WStep::External(_)));
        if undo {
            steps = steps.iter().rev().map(WStep::inverse).collect();
        }
        let to = if undo { &e.before } else { &e.after };
        let mut caret = None;
        if self.replica.is_some() || self.history.is_mixed(&e) {
            if !steps.is_empty() {
                let whole = e.undoes.is_some();
                let done = collab::undoing(self, e.undoes.clone(), |v| v.shared_replay(steps.clone(), whole));
                let same = |(a, b): (&WStep, &WStep)| matches!((a, b), (WStep::Text(_, a), WStep::Text(_, b)) if a.container == b.container && a.index == b.index && a.inserted == b.inserted);
                if done.iter().any(super::drawing_edit::restores_picture) {
                    self.journal_invalidate();
                }
                if done.len() != steps.len() || !done.iter().zip(&steps).all(same) {
                    let there = |s: &&WStep| matches!(s, WStep::Text(story, _) if *story == to.0);
                    caret = done.last().filter(there).and_then(super::collab::caret_after);
                }
                // What puts the document back as it is now, wherever that is.
                let mut kept = if undo { done.iter().rev().map(WStep::inverse).collect() } else { done.clone() };
                if !done.is_empty() {
                    kept.extend(outside.iter().cloned());
                }
                if undo {
                    self.history.undone(kept);
                } else {
                    self.history.redone(kept);
                }
                if done.is_empty() {
                    return Some(false);
                }
            }
        } else {
            for step in &steps {
                self.redo_step(step);
                self.note_step(step, false);
            }
            collab::undoing(self, e.undoes.clone(), |v| v.replayed_alone(&steps));
            if steps.iter().any(|s| self.restores_note(s, false) || super::drawing_edit::restores_picture(s)) {
                self.journal_invalidate();
            }
        }
        if !outside.is_empty() {
            self.journal_invalidate();
        }
        let payload = |s: WStep| if let WStep::External(p) = s { Some(p) } else { None };
        self.external_steps = outside.into_iter().filter_map(payload).collect();
        if undo {
            self.external_steps.reverse();
        }
        self.unrecorded = false;
        self.revisions_unchecked = false;
        self.story = to.0;
        self.settle_box();
        self.sel = self.clamp(caret.map_or_else(|| to.1.clone(), Selection::caret));
        self.pick_selected();
        self.settle_pending();
        self.stale = true;
        Some(true)
    }

    pub(crate) fn undo_step(&mut self, step: &WStep) {
        match step {
            WStep::Text(story, s) => s.undo(self.blocks_mut(*story)),
            WStep::Style(s) => self.put_step(s, true),
            WStep::External(_) => {}
        }
    }

    pub(crate) fn redo_step(&mut self, step: &WStep) {
        match step {
            WStep::Text(story, s) => s.apply(self.blocks_mut(*story)),
            WStep::Style(s) => self.put_step(s, false),
            WStep::External(_) => {}
        }
    }

    /// Notes what an undone or redone step changed in the body.
    pub(crate) fn note_step(&mut self, step: &WStep, undo: bool) {
        match step {
            WStep::Text(story, s) => {
                if *story == StoryId::Body {
                    self.dirty.note(s, undo);
                    self.spell_dirty.note(s, undo);
                }
                self.note_revisions(s);
            }
            WStep::Style(_) | WStep::External(_) => {}
        }
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Starts and ends a group of commands undone as one.
    pub fn begin_group(&mut self) {
        self.history.begin_group((self.story, self.sel.clone()));
    }

    pub fn end_group(&mut self) {
        self.history.end_group();
    }

    // ---- typing ----

    pub fn insert_text(&mut self, s: &str) {
        // (Nothing to type in, on a drawing.)
        if s.is_empty() || self.held_drawing().is_some() && !self.open_selected() {
            return;
        }
        if self.leave_prompt() {
            self.insert_text(s);
            return self.end_group();
        }
        let breaks = if s.contains('\n') { self.breaks_line() } else { None };
        let flat = (breaks == Some(false)).then(|| s.replace('\n', " "));
        let s = flat.as_deref().unwrap_or(s);
        self.step_into_open();
        let pending = self.pending.take();
        let sel = self.sel.clone();
        let props = pending.or_else(|| {
            // Replacing a selection: the new text looks like the start of what it replaces.
            (!sel.is_collapsed()).then(|| {
                let (from, _) = sel.ordered();
                pos::para(self.blocks(self.story), &from.path).map(|p| text::props_at(p, from.offset + 1)).unwrap_or_default()
            })
        });
        // Right-to-left text typed into an empty paragraph with no direction of its own makes it
        // a right-to-left paragraph.
        let turn_rtl = sel.is_collapsed()
            && !s.contains('\n')
            && para::first_strong_rtl(s) == Some(true)
            && pos::para(self.blocks(self.story), &sel.focus.path)
                .is_some_and(|p| text::len(p) == 0 && !self.is_rtl(&p.props) && p.props.rtl.is_none());
        if turn_rtl {
            self.history.seal();
            self.begin_group();
            self.para_change(&|p| p.props.rtl = Some(true));
        }
        let e = self.replace_sel(&sel, |root, at| {
            if breaks.is_none() {
                return edit::insert_text(root, at, s, props.as_ref());
            }
            // (A line feed in a run is a line break.)
            let at = &at.focus;
            let made = edit::change_para(root, &at.path, |p| text::insert_text(p, at.offset, s, props.as_ref()));
            let end = Pos::new(at.path.clone(), at.offset + s.len() as u32);
            Edit { splices: made.into_iter().collect(), selection: Some(Selection::caret(end)) }
        });
        let typing = s.chars().count() == 1 && sel.is_collapsed() && !s.contains('\n') && !turn_rtl;
        if s == " " {
            self.history.seal();
        }
        self.cut_at_caret = !sel.is_collapsed();
        self.apply_edit(e, if typing { Some("typing") } else { None });
        self.cut_at_caret = false;
        if turn_rtl {
            self.end_group();
            self.history.seal();
        }
        if s == " " && sel.is_collapsed() {
            self.list_autoformat();
        }
    }

    /// `- `, `* `, `1. ` or `1) ` typed at the start of a paragraph starts a list, as in Word.
    /// Undo takes it back to what was typed.
    fn list_autoformat(&mut self) {
        if self.story != StoryId::Body {
            return;
        }
        let at = self.sel.focus.clone();
        let Some(p) = pos::para(self.blocks(StoryId::Body), &at.path) else { return };
        let kind = match text::flat(p).text.get(..at.offset as usize) {
            Some("- " | "* ") => ListKind::Bullets,
            Some("1. " | "1) ") => ListKind::Numbers,
            _ => return,
        };
        if crate::list_of(&self.doc, p).is_some_and(|(n, _)| n != "0") {
            return;
        }
        // One step for removing the marker and making the list (list's own group takes it in).
        self.history.seal();
        self.begin_group();
        let marker = Selection { anchor: Pos::new(at.path.clone(), 0), focus: at };
        let e = edit::delete(self.blocks_mut(StoryId::Body), &marker);
        self.apply_edit(e, None);
        self.list(Some(kind));
        self.end_group();
        self.history.seal();
    }

    /// The flat offsets of the current note's own marks (`w:footnoteRef`/`w:endnoteRef`): one
    /// object character each, at the start of the note's text. Empty outside a note.
    pub(super) fn own_marks(&self) -> Vec<(Path, u32, u32)> {
        if !matches!(self.story, StoryId::Note(_)) {
            return Vec::new();
        }
        let mut out = Vec::new();
        fn walk(blocks: &[Block], base: &mut Vec<u32>, out: &mut Vec<(Path, u32, u32)>) {
            for (i, b) in blocks.iter().enumerate() {
                match b {
                    Block::Paragraph(p) => {
                        base.push(i as u32);
                        let flat = text::flat(p);
                        for (k, inline) in p.content.iter().enumerate() {
                            let mark = matches!(inline, Inline::Raw { xml }
                                if xml.is(ns::W, "r")
                                    && (xml.child(ns::W, "footnoteRef").is_some() || xml.child(ns::W, "endnoteRef").is_some()));
                            if mark {
                                out.push((Path(base.clone()), flat.spans[k].0, flat.spans[k].1));
                            }
                        }
                        base.pop();
                    }
                    Block::Table(t) => {
                        base.push(i as u32);
                        for (r, row) in t.rows.iter().enumerate() {
                            for (c, cell) in row.cells.iter().enumerate() {
                                base.extend([r as u32, c as u32]);
                                walk(&cell.blocks, base, out);
                                base.truncate(base.len() - 2);
                            }
                        }
                        base.pop();
                    }
                    Block::Raw { .. } => {}
                }
            }
        }
        walk(self.blocks(self.story), &mut Vec::new(), &mut out);
        out
    }

    /// Deletes `sel` in the current story. In a note its own mark can't be deleted, so the
    /// range is cut around each covered mark and the caret lands after any kept at the cut.
    pub(super) fn delete_sel(&mut self, sel: &Selection) -> Edit {
        self.delete_sel_to(&self.with_whole_fields(sel), true)
    }

    /// `sel` with the fields at its ends that it would leave in pieces.
    fn with_whole_fields(&self, sel: &Selection) -> Selection {
        let (mut from, mut to) = sel.ordered();
        let blocks = self.blocks(self.story);
        let one = from.path == to.path;
        if let Some(p) = pos::para(blocks, &from.path).filter(|_| from != to) {
            let (a, b) = super::fields::whole_fields(p, from.offset, if one { to.offset } else { text::len(p) });
            from.offset = a;
            if one {
                to.offset = b;
            }
        }
        if let Some(p) = pos::para(blocks, &to.path).filter(|_| !one) {
            to.offset = super::fields::whole_fields(p, 0, to.offset).1;
        }
        if (&from, &to) == (&sel.anchor, &sel.focus) || (&from, &to) == (&sel.focus, &sel.anchor) {
            return sel.clone();
        }
        Selection { anchor: from, focus: to }
    }

    /// [`Self::delete_sel`]; with tracking on, the text is marked deleted and the caret goes to
    /// its end with `to_end` (typing over a selection, Delete), or its start.
    pub(super) fn delete_sel_to(&mut self, sel: &Selection, to_end: bool) -> Edit {
        // What's put in while a drawing is selected goes next to its anchor.
        if *sel == self.sel && self.held_drawing().is_some() {
            return Edit { splices: Vec::new(), selection: Some(Selection::caret(sel.ordered().1)) };
        }
        if self.tracking() {
            let e = self.tracked_delete(sel, to_end);
            let e = self.keep_marks(e);
            return self.keep_section_end(e);
        }
        let e = self.delete_exactly(sel);
        let e = self.keep_marks(e);
        let e = self.keep_section_end(e);
        self.keep_floating(e)
    }

    /// Puts back where `e` leaves the caret the floating drawings it took out with their text.
    /// Their anchors don't show, so deleting or typing over text mustn't take a box or picture
    /// with it. They can't be deleted here, like the drawings themselves can't be edited.
    fn keep_floating(&mut self, mut e: Edit) -> Edit {
        let mut lost = Vec::new();
        for s in &e.splices {
            let (mut gone, mut kept) = (Vec::new(), Vec::new());
            super::drawings::floating_runs(&s.removed, &mut gone);
            super::drawings::floating_runs(&s.inserted, &mut kept);
            for k in &kept {
                if let Some(i) = gone.iter().position(|g| g == k) {
                    gone.remove(i);
                }
            }
            lost.append(&mut gone);
        }
        let Some(at) = e.selection.as_ref().map(|s| s.focus.clone()).filter(|_| !lost.is_empty()) else { return e };
        let root = self.blocks_mut(self.story);
        if let Some(s) = edit::change_para(root, &at.path, |p| {
            let mut offset = at.offset;
            for xml in lost {
                let inline = Inline::Raw { xml };
                let n = text::inline_len(&inline);
                text::insert_inline(p, offset, inline);
                offset += n;
            }
        }) {
            edit::push(&mut e.splices, s);
        }
        e
    }

    /// Empties some of a table's cells. The caret goes in the first.
    fn empty_cells(&mut self, table: Path, rows: (usize, usize), cols: (usize, usize)) -> Edit {
        let blocks = self.blocks(self.story);
        let Some(Block::Table(t)) = pos::blocks_at(blocks, table.container()).and_then(|b| b.get(table.block() as usize)) else {
            return Edit::default();
        };
        let mut t = t.clone();
        for row in &mut t.rows[rows.0..=rows.1] {
            for cell in row.cells.iter_mut().take(cols.1 + 1).skip(cols.0).filter(|c| !c.covered) {
                let first = cell.blocks.iter().find_map(|b| if let Block::Paragraph(p) = b { Some(p) } else { None });
                let first = first.cloned().unwrap_or_default();
                cell.blocks = vec![Block::Paragraph(Paragraph { content: Vec::new(), ..first })];
            }
        }
        let at = [&table.0[..], &[rows.0 as u32, cols.0 as u32, 0]].concat();
        let root = self.blocks_mut(self.story);
        let s = edit::replace(root, table.container(), table.block(), 1, vec![Block::Table(t)]);
        Edit { splices: vec![s], selection: Some(Selection::caret(Pos::new(Path(at), 0))) }
    }

    /// Deletes `sel` in the current story as it is, floating drawings anchored in it too, but not
    /// a note's own mark. Not tracked.
    pub(super) fn delete_exactly(&mut self, sel: &Selection) -> Edit {
        if let Some([(table, r0, c0), (_, r1, c1)]) = pos::cells_between(self.blocks(self.story), &sel.anchor.path, &sel.focus.path) {
            return self.empty_cells(Path(table), (r0, r1), (c0, c1));
        }
        let marks = self.own_marks();
        if marks.is_empty() || sel.is_collapsed() {
            let root = self.blocks_mut(self.story);
            return edit::delete(root, sel);
        }
        let (from, to) = sel.ordered();
        // What's left to delete once each covered mark is carved out, in order.
        let mut pieces = Vec::new();
        let mut cursor = from.clone();
        let mut kept_at_cut = 0;
        for (path, start, end) in marks {
            let ms = Pos::new(path.clone(), start);
            let me = Pos::new(path.clone(), end);
            if me <= from || ms >= to {
                continue;
            }
            if cursor < ms {
                pieces.push((cursor, ms));
            }
            cursor = me;
            if path == from.path {
                kept_at_cut += end - start;
            }
        }
        if cursor < to {
            pieces.push((cursor, to));
        }
        if pieces.is_empty() {
            // Only the mark was in the range: nothing to delete, and the caret stays put.
            return Edit::default();
        }
        // Back to front, so positions earlier in the story still hold.
        let mut splices = Vec::new();
        let root = self.blocks_mut(self.story);
        for (a, b) in pieces.into_iter().rev() {
            let e = edit::delete(root, &Selection { anchor: a.clone(), focus: b });
            splices.extend(e.splices);
        }
        let mut caret = from;
        caret.offset += kept_at_cut;
        Edit { splices, selection: Some(Selection::caret(caret)) }
    }

    /// Deletes `sel` with [`Self::delete_sel`], then runs `op` on the story's blocks at the
    /// resulting caret and folds its edit in.
    pub(super) fn replace_sel(&mut self, sel: &Selection, op: impl FnOnce(&mut Vec<Block>, &Selection) -> Edit) -> Edit {
        self.replace_exactly(&self.with_whole_fields(sel), op)
    }

    /// [`Self::replace_sel`] for `sel` as it is, though it's all that a field says.
    pub(super) fn replace_exactly(&mut self, sel: &Selection, op: impl FnOnce(&mut Vec<Block>, &Selection) -> Edit) -> Edit {
        let mut e = self.delete_sel_to(sel, true);
        let at = e.selection.as_ref().map(|s| s.focus.clone()).unwrap_or_else(|| sel.focus.clone());
        let mut e2 = op(self.blocks_mut(self.story), &Selection::caret(at.clone()));
        e.splices.append(&mut e2.splices);
        e.selection = e2.selection;
        self.mark_new(&mut e, &at);
        e
    }

    /// With tracking on, marks what `e` put in from `at` to its caret inserted.
    pub(super) fn mark_new(&mut self, e: &mut Edit, at: &Pos) {
        if !self.tracking() {
            return;
        }
        if let Some(to) = e.selection.as_ref().map(|s| s.focus.clone()) {
            for s in self.mark_inserted(at, &to) {
                edit::push(&mut e.splices, s);
            }
        }
    }

    /// Applies `e`, a deletion that leaves the caret where it was made, unless it changed nothing (a delete that only covered a note's mark).
    fn apply_nonempty(&mut self, e: Edit, kind: Option<&'static str>) {
        if e.splices.is_empty() && e.selection.is_none() {
            return;
        }
        self.cut_at_caret = true;
        self.apply_edit(e, kind);
        self.cut_at_caret = false;
    }

    pub fn backspace(&mut self, word: bool) {
        self.delete_dir(false, word);
    }

    pub fn delete_forward(&mut self, word: bool) {
        self.delete_dir(true, word);
    }

    fn delete_dir(&mut self, forward: bool, word: bool) {
        if let Some(id) = self.held_drawing() {
            if !self.picked_in.is_empty() && self.delete_inside(&id) {
                return;
            }
            if self.selected_floating().is_some() {
                return self.delete_drawing(id);
            }
            // (It was all there was in the group, which goes as text does.)
            self.picked_in.clear();
        }
        let sel = self.sel.clone();
        if !sel.is_collapsed() {
            // Backspace takes a whole table that's selected, and Delete what's in it, as in Word.
            if let Some((_, _, _, t)) = self.table_at_caret().filter(|_| !forward) {
                let all = [(0, t.rows.len() - 1), (0, t.columns.len().max(1) - 1)];
                if self.cells_selected().is_some_and(|(_, cells)| cells == all) {
                    return self.table_op(TableOp::Delete);
                }
            }
            let e = self.delete_sel_to(&self.with_whole_fields(&sel), forward);
            self.apply_nonempty(e, None);
            return;
        }
        let mut at = sel.focus.clone();
        // A floating drawing's anchor doesn't show in the text: like Word, delete past it.
        if let Some(p) = pos::para(self.blocks(self.story), &at.path) {
            at.offset = super::drawings::past_anchors(p, at.offset, forward);
            // Neither do a field's marks and bookmarks. (A form field goes whole, from outside it.)
            let past = Pos::new(at.path.clone(), super::fields::past_marks(p, at.offset, forward));
            if self.off_field(past.clone(), forward) == past {
                at = past;
            }
        }
        // What to delete, worked out from the story before changing it.
        enum Plan {
            Unlist,
            /// Takes out the section break at the end of this block.
            Unbreak(usize),
            Range(Pos),
            /// Takes out this paragraph, an empty one beside the edge of a control, which leaves the caret there.
            Drop(Path, Pos),
            Nothing,
        }
        // The text on the two sides of a control's edge can't be joined.
        let beside = |blocks: &[Block], other: Path, offset: u32| {
            let list = pos::blocks_at(blocks, at.path.container()).unwrap_or(&[]);
            let [here, there] = [&at.path, &other].map(|p| &list[p.block() as usize]);
            let empty = |path: &Path| pos::para(blocks, path).is_some_and(|p| p.content.is_empty());
            if super::controls::same_controls(here, there) {
                Plan::Range(Pos::new(other, offset))
            } else if self.tracking() {
                Plan::Nothing
            } else if empty(&at.path) {
                let caret = if forward { at.clone() } else { Pos::new(other, offset) };
                Plan::Drop(at.path.clone(), caret)
            } else if empty(&other) {
                let caret = if forward { at.clone() } else { Pos::new(other.clone(), 0) };
                Plan::Drop(other, caret)
            } else {
                Plan::Nothing
            }
        };
        let plan = {
            let blocks = self.blocks(self.story);
            match pos::para(blocks, &at.path) {
                None => Plan::Nothing,
                Some(p) => {
                    let flat = text::flat(p);
                    let len = flat.text.len() as u32;
                    if !forward
                        && at.offset == 0
                        && self.story == StoryId::Body
                        && crate::list_of(&self.doc, p).is_some_and(|(n, _)| n != "0")
                    {
                        // Backspace at the start of a list item takes it out of the list first, as Word does.
                        Plan::Unlist
                    } else if let (Some(end), false) =
                        (self.break_beside(&at, len, forward), self.tracking() && !self.before_table(&at, forward))
                    {
                        Plan::Unbreak(end)
                    } else if forward && at.offset >= len {
                        match pos::next_para(blocks, &at.path)
                            .filter(|n| n.container() == at.path.container() && n.block() == at.path.block() + 1)
                        {
                            Some(n) => beside(blocks, n, 0),
                            None => Plan::Nothing,
                        }
                    } else if !forward && at.offset == 0 {
                        match pos::prev_para(blocks, &at.path)
                            .filter(|n| n.container() == at.path.container() && n.block() + 1 == at.path.block())
                        {
                            Some(n) => {
                                let l = pos::para(blocks, &n).map(text::len).unwrap_or(0);
                                beside(blocks, n, l)
                            }
                            None => Plan::Nothing,
                        }
                    } else {
                        let off = match (forward, word) {
                            (true, true) => para::word_move(&flat.text, at.offset, true),
                            (false, true) => para::word_move(&flat.text, at.offset, false),
                            (true, false) => para::next_boundary(&flat.text, at.offset),
                            (false, false) => para::backspace_boundary(&flat.text, at.offset),
                        };
                        Plan::Range(Pos::new(at.path.clone(), off))
                    }
                }
            }
        };
        match plan {
            Plan::Unlist => self.list(None),
            Plan::Unbreak(at) => self.remove_break(at),
            Plan::Drop(path, caret) => {
                let root = self.blocks_mut(self.story);
                let s = edit::replace(root, path.container(), path.block(), 1, Vec::new());
                let e = Edit { splices: vec![s], selection: Some(Selection::caret(caret)) };
                self.apply_nonempty(e, None);
            }
            Plan::Range(other) if other != at => {
                let other = self.off_field(other, forward);
                let range = Selection { anchor: at, focus: other };
                let e = self.delete_sel_to(&self.with_whole_fields(&range), forward);
                self.apply_nonempty(e, if word { None } else { Some("deleting") });
            }
            _ => {}
        }
    }

    /// Enter: a new paragraph. After a heading the new one is the heading's "next" style; in an
    /// empty list item, Enter ends the list instead.
    pub fn enter(&mut self) {
        if self.held_drawing().is_some() {
            self.open_selected();
            return;
        }
        match self.breaks_line() {
            Some(true) => return self.line_break(),
            Some(false) => return,
            None => {}
        }
        if self.leave_prompt() {
            self.enter();
            return self.end_group();
        }
        let blocks = self.blocks(self.story);
        if let Some(p) = pos::para(blocks, &self.sel.focus.path) {
            if self.sel.is_collapsed() && text::len(p) == 0 && crate::list_of(&self.doc, p).is_some_and(|(n, _)| n != "0") {
                self.list(None);
                return;
            }
        }
        let in_list = pos::para(blocks, &self.sel.focus.path).is_some_and(|p| crate::list_of(&self.doc, p).is_some_and(|(n, _)| n != "0"));
        self.history.seal();
        let next_style = {
            let styles = word(&self.doc).map(|w| w.styles.clone());
            move |props: &office_core::model::ParaProps, at_end: bool| {
                let mut next = props.clone();
                if at_end && !in_list {
                    if let (Some(styles), Some(id)) = (&styles, &props.style) {
                        if let Some(n) = styles.get(id).and_then(|s| styles.next(s)) {
                            next.style = Some(n);
                            next.level = None;
                        }
                    }
                }
                next
            }
        };
        let e = self.split_here(Some(&next_style));
        self.apply_edit(e, None);
    }

    /// Makes two paragraphs of the caret's, in place of what's selected. What `next` says is what the second is like.
    pub(super) fn split_here(&mut self, next: Option<edit::NextProps>) -> Edit {
        let sel = self.sel.clone();
        let mut e = self.delete_sel(&sel);
        let at = e.selection.clone().map(|s| s.focus).unwrap_or(sel.focus);
        let split_at = at.clone();
        let root = self.blocks_mut(self.story);
        // It stays in its list, and in its frame, which a drop cap is by itself in.
        let own = pos::para(root, &at.path).and_then(|p| p.origin.get()).and_then(|o| o.child(ns::W, "pPr"));
        // Its section's end goes with it too, so that the new line comes before the section break.
        let kept = ["framePr", "numPr", "sectPr"].into_iter().filter_map(|k| own?.child(ns::W, k));
        let kept = kept.filter(|e| e.attr_ns(ns::W, "dropCap").is_none());
        let kept = kept.fold(Element::new(ns::W, "pPr"), |pr, e| pr.with_child(e.clone()));
        let ends_section = kept.child(ns::W, "sectPr").is_some();
        let s = edit::split_para(root, &at, next);
        e.splices.extend(s.splices);
        e.selection = s.selection;
        // It's one change, so that someone else's of the same paragraph meets all of it.
        let push = |splices: &mut Vec<Splice>, s: Splice| {
            if !splices.last_mut().is_some_and(|split| split.take_in(&s)) {
                splices.push(s);
            }
        };
        if let Some(sel) = e.selection.as_ref().filter(|_| kept.elements().next().is_some()) {
            if let Some(s) = edit::change_para(root, &sel.focus.path, |p| {
                p.origin = Origin::new(Element::new(ns::W, "p").with_child(kept));
            }) {
                push(&mut e.splices, s);
            }
        }
        if ends_section {
            if let Some(s) = edit::change_para(root, &at.path, |p| set_section_end(p, None)) {
                push(&mut e.splices, s);
            }
        }
        self.mark_new(&mut e, &split_at);
        e
    }

    /// Shift-Enter: a line break in the paragraph.
    pub fn line_break(&mut self) {
        if self.held_drawing().is_some() {
            return;
        }
        if self.leave_prompt() {
            self.line_break();
            return self.end_group();
        }
        let sel = self.sel.clone();
        let props = self.pending.take();
        let mut e = self.delete_sel(&sel);
        let at = e.selection.clone().map(|s| s.focus).unwrap_or(sel.focus);
        let root = self.blocks_mut(self.story);
        if let Some(s) = edit::change_para(root, &at.path, |p| text::insert_text(p, at.offset, "\n", props.as_ref())) {
            edit::push(&mut e.splices, s);
        }
        e.selection = Some(Selection::caret(Pos::new(at.path.clone(), at.offset + 1)));
        self.mark_new(&mut e, &at);
        self.apply_edit(e, None);
    }

    /// A page break, with what follows it in a paragraph of its own (as Word does), so styling
    /// that leaves the text before the break alone. In a table the break stays in its paragraph.
    pub fn page_break(&mut self) {
        if self.story != StoryId::Body {
            return;
        }
        let page_break = || Inline::Break { kind: office_core::model::BreakKind::Page, origin: Default::default() };
        self.history.seal();
        self.begin_group();
        if !self.sel.is_collapsed() {
            let sel = self.sel.clone();
            let e = self.delete_sel(&sel);
            self.apply_nonempty(e, None);
        }
        let at = self.sel.focus.clone();
        let sel = Selection::caret(at.clone());
        let in_cell = at.path.cell().is_some();
        let before_text = at.offset == 0 && pos::para(self.blocks(self.story), &at.path).is_some_and(|p| text::len(p) > 0);
        if before_text && !in_cell {
            // The break goes in a plain paragraph before this one, which would otherwise leave an
            // empty heading or a list number with it.
            let root = self.blocks_mut(self.story);
            let mark = pos::para(root, &at.path).and_then(|p| p.mark.clone());
            let mut p = Paragraph { content: vec![page_break()], mark, ..Default::default() };
            if self.tracking() {
                self.mark_new_paragraph(&mut p);
            }
            let root = self.blocks_mut(self.story);
            let s = edit::replace(root, at.path.container(), at.path.block(), 0, vec![Block::Paragraph(p)]);
            self.record(vec![s], Some(Selection::caret(Pos::new(at.path.sibling(at.path.block() + 1), 0))), None);
        } else {
            let e = self.replace_sel(&sel, |root, at| edit::insert_inline(root, at, page_break()));
            self.apply_edit(e, None);
            if !in_cell {
                self.enter();
            }
        }
        self.end_group();
    }

    /// A column break: what follows it starts the next column.
    pub fn column_break(&mut self) {
        if self.story != StoryId::Body {
            return;
        }
        self.history.seal();
        let sel = self.sel.clone();
        let column = Inline::Break { kind: office_core::model::BreakKind::Column, origin: Default::default() };
        let e = self.replace_sel(&sel, |root, at| edit::insert_inline(root, at, column));
        self.apply_edit(e, None);
    }

    /// Tab: the next cell in a table (a new row at the end), deeper in a list, or a tab character.
    pub fn tab(&mut self, shift: bool) {
        if self.selected_floating().is_some() {
            return;
        }
        let path = self.sel.focus.path.clone();
        if let Some((table, row, col)) = path.cell() {
            self.next_cell(&table, row, col, shift);
            return;
        }
        let blocks = self.blocks(self.story);
        let in_list = pos::para(blocks, &path).is_some_and(|p| crate::list_of(&self.doc, p).is_some_and(|(n, _)| n != "0"));
        if in_list && (self.sel.focus.offset == 0 || !self.sel.is_collapsed()) {
            self.indent(if shift { -1 } else { 1 });
            return;
        }
        if !shift {
            self.insert_text("\t");
        }
    }

    fn next_cell(&mut self, table: &Path, row: u32, col: u32, back: bool) {
        let blocks = self.blocks(self.story);
        let Some(Block::Table(t)) = pos::blocks_at(blocks, table.container()).and_then(|b| b.get(table.block() as usize)) else { return };
        let (row, col) = (row as usize, col as usize);
        if t.rows.get(row).and_then(|r| r.cells.get(col)).is_none_or(|c| c.covered) {
            return;
        }
        let target = if back {
            let prev = (0..=row).rev().find_map(|r| {
                let cells = &t.rows[r].cells;
                let end = if r == row { col } else { cells.len() };
                cells[..end].iter().rposition(|c| !c.covered).map(|c| (r, c))
            });
            let Some(prev) = prev else { return };
            prev
        } else {
            let next = (row..t.rows.len()).find_map(|r| {
                let start = if r == row { col + 1 } else { 0 };
                t.rows[r].cells[start..].iter().position(|c| !c.covered).map(|c| (r, start + c))
            });
            let new_row = t.rows.len();
            next.unwrap_or_else(|| {
                self.table_op(TableOp::InsertRow { below: true });
                (new_row, 0)
            })
        };
        let mut container = table.0.clone();
        container.extend([target.0 as u32, target.1 as u32]);
        let blocks = self.blocks(self.story);
        if let Some(p) = pos::first_para_from(blocks, &container, 0) {
            let len = pos::para(blocks, &p).map(text::len).unwrap_or(0);
            self.set_selection(Selection { anchor: Pos::new(p.clone(), 0), focus: Pos::new(p, len) });
        }
    }

    // ---- formatting ----

    /// Changes the selection's run formatting; with a caret, the formatting of what's typed next.
    pub fn format(&mut self, f: &dyn Fn(&mut RunProps)) {
        if self.sel.is_collapsed() {
            let blocks = self.blocks(self.story);
            let p = pos::para(blocks, &self.sel.focus.path);
            let mut props = self.pending.clone().or_else(|| p.map(|p| text::props_at(p, self.sel.focus.offset))).unwrap_or_default();
            f(&mut props);
            // An empty paragraph also shows the change on its mark.
            if p.is_some_and(|p| text::len(p) == 0) {
                let sel = self.sel.clone();
                let root = self.blocks_mut(self.story);
                let s = edit::format_runs(root, &sel, f);
                self.record_formatting(s);
            }
            self.pending = Some(props);
            return;
        }
        let sel = self.sel.clone();
        let root = self.blocks_mut(self.story);
        let s = edit::format_runs(root, &sel, f);
        self.record_formatting(s);
    }

    /// Records formatting splices, with the changes marked when tracking is on.
    pub(super) fn record_formatting(&mut self, mut s: Vec<Splice>) {
        if self.tracking() {
            let marked = self.mark_formatted(&s);
            s.extend(marked);
        }
        self.record(s, None, None);
    }

    pub fn toggle(&mut self, t: Toggle) {
        let state = self.state_now();
        let on = !match t {
            Toggle::Bold => state.bold,
            Toggle::Italic => state.italic,
            Toggle::Underline => state.underline,
            Toggle::Strike => state.strike,
            Toggle::SmallCaps => state.small_caps,
            Toggle::Superscript => state.superscript,
            Toggle::Subscript => state.subscript,
        };
        // Turning something off that a style turns on needs an explicit "off".
        let styled = self.styled_looks();
        let off = |f: &dyn Fn(&RunProps) -> bool| styled.iter().any(f).then_some(false);
        let set = |f: &dyn Fn(&RunProps) -> bool| if on { Some(true) } else { off(f) };
        let bold = set(&|s| s.bold.or(s.bold_complex) == Some(true));
        let italic = set(&|s| s.italic.or(s.italic_complex) == Some(true));
        let underline = set(&|s| s.underline.as_deref().is_some_and(|u| u != "none"));
        let strike = set(&|s| s.strike.is_some_and(|s| s != Strike::None));
        let (small_caps, no_caps) = (set(&|s| s.small_caps == Some(true)), off(&|s| s.caps == Some(true)));
        self.format(&move |r: &mut RunProps| match t {
            // Word sets complex-script bold and italic with the others.
            Toggle::Bold => (r.bold, r.bold_complex) = (bold, bold),
            Toggle::Italic => (r.italic, r.italic_complex) = (italic, italic),
            Toggle::Underline => r.underline = underline.map(|on| if on { "single" } else { "none" }.into()),
            Toggle::Strike => r.strike = strike.map(|on| if on { Strike::Single } else { Strike::None }),
            Toggle::SmallCaps => {
                r.small_caps = small_caps;
                // Capitals hide small ones.
                if on {
                    r.caps = no_caps;
                }
            }
            Toggle::Superscript => r.baseline = if on { Some(office_core::model::Baseline::Superscript) } else { None },
            Toggle::Subscript => r.baseline = if on { Some(office_core::model::Baseline::Subscript) } else { None },
        });
    }

    /// What the styles alone make the selected text look like, once for each pair of a paragraph's and the
    /// text's own.
    fn styled_looks(&self) -> Vec<RunProps> {
        let Some(w) = word(&self.doc) else { return Vec::new() };
        let blocks = self.blocks(self.story);
        let (from, to) = self.sel.ordered();
        let mut seen: Vec<(Option<String>, Option<String>, Option<RunProps>)> = Vec::new();
        let mut looks = Vec::new();
        for path in pos::paras_between(blocks, &from.path, &to.path) {
            let Some(p) = pos::para(blocks, &path) else { continue };
            let table = super::resolve::table_run(&self.extras, blocks, &path);
            let typed = self.sel.is_collapsed().then(|| self.pending.clone().unwrap_or_else(|| text::props_at(p, from.offset)));
            let mut runs: Vec<&Option<String>> = vec![&None];
            match &typed {
                Some(typed) => runs.push(&typed.style),
                None => p.runs().map(|r| &r.props).chain(p.mark.as_deref()).for_each(|r| runs.push(&r.style)),
            }
            for style in runs {
                if !seen.iter().any(|(para, text, t)| *para == p.props.style && text == style && *t == table) {
                    seen.push((p.props.style.clone(), style.clone(), table.clone()));
                    let own = RunProps { style: style.clone(), ..Default::default() };
                    looks.push(w.styles.resolve_run_in(table.as_ref(), &p.props, &own, self.doc.theme.as_ref()));
                }
            }
        }
        looks
    }

    /// The font and size of the text at the caret, or of most of the document's text when the
    /// caret is in a heading: what a new table starts in.
    fn look_here(&self) -> Option<Box<RunProps>> {
        let p = pos::para(self.blocks(self.story), &self.sel.start().path)?;
        if self.is_heading(p) {
            return self.document_look();
        }
        let direct = self.pending.clone().unwrap_or_else(|| text::props_at(p, self.sel.start().offset));
        self.look_beside_default(&self.look_of(p, &direct))
    }

    /// The font and size most of the document's body text has, which a new header or footer
    /// starts in.
    pub(super) fn document_look(&self) -> Option<Box<RunProps>> {
        let blocks = self.blocks(StoryId::Body);
        let mut looks: Vec<(RunProps, usize)> = Vec::new();
        let mut at = pos::story_start(blocks).map(|p| p.path);
        let mut read = 0;
        while let Some(path) = at {
            if let Some(p) = pos::para(blocks, &path).filter(|p| !self.is_heading(p)) {
                for r in p.runs().filter(|r| r.tracked.deleted.is_none()) {
                    let n = r.text.chars().filter(|c| !c.is_whitespace()).count();
                    if n > 0 {
                        super::state::add_count(&mut looks, self.look_of(p, &r.props), n);
                    }
                }
            }
            read += 1;
            // Enough to tell; a book's worth of paragraphs would only take longer.
            if read > 2000 {
                break;
            }
            at = pos::next_para(blocks, &path);
        }
        let look = looks.into_iter().max_by_key(|(_, n)| *n).map(|(l, _)| l).or_else(|| {
            // Nothing written yet: the font chosen for the first paragraph.
            let p = pos::story_start(blocks).and_then(|s| pos::para(blocks, &s.path))?;
            Some(self.look_of(p, &text::props_at(p, 0)))
        })?;
        self.look_beside_default(&look)
    }

    fn is_heading(&self, p: &Paragraph) -> bool {
        let style = p.props.style.as_ref().and_then(|id| word(&self.doc)?.styles.get(id));
        style.is_some_and(|s| {
            let name = s.name.to_ascii_lowercase();
            name.starts_with("heading ") || name == "title" || name == "subtitle"
        })
    }

    /// The font and size text in `p` with `direct` formatting shows in, its style included.
    pub(super) fn look_of(&self, p: &Paragraph, direct: &RunProps) -> RunProps {
        let r = match word(&self.doc) {
            Some(w) => w.styles.resolve_run(&p.props, direct, self.doc.theme.as_ref()),
            None => direct.clone(),
        };
        only_look(&r)
    }

    /// What of `look` has to be set on a paragraph in the default style for it to look like that.
    fn look_beside_default(&self, look: &RunProps) -> Option<Box<RunProps>> {
        let plain = self.look_of(&Paragraph::default(), &RunProps::default());
        let mut set = look.clone();
        if set.font == plain.font {
            set.font = None;
        }
        if set.font_complex == plain.font_complex {
            set.font_complex = None;
        }
        if set.size == plain.size {
            set.size = None;
        }
        // Word writes the size for complex-script text too, so a size of its own stays beside it.
        if set.size.is_none() && set.size_complex == plain.size_complex {
            set.size_complex = None;
        }
        (!set.is_empty()).then(|| Box::new(set))
    }

    /// `""` takes the font set on the text away, so it has its style's.
    pub fn set_font(&mut self, family: &str) {
        let f = (!family.is_empty()).then(|| family.to_string());
        // The font for complex-script text too (Hebrew, Arabic…), which Word keeps apart.
        self.format(&move |r| {
            r.font = f.clone();
            r.font_complex = f.clone();
        });
    }

    /// Size in half-points (Word's unit: 22 is 11 pt). 0 takes the size set on the text away,
    /// so it has its style's.
    pub fn set_size(&mut self, half_points: u32) {
        let size = (half_points != 0).then(|| FontSize::from_half_points(half_points.clamp(2, 3276)));
        self.format(&move |r| {
            r.size = size;
            r.size_complex = size;
        });
    }

    /// The space between letters, in twentieths of a point, less than 0 to bring them together.
    pub fn set_spacing(&mut self, twips: i64) {
        let spacing = Emu::from_twips(twips.clamp(-super::style_edit::MOST_SPACING, super::style_edit::MOST_SPACING));
        // Left to the styles where they all say the same.
        let styled = self.styled_looks().iter().all(|s| s.spacing.unwrap_or(Emu(0)) == spacing);
        self.format(&move |r| r.spacing = (!styled).then_some(spacing));
    }

    /// `RRGGBB`, with the theme's name for one of its (`8FAADC@accent1+40`), or `auto` for the automatic color.
    pub fn set_color(&mut self, hex: &str) {
        let c = said(hex);
        self.format(&move |r| r.color = c.clone());
    }

    /// One of Word's highlight names (`yellow`, `green`…), or `none`.
    pub fn set_highlight(&mut self, name: &str) {
        let c = (name != "none").then(|| Color { base: ColorBase::Preset { name: name.to_string() }, transforms: Vec::new() });
        self.format(&move |r| r.highlight = c.clone());
    }

    pub fn clear_formatting(&mut self) {
        self.format(&|r| {
            let style = r.style.take().filter(|s| s == "Hyperlink");
            *r = RunProps { style, ..Default::default() };
        });
    }

    pub(super) fn para_change(&mut self, f: &dyn Fn(&mut Paragraph)) {
        let sel = self.sel.clone();
        let root = self.blocks_mut(self.story);
        let mut s = edit::format_paras(root, &sel, f);
        if self.tracking() {
            for splice in &mut s {
                let (Block::Paragraph(before), Block::Paragraph(after)) = (&splice.removed[0], &mut splice.inserted[0]) else { continue };
                let (was, now) = (before.origin.get(), after.origin.get());
                let [was, now] = [was, now].map(|o| o.and_then(|o| o.child(ns::W, "pPr")));
                if before.props != after.props || !crate::styles::same(was, now) {
                    self.mark_paragraph(before, after);
                    splice.apply(self.blocks_mut(self.story));
                }
            }
        }
        self.record(s, None, None);
    }

    /// Aligns the selected paragraphs: `left`, `center`, `right` or `justify`, as on the page.
    /// Word's left and right are the start and end, so a right-to-left paragraph aligned right
    /// is aligned to its start ("left").
    pub fn align(&mut self, a: &str) {
        let rtl = self.rtl_resolver();
        self.para_change(&move |p| p.props.align = Some(align_from(a, rtl(&p.props))));
    }

    /// Makes the selected paragraphs right to left (Word's `w:bidi`), or left to right.
    pub fn set_direction(&mut self, rtl: bool) {
        let resolve = self.rtl_resolver();
        self.para_change(&move |p| {
            let styled = resolve(&office_core::model::ParaProps { rtl: None, ..p.props.clone() });
            p.props.rtl = if styled == rtl { None } else { Some(rtl) };
        });
    }

    /// Whether a paragraph with these properties is right to left, its style included.
    pub(crate) fn is_rtl(&self, props: &office_core::model::ParaProps) -> bool {
        props.rtl.unwrap_or_else(|| word(&self.doc).is_some_and(|w| w.styles.resolve_para(props).rtl == Some(true)))
    }

    /// [`WordView::is_rtl`] to keep, for changing paragraphs.
    pub(crate) fn rtl_resolver(&self) -> impl Fn(&office_core::model::ParaProps) -> bool + 'static {
        let styles = word(&self.doc).map(|w| w.styles.clone());
        move |props| match props.rtl {
            Some(rtl) => rtl,
            None => styles.as_ref().is_some_and(|s| s.resolve_para(props).rtl == Some(true)),
        }
    }

    /// Puts the selected paragraphs in a style, or the selected text in one for text.
    pub fn set_style(&mut self, id: &str) {
        self.add_style(id);
        let id = id.to_string();
        if word(&self.doc).and_then(|w| w.styles.get(&id)).is_some_and(|s| s.kind == crate::StyleKind::Character) {
            return self.format(&move |r| r.style = Some(id.clone()));
        }
        self.para_change(&move |p| p.props.style = Some(id.clone()));
    }

    /// Adds one of Word's built-in styles, unless the document has it.
    pub(super) fn add_style(&mut self, id: &str) {
        if crate::ensure_style(&mut self.doc, id) {
            self.shared_extra(serde_json::json!({ "style": id }));
            self.styles_changed();
        }
    }

    /// Line spacing as a multiple of single spacing.
    pub fn line_spacing(&mut self, multiple: f64) {
        let pct = Percent((multiple * Percent::WHOLE as f64).round() as i32);
        self.para_change(&move |p| p.props.line_spacing = Some(office_core::model::LineSpacing::Multiple(pct)));
    }

    /// Sets the selected paragraphs' indents and spacing; `None` leaves one as it is. A hanging
    /// indent moves the lines after the first in, so the first keeps its place.
    pub fn set_indents(&mut self, set: super::ParaIndents<Option<i64>>) {
        self.change_props(&|view, p| {
            let mut props = p.props.clone();
            set.set(view.indents_of(None, p), view.is_rtl(&p.props), &mut props);
            props
        });
    }

    /// Gives each selected paragraph the properties `f` works out from the document.
    fn change_props(&mut self, f: &dyn Fn(&WordView, &Paragraph) -> office_core::model::ParaProps) {
        let blocks = self.blocks(self.story);
        let (from, to) = self.sel.ordered();
        let paths = pos::paras_between(blocks, &from.path, &to.path);
        let props: Vec<_> = paths.iter().filter_map(|path| pos::para(blocks, path)).map(|p| f(self, p)).collect();
        // para_change goes through the same paragraphs in the same order.
        let props = std::cell::RefCell::new(props.into_iter());
        self.para_change(&|p| {
            if let Some(new) = props.borrow_mut().next() {
                p.props = new;
            }
        });
    }

    /// Puts the selected paragraphs in a bulleted or numbered list, or takes them out (`None`).
    /// Paragraphs already in a list of that kind come out of it, like Word's toggle.
    pub fn list(&mut self, kind: Option<ListKind>) {
        if self.story != StoryId::Body {
            return;
        }
        let state = self.state_now();
        let kind = match (kind, state.list.as_deref()) {
            (Some(ListKind::Bullets), Some("bullet")) | (Some(ListKind::Numbers), Some("numbered")) => None,
            (k, _) => k,
        };
        let blocks = self.blocks(StoryId::Body);
        let from = self.sel.ordered().0;
        // A new list goes on from the list just before, when it's the same kind.
        let prev = kind
            .and_then(|_| pos::prev_para(blocks, &from.path))
            .and_then(|pp| pos::para(blocks, &pp))
            .and_then(|p| crate::list_of(&self.doc, p));
        if self.closed() && !super::on_demand::may_edit(self, &from) {
            self.refused += 1;
            return;
        }
        let num = kind.map(|k| match prev {
            Some((n, _)) if n != "0" && self.list_kind(&n) == Some(k) => n,
            _ => self.new_list(k),
        });
        self.put_in_list(num.as_deref());
    }

    /// Makes a list, under an id unique among the copies when shared, and returns the id.
    pub(super) fn new_list(&mut self, kind: ListKind) -> String {
        let from = self.first_id();
        let (abs, id) = crate::add_list_from(&mut self.doc, kind, from.map(|f| (f, f)));
        let id = id.to_string();
        let kind = if kind == ListKind::Numbers { "numbers" } else { "bullets" };
        self.shared_extra(serde_json::json!({ "list": id, "abstract": abs, "kind": kind }));
        // The new list's indents are in the numbering part.
        self.reread_extras();
        self.story_cache.clear();
        id
    }

    /// Where this copy's ids for lists and what they use start when the document is shared: each copy from a
    /// place of its own, far from the others', and all in what fits 16 bits.
    pub(super) fn first_id(&self) -> Option<u32> {
        self.replica.as_ref().map(|r| 1000 + r.tag().bytes().fold(0, |n, b| (n * 31 + b as u64) * 7919 % 30_011) as u32)
    }

    /// Puts the selected paragraphs in a list, each at the level it's at, or takes them out of theirs.
    pub(super) fn put_in_list(&mut self, num: Option<&str>) {
        let (from, to) = self.sel.ordered();
        let paths = pos::paras_between(self.blocks(StoryId::Body), &from.path, &to.path);
        // The style paragraphs without one get, which looks as it will once it's saved.
        if num.is_some() {
            self.add_style("ListParagraph");
        }
        // Lists change paragraphs' markup (numPr), which the layer writes into their origins.
        self.begin_group();
        for path in paths {
            let Some(level) = pos::para(self.blocks(StoryId::Body), &path).map(|p| p.props.level.unwrap_or(0)) else { continue };
            self.set_list_at(&path, num.map(|n| (n, level)));
        }
        self.end_group();
        self.stale = true;
    }

    /// Puts the paragraph at `path` in the current story in a list (or takes it out), as one
    /// recorded step, so undo and the people editing with you get its new markup too.
    pub(super) fn set_list_at(&mut self, path: &Path, list: Option<(&str, u8)>) {
        let base = crate::list_paragraph_base(&self.doc);
        let story = self.story;
        let Some(before) = pos::para(self.blocks(story), path).cloned() else { return };
        let mut after = before.clone();
        crate::set_paragraph_list(&mut after, base, list);
        if after == before && after.origin.get().map(Element::to_xml_string) == before.origin.get().map(Element::to_xml_string) {
            return;
        }
        self.mark_paragraph(&before, &mut after);
        let Some(p) = pos::para_mut(self.blocks_mut(story), path) else { return };
        *p = after.clone();
        let s = Splice {
            container: path.container().to_vec(),
            index: path.block(),
            removed: vec![Block::Paragraph(before)],
            inserted: vec![Block::Paragraph(after)],
            sides: None,
        };
        self.record(vec![s], None, None);
    }

    pub(super) fn list_kind(&self, num: &str) -> Option<ListKind> {
        let levels = word(&self.doc)?.numbering.levels(num)?;
        Some(if levels.first()?.format == "bullet" { ListKind::Bullets } else { ListKind::Numbers })
    }

    /// Deeper (`1`) or shallower (`-1`) in a list; outside lists, the indent moves by half an inch.
    pub fn indent(&mut self, delta: i32) {
        let blocks = self.blocks(self.story);
        let doc = &self.doc;
        let in_list = pos::para(blocks, &self.sel.focus.path).is_some_and(|p| crate::list_of(doc, p).is_some_and(|(n, _)| n != "0"));
        if in_list {
            self.begin_group();
            self.change_props(&|view, p| {
                let mut props = p.props.clone();
                // The level can come from the style, as a numbered heading's does.
                let list = crate::list_of(&view.doc, p);
                let from = list.as_ref().map_or(0, |(_, l)| *l);
                let to = (from as i32 + delta).clamp(0, 8) as u8;
                props.level = Some(to);
                // An indent of its own moves as far as the list's levels are apart.
                if let Some(own) = props.indent_start {
                    let levels = list.and_then(|(n, _)| view.extras.levels.get(&n));
                    let plain = office_core::model::ParaProps { indent_start: None, ..props.clone() };
                    let styled = word(&view.doc).and_then(|w| w.styles.resolve_para(&plain).indent_start);
                    let at = |l: u8| levels.and_then(|v| v.get(l as usize)?.indent_start).or(styled).map_or(0, |e| e.0);
                    props.indent_start = Some(Emu(own.0 + at(to) - at(from)));
                }
                props
            });
            // The level lives in numPr too.
            let (from, to) = self.sel.ordered();
            let paths = pos::paras_between(self.blocks(self.story), &from.path, &to.path);
            for path in paths {
                let list = pos::para(self.blocks(self.story), &path)
                    .and_then(|p| crate::list_of(&self.doc, p).map(|(n, _)| (n, p.props.level.unwrap_or(0))));
                if let Some((n, level)) = list {
                    self.set_list_at(&path, Some((&n, level)));
                }
            }
            self.end_group();
        } else {
            let step = Emu::from_inches(0.5).0;
            self.change_props(&|view, p| {
                let now = view.indents_of(None, p);
                let start = Emu::from_twips(if view.is_rtl(&p.props) { now.right } else { now.left }).0;
                // Not into the margin, unless it's there already.
                let edge = (start + step * delta as i64).max(start.min(0));
                office_core::model::ParaProps {
                    indent_start: Some(Emu(edge - Emu::from_twips(now.first_line).0.min(0))),
                    ..p.props.clone()
                }
            });
        }
    }

    // ---- clipboard ----

    /// The selection as plain text and as model blocks (JSON) for pasting back into Writan.
    pub fn copy(&self) -> (String, String) {
        let mut blocks = self.copied_drawing().unwrap_or_else(|| self.copied());
        Self::without_changes(&mut blocks);
        self.clip(blocks)
    }

    /// What's selected, as blocks: of a table, the cells.
    fn copied(&self) -> Vec<Block> {
        let mut blocks = edit::copy(self.blocks(self.story), &self.sel);
        if let (Some((_, [rows, cols])), [Block::Table(t)]) = (self.cells_selected(), &mut blocks[..]) {
            // (No cell reaches out of the block, so its rows and columns are cut out as they are.)
            let cut = |n: usize, (_, to): (usize, usize)| (to + 1).min(n)..n;
            t.rows.drain(cut(t.rows.len(), rows));
            t.rows.drain(..rows.0);
            t.columns.drain(cut(t.columns.len(), cols));
            t.columns.drain(..cols.0.min(t.columns.len()));
            for row in &mut t.rows {
                row.cells.drain(cut(row.cells.len(), cols));
                row.cells.drain(..cols.0.min(row.cells.len()));
            }
        }
        blocks
    }

    fn clip(&self, mut blocks: Vec<Block>) -> (String, String) {
        self.copy_notes(&mut blocks);
        self.copy_parts(&mut blocks);
        let text = office_core::model::blocks_text(&blocks);
        let json = serde_json::to_string(&blocks).unwrap_or_default();
        (text, json)
    }

    pub fn cut(&mut self) -> (String, String) {
        // (A copy is of the whole group, so what's picked in it stays.)
        if self.held_drawing().is_some() && !self.picked_in.is_empty() {
            return self.copy();
        }
        if let Some(id) = self.selected_floating() {
            let out = self.copy();
            self.delete_drawing(id);
            return out;
        }
        let mut blocks = self.copied();
        Self::without_changes(&mut blocks);
        // Cutting leaves floating drawings where they are: a paste would have them twice.
        super::drawings::drop_floating(&mut blocks);
        let out = self.clip(blocks);
        if !self.sel.is_collapsed() {
            let sel = self.sel.clone();
            let e = self.delete_sel_to(&sel, false);
            self.apply_nonempty(e, None);
        }
        out
    }

    pub(super) fn insert_blocks(&mut self, mut blocks: Vec<Block>) -> Edit {
        if self.tracking() {
            for block in &mut blocks {
                if let Block::Table(table) = block {
                    for row in &mut table.rows {
                        self.mark_row(row, true);
                    }
                }
            }
        }
        let sel = self.sel.clone();
        self.replace_sel(&sel, |root, at| edit::insert_blocks(root, at, blocks))
    }

    /// Pastes blocks copied from Writan (JSON), or plain text if they can't be read.
    pub fn paste(&mut self, text: &str, json: Option<&str>) {
        // (In the text of a shape that's picked in a group, if it has any.)
        if !self.picked_in.is_empty() {
            self.open_selected();
        }
        if self.leave_prompt() {
            self.paste(text, json);
            return self.end_group();
        }
        let mut blocks: Option<Vec<Block>> = json.and_then(|j| serde_json::from_str(j).ok());
        // Only one paragraph's text can go in a control in a line.
        if blocks.as_ref().is_some_and(|b| !matches!(&b[..], [Block::Paragraph(_)])) && self.breaks_line().is_some() {
            blocks = None;
        }
        match blocks {
            Some(mut blocks) if !blocks.is_empty() => {
                blocks = blocks.into_iter().map(edit::strip_origins).collect();
                Self::without_changes(&mut blocks);
                self.paste_notes(&mut blocks);
                self.paste_parts(&mut blocks);
                self.own_controls(&mut blocks);
                let one = self.settle_pasted(&mut blocks);
                // One paragraph pastes into the text; more become paragraphs of their own.
                if let [Block::Paragraph(p)] = blocks.as_slice() {
                    self.paste_inline(p.clone());
                } else {
                    let e = self.insert_blocks(blocks);
                    self.apply_edit(e, None);
                }
                if one {
                    self.pick_pasted();
                }
            }
            _ => {
                let t = text.replace("\r\n", "\n").replace('\r', "\n");
                self.insert_text(&t);
            }
        }
    }

    /// Replaces the selection with a paragraph's content, in the text: tracked with tracking on.
    pub(super) fn paste_inline(&mut self, p: Paragraph) {
        self.put_inline(p, true);
    }

    /// [`Self::paste_inline`]; `keep` keeps the floating drawings in what it replaces, which
    /// putting back a version's text, floating drawings and all, doesn't.
    pub(super) fn put_inline(&mut self, p: Paragraph, keep: bool) {
        let sel = self.sel.clone();
        let mut e = if keep || self.tracking() { self.delete_sel(&sel) } else { self.delete_exactly(&sel) };
        let at = e.selection.clone().map(|s| s.focus).unwrap_or(sel.focus);
        let root = self.blocks_mut(self.story);
        let n = text::len(&p);
        if let Some(s) = edit::change_para(root, &at.path, |target| {
            let i = text::boundary(target, at.offset);
            for (k, inline) in p.content.into_iter().enumerate() {
                target.content.insert(i + k, inline);
            }
        }) {
            e.splices.push(s);
        }
        e.selection = Some(Selection::caret(Pos::new(at.path.clone(), at.offset + n)));
        self.mark_new(&mut e, &at);
        self.apply_edit(e, None);
    }

    // ---- links ----

    pub fn set_link(&mut self, url: &str) {
        if self.sel.is_collapsed() {
            return;
        }
        let url = url.trim().to_string();
        let sel = self.sel.clone();
        self.begin_group();
        let root = self.blocks_mut(self.story);
        let s = edit::set_link(root, &sel, Some(Link { url: Some(url), ..Default::default() }));
        self.record(s, None, None);
        let root = self.blocks_mut(self.story);
        let s = edit::format_runs(root, &sel, &as_link);
        self.record(s, None, None);
        self.end_group();
        let end = self.sel.end().clone();
        self.set_selection(Selection::caret(end));
    }

    pub fn remove_link(&mut self) {
        let mut sel = self.sel.clone();
        if sel.is_collapsed() {
            // The whole link around the caret.
            let blocks = self.blocks(self.story);
            if let Some(p) = pos::para(blocks, &sel.focus.path) {
                let flat = text::flat(p);
                if let Some((i, _)) = text::inline_at(p, sel.focus.offset.saturating_sub(1)) {
                    if let Inline::Text(r) = &p.content[i] {
                        let link = r.link.clone();
                        if link.is_some() {
                            let mut a = i;
                            while a > 0 && matches!(&p.content[a - 1], Inline::Text(x) if x.link == link) {
                                a -= 1;
                            }
                            let mut b = i;
                            while b + 1 < p.content.len() && matches!(&p.content[b + 1], Inline::Text(x) if x.link == link) {
                                b += 1;
                            }
                            sel = Selection {
                                anchor: Pos::new(sel.focus.path.clone(), flat.spans[a].0),
                                focus: Pos::new(sel.focus.path.clone(), flat.spans[b].1),
                            };
                        }
                    }
                }
            }
        }
        let root = self.blocks_mut(self.story);
        let s = edit::set_link(root, &sel, None);
        self.record(s, None, None);
    }

    /// The link the caret or selection is in.
    pub fn link(&self) -> Option<String> {
        let blocks = self.blocks(self.story);
        let at = self.sel.start();
        let p = pos::para(blocks, &at.path)?;
        let probe = if self.sel.is_collapsed() { at.offset.saturating_sub(1) } else { at.offset };
        let (i, _) = text::inline_at(p, probe)?;
        match &p.content[i] {
            Inline::Text(r) => r.link.as_ref()?.url.clone(),
            _ => None,
        }
    }

    // ---- find and replace ----

    /// Every match of `query` in the current story: (path, start, end).
    pub fn find(&self, query: &str, match_case: bool, whole_word: bool) -> Vec<(Path, u32, u32)> {
        let mut out = Vec::new();
        for (path, p) in super::history::body_paras(self.blocks(self.story)) {
            out.extend(matches_in(p, query, match_case, whole_word).into_iter().map(|(a, b)| (path.clone(), a, b)));
        }
        out
    }

    /// The body, and the headers, footers and notes it shows. A file also keeps ones nothing uses any
    /// more, such as a note whose reference was deleted.
    fn shown_stories(&self) -> Vec<StoryId> {
        let mut out = vec![StoryId::Body];
        let sections = crate::sections(&self.doc);
        for kind in [StoryKind::Header, StoryKind::Footer] {
            // A section without its own uses those of the one before it.
            let mut linked: Vec<(String, usize)> = Vec::new();
            for s in &sections {
                for (slot, i) in super::paginate::section_stories(&self.doc, s, kind) {
                    linked.retain(|(other, _)| *other != slot);
                    linked.push((slot, i));
                }
                for (slot, i) in &linked {
                    let used = match slot.as_str() {
                        "first" => s.title_page,
                        "even" => self.extras.even_headers,
                        _ => true,
                    };
                    if used && !out.contains(&StoryId::Story(*i)) {
                        out.push(StoryId::Story(*i));
                    }
                }
            }
        }
        for kind in [NoteKind::Footnote, NoteKind::Endnote] {
            let ids = super::notes::referenced(self.blocks(StoryId::Body), kind);
            out.extend(ids.iter().filter_map(|id| self.note_index(kind, id)).map(StoryId::Note));
        }
        out
    }

    /// Whether [`WordView::find`] would come upon `query` in any part of the document: the body, a
    /// header, footer or note, or a text box in one of them.
    pub fn has_text(&mut self, query: &str) -> bool {
        let has = |blocks: &[Block]| super::history::body_paras(blocks).iter().any(|(_, p)| !matches_in(p, query, false, false).is_empty());
        let stories = self.shown_stories();
        if stories.iter().any(|&story| has(self.blocks(story))) {
            return true;
        }
        for story in stories {
            let Some(part) = super::drawings::story_part(&self.doc, story) else { continue };
            let mut boxes = Vec::new();
            for (_, p) in super::history::body_paras(self.blocks(story)) {
                for inline in &p.content {
                    let Inline::Raw { xml } = inline else { continue };
                    boxes.extend(super::box_text::boxes_in(xml).into_iter().map(|(_, _, text)| text.clone()));
                }
            }
            if boxes.iter().any(|text| read_blocks_in(&mut self.doc, &part, text).is_ok_and(|blocks| has(&blocks))) {
                return true;
            }
        }
        false
    }

    /// Replaces each `(path, start, end)` with `by`, last first so earlier offsets hold. The
    /// matches are [`WordView::find`]'s, in the story being edited (a header, a note or the body).
    pub fn replace(&mut self, matches: &[(Path, u32, u32)], by: &str) {
        self.begin_group();
        for (path, a, b) in matches.iter().rev() {
            let sel = Selection { anchor: Pos::new(path.clone(), *a), focus: Pos::new(path.clone(), *b) };
            self.sel = self.clamp(sel);
            if by.is_empty() {
                let sel = self.sel.clone();
                let e = self.delete_sel(&sel);
                self.apply_nonempty(e, None);
            } else {
                self.insert_text(by);
            }
        }
        self.end_group();
    }

    // ---- tracked changes ----

    /// The tracked changes in all editable stories.
    pub fn revisions(&self) -> Vec<crate::Revision> {
        self.stories().flat_map(|story| self.story_revisions(story)).map(|(r, _)| r).collect()
    }

    /// Goes up whenever [`Self::revisions`] may list something different, so the host can keep
    /// the list it has. Typing, moving the caret and other changes that leave every tracked
    /// change as it was don't change it.
    pub fn revisions_version(&mut self) -> u64 {
        self.settle_revisions();
        #[cfg(test)]
        self.check_revisions_version();
        self.revisions_version
    }

    /// Counts a story change no splice accounted for as a change to the tracked changes.
    pub(crate) fn settle_revisions(&mut self) {
        if self.revisions_unchecked {
            self.revisions_unchecked = false;
            self.revisions_version += 1;
        }
    }

    /// Notes that something other than a splice changed the tracked changes, or may have.
    pub(crate) fn revisions_changed(&mut self) {
        self.revisions_version += 1;
    }

    /// Notes a splice done or undone. The list is each block's tracked changes in order, so it
    /// changed only if the blocks the splice took out list different ones from those it put in.
    pub(crate) fn note_revisions(&mut self, splice: &Splice) {
        // Anything but a paragraph changed in its place may bring a paragraph back, in a table too.
        let id = |b: &[Block]| if let [Block::Paragraph(p)] = b { super::history::para_id(p).map(str::to_string) } else { None };
        let in_place = id(&splice.inserted).is_some_and(|i| id(&splice.removed).is_some_and(|r| r == i));
        if !in_place && !splice.inserted.is_empty() {
            self.blocks_put_in += 1;
        }
        if crate::revisions::list_in(&splice.removed) != crate::revisions::list_in(&splice.inserted) {
            self.revisions_version += 1;
        }
    }

    /// Tests: an unchanged version means an unchanged list.
    #[cfg(test)]
    pub(crate) fn check_revisions_version(&mut self) {
        let now = self.revisions();
        if let Some((version, seen)) = &self.revisions_seen {
            if *version == self.revisions_version {
                assert_eq!(seen, &now, "revisions() changed but revisions_version stayed {version}");
            }
        }
        self.revisions_seen = Some((self.revisions_version, now));
    }

    /// Resolve every story as one undoable change. The code loads on demand.
    pub fn resolve_revisions(&mut self, accept: bool) -> usize {
        if self.settled_review() {
            return 0;
        }
        super::on_demand::settle_changes(self, None, accept)
    }

    /// Whether changes can't be accepted or rejected, since the document restricts what's done with it. That's noted.
    fn settled_review(&mut self) -> bool {
        self.restriction().is_some() && {
            self.refused += 1;
            true
        }
    }

    pub fn resolve_revision(&mut self, index: usize, accept: bool) -> usize {
        if self.settled_review() {
            return 0;
        }
        let Some((story, index, _)) = self.revision_at(index) else { return 0 };
        super::on_demand::settle_changes(self, Some((story, index)), accept)
    }

    pub(super) fn review(&mut self, only: Option<(StoryId, usize)>, accept: bool) -> usize {
        let mut count = 0;
        let mut steps = Vec::new();
        let mut section = None;
        let mut breaks = (Vec::new(), None);
        for story in self.stories() {
            if only.is_some_and(|(s, _)| s != story) {
                continue;
            }
            let only = only.map(|(_, i)| i);
            if story == StoryId::Body {
                section = self.settled_section(only, accept);
                count += usize::from(section.is_some());
                if only.is_some() && section.is_some() {
                    break;
                }
            }
            let blocks = self.blocks(story);
            let Some(start) = blocks.iter().position(review_candidate) else { continue };
            // Resolve all marks together (moves and repeated ids can span several blocks).
            // A removed paragraph mark can join the last changed block to its successor.
            let last = blocks.iter().rposition(review_candidate).unwrap();
            let end = (last + 2).min(blocks.len());
            let mut after = blocks[start..end].to_vec();
            let Ok(done) = crate::revisions::resolve_in(&mut self.doc, story, &mut after, only, accept) else { return 0 };
            if done.count == 0 {
                continue;
            }
            count += done.count;
            let before = self.blocks(story);
            self.settle_reviewed(&before[start..end], &mut after, accept);
            if !done.breaks.is_empty() {
                let next = before[end..].iter().position(|b| ends_section(b).is_some());
                breaks = (done.breaks, next.map(|i| start + after.len() + i));
            }
            // Only paragraphs were left out of the working copy.
            if start == 0 && end == before.len() && !after.iter().any(|b| matches!(b, Block::Paragraph(_))) {
                after.push(Block::Paragraph(Paragraph::default()));
            }
            let mut changes = Self::review_splices(&before[start..end], &after);
            for splice in &mut changes {
                splice.index += start as u32;
            }
            steps.extend(changes.into_iter().map(|s| WStep::Text(story, s)));
        }
        let mut sections = section.and_then(|sect| self.section_step(None, sect)).into_iter().collect::<Vec<_>>();
        if !steps.is_empty() || !sections.is_empty() {
            let before = (self.story, self.sel.clone());
            for step in &mut steps {
                self.redo_step(step);
                if let WStep::Text(story, splice) = step {
                    self.give_new_paragraphs_ids(*story, std::slice::from_mut(splice));
                }
                self.note_step(step, false);
            }
            let (gone, next) = breaks;
            if !gone.is_empty() {
                let mut to = self.settings_at(next);
                gone.iter().rev().for_each(|gone| crate::sections::take_over(&mut to, gone));
                sections.extend(self.section_step(next, to));
            }
            steps.append(&mut sections);
            self.unrecorded = false;
            // Resolving can change the document's other parts too (see `resolve_in`).
            self.revisions_unchecked = false;
            self.revisions_changed();
            self.sel = self.clamp(self.sel.clone());
            self.shared_made(&steps);
            self.history.record(steps, before, (self.story, self.sel.clone()), None);
            self.goal_x = None;
            self.caret_near = None;
        }
        count
    }

    fn review_splices(before: &[Block], after: &[Block]) -> Vec<Splice> {
        // Only the blocks that changed, so another copy resolving a change elsewhere at the
        // same time keeps its own.
        // Each stretch of changed blocks on its own, so typing in a block between two that
        // changed doesn't stand in the way. Resolving only takes blocks away (a paragraph whose
        // mark goes, a table whose rows all go), so after a stretch the two line up again a few
        // blocks on.
        // Recorded last first, so each one's place is where it was in the body before: the
        // ones above it haven't changed yet. That's the frame another copy's changes are in.
        let mut stretches = Vec::new();
        let (mut i, mut j) = (0, 0);
        while i < before.len() && j < after.len() {
            if same_block(&before[i], &after[j]) {
                i += 1;
                j += 1;
                continue;
            }
            // The nearest pair that's the same again, the stretch of `after` no longer than
            // the stretch of `before` it replaces.
            let sync = (i + 1..before.len().min(i + 4096)).find_map(|k| {
                let ahead = &after[j..after.len().min(j + 1 + (k - i))];
                ahead.iter().position(|b| same_block(&before[k], b)).map(|d| (k, j + d))
            });
            let (k, l) = sync.unwrap_or((before.len(), after.len()));
            stretches.push((i, k, j, l));
            (i, j) = (k, l);
        }
        if i < before.len() || j < after.len() {
            stretches.push((i, before.len(), j, after.len()));
        }
        stretches
            .into_iter()
            .rev()
            .map(|(i, k, j, l)| Splice {
                container: Vec::new(),
                index: i as u32,
                removed: before[i..k].to_vec(),
                inserted: after[j..l].to_vec(),
                sides: None,
            })
            .collect()
    }

    // ---- headings ----

    /// The body's headings: (text, depth, path).
    pub fn outline(&self) -> Vec<(String, u8, Path)> {
        let Some(w) = word(&self.doc) else { return Vec::new() };
        let blocks = self.blocks(StoryId::Body);
        let mut out = Vec::new();
        for (i, b) in blocks.iter().enumerate() {
            let Block::Paragraph(p) = b else { continue };
            let Some(id) = &p.props.style else { continue };
            let Some(style) = w.styles.get(id) else { continue };
            let name = style.name.to_ascii_lowercase();
            let level = name.strip_prefix("heading ").and_then(|n| n.trim().parse::<u8>().ok());
            if let Some(level) = level {
                out.push((p.plain_text().trim().to_string(), level.saturating_sub(1), Path::top(i as u32)));
            }
        }
        out
    }

    pub fn word_count(&self) -> usize {
        let blocks = self.blocks(StoryId::Body);
        let mut n = 0;
        let mut at = pos::story_start(blocks).map(|p| p.path);
        while let Some(path) = at {
            if let Some(p) = pos::para(blocks, &path) {
                n += p.plain_text().split_whitespace().filter(|w| w.chars().any(|c| c.is_alphanumeric())).count();
            }
            at = pos::next_para(blocks, &path);
        }
        n
    }

    // ---- tables ----

    pub fn insert_table(&mut self, rows: u32, cols: u32) {
        let rows = rows.clamp(1, 200) as usize;
        let cols = cols.clamp(1, 63) as usize;
        let width = self
            .sections
            .iter()
            .find(|s| self.sel.focus.path.0[0] >= s.first && self.sel.focus.path.0[0] <= s.last)
            .map(|s| s.section.text_width())
            .unwrap_or(Emu::from_inches(6.27));
        let col = Emu(width.0 / cols as i64);
        // As Word makes one: its lines are its style's.
        self.add_style("TableGrid");
        let tbl_pr = Element::new(ns::W, "tblPr")
            .with_child(Element::new(ns::W, "tblW").with_attr(ns::W, "w", "0").with_attr(ns::W, "type", "auto"))
            .with_child(Element::new(ns::W, "tblLook").with_attr(ns::W, "val", "04A0"));
        // The cells start in the font of the text around the table.
        let mark = self.look_here();
        let table = Table {
            columns: vec![col; cols],
            rows: (0..rows).map(|_| Row { cells: (0..cols).map(|_| empty_cell(mark.clone())).collect(), ..Default::default() }).collect(),
            style: Some("TableGrid".into()),
            origin: Origin::new(Element::new(ns::W, "tbl").with_child(tbl_pr)),
        };
        let mut e = self.insert_blocks(vec![Block::Table(table)]);
        // A splice marking the split paragraph can follow the table splice.
        for Splice { container, index, inserted, .. } in e.splices.iter().rev() {
            if let Some(off) = inserted.iter().position(|b| matches!(b, Block::Table(_))) {
                let mut c = container.clone();
                c.extend([index + off as u32, 0, 0, 0]);
                e.selection = Some(Selection::caret(Pos::new(Path(c), 0)));
                break;
            }
        }
        self.apply_edit(e, None);
    }

    /// The table the caret is in: its path, and the caret's cell.
    pub fn table_at_caret(&self) -> Option<(Path, u32, u32, &Table)> {
        let (table, row, col) = self.sel.focus.path.cell()?;
        let blocks = self.blocks(self.story);
        match pos::blocks_at(blocks, table.container())?.get(table.block() as usize)? {
            Block::Table(t) if (row as usize) < t.rows.len() && (col as usize) < t.rows[row as usize].cells.len() => {
                Some((table, row, col, t))
            }
            _ => None,
        }
    }

    /// How wide the text beside a table is, from where the table starts.
    pub(super) fn text_beside(&self, path: &Path, t: &Table) -> Emu {
        let body = (self.story == StoryId::Body).then(|| self.sections.iter().find(|s| path.0[0] >= s.first && path.0[0] <= s.last));
        let section = body.flatten().or(self.pages.get(self.story_page).and_then(|p| self.sections.get(p.section)));
        let text = section.map_or(Emu::from_inches(6.5), |s| s.section.column_boxes().iter().map(|c| c.1).min().unwrap_or_default());
        let indent = t.origin.get().and_then(|o| o.path(ns::W, &["tblPr", "tblInd"])?.attr_ns(ns::W, "w")?.parse::<i64>().ok());
        Emu(text.0 - Emu::from_twips(indent.unwrap_or(0)).0)
    }

    /// How wide the table at `path` can get without sticking out of the text more than it does.
    fn table_room(&self, path: &Path, t: &Table) -> Emu {
        let now: i64 = t.columns.iter().map(|c| c.0).sum();
        Emu(self.text_beside(path, t).0.max(now))
    }

    /// The line at the side of a table's columns within `near` of a point on a page, to drag: which table, and what
    /// [`TableEdge`] says. Only in the document's own text.
    pub fn table_edge_at(&self, page: usize, x: f64, y: f64, near: f64) -> Option<TableEdge> {
        if self.story != StoryId::Body {
            return None;
        }
        let p = self.pages.get(page)?.part_at(x, y);
        if y < p.body_y || y >= p.body_y + p.bottom - p.top {
            return None;
        }
        let flow = &self.sections.get(p.section)?.flow;
        let (t, (left, top), edge) = flow.table_edge_at(x - p.body_x, y - p.body_y + p.top, near, (p.top, p.bottom))?;
        // Where a table that floats is comes from its place on the page.
        if edge == 0 && (t.anchor.is_some() || t.rtl) {
            return None;
        }
        let (wide, at) = (t.cols.last().copied()?, *t.cols.get(edge)?);
        let across = if t.rtl { wide - at } else { at };
        Some(TableEdge {
            table: t.path.0.clone(),
            edge,
            widths: t.cols.windows(2).map(|c| c[1] - c[0]).collect(),
            indent: t.x,
            rtl: t.rtl,
            x: p.body_x + left + across,
            top: p.body_y + (top.max(p.top) - p.top),
            bottom: p.body_y + ((top + t.height).min(p.bottom) - p.top),
        })
    }

    /// The cells the selection is over when it's over more than one of a table's: the table, and which rows and which
    /// columns, from the first to the last. A cell that's partly in it is all in it.
    pub(super) fn cells_selected(&self) -> Option<(Path, [(usize, usize); 2])> {
        let (from, to) = self.sel.ordered();
        let blocks = self.blocks(self.story);
        let [a, b] = pos::cells_between(blocks, &from.path, &to.path)?;
        Some((Path(a.0), [(a.1, b.1), (a.2, b.2)]))
    }

    /// Rejects the merge that made a cell, if that isn't accepted yet.
    pub(super) fn take_back_merge(&mut self, table: &Path, cell: (u32, u32)) -> bool {
        let Some(i) = crate::revisions::merge_at(self.blocks(self.story), &table.0, cell) else { return false };
        let before = self.stories().take_while(|s| *s != self.story);
        let before: usize = before.map(|s| self.story_revisions(s).len()).sum();
        self.resolve_revision(before + i, false) > 0
    }

    /// Changes the caret's table. A new row and deleting it all are for Tab and Backspace too, so they're always here.
    pub fn table_op(&mut self, op: TableOp) {
        match op {
            TableOp::InsertRow { below } => self.insert_row(below),
            TableOp::Delete => self.delete_caret_table(),
            op => super::on_demand::change_table(self, op),
        }
    }

    fn insert_row(&mut self, below: bool) {
        let Some((path, row, col, t)) = self.table_at_caret() else { return };
        let mut t = t.clone();
        let (row, col) = (row as usize, col as usize);
        let at = if below { row + t.rows[row].cells[col].row_span.max(1) as usize } else { row };
        let cols = t.columns.len().max(t.rows[row].cells.len());
        let mut new =
            Row { cells: (0..cols).map(|c| empty_cell(t.rows[row].cells.get(c).and_then(cell_look))).collect(), ..Default::default() };
        // Inside a cell spanning down, the new row is covered there and the span grows.
        if at > 0 && at < t.rows.len() {
            for (c, cell) in new.cells.iter_mut().enumerate() {
                if t.rows[at].cells.get(c).is_some_and(|x| x.covered) {
                    // Only a cell from a row above spans across the new row; one merged
                    // across row `at` alone ends above it.
                    if let Some((r0, c0)) = t.owner(at, c).filter(|&(r0, _)| r0 < at) {
                        if c0 == c {
                            t.rows[r0].cells[c0].row_span += 1;
                        }
                        *cell = Cell { covered: true, ..Default::default() };
                    }
                }
            }
        }
        // Where a column is being put in or taken out, so is the new row's cell in it.
        for (cell, like) in new.cells.iter_mut().zip(&t.rows[row].cells).filter(|(new, _)| !new.covered) {
            let Some(mark) = ["cellIns", "cellDel"].iter().find_map(|m| cell_mark(like, m, false)) else { continue };
            if !like.covered {
                let width = crate::cells::props(like).and_then(|p| p.child(ns::W, "tcW")).cloned();
                crate::cells::change_props(cell, |pr| {
                    pr.children.extend(width.map(office_core::xml::Node::Element));
                    pr.place(mark.clone(), crate::styles::CELL)
                });
            }
        }
        if self.tracking() {
            self.mark_row(&mut new, true);
        }
        t.rows.insert(at, new);
        self.replace_table(path, t, (at, col), false);
    }

    fn delete_caret_table(&mut self) {
        let Some((path, row, col, t)) = self.table_at_caret() else { return };
        if !self.tracking() {
            return self.delete_table(&path);
        }
        let mut t = t.clone();
        t.rows.retain_mut(|r| self.mark_row(r, false));
        if t.rows.is_empty() {
            return self.delete_table(&path);
        }
        let row = (row as usize).min(t.rows.len() - 1);
        self.replace_table(path, t, (row, col as usize), false);
    }

    /// Does the rest of [`Self::table_op`].
    pub(super) fn change_table(&mut self, op: TableOp) {
        let Some((path, row, col, t)) = self.table_at_caret() else { return };
        if matches!(op, TableOp::DeleteColumn) && self.tracking() {
            // A cell that's merged for now can't be marked deleted as well, so it comes apart first.
            let merged = |&(r, c): &(usize, usize)| {
                let cell = &t.rows[r].cells[c];
                let blocks = self.blocks(self.story);
                (cell.col_span > 1 || cell.row_span > 1) && crate::revisions::merge_at(blocks, &path.0, (r as u32, c as u32)).is_some()
            };
            let first = (0..t.rows.len()).filter_map(|r| t.owner(r, col as usize)).find(merged);
            if let Some((r, c)) = first {
                self.begin_group();
                if self.take_back_merge(&path, (r as u32, c as u32)) {
                    self.set_selection(Selection::caret(Pos::new(Path([&path.0[..], &[row, col, 0]].concat()), 0)));
                    self.table_op(op);
                    return self.end_group();
                }
                self.end_group();
            }
        }
        let Some((path, row, col, t)) = self.table_at_caret() else { return };
        let mut t = t.clone();
        let (row, col) = (row as usize, col as usize);
        let sel_cells = self.selected_cells();
        let keep = matches!(op, TableOp::Fill(_) | TableOp::Borders(_));
        let mut caret = (row, col);
        match op {
            TableOp::DeleteRow if self.tracking() && self.mark_row(&mut t.rows[row], false) => {}
            TableOp::DeleteRow => {
                if t.rows.len() <= 1 {
                    return self.table_op(TableOp::Delete);
                }
                for c in 0..t.rows[row].cells.len() {
                    let cell = &t.rows[row].cells[c];
                    if cell.covered {
                        if let Some((r0, c0)) = t.owner(row, c) {
                            if r0 < row && c0 == c {
                                t.rows[r0].cells[c0].row_span = t.rows[r0].cells[c0].row_span.saturating_sub(1).max(1);
                            }
                        }
                    } else if cell.row_span > 1 && row + 1 < t.rows.len() {
                        // The cell below takes over the span.
                        let mut moved = cell.clone();
                        moved.row_span -= 1;
                        t.rows[row + 1].cells[c] = moved;
                    }
                }
                t.rows.remove(row);
                caret = (row.min(t.rows.len() - 1), col);
            }
            TableOp::InsertColumn { right } => {
                let at = if right { col + t.rows[row].cells[col].col_span.max(1) as usize } else { col };
                let width = t.columns.get(col).copied().unwrap_or(Emu::from_inches(1.0));
                let room = self.table_room(&path, &t);
                t.columns.insert(at.min(t.columns.len()), width);
                // Inside a cell spanning across, the new column is covered in every row the cell
                // spans, and its span grows. Owners are those of the table before the insert.
                let before = t.clone();
                for r in 0..t.rows.len() {
                    let owner = (at > 0 && before.rows[r].cells.get(at).is_some_and(|x| x.covered))
                        .then(|| before.owner(r, at))
                        .flatten()
                        .filter(|&(_, c0)| c0 < at);
                    if let Some((r0, c0)) = owner {
                        if r0 == r {
                            t.rows[r0].cells[c0].col_span += 1;
                        }
                        t.rows[r].cells.insert(at, Cell { covered: true, ..Default::default() });
                    } else {
                        let pos = at.min(t.rows[r].cells.len());
                        let mark = t.rows[r].cells.get(col).and_then(cell_look);
                        t.rows[r].cells.insert(pos, empty_cell(mark));
                    }
                }
                fit_columns(&mut t, room);
                crate::cells::say_widths(&mut t, false);
                if self.tracking() {
                    self.mark_table_at(&before, &mut t, &|_, c| if c == at { None } else { Some(c - usize::from(c > at)) });
                    self.mark_cells(t.rows.iter_mut().filter_map(|r| r.cells.get_mut(at)).filter(|c| !c.covered), "cellIns");
                }
                caret = (row, at);
            }
            TableOp::DeleteColumn if self.tracking() && self.mark_column(&mut t, col) => {}
            TableOp::DeleteColumn => {
                if t.columns.len() <= 1 {
                    return self.table_op(TableOp::Delete);
                }
                let before = t.clone();
                for r in 0..t.rows.len() {
                    if col >= t.rows[r].cells.len() {
                        continue;
                    }
                    let cell = t.rows[r].cells[col].clone();
                    if cell.covered {
                        if let Some((r0, c0)) = t.owner(r, col) {
                            if c0 < col && r0 == r {
                                t.rows[r0].cells[c0].col_span = t.rows[r0].cells[c0].col_span.saturating_sub(1).max(1);
                            }
                        }
                    } else if cell.col_span > 1 && col + 1 < t.rows[r].cells.len() {
                        let mut moved = cell.clone();
                        moved.col_span -= 1;
                        t.rows[r].cells[col + 1] = moved;
                    }
                    t.rows[r].cells.remove(col);
                }
                if col < t.columns.len() {
                    t.columns.remove(col);
                }
                crate::cells::say_widths(&mut t, false);
                if self.tracking() {
                    self.mark_table_at(&before, &mut t, &|_, c| Some(c + usize::from(c >= col)));
                }
                caret = (row, col.min(t.columns.len() - 1));
            }
            TableOp::Fill(color) => {
                for (r, c) in &sel_cells {
                    if let Some(cell) = t.rows.get_mut(*r).and_then(|x| x.cells.get_mut(*c)) {
                        cell.fill = color.as_deref().and_then(said);
                    }
                }
            }
            TableOp::Borders(scope) => {
                let (r0, r1) = (sel_cells.iter().map(|x| x.0).min().unwrap_or(row), sel_cells.iter().map(|x| x.0).max().unwrap_or(row));
                let (c0, c1) = (sel_cells.iter().map(|x| x.1).min().unwrap_or(col), sel_cells.iter().map(|x| x.1).max().unwrap_or(col));
                for (r, c) in &sel_cells {
                    let Some(cell) = t.rows.get_mut(*r).and_then(|x| x.cells.get_mut(*c)) else { continue };
                    let (rs, cs) = (cell.row_span.max(1) as usize, cell.col_span.max(1) as usize);
                    let sides: Vec<(&str, bool)> = match scope {
                        BorderScope::All => vec![("top", true), ("left", true), ("bottom", true), ("right", true)],
                        BorderScope::None => vec![("top", false), ("left", false), ("bottom", false), ("right", false)],
                        BorderScope::Outside => {
                            let mut v = Vec::new();
                            if *r == r0 {
                                v.push(("top", true));
                            }
                            if *r + rs > r1 {
                                v.push(("bottom", true));
                            }
                            if *c == c0 {
                                v.push(("left", true));
                            }
                            if *c + cs > c1 {
                                v.push(("right", true));
                            }
                            v
                        }
                    };
                    set_cell_borders(cell, &sides);
                }
            }
            TableOp::InsertRow { .. } | TableOp::Delete => return self.table_op(op),
        }
        self.put_resized(path, t, caret, keep);
    }

    fn delete_table(&mut self, path: &Path) {
        let blocks = self.blocks(self.story);
        let len = pos::blocks_at(blocks, path.container()).map(|b| b.len()).unwrap_or(0);
        let root = self.blocks_mut(self.story);
        // A story keeps at least one paragraph.
        let replacement = if len == 1 { vec![Block::Paragraph(Paragraph::default())] } else { Vec::new() };
        let s = edit::replace(root, path.container(), path.block(), 1, replacement);
        let root = self.blocks(self.story);
        let caret = pos::first_para_from(root, path.container(), path.block())
            .or_else(|| pos::last_para_upto(root, path.container(), path.block().saturating_sub(1)))
            .map(|p| Pos::new(p, 0))
            .unwrap_or(Pos::start());
        self.record(vec![s], Some(Selection::caret(caret)), None);
    }

    /// [`Self::replace_table`] for one whose columns can have changed: with changes tracked, it notes how they were.
    pub(super) fn put_resized(&mut self, path: Path, mut t: Table, caret: (usize, usize), keep: bool) {
        if self.tracking() {
            let was = pos::blocks_at(self.blocks(self.story), path.container()).and_then(|b| b.get(path.block() as usize));
            if let Some(Block::Table(was)) = was {
                let mut ids = self.change_ids();
                let mut used = false;
                crate::cells::keep_grid(was, &mut t, || {
                    used = true;
                    ids.take()
                });
                if used {
                    self.ids_used(ids);
                }
            }
        }
        self.replace_table(path, t, caret, keep);
    }

    pub(super) fn replace_table(&mut self, path: Path, t: Table, caret: (usize, usize), keep: bool) {
        let caret = t.owner(caret.0, caret.1).unwrap_or(caret);
        let root = self.blocks_mut(self.story);
        let s = edit::replace(root, path.container(), path.block(), 1, vec![Block::Table(t)]);
        let mut c = path.0.clone();
        c.extend([caret.0 as u32, caret.1 as u32]);
        let blocks = self.blocks(self.story);
        let target = pos::first_para_from(blocks, &c, 0).or_else(|| pos::first_para_from(blocks, &path.0, 0)).map(|p| Pos::new(p, 0));
        let next = match target {
            Some(pos) if !keep => Selection::caret(pos),
            _ => self.clamp(self.sel.clone()),
        };
        self.record(vec![s], Some(next), None);
    }

    /// The cells the selection covers in the caret's table: a rectangle between the anchor's
    /// cell and the focus's, or the caret's cell.
    fn selected_cells(&self) -> Vec<(usize, usize)> {
        let Some((table, row, col, t)) = self.table_at_caret() else { return Vec::new() };
        let one = [(row as usize, row as usize), (col as usize, col as usize)];
        let [(r0, r1), (c0, c1)] = self.cells_selected().filter(|s| s.0 == table).map_or(one, |s| s.1);
        let mut out = Vec::new();
        let row_end = r1.min(t.rows.len().saturating_sub(1)) + 1;
        for (r, row) in t.rows.iter().enumerate().take(row_end).skip(r0) {
            let col_end = c1.min(row.cells.len().saturating_sub(1)) + 1;
            for (c, cell) in row.cells.iter().enumerate().take(col_end).skip(c0) {
                if !cell.covered {
                    out.push((r, c));
                }
            }
        }
        out
    }

    // ---- pictures ----

    /// Inserts a picture (its bytes and media type), `width` by `height` pixels, shrunk to fit
    /// the text width.
    pub fn insert_image(&mut self, bytes: impl Into<std::sync::Arc<[u8]>>, content_type: &str, width: f64, height: f64) {
        self.insert_picture(bytes, content_type, width, height, "Picture".into(), None);
    }

    fn insert_picture(
        &mut self,
        bytes: impl Into<std::sync::Arc<[u8]>>,
        content_type: &str,
        width: f64,
        height: f64,
        name: String,
        description: Option<String>,
    ) {
        let max_w = self.sections.first().map(|s| emu_px(s.section.text_width())).unwrap_or(600.0);
        let k = if width > max_w && width > 0.0 { max_w / width } else { 1.0 };
        let media = self.add_media(content_type, bytes);
        let img = Image {
            media,
            width: Emu::from_pixels(width * k),
            height: Emu::from_pixels(height * k),
            name,
            description,
            decorative: false,
            origin: Origin::default(),
        };
        let sel = self.sel.clone();
        let e = self.replace_sel(&sel, |root, at| edit::insert_inline(root, at, Inline::Image(img)));
        self.apply_edit(e, None);
    }

    /// The selected picture and where it is.
    pub fn selected_image(&self) -> Option<(Path, usize, &Image)> {
        let (from, to) = self.sel.ordered();
        if from.path != to.path {
            return None;
        }
        let p = pos::para(self.blocks(self.story), &from.path)?;
        let (i, at) = text::inline_at(p, from.offset)?;
        match &p.content[i] {
            Inline::Image(img) if at == from.offset && at + text::inline_len(&p.content[i]) == to.offset => {
                Some((from.path.clone(), i, img))
            }
            _ => None,
        }
    }

    pub(super) fn change_image(&mut self, f: &dyn Fn(&mut Image)) {
        let Some((path, i, _)) = self.selected_image() else { return };
        let root = self.blocks_mut(self.story);
        if let Some(s) = edit::change_para(root, &path, |p| {
            if let Some(Inline::Image(img)) = p.content.get_mut(i) {
                f(img);
            }
        }) {
            self.record(vec![s], None, None);
        }
    }

    pub fn set_image_size(&mut self, width_emu: i64, height_emu: i64) {
        let (w, h) = (Emu(width_emu.max(9525)), Emu(height_emu.max(9525)));
        if let Some(id) = self.selected_picture().and_then(|_| self.selected_drawing()) {
            return self.change_selected(&id, Change { size: Some((emu_px(w), emu_px(h))), ..Change::default() }, None);
        }
        self.change_image(&move |img| {
            img.width = w;
            img.height = h;
        });
    }

    /// Crops the selected picture: shares of its full size cut from each side, in percent, and
    /// its new size.
    pub fn crop_image(&mut self, crop: [f64; 4], width_emu: i64, height_emu: i64) {
        let (w, h) = (Emu(width_emu.max(9525)), Emu(height_emu.max(9525)));
        self.change_image(&move |img| {
            img.width = w;
            img.height = h;
            let mut r = img.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "r"));
            // A picture put in here has no XML of its own until it's saved: its crop waits in a
            // bare `pic:blipFill`, which the writer carries into the picture it makes.
            if find_mut(&mut r, ns::PIC, "blipFill").is_none() {
                office_core::formats::docx::object_in_mut(&mut r).push(Element::new(ns::PIC, "blipFill"));
            }
            if let Some(fill) = find_mut(&mut r, ns::PIC, "blipFill") {
                office_core::formats::dml::write_src_rect(fill, crop.map(|v| v / 100.0));
                img.origin = Origin::new(r);
            }
        });
    }

    /// Back to the picture's own size in pixels (at 96 per inch), shrunk to fit the text width.
    pub fn reset_image_size(&mut self) {
        let Some(ImageState { media, .. }) = self.state().image else { return };
        // (One beside the text can be a part the model hasn't read.)
        let part = || self.doc.package.as_ref()?.part_arc(&media).ok();
        let Some(bytes) = self.doc.media_bytes(&media).ok().or_else(part) else { return };
        let Some((w, h)) = image_size(&bytes) else { return };
        let max_w = self.sections.first().map(|s| emu_px(s.section.text_width())).unwrap_or(600.0);
        let k = if w as f64 > max_w { max_w / w as f64 } else { 1.0 };
        self.set_image_size(Emu::from_pixels(w as f64 * k).0, Emu::from_pixels(h as f64 * k).0);
    }

    /// Puts `bytes` in place of the picture `media` wherever the document shows it, as one change
    /// that undo takes back whole. `reshape`, the new height over width when the picture's shape
    /// changed (cropped or turned in the image editor): each copy keeps its width, takes that
    /// height and loses its crop, which was made on the old shape. Returns the new picture's
    /// media id, or `None` if no picture shows `media`.
    pub fn replace_media(
        &mut self,
        media: &str,
        bytes: impl Into<std::sync::Arc<[u8]>>,
        content_type: &str,
        reshape: Option<f64>,
    ) -> Option<String> {
        let mut stories = vec![StoryId::Body];
        if let Some(w) = word(&self.doc) {
            stories.extend((0..w.headers.len()).map(StoryId::Story));
            stories.extend((0..w.notes.len()).map(StoryId::Note));
        }
        let copies = super::on_demand::copies_in_text(self, media);
        let found: Vec<(StoryId, Vec<(Path, usize)>)> = stories
            .into_iter()
            .map(|story| (story, find_all_images(self.blocks(story), &|img| img.media == media || copies.contains(&img.media))))
            .filter(|(_, found)| !found.is_empty())
            .collect();
        let beside = super::on_demand::pictures_beside(self, media);
        if found.is_empty() && beside.is_empty() {
            return None;
        }
        let reshaped = reshape.filter(|r| r.is_finite() && *r > 0.0);
        let mut id = self.add_media(content_type, bytes);
        let grouped = found.len() + beside.len() > 1;
        let in_text = !found.is_empty();
        if grouped {
            self.begin_group();
        }
        let prev_story = self.story;
        for (story, images) in found {
            let mut splices = Vec::new();
            for (path, i) in images {
                let root = self.blocks_mut(story);
                if let Some(s) = edit::change_para(root, &path, |p| {
                    let Some(Inline::Image(img)) = p.content.get_mut(i) else { return };
                    img.media = id.clone();
                    let Some(ratio) = reshaped else { return };
                    img.height = Emu(((img.width.0 as f64) * ratio).round().max(9525.0) as i64);
                    if super::image_crop(img).is_some() {
                        let mut r = img.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "r"));
                        if let Some(fill) = find_mut(&mut r, ns::PIC, "blipFill") {
                            office_core::formats::dml::write_src_rect(fill, [0.0; 4]);
                            img.origin = Origin::new(r);
                        }
                    }
                }) {
                    splices.push(s);
                }
            }
            self.story = story;
            self.record(splices, None, None);
        }
        self.story = prev_story;
        if let Some(part) = super::on_demand::swap_beside(self, &beside, media, &id, reshaped).filter(|_| !in_text) {
            id = part;
        }
        if grouped {
            self.end_group();
        }
        Some(id)
    }

    // ---- linked Excel ranges & charts ----

    /// Inserts a Word table populated from a linked Excel range, tagged in `w:tblPr/w:tblDescription`.
    pub fn insert_linked_table(&mut self, tag: &str, rows: &[Vec<LinkedCell>]) {
        if rows.is_empty() {
            return;
        }
        let width = self
            .sections
            .iter()
            .find(|s| self.sel.focus.path.0[0] >= s.first && self.sel.focus.path.0[0] <= s.last)
            .map(|s| s.section.text_width())
            .unwrap_or(Emu::from_inches(6.27));
        let table = build_linked_table(tag, rows, width);
        let mut e = self.insert_blocks(vec![Block::Table(table), Block::Paragraph(Paragraph::default())]);
        for Splice { container, index, inserted, .. } in e.splices.iter().rev() {
            if let Some(off) = inserted.iter().position(|b| matches!(b, Block::Table(_))) {
                let mut c = container.clone();
                c.push(index + off as u32 + 1);
                e.selection = Some(Selection::caret(Pos::new(Path(c), 0)));
                break;
            }
        }
        self.apply_edit(e, None);
    }

    /// Updates every Word table carrying `tag` in place; returns whether any was found.
    pub fn update_linked_table(&mut self, tag: &str, rows: &[Vec<LinkedCell>]) -> bool {
        if rows.is_empty() {
            return false;
        }
        let matches = find_all_linked_tables(self.blocks(StoryId::Body), tag);
        if matches.is_empty() {
            return false;
        }
        let mut splices = Vec::with_capacity(matches.len());
        let mut sel_after = None;
        for (path, width) in matches {
            let mut table = build_linked_table(tag, rows, width);
            let root = self.blocks_mut(StoryId::Body);
            if let Some(Block::Table(was)) = pos::blocks_at(root, path.container()).and_then(|b| b.get(path.block() as usize)) {
                keep_place(&mut table, was);
            }
            splices.push(edit::replace(root, path.container(), path.block(), 1, vec![Block::Table(table)]));
            if self.sel.focus.path.0.starts_with(&path.0) {
                let mut c = path.0.clone();
                c.extend([0, 0, 0]);
                sel_after = Some(Selection::caret(Pos::new(Path(c), 0)));
            }
        }
        let prev_story = self.story;
        self.story = StoryId::Body;
        self.record(splices, sel_after, None);
        self.story = prev_story;
        true
    }

    /// Inserts a picture tagged with `tag` in its `description` (for linked Excel charts).
    pub fn insert_linked_image(
        &mut self,
        tag: &str,
        bytes: impl Into<std::sync::Arc<[u8]>>,
        content_type: &str,
        width: f64,
        height: f64,
        name: &str,
    ) {
        let name: String = if name.is_empty() { "Linked Chart".into() } else { name.into() };
        self.insert_picture(bytes, content_type, width, height, name, Some(tag.into()));
    }

    /// Replaces the image bytes of every picture carrying `tag` in place, keeping its display size. For one that text goes
    /// around, it needs the code that loads on demand, and does nothing until that's here.
    pub fn update_linked_image(&mut self, tag: &str, bytes: impl Into<std::sync::Arc<[u8]>>, content_type: &str) -> bool {
        let matches = find_all_linked_images(self.blocks(StoryId::Body), tag);
        let beside = self.linked_beside(tag);
        if matches.is_empty() && beside.is_empty() || !beside.is_empty() && !super::on_demand::is_here() {
            return false;
        }
        let media = self.add_media(content_type, bytes);
        let mut splices = Vec::new();
        for (path, inline_index) in matches {
            let root = self.blocks_mut(StoryId::Body);
            if let Some(s) = edit::change_para(root, &path, |p| {
                if let Some(Inline::Image(img)) = p.content.get_mut(inline_index) {
                    img.media = media.clone();
                }
            }) {
                splices.push(s);
            }
        }
        let mut done = !splices.is_empty();
        self.begin_group();
        if done {
            let prev_story = self.story;
            self.story = StoryId::Body;
            self.record(splices, None, None);
            self.story = prev_story;
        }
        done |= !beside.is_empty() && super::on_demand::swap_beside(self, &beside, tag, &media, None).is_some();
        self.end_group();
        done
    }

    /// Removes `tag` from every table or image carrying it so the objects stay in the document as normal content.
    pub fn clear_link_tag(&mut self, tag: &str) -> bool {
        let mut splices = Vec::new();
        for (path, _) in find_all_linked_tables(self.blocks(StoryId::Body), tag) {
            let Some(Block::Table(mut table)) =
                pos::blocks_at(self.blocks(StoryId::Body), path.container()).and_then(|b| b.get(path.block() as usize)).cloned()
            else {
                continue;
            };
            strip_link_tag_in_table(&mut table, tag);
            let root = self.blocks_mut(StoryId::Body);
            splices.push(edit::replace(root, path.container(), path.block(), 1, vec![Block::Table(table)]));
        }
        for (path, inline_index) in find_all_linked_images(self.blocks(StoryId::Body), tag) {
            let root = self.blocks_mut(StoryId::Body);
            if let Some(s) = edit::change_para(root, &path, |p| {
                if let Some(Inline::Image(img)) = p.content.get_mut(inline_index) {
                    img.description = None;
                }
            }) {
                splices.push(s);
            }
        }
        for (_, id) in self.linked_beside(tag) {
            splices.extend(self.describe_drawing(StoryId::Body, &id, None, false));
        }
        if splices.is_empty() {
            return false;
        }
        let prev_story = self.story;
        self.story = StoryId::Body;
        self.record(splices, None, None);
        self.story = prev_story;
        true
    }

    /// Every `writan:excel-link:*` tag currently present in the body (tables and images).
    pub fn linked_tags(&self) -> Vec<String> {
        let mut out = Vec::new();
        collect_linked_tags(self.blocks(StoryId::Body), &mut out);
        out
    }

    // ---- inline LaTeX math (real Office Math / OMML) ----

    /// Where the selected equation is. Edits go by this: it doesn't need the code that reads one,
    /// which may not have loaded (`on_demand`).
    pub(super) fn selected_math(&self) -> Option<(Path, usize)> {
        let (from, to) = self.sel.ordered();
        if from.path != to.path {
            return None;
        }
        let p = pos::para(self.blocks(self.story), &from.path)?;
        let (i, at) = text::inline_at(p, from.offset)?;
        let whole = at == from.offset && to.offset == from.offset + text::inline_len(p.content.get(i)?);
        matches!(&p.content[i], Inline::Raw { xml } if whole
            && (super::resolve::inline_latex_math_tag(xml).is_some() || super::math::equation(xml).is_some()))
        .then_some((from.path, i))
    }

    /// The selected equation and its LaTeX tag: Writan's own when it still matches the equation,
    /// otherwise one made from the equation's Office Math, so the LaTeX editor opens any equation
    /// (Word's included) and saving it replaces the equation with the edited one.
    pub fn selected_math_raw(&self) -> Option<(Path, usize, String)> {
        let (path, i) = self.selected_math()?;
        match pos::para(self.blocks(self.story), &path)?.content.get(i)? {
            Inline::Raw { xml } => {
                if let Some(tag) = super::resolve::inline_latex_math_tag(xml) {
                    return Some((path, i, tag.to_string()));
                }
                let eq = super::math::equation(xml)?;
                let (latex, display) = super::on_demand::equation_tex(eq)?;
                let size = eq
                    .descendant(ns::W, "sz")
                    .and_then(|s| s.attr_ns(ns::W, "val"))
                    .and_then(|v| v.parse::<f64>().ok())
                    .map(|hp| hp / 2.0)
                    .unwrap_or(11.0);
                let spec = serde_json::json!({
                    "v": 1,
                    "latex": latex,
                    "display": display,
                    "fontSizePt": size,
                    "color": super::math::color(xml),
                });
                Some((path, i, format!("{LATEX_MATH_PREFIX}{spec}")))
            }
            _ => None,
        }
    }

    /// Inserts an inline Office Math (`m:oMath` / `m:oMathPara`) equation wrapped in a `<w:sdt>`
    /// content control carrying `tag` in `<w:sdtPr><w:tag w:val="..."/>` so it opens as a native
    /// editable equation in Microsoft Word while preserving the LaTeX source for Writan.
    pub fn insert_math(&mut self, tag: &str, omml_xml: &str) -> bool {
        let Some(sdt) = build_math_sdt(tag, omml_xml) else {
            return false;
        };
        let sel = self.sel.clone();
        let e = self.replace_sel(&sel, |root, at| edit::insert_inline(root, at, Inline::Raw { xml: sdt.clone() }));
        self.apply_edit(e, None);
        true
    }

    /// Replaces the currently selected LaTeX equation (OMML `<w:sdt>` or legacy tagged image) in place.
    pub fn update_selected_math(&mut self, tag: &str, omml_xml: &str) -> bool {
        let target = self.selected_math().or_else(|| {
            self.selected_image()
                .filter(|(_, _, img)| img.description.as_deref().is_some_and(|t| t.starts_with(LATEX_MATH_PREFIX)))
                .map(|(path, i, _)| (path, i))
        });
        let Some((path, i)) = target else {
            return false;
        };
        let Some(sdt) = build_math_sdt(tag, omml_xml) else {
            return false;
        };
        let root = self.blocks_mut(self.story);
        let Some(s) = edit::change_para(root, &path, |p| {
            if let Some(slot) = p.content.get_mut(i) {
                *slot = Inline::Raw { xml: sdt.clone() };
            }
        }) else {
            return false;
        };
        self.record(vec![s], None, None);
        true
    }

    // ---- page setup ----

    /// The page setup of the caret's section.
    pub fn page_setup(&self) -> crate::sections::Section {
        self.sections.get(self.section_shown()).map(|s| s.section.clone()).unwrap_or_default()
    }

    /// Which of the sections as they were last laid out that is.
    pub(super) fn section_shown(&self) -> usize {
        if !matches!(self.host_story(), StoryId::Body) {
            return self.pages.get(self.story_page).map_or(0, |p| p.section);
        }
        let at = self.open.as_ref().map_or(&self.sel.focus.path, |o| &o.place.id.path).0[0];
        self.sections.iter().position(|s| at >= s.first && at <= s.last).unwrap_or(0)
    }

    // ---- headers and footers ----

    /// Starts editing the header or footer on `page`, making one if the page has none.
    pub fn edit_header_footer(&mut self, page: usize, kind: StoryKind) -> bool {
        let Some(p) = self.pages.get(page).cloned() else { return false };
        let existing = if kind == StoryKind::Header { p.header } else { p.footer };
        // (A page left blank before a section that starts on an odd one doesn't show the one it has.)
        let story = match existing.or_else(|| self.header_of(p.section, kind, self.page_kind(page))) {
            Some(i) => i,
            None if self.refused_here() => return false,
            None => {
                let mark = self.document_look();
                let Some(i) = self.new_story(kind, mark) else { return false };
                if self.give_header(p.section, self.page_kind(page), i).is_none() {
                    return false;
                }
                i
            }
        };
        self.story = StoryId::Story(story);
        self.story_page = page;
        let start = pos::story_start(self.blocks(self.story)).unwrap_or(Pos::start());
        self.sel = Selection::caret(start);
        self.history.seal();
        self.stale = true;
        true
    }

    pub fn exit_header_footer(&mut self) {
        self.leave_box(false);
        if self.story == StoryId::Body {
            return;
        }
        // From a note, back to where the text references it.
        let from_note = if let StoryId::Note(i) = self.story { self.after_note_ref(i) } else { None };
        self.story = StoryId::Body;
        let at = from_note.or_else(|| pos::story_start(self.blocks(StoryId::Body))).unwrap_or(Pos::start());
        self.sel = Selection::caret(at);
        self.history.seal();
        self.stale = true;
    }

    /// Which kind of story is being edited, if not the body.
    pub fn editing_header_footer(&self) -> Option<StoryKind> {
        match self.host_story() {
            StoryId::Story(i) => word(&self.doc).and_then(|w| w.headers.get(i)).map(|s| s.kind),
            _ => None,
        }
    }

    /// Starts editing the footnote or endnote at a point on a page, with the caret there.
    pub fn edit_note(&mut self, host: &mut dyn Measurer, page: usize, x: f64, y: f64) -> bool {
        self.layout(host);
        let Some(note) = self.note_at(page, x, y) else { return false };
        self.story = StoryId::Note(note);
        self.story_page = page;
        let at = self.hit(host, page, x, y).or_else(|| pos::story_start(self.blocks(self.story))).unwrap_or(Pos::start());
        self.sel = Selection::caret(at);
        self.caret_near = None;
        self.pending = None;
        self.history.seal();
        self.stale = true;
        true
    }

    /// The footnote or endnote being edited, by its index in the layer's notes.
    pub fn editing_note(&self) -> Option<usize> {
        match self.story {
            StoryId::Note(i) => Some(i),
            _ => None,
        }
    }

    /// Empties the header or footer being edited and goes back to the body.
    pub fn remove_header_footer(&mut self) {
        let StoryId::Story(_) = self.story else { return };
        if self.tracking() {
            self.select_all();
            self.backspace(false);
            self.exit_header_footer();
            return;
        }
        let blocks = self.blocks(self.story).len();
        let root = self.blocks_mut(self.story);
        let s = edit::replace(root, &[], 0, blocks, vec![Block::Paragraph(Paragraph::default())]);
        self.record(vec![s], Some(Selection::caret(Pos::start())), None);
        self.exit_header_footer();
    }

    /// What the header or footer on `page` says, a paragraph a line, with `{page}` and `{pages}`
    /// for page number fields. `None` if the page has none.
    pub fn header_footer_text(&self, page: usize, kind: StoryKind) -> Option<String> {
        fn read(blocks: &[Block], out: &mut Vec<String>) {
            for b in blocks {
                match b {
                    Block::Paragraph(p) => out.push(super::resolve::text_with_page_fields(p)),
                    Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).for_each(|c| read(&c.blocks, out)),
                    _ => {}
                }
            }
        }
        let p = self.pages.get(page)?;
        let story = if kind == StoryKind::Header { p.header } else { p.footer }?;
        let mut out = Vec::new();
        read(self.blocks(StoryId::Story(story)), &mut out);
        Some(out.join("\n"))
    }

    /// Inserts a page number field: `PAGE`, `NUMPAGES`, or `PAGE_X_OF_Y` for "1 of 3".
    pub fn insert_page_field(&mut self, field: &str) {
        let simple = |instr: &str| Inline::Raw {
            xml: Element::new(ns::W, "fldSimple")
                .with_attr(ns::W, "instr", format!(" {instr} "))
                .with_child(Element::new(ns::W, "r").with_child(Element::new(ns::W, "t").with_text("1"))),
        };
        self.begin_group();
        let sel = self.sel.clone();
        let e = self.replace_sel(&sel, |root, at| edit::insert_inline(root, at, simple(if field == "NUMPAGES" { field } else { "PAGE" })));
        self.apply_edit(e, None);
        if field == "PAGE_X_OF_Y" {
            self.insert_text(" of ");
            let sel = self.sel.clone();
            let e = self.replace_sel(&sel, |root, at| edit::insert_inline(root, at, simple("NUMPAGES")));
            self.apply_edit(e, None);
        }
        self.end_group();
    }

    /// Makes a header or footer that no section has yet. `mark` is the formatting its text starts with.
    pub(super) fn new_story(&mut self, kind: StoryKind, mark: Option<Box<RunProps>>) -> Option<usize> {
        let name = if kind == StoryKind::Footer { "footer" } else { "header" };
        // (Two copies making one at once don't make the same one.)
        let from = self.first_id().unwrap_or(1);
        let pkg = self.doc.package.as_ref()?;
        let part = (from..).map(|n| format!("word/{name}{n}.xml")).find(|p| !pkg.has(p))?;
        self.shared_extra(serde_json::json!({ "story": part, "kind": name, "mark": mark }));
        self.add_story(kind, mark, &part)
    }

    /// Makes the part for it, unless it's there.
    pub(crate) fn add_story(&mut self, kind: StoryKind, mark: Option<Box<RunProps>>, part: &str) -> Option<usize> {
        let (local, rel_kind, ty) = match kind {
            StoryKind::Header => {
                ("hdr", crate::stories::HEADER, "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml")
            }
            StoryKind::Footer => {
                ("ftr", crate::stories::FOOTER, "application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml")
            }
        };
        let pkg = self.doc.package.as_mut().filter(|p| !p.has(part))?;
        let main = pkg.main_part().ok()?;
        let mut root = Element::new(ns::W, local).with_child(Element::new(ns::W, "p"));
        root.declare(Some("w"), ns::W);
        root.declare(Some("r"), ns::R);
        pkg.put_xml(part, &office_core::xml::XmlDoc::new(root), ty);
        let name = part.rsplit('/').next()?.split('.').next()?;
        let r = office_core::opc::rels::Relationship {
            id: format!("rId_{name}"),
            rel_type: format!("{}/{rel_kind}", ns::R),
            target: office_core::opc::names::relative(&main, part),
            external: false,
        };
        self.relate(&main, r);
        let part = part.to_string();
        let w = word_mut(&mut self.doc);
        // The part was just written without the formatting, so saving writes it again with it.
        w.read.0.push(crate::Story { kind, part: part.clone(), blocks: vec![Block::Paragraph(Paragraph::default())] });
        w.headers.push(crate::Story { kind, part, blocks: vec![Block::Paragraph(Paragraph { mark, ..Default::default() })] });
        let story = w.headers.len() - 1;
        self.assign_story_ids(StoryId::Story(story), true);
        self.revisions_changed();
        self.story_cache.clear();
        self.dirty = super::Dirty::Full;
        self.stale = true;
        Some(story)
    }
}

/// A table change at the caret.
#[derive(Clone, Debug, PartialEq)]
pub enum TableOp {
    InsertRow {
        below: bool,
    },
    DeleteRow,
    InsertColumn {
        right: bool,
    },
    DeleteColumn,
    /// A cell fill (`RRGGBB`), or none.
    Fill(Option<String>),
    Borders(BorderScope),
    Delete,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BorderScope {
    All,
    Outside,
    None,
}

/// An alignment by its name, as on the page. A right-to-left paragraph's right is where it starts.
pub(super) fn align_from(name: &str, rtl: bool) -> office_core::model::Align {
    use office_core::model::Align;
    match (name, rtl) {
        ("center", _) => Align::Center,
        ("justify", _) => Align::Justify,
        ("right", false) | ("left", true) => Align::Right,
        _ => Align::Left,
    }
}

/// Word's Hyperlink style: blue and underlined.
pub(super) fn as_link(r: &mut RunProps) {
    r.color = Rgb::parse("0563C1").map(Color::rgb);
    r.underline = Some("single".into());
}

/// The font and size of `r`, and nothing else.
pub(super) fn only_look(r: &RunProps) -> RunProps {
    RunProps {
        font: r.font.clone(),
        font_complex: r.font_complex.clone(),
        size: r.size,
        size_complex: r.size_complex,
        ..Default::default()
    }
}

/// The font and size set on the text a table cell starts with, for a new cell beside it.
pub(super) fn cell_look(cell: &Cell) -> Option<Box<RunProps>> {
    let Some(Block::Paragraph(p)) = cell.blocks.first() else { return None };
    let look = only_look(&text::props_at(p, 0));
    (!look.is_empty()).then(|| Box::new(look))
}

/// Narrows a table's columns alike to fit in `room`.
fn fit_columns(t: &mut Table, room: Emu) {
    let total: i64 = t.columns.iter().map(|c| c.0).sum();
    if total > room.0 {
        t.columns.iter_mut().for_each(|c| c.0 = (c.0 as f64 * room.0 as f64 / total as f64) as i64);
    }
}

fn empty_cell(mark: Option<Box<RunProps>>) -> Cell {
    Cell { blocks: vec![Block::Paragraph(Paragraph { mark, ..Default::default() })], ..Default::default() }
}

/// The character before or after a position, across paragraphs.
fn step_char(blocks: &[Block], at: &Pos, forward: bool) -> Pos {
    let Some(p) = pos::para(blocks, &at.path) else { return at.clone() };
    let flat = text::flat(p);
    if forward {
        if (at.offset as usize) < flat.text.len() {
            return Pos::new(at.path.clone(), para::next_boundary(&flat.text, at.offset));
        }
        pos::next_para(blocks, &at.path).map(|n| Pos::new(n, 0)).unwrap_or_else(|| at.clone())
    } else {
        if at.offset > 0 {
            return Pos::new(at.path.clone(), para::prev_boundary(&flat.text, at.offset));
        }
        pos::prev_para(blocks, &at.path)
            .map(|n| {
                let len = pos::para(blocks, &n).map(text::len).unwrap_or(0);
                Pos::new(n, len)
            })
            .unwrap_or_else(|| at.clone())
    }
}

pub(super) fn find_mut<'a>(el: &'a mut Element, ns_: &str, local: &str) -> Option<&'a mut Element> {
    if el.is(ns_, local) {
        return Some(el);
    }
    for c in el.elements_mut() {
        if let Some(f) = find_mut(c, ns_, local) {
            return Some(f);
        }
    }
    None
}

/// The children of `w:tcPr`, in schema order.
pub(super) const TC_PR: &[&[&str]] = &[
    &["cnfStyle"],
    &["tcW"],
    &["gridSpan"],
    &["hMerge"],
    &["vMerge"],
    &["tcBorders"],
    &["shd"],
    &["noWrap"],
    &["tcMar"],
    &["textDirection"],
    &["tcFitText"],
    &["vAlign"],
    &["hideMark"],
];

fn set_cell_borders(cell: &mut Cell, sides: &[(&str, bool)]) {
    let mut tc = cell.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "tc"));
    if tc.child(ns::W, "tcPr").is_none() {
        tc.children.insert(0, office_core::xml::Node::Element(Element::new(ns::W, "tcPr")));
    }
    let pr = tc.child_mut(ns::W, "tcPr").expect("tcPr was just made");
    if pr.child(ns::W, "tcBorders").is_none() {
        pr.place(Element::new(ns::W, "tcBorders"), TC_PR);
    }
    let borders = pr.child_mut(ns::W, "tcBorders").expect("tcBorders was just made");
    for (side, on) in sides {
        borders.remove_children(ns::W, side);
        let el = if *on {
            Element::new(ns::W, side)
                .with_attr(ns::W, "val", "single")
                .with_attr(ns::W, "sz", "4")
                .with_attr(ns::W, "space", "0")
                .with_attr(ns::W, "color", "000000")
        } else {
            Element::new(ns::W, side).with_attr(ns::W, "val", "nil")
        };
        borders
            .place(el, &[&["top"], &["start", "left"], &["bottom"], &["end", "right"], &["insideH"], &["insideV"], &["tl2br"], &["tr2bl"]]);
    }
    cell.origin = Origin::new(tc);
}

/// A PNG's, JPEG's or GIF's size in pixels, from its header.
pub fn image_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() > 24 && &b[..8] == b"\x89PNG\r\n\x1a\n" {
        return Some((u32::from_be_bytes(b[16..20].try_into().ok()?), u32::from_be_bytes(b[20..24].try_into().ok()?)));
    }
    if b.len() > 10 && &b[..3] == b"GIF" {
        return Some((u16::from_le_bytes([b[6], b[7]]) as u32, u16::from_le_bytes([b[8], b[9]]) as u32));
    }
    if b.len() > 4 && b[0] == 0xFF && b[1] == 0xD8 {
        let mut i = 2;
        while i + 9 < b.len() {
            if b[i] != 0xFF {
                i += 1;
                continue;
            }
            let marker = b[i + 1];
            let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
            if (0xC0..=0xCF).contains(&marker) && marker != 0xC4 && marker != 0xC8 && marker != 0xCC {
                let h = u16::from_be_bytes([b[i + 5], b[i + 6]]) as u32;
                let w = u16::from_be_bytes([b[i + 7], b[i + 8]]) as u32;
                return Some((w, h));
            }
            i += 2 + len;
        }
    }
    None
}

/// Prefix stored in `w:tblDescription` (tables) or `docPr/@descr` (images) for linked Excel objects.
pub const EXCEL_LINK_PREFIX: &str = "writan:excel-link:";

/// Prefix stored in `docPr/@descr` (images) for editable inline LaTeX math equations.
pub const LATEX_MATH_PREFIX: &str = "writan:latex:";

pub use office_engine::text::LinkedCell;

pub(crate) fn table_link_tag(table: &Table) -> Option<String> {
    table
        .origin
        .get()
        .and_then(|o| o.path(ns::W, &["tblPr", "tblDescription"]))
        .and_then(|e| e.attr_ns(ns::W, "val").or_else(|| e.attr("val")))
        .map(str::to_string)
}

/// Sets a table's description, or removes it for `None`.
pub(super) fn describe_table(table: &mut Table, description: Option<&str>) {
    let mut tbl = table.origin.get().filter(|o| o.is(ns::W, "tbl")).cloned().unwrap_or_else(office_core::formats::docx::plain_table);
    if tbl.child(ns::W, "tblPr").is_none() {
        tbl.children.insert(0, office_core::xml::Node::Element(Element::new(ns::W, "tblPr")));
    }
    let pr = tbl.child_or_insert(ns::W, "tblPr");
    match description {
        Some(d) => pr.place(Element::new(ns::W, "tblDescription").with_attr(ns::W, "val", d), &[&["tblDescription"], &["tblPrChange"]]),
        None => pr.clear(ns::W, &["tblDescription"]),
    }
    table.origin = Origin::new(tbl);
}

fn build_linked_table(tag: &str, rows: &[Vec<LinkedCell>], width: Emu) -> Table {
    let row_count = rows.len().clamp(1, 200);
    let col_count = rows.iter().map(Vec::len).max().unwrap_or(1).clamp(1, 63);
    let col = Emu(width.0 / col_count as i64);
    let border = |side: &str| {
        Element::new(ns::W, side).with_attr(ns::W, "val", "single").with_attr(ns::W, "sz", "4").with_attr(ns::W, "space", "0").with_attr(
            ns::W,
            "color",
            "D9D9D9",
        )
    };
    let mut borders = Element::new(ns::W, "tblBorders");
    for side in ["top", "left", "bottom", "right", "insideH", "insideV"] {
        borders.push(border(side));
    }
    let tbl_pr = Element::new(ns::W, "tblPr")
        .with_child(Element::new(ns::W, "tblW").with_attr(ns::W, "w", "0").with_attr(ns::W, "type", "auto"))
        .with_child(borders)
        .with_child(Element::new(ns::W, "tblLook").with_attr(ns::W, "val", "04A0"))
        .with_child(Element::new(ns::W, "tblDescription").with_attr(ns::W, "val", tag));
    let built_rows = rows
        .iter()
        .take(row_count)
        .enumerate()
        .map(|(ri, r)| Row {
            header: ri == 0 && row_count > 1,
            cells: (0..col_count).map(|ci| office_engine::text::linked_cell_to_cell(r.get(ci))).collect(),
            ..Default::default()
        })
        .collect();
    Table {
        columns: vec![col; col_count],
        rows: built_rows,
        style: None,
        origin: Origin::new(Element::new(ns::W, "tbl").with_child(tbl_pr)),
    }
}

/// Puts a table where another floats, if that one does: text goes on around it.
fn keep_place(table: &mut Table, was: &Table) {
    let place = was.origin.get().and_then(|o| o.child(ns::W, "tblPr"));
    let place = place
        .into_iter()
        .flat_map(Element::elements)
        .filter(|e| e.in_ns(ns::W) && matches!(e.local.as_str(), "tblpPr" | "tblOverlap" | "tblW"))
        .cloned();
    let place: Vec<_> = place.map(office_core::xml::Node::Element).collect();
    let Some(mut tbl) = table.origin.get().cloned().filter(|_| !place.is_empty()) else { return };
    let props = tbl.child_or_insert(ns::W, "tblPr");
    props.clear(ns::W, &["tblW"]);
    // (They come first, as Word wants them: a linked table has no style.)
    props.children.splice(0..0, place);
    table.origin = Origin::new(tbl);
}

fn strip_link_tag_in_table(table: &mut Table, tag: &str) {
    if table_link_tag(table).as_deref() == Some(tag) {
        describe_table(table, None);
    }
    for row in &mut table.rows {
        for cell in &mut row.cells {
            for b in &mut cell.blocks {
                match b {
                    Block::Table(nested) => strip_link_tag_in_table(nested, tag),
                    Block::Paragraph(p) => {
                        for inline in &mut p.content {
                            if let Inline::Image(img) = inline {
                                if img.description.as_deref() == Some(tag) {
                                    img.description = None;
                                }
                            }
                        }
                    }
                    Block::Raw { .. } => {}
                }
            }
        }
    }
}

fn find_all_linked_tables(blocks: &[Block], tag: &str) -> Vec<(Path, Emu)> {
    fn walk(blocks: &[Block], prefix: &mut Vec<u32>, tag: &str, out: &mut Vec<(Path, Emu)>) {
        for (i, b) in blocks.iter().enumerate() {
            if let Block::Table(t) = b {
                if table_link_tag(t).as_deref() == Some(tag) {
                    let mut p = prefix.clone();
                    p.push(i as u32);
                    let total: i64 = t.columns.iter().map(|c| c.0).sum();
                    let width = if total > 0 { Emu(total) } else { Emu::from_inches(6.27) };
                    out.push((Path(p), width));
                    continue;
                }
                for (ri, row) in t.rows.iter().enumerate() {
                    for (ci, cell) in row.cells.iter().enumerate() {
                        prefix.extend([i as u32, ri as u32, ci as u32]);
                        walk(&cell.blocks, prefix, tag, out);
                        prefix.truncate(prefix.len() - 3);
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(blocks, &mut Vec::new(), tag, &mut out);
    out
}

fn find_all_linked_images(blocks: &[Block], tag: &str) -> Vec<(Path, usize)> {
    find_all_images(blocks, &|img| img.description.as_deref() == Some(tag))
}

/// Every picture in the text, its paragraph's path and place in it, that `matches` picks.
fn find_all_images(blocks: &[Block], matches: &dyn Fn(&Image) -> bool) -> Vec<(Path, usize)> {
    find_inlines(blocks, &|inline| matches!(inline, Inline::Image(img) if matches(img)))
}

pub(super) fn find_inlines(blocks: &[Block], matches: &dyn Fn(&Inline) -> bool) -> Vec<(Path, usize)> {
    fn walk(blocks: &[Block], prefix: &mut Vec<u32>, matches: &dyn Fn(&Inline) -> bool, out: &mut Vec<(Path, usize)>) {
        for (i, b) in blocks.iter().enumerate() {
            match b {
                Block::Paragraph(p) => {
                    for (ii, inline) in p.content.iter().enumerate() {
                        if matches(inline) {
                            let mut path = prefix.clone();
                            path.push(i as u32);
                            out.push((Path(path), ii));
                        }
                    }
                }
                Block::Table(t) => {
                    for (ri, row) in t.rows.iter().enumerate() {
                        for (ci, cell) in row.cells.iter().enumerate() {
                            prefix.extend([i as u32, ri as u32, ci as u32]);
                            walk(&cell.blocks, prefix, matches, out);
                            prefix.truncate(prefix.len() - 3);
                        }
                    }
                }
                Block::Raw { .. } => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(blocks, &mut Vec::new(), matches, &mut out);
    out
}

fn collect_linked_tags(blocks: &[Block], out: &mut Vec<String>) {
    for b in blocks {
        match b {
            Block::Paragraph(p) => {
                for inline in &p.content {
                    match inline {
                        Inline::Image(img) => {
                            out.extend(img.description.as_deref().filter(|t| t.starts_with(EXCEL_LINK_PREFIX)).map(str::to_string))
                        }
                        Inline::Raw { xml } => out.extend(super::drawing_edit::linked_in(xml).into_iter().map(|(_, tag)| tag)),
                        _ => {}
                    }
                }
            }
            Block::Table(t) => {
                if let Some(tag) = table_link_tag(t).filter(|t| t.starts_with(EXCEL_LINK_PREFIX)) {
                    out.push(tag);
                }
                for row in &t.rows {
                    for cell in &row.cells {
                        collect_linked_tags(&cell.blocks, out);
                    }
                }
            }
            Block::Raw { .. } => {}
        }
    }
}

/// Builds a `<w:sdt>` inline content control wrapping parsed Office Math (`<m:oMath>` or `<m:oMathPara>`),
/// storing the Writan LaTeX tag in `<w:sdtPr><w:tag w:val="..."/>`.
fn build_math_sdt(tag: &str, omml_xml: &str) -> Option<Element> {
    let omml = office_core::xml::parse_element(omml_xml).ok()?;
    if !super::math::is_math(&omml) {
        return None;
    }
    let tag_el = Element::new(ns::W, "tag").with_attr(ns::W, "val", tag);
    let sdt_pr = Element::new(ns::W, "sdtPr").with_child(tag_el);
    let sdt_content = Element::new(ns::W, "sdtContent").with_child(omml);
    Some(Element::new(ns::W, "sdt").with_child(sdt_pr).with_child(sdt_content))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(blocks: Vec<Block>) -> WordView {
        let mut v = WordView::blank(false);
        *v.blocks_mut(StoryId::Body) = blocks;
        v.assign_para_ids();
        v
    }

    fn paragraph(text: &str) -> Block {
        Block::Paragraph(Paragraph::text(text))
    }

    fn table() -> Block {
        let mut first = Cell::text("one");
        first.col_span = 2;
        Block::Table(Table {
            rows: vec![
                Row { cells: vec![first, Cell { covered: true, ..Default::default() }, Cell::text("three")], ..Default::default() },
                Row { cells: vec![Cell::text("four"), Cell::text("five"), Cell::text("six")], ..Default::default() },
            ],
            ..Default::default()
        })
    }

    #[test]
    fn tab_skips_covered_cells_in_both_directions_and_extends_the_table() {
        let mut v = view(vec![paragraph("before"), table(), paragraph("after")]);
        let cell = |r, c| Path(vec![1, r, c, 0]);
        v.set_selection(Selection::caret(Pos::new(cell(0, 0), 1)));
        v.tab(true);
        assert_eq!(v.selection().focus, Pos::new(cell(0, 0), 1));
        for (back, r, c, len) in [(false, 0, 2, 5), (false, 1, 0, 4), (false, 1, 1, 4), (true, 1, 0, 4), (true, 0, 2, 5), (true, 0, 0, 3)] {
            v.tab(back);
            assert_eq!(v.selection(), &Selection { anchor: Pos::new(cell(r, c), 0), focus: Pos::new(cell(r, c), len) });
        }
        v.set_selection(Selection::caret(Pos::new(cell(1, 2), 2)));
        v.tab(false);
        assert_eq!(v.selection().focus, Pos::new(cell(2, 0), 0));
        assert_eq!(v.table_at_caret().unwrap().3.rows.len(), 3);
        assert!(v.undo());
        assert_eq!(v.selection().focus, Pos::new(cell(1, 2), 2));
        assert_eq!(v.table_at_caret().unwrap().3.rows.len(), 2);
        assert!(v.redo());
        // Redo restores the row insertion before Tab moved to the first cell.
        assert_eq!(v.selection().focus, Pos::new(cell(2, 2), 0));
    }
}
