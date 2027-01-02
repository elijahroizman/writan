//! The Word layer's view: a document laid out on pages, drawn, and edited. It sits on the shared
//! engine (`office-engine`) the way the layer's model code sits on the compiler's core: the
//! engine breaks lines, lays out tables and edits text; this adds what only Word has: sections
//! and pages, headers and footers, styles and lists, fields and page numbers.

mod agents;
mod border_art;
mod box_text;
mod cites;
mod collab;
mod commands;
mod comments;
mod control_edit;
mod control_make;
mod controls;
mod drawing_edit;
mod drawings;
pub mod extras;
mod fields;
mod fingerprint;
pub(crate) mod floats;
mod gaps;
pub mod history;
mod index;
mod list_make;
pub mod math;
pub(crate) mod notes;
pub mod on_demand;
mod paginate;
mod painter;
mod painter_cells;
mod painter_shapes;
mod para_make;
pub mod parts;
mod refs;
pub mod reopened;
mod resolve;
mod restrict;
mod rich;
mod section_edit;
mod section_make;
mod shape_make;
mod state;
mod style_edit;
mod style_make;
mod style_ref;
mod table_cells;
mod table_looks;
mod table_make;
mod toc;
mod track;
mod units;
mod vml;
mod watermark;

use std::collections::HashMap;

use office_core::model::{Block, Body, Document, Inline, Paragraph};
use office_core::sort::sort_by;
use office_core::xml::ns;
use office_core::{Compiler, Docx};
use office_engine::borders::{self, Out};
use office_engine::display::{self, Item, Objects};
use office_engine::edit::Splice;
use office_engine::floats as text_floats;
use office_engine::flow::{self, BlockBox, Cache, FlowLayout, Resolver};
use office_engine::history::{History, Step};
use office_engine::measure::{Measure, Measurer};
use office_engine::para::{Ctx, Styles};
use office_engine::pos::{self, Path, Pos, Selection};
use office_engine::text;
use serde::Serialize;

use crate::sections::Section;
use crate::{word, StoryKind, Words};
pub(crate) use commands::same_block;
pub use commands::{image_size, BorderScope, LinkedCell, Move, TableEdge, TableOp, Toggle, EXCEL_LINK_PREFIX, LATEX_MATH_PREFIX};
pub use control_make::{ControlDraft, ControlInfo, ControlSettings};
pub(crate) use controls::{own_prompt, same_controls};
pub use controls::{ControlKind, ControlState};
pub use drawing_edit::{DrawingBox, DrawingId, DrawingKind};
use extras::Extras;
pub use fields::FieldsUpdated;
pub use list_make::{LevelDraft, ListDraft, ListLook};
pub(crate) use office_engine::Fnv;
pub use para_make::{ParaFormat, Side, TabStop};
pub use refs::RefDraft;
use resolve::{emu_px, PageFields, WordResolver};
pub use restrict::{RestrictionDraft, RestrictionState};
pub(crate) use section_edit::{section_end, set_section_end};
pub use section_make::{LayoutDraft, Scope};
pub use state::*;
pub use style_make::{StyleDraft, StyleInfo, StyleLook, Take};
pub use table_cells::CellsDraft;
pub use table_make::{PartDraft, TableStyleInfo};
pub use watermark::WatermarkDraft;

/// Which story the caret is in.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum StoryId {
    Body,
    /// A header or footer: its index in the layer's `headers`.
    Story(usize),
    /// A footnote or endnote: its index in the layer's `notes`.
    Note(usize),
    /// The text of a box: its place in the view's list of the ones opened (see [`box_text`]). A change to it
    /// is one to the story it's in.
    Box(u32),
}

/// One change, for undo.
#[derive(Clone, Debug)]
pub enum WStep {
    Text(StoryId, Splice),
    /// A style added, changed or taken out, or something else that goes by an id as one does: a list, or the document's
    /// last section ([`crate::SECTION`]).
    Style(Box<style_edit::StyleStep>),
    /// A change owned by the host rather than the document model (Word comments). The payload is
    /// opaque here; the host applies its inverse when undo returns it. These steps never sync.
    External(String),
}

impl Step for WStep {
    fn absorb(&mut self, next: &Self) -> bool {
        match (self, next) {
            (WStep::Text(a, s), WStep::Text(b, n)) if a == b => s.absorb(n),
            _ => false,
        }
    }

    fn follow(&mut self, next: &Self) -> bool {
        match (self, next) {
            (WStep::Text(a, s), WStep::Text(b, n)) if a == b => s.follow(n),
            _ => false,
        }
    }

    fn approx_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + match self {
                WStep::Text(_, splice) => splice.approx_bytes(),
                WStep::Style(s) => [&s.before, &s.after].into_iter().flatten().map(|e| e.approx_bytes()).sum(),
                WStep::External(payload) => payload.capacity(),
            }
    }
}

/// A section's share of the body, laid out.
pub(crate) struct SectionFlow {
    pub section: Section,
    pub first: u32,
    pub last: u32,
    pub flow: FlowLayout,
}

/// A body paragraph that breaks across pages ([`WordView::split_paragraphs`]).
#[derive(Clone, Debug, PartialEq)]
pub struct SplitParagraph {
    pub path: Path,
    /// `(page, lines)`: how many of its lines are on each page it's on, pages from 0.
    pub pages: Vec<(usize, usize)>,
    /// All of it fits in the body of the page its second part is on.
    pub fits: bool,
}

/// A page: which section it's in and which stretch of the section's flow it shows.
#[derive(Clone, Debug)]
pub struct Page {
    pub section: usize,
    /// Its place in the document, from 1.
    pub number: u32,
    /// The number it shows, which sections can start afresh.
    pub shown: u32,
    pub width: f64,
    pub height: f64,
    /// The stretch of the section's flow on this page.
    pub top: f64,
    pub bottom: f64,
    /// Where the body's text starts on the page.
    pub body_x: f64,
    pub body_y: f64,
    /// The table header rows shown again above the body's text, as (flow y, height), and how much further down than
    /// the room for text starts they are, below something that floats there.
    pub repeat: Option<(f64, f64)>,
    pub lead: f64,
    pub header: Option<usize>,
    pub footer: Option<usize>,
    /// The footnotes on this page, in order: those continuing from the page before, then those
    /// referenced here.
    pub footnotes: Vec<NoteSlice>,
    /// Where the footnotes end: the bottom of the body's area.
    pub notes_bottom: f64,
    /// The bottom of the last line or row on the page, in the flow's coordinates.
    pub content_bottom: f64,
    /// The endnotes on this page (the document's last, and any pages added for them), and where
    /// on the page the first one starts.
    pub endnotes: Vec<NoteSlice>,
    pub endnotes_y: f64,
    /// Which of its section's columns of text it shows (0 for the first).
    pub column: u32,
    /// The other stretches of sections on the same page, from the top down and left to right: the
    /// section's other columns, and the sections that go on under this one (Word's continuous
    /// breaks).
    pub more: Vec<PagePart>,
    /// While paginating: this one goes on the page before it, in its next column or under it.
    pub(crate) joins: bool,
    /// Empty, for the next section to start on an odd or an even page.
    pub blank: bool,
}

/// A stretch of a section on a page: one column of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PagePart {
    pub section: usize,
    pub top: f64,
    pub bottom: f64,
    pub body_x: f64,
    pub body_y: f64,
    pub content_bottom: f64,
    pub repeat: Option<(f64, f64)>,
    pub lead: f64,
    pub notes_bottom: f64,
    pub column: u32,
    /// Its footnotes and endnotes: where they are in the page's lists, from and to.
    pub footnotes: (u32, u32),
    pub endnotes: (u32, u32),
    pub endnotes_y: f64,
}

impl PagePart {
    /// Where it starts on the page, with the header rows it repeats.
    pub(crate) fn band(&self) -> f64 {
        self.body_y - self.repeat.map_or(0.0, |(_, height)| height) - self.lead
    }
}

/// What a page's fields show, for [`PageFields`].
struct Shown {
    number: u32,
    pages: u32,
    section_pages: u32,
    format: &'static str,
    chapter: String,
    styles: Vec<(String, String)>,
}

impl Shown {
    fn fields(&self) -> PageFields<'_> {
        let Shown { number, pages, section_pages, format, ref chapter, ref styles } = *self;
        PageFields { page: number, pages, section_pages, format, chapter, styles }
    }
}

impl Page {
    /// The page's own stretch: the first column of its section at the top.
    fn part(&self) -> PagePart {
        let Page { section, top, bottom, body_x, body_y, content_bottom, repeat, lead, notes_bottom, column, endnotes_y, .. } = *self;
        let first = self.more.first();
        let footnotes = (0, first.map_or(self.footnotes.len() as u32, |m| m.footnotes.0));
        let endnotes = (0, first.map_or(self.endnotes.len() as u32, |m| m.endnotes.0));
        PagePart {
            section,
            top,
            bottom,
            body_x,
            body_y,
            content_bottom,
            repeat,
            lead,
            notes_bottom,
            column,
            footnotes,
            endnotes,
            endnotes_y,
        }
    }

    /// Every stretch of a section on the page, from the top down and left to right.
    pub fn parts(&self) -> impl Iterator<Item = PagePart> + '_ {
        std::iter::once(self.part()).chain(self.more.iter().copied())
    }

    fn last_part(&self) -> PagePart {
        self.more.last().copied().unwrap_or_else(|| self.part())
    }

    /// The part at a point on the page: of the parts starting last above it, the column it's in,
    /// or the nearest.
    fn part_at(&self, x: f64, y: f64) -> PagePart {
        let band = self.parts().map(|p| p.band()).filter(|&b| y >= b - 0.01).fold(f64::NEG_INFINITY, f64::max);
        let band = if band.is_finite() { band } else { self.part().band() };
        let mut row = self.parts().filter(|p| (p.band() - band).abs() < 0.01);
        let first = row.next().unwrap_or_else(|| self.part());
        row.filter(|p| x >= p.body_x - 0.01).last().unwrap_or(first)
    }

    /// The left edge of the column of text at `x`: the last that starts before it, or the first.
    fn column_at(&self, x: f64) -> f64 {
        let column = self.parts().map(|q| q.body_x).filter(|&left| x >= left - 0.01).fold(f64::NEG_INFINITY, f64::max);
        if column.is_finite() {
            column
        } else {
            self.parts().map(|q| q.body_x).fold(f64::INFINITY, f64::min)
        }
    }

    /// The bottom of the body's lowest line on the page.
    fn body_bottom(&self) -> f64 {
        self.parts().map(|p| p.body_y + (p.bottom - p.top).max(0.0)).fold(self.body_y, f64::max)
    }
}

/// What fields show where a header or footer is only measured.
const ANY_PAGE: PageFields<'static> = PageFields { page: 1, pages: 1, section_pages: 1, format: "decimal", chapter: "", styles: &[] };

/// A stretch of a note's text on a page, in its flow's coordinates: all of it, or the part that
/// fits before it continues on the next page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoteSlice {
    /// Its index in the layer's `notes`.
    pub note: usize,
    pub top: f64,
    pub bottom: f64,
    /// Where its column is across the page, and how wide: it's laid out across that from `top` on.
    pub x: f64,
    pub width: f64,
}

/// The space above a page's footnotes, with the separator line across its middle.
pub(crate) const NOTE_SEPARATOR: f64 = 16.0;

/// The first line number of each part of each page, and the (pagination, revision) they were
/// counted at.
type LineStarts = ((u64, u64), Vec<Vec<u32>>);

pub struct WordView {
    pub doc: Document,
    pub(crate) extras: Extras,
    pub(crate) measure: Measure,
    pub(crate) styles: Styles,
    pub(crate) cache: Cache,
    pub(crate) specs: resolve::SpecCache,
    /// The text boxes laid out for painting, until the next change.
    boxes: drawings::BoxCache,
    /// Charts and SmartArt as last drawn, until the fonts change: edits don't reach them.
    drawn: office_slides::view::Graphics,
    pub(crate) story_cache: StoryCache,
    pub(crate) sections: Vec<SectionFlow>,
    pub(crate) pages: Vec<Page>,
    pub(crate) pagination_cache: paginate::PaginationCache,
    /// Top-level body blocks that referenced a footnote or an endnote at the last layout, in
    /// order; `None` before the first. Removing a reference can leave a paragraph's height alone,
    /// so the pages can only be kept when the edited blocks had none.
    pub(crate) note_ref_blocks: Option<Vec<u32>>,
    pub(crate) labels: HashMap<Path, String>,
    pub(crate) story: StoryId,
    /// The page whose header or footer is being edited.
    pub(crate) story_page: usize,
    pub(crate) sel: Selection,
    pub(crate) history: History<WStep, (StoryId, Selection)>,
    /// Formatting picked with a caret, for the next text typed.
    pub(crate) pending: Option<office_core::model::RunProps>,
    /// Where up and down arrows aim, kept across a run of them.
    pub(crate) goal_x: Option<f64>,
    /// Where the caret was clicked (page, x), for drawing it on that side of a change of text
    /// direction, where one offset shows in two places.
    pub(crate) caret_near: Option<(usize, f64)>,
    /// See `index_styles`.
    pub(crate) style_index: style_ref::StyleRefs,
    /// The drawing selected last (see [`drawing_edit`]).
    pub(crate) picked: Option<DrawingId>,
    /// Which of what's in it is picked, for a group: the child to take at each level from its content.
    pub(crate) picked_in: Vec<usize>,
    /// The box whose text is being edited, and every one that was, which undo goes back to.
    pub(crate) open: Option<box_text::OpenBox>,
    pub(crate) box_places: Vec<box_text::BoxPlace>,
    /// Which shape of a group each of those is in, as a group can lose one before it.
    pub(crate) box_members: Vec<Option<String>>,
    /// Where the open box's text was last found: its page, and where the text starts there.
    last_area: Option<(usize, f64, f64)>,
    /// The click a drag carries on from.
    pub(crate) pressed: Option<pos::Press>,
    pub(crate) saved: u64,
    pub(crate) stale: bool,
    /// Styles the host has been sent.
    pub(crate) styles_sent: usize,
    /// Goes up whenever the document (or how it's laid out) changes, so the host knows to draw
    /// its pages again; moving the caret doesn't change it.
    pub(crate) revision: u64,
    /// Ranges of body text highlighted over the page: find's matches, comments' text.
    pub(crate) marks: Vec<Mark>,
    /// Bumps whenever `marks` changes, to invalidate host-cached mark overlay rects.
    pub(crate) marks_version: u64,
    /// Bumps whenever pagination (`self.pages`) is recomputed.
    pub(crate) pagination_version: u64,
    /// Where line numbering starts on each part of each page, for the pagination and revision
    /// it was counted at (only for documents that number lines from page to page).
    line_starts: Option<LineStarts>,
    /// A table in the body floated at the last layout.
    floating: bool,
    /// What changed in the body since the last layout (see [`Dirty`]).
    pub(crate) dirty: Dirty,
    /// What changed in the body since the spellchecker last acknowledged a check (see [`SpellDirty`]).
    pub(crate) spell_dirty: SpellDirty,
    /// The change being recorded deleted what was at the caret (`collab`).
    pub(crate) cut_at_caret: bool,
    /// Goes up whenever the styles change, so the page knows to list them again.
    pub(crate) styles_version: u32,
    /// How often blocks have been put in, for knowing when what wasn't there may be again (`collab`).
    pub(crate) blocks_put_in: u64,
    /// The body was handed out for changing and no change was recorded: lay it all out again.
    pub(crate) unrecorded: bool,
    /// A control is being filled or changed by a command for that, which its locks don't stop.
    filling: bool,
    /// How many edits weren't made because something in the document doesn't allow them.
    refused: u32,
    /// A box's text was checked as it was edited, so the change to its markup isn't again.
    checked: bool,
    /// Which list each paragraph is in, by its markup, style and level (see `body_labels`).
    pub(crate) list_memo: ListMemo,
    /// Each body paragraph's list and level at the last layout.
    pub(crate) last_lists: Vec<Option<(String, u8)>>,
    /// True after `body_labels` has run at least once for the current document state.
    pub(crate) labels_ready: bool,
    /// True when every body paragraph had `list_of == None` (so `labels` is empty).
    pub(crate) all_plain_lists: bool,
    /// Set while the document is shared with other copies (see `collab`).
    /// Another copy changed the document since it was saved here, while shared. Their changes
    /// aren't in the undo history, which [`Self::is_dirty`] otherwise goes by.
    pub(crate) others_changed: bool,
    pub(crate) replica: Option<office_engine::collab::Replica<WStep>>,
    /// While a change is taken: its steps to text so far, as they were made and as they went here (see `collab`).
    pub(crate) change: Vec<(StoryId, Splice, Splice)>,
    /// While this copy's changes are put on again past another's: what each of their steps so far is now, or
    /// nothing for one that isn't there any more, after what was brought back for it.
    pub(crate) remade: Vec<(Vec<WStep>, Option<WStep>)>,
    /// How far the lists those are in are behind the others' (see `gaps`).
    pub(crate) kept: gaps::Kept,
    /// The same for the change that's out with the relay, and whether that's the one being put on again.
    pub(crate) kept_out: gaps::Kept,
    pub(crate) is_out: bool,
    /// The Word ids of all paragraphs that were put in while sharing, also those that are gone.
    pub(crate) ids_used: history::Ids,
    /// The last paragraphs another copy's change split off, each with the one above it it came from.
    pub(crate) split_off: std::collections::VecDeque<(String, String)>,
    /// The styles as the steps of that change so far made them, before merging with others' changes.
    pub(crate) change_styles: Vec<Option<office_core::xml::Element>>,
    /// The changes made since an agent's first, to undo the agent's (see `agents`).
    pub(crate) trail: Option<office_engine::trail::Trail<WStep>>,
    /// What the last undo or redo left as it is, since someone else changed it after.
    pub(crate) undo_stays: office_engine::collab::Stays,
    pub(crate) journal: Option<office_engine::collab::Journal<WStep>>,
    /// Changes to the layer's tables to send with the next shared change.
    pub(crate) collab_extra: Vec<serde_json::Value>,
    /// The document's comments, from when it's first shared. Until then the page keeps them.
    pub(crate) comments: Option<Box<comments::Comments>>,
    /// Host-owned steps returned by the latest undo/redo, in the order the host should apply them.
    pub(crate) external_steps: Vec<String>,
    /// Notes only this copy's undo history refers to ([`WordView::hold_note`]).
    held_notes: Vec<(crate::NoteKind, String)>,
    /// Whose edits these are, for the tracked changes they make (see `track`).
    pub(crate) author: String,
    /// The tracked changes made here with no name to sign them, by id, lowest first, until there's
    /// one.
    pub(crate) unsigned: std::cell::RefCell<Vec<u64>>,
    /// The time now, for the tracked changes edits make; the host sets it.
    pub(crate) now: Option<String>,
    /// A document setting outside the undo history (tracking changes) changed since saving.
    pub(crate) settings_changed: bool,
    /// The id the next tracked change gets, once worked out (0 before).
    pub(crate) next_change_id: std::cell::Cell<u64>,
    /// Goes up whenever [`WordView::revisions`] may list something different (see
    /// [`WordView::revisions_version`]).
    pub(crate) revisions_version: u64,
    /// A story was handed out for changing and the change hasn't been checked for tracked
    /// changes yet: the next [`WordView::revisions_version`] or layout counts it as one.
    pub(crate) revisions_unchecked: bool,
    /// Tests only: the list the current `revisions_version` stood for, to check it.
    #[cfg(test)]
    pub(crate) revisions_seen: Option<(u64, Vec<crate::Revision>)>,
}

/// Single-cell edit hint inside one top-level table, allowing incremental table relayout.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct CellDirty {
    pub table: u32,
    pub row: u32,
    pub col: u32,
    /// When the edit was in-place (`delta == 0`) inside this cell's direct block list, the dirty
    /// inner block range `first..end`. `None` means relayout all blocks of this single cell.
    pub inner: Option<(u32, u32)>,
}

/// What changed in the body since it was last laid out, so a layout pass can keep every other
/// block's laid-out box.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Dirty {
    Clean,
    /// Top-level blocks `first..end` (as the body is now) changed, and the body has `delta` more
    /// blocks than when it was laid out.
    Blocks {
        first: u32,
        end: u32,
        delta: i64,
        /// True when every recorded splice since the last layout preserved all paragraph paths and
        /// list properties `(numId, style, level, deleted mark)`.
        labels_unchanged: bool,
        /// True when any splice added/removed blocks (at top level or inside a cell) or replaced
        /// a non-paragraph block so paragraph paths or counts may have shifted.
        blocks_moved: bool,
        /// When all recorded edits stayed inside one cell of one top-level table.
        cell: Option<CellDirty>,
    },
    /// Anything else: lay it all out.
    Full,
}

fn same_list_props(a: &Paragraph, b: &Paragraph) -> bool {
    fn num_id(p: &Paragraph) -> Option<&str> {
        p.origin.get().and_then(|o| o.path(ns::W, &["pPr", "numPr", "numId"])).and_then(office_core::formats::docx::val)
    }
    a.props.level == b.props.level && a.props.style == b.props.style && num_id(a) == num_id(b) && crate::mark_gone(a) == crate::mark_gone(b)
}

impl Dirty {
    /// Notes that `removed` top-level blocks at `index` were replaced by `inserted` ones.
    pub(crate) fn splice(
        &mut self,
        index: u32,
        removed: u32,
        inserted: u32,
        splice_keeps_labels: bool,
        splice_moved: bool,
        splice_cell: Option<CellDirty>,
    ) {
        let d = inserted as i64 - removed as i64;
        let (i, end_new) = (index, index + inserted);
        *self = match *self {
            Dirty::Full => Dirty::Full,
            Dirty::Clean => Dirty::Blocks {
                first: i,
                end: end_new,
                delta: d,
                labels_unchanged: splice_keeps_labels,
                blocks_moved: splice_moved,
                cell: splice_cell,
            },
            Dirty::Blocks { first, end, delta, labels_unchanged, blocks_moved, cell } => {
                // The earlier range, in terms of the body after this change.
                let next_end = if end >= index + removed { (end as i64 + d).max(0) as u32 } else { end.max(end_new) };
                let merged_cell = match (cell, splice_cell) {
                    (Some(a), Some(b)) if delta == 0 && d == 0 && a.table == b.table && a.row == b.row && a.col == b.col => {
                        let inner = match (a.inner, b.inner) {
                            (Some((a0, a1)), Some((b0, b1))) => Some((a0.min(b0), a1.max(b1))),
                            _ => None,
                        };
                        Some(CellDirty { table: a.table, row: a.row, col: a.col, inner })
                    }
                    _ => None,
                };
                Dirty::Blocks {
                    first: first.min(i),
                    end: next_end.max(end_new),
                    delta: delta + d,
                    labels_unchanged: labels_unchanged && splice_keeps_labels,
                    blocks_moved: blocks_moved || splice_moved,
                    cell: merged_cell,
                }
            }
        }
    }

    /// Notes a change to a splice's container: the top-level block it's in, or the body itself.
    pub(crate) fn note(&mut self, splice: &Splice, undo: bool) {
        let (removed, inserted) = if undo { (&splice.inserted, &splice.removed) } else { (&splice.removed, &splice.inserted) };
        let same_para_slots = removed.len() == inserted.len()
            && removed.iter().zip(inserted).all(|(a, b)| matches!((a, b), (Block::Paragraph(_), Block::Paragraph(_))));
        let splice_keeps_labels = same_para_slots
            && removed.iter().zip(inserted).all(|(a, b)| match (a, b) {
                (Block::Paragraph(pa), Block::Paragraph(pb)) => same_list_props(pa, pb),
                _ => false,
            });
        let splice_moved = !same_para_slots;
        match splice.container.as_slice() {
            [] => self.splice(splice.index, removed.len() as u32, inserted.len() as u32, splice_keeps_labels, splice_moved, None),
            [table, row, col, rest @ ..] => {
                let inner =
                    (rest.is_empty() && removed.len() == inserted.len()).then_some((splice.index, splice.index + inserted.len() as u32));
                self.splice(
                    *table,
                    1,
                    1,
                    splice_keeps_labels,
                    splice_moved,
                    Some(CellDirty { table: *table, row: *row, col: *col, inner }),
                );
            }
            [top, ..] => self.splice(*top, 1, 1, false, true, None),
        }
    }
}

/// What changed in the body since the spellchecker last checked it. Unlike [`Dirty`] (which is
/// drained on every layout pass), this accumulates across edits until the spellchecker commits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SpellDirty {
    Clean,
    /// Top-level body blocks `first..end` (in current body coordinates) changed, and the body has
    /// `delta` more top-level blocks than when last checked. Blocks `< first` are unchanged;
    /// blocks `>= end` match old blocks `>= (end - delta)` shifted by `+delta`.
    Blocks {
        first: u32,
        end: u32,
        delta: i64,
    },
    /// Whole body should be re-checked (initial open, unrecorded mutation, etc.).
    Full,
}

impl SpellDirty {
    /// Notes that `removed` top-level blocks at `index` were replaced by `inserted` ones.
    pub(crate) fn splice(&mut self, index: u32, removed: u32, inserted: u32) {
        let d = inserted as i64 - removed as i64;
        let end_new = index.saturating_add(inserted);
        *self = match *self {
            SpellDirty::Full => SpellDirty::Full,
            SpellDirty::Clean => SpellDirty::Blocks { first: index, end: end_new, delta: d },
            SpellDirty::Blocks { first, end, delta } => {
                // Exact untouched suffix: s1 = max(end, index + removed) shifts to s2 = max(end + d, index + inserted).
                let next_end = (end as i64 + d).max(end_new as i64).max(0) as u32;
                SpellDirty::Blocks { first: first.min(index), end: next_end, delta: delta + d }
            }
        };
    }

    /// Notes a change to a splice's container: the top-level block it's in, or the body itself.
    pub(crate) fn note(&mut self, splice: &Splice, undo: bool) {
        match splice.container.first() {
            Some(top) => self.splice(*top, 1, 1),
            None => {
                let (removed, inserted) = (splice.removed.len() as u32, splice.inserted.len() as u32);
                if undo {
                    self.splice(splice.index, inserted, removed)
                } else {
                    self.splice(splice.index, removed, inserted)
                }
            }
        }
    }
}

/// Snapshot of body paragraphs that changed since the spellchecker last acknowledged a check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpellDelta {
    Clean { block_count: u32 },
    Blocks { first: u32, end: u32, old_end: u32, delta: i64, block_count: u32 },
    Full { block_count: u32 },
}

pub type OverlayMarkRect = (usize, f64, f64, f64, f64, String, String);

const MAX_HEADER_STORY_CACHE: usize = 64;
const MAX_NOTE_STORY_CACHE: usize = 512;

/// Cached layout for a header or footer story at a specific width.
pub(crate) struct CachedHeader {
    pub(crate) height: f64,
    /// Present only when the header or footer contains no dynamic page fields (`PAGE`, `NUMPAGES`,
    /// `SECTIONPAGES`), so every page at the same width reuses the same `FlowLayout`.
    pub(crate) static_flow: Option<std::sync::Arc<FlowLayout>>,
    pub(crate) last_used: u64,
}

/// Cached layout and line/row spans for a footnote or endnote at a specific width.
pub(crate) struct CachedNote {
    pub(crate) flow: FlowLayout,
    pub(crate) lines: Vec<(f64, f64)>,
}

impl CachedNote {
    /// Where a stretch of the note from `from` that fits in `room` ends: after its last whole
    /// line that fits, or `None` when not even its first line does. A cut always moves past
    /// `from`, so a line or row with no height can't leave the note where it was.
    pub(crate) fn cut(&self, from: f64, room: f64) -> Option<f64> {
        if self.flow.height - from <= room + 0.01 {
            return Some(self.flow.height);
        }
        let mut cut = None;
        for (k, &(top, bottom)) in self.lines.iter().enumerate() {
            if top < from - 0.01 {
                continue;
            }
            if bottom - from > room + 0.01 {
                break;
            }
            let end = self.lines.get(k + 1).map_or(self.flow.height, |l| l.0);
            if end > from + 1e-6 {
                cut = Some(end);
            }
        }
        cut
    }
}

/// Bounded persistent cache for header/footer heights & static flows and footnote/endnote flows.
/// Cleared on fonts/styles/markup/full invalidations, invalidated per story/note on edit, and
/// dropped automatically when the document closes.
#[derive(Default)]
pub(crate) struct StoryCache {
    headers: HashMap<(usize, u64), CachedHeader>,
    notes: HashMap<(usize, u64), (std::sync::Arc<CachedNote>, u64)>,
    tick: u64,
    #[cfg(test)]
    pub(crate) header_misses: usize,
    #[cfg(test)]
    pub(crate) note_misses: usize,
}

impl StoryCache {
    pub(crate) fn clear(&mut self) {
        self.headers.clear();
        self.notes.clear();
    }

    pub(crate) fn invalidate_header(&mut self, story: usize) {
        self.headers.retain(|&(s, _), _| s != story);
    }

    pub(crate) fn invalidate_note(&mut self, note: usize) {
        self.notes.retain(|&(n, _), _| n != note);
    }

    fn next_tick(&mut self) -> u64 {
        self.tick = self.tick.wrapping_add(1);
        self.tick
    }

    fn insert_header(&mut self, key: (usize, u64), height: f64, static_flow: Option<std::sync::Arc<FlowLayout>>) {
        let tick = self.next_tick();
        if self.headers.len() >= MAX_HEADER_STORY_CACHE && !self.headers.contains_key(&key) {
            let mut ticks: Vec<u64> = self.headers.values().map(|e| e.last_used).collect();
            sort_by(&mut ticks, Ord::cmp);
            let cutoff = ticks[ticks.len() / 2];
            self.headers.retain(|_, e| e.last_used > cutoff);
            if self.headers.len() >= MAX_HEADER_STORY_CACHE {
                self.headers.clear();
            }
        }
        self.headers.insert(key, CachedHeader { height, static_flow, last_used: tick });
    }

    fn insert_note(&mut self, key: (usize, u64), note: std::sync::Arc<CachedNote>) {
        let tick = self.next_tick();
        if self.notes.len() >= MAX_NOTE_STORY_CACHE && !self.notes.contains_key(&key) {
            let mut ticks: Vec<u64> = self.notes.values().map(|(_, t)| *t).collect();
            sort_by(&mut ticks, Ord::cmp);
            let cutoff = ticks[ticks.len() / 2];
            self.notes.retain(|_, (_, t)| *t > cutoff);
            if self.notes.len() >= MAX_NOTE_STORY_CACHE {
                self.notes.clear();
            }
        }
        self.notes.insert(key, (note, tick));
    }
}

fn element_has_field(el: &office_core::xml::Element) -> bool {
    if el.in_ns(ns::W) && matches!(el.local.as_str(), "fldSimple" | "fldChar" | "instrText") {
        return true;
    }
    el.elements().any(element_has_field)
}

fn blocks_have_page_fields(blocks: &[Block]) -> bool {
    for b in blocks {
        match b {
            Block::Paragraph(p) => {
                for inline in &p.content {
                    if let Inline::Raw { xml } = inline {
                        if element_has_field(xml) {
                            return true;
                        }
                    }
                }
            }
            Block::Table(t) => {
                for row in &t.rows {
                    for cell in &row.cells {
                        if blocks_have_page_fields(&cell.blocks) {
                            return true;
                        }
                    }
                }
            }
            Block::Raw { .. } => return true,
        }
    }
    false
}

/// Cached single-paragraph mark rects, valid while pagination, paragraph layout, and position match.
#[derive(Clone, Debug)]
pub(crate) struct MarkRectCache {
    pagination: u64,
    layout: std::sync::Weak<office_engine::para::ParaLayout>,
    dx_bits: u64,
    y_bits: u64,
    rects: Vec<(usize, f64, f64, f64, f64)>,
}

/// A highlighted range of body text, in a named set.
#[derive(Clone, Debug)]
pub struct Mark {
    pub set: String,
    /// What it's for (a comment's id), for telling which mark is under the pointer.
    pub id: String,
    pub from: Pos,
    pub to: Pos,
    pub(crate) cached: Option<MarkRectCache>,
}

/// Zero-allocation check that `offset` is a UTF-8 character boundary within `p`'s flat text.
fn is_para_char_boundary(p: &Paragraph, offset: u32) -> bool {
    let mut at = 0u32;
    for inline in &p.content {
        if offset == at {
            return true;
        }
        let n = text::inline_len(inline);
        if offset < at + n {
            return match inline {
                Inline::Text(r) => r.text.is_char_boundary((offset - at) as usize),
                // Inside a multi-byte inline object (U+FFFC) is never a character boundary.
                _ => false,
            };
        }
        at += n;
    }
    offset == at
}

/// Whether `p` is still a place a mark may end: an existing paragraph, at a character boundary.
fn mark_pos_valid(blocks: &[Block], p: &Pos) -> bool {
    pos::para(blocks, &p.path).is_some_and(|q| is_para_char_boundary(q, p.offset))
}

/// Walks blocks recursively, appending `(path, flat_text)` for every paragraph in reading order,
/// matching `office_engine::pos::next_para` (skipping covered table cells and raw blocks).
fn collect_paragraphs(blocks: &[Block], prefix: &mut Vec<u32>, start_index: u32, out: &mut Vec<(Vec<u32>, String)>) {
    for (i, b) in blocks.iter().enumerate() {
        let idx = start_index + i as u32;
        match b {
            Block::Paragraph(p) => {
                prefix.push(idx);
                out.push((prefix.clone(), text::flat(p).text));
                prefix.pop();
            }
            Block::Table(t) => {
                prefix.push(idx);
                for (r, row) in t.rows.iter().enumerate() {
                    prefix.push(r as u32);
                    for (c, cell) in row.cells.iter().enumerate() {
                        if cell.covered {
                            continue;
                        }
                        prefix.push(c as u32);
                        collect_paragraphs(&cell.blocks, prefix, 0, out);
                        prefix.pop();
                    }
                    prefix.pop();
                }
                prefix.pop();
            }
            Block::Raw { .. } => {}
        }
    }
}

/// One page drawn: its size and items.
#[derive(Clone, Debug, Serialize)]
pub struct PagePaint {
    pub width: f64,
    pub height: f64,
    pub items: Vec<Item>,
}

/// Where the caret and selection show, by page.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Overlay {
    /// (page, x, y, height)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caret: Option<(usize, f64, f64, f64)>,
    /// How wide the caret is where the text is turned a quarter: it lies across, with no height.
    #[serde(rename = "caretW", skip_serializing_if = "no_width")]
    pub caret_w: f64,
    /// (page, x, y, width, height)
    pub rects: Vec<(usize, f64, f64, f64, f64)>,
    /// A selected picture: (page, x, y, width, height).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<(usize, f64, f64, f64, f64)>,
    /// A selected drawing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drawing: Option<DrawingBox>,
    /// The box whose text is being edited.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub editing: Option<DrawingBox>,
    /// Where that text is turned: its box if it weren't, and by how many degrees it is. The caret and the
    /// selection are as if it weren't.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turned: Option<(f64, f64, f64, f64, f64)>,
    /// The content control the caret is in: a box for each of its lines, or one a page for one around paragraphs.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub control: Vec<(usize, f64, f64, f64, f64)>,
    /// Marked text: (page, x, y, width, height, set, id).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<(usize, f64, f64, f64, f64, String, String)>,
    /// The paragraph holding the caret, one box per page it's on: (page, x, y, width, height).
    /// For focus mode, which dims the others.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub paragraph: Vec<(usize, f64, f64, f64, f64)>,
}

/// The box around all of some boxes, for each page they're on.
fn one_a_page(boxes: Vec<(usize, f64, f64, f64, f64)>) -> Vec<(usize, f64, f64, f64, f64)> {
    let mut out: Vec<(usize, f64, f64, f64, f64)> = Vec::new();
    for (page, x, y, w, h) in boxes {
        match out.iter_mut().find(|b| b.0 == page) {
            Some(b) => {
                let (x1, y1) = ((b.1 + b.3).max(x + w), (b.2 + b.4).max(y + h));
                (b.1, b.2) = (b.1.min(x), b.2.min(y));
                (b.3, b.4) = (x1 - b.1, y1 - b.2);
            }
            None => out.push((page, x, y, w, h)),
        }
    }
    out
}

fn no_width(w: &f64) -> bool {
    *w == 0.0
}

impl WordView {
    /// Opens a Word file.
    pub fn open(bytes: &[u8]) -> office_core::Result<WordView> {
        Self::open_arc(std::sync::Arc::from(bytes))
    }

    /// Opens a Word file whose bytes are already shared, without copying its zip again.
    pub fn open_arc(bytes: std::sync::Arc<[u8]>) -> office_core::Result<WordView> {
        // The bytes say what they are, whatever the file's name: a workbook named .docx fails
        // with what it is.
        let doc = Compiler::new().with_layer(Words).read_arc_as::<Docx>(bytes, Some("document.docx"))?;
        Ok(WordView::from_document(doc))
    }

    /// A new, empty document on A4 paper, or on US Letter for `letter`, with Word's one-inch
    /// margins.
    pub fn blank(letter: bool) -> WordView {
        let mut doc = Document::new(office_core::Kind::Word);
        doc.body = Body::Flow { blocks: vec![Block::Paragraph(Paragraph::default())] };
        let bytes = Compiler::new().with_layer(Words).write_as::<Docx>(&doc).expect("a blank document writes");
        let mut doc =
            Compiler::new().with_layer(Words).read_arc_as::<Docx>(bytes.into(), Some("document.docx")).expect("a blank document reads");
        if letter {
            let inch = office_core::units::Emu::from_inches;
            let section = Section { page_width: inch(8.5), page_height: inch(11.0), ..crate::sections(&doc).remove(0) };
            crate::set_section(&mut doc, 0, &section);
        }
        WordView::from_document(doc)
    }

    pub fn from_document(mut doc: Document) -> WordView {
        // A body always has a paragraph to put the caret in.
        if let Body::Flow { blocks } = &mut doc.body {
            if !blocks.iter().any(|b| matches!(b, Block::Paragraph(_) | Block::Table(_))) {
                blocks.push(Block::Paragraph(Paragraph::default()));
            }
        }
        let extras = read_extras(&doc);
        let mut v = WordView {
            doc,
            extras,
            measure: Measure::new(),
            styles: Styles::new(),
            cache: Cache::new(),
            specs: Default::default(),
            boxes: Default::default(),
            drawn: Default::default(),
            story_cache: StoryCache::default(),
            sections: Vec::new(),
            pages: Vec::new(),
            pagination_cache: paginate::PaginationCache::default(),
            note_ref_blocks: None,
            labels: HashMap::new(),
            story: StoryId::Body,
            story_page: 0,
            sel: Selection::caret(Pos::start()),
            history: History::new(),
            pending: None,
            goal_x: None,
            caret_near: None,
            style_index: Default::default(),
            styles_version: 0,
            change_styles: Vec::new(),
            picked: None,
            picked_in: Vec::new(),
            open: None,
            box_places: Vec::new(),
            box_members: Vec::new(),
            last_area: None,
            pressed: None,
            saved: 0,
            stale: true,
            styles_sent: 0,
            revision: 0,
            marks: Vec::new(),
            marks_version: 0,
            pagination_version: 0,
            line_starts: None,
            floating: false,
            dirty: Dirty::Full,
            spell_dirty: SpellDirty::Full,
            cut_at_caret: false,
            blocks_put_in: 0,
            unrecorded: false,
            filling: false,
            refused: 0,
            checked: false,
            list_memo: HashMap::new(),
            last_lists: Vec::new(),
            labels_ready: false,
            all_plain_lists: false,
            others_changed: false,
            replica: None,
            change: Vec::new(),
            remade: Vec::new(),
            kept: Default::default(),
            kept_out: Default::default(),
            is_out: false,
            ids_used: Default::default(),
            split_off: Default::default(),
            trail: None,
            undo_stays: Default::default(),
            journal: None,
            collab_extra: Vec::new(),
            comments: None,
            external_steps: Vec::new(),
            held_notes: Vec::new(),
            author: String::new(),
            unsigned: Default::default(),
            now: None,
            settings_changed: false,
            next_change_id: Default::default(),
            revisions_version: 0,
            revisions_unchecked: false,
            #[cfg(test)]
            revisions_seen: None,
        };
        if let Some(start) = pos::story_start(v.blocks(StoryId::Body)) {
            v.sel = Selection::caret(start);
        }
        // Every paragraph has an id from the start, for version history (history.rs).
        v.assign_para_ids();
        v
    }

    /// The document's bytes, saved as Word.
    pub fn save(&mut self) -> office_core::Result<Vec<u8>> {
        // Each paragraph keeps an id from save to save, for version history (history.rs).
        self.assign_para_ids();
        self.order_note_ids();
        crate::word_mut(&mut self.doc).keep_pictures = self.replica.is_some();
        let unmarked = self.mark_comments();
        let bytes = Compiler::new().with_layer(Words).write_as::<Docx>(&self.doc);
        self.unmark_comments(unmarked);
        bytes
    }

    pub fn mark_saved(&mut self) {
        self.saved = self.history.version();
        self.others_changed = false;
        self.settings_changed = false;
    }

    /// Changed since it was opened or last saved.
    pub fn is_dirty(&self) -> bool {
        self.history.version() != self.saved || self.others_changed || self.settings_changed
    }

    // ---- stories ----

    pub(crate) fn blocks(&self, story: StoryId) -> &[Block] {
        match story {
            StoryId::Body => match &self.doc.body {
                Body::Flow { blocks } => blocks,
                _ => &[],
            },
            StoryId::Story(i) => word(&self.doc).and_then(|w| w.headers.get(i)).map(|s| s.blocks.as_slice()).unwrap_or(&[]),
            StoryId::Note(i) => word(&self.doc).and_then(|w| w.notes.get(i)).map(|n| n.blocks.as_slice()).unwrap_or(&[]),
            StoryId::Box(_) => self.box_blocks(),
        }
    }

    pub(crate) fn blocks_mut(&mut self, story: StoryId) -> &mut Vec<Block> {
        self.stale = true;
        self.revision += 1;
        self.revisions_unchecked = true;
        match story {
            StoryId::Body => {
                self.unrecorded = true;
            }
            StoryId::Story(i) => {
                self.style_index = Default::default();
                self.pagination_cache.pages.clear();
                self.pagination_cache.endnotes = None;
                self.story_cache.invalidate_header(i);
            }
            StoryId::Note(i) => {
                self.pagination_cache.pages.clear();
                self.pagination_cache.endnotes = None;
                self.story_cache.invalidate_note(i);
            }
            StoryId::Box(_) => {}
        }
        match story {
            StoryId::Body => match &mut self.doc.body {
                Body::Flow { blocks } => blocks,
                _ => panic!("a Word view holds a flow"),
            },
            StoryId::Story(i) => &mut crate::word_mut(&mut self.doc).headers[i].blocks,
            StoryId::Note(i) => &mut crate::word_mut(&mut self.doc).notes[i].blocks,
            StoryId::Box(_) => &mut self.open.as_mut().expect("the box being edited").blocks,
        }
    }

    // ---- layout ----

    /// How many top-level body blocks the document holds.
    pub fn body_block_count(&self) -> usize {
        match &self.doc.body {
            Body::Flow { blocks } => blocks.len(),
            _ => 0,
        }
    }

    /// How many page sections the document declares.
    pub fn section_count(&self) -> usize {
        crate::sections(&self.doc).len()
    }

    /// Lays the document out again where it changed.
    pub fn layout(&mut self, host: &mut dyn Measurer) {
        self.layout_inner(host, None, false);
    }

    /// Lays only the first `max_blocks` top-level blocks. Progressive opening uses this for a
    /// quick first paint; the result is temporary and `layout_full` replaces it.
    pub fn layout_prefix(&mut self, host: &mut dyn Measurer, max_blocks: u32) {
        self.layout_inner(host, Some(max_blocks), true);
    }

    /// Lays the whole document even though nothing since the last layout is marked dirty.
    pub fn layout_full(&mut self, host: &mut dyn Measurer) {
        self.layout_inner(host, None, true);
    }

    fn layout_inner(&mut self, host: &mut dyn Measurer, max_blocks: Option<u32>, force: bool) {
        if !self.stale && !force {
            return;
        }
        self.follow_box();
        self.stale = false;
        self.revision += 1;
        self.boxes.clear();
        self.settle_revisions();
        // Tests: every layout also checks the tracked changes' version against a fresh list.
        #[cfg(test)]
        self.check_revisions_version();
        self.number_notes();
        self.cache.next_pass();
        self.specs.next_pass();
        if self.list_memo.len() > 100_000 {
            self.list_memo.clear();
        }
        // Paragraphs moved (blocks added or removed): labels are keyed by path, so work them out again.
        let body_now = match &self.doc.body {
            Body::Flow { blocks } => blocks.as_slice(),
            _ => &[],
        };
        let dirty_snapshot = if self.unrecorded { Dirty::Full } else { self.dirty.clone() };
        // Styles, markup visibility, page setup, or lists may have changed.
        if matches!(dirty_snapshot, Dirty::Full) {
            self.list_memo.clear();
            self.story_cache.clear();
            self.pagination_cache.endnotes = None;
        }
        let moved = !matches!(dirty_snapshot, Dirty::Clean | Dirty::Blocks { delta: 0, blocks_moved: false, .. });
        let skip_labels = if !self.labels_ready {
            false
        } else {
            match &dirty_snapshot {
                Dirty::Clean => true,
                Dirty::Blocks { labels_unchanged: true, .. } => true,
                Dirty::Blocks { first, end, cell, .. } if self.all_plain_lists => {
                    let dirty_all_plain = if let Some(cd) = cell {
                        body_now
                            .get(cd.table as usize)
                            .and_then(|b| match b {
                                Block::Table(t) => t.rows.get(cd.row as usize)?.cells.get(cd.col as usize),
                                _ => None,
                            })
                            .is_some_and(|c| blocks_all_plain_lists(&self.doc, &c.blocks, &mut self.list_memo))
                    } else {
                        let s = (*first as usize).min(body_now.len());
                        let e = (*end as usize).min(body_now.len());
                        blocks_all_plain_lists(&self.doc, &body_now[s..e], &mut self.list_memo)
                    };
                    if dirty_all_plain {
                        if moved {
                            self.last_lists.clear();
                        }
                        true
                    } else {
                        false
                    }
                }
                _ => false,
            }
        };
        let (labels_changed, labels_changed_outside_dirty) = if skip_labels {
            (false, false)
        } else if let Some(labels) = body_labels(&self.doc, &mut self.list_memo, &mut self.last_lists, moved) {
            self.labels_ready = true;
            self.all_plain_lists = self.last_lists.iter().all(Option::is_none);
            let both_empty = self.labels.is_empty() && labels.is_empty();
            let outside_unchanged = both_empty
                || match &dirty_snapshot {
                    Dirty::Blocks { first, end, delta, .. } => {
                        let old_end = (*end as i64 - *delta).max(0) as u32;
                        let new_ok = labels.iter().all(|(p, lbl)| {
                            let Some(&top) = p.0.first() else { return false };
                            if top >= *first && top < *end {
                                return true;
                            }
                            let mut old_p = p.clone();
                            if top >= *end {
                                let Ok(mapped) = u32::try_from(top as i64 - *delta) else { return false };
                                old_p.0[0] = mapped;
                            }
                            self.labels.get(&old_p) == Some(lbl)
                        });
                        new_ok
                            && self.labels.iter().all(|(p, lbl)| {
                                let Some(&top) = p.0.first() else { return false };
                                if top >= *first && top < old_end {
                                    return true;
                                }
                                let mut new_p = p.clone();
                                if top >= old_end {
                                    let Ok(mapped) = u32::try_from(top as i64 + *delta) else { return false };
                                    new_p.0[0] = mapped;
                                }
                                labels.get(&new_p) == Some(lbl)
                            })
                    }
                    _ => false,
                };
            self.labels = labels;
            (!both_empty, !outside_unchanged)
        } else {
            self.labels_ready = true;
            self.all_plain_lists = self.last_lists.iter().all(Option::is_none);
            (false, false)
        };
        let body = body_now;
        let single_section_fast = !self.unrecorded
            && self.sections.len() == 1
            && matches!(self.dirty, Dirty::Blocks { first, end, .. } if {
                let lo = (first as usize).min(body.len());
                let hi = (end as usize).saturating_add(1).min(body.len());
                body[lo..hi].iter().all(|b| !matches!(b, Block::Paragraph(p) if p.origin.get().and_then(|o| o.path(ns::W, &["pPr", "sectPr"])).is_some()))
            });
        let (sections, places) = if single_section_fast {
            (vec![self.sections[0].section.clone()], vec![None])
        } else {
            let places = crate::section_places(&self.doc);
            let sections: Vec<crate::Section> = places
                .iter()
                .map(|&place| {
                    let sect = match place {
                        Some(i) => match &body[i] {
                            Block::Paragraph(p) => p.origin.get().and_then(|o| o.path(ns::W, &["pPr", "sectPr"])),
                            _ => None,
                        },
                        None => self.doc.origin.get().and_then(|o| o.path(ns::W, &["body", "sectPr"])),
                    };
                    sect.map(crate::Section::parse).unwrap_or_default()
                })
                .collect();
            (sections, places)
        };
        let mut ranges = Vec::with_capacity(sections.len());
        let mut first = 0u32;
        for i in 0..sections.len() {
            let last = places.get(i).copied().flatten().map(|b| b as u32).unwrap_or((body.len() as u32).saturating_sub(1));
            ranges.push((first, last));
            first = last + 1;
        }
        let dirty = std::mem::replace(&mut self.dirty, Dirty::Clean);
        let dirty = if self.unrecorded {
            self.spell_dirty = SpellDirty::Full;
            Dirty::Full
        } else {
            dirty
        };
        self.unrecorded = false;
        // Blocks laid out last time can be kept when the sections are the same ones, moved at most
        // by the blocks added or removed.
        let (keep_from, keep_end, delta, cell_dirty) = match dirty {
            Dirty::Clean => (u32::MAX, u32::MAX, 0, None),
            Dirty::Blocks { first, end, delta, cell, .. } => (first, end, delta, cell),
            Dirty::Full => (0, u32::MAX, 0, None),
        };
        // The first block of a frame has all of its text.
        let frames = floats::Frames { doc: &self.doc, extras: &self.extras, story: body };
        let keep_from = if matches!(dirty, Dirty::Blocks { cell: None, .. }) { frames.start(keep_from) } else { keep_from };
        let doc_has_notes = word(&self.doc).is_some_and(|w| !w.notes.is_empty());
        let reusable = dirty != Dirty::Full
            && self.sections.len() == sections.len()
            && self.sections.iter().zip(&sections).zip(&ranges).all(|((old, new), &(f, l))| {
                let shift = |x: u32| if x >= keep_from { (x as i64 + delta).max(0) as u32 } else { x };
                old.section == *new
                    && shift(old.first).min(f) == f
                    && (old.last >= keep_from || old.last == l)
                    && (old.last < keep_from || shift(old.last) == l)
            });
        let mut old_flows: Vec<Option<SectionFlow>> =
            if reusable { std::mem::take(&mut self.sections).into_iter().map(Some).collect() } else { Vec::new() };
        let old_section_meta: Vec<(f64, usize)> =
            old_flows.iter().map(|f| f.as_ref().map_or((0.0, 0), |s| (s.flow.height, s.flow.blocks.len()))).collect();
        let mut flows = Vec::with_capacity(sections.len());
        // Pages can be kept only when the edit was to body blocks whose breaks all came out the
        // same. A header, footer or note edit clears `pagination_cache.pages` so it always repaginates.
        let body_dirty_span = match dirty {
            Dirty::Blocks { first, end, delta, .. } => Some((first, end, delta)),
            _ => None,
        };
        let mut same_pagination = reusable
            && !self.pages.is_empty()
            && !self.pagination_cache.pages.is_empty()
            && body_dirty_span.is_some_and(|span| !had_note_ref(self.note_ref_blocks.as_deref(), span));
        // Progressive opening is deliberately conservative: one flowing section whose tail can
        // be appended without changes to earlier section starts. Anything more exotic lays out whole.
        let prefix = max_blocks.filter(|_| sections.len() == 1);
        let floated: Vec<bool> = old_flows.iter().map(|f| f.as_ref().is_some_and(|f| f.flow.may_float)).collect();
        for (i, section) in sections.into_iter().enumerate() {
            let (first, last) = ranges[i];
            let last = match prefix {
                Some(max) if i == 0 => (first + max.saturating_sub(1)).min(last),
                _ => last,
            };
            let width = flow_width(&section);
            let slice = body.get(first as usize..=(last as usize).min(body.len().saturating_sub(1))).unwrap_or(&[]);
            let mut ctx = Ctx { host, measure: &mut self.measure, styles: &mut self.styles };
            let mut r = WordResolver {
                doc: &self.doc,
                extras: &self.extras,
                story: body,
                labels: &self.labels,
                label_prefix: &[],
                fields: None,
                note: None,
                grid: section.line_pitch.map(emu_px),
                page: Some(floats::PageRoom::of(&section)),
                specs: &mut self.specs,
            };
            let flow = match old_flows.get_mut(i).and_then(Option::take) {
                Some(old) if !labels_changed && delta == 0 && old.first == first && old.flow.blocks.len() == slice.len() => {
                    let (f, unchanged) = relayout_in_place(
                        &mut ctx,
                        &mut self.cache,
                        &mut r,
                        old,
                        slice,
                        first,
                        width,
                        (keep_from, keep_end),
                        cell_dirty,
                        doc_has_notes,
                    );
                    same_pagination &= unchanged;
                    f
                }
                Some(old) => {
                    let (f, unchanged) = relayout(
                        &mut ctx,
                        &mut self.cache,
                        &mut r,
                        old,
                        slice,
                        first,
                        width,
                        (keep_from, keep_end, delta),
                        &self.labels,
                        doc_has_notes,
                    );
                    same_pagination &= unchanged;
                    f
                }
                // Pagination lays each block out for the column it goes in; the first says whether
                // the section can go on under the one before.
                None if uneven(&section) => {
                    same_pagination = false;
                    let mut f = flow::layout_from(&mut ctx, &mut self.cache, &mut r, &slice[..slice.len().min(1)], &[], first, width);
                    f.may_float = text_floats::any(&f.blocks);
                    f.blocks.extend((1..slice.len() as u32).map(|k| BlockBox::Empty { path: Path::top(first + k), y: 0.0 }));
                    f
                }
                None => {
                    same_pagination = false;
                    let mut lay = |(k, b): (usize, &Block)| {
                        flow::layout_block(&mut ctx, &mut self.cache, &mut r, b, Path::top(first + k as u32), width)
                    };
                    let mut blocks: Vec<BlockBox> = slice.iter().enumerate().map(&mut lay).collect();
                    // (With something that floats, they're placed as their pages fill.)
                    let may_float = text_floats::any(&blocks);
                    let height = if may_float { 0.0 } else { flow::restack(&mut blocks, r.larger_spacing()) };
                    FlowLayout { blocks, height, may_float, ..Default::default() }
                }
            };
            flows.push(SectionFlow { section, first, last, flow });
        }
        self.sections = flows;
        // Blocks are placed another way where something floats.
        let same_floating = floated.iter().copied().eq(self.sections.iter().map(|s| s.flow.may_float));
        same_pagination &= same_floating;
        let placing = |s: &SectionFlow| (s.first, s.flow.may_float || uneven(&s.section));
        if same_pagination && self.sections.iter().any(|s| placing(s).1) {
            let sections: Vec<(u32, bool)> = self.sections.iter().map(placing).collect();
            same_pagination = !self.pagination_cache.tried_elsewhere(&sections, (keep_from.saturating_sub(1), keep_end + 1));
        }
        self.note_ref_blocks = Some(match (self.note_ref_blocks.take(), body_dirty_span) {
            (Some(mut refs), Some(span)) => {
                splice_note_ref_blocks(&mut refs, body, span);
                refs
            }
            (Some(refs), None) if dirty == Dirty::Clean => refs,
            _ => (0..body.len() as u32).filter(|&i| paginate::block_has_note_ref(&body[i as usize])).collect(),
        });
        let edited = match dirty {
            // Sections came or went, and with them headers and chapter numbers.
            _ if !reusable => None,
            Dirty::Clean => Some((0..0, 0)),
            Dirty::Blocks { first, end, delta, .. } => Some((first..end, delta)),
            Dirty::Full => None,
        };
        same_pagination &= !self.index_styles(edited);
        if same_pagination {
            if let Some(span) = body_dirty_span {
                paginate::refresh_endnote_refs(&self.doc, &mut self.pagination_cache, span);
            }
        } else {
            let dirty_hint: Option<Vec<paginate::SectionDirty>> = if reusable
                && same_floating
                && !labels_changed_outside_dirty
                && prefix.is_none()
                && matches!(dirty, Dirty::Blocks { .. })
                && old_section_meta.len() == self.sections.len()
            {
                let d_lo_body = keep_from.saturating_sub(1);
                let d_hi_body = keep_end;
                Some(
                    self.sections
                        .iter()
                        .enumerate()
                        .map(|(si, sf)| {
                            let (old_height, old_len) = old_section_meta[si];
                            let sec_delta = sf.flow.blocks.len() as isize - old_len as isize;
                            if sec_delta == 0 && (sf.last < d_lo_body || sf.first > d_hi_body) {
                                paginate::SectionDirty::Clean
                            } else {
                                let dirty_lo = d_lo_body.max(sf.first).saturating_sub(sf.first) as usize;
                                let dirty_hi = d_hi_body.saturating_add(1).min(sf.last.saturating_add(1)).saturating_sub(sf.first) as usize;
                                paginate::SectionDirty::Partial { dirty_lo, dirty_hi, delta: sec_delta, old_height }
                            }
                        })
                        .collect(),
                )
            } else {
                None
            };
            let (pages, cache) = paginate::paginate_incremental(self, host, dirty_hint.as_deref(), body_dirty_span);
            self.pages = pages;
            self.pagination_cache = cache;
            // (On opening, columns of different widths learn of what floats in them as the pages are cut.)
            self.floating = self.sections.iter().any(|s| s.flow.may_float);
            self.pagination_version += 1;
        }
    }

    /// Lays block `k` of section `si` out across a width, in its place.
    fn lay_across(&mut self, host: &mut dyn Measurer, si: usize, k: usize, width: f64) {
        let block = self.lay_block(host, si, k, width);
        let flow = &mut self.sections[si].flow;
        // (On opening, this is the first that's known of a block.)
        flow.may_float |= text_floats::any(std::slice::from_ref(&block));
        flow.blocks[k] = block;
    }

    /// Block `k` of section `si` laid out across a width.
    fn lay_block(&mut self, host: &mut dyn Measurer, si: usize, k: usize, width: f64) -> BlockBox {
        let body = match &self.doc.body {
            Body::Flow { blocks } => blocks.as_slice(),
            _ => &[],
        };
        let SectionFlow { section, first, .. } = &self.sections[si];
        let mut ctx = Ctx { host, measure: &mut self.measure, styles: &mut self.styles };
        let mut r = WordResolver {
            doc: &self.doc,
            extras: &self.extras,
            story: body,
            labels: &self.labels,
            label_prefix: &[],
            fields: None,
            note: None,
            grid: section.line_pitch.map(emu_px),
            page: Some(floats::PageRoom::of(section)),
            specs: &mut self.specs,
        };
        let at = *first + k as u32;
        flow::layout_block(&mut ctx, &mut self.cache, &mut r, &body[at as usize], Path::top(at), width)
    }

    /// See [`WordView::revision`]'s field.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Replaces the marks in set `set`.
    pub fn set_marks(&mut self, set: &str, marks: Vec<(String, Pos, Pos)>) {
        let blocks = self.blocks(StoryId::Body);
        let kept: Vec<Mark> = marks
            .into_iter()
            .filter(|(_, from, to)| from <= to && mark_pos_valid(blocks, from) && mark_pos_valid(blocks, to))
            .map(|(id, from, to)| Mark { set: set.to_string(), id, from, to, cached: None })
            .collect();
        self.marks.retain(|m| m.set != set);
        self.marks.extend(kept);
        self.marks_version += 1;
    }

    /// Incrementally updates marks in set `set`: drops marks whose top-level block falls in
    /// `from..old_end` (or whose id is in `remove_ids`), shifts surviving marks at top-level block
    /// `>= old_end` by `+delta`, and appends `marks`.
    pub fn patch_marks(&mut self, set: &str, from: u32, old_end: u32, delta: i64, remove_ids: &[String], marks: Vec<(String, Pos, Pos)>) {
        let remove_set: Option<std::collections::HashSet<&str>> =
            (!remove_ids.is_empty()).then(|| remove_ids.iter().map(String::as_str).collect());
        let has_range = from < old_end || delta != 0;
        if has_range || remove_set.is_some() {
            let mut next = Vec::with_capacity(self.marks.len() + marks.len());
            for mut m in std::mem::take(&mut self.marks) {
                if m.set != set {
                    next.push(m);
                    continue;
                }
                if let Some(ref ids) = remove_set {
                    if ids.contains(m.id.as_str()) {
                        continue;
                    }
                }
                if has_range {
                    let Some(&b_from) = m.from.path.0.first() else { continue };
                    let Some(&b_to) = m.to.path.0.first() else { continue };
                    if from < old_end && b_from < old_end && b_to >= from {
                        continue;
                    }
                    if delta != 0 {
                        if b_from >= old_end {
                            let shifted = b_from as i64 + delta;
                            if shifted < 0 || shifted > u32::MAX as i64 {
                                continue;
                            }
                            m.from.path.0[0] = shifted as u32;
                            m.cached = None;
                        }
                        if b_to >= old_end {
                            let shifted = b_to as i64 + delta;
                            if shifted < 0 || shifted > u32::MAX as i64 {
                                continue;
                            }
                            m.to.path.0[0] = shifted as u32;
                            m.cached = None;
                        }
                    }
                }
                next.push(m);
            }
            self.marks = next;
        }
        let blocks = self.blocks(StoryId::Body);
        let kept: Vec<Mark> = marks
            .into_iter()
            .filter(|(_, from, to)| from <= to && mark_pos_valid(blocks, from) && mark_pos_valid(blocks, to))
            .map(|(id, from, to)| Mark { set: set.to_string(), id, from, to, cached: None })
            .collect();
        self.marks.extend(kept);
        self.marks_version += 1;
    }

    /// Peeks what changed in the body since [`WordView::ack_spell_dirty`] was last called.
    /// Does not clear the dirty state so an aborted async check never loses earlier edits.
    pub fn spell_delta(&self) -> SpellDelta {
        let block_count = self.body_block_count() as u32;
        if self.unrecorded {
            return SpellDelta::Full { block_count };
        }
        match self.spell_dirty {
            SpellDirty::Clean => SpellDelta::Clean { block_count },
            SpellDirty::Full => SpellDelta::Full { block_count },
            SpellDirty::Blocks { first, end, delta } => {
                let old_end = end as i64 - delta;
                if first > block_count || end > block_count || old_end < first as i64 || old_end > u32::MAX as i64 {
                    SpellDelta::Full { block_count }
                } else {
                    SpellDelta::Blocks { first, end, old_end: old_end as u32, delta, block_count }
                }
            }
        }
    }

    /// Marks the body as clean for spellchecking, once the caller commits its check results.
    pub fn ack_spell_dirty(&mut self) {
        if !self.unrecorded {
            self.spell_dirty = SpellDirty::Clean;
        }
    }

    /// Extracts `(path, flat_text)` for all body paragraphs inside top-level blocks `from..to`.
    pub fn paragraphs_in_blocks(&self, from: u32, to: u32) -> Vec<(Vec<u32>, String)> {
        let blocks = self.blocks(StoryId::Body);
        let lo = (from as usize).min(blocks.len());
        let hi = (to as usize).min(blocks.len());
        if lo >= hi {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(hi - lo);
        let mut prefix = Vec::with_capacity(4);
        collect_paragraphs(&blocks[lo..hi], &mut prefix, lo as u32, &mut out);
        out
    }

    /// Top-level body block range `[start, end)` visible on pages `from_page..=to_page` (0-based).
    pub fn page_block_range(&self, from_page: usize, to_page: usize) -> Option<(u32, u32)> {
        if self.pages.is_empty() || from_page > to_page || from_page >= self.pages.len() {
            return None;
        }
        let lo_page = from_page;
        let hi_page = to_page.min(self.pages.len() - 1);
        let mut min_block = u32::MAX;
        let mut max_block = 0u32;
        let mut found = false;
        for p in self.pages[lo_page..=hi_page].iter().flat_map(Page::parts) {
            // Skip notes-only continuation pages that carry no body slice.
            if p.bottom <= p.top + 0.01 {
                continue;
            }
            let Some(sf) = self.sections.get(p.section) else { continue };
            let boxes = &sf.flow.blocks;
            if boxes.is_empty() {
                continue;
            }
            // Binary search for blocks intersecting `[p.top, p.bottom)`.
            let start = boxes.partition_point(|b| b.bottom_y() <= p.top + 0.01);
            let end = boxes.partition_point(|b| b.top_y() < p.bottom - 0.01);
            if start >= end || start >= boxes.len() {
                continue;
            }
            let b_start = sf.first + start as u32;
            let b_end = sf.first + end.min(boxes.len()) as u32;
            min_block = min_block.min(b_start);
            max_block = max_block.max(b_end);
            found = true;
        }
        found.then_some((min_block, max_block.min(self.body_block_count() as u32)))
    }

    /// Body paragraphs that break across pages, for the layout check: each one's path, how many
    /// of its lines are on each page it's on, `(page, lines)` in page order, and whether all of
    /// it fits in the body of the page its second part is on. A part of one line is a widow (at
    /// the top of a page) or an orphan (at the bottom).
    pub fn split_paragraphs(&self) -> Vec<SplitParagraph> {
        // Each paragraph met, with its height.
        let mut met: Vec<(SplitParagraph, f64)> = Vec::new();
        for (index, p) in self.pages.iter().enumerate().flat_map(|(i, p)| p.parts().map(move |part| (i, part))) {
            if p.bottom <= p.top + 0.01 {
                continue;
            }
            let Some(sf) = self.sections.get(p.section) else { continue };
            let boxes = &sf.flow.blocks;
            let start = boxes.partition_point(|b| b.bottom_y() <= p.top + 0.01);
            let end = boxes.partition_point(|b| b.top_y() < p.bottom - 0.01).max(start);
            for b in &boxes[start..end] {
                let BlockBox::Para(para) = b else { continue };
                let lines = para
                    .layout
                    .lines
                    .iter()
                    .filter(|l| {
                        let middle = para.y + l.top + l.height / 2.0;
                        middle >= p.top && middle < p.bottom
                    })
                    .count();
                if lines == 0 {
                    continue;
                }
                match met.last_mut() {
                    // Columns of one page are one part.
                    Some((split, _)) if split.path == para.path && split.pages.last().is_some_and(|l| l.0 == index) => {
                        split.pages.last_mut().unwrap().1 += lines;
                    }
                    Some((split, _)) if split.path == para.path => split.pages.push((index, lines)),
                    _ => {
                        let height = para.layout.lines.last().map_or(0.0, |l| l.top + l.height);
                        met.push((SplitParagraph { path: para.path.clone(), pages: vec![(index, lines)], fits: false }, height));
                    }
                }
            }
        }
        met.into_iter()
            .filter(|(split, _)| split.pages.len() > 1)
            .map(|(mut split, height)| {
                let page = &self.pages[split.pages[1].0];
                split.fits = height <= page.notes_bottom - page.body_y - 0.5;
                split
            })
            .collect()
    }

    /// A font finished loading: measure everything again.
    pub fn fonts_changed(&mut self) {
        self.measure.clear();
        self.drawn = Default::default();
        self.cache.clear();
        self.specs.clear();
        self.story_cache.clear();
        self.pagination_cache.pages.clear();
        self.pagination_cache.endnotes = None;
        self.dirty = Dirty::Full;
        self.stale = true;
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    pub fn page_size(&self, page: usize) -> (f64, f64) {
        self.pages.get(page).map(|p| (p.width, p.height)).unwrap_or((794.0, 1123.0))
    }

    /// Every page's size, for the host to place pages before drawing any.
    pub fn page_sizes(&self) -> Vec<(f64, f64)> {
        self.pages.iter().map(|p| (display::r(p.width), display::r(p.height))).collect()
    }

    /// Cached height of a header or footer story at `width`, laid out once per `(story, width)`
    /// and reused across body edits and repaginations.
    pub(crate) fn story_height_cached(&mut self, host: &mut dyn Measurer, story: Option<usize>, si: usize) -> f64 {
        let Some(i) = story else { return 0.0 };
        let key = self.story_key(i, si);
        let tick = self.story_cache.next_tick();
        if let Some(entry) = self.story_cache.headers.get_mut(&key) {
            entry.last_used = tick;
            return entry.height;
        }
        #[cfg(test)]
        {
            self.story_cache.header_misses += 1;
        }
        let Some((flow, dynamic)) = self.lay_story(host, i, si, ANY_PAGE) else { return 0.0 };
        let height = flow.height;
        let static_flow = (!dynamic).then(|| std::sync::Arc::new(flow));
        self.story_cache.insert_header(key, height, static_flow);
        height
    }

    /// How high a header or footer is on a page made of `parts` ([`Self::style_refs`]).
    pub(crate) fn story_height_on(
        &mut self,
        host: &mut dyn Measurer,
        story: Option<usize>,
        si: usize,
        parts: &[PagePart],
        placed: usize,
    ) -> f64 {
        let Some(i) = story.filter(|&i| self.style_index.has(i)) else { return self.story_height_cached(host, story, si) };
        let styles = self.style_refs(i, parts, placed);
        let mut h = fingerprint::Fnv::default();
        std::hash::Hash::hash(&(&styles, self.story_key(i, si)), &mut h);
        let key = (i, std::hash::Hasher::finish(&h));
        let tick = self.story_cache.next_tick();
        if let Some(entry) = self.story_cache.headers.get_mut(&key) {
            entry.last_used = tick;
            return entry.height;
        }
        let fields = PageFields { styles: &styles, ..ANY_PAGE };
        let height = self.lay_story(host, i, si, fields).map_or(0.0, |(flow, _)| flow.height);
        self.story_cache.insert_header(key, height, None);
        height
    }

    /// Lays out a header or footer with its fields as given. Says whether it has any.
    fn lay_story(&mut self, host: &mut dyn Measurer, story: usize, si: usize, fields: PageFields) -> Option<(FlowLayout, bool)> {
        let (flow, dynamic) = self.lay_story_at(host, story, si, fields, 0.0)?;
        // Where a footer's text starts, and so what's placed on the page is to it, depends on its height.
        let footer = word(&self.doc)?.headers.get(story)?.kind == StoryKind::Footer;
        if footer && text_floats::any(&flow.blocks) {
            return self.lay_story_at(host, story, si, fields, flow.height);
        }
        Some((flow, dynamic))
    }

    fn lay_story_at(
        &mut self,
        host: &mut dyn Measurer,
        story: usize,
        si: usize,
        fields: PageFields,
        height: f64,
    ) -> Option<(FlowLayout, bool)> {
        let (width, room) = self.story_room(story, si, height);
        let WordView { doc, extras, measure, styles, cache, specs, .. } = self;
        let blocks = word(doc)?.headers.get(story)?.blocks.as_slice();
        let labels = HashMap::new();
        let mut ctx = Ctx { host, measure, styles };
        let mut r = WordResolver {
            doc,
            extras,
            story: blocks,
            labels: &labels,
            label_prefix: &[],
            fields: Some(fields),
            note: None,
            grid: None,
            page: Some(room),
            specs,
        };
        Some((flow::layout(&mut ctx, cache, &mut r, blocks, &[], width), blocks_have_page_fields(blocks)))
    }

    /// The number a page shows and how it's written: counted through the document, except where a
    /// section starts its own.
    pub(crate) fn page_shown(&self, page: usize) -> (u32, &'static str) {
        let p = &self.pages[page.min(self.pages.len() - 1)];
        let format = self.sections[p.section].section.page_format.as_deref().unwrap_or("decimal");
        (p.shown, crate::numbering::FORMATS.into_iter().find(|f| *f == format).unwrap_or("decimal"))
    }

    /// The width of a header or footer in section `si`, `height` tall, and the page around it, for drawings
    /// placed from its edges.
    fn story_room(&self, story: usize, si: usize, height: f64) -> (f64, floats::PageRoom) {
        let section = &self.sections[si].section;
        let footer = word(&self.doc).and_then(|w| w.headers.get(story)).is_some_and(|s| s.kind == StoryKind::Footer);
        let bottom = emu_px(section.page_height) - emu_px(section.footer);
        let top = if footer { bottom - height } else { emu_px(section.header) };
        let room = floats::PageRoom { columns: false, story: Some(top), ..floats::PageRoom::of(section) };
        (emu_px(section.text_width()).max(24.0), room)
    }

    /// What a header or footer's layout is kept by: sections with the same margins share it.
    fn story_key(&self, story: usize, si: usize) -> (usize, u64) {
        let (width, room) = self.story_room(story, si, 0.0);
        let mut h = office_engine::Fnv::default();
        std::hash::Hash::hash(&(width.to_bits(), room.key()), &mut h);
        (story, std::hash::Hasher::finish(&h))
    }

    /// What fields show on a page: in header or footer `story`, or the body.
    fn shown_on(&self, page: usize, story: Option<usize>) -> Shown {
        let (number, format) = self.page_shown(page);
        let section = self.pages[page.min(self.pages.len() - 1)].section;
        // Pages are in the order of their sections.
        let from = self.pages.partition_point(|p| p.last_part().section < section);
        let to = self.pages.partition_point(|p| p.section <= section);
        Shown {
            number,
            pages: self.pages.iter().filter(|p| !p.blank).count() as u32,
            section_pages: self.pages[from..to].iter().filter(|p| !p.blank).count() as u32,
            format,
            chapter: self.chapter(page).unwrap_or_default(),
            styles: story
                .filter(|&s| self.style_index.has(s))
                .map(|s| self.style_refs(s, &self.pages[page.min(self.pages.len() - 1)].parts().collect::<Vec<_>>(), usize::MAX))
                .unwrap_or_default(),
        }
    }

    /// A header or footer laid out for a page (its fields show that page's number).
    /// Static headers/footers (no page fields) reuse the cached `FlowLayout` across all pages.
    pub(crate) fn story_flow(&mut self, host: &mut dyn Measurer, story: usize, page: usize) -> Option<std::sync::Arc<FlowLayout>> {
        let si = self.pages.get(page)?.section;
        let key = self.story_key(story, si);
        let tick = self.story_cache.next_tick();
        if let Some(entry) = self.story_cache.headers.get_mut(&key) {
            entry.last_used = tick;
            if let Some(ref flow) = entry.static_flow {
                return Some(flow.clone());
            }
        }
        let shown = self.shown_on(page, Some(story));
        let (flow, dynamic) = self.lay_story(host, story, si, shown.fields())?;
        let flow = std::sync::Arc::new(flow);
        if !dynamic {
            self.story_cache.insert_header(key, flow.height, Some(flow.clone()));
        }
        Some(flow)
    }

    /// A note laid out across `widths`: where in its flow each one starts, as it goes on from one column to
    /// the next, and how wide that is.
    pub(crate) fn note_across(
        &mut self,
        host: &mut dyn Measurer,
        note: usize,
        widths: &[(f64, f64)],
    ) -> Option<std::sync::Arc<CachedNote>> {
        let (first, more) = widths.split_first()?;
        let mut h = fingerprint::Fnv::default();
        widths.iter().for_each(|w| std::hash::Hash::hash(&(w.0.to_bits(), w.1.to_bits()), &mut h));
        let key = (note, std::hash::Hasher::finish(&h));
        let tick = self.story_cache.next_tick();
        if let Some((cached, last_used)) = self.story_cache.notes.get_mut(&key) {
            *last_used = tick;
            return Some(cached.clone());
        }
        #[cfg(test)]
        {
            self.story_cache.note_misses += 1;
        }
        let WordView { doc, extras, measure, styles, cache, specs, .. } = self;
        let n = word(doc)?.notes.get(note)?;
        let blocks = n.blocks.as_slice();
        let labels = HashMap::new();
        let mut ctx = Ctx { host, measure, styles };
        let mut r = WordResolver {
            doc,
            extras,
            story: blocks,
            labels: &labels,
            label_prefix: &[],
            fields: None,
            note: Some((&n.id, n.kind)),
            grid: None,
            page: None,
            specs,
        };
        let mut flow = flow::layout(&mut ctx, cache, &mut r, blocks, &[], first.1);
        for &(from, width) in more {
            // The line it goes on with, and the blocks after it.
            let Some(mut k) = flow.blocks.iter().position(|b| b.bottom_y() > from + 0.01) else { break };
            if flow.blocks[k].top_y() < from - 0.01 {
                if let BlockBox::Para(p) = &mut flow.blocks[k] {
                    if let Some(line) = p.layout.lines.iter().position(|l| p.y + l.top > from - 0.01) {
                        text_floats::go_on(&mut ctx, cache, p, line, false, from, (width, 0.0), &[]);
                    }
                }
                k += 1;
            }
            for i in k..flow.blocks.len() {
                flow.blocks[i] = flow::layout_block(&mut ctx, cache, &mut r, &blocks[i], Path::top(i as u32), width);
                text_floats::place(&mut ctx, cache, &mut flow.blocks, i, None, r.larger_spacing(), &[], None, width);
            }
            flow.height = text_floats::height(&flow.blocks);
        }
        let lines = units::note_flow_lines(&flow);
        let cached = std::sync::Arc::new(CachedNote { flow, lines });
        self.story_cache.insert_note(key, cached.clone());
        Some(cached)
    }

    /// A note laid out in one column.
    pub(crate) fn note_cached(&mut self, host: &mut dyn Measurer, note: usize, width: f64) -> Option<std::sync::Arc<CachedNote>> {
        self.note_across(host, note, &[(0.0, width)])
    }

    /// A note as it's shown up to `page`, or up to the last page it's on.
    pub(crate) fn note_shown(&mut self, host: &mut dyn Measurer, note: usize, page: Option<usize>) -> Option<std::sync::Arc<CachedNote>> {
        let on = |p: &Page| p.footnotes.iter().chain(&p.endnotes).any(|s| s.note == note);
        let page = page.or_else(|| self.pages.iter().rposition(on))?;
        let widths = note_widths(self.pages.get(..=page)?, &[], note);
        self.note_across(host, note, &widths)
    }

    /// Draws a stack of notes one after another from its top down, under a separator line: a
    /// short one, or one across the column when the first continues a note from the page before.
    fn paint_notes(&mut self, host: &mut dyn Measurer, page: usize, stack: &NoteStack, out: &mut Vec<Item>) {
        let Some(first) = stack.notes.first() else { return };
        let (x, width, mut y) = (stack.x, stack.width, stack.y);
        let flows: Vec<(NoteSlice, std::sync::Arc<CachedNote>)> =
            stack.notes.iter().filter_map(|&s| Some((s, self.note_shown(host, s.note, Some(page))?))).collect();
        if stack.line {
            let y = display::r(y - NOTE_SEPARATOR / 2.0);
            let w = if first.top > 0.01 { width } else { (width / 3.0).min(192.0) };
            let (x1, x2) = (display::r(x), display::r(x + w));
            out.push(Item::Line { x1, y1: y, x2, y2: y, color: "#000000".into(), w: 0.75, dash: "solid" });
        }
        let links = |_: &Path, _: u32| None;
        let shown = self.shown_on(page, None);
        let fields = shown.fields();
        let WordView { doc, measure, styles, specs, extras, cache, boxes, drawn, .. } = self;
        for (slice, cached) in flows {
            let blocks = word(doc).and_then(|w| w.notes.get(slice.note)).map(|n| n.blocks.as_slice()).unwrap_or(&[]);
            let mut shapes = drawings::Shapes::new(doc, extras, cache, specs, boxes, drawn, page, fields);
            let mut objects = PageObjects { doc, story: StoryId::Note(slice.note), part: None, shapes: &mut shapes };
            let mut ctx = Ctx { host, measure, styles };
            display::paint_flow(
                &mut ctx,
                &cached.flow,
                x,
                y - slice.top,
                (slice.top, slice.bottom),
                &mut display::Sink { objects: &mut objects, links: &links, out },
            );
            if !specs.hide_markup {
                change_bars(blocks, &cached.flow, x - 12.0, y - slice.top, (slice.top, slice.bottom), out);
            }
            y += slice.bottom - slice.top;
        }
    }

    /// Where a header or footer's flow sits on its page: its top left.
    pub(crate) fn story_origin(&self, page: usize, story: usize, height: f64) -> (f64, f64) {
        let p = &self.pages[page];
        let s = &self.sections[p.section].section;
        let kind = word(&self.doc).and_then(|w| w.headers.get(story)).map(|s| s.kind).unwrap_or(StoryKind::Header);
        let x = p.body_x;
        match kind {
            StoryKind::Header => (x, emu_px(s.header)),
            StoryKind::Footer => (x, p.height - emu_px(s.footer) - height),
        }
    }

    // ---- drawing ----

    /// Draws a page.
    pub fn paint(&mut self, host: &mut dyn Measurer, page: usize) -> PagePaint {
        self.layout(host);
        let Some(p) = self.pages.get(page).cloned() else { return PagePaint { width: 0.0, height: 0.0, items: Vec::new() } };
        let mut items = Vec::new();
        let editing_story = matches!(self.story, StoryId::Story(_));
        let section = &self.sections[p.section].section.clone();
        let shown = self.shown_on(page, None);
        // Headers and footers, dimmed while the body is edited, as Word shows them.
        for story in [p.header, p.footer].into_iter().flatten() {
            let Some(flow) = self.story_flow(host, story, page) else { continue };
            let (x, y) = self.story_origin(page, story, flow.height);
            let mut out = Vec::new();
            let links = |_: &Path, _: u32| None;
            // (Asked for by its boxes too, which the flow doesn't hold.)
            let shown = self.shown_on(page, Some(story));
            let fields = shown.fields();
            let WordView { doc, extras, cache, specs, boxes, drawn, measure, styles, .. } = &mut *self;
            let mut shapes = drawings::Shapes::new(doc, extras, cache, specs, boxes, drawn, page, fields);
            let mut ctx = Ctx { host, measure, styles };
            let blocks = word(doc).and_then(|w| w.headers.get(story)).map_or(&[][..], |s| &s.blocks);
            let mut floating = drawings::Floating::new(&mut shapes, &p, section, None, StoryId::Story(story));
            floating.collect(&mut ctx, blocks, &flow, (x, y), (f64::MIN, f64::MAX));
            let (behind, over) = floating.layers();
            out.extend(behind);
            let mut objects = PageObjects { doc, story: StoryId::Story(story), part: None, shapes: &mut shapes };
            display::paint_flow(
                &mut ctx,
                &flow,
                x,
                y,
                (f64::MIN, f64::MAX),
                &mut display::Sink { objects: &mut objects, links: &links, out: &mut out },
            );
            out.extend(over);
            if !self.specs.hide_markup {
                change_bars(self.blocks(StoryId::Story(story)), &flow, x - 12.0, y, (f64::MIN, f64::MAX), &mut out);
            }
            items.push(Item::Group {
                x: 0.0,
                y: 0.0,
                w: p.width,
                h: p.height,
                rot: 0.0,
                fh: false,
                fv: false,
                clip: false,
                id: Some(if editing_story { "hf".into() } else { "hf-dim".into() }),
                items: out,
            });
        }
        let hide_markup = self.specs.hide_markup;
        let fields = shown.fields();
        let WordView { doc, extras, cache, specs, boxes, drawn, measure, styles, sections, .. } = &mut *self;
        let blocks = match &doc.body {
            Body::Flow { blocks } => blocks.as_slice(),
            _ => &[],
        };
        let links = |path: &Path, offset: u32| link_at(blocks, path, offset);
        let mut ctx = Ctx { host, measure, styles };
        let mut shapes = drawings::Shapes::new(doc, extras, cache, specs, boxes, drawn, page, fields);
        let mut foreground = Vec::new();
        for part in p.parts() {
            let sf = &sections[part.section];
            let mut floating = drawings::Floating::new(&mut shapes, &p, &sf.section, Some(&part), StoryId::Body);
            floating.collect(&mut ctx, blocks, &sf.flow, (part.body_x, part.body_y - part.top), (part.top, part.bottom));
            if let Some((y, height)) = part.repeat {
                floating.collect(&mut ctx, blocks, &sf.flow, (part.body_x, part.body_y - height - y), (y, y + height));
            }
            let (behind, over) = floating.layers();
            items.extend(behind);
            foreground.extend(over);
            let mut objects = PageObjects { doc, story: StoryId::Body, part: None, shapes: &mut shapes };
            if let Some((y, height)) = part.repeat {
                // (Not the flow: a table that floats anchored to this one shows only once.)
                let at = sf.flow.blocks.partition_point(|b| b.bottom_y() <= y + 0.01);
                if let Some(BlockBox::Table(t)) =
                    sf.flow.blocks[at..].iter().find(|b| b.top_y() + 0.01 >= y && !matches!(b, BlockBox::Table(t) if t.anchor.is_some()))
                {
                    let mut sink = display::Sink { objects: &mut objects, links: &links, out: &mut items };
                    match t.head_at(part.top - t.y) {
                        Some(head) => display::paint_table(&mut ctx, head, part.body_x, part.body_y - height, (0.0, height), &mut sink),
                        None => display::paint_table(&mut ctx, t, part.body_x, part.body_y - height - y, (y, y + height), &mut sink),
                    }
                }
            }
            display::paint_flow(
                &mut ctx,
                &sf.flow,
                part.body_x,
                part.body_y - part.top,
                (part.top, part.bottom),
                &mut display::Sink { objects: &mut objects, links: &links, out: &mut items },
            );
            if !hide_markup {
                // Word's change bars: a line in the margin beside each line with a tracked change.
                change_bars(blocks, &sf.flow, part.body_x - 12.0, part.body_y - part.top, (part.top, part.bottom), &mut items);
            }
        }
        self.paint_column_lines(&p, &mut items);
        items.extend(foreground);
        self.paint_line_numbers(host, page, &mut items);
        for stack in note_stacks(&p) {
            self.paint_notes(host, page, &stack, &mut items);
        }
        if let Some((lines, front)) = self.page_borders(page) {
            if front {
                items.extend(lines);
            } else {
                items.splice(0..0, lines);
            }
        }
        PagePaint { width: display::r(p.width), height: display::r(p.height), items }
    }

    /// Draws the lines between columns of text (`w:sep`): in the middle of the space between two
    /// columns, as tall as the longest column of that section on the page.
    fn paint_column_lines(&self, p: &Page, out: &mut Vec<Item>) {
        if p.more.is_empty() {
            return;
        }
        let parts: Vec<PagePart> = p.parts().collect();
        for (i, part) in parts.iter().enumerate() {
            let section = &self.sections[part.section].section;
            if part.column == 0 || !section.column_line {
                continue;
            }
            let boxes = section.column_boxes();
            let (Some(&one), Some(&next)) = (boxes.get(part.column as usize - 1), boxes.get(part.column as usize)) else { continue };
            let (left, right) = if section.rtl { (next, one) } else { (one, next) };
            let x = emu_px(section.margin_left) + (emu_px(left.0) + emu_px(left.1) + emu_px(right.0)) / 2.0;
            // The columns beside it: those of its section starting where it does.
            let row = parts[..=i].iter().rev().take_while(|q| q.section == part.section && (q.band() - part.band()).abs() < 0.01);
            let height = row
                .chain(parts[i + 1..].iter().take_while(|q| q.section == part.section && q.column > part.column))
                .map(|q| q.content_bottom - q.top + q.body_y - q.band())
                .fold(0.0, f64::max);
            if height <= 0.0 {
                continue;
            }
            let (x, y) = (display::r(x), display::r(part.band()));
            out.push(Item::Line { x1: x, y1: y, x2: x, y2: display::r(y + height), color: "#000000".into(), w: 0.75, dash: "solid" });
        }
    }

    /// The flow y of the baseline of each line Word numbers in a part of a page: the body's
    /// paragraphs' lines, not those in tables or of paragraphs that turn numbering off.
    fn numbered_lines(&self, part: &PagePart) -> Vec<f64> {
        fn walk(flow: &FlowLayout, dy: f64, rows: (f64, f64), out: &mut Vec<f64>) {
            let start = flow.blocks.partition_point(|b| dy + b.bottom_y() <= rows.0 + 0.01);
            for b in flow.blocks[start..].iter().take_while(|b| dy + b.top_y() < rows.1 - 0.01) {
                match b {
                    BlockBox::Para(p) if !p.keep.uncounted && !p.spec.floats => {
                        let tops = p.layout.lines.iter().map(|l| (dy + p.y + l.top, l.baseline));
                        out.extend(tops.filter(|(top, _)| *top >= rows.0 - 0.01 && *top < rows.1 - 0.01).map(|(top, base)| top + base));
                    }
                    BlockBox::Preview { y, flow, .. } => walk(flow, dy + y, rows, out),
                    _ => {}
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.sections[part.section].flow, 0.0, (part.top, part.bottom), &mut out);
        out
    }

    /// The first number of each part of each page, counted through the pages before.
    fn line_starts(&mut self) -> &[Vec<u32>] {
        let key = (self.pagination_version, self.revision);
        if self.line_starts.as_ref().is_none_or(|(k, _)| *k != key) {
            let mut per_section = vec![0u32; self.sections.len()];
            let mut in_document = 0u32;
            let mut starts = Vec::with_capacity(self.pages.len());
            for page in &self.pages {
                let mut on_page = 0u32;
                let mut parts = Vec::new();
                for part in page.parts() {
                    let Some(n) = self.sections[part.section].section.line_numbers else {
                        parts.push(0);
                        continue;
                    };
                    let before = match n.restart {
                        crate::sections::LineRestart::Page => on_page,
                        crate::sections::LineRestart::Section => per_section[part.section],
                        crate::sections::LineRestart::Never => in_document,
                    };
                    parts.push(n.first + before);
                    let count = self.numbered_lines(&part).len() as u32;
                    on_page += count;
                    per_section[part.section] += count;
                    in_document += count;
                }
                starts.push(parts);
            }
            self.line_starts = Some((key, starts));
        }
        self.line_starts.as_ref().map_or(&[], |(_, s)| s.as_slice())
    }

    /// Numbers beside the lines of the page's sections that number them (`w:lnNumType`).
    fn paint_line_numbers(&mut self, host: &mut dyn Measurer, page: usize, out: &mut Vec<Item>) {
        let Some(p) = self.pages.get(page) else { return };
        let parts: Vec<PagePart> = p.parts().filter(|part| self.sections[part.section].section.line_numbers.is_some()).collect();
        if parts.is_empty() {
            return;
        }
        // Counted from the document's start only when some section needs it.
        let counted = self.sections.iter().any(|s| s.section.line_numbers.is_some_and(|n| n.restart != crate::sections::LineRestart::Page));
        let starts: Vec<u32> = if counted { self.line_starts().get(page).cloned().unwrap_or_default() } else { Vec::new() };
        let all: Vec<PagePart> = self.pages[page].parts().collect();
        let mut ctx = Ctx { host, measure: &mut self.measure, styles: &mut self.styles };
        let style = resolve::line_number_style(&self.doc, &mut ctx);
        let mut on_page = 0u32;
        for part in parts {
            let Some(n) = self.sections[part.section].section.line_numbers else { continue };
            let lines = self.numbered_lines(&part);
            let k = all.iter().position(|q| *q == part).unwrap_or(0);
            let first = match n.restart {
                crate::sections::LineRestart::Page => n.first + on_page,
                _ => starts.get(k).copied().unwrap_or(n.first),
            };
            on_page += lines.len() as u32;
            // Word's automatic distance: a quarter inch, or 0.13 inch where text is in columns.
            let auto = if self.sections[part.section].section.column_boxes().len() > 1 { 12.48 } else { 24.0 };
            let gap = n.distance.map_or(auto, emu_px);
            let mut ctx = Ctx { host, measure: &mut self.measure, styles: &mut self.styles };
            for (j, baseline) in lines.into_iter().enumerate() {
                let number = first + j as u32;
                if !number.is_multiple_of(n.count_by) {
                    continue;
                }
                let text = number.to_string();
                let w = ctx.width(style, &text);
                out.push(Item::Text {
                    x: display::r(part.body_x - gap - w),
                    y: display::r(part.body_y - part.top + baseline),
                    w: display::r(w),
                    s: style.0,
                    text,
                    ws: 0.0,
                    link: None,
                    rtl: false,
                });
            }
        }
    }

    /// The lines around a page (`w:pgBorders`), and whether they go over the text.
    fn page_borders(&self, page: usize) -> Option<(Vec<Item>, bool)> {
        let p = self.pages.get(page).filter(|p| !p.blank)?;
        let section = &self.sections.get(p.section)?.section;
        let el = section.page_borders.as_deref()?;
        let first = page == 0 || self.pages[page - 1].section != p.section;
        match el.attr_ns(ns::W, "display") {
            Some("firstPage") if !first => return None,
            Some("notFirstPage") if first => return None,
            _ => {}
        }
        let from_page = el.attr_ns(ns::W, "offsetFrom") == Some("page");
        // Top, right, bottom and left: the page's edge, the way in from it, and the margin.
        let sides = [
            ("top", 0.0, 1.0, section.margin_top),
            ("right", p.width, -1.0, section.margin_right),
            ("bottom", p.height, -1.0, section.margin_bottom),
            ("left", 0.0, 1.0, section.margin_left),
        ];
        // Each side's line, and where its middle is.
        let mut lines: [Option<flow::BorderLine>; 4] = [None, None, None, None];
        let mut art = [None, None, None, None];
        let mut at = [0.0; 4];
        for (i, (name, edge, inward, margin)) in sides.into_iter().enumerate() {
            let b = el.child(ns::W, name);
            lines[i] = b.and_then(|b| resolve::border_line(&extras::Border::read(b)));
            if let Some(b) = b {
                let (named, own) = (extras::art(b).map(|a| a.0), extras::own_art(b).map(|id| self.border_picture(id?)));
                if named.is_some() || own.iter().any(Option::is_some) {
                    // (Its corners can be pictures when it's lines itself.)
                    let color = lines[i].as_ref().map_or_else(|| "#000000".into(), |l| l.color.clone());
                    let size = extras::art_size(b);
                    if named.is_some() || own[0].is_some() {
                        lines[i] = Some(flow::BorderLine { width: size, color: color.clone(), style: "solid" });
                    }
                    art[i] = Some(border_art::Art { name: named.unwrap_or_default().to_string(), size, color, own });
                }
            }
            let points = b.filter(|_| lines[i].is_some()).and_then(|b| extras::border_number(b, "space"));
            let space = points.unwrap_or(0.0).clamp(0.0, 31.0) * 96.0 / 72.0 + lines[i].as_ref().map_or(0.0, |l| l.width / 2.0);
            at[i] = edge + inward * if from_page { space } else { emu_px(margin) - space };
        }
        // Lines across reach the outer edges of the lines down, and those of the lines across, so
        // the corners meet.
        let half = |i: usize| lines[i].as_ref().map_or(0.0, |l| l.width / 2.0);
        let (x0, x1, y0, y1) = (at[3] - half(3), at[1] + half(1), at[0] - half(0), at[2] + half(2));
        let mut out = Vec::new();
        if art.iter().any(Option::is_some) {
            match on_demand::border_art(&art, (x0, y0, x1, y1)) {
                Some(items) => out = items,
                None => {
                    art = [None, None, None, None];
                    lines.iter_mut().flatten().for_each(|l| l.width = l.width.min(4.0));
                }
            }
        }
        let lined = |a: &border_art::Art| a.name.is_empty() && a.own[0].is_none();
        for (i, l) in lines.iter().enumerate().filter(|(i, _)| art[*i].as_ref().is_none_or(lined)) {
            let Some(l) = l else { continue };
            let (x1, y1, x2, y2) = if i % 2 == 0 { (x0, at[i], x1, at[i]) } else { (at[i], y0, at[i], y1) };
            let side = if matches!(i, 0 | 3) { Out::Back } else { Out::On };
            let corners = if i % 2 == 0 { [3, 1] } else { [0, 2] }.map(|i| lines[i].is_some());
            borders::draw(l, (x1, y1, x2, y2), side, corners, &mut out);
        }
        Some((out, el.attr_ns(ns::W, "zOrder") != Some("back")))
    }

    /// A picture of the document's own that a page's border is made of, by its relationship: its file, and
    /// how many times as wide as high it is.
    fn border_picture(&self, id: &str) -> Option<(String, f64)> {
        let pkg = self.doc.package.as_ref()?;
        let main = pkg.main_part().ok()?;
        let media = pkg.target(&main, pkg.rels_shared(&main).ok()?.get(id)?)?;
        let size = commands::image_size(pkg.part(&media).ok()?);
        let ratio = size.filter(|s| s.0 > 0 && s.1 > 0).map_or(1.0, |s| f64::from(s.0) / f64::from(s.1));
        Some((media, ratio.clamp(0.05, 20.0)))
    }

    /// Bumps whenever pagination (`self.pages`) is recomputed.
    pub fn pagination_version(&self) -> u64 {
        self.pagination_version
    }

    /// Draws a page directly to escaped HTML, bypassing JSON display-list serialization.
    pub fn paint_html<F>(&mut self, host: &mut dyn Measurer, page: usize, prefix: &str, media: &mut F) -> (f64, f64, String)
    where
        F: FnMut(&str) -> Option<String>,
    {
        let p = self.paint(host, page);
        let html = office_engine::html::render_items_html(&p.items, prefix, &self.styles, &mut self.measure, host, media);
        (p.width, p.height, html)
    }

    /// Paint styles the host hasn't had yet. Call after painting.
    pub fn new_styles(&mut self) -> Vec<office_engine::style::PaintStyle> {
        let out = display::styles_since(&self.styles, self.styles_sent);
        self.styles_sent = self.styles.len();
        out
    }

    // ---- positions on pages ----

    /// The page of section `si` showing flow position `y`, and what it shows of the section.
    pub(crate) fn part_at(&self, si: usize, y: f64) -> (usize, PagePart) {
        part_at(&self.pages, si, y)
    }

    /// Version token `(revision, marks_version)` for body marks, or `None` when no body marks exist
    /// or the caret is inside a header, footer, or note.
    pub fn marks_key(&self) -> Option<(u64, u64)> {
        if self.story == StoryId::Body && !self.marks.is_empty() {
            Some((self.revision, self.marks_version))
        } else {
            None
        }
    }

    /// The caret, selection, picture frame, and paragraph focus band on the pages, without body
    /// marks. Hosts fetch marks separately via [`Self::marks_in_pages`] when [`Self::marks_key`]
    /// or the visible page window changes.
    pub fn overlay_core(&mut self, host: &mut dyn Measurer) -> Overlay {
        self.layout(host);
        if self.editing_box() {
            let out = self.box_overlay(host);
            return Overlay { image: self.selected_image_box(host), ..out };
        }
        if let Some(drawing) = self.selected_drawing_box(host) {
            return Overlay { drawing: Some(drawing), ..Overlay::default() };
        }
        let mut out = Overlay::default();
        let image = self.selected_image_box(host);
        if let StoryId::Story(story) = self.story {
            return Overlay { image, ..self.story_overlay(host, story) };
        }
        if let StoryId::Note(note) = self.story {
            return Overlay { image, ..self.note_overlay(host, note) };
        }
        out.image = image;
        let control = self.control_shown();
        let WordView { doc, sections, pages, measure, styles, sel, .. } = self;
        let blocks: &[Block] = match &doc.body {
            Body::Flow { blocks } => blocks,
            _ => &[],
        };
        let section_of = |path: &Path| {
            let b = *path.0.first()?;
            let i = sections.partition_point(|s| s.last < b);
            sections.get(i).filter(|s| b >= s.first).map(|_| i)
        };
        let mut ctx = Ctx { host, measure, styles };
        let rects_for = |ctx: &mut Ctx, from: &Pos, to: &Pos, through_marks: bool, out: &mut Vec<(usize, f64, f64, f64, f64)>| {
            if from.path == to.path {
                if let Some(si) = section_of(&from.path) {
                    if let Some((pb, dx, dy)) = sections[si].flow.find(&from.path) {
                        for rect in display::selection_rects(ctx, pb, dx, dy, from.offset, to.offset, false) {
                            let (x, y, w, h) = sections[si].flow.placed(&from.path, 0.0, 0.0, rect);
                            let (page, px, py) = to_page(pages, sections, &from.path, si, x, y);
                            out.push((page, px, py, w, h));
                        }
                    }
                }
                return;
            }
            for path in pos::paras_between(blocks, &from.path, &to.path) {
                let Some(si) = section_of(&path) else { continue };
                let Some((pb, dx, dy)) = sections[si].flow.find(&path) else { continue };
                let len = pos::para(blocks, &path).map(text::len).unwrap_or(0);
                let a = if path == from.path { from.offset } else { 0 };
                let b = if path == to.path { to.offset } else { len };
                for rect in display::selection_rects(ctx, pb, dx, dy, a, b, !through_marks && path != to.path) {
                    let (x, y, w, h) = sections[si].flow.placed(&path, 0.0, 0.0, rect);
                    let (page, px, py) = to_page(pages, sections, &path, si, x, y);
                    out.push((page, px, py, w, h));
                }
            }
        };
        let (from, to) = sel.ordered();
        if let Some(cells) = pos::cells_between(blocks, &from.path, &to.path) {
            if let Some(si) = section_of(&from.path) {
                let flow = &sections[si].flow;
                for (x, y, w, h) in cell_rects(blocks, flow, &cells) {
                    let (first, px, py) = to_page(pages, sections, &from.path, si, x, y + 0.02);
                    if !flow.floats.is_empty() {
                        out.rects.push((first, px, py, w, h));
                        continue;
                    }
                    // A cell can go on on the pages after.
                    for (n, page) in pages.iter().enumerate().skip(first) {
                        let mut more = false;
                        for part in page.parts().filter(|p| p.section == si) {
                            more |= part.bottom < y + h;
                            let (top, bottom) = (y.max(part.top), (y + h).min(part.bottom));
                            if bottom > top + 0.01 {
                                out.rects.push((n, part.body_x + x, part.body_y + top - part.top, w, bottom - top));
                            }
                        }
                        if !more {
                            break;
                        }
                    }
                }
            }
        } else if !sel.is_collapsed() {
            rects_for(&mut ctx, &from, &to, false, &mut out.rects);
        }
        let len = pos::para(blocks, &sel.focus.path).map(text::len).unwrap_or(0);
        let mut lines = Vec::new();
        rects_for(&mut ctx, &Pos::new(sel.focus.path.clone(), 0), &Pos::new(sel.focus.path.clone(), len), true, &mut lines);
        out.paragraph = one_a_page(lines);
        if let Some((range, whole)) = control {
            rects_for(&mut ctx, &range.anchor, &range.focus, true, &mut out.control);
            if whole {
                out.control = one_a_page(std::mem::take(&mut out.control));
            }
        }
        if out.image.is_none() {
            if let Some(si) = section_of(&sel.focus.path) {
                if let Some((pb, dx, dy)) = sections[si].flow.find(&sel.focus.path) {
                    let before = sel.focus.offset > 0 && from != to && sel.focus == to;
                    let (x, y, h) = display::caret_rect(&mut ctx, pb, dx, dy, sel.focus.offset, before);
                    let turn = sections[si].flow.turn_of(&sel.focus.path);
                    let (page, px, _) = to_page(pages, sections, &sel.focus.path, si, x, y);
                    let near = self.caret_near.filter(|n| n.0 == page && from == to && turn == 0).map(|n| n.1 - (px - x));
                    let (x, y, h) = if near.is_some() {
                        display::caret_rect_near(&mut ctx, pb, dx, dy, sel.focus.offset, before, near)
                    } else {
                        (x, y, h)
                    };
                    let (x, y, w, h) = sections[si].flow.placed(&sel.focus.path, 0.0, 0.0, (x, y, 0.0, h));
                    out.caret_w = w;
                    out.caret = Some(caret_place(pages, sections, &sel.focus.path, si, (x, y, h)));
                }
            }
        }
        out
    }

    /// Body mark rectangles intersecting pages `start_page..=end_page` (0-based).
    pub fn marks_in_pages(&mut self, host: &mut dyn Measurer, start_page: usize, end_page: usize) -> Vec<OverlayMarkRect> {
        self.layout(host);
        if self.story != StoryId::Body
            || self.marks.is_empty()
            || self.pages.is_empty()
            || start_page > end_page
            || start_page >= self.pages.len()
        {
            return Vec::new();
        }
        let lo_page = start_page;
        let hi_page = end_page.min(self.pages.len() - 1);
        let full_doc = lo_page == 0 && hi_page + 1 >= self.pages.len();
        let block_bounds = if full_doc {
            None
        } else {
            let Some((b_min, b_max)) = self.page_block_range(lo_page, hi_page) else {
                return Vec::new();
            };
            // Widen by 1 top-level block on each side so floating-point boundary epsilon cannot
            // drop a mark at a page edge; emitted rects are still strictly filtered to lo_page..=hi_page.
            Some((b_min.saturating_sub(1), b_max.saturating_add(1)))
        };

        let pagination_version = self.pagination_version;
        let WordView { doc, sections, pages, measure, styles, marks, .. } = self;
        let blocks: &[Block] = match &doc.body {
            Body::Flow { blocks } => blocks,
            _ => &[],
        };
        let section_of = |path: &Path| {
            let b = *path.0.first()?;
            let i = sections.partition_point(|s| s.last < b);
            sections.get(i).filter(|s| b >= s.first).map(|_| i)
        };
        let mut ctx = Ctx { host, measure, styles };
        let mut out = Vec::new();
        let mut rects = Vec::new();
        for mark in marks.iter_mut() {
            let Some(&b_from) = mark.from.path.0.first() else { continue };
            let Some(&b_to) = mark.to.path.0.first() else { continue };
            if b_from > b_to {
                mark.cached = None;
                continue;
            }
            if let Some((min_b, max_b)) = block_bounds {
                if b_to < min_b || b_from >= max_b {
                    continue;
                }
            }
            if mark.from > mark.to || !mark_pos_valid(blocks, &mark.from) || !mark_pos_valid(blocks, &mark.to) {
                mark.cached = None;
                continue;
            }
            if mark.from.path == mark.to.path {
                let Some(si) = section_of(&mark.from.path) else { continue };
                let Some((pb, dx, dy)) = sections[si].flow.find(&mark.from.path) else { continue };
                let dx_bits = dx.to_bits();
                let y_bits = (pb.y + dy).to_bits();
                if let Some(ref c) = mark.cached {
                    if c.pagination == pagination_version
                        && c.dx_bits == dx_bits
                        && c.y_bits == y_bits
                        && std::sync::Weak::as_ptr(&c.layout) == std::sync::Arc::as_ptr(&pb.layout)
                    {
                        for &(p, x, y, w, h) in &c.rects {
                            if p >= lo_page && p <= hi_page {
                                out.push((p, x, y, w, h, mark.set.clone(), mark.id.clone()));
                            }
                        }
                        continue;
                    }
                }
                let mut m_rects = Vec::new();
                for rect in display::selection_rects(&mut ctx, pb, dx, dy, mark.from.offset, mark.to.offset, false) {
                    let (x, y, w, h) = sections[si].flow.placed(&mark.from.path, 0.0, 0.0, rect);
                    let (page, px, py) = to_page(pages, sections, &mark.from.path, si, x, y);
                    m_rects.push((page, px, py, w, h));
                }
                for &(p, x, y, w, h) in &m_rects {
                    if p >= lo_page && p <= hi_page {
                        out.push((p, x, y, w, h, mark.set.clone(), mark.id.clone()));
                    }
                }
                mark.cached = Some(MarkRectCache {
                    pagination: pagination_version,
                    layout: std::sync::Arc::downgrade(&pb.layout),
                    dx_bits,
                    y_bits,
                    rects: m_rects,
                });
            } else {
                rects.clear();
                for path in pos::paras_between(blocks, &mark.from.path, &mark.to.path) {
                    if let Some((min_b, max_b)) = block_bounds {
                        if let Some(&b) = path.0.first() {
                            if b < min_b || b >= max_b {
                                continue;
                            }
                        }
                    }
                    let Some(si) = section_of(&path) else { continue };
                    let Some((pb, dx, dy)) = sections[si].flow.find(&path) else { continue };
                    let len = pos::para(blocks, &path).map(text::len).unwrap_or(0);
                    let a = if path == mark.from.path { mark.from.offset } else { 0 };
                    let b = if path == mark.to.path { mark.to.offset } else { len };
                    for rect in display::selection_rects(&mut ctx, pb, dx, dy, a, b, false) {
                        let (x, y, w, h) = sections[si].flow.placed(&path, 0.0, 0.0, rect);
                        let (page, px, py) = to_page(pages, sections, &path, si, x, y);
                        if page >= lo_page && page <= hi_page {
                            rects.push((page, px, py, w, h));
                        }
                    }
                }
                out.extend(rects.iter().map(|&(p, x, y, w, h)| (p, x, y, w, h, mark.set.clone(), mark.id.clone())));
            }
        }
        out
    }

    /// The caret, selection, and all body marks, as drawn on the pages.
    pub fn overlay(&mut self, host: &mut dyn Measurer) -> Overlay {
        let mut out = self.overlay_core(host);
        if self.story == StoryId::Body && !self.marks.is_empty() && !self.pages.is_empty() {
            out.marks = self.marks_in_pages(host, 0, self.pages.len() - 1);
        }
        out
    }

    /// The caret and selection in the header or footer being edited.
    /// The note at a point on a page, if one is painted there.
    pub fn note_at(&self, page: usize, x: f64, y: f64) -> Option<usize> {
        let p = self.pages.get(page)?;
        // Beside a note is still its column, but a column next to it isn't.
        let column = p.column_at(x);
        note_places(p)
            .into_iter()
            .filter(|n| y >= n.y + n.slice.top && y < n.y + n.slice.bottom)
            .find(|n| (n.x - column).abs() < 0.01 || (n.x..n.x + n.width).contains(&x))
            .map(|n| n.slice.note)
    }

    /// The caret and selection in the note being edited, on every page showing part of it.
    fn note_overlay(&mut self, host: &mut dyn Measurer, note: usize) -> Overlay {
        let mut out = Overlay::default();
        let places: Vec<(usize, NoteSlice, f64, f64)> = self
            .pages
            .iter()
            .enumerate()
            .flat_map(|(i, p)| note_places(p).into_iter().filter(|n| n.slice.note == note).map(move |n| (i, n.slice, n.x, n.y)))
            .collect();
        let Some(cached) = self.note_shown(host, note, None) else { return out };
        let flow = &cached.flow;
        let WordView { doc, measure, styles, sel, .. } = self;
        let blocks: &[Block] = word(doc).and_then(|w| w.notes.get(note)).map(|n| n.blocks.as_slice()).unwrap_or(&[]);
        let mut ctx = Ctx { host, measure, styles };
        let (from, to) = sel.ordered();
        for &(page, slice, ox, oy) in &places {
            let shown = |y: f64, h: f64| y + h > oy + slice.top + 0.01 && y < oy + slice.bottom - 0.01;
            if let Some(cells) = pos::cells_between(blocks, &from.path, &to.path) {
                let cells = cell_rects(blocks, flow, &cells).into_iter().filter(|c| shown(oy + c.1, c.3));
                out.rects.extend(cells.map(|(x, y, w, h)| (page, ox + x, oy + y, w, h)));
            } else if !sel.is_collapsed() {
                for path in pos::paras_between(blocks, &from.path, &to.path) {
                    let Some((pb, dx, dy)) = flow.find(&path) else { continue };
                    let len = pos::para(blocks, &path).map(text::len).unwrap_or(0);
                    let a = if path == from.path { from.offset } else { 0 };
                    let b = if path == to.path { to.offset } else { len };
                    for rect in display::selection_rects(&mut ctx, pb, ox + dx, oy + dy, a, b, path != to.path) {
                        let (x, y, w, h) = flow.placed(&path, ox, oy, rect);
                        if shown(y, h) {
                            out.rects.push((page, x, y, w, h));
                        }
                    }
                }
            }
            if let Some((pb, dx, dy)) = flow.find(&sel.focus.path) {
                let (x, y, h) = display::caret_rect(&mut ctx, pb, ox + dx, oy + dy, sel.focus.offset, false);
                let (x, y, w, h) = flow.placed(&sel.focus.path, ox, oy, (x, y, 0.0, h));
                out.caret_w = w;
                if out.caret.is_none() && shown(y, h) {
                    out.caret = Some((page, x, y, h));
                }
            }
        }
        out
    }

    fn story_overlay(&mut self, host: &mut dyn Measurer, story: usize) -> Overlay {
        let mut out = Overlay::default();
        let page = self.story_page;
        let Some(flow) = self.story_flow(host, story, page) else { return out };
        let (ox, oy) = self.story_origin(page, story, flow.height);
        let WordView { doc, measure, styles, sel, .. } = self;
        let blocks: &[Block] = word(doc).and_then(|w| w.headers.get(story)).map(|s| s.blocks.as_slice()).unwrap_or(&[]);
        let mut ctx = Ctx { host, measure, styles };
        flow_overlay(&mut ctx, blocks, &flow, sel, page, (ox, oy), &mut out);
        out
    }

    /// The selected picture's box on its page, when the selection is exactly one picture.
    pub(crate) fn selected_image_box(&mut self, host: &mut dyn Measurer) -> Option<(usize, f64, f64, f64, f64)> {
        let (from, to) = self.sel.ordered();
        if from.path != to.path {
            return None;
        }
        let p = pos::para(self.blocks(self.story), &from.path)?;
        let (i, at) = text::inline_at(p, from.offset)?;
        if at != from.offset || at + text::inline_len(&p.content[i]) != to.offset || !matches!(p.content[i], Inline::Image(_)) {
            return None;
        }
        self.object_box(host, &from.path, i)
    }

    /// Where something in the text is that takes room like a character: its page and box there.
    pub(crate) fn object_box(&mut self, host: &mut dyn Measurer, path: &Path, i: usize) -> Option<(usize, f64, f64, f64, f64)> {
        // One in turned text shows as selected text: its handles would resize the wrong side.
        if self.turn_of(host, path) != 0 || self.in_turned_box(host) {
            return None;
        }
        let (pb, dx, dy) = self.find_box(host, path)?;
        for line in &pb.layout.lines {
            for f in &line.frags {
                if let office_engine::para::FragKind::Object { inline, height, depth } = f.kind {
                    if inline as usize == i {
                        let x = dx + f.x;
                        let y = dy + pb.y + line.top + line.baseline - height;
                        let (page, ox, oy) = self.box_page_origin(host, path, y);
                        return Some((page, display::r(ox + x), display::r(oy + y), display::r(f.width), display::r(height + depth)));
                    }
                }
            }
        }
        None
    }

    /// The story position at a point on a page. In the body unless a header or footer is open.
    pub fn hit(&mut self, host: &mut dyn Measurer, page: usize, x: f64, y: f64) -> Option<Pos> {
        self.layout(host);
        let p = self.pages.get(page)?.clone();
        match self.story {
            StoryId::Body => {
                if self.floating {
                    let parts: Vec<PagePart> = p.parts().collect();
                    if let Some(at) = self.hit_float(host, &parts, x, y) {
                        return Some(at);
                    }
                }
                let p = p.part_at(x, y);
                // A click on a header row repeated at the top of the page is a click on the real one.
                let repeated =
                    p.repeat.map(|(flow_y, height)| (flow_y, y - (p.body_y - height))).filter(|(_, dy)| *dy >= 0.0 && y < p.body_y);
                if let Some((flow_y, dy)) = repeated {
                    let WordView { sections, measure, styles, .. } = self;
                    let mut ctx = Ctx { host, measure, styles };
                    let flow = &sections[p.section].flow;
                    let head = flow.blocks.iter().find_map(|b| match b {
                        BlockBox::Table(t) if t.anchor.is_none() && t.y == flow_y => t.head_at(p.top - t.y),
                        _ => None,
                    });
                    return match head {
                        Some(head) => flow::hit_table(&mut ctx, head, x - p.body_x, dy, f64::MAX),
                        None => hit_flow(&mut ctx, flow, x - p.body_x, flow_y + dy),
                    };
                }
                let fy = (y - p.body_y + p.top).clamp(p.top, (p.bottom - 0.01).max(p.top));
                let fx = x - p.body_x;
                let WordView { sections, measure, styles, .. } = self;
                let mut ctx = Ctx { host, measure, styles };
                flow::hit_above(&mut ctx, &sections[p.section].flow, fx, fy, p.bottom)
            }
            StoryId::Note(note) => {
                // Going on from one column to the next, it's on the page twice.
                let off = |n: &NotePlace| if (n.x..n.x + n.width).contains(&x) { -1.0 } else { (n.x - p.column_at(x)).abs() };
                let n = note_places(&p).into_iter().filter(|n| n.slice.note == note).min_by(|a, b| off(a).total_cmp(&off(b)))?;
                let cached = self.note_shown(host, note, Some(page))?;
                let mut ctx = Ctx { host, measure: &mut self.measure, styles: &mut self.styles };
                hit_flow(&mut ctx, &cached.flow, x - n.x, (y - n.y).clamp(n.slice.top, (n.slice.bottom - 0.01).max(n.slice.top)))
            }
            StoryId::Box(_) => self.hit_box(host, (x, y)),
            StoryId::Story(story) => {
                let flow = self.story_flow(host, story, page)?;
                let (ox, oy) = self.story_origin(page, story, flow.height);
                let mut ctx = Ctx { host, measure: &mut self.measure, styles: &mut self.styles };
                hit_flow(&mut ctx, &flow, x - ox, (y - oy).clamp(0.0, flow.height.max(0.0)))
            }
        }
    }

    /// The page the caret is on.
    pub fn caret_page(&mut self, host: &mut dyn Measurer) -> usize {
        let shown = self.overlay_core(host);
        shown.caret.map(|c| c.0).or(shown.drawing.map(|d| d.0)).or(shown.image.map(|b| b.0)).unwrap_or(0)
    }

    /// Whether a page shows a header or footer of this kind.
    pub fn page_has_story(&self, page: usize, kind: StoryKind) -> bool {
        self.pages.get(page).is_some_and(|p| if kind == StoryKind::Header { p.header.is_some() } else { p.footer.is_some() })
    }

    /// Whether a point on a page is in its header or footer area (above the body or below it).
    pub fn in_header_footer(&self, page: usize, y: f64) -> Option<StoryKind> {
        let p = self.pages.get(page).filter(|p| !p.blank)?;
        if y < p.part().band() {
            Some(StoryKind::Header)
        } else if y > p.body_bottom() && y > p.notes_bottom {
            Some(StoryKind::Footer)
        } else {
            None
        }
    }
}

/// Where some of a table's cells are in the flow it's in.
fn cell_rects(blocks: &[Block], flow: &FlowLayout, [first, last]: &[pos::CellAt; 2]) -> Vec<display::Rect> {
    let table = Path(first.0.clone());
    let Some(Block::Table(t)) = pos::blocks_at(blocks, table.container()).and_then(|b| b.get(table.block() as usize)) else {
        return Vec::new();
    };
    let cells = (first.1..=last.1).flat_map(|r| (first.2..=last.2).map(move |c| (r, c)));
    cells
        .filter(|&(r, c)| t.rows[r].cells.get(c).is_some_and(|x| !x.covered))
        .filter_map(|(r, c)| flow.cell_rect(&table, r as u32, c as u32))
        .collect()
}

/// The caret and the selection in a flow drawn with its top left at (`ox`, `oy`) on a page.
fn flow_overlay(ctx: &mut Ctx, blocks: &[Block], flow: &FlowLayout, sel: &Selection, page: usize, (ox, oy): (f64, f64), out: &mut Overlay) {
    let (from, to) = sel.ordered();
    if let Some(cells) = pos::cells_between(blocks, &from.path, &to.path) {
        out.rects.extend(cell_rects(blocks, flow, &cells).into_iter().map(|(x, y, w, h)| (page, ox + x, oy + y, w, h)));
    } else if !sel.is_collapsed() {
        for path in pos::paras_between(blocks, &from.path, &to.path) {
            let Some((pb, dx, dy)) = flow.find(&path) else { continue };
            let len = pos::para(blocks, &path).map(text::len).unwrap_or(0);
            let a = if path == from.path { from.offset } else { 0 };
            let b = if path == to.path { to.offset } else { len };
            for rect in display::selection_rects(ctx, pb, ox + dx, oy + dy, a, b, path != to.path) {
                let (x, y, w, h) = flow.placed(&path, ox, oy, rect);
                out.rects.push((page, x, y, w, h));
            }
        }
    }
    if let Some((pb, dx, dy)) = flow.find(&sel.focus.path) {
        let (x, y, h) = display::caret_rect(ctx, pb, ox + dx, oy + dy, sel.focus.offset, false);
        let (x, y, w, h) = flow.placed(&sel.focus.path, ox, oy, (x, y, 0.0, h));
        out.caret_w = w;
        out.caret = Some((page, x, y, h));
    }
}

/// The stretches of a paragraph's flat text with tracked changes in them. A paragraph mark's
/// change is the empty stretch at the end.
fn changed_ranges(p: &Paragraph) -> Vec<(u32, u32)> {
    let changed = |el: &office_core::xml::Element| {
        el.in_ns(ns::W) && matches!(el.local.as_str(), "ins" | "del" | "moveFrom" | "moveTo") || el.descendant(ns::W, "rPrChange").is_some()
    };
    let mut out = Vec::new();
    let len = text::len(p);
    if let Some(ppr) = p.origin.get().and_then(|o| o.child(ns::W, "pPr")) {
        if ppr.child(ns::W, "pPrChange").is_some() {
            out.push((0, len));
        }
        if ppr.child(ns::W, "rPr").is_some_and(|r| r.child(ns::W, "ins").is_some() || r.child(ns::W, "del").is_some()) {
            out.push((len, len));
        }
    }
    let mut at = 0;
    for inline in &p.content {
        let n = text::inline_len(inline);
        let hit = match inline {
            Inline::Text(r) => !r.tracked.is_empty() || r.origin.get().is_some_and(|o| o.path(ns::W, &["rPr", "rPrChange"]).is_some()),
            Inline::Raw { xml } => changed(xml),
            _ => crate::revisions::object_deletion(inline).or(crate::revisions::object_insertion(inline)).is_some(),
        };
        if hit {
            match out.last_mut() {
                Some(last) if last.1 == at && last.0 < last.1 => last.1 = at + n,
                _ => out.push((at, at + n)),
            }
        }
        at += n;
    }
    out
}

/// Change bars at page x `bar_x` beside the lines of `flow` (drawn at `y`) with tracked changes,
/// within `rows` of the flow.
fn change_bars(blocks: &[Block], flow: &FlowLayout, bar_x: f64, y: f64, rows: (f64, f64), out: &mut Vec<Item>) {
    let start = flow.blocks.partition_point(|b| b.bottom_y() <= rows.0 - 0.01);
    for b in &flow.blocks[start..] {
        if b.top_y() >= rows.1 + 0.01 {
            break;
        }
        match b {
            BlockBox::Para(pb) => {
                let Some(p) = pos::para(blocks, &pb.path) else { continue };
                let changed_row = pb.path.cell().is_some_and(|(path, row, col)| {
                    let Some(Block::Table(t)) = pos::blocks_at(blocks, path.container()).and_then(|b| b.get(path.block() as usize)) else {
                        return false;
                    };
                    t.rows
                        .get(row as usize)
                        .and_then(|r| r.origin.get()?.child(ns::W, "trPr"))
                        .is_some_and(|pr| pr.child(ns::W, "ins").is_some() || pr.child(ns::W, "del").is_some())
                        || t.rows.get(row as usize).and_then(|r| r.cells.get(col as usize)).is_some_and(|c| {
                            office_core::formats::docx::CELL_MARKS
                                .iter()
                                .any(|m| office_core::formats::docx::cell_mark(c, m, false).is_some())
                        })
                });
                let ranges = changed_ranges(p);
                if !changed_row && ranges.is_empty() {
                    continue;
                }
                for line in &pb.layout.lines {
                    let top = pb.y + line.top;
                    if top >= rows.1 - 0.01 || top + line.height <= rows.0 + 0.01 {
                        continue;
                    }
                    let hit = changed_row
                        || ranges.iter().any(|&(a, b)| {
                            if a == b {
                                line.start <= a && a <= line.end
                            } else {
                                a < line.end.max(line.start + 1) && b > line.start
                            }
                        });
                    if hit {
                        let (y1, y2) = (display::r(y + top), display::r(y + top + line.height));
                        out.push(Item::Line {
                            x1: display::r(bar_x),
                            y1,
                            x2: display::r(bar_x),
                            y2,
                            color: "#6b6b6b".into(),
                            w: 1.0,
                            dash: "solid",
                        });
                    }
                }
            }
            BlockBox::Table(t) => {
                t.for_each_cell_in_y_range(rows.0 - t.y, rows.1 - t.y, |cell| {
                    let off = t.y + cell.y + cell.content_y;
                    change_bars(blocks, &cell.content, bar_x, y + off, (rows.0 - off, rows.1 - off), out);
                });
            }
            _ => {}
        }
    }
}

/// Whether a body block in the old blocks of `span` (as for [`Dirty::Blocks`]) referenced a note
/// at the last layout, by `note_ref_blocks`. Unknown counts as yes.
fn had_note_ref(note_ref_blocks: Option<&[u32]>, (first, end, delta): (u32, u32, i64)) -> bool {
    let Some(refs) = note_ref_blocks else { return true };
    let old_end = (end as i64 - delta).max(first as i64) as u32;
    matches!(refs.get(refs.partition_point(|&b| b < first)), Some(&b) if b < old_end)
}

/// Brings `refs` (see `WordView::note_ref_blocks`) up to date with an edit to `span` of `body`.
fn splice_note_ref_blocks(refs: &mut Vec<u32>, body: &[Block], (first, end, delta): (u32, u32, i64)) {
    let old_end = (end as i64 - delta).max(first as i64) as u32;
    let lo = refs.partition_point(|&b| b < first);
    let hi = refs.partition_point(|&b| b < old_end);
    let end = (end as usize).min(body.len()) as u32;
    let new: Vec<u32> = (first..end).filter(|&i| paginate::block_has_note_ref(&body[i as usize])).collect();
    let after = lo + new.len();
    refs.splice(lo..hi, new);
    if delta != 0 {
        for b in &mut refs[after..] {
            *b = (*b as i64 + delta).max(0) as u32;
        }
    }
}

fn para_has_notes(p: &Paragraph) -> bool {
    p.content.iter().any(|i| matches!(i, Inline::Raw { .. }))
}

fn block_matches_geometry(prev: &BlockBox, next: &BlockBox, block: &Block, doc_has_notes: bool) -> bool {
    match (prev, next, block) {
        (BlockBox::Para(op), BlockBox::Para(np), Block::Paragraph(par)) => {
            (!doc_has_notes || !para_has_notes(par))
                && op.keep == np.keep
                && op.spec.space_before == np.spec.space_before
                && op.spec.space_after == np.spec.space_after
                && op.layout.height == np.layout.height
                // What's anchored in it is in the way of the text after it.
                && op.spec.drawings == np.spec.drawings
                && op.spec.on_paper == np.spec.on_paper
                && op.layout.anchor_lines == np.layout.anchor_lines
                // So is how wide a drop cap is, in the margin.
                && (!np.spec.floats || office_engine::floats::letters(op) == office_engine::floats::letters(np))
                && op.layout.lines.len() == np.layout.lines.len()
                && op.layout.lines.iter().zip(&np.layout.lines).all(|(a, b)| a.top == b.top && a.height == b.height && a.ends == b.ends)
                // How much of a page's last line has to fit.
                && (0..np.layout.lines.len()).all(|i| units::spare(op, i) == units::spare(np, i))
        }
        (BlockBox::Table(ot), BlockBox::Table(nt), Block::Table(_)) => {
            !doc_has_notes
                && ot.height == nt.height
                && ot.rows.len() == nt.rows.len()
                && ot.rows.iter().zip(&nt.rows).all(|(a, b)| a.y == b.y && a.height == b.height)
        }
        _ => false,
    }
}

/// Updates only blocks near an in-place (`delta == 0`) edit with zero Vec reallocation across unchanged blocks.
#[allow(clippy::too_many_arguments)]
fn relayout_in_place(
    ctx: &mut Ctx,
    cache: &mut Cache,
    r: &mut WordResolver,
    mut old: SectionFlow,
    slice: &[Block],
    first: u32,
    width: f64,
    (from, end): (u32, u32),
    cell_dirty: Option<CellDirty>,
    doc_has_notes: bool,
) -> (FlowLayout, bool) {
    let sec_end = first + slice.len() as u32;
    let mut same_breaks = true;
    // Blocks that are placed as their pages fill stay where they are until then.
    let old_float = old.flow.may_float;
    let placing = old_float || uneven(&old.section);
    let mut changed = (0, 0);
    if !slice.is_empty() && from != u32::MAX && from <= sec_end && end >= first {
        // When only a single table cell changed, the top-level block is still a Table so adjacent
        // paragraphs cannot change contextual spacing.
        let single_cell_only = cell_dirty.filter(|cd| from == cd.table && end == cd.table + 1);
        let (lo, hi) = if let Some(cd) = single_cell_only {
            if cd.table < first || cd.table >= sec_end {
                return (old.flow, true);
            } else {
                (cd.table - first, cd.table - first)
            }
        } else {
            (from.saturating_sub(1).max(first) - first, end.min(sec_end.saturating_sub(1)) - first)
        };
        changed = (lo as usize, hi as usize + 1);
        for (k, block) in slice.iter().enumerate().take(hi as usize + 1).skip(lo as usize) {
            let i = first + k as u32;
            // Neighbors outside `from..end` only need re-checking when they are paragraphs
            // (for contextual spacing); tables and raw blocks never depend on top-level siblings.
            if (i < from || i >= end) && !matches!(block, Block::Paragraph(_)) && r.frames().of(block).is_none() {
                continue;
            }
            let prev = &mut old.flow.blocks[k];
            // One cut across pages is cut anew.
            let was_cut = prev.is_cut();
            if let Some(cd) = cell_dirty.filter(|cd| cd.table == i) {
                if let (BlockBox::Table(ot), Block::Table(t)) = (&mut *prev, block) {
                    if let Some(geom_unchanged) = flow::update_table_cell(ctx, cache, r, ot, t, cd.row, cd.col, cd.inner) {
                        // (Notes in another cell stay with their lines.)
                        let noted = || t.rows[cd.row as usize].cells[cd.col as usize].blocks.iter().any(paginate::block_has_note_ref);
                        if !geom_unchanged || doc_has_notes && noted() {
                            same_breaks = false;
                        }
                        continue;
                    }
                }
            }
            let width = prev.across().filter(|_| placing).unwrap_or(width);
            let mut new_box = flow::layout_block(ctx, cache, r, block, Path::top(i), width);
            // Going around the same, it can look as it did when it would go another way by itself, as its page is
            // filled first: it has to be as it was both ways, in one column.
            let same_alone = match &*prev {
                BlockBox::Para(p) if p.around.is_some() => {
                    let one = p.around.as_ref().is_some_and(|a| a.columns.is_empty() && a.stays.is_empty());
                    let layout = cache.layout(ctx, &p.spec, p.layout.width);
                    let alone = BlockBox::Para(office_engine::flow::ParaBox { layout, around: None, ..p.clone() });
                    one && block_matches_geometry(&alone, &new_box, block, doc_has_notes)
                }
                _ => true,
            };
            if placing {
                text_floats::place_as(ctx, cache, &mut new_box, prev);
            }
            if was_cut || !same_alone || !block_matches_geometry(prev, &new_box, block, doc_has_notes) {
                same_breaks = false;
            }
            match (&*prev, &mut new_box) {
                (BlockBox::Para(op), BlockBox::Para(np)) => np.y = op.y,
                (BlockBox::Table(ot), BlockBox::Table(nt)) => nt.y = ot.y,
                _ => {}
            }
            *prev = new_box;
        }
    }
    let may_float = text_floats::any(&old.flow.blocks[if old_float { 0..slice.len() } else { changed.0..changed.1 }]);
    if may_float || uneven(&old.section) {
        return (FlowLayout { may_float, ..old.flow }, same_breaks && may_float == old_float);
    }
    same_breaks &= !old_float;
    // When every replaced block kept its exact height and break geometry, every block's `y` and
    // the total section height are unchanged, so restacking the whole section is unnecessary.
    let height = if same_breaks { old.flow.height } else { flow::restack(&mut old.flow.blocks, r.larger_spacing()) };
    (FlowLayout { blocks: old.flow.blocks, height, ..Default::default() }, same_breaks)
}
#[allow(clippy::too_many_arguments)]
fn relayout(
    ctx: &mut Ctx,
    cache: &mut Cache,
    r: &mut WordResolver,
    old: SectionFlow,
    slice: &[Block],
    first: u32,
    width: f64,
    (from, end, delta): (u32, u32, i64),
    labels: &HashMap<Path, String>,
    doc_has_notes: bool,
) -> (FlowLayout, bool) {
    let old_height = old.flow.height;
    let mut old_blocks: Vec<Option<BlockBox>> = old.flow.blocks.into_iter().map(Some).collect();
    let old_first = old.first;
    let mut out = Vec::with_capacity(slice.len());
    let mut same_breaks = delta == 0;
    for (k, block) in slice.iter().enumerate() {
        let i = first + k as u32;
        let old_index = if i < from {
            Some(i as i64)
        } else if i >= end {
            Some(i as i64 - delta)
        } else {
            None
        };
        let near_edit = (i + 1 == from || i == end) && (matches!(block, Block::Paragraph(_)) || r.frames().of(block).is_some());
        let oi = old_index.and_then(|oi| usize::try_from(oi - old_first as i64).ok());
        let mut candidate = if !near_edit { oi.and_then(|oi| old_blocks.get_mut(oi).and_then(Option::take)) } else { None };
        // Moved into place first, then compared: a list label is looked up by the block's path.
        let kept = candidate
            .take()
            .filter(|_| i < from || i >= end)
            .map(|mut b| {
                if i >= end && delta != 0 {
                    b.shift(delta);
                }
                b
            })
            .filter(|b| b.path().0.first() == Some(&i) && same_labels(b, labels, &[]));
        // If `!near_edit && delta == 0` didn't take `candidate` only when it failed labels, or if in `from..end`:
        // Re-grab old box at matching block index `k` when `delta == 0` so we can compare break geometry.
        let b = match kept {
            Some(b) => b,
            None => {
                let b = flow::layout_block(ctx, cache, r, block, Path::top(i), width);
                if same_breaks {
                    let prev_ref = oi
                        .and_then(|oi| old_blocks.get(oi).and_then(|o| o.as_ref()))
                        .or_else(|| old_blocks.get(k).and_then(|o| o.as_ref()));
                    same_breaks &= prev_ref.is_some_and(|prev| !prev.is_cut() && block_matches_geometry(prev, &b, block, doc_has_notes));
                }
                b
            }
        };
        out.push(b);
    }
    let may_float = text_floats::any(&out);
    if may_float || uneven(&old.section) {
        return (FlowLayout { blocks: out, height: old_height, may_float, ..Default::default() }, false);
    }
    let height = flow::restack(&mut out, r.larger_spacing());
    same_breaks &= height == old_height;
    (FlowLayout { blocks: out, height, ..Default::default() }, same_breaks)
}

/// Whether a kept box's list labels are still the ones its paragraphs have.
fn same_labels(b: &BlockBox, labels: &HashMap<Path, String>, prefix: &[u32]) -> bool {
    match b {
        BlockBox::Para(p) => {
            p.spec.label.as_ref().map(|l| &l.text) == resolve::list_label(labels, prefix, &p.path).filter(|l| !l.is_empty())
        }
        BlockBox::Table(t) => t.cells.iter().all(|c| c.content.blocks.iter().all(|b| same_labels(b, labels, prefix))),
        BlockBox::Preview { path, flow, .. } => {
            let prefix = [prefix, &path.0].concat();
            flow.blocks.iter().all(|b| same_labels(b, labels, &prefix))
        }
        BlockBox::Empty { .. } => true,
    }
}

/// The page of section `si` showing flow position `y`, and what it shows of the section.
fn part_at(pages: &[Page], si: usize, y: f64) -> (usize, PagePart) {
    // The section's last column on a page.
    let last = |p: &Page| p.parts().filter(|part| part.section == si).last();
    let start = pages.partition_point(|p| p.last_part().section < si);
    let end = start + pages[start..].partition_point(|p| p.section <= si);
    if start == end || last(&pages[start]).is_none() {
        return (0, pages[0].part());
    }
    let idx = start + pages[start..end].partition_point(|p| last(p).is_some_and(|part| y >= part.bottom - 0.01));
    let idx = idx.min(end - 1);
    let idx = if pages[idx].blank && idx > start { idx - 1 } else { idx };
    let page = &pages[idx];
    let part = page.parts().find(|part| part.section == si && y < part.bottom - 0.01).or_else(|| last(page));
    (idx, part.unwrap_or_else(|| page.part()))
}

/// [`to_page`] for a caret, with its height. Where text is turned to read up, it starts at the
/// foot of its cell, which can be where the page ends.
fn caret_place(pages: &[Page], sections: &[SectionFlow], path: &Path, si: usize, (x, y, h): (f64, f64, f64)) -> (usize, f64, f64, f64) {
    let up = if sections[si].flow.turn_of(path) < 0 { 1.0 } else { 0.0 };
    let (page, px, py) = to_page(pages, sections, path, si, x, y - up);
    (page, px, py + up, h)
}

/// Where on which page a flow position of section `si`, in the block holding `path`, is drawn.
fn to_page(pages: &[Page], sections: &[SectionFlow], path: &Path, si: usize, x: f64, y: f64) -> (usize, f64, f64) {
    let (page, p) = part_at(pages, si, sections[si].flow.page_y(path, y));
    (page, p.body_x + x, p.body_y + y - p.top)
}

pub(crate) use office_engine::flow::hit as hit_flow;

/// The link on the text at `offset` of the paragraph at `path`.
fn link_at(blocks: &[Block], path: &Path, offset: u32) -> Option<String> {
    if let Some(Block::Raw { preview, .. }) = path.0.first().and_then(|&i| blocks.get(i as usize)) {
        return link_at(preview, &Path(path.0[1..].to_vec()), offset);
    }
    let p = pos::para(blocks, path)?;
    let (i, _) = text::inline_at(p, offset)?;
    match &p.content[i] {
        Inline::Text(r) => r.link.as_ref().and_then(|l| l.url.clone().or_else(|| l.anchor.as_ref().map(|a| format!("#{a}")))),
        Inline::Raw { xml } if xml.is(ns::W, "hyperlink") => xml.attr_ns(ns::W, "anchor").map(|a| format!("#{a}")),
        _ => None,
    }
}

pub(crate) fn has_drawing(xml: &office_core::xml::Element) -> bool {
    drawings::count(xml) > 0
}

/// Draws pictures in Word text.
struct PageObjects<'a, 'b> {
    doc: &'a Document,
    story: StoryId,
    /// The part the markup is in, when that isn't the story's own: a text box's.
    part: Option<String>,
    shapes: &'a mut drawings::Shapes<'b>,
}

impl Objects for PageObjects<'_, '_> {
    fn object(&mut self, ctx: &mut Ctx, para: &Path, inline: u32, (x, y, w, h): display::Rect, out: &mut Vec<Item>) {
        let blocks: &[Block] = match self.story {
            StoryId::Body => match &self.doc.body {
                Body::Flow { blocks } => blocks,
                _ => return,
            },
            StoryId::Story(i) => match word(self.doc).and_then(|w| w.headers.get(i)) {
                Some(s) => &s.blocks,
                None => return,
            },
            StoryId::Note(i) => match word(self.doc).and_then(|w| w.notes.get(i)) {
                Some(n) => &n.blocks,
                None => return,
            },
            StoryId::Box(_) => return,
        };
        let Some(p) = pos::para(blocks, para) else { return };
        if let Some(Inline::Raw { xml }) = p.content.get(inline as usize) {
            if let Some((key, l)) = math::layout_keyed(xml) {
                let id = format!("{}:{}", para.0.iter().map(|n| n.to_string()).collect::<Vec<_>>().join("."), inline);
                out.push(math::paint(ctx, key, &l, &math::color(xml), (x, y, w, h), Some(id)));
                return;
            }
            self.drawing(ctx, xml, true, (x, y, w, h), out);
            return;
        }
        let Some(Inline::Image(img)) = p.content.get(inline as usize) else { return };
        let id = format!("{}:{}", para.0.iter().map(|n| n.to_string()).collect::<Vec<_>>().join("."), inline);
        let picture = |id| Item::Image { x, y, w, h, media: img.media.clone(), crop: image_crop(img), id };
        let sp_pr = img.origin.get().and_then(|o| o.descendant(ns::PIC, "spPr"));
        let framed = sp_pr.filter(|p| drawings::framed(p));
        let part = framed.and_then(|_| self.part.clone().or_else(|| drawings::story_part(self.doc, self.story)));
        out.push(match framed.zip(part) {
            // Its line and effects, as a picture beside the text has them.
            Some((props, part)) => {
                let picture = Item::Image { x: 0.0, y: 0.0, w, h, media: img.media.clone(), crop: image_crop(img), id: None };
                let items = self.shapes.cut_out(ctx, &part, props, picture, (w, h), Default::default());
                Item::Group { x, y, w, h, rot: 0.0, fh: false, fv: false, clip: false, id: Some(id), items }
            }
            None => match sp_pr.and_then(|p| drawings::simple_picture_border(self.doc, p)) {
                Some((stroke, sw)) => {
                    let picture = Item::Image { x: 0.0, y: 0.0, w, h, media: img.media.clone(), crop: image_crop(img), id: None };
                    let border = Item::Path {
                        x: 0.0,
                        y: 0.0,
                        d: format!("M0 0H{}V{}H0Z", display::r(w), display::r(h)),
                        fill: None,
                        stroke: Some(stroke),
                        sw: display::r(sw),
                        dash: "solid",
                        ink: false,
                    };
                    Item::Group { x, y, w, h, rot: 0.0, fh: false, fv: false, clip: false, id: Some(id), items: vec![picture, border] }
                }
                None => picture(Some(id)),
            },
        });
    }

    fn preview_image(&mut self, img: &office_core::model::Image, (x, y, w, h): display::Rect, out: &mut Vec<Item>) {
        out.push(Item::Image { x, y, w, h, media: img.media.clone(), crop: image_crop(img), id: None });
    }

    fn preview_raw(&mut self, ctx: &mut Ctx, xml: &office_core::xml::Element, rect: display::Rect, out: &mut Vec<Item>) {
        if let Some((key, l)) = math::layout_keyed(xml) {
            out.push(math::paint(ctx, key, &l, &math::color(xml), rect, None));
            return;
        }
        // A text box's blocks are read for the moment: its markup isn't the document's own.
        self.drawing(ctx, xml, false, rect, out);
    }
}

impl PageObjects<'_, '_> {
    /// A run holding a drawing in the text, drawn in `rect`.
    fn drawing(&mut self, ctx: &mut Ctx, xml: &office_core::xml::Element, kept: bool, rect: display::Rect, out: &mut Vec<Item>) {
        let part = self.part.clone().or_else(|| drawings::story_part(self.doc, self.story));
        if let Some(part) = part {
            self.shapes.inline(ctx, &part, xml, kept, rect, out);
        }
    }
}

/// A diagram's drawn shapes, placed at (`x`, `y`).
fn diagram_item(items: Vec<Item>, x: f64, y: f64, w: f64, h: f64) -> Item {
    Item::Group { x, y, w: display::r(w), h: display::r(h), rot: 0.0, fh: false, fv: false, clip: false, id: None, items }
}

/// A picture's crop (`a:srcRect`), as shares of its size cut from each side.
pub fn image_crop(img: &office_core::model::Image) -> Option<[f64; 4]> {
    office_core::formats::dml::read_src_rect(img.origin.get()?).filter(|c| c.iter().any(|x| *x != 0.0))
}

/// The width a section's text is laid out across: its column's. With columns of different
/// widths, the narrowest: pagination lays each block out again for the column it goes in.
pub(crate) fn flow_width(section: &crate::Section) -> f64 {
    section.column_boxes().iter().map(|c| emu_px(c.1)).fold(f64::INFINITY, f64::min).max(24.0)
}

/// Whether a section has columns of different widths.
fn uneven(section: &crate::Section) -> bool {
    let columns = section.column_boxes();
    columns.iter().any(|c| c.1 != columns[0].1)
}

/// Which list each paragraph is in, remembered by what decides it: the list its markup names,
/// its style and its level. By what they say, not where its markup is in memory: a paragraph's
/// new markup can be where another's freed markup was.
pub(crate) type ListMemo = HashMap<(u64, Option<u8>), Option<(String, u8)>>;

fn list_key(p: &Paragraph) -> (u64, Option<u8>) {
    let mut h = fingerprint::Fnv::default();
    let own = p.origin.get().and_then(|o| o.path(ns::W, &["pPr", "numPr", "numId"])).and_then(office_core::formats::docx::val);
    std::hash::Hash::hash(&own, &mut h);
    std::hash::Hash::hash(&p.props.style, &mut h);
    (std::hash::Hasher::finish(&h), p.props.level)
}

/// Returns true iff every paragraph inside `blocks` (including inside tables and raw previews)
/// has `list_of(doc, p) == None`.
fn blocks_all_plain_lists(doc: &Document, blocks: &[Block], memo: &mut ListMemo) -> bool {
    for b in blocks {
        match b {
            Block::Paragraph(p) => {
                let key = list_key(p);
                if memo.entry(key).or_insert_with(|| crate::list_of(doc, p)).is_some() {
                    return false;
                }
            }
            Block::Table(t) => {
                for row in &t.rows {
                    for cell in &row.cells {
                        if !cell.covered && !blocks_all_plain_lists(doc, &cell.blocks, memo) {
                            return false;
                        }
                    }
                }
            }
            Block::Raw { preview, .. } => {
                if !blocks_all_plain_lists(doc, preview, memo) {
                    return false;
                }
            }
        }
    }
    true
}

/// List labels for the body's paragraphs, by path. Answers `None` when every paragraph is in the
/// same list at the same level as last time (`last`) and no paragraph moved, so the labels last
/// worked out still hold.
fn body_labels(doc: &Document, memo: &mut ListMemo, last: &mut Vec<Option<(String, u8)>>, moved: bool) -> Option<HashMap<Path, String>> {
    let blocks = match &doc.body {
        Body::Flow { blocks } => blocks.as_slice(),
        _ => return Some(HashMap::new()),
    };
    let Some(w) = word(doc) else { return Some(HashMap::new()) };
    fn walk<'a>(blocks: &'a [Block], f: &mut dyn FnMut(&'a Paragraph)) {
        for b in blocks {
            match b {
                Block::Paragraph(p) => f(p),
                Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).filter(|c| !c.covered).for_each(|c| walk(&c.blocks, f)),
                Block::Raw { preview, .. } => walk(preview, f),
            }
        }
    }
    let mut lists = Vec::with_capacity(last.len());
    walk(blocks, &mut |p| {
        let key = list_key(p);
        lists.push(crate::counted(p, memo.entry(key).or_insert_with(|| crate::list_of(doc, p)).clone()));
    });
    if !moved && lists == *last {
        return None;
    }
    *last = lists.clone();
    if lists.iter().all(Option::is_none) {
        return Some(HashMap::new());
    }
    let labels = w.numbering.labels(lists);
    // Paths only for the paragraphs that have a label.
    let mut out = HashMap::new();
    let mut i = 0;
    fn paths(blocks: &[Block], prefix: &mut Vec<u32>, labels: &[Option<String>], i: &mut usize, out: &mut HashMap<Path, String>) {
        for (k, b) in blocks.iter().enumerate() {
            match b {
                Block::Paragraph(_) => {
                    if let Some(Some(l)) = labels.get(*i) {
                        let mut v = prefix.clone();
                        v.push(k as u32);
                        out.insert(Path(v), l.clone());
                    }
                    *i += 1;
                }
                Block::Table(t) => {
                    for (r, row) in t.rows.iter().enumerate() {
                        for (c, cell) in row.cells.iter().enumerate() {
                            if cell.covered {
                                continue;
                            }
                            prefix.extend([k as u32, r as u32, c as u32]);
                            paths(&cell.blocks, prefix, labels, i, out);
                            prefix.truncate(prefix.len() - 3);
                        }
                    }
                }
                Block::Raw { preview, .. } => {
                    if !preview.is_empty() {
                        prefix.push(k as u32);
                        paths(preview, prefix, labels, i, out);
                        prefix.pop();
                    }
                }
            }
        }
    }
    paths(blocks, &mut Vec::new(), &labels, &mut i, &mut out);
    Some(out)
}

fn read_extras(doc: &Document) -> Extras {
    let mut out = read_parts_extras(doc);
    out.even_headers = crate::even_headers(doc);
    // The document's last section sets note formats too, over the settings.
    if let Some(sect) = doc.origin.get().and_then(|o| o.path(ns::W, &["body", "sectPr"])) {
        for (pr, format) in [("footnotePr", &mut out.footnote_format), ("endnotePr", &mut out.endnote_format)] {
            if let Some(v) = sect.path(ns::W, &[pr, "numFmt"]).and_then(|f| f.attr_ns(ns::W, "val")) {
                *format = Some(v.to_string());
            }
        }
    }
    out
}

fn read_parts_extras(doc: &Document) -> Extras {
    // Parts changed while editing (styles added, lists made) come from the layer, not the file.
    let edited_styles = crate::word(doc).and_then(|w| w.styles_xml.clone());
    let edited_numbering = crate::word(doc).filter(|w| w.numbering_changed).and_then(|w| w.numbering_xml.clone());
    let Some(pkg) = &doc.package else { return Extras::read(edited_styles.as_ref(), edited_numbering.as_ref(), None) };
    let Ok(main) = pkg.main_part() else { return Extras::read(None, None, None) };
    let part = |kind: &str| -> Option<std::sync::Arc<office_core::xml::XmlDoc>> {
        let (_, p) = pkg.related(&main, kind).ok()?.into_iter().next()?;
        pkg.xml_shared(&p).ok()
    };
    use office_core::opc::rels::kind;
    let styles_shared = if edited_styles.is_none() { part(kind::STYLES) } else { None };
    let numbering_shared = if edited_numbering.is_none() { part(kind::NUMBERING) } else { None };
    let settings = part(kind::SETTINGS);
    let numbering = edited_numbering.as_ref().or(numbering_shared.as_deref());
    let mut out = Extras::read(edited_styles.as_ref().or(styles_shared.as_deref()), numbering, settings.as_deref());
    if let Some(root) = numbering.map(|n| &n.root).filter(|r| r.child(ns::W, "numPicBullet").is_some()) {
        out.bullets = bullet_pictures(pkg, &crate::numbering_part(doc), root).unwrap_or_default();
    }
    out
}

/// The pictures a document has for bullets, as [`Extras::bullets`].
fn bullet_pictures(
    pkg: &office_core::opc::Package,
    part: &str,
    root: &office_core::xml::Element,
) -> Option<std::collections::HashMap<String, (String, f64)>> {
    let rels = pkg.rels_shared(part).ok()?;
    let mut out = std::collections::HashMap::new();
    for b in root.children_named(ns::W, "numPicBullet") {
        let picture = b.descendant(ns::VML, "imagedata").and_then(|i| i.attr_ns(ns::R, "id"));
        let rel = picture.or_else(|| b.descendant(ns::A, "blip").and_then(|i| i.attr_ns(ns::R, "embed"))).and_then(|id| rels.get(id));
        if let (Some(id), Some(media)) = (b.attr_ns(ns::W, "numPicBulletId"), rel.and_then(|r| pkg.target(part, r))) {
            let size = pkg.part(&media).ok().and_then(commands::image_size).filter(|s| s.0 > 0 && s.1 > 0);
            let ratio = size.map_or(1.0, |s| f64::from(s.0) / f64::from(s.1));
            out.insert(id.to_string(), (media, ratio.clamp(0.05, 20.0)));
        }
    }
    Some(out)
}

#[cfg(test)]
mod cells_tests;
#[cfg(test)]
mod cites_tests;
#[cfg(test)]
mod columns_tests;
#[cfg(test)]
mod control_tests;
#[cfg(test)]
mod drawing_edit_tests;
#[cfg(test)]
mod drawing_look_tests;
#[cfg(test)]
mod drawing_tests;
#[cfg(test)]
mod frame_tests;
#[cfg(test)]
mod index_tests;
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod list_tests;
#[cfg(test)]
mod painter_tests;
#[cfg(test)]
mod para_tests;
#[cfg(test)]
mod refs_tests;
#[cfg(test)]
mod restrict_tests;
#[cfg(test)]
mod rows_tests;
#[cfg(test)]
mod section_tests;
#[cfg(test)]
mod shape_tests;
#[cfg(test)]
mod style_tests;
#[cfg(test)]
mod table_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod toc_tests;
#[cfg(test)]
mod track_tests;

/// Notes drawn one under another on a page, under a separator line.
pub(crate) struct NoteStack {
    pub x: f64,
    /// Where the first one starts.
    pub y: f64,
    /// The width they're laid out across.
    pub width: f64,
    pub notes: Vec<NoteSlice>,
    /// It has the line above the notes: the first of their columns.
    pub line: bool,
    /// Where they end at the lowest, and the text above them. And the first part of the page they're of,
    /// and how high those are.
    bottom: f64,
    below: f64,
    part: usize,
    height: f64,
}

/// The notes on a page. The footnotes of each column of text go at its bottom, or in columns of their
/// own across the page, those of sections sharing a column one under another, above the bottom of the
/// text area; endnotes follow the text they end.
pub(crate) fn note_stacks(p: &Page) -> Vec<NoteStack> {
    if p.footnotes.is_empty() && p.endnotes.is_empty() {
        return Vec::new();
    }
    let range = |r: (u32, u32), list: &[NoteSlice]| list.get(r.0 as usize..r.1 as usize).unwrap_or(&[]).to_vec();
    let mut out: Vec<NoteStack> = Vec::new();
    for (i, q) in p.parts().enumerate() {
        let below = q.body_y + q.content_bottom - q.top + NOTE_SEPARATOR;
        for s in range(q.footnotes, &p.footnotes) {
            // Notes of another width in between: the ones after them go above, on their own.
            let over = out.iter().rposition(|t| t.x < s.x + s.width - 0.01 && s.x < t.x + t.width - 0.01);
            match over.map(|k| &mut out[k]).filter(|t| (t.x - s.x).abs() < 0.01 && (t.width - s.width).abs() < 0.01) {
                Some(stack) => {
                    (stack.bottom, stack.below) = (stack.bottom.max(q.notes_bottom), below);
                    stack.height += if stack.part == i { s.bottom - s.top } else { 0.0 };
                    stack.notes.push(s);
                }
                None => {
                    let line = out.last().is_none_or(|t| t.part != i);
                    out.push(NoteStack {
                        x: s.x,
                        y: 0.0,
                        width: s.width,
                        notes: vec![s],
                        line,
                        bottom: q.notes_bottom,
                        below,
                        part: i,
                        height: s.bottom - s.top,
                    });
                }
            }
        }
    }
    for k in 0..out.len() {
        // Columns of notes start level.
        let all: f64 = out[k].notes.iter().map(|s| s.bottom - s.top).sum();
        let tallest = out.iter().filter(|t| t.part == out[k].part).map(|t| t.height).fold(0.0, f64::max) + all - out[k].height;
        // Below the body even when a page's first line and its notes don't fit together.
        out[k].y = (out[k].bottom - tallest).max(out[k].below);
    }
    for (part, q) in p.parts().enumerate() {
        let notes = range(q.endnotes, &p.endnotes);
        if let Some(s) = notes.first() {
            out.push(NoteStack { x: s.x, y: q.endnotes_y, width: s.width, notes, line: true, bottom: 0.0, below: 0.0, part, height: 0.0 });
        }
    }
    out
}

/// How wide a note is as it goes on over `pages`, to `more` on the page after them: where in its flow
/// each width starts.
pub(crate) fn note_widths(pages: &[Page], more: &[NoteSlice], note: usize) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = Vec::new();
    let before = pages.iter().rev().flat_map(|p| p.footnotes.iter().chain(&p.endnotes).rev());
    for s in more.iter().rev().chain(before).filter(|s| s.note == note) {
        out.push((s.top, s.width));
        if s.top <= 0.01 {
            break;
        }
    }
    out.reverse();
    out.dedup_by(|b, a| b.1 == a.1);
    out
}

/// A note's stretch on a page: the page x and y of its flow's top left, and the width it's laid
/// out across.
#[derive(Clone, Copy, Debug)]
pub(crate) struct NotePlace {
    pub slice: NoteSlice,
    pub x: f64,
    pub y: f64,
    pub width: f64,
}

/// The notes painted on a page, each with where its flow's top left is.
pub(crate) fn note_places(p: &Page) -> Vec<NotePlace> {
    let mut out = Vec::new();
    for stack in note_stacks(p) {
        let mut y = stack.y;
        for s in stack.notes {
            out.push(NotePlace { slice: s, x: stack.x, y: y - s.top, width: stack.width });
            y += s.bottom - s.top;
        }
    }
    out
}
#[cfg(test)]
mod reopened_tests;
