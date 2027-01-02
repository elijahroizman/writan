//! The PowerPoint layer's view: slides drawn and edited on the shared engine. The engine lays
//! out text and tables and keeps the history; this adds what only presentations have: frames on
//! a slide, what they inherit from layouts and masters, shapes' geometry and theme styles, and
//! slide operations, notes and transitions.

mod agents;
mod art;
mod autofit;
mod background;
mod blip;
mod borrowed;
mod chart;
mod clicks;
mod clips;
mod collab;
mod commands;
mod comments;
mod connect;
mod copied;
mod design;
mod designs;
mod draw;
mod effects;
mod elements;
#[cfg(feature = "math")]
mod equations;
mod fills;
mod footers;
mod graphics;
mod heads;
pub mod history;
mod letters;
mod levels;
mod looks;
mod masters;
pub(crate) mod math;
pub mod on_demand;
mod outline;
mod painter;
mod pattern;
mod placeholder;
pub mod reopened;
mod resize;
mod rich;
mod sections;
mod selected_text;
mod shapes;
mod solid;
mod table_cells;
mod table_style;
mod templates;
mod text;
mod upright;
mod wordart;

use std::sync::Arc;

use office_core::model::{Block, Body, Document, Frame, FrameContent, Kind, Paragraph, RunProps, Slide, SlideSize, TextBody};
use office_core::{Compiler, Pptx};
use office_engine::display::{self, Item};
use office_engine::flow;
use office_engine::history::{History, Step};
use office_engine::measure::{Measure, Measurer};
use office_engine::merge;
use office_engine::para::{Ctx, Styles};
use office_engine::pos::{Press, Selection};
use serde::Serialize;

use crate::Decks;
pub use blip::size as picture_size;
pub use borrowed::{same_frame, Held};
pub use chart::data::ChartInfo;
pub use clips::{Clip, NewClip};
pub use commands::{LinkedCell, RangeBoxes, TextOverlay, TextPatch, EXCEL_LINK_PREFIX, LATEX_MATH_PREFIX};
pub use comments::{CommentOp, CommentView};
pub use connect::LinePreview;
pub use designs::DESIGNS;
pub use draw::{paint_chart, paint_diagram, paint_drawing, paint_group, paint_shape, Boxed, ShapeArt};
pub use elements::{Element, SlideInfo, TextLook};
pub use footers::{DateShown, Footers};
pub use graphics::Graphics;
pub use looks::{Looks, LooksPatch};
#[cfg(feature = "math")]
pub use math::paint_equation;
pub use shapes::Adjusting;
pub use table_cells::Border;
pub use text::Body as ShapeText;
pub use wordart::{Answer as OutlineAnswer, Request as OutlineRequest};

/// Text being edited in a frame: which frame (and table cell), and the selection in its text.
#[derive(Clone, Debug, PartialEq)]
pub struct Editing {
    pub frame: u32,
    /// The cell, for a table.
    pub cell: Option<(u32, u32)>,
    pub sel: Selection,
}

/// What's selected: the slide, its picked frames, and text being edited.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Sel {
    pub active: usize,
    pub frames: Vec<u32>,
    pub editing: Option<Editing>,
}

/// One change, for undo.
#[derive(Clone, Debug)]
pub enum SStep {
    /// A slide's content changed.
    Slide {
        index: usize,
        before: Arc<Slide>,
        after: Arc<Slide>,
    },
    /// Slides were inserted starting at `at`.
    InsertSlides {
        at: usize,
        slides: Vec<Slide>,
    },
    /// Slides were removed at their pre-removal sorted `(index, slide)` positions, with an
    /// optional blank fallback slide appended when all slides were removed.
    RemoveSlides {
        removed: Vec<(usize, Slide)>,
        fallback: Option<Box<Slide>>,
    },
    /// A single slide was moved from `from` to `to`.
    MoveSlide {
        from: usize,
        to: usize,
    },
    /// One or more slides had their `hidden` flag changed: `(index, before, after)`.
    SetHidden {
        changes: Vec<(usize, bool, bool)>,
    },
    /// Whole-deck replacement (used for collaborative wire sync).
    Deck {
        before: Vec<Slide>,
        after: Vec<Slide>,
    },
    Notes {
        index: usize,
        before: Vec<Paragraph>,
        after: Vec<Paragraph>,
        /// The slide's part after the notes changed, which finds the slide again while shared
        /// after others moved slides (`take_notes`) and on undo.
        part: Option<String>,
        /// True when this step named a slide that had no part before, so taking it back removes
        /// the name and sending it omits `part` for copies that haven't named it yet.
        named: bool,
    },
    Design {
        before: Box<design::Design>,
        after: Box<design::Design>,
    },
    /// The slides are another size, and all that's on them with them.
    Resize {
        change: resize::Change,
        before: Arc<resize::Deck>,
        after: Arc<resize::Deck>,
        /// It puts back what was, which `change` alone gets only close to.
        exact: bool,
    },
    /// A layout got a place for a footer of `kind`, or with `back`, lost it again.
    Place {
        layout: String,
        kind: String,
        parts: Arc<Vec<footers::Changed>>,
        back: bool,
    },
    /// The list of sections changed, or which one some slides are in.
    Sections {
        before: Vec<crate::sections::Section>,
        after: Vec<crate::sections::Section>,
        slides: Vec<sections::Moved>,
    },
    /// What's on a layout or master changed.
    Template {
        before: Arc<Slide>,
        after: Arc<Slide>,
    },
    /// A layout was added, moved or deleted.
    Layout {
        before: Option<Box<designs::LayoutPart>>,
        after: Option<Box<designs::LayoutPart>>,
    },
    /// A master was added or deleted, without its layouts.
    Master {
        before: Option<Box<masters::MasterPart>>,
        after: Option<Box<masters::MasterPart>>,
    },
    /// One color or font of a theme changed, or its name.
    Theme {
        part: String,
        key: String,
        before: String,
        after: String,
    },
    /// An attribute of the presentation's changed ([`footers::SETTINGS`]).
    Setting {
        name: String,
        before: Option<String>,
        after: Option<String>,
    },
}

fn approx_frame_bytes(frame: &Frame) -> usize {
    let mut bytes = std::mem::size_of::<Frame>() + frame.name.capacity() + frame.description.as_ref().map_or(0, String::capacity);
    match &frame.content {
        FrameContent::Shape { text, .. } => {
            if let Some(body) = text {
                bytes += body.paragraphs.iter().map(office_engine::history::approx_para_bytes).sum::<usize>();
            }
        }
        FrameContent::Picture { image } => {
            bytes += image.media.capacity() + image.name.capacity() + image.description.as_ref().map_or(0, String::capacity);
        }
        FrameContent::Table { table } => {
            bytes += table.rows.len() * 128;
            for row in &table.rows {
                for cell in &row.cells {
                    bytes += office_engine::history::approx_blocks_bytes(&cell.blocks);
                }
            }
        }
        FrameContent::Group { frames } => {
            bytes += frames.iter().map(approx_frame_bytes).sum::<usize>();
        }
        FrameContent::Raw { xml, chart_part, edits } => {
            bytes += edits.iter().map(|e| std::mem::size_of_val(e) + e.value.capacity()).sum::<usize>();
            bytes += xml.approx_bytes() + chart_part.as_ref().map_or(0, String::capacity);
        }
    }
    bytes
}

pub(super) fn approx_slide_bytes(slide: &Slide) -> usize {
    std::mem::size_of::<Slide>()
        + slide.frames.iter().map(approx_frame_bytes).sum::<usize>()
        + slide.name.as_ref().map_or(0, String::capacity)
        + slide.part.as_ref().map_or(0, String::capacity)
        + slide.layout.as_ref().map_or(0, String::capacity)
}

/// The one frame that differs between two slides, when nothing else does.
fn changed_frame(was: &Slide, now: &Slide) -> Option<usize> {
    if was.frames.len() != now.frames.len()
        || was.part != now.part
        || was.hidden != now.hidden
        || was.name != now.name
        || was.layout != now.layout
        || was.relationship_source != now.relationship_source
    {
        return None;
    }
    let i = was.frames.iter().zip(&now.frames).position(|(a, b)| a != b)?;
    if was.frames[i].id != now.frames[i].id
        || was.frames[i + 1..] != now.frames[i + 1..]
        || !commands::same_origins(&was.frames[..i], &now.frames[..i])
        || !commands::same_origins(&was.frames[i + 1..], &now.frames[i + 1..])
    {
        return None;
    }
    let same_origin = was.origin.id() == now.origin.id() || comments::only_followed(was, now);
    same_origin.then_some(i)
}

/// Whether the change from `mid` to `after` is more typing in the one frame that the change from
/// `base` to `mid` was typing in ([`merge::carries_on`]).
fn carries_on(base: &Slide, mid: &Slide, after: &Slide) -> bool {
    // A frame without its text, wherever that is in it, and without the size that follows its text.
    fn bare(f: &Frame) -> Frame {
        let mut f = f.clone();
        match &mut f.content {
            FrameContent::Shape { text: Some(t), .. } => {
                t.paragraphs.clear();
                f.shape.xfrm = None;
            }
            FrameContent::Table { table } => {
                table.rows.iter_mut().flat_map(|r| &mut r.cells).for_each(|c| c.blocks.retain(|b| !matches!(b, Block::Paragraph(_))));
            }
            FrameContent::Group { frames } => frames.iter_mut().for_each(|f| *f = bare(f)),
            _ => {}
        }
        f
    }
    let Some(i) = changed_frame(base, mid).filter(|i| changed_frame(mid, after) == Some(*i)) else { return false };
    let (b, m, a) = (&base.frames[i], &mid.frames[i], &after.frames[i]);
    let shell = bare(m);
    // A box moved before it's typed in is a change of its own: someone moving it too only beats that.
    if b.shape.xfrm != m.shape.xfrm && b.content == m.content {
        return false;
    }
    merge::carries_on(&b.paragraphs(), &m.paragraphs(), &a.paragraphs()) && merge::same(&bare(b), &shell) && merge::same(&shell, &bare(a))
}

/// [`carries_on`] for notes, where none at all are an empty paragraph, as they're typed.
fn notes_carry_on(base: &[Paragraph], mid: &[Paragraph], after: &[Paragraph]) -> bool {
    let empty = Paragraph::default();
    let list = |p: &'_ [Paragraph]| -> Vec<Paragraph> {
        if p.is_empty() {
            vec![empty.clone()]
        } else {
            p.to_vec()
        }
    };
    let (b, m, a) = (list(base), list(mid), list(after));
    merge::carries_on(&b.iter().collect::<Vec<_>>(), &m.iter().collect::<Vec<_>>(), &a.iter().collect::<Vec<_>>())
}

impl Step for SStep {
    fn absorb(&mut self, next: &Self) -> bool {
        match (self, next) {
            (SStep::Slide { index, after, .. }, SStep::Slide { index: i2, before: b2, after: a2 })
                if index == i2 && (Arc::ptr_eq(after, b2) || **after == **b2) =>
            {
                *after = Arc::clone(a2);
                true
            }
            (SStep::Template { after, .. }, SStep::Template { before: b2, after: a2 })
                if after.part == b2.part && (Arc::ptr_eq(after, b2) || **after == **b2) =>
            {
                *after = Arc::clone(a2);
                true
            }
            _ => false,
        }
    }

    fn follow(&mut self, next: &Self) -> bool {
        match (self, next) {
            (SStep::Slide { index, before, after }, SStep::Slide { index: i2, before: b2, after: a2 })
                if index == i2 && (Arc::ptr_eq(after, b2) || **after == **b2) && carries_on(before, after, a2) =>
            {
                *after = Arc::clone(a2);
                true
            }
            (
                SStep::Notes { index, before, after, part, .. },
                SStep::Notes { index: i2, before: b2, after: a2, part: p2, named: false },
            ) if index == i2 && part == p2 && after == b2 && notes_carry_on(before, after, a2) => {
                after.clone_from(a2);
                true
            }
            _ => false,
        }
    }

    fn approx_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + match self {
                SStep::Slide { before, after, .. } => approx_slide_bytes(before) + approx_slide_bytes(after),
                SStep::InsertSlides { slides, .. } => slides.iter().map(approx_slide_bytes).sum(),
                SStep::RemoveSlides { removed, fallback } => {
                    removed.iter().map(|(_, s)| approx_slide_bytes(s)).sum::<usize>() + fallback.as_deref().map_or(0, approx_slide_bytes)
                }
                SStep::MoveSlide { .. } => 0,
                SStep::SetHidden { changes } => changes.capacity() * std::mem::size_of::<(usize, bool, bool)>(),
                SStep::Deck { before, after } => {
                    before.iter().map(approx_slide_bytes).sum::<usize>() + after.iter().map(approx_slide_bytes).sum::<usize>()
                }
                SStep::Notes { before, after, .. } => {
                    before.iter().map(office_engine::history::approx_para_bytes).sum::<usize>()
                        + after.iter().map(office_engine::history::approx_para_bytes).sum::<usize>()
                }
                SStep::Design { before, after } => before.approx_bytes() + after.approx_bytes(),
                SStep::Resize { before, after, .. } => before.approx_bytes() + after.approx_bytes(),
                SStep::Place { parts, .. } => parts.iter().map(|(_, a, b)| a.root.approx_bytes() + b.root.approx_bytes()).sum(),
                SStep::Setting { .. } => 0,
                SStep::Template { before, after } => approx_slide_bytes(before) + approx_slide_bytes(after),
                SStep::Layout { before, after } => [before, after].into_iter().flatten().map(|l| l.xml.root.approx_bytes()).sum(),
                SStep::Master { before, after } => {
                    [before, after].into_iter().flatten().map(|m| m.xml.root.approx_bytes() + m.theme.1.root.approx_bytes()).sum()
                }
                SStep::Theme { before, after, .. } => before.len() + after.len(),
                SStep::Sections { before, after, slides } => (before.len() + after.len() + slides.len()) * 128,
            }
    }
}

pub struct SlidesView {
    pub doc: Document,
    pub(crate) art: art::ArtSet,
    pub(crate) tables: table_style::TableStyles,
    pub(crate) measure: Measure,
    pub(crate) styles: Styles,
    pub(crate) cache: flow::Cache,
    graphics: graphics::Graphics,
    pub(crate) sel: Sel,
    pub(crate) history: History<SStep, Sel>,
    pub(crate) saved: u64,
    pub(crate) styles_sent: usize,
    /// Each slide's revision: goes up when the slide changes, so drawings can be reused.
    pub(crate) revisions: Vec<u64>,
    pub(crate) next_revision: u64,
    pub(crate) theme_ver: u64,
    pub(crate) layouts_ver: u64,
    pub(crate) slides_meta_ver: u64,
    pub(crate) elements_ver: u64,
    pub(crate) slides_rev_ver: u64,
    /// The empty paragraph whose bullet shows because the caret is in it (slide, frame,
    /// paragraph), as last drawn.
    pub(crate) caret_shown: Option<(usize, u32, u32)>,
    /// The WordArt being edited (slide, frame), which shows flat, as last drawn.
    pub(crate) flat_shown: Option<(usize, u32)>,
    /// Where the up and down arrows aim while editing text.
    pub(crate) goal_x: Option<f64>,
    /// The click in the text being edited that a drag carries on from.
    pub(crate) pressed: Option<Press>,
    /// Formatting picked with a caret while editing, for the next text typed.
    pub(crate) pending: Option<RunProps>,
    /// Says whether a chart on the clipboard was copied here, so that its parts are here already.
    pub(crate) chart_clipboard_scope: std::sync::OnceLock<Option<[u8; 16]>>,
    /// Set while the presentation is shared with other copies (see `collab`).
    /// Another copy changed the document since it was saved here, while shared. Their changes
    /// aren't in the undo history, which [`Self::is_dirty`] otherwise goes by.
    pub(crate) others_changed: bool,
    pub(crate) replica: Option<office_engine::collab::Replica<SStep>>,
    /// The changes made since an agent's first, to undo the agent's (see `agents`).
    pub(crate) trail: Option<office_engine::trail::Trail<SStep>>,
    /// What the last undo or redo left as it is, since someone else changed it after.
    pub(crate) undo_stays: office_engine::collab::Stays,
    pub(crate) journal: Option<office_engine::collab::Journal<SStep>>,
    /// Whether changes are being written for crash recovery, not for others.
    pub(super) taking_recovery: bool,
    /// Pictures added since the file was opened that the last recovery snapshot has.
    pub(super) snapshot_media: std::collections::HashSet<String>,
    /// The big ones among those that no slide showed then, so the snapshot hasn't got them.
    pub(super) snapshot_lacks: Vec<String>,
    /// Frames whose text or size changed since [`Self::fit_text`] last ran: the slide, and the ids of
    /// the groups each is in and its own.
    pub(crate) to_fit: Vec<(usize, Vec<u32>)>,
    /// Changes to the layer's own tables (copied notes) to send with the next shared change.
    pub(crate) collab_extra: Vec<serde_json::Value>,
    /// The layouts' and masters' revisions as slides (see [`designs`]).
    pub(crate) design_revisions: Vec<u64>,
    /// Layouts' new places for footers, to go with the change being made.
    pub(crate) placed: Vec<SStep>,
    /// Last snapshot of an edited slide `(index, revision, slide)` so consecutive text edits
    /// reuse `before` without re-cloning the entire slide and hit `Arc::ptr_eq` in `absorb`.
    pub(crate) last_slide_arc: Option<(usize, u64, Arc<Slide>)>,
    /// Cached per-frame `Element`s for the active slide so single-frame text edits only
    /// recompute and re-serialize the changed frame.
    pub(crate) elements_cache: Option<elements::ElementsCache>,
    /// Whether this view's `FlowCache` cached an unloaded inline equation before on-demand arrived.
    cached_math_fallback: bool,
}

/// A slide drawn.
#[derive(Clone, Debug, Serialize)]
pub struct SlidePaint {
    pub width: f64,
    pub height: f64,
    pub items: Vec<Item>,
}

impl SlidesView {
    pub fn open(bytes: &[u8]) -> office_core::Result<SlidesView> {
        Self::open_arc(std::sync::Arc::from(bytes))
    }

    /// Opens a PowerPoint file whose bytes are already shared, without copying its zip again.
    pub fn open_arc(bytes: std::sync::Arc<[u8]>) -> office_core::Result<SlidesView> {
        let doc = Compiler::new().with_layer(Decks).read_arc_as::<Pptx>(bytes, Some("deck.pptx"))?;
        Ok(SlidesView::from_document(doc))
    }

    /// A new 16:9 deck: a title slide and a content slide to duplicate.
    pub fn blank() -> SlidesView {
        let mut doc = Document::new(Kind::Slides);
        let size = SlideSize::default();
        let title = templates::initial_slide("title", templates::plain_title(1.0, 1.0));
        let content = templates::initial_slide("titleAndContent", templates::plain_content(1.0, 1.0));
        doc.body = Body::Slides { size, slides: vec![title, content] };
        let bytes = Compiler::new().with_layer(Decks).write_as::<Pptx>(&doc).expect("a new deck writes");
        SlidesView::open(&bytes).expect("a new deck reads")
    }

    pub fn from_document(doc: Document) -> SlidesView {
        let art = art::ArtSet::read(&doc);
        let tables = table_style::TableStyles::read(&doc);
        let n = slides_of(&doc).len();
        SlidesView {
            doc,
            art,
            tables,
            measure: Measure::new(),
            styles: Styles::new(),
            cache: flow::Cache::new(),
            graphics: graphics::Graphics::of_deck(),
            sel: Sel::default(),
            history: History::new(),
            saved: 0,
            styles_sent: 0,
            revisions: (1..=n as u64).collect(),
            next_revision: n as u64 + 1,
            theme_ver: 1,
            layouts_ver: 1,
            slides_meta_ver: 1,
            elements_ver: 1,
            slides_rev_ver: 1,
            caret_shown: None,
            flat_shown: None,
            goal_x: None,
            pressed: None,
            pending: None,
            chart_clipboard_scope: Default::default(),
            others_changed: false,
            replica: None,
            trail: None,
            undo_stays: Default::default(),
            journal: None,
            taking_recovery: false,
            snapshot_media: Default::default(),
            snapshot_lacks: Vec::new(),
            collab_extra: Vec::new(),
            design_revisions: Vec::new(),
            placed: Vec::new(),
            to_fit: Vec::new(),
            last_slide_arc: None,
            elements_cache: None,
            cached_math_fallback: false,
        }
    }

    /// Whether opening this deck needs `office_slides_on_demand.wasm` before first paint.
    pub fn needs_on_demand(&self) -> bool {
        on_demand::needed(&self.doc, &self.art)
    }

    pub fn save(&mut self) -> office_core::Result<Vec<u8>> {
        Compiler::new().with_layer(Decks).write_as::<Pptx>(&self.to_write())
    }

    /// The document as it goes in a file: in a group, a placeholder is one only while it's open here.
    fn to_write(&self) -> std::borrow::Cow<'_, Document> {
        if !self.slides().iter().any(placeholder::grouped) {
            return std::borrow::Cow::Borrowed(&self.doc);
        }
        let mut doc = self.doc.clone();
        if let Body::Slides { slides, .. } = &mut doc.body {
            for (slide, own) in slides.iter_mut().zip(self.slides()) {
                for f in &mut slide.frames {
                    placeholder::write_out_members(&self.doc, &self.art, own, f);
                }
            }
        }
        std::borrow::Cow::Owned(doc)
    }

    pub fn mark_saved(&mut self) {
        self.saved = self.history.version();
        self.others_changed = false;
    }

    pub fn is_dirty(&self) -> bool {
        self.history.version() != self.saved || self.others_changed
    }

    pub fn slides(&self) -> &[Slide] {
        slides_of(&self.doc)
    }

    /// Whether a slide has a LaTeX or native Office Math equation, so the app can send the math
    /// font before drawing.
    pub fn has_math(&self) -> bool {
        fn has_inline_math(p: &Paragraph) -> bool {
            p.content.iter().any(|i| matches!(i, office_core::model::Inline::Raw { xml } if math::equation(xml).is_some()))
        }
        fn any(frames: &[Frame]) -> bool {
            frames.iter().any(|f| {
                if f.description.as_deref().is_some_and(|d| d.starts_with(commands::LATEX_MATH_PREFIX)) {
                    return true;
                }
                match &f.content {
                    FrameContent::Group { frames } => any(frames),
                    FrameContent::Shape { text: Some(body), .. } => body.paragraphs.iter().any(has_inline_math),
                    FrameContent::Table { table } => table
                        .rows
                        .iter()
                        .flat_map(|r| &r.cells)
                        .any(|c| c.blocks.iter().any(|b| matches!(b, Block::Paragraph(p) if has_inline_math(p)))),
                    _ => false,
                }
            })
        }
        self.slides().iter().any(|s| any(&s.frames))
    }

    pub(crate) fn slides_mut(&mut self) -> &mut Vec<Slide> {
        self.last_slide_arc = None;
        self.elements_cache = None;
        self.slides_mut_keeping_cache()
    }

    pub(super) fn slides_mut_keeping_cache(&mut self) -> &mut Vec<Slide> {
        match &mut self.doc.body {
            Body::Slides { slides, .. } => slides,
            _ => panic!("a slides view holds slides"),
        }
    }

    /// The slide size in pixels.
    pub fn size(&self) -> (f64, f64) {
        match &self.doc.body {
            Body::Slides { size, .. } => (size.width.0 as f64 / 9525.0, size.height.0 as f64 / 9525.0),
            _ => (1280.0, 720.0),
        }
    }

    /// Each slide's revision (see the field).
    pub fn revisions(&self) -> &[u64] {
        &self.revisions
    }

    pub fn versions(&self) -> [u64; 5] {
        [self.theme_ver, self.layouts_ver, self.slides_meta_ver, self.elements_ver, self.slides_rev_ver]
    }

    /// Notes that slide `index`'s drawn content changed (does not force full-deck metadata
    /// serialization unless the slide has no part name and synthesizes its id from its revision).
    pub(crate) fn touch(&mut self, index: usize) {
        if let Some(at) = index.checked_sub(DESIGNS) {
            return self.redraw_design(at);
        }
        if let Some(r) = self.revisions.get_mut(index) {
            *r = self.next_revision;
            self.next_revision += 1;
        }
        self.slides_rev_ver += 1;
        self.elements_ver += 1;
        if self.elements_cache.as_ref().is_some_and(|c| c.index == index) {
            self.elements_cache = None;
        }
        if self.slides().get(index).is_some_and(|s| s.part.is_none()) {
            self.slides_meta_ver += 1;
        }
    }

    /// Touches slide `index` when only top-level frame `frame_id` changed, keeping cached
    /// `Element`s for all other frames on the slide.
    pub(crate) fn touch_frame(&mut self, index: usize, frame_id: u32) {
        if let Some(at) = index.checked_sub(DESIGNS) {
            return self.redraw_design(at);
        }
        if let Some(r) = self.revisions.get_mut(index) {
            *r = self.next_revision;
            self.next_revision += 1;
        }
        self.slides_rev_ver += 1;
        self.elements_ver += 1;
        if let Some(cache) = &mut self.elements_cache {
            if cache.index == index {
                cache.dirty_frames.push(frame_id);
            } else {
                self.elements_cache = None;
            }
        }
        if self.slides().get(index).is_some_and(|s| s.part.is_none()) {
            self.slides_meta_ver += 1;
        }
    }

    /// Every slide changed (theme or fonts changed).
    pub(crate) fn touch_all(&mut self) {
        // Cached items refer to this view's append-only styles and measured text.
        // A theme, package or font change starts a fresh generation.
        // Letters' outlines are by font and text, so they stay, and so do the looks styles have.
        let old = std::mem::take(&mut self.graphics);
        (self.graphics.outlines, self.graphics.looks) = (old.outlines, old.looks);
        let n = self.slides().len();
        self.revisions = (0..n as u64).map(|i| self.next_revision + i).collect();
        self.next_revision += n as u64;
        self.slides_meta_ver += 1;
        self.slides_rev_ver += 1;
        self.elements_ver += 1;
        self.last_slide_arc = None;
        self.elements_cache = None;
    }

    /// Whether the layout or master puts the slide's number on it.
    fn art_has_slidenum(&self, index: usize) -> bool {
        let (layout, master) = self.art.chain(self.slides()[index].layout.as_deref());
        [layout, master].into_iter().flatten().any(|a| frames_have_slidenum(&a.frames))
    }

    /// Bumps only slides from `from_index` onward that show a dynamic slide number (`slidenum`),
    /// avoiding full-deck thumbnail invalidation when slides are inserted, removed, or reordered.
    pub(crate) fn bump_slidenums(&mut self, from_index: usize) {
        let n = self.slides().len();
        for i in from_index..n {
            if slide_has_slidenum(&self.slides()[i]) || self.art_has_slidenum(i) {
                self.touch(i);
            }
        }
        self.slides_meta_ver += 1;
        self.slides_rev_ver += 1;
        self.elements_ver += 1;
    }

    /// The frame and paragraph the caret is in on slide `index`, while editing text outside a table.
    pub(crate) fn caret_para(&self, index: usize) -> Option<(u32, u32)> {
        let e = self.sel.editing.as_ref().filter(|_| index == self.sel.active)?;
        e.sel.focus.path.container().is_empty().then(|| (e.frame, e.sel.focus.path.block()))
    }

    /// Whether a frame's text isn't where it's laid out, as WordArt that's bent and text on a shape turned in 3-D
    /// aren't: not the one being edited here.
    pub(crate) fn is_bent(&self, slide: usize, id: u32) -> bool {
        self.sel.editing.as_ref().is_none_or(|e| e.frame != id || slide != self.sel.active)
            && (self.is_word_art(slide, id) || self.solid(slide, id).is_some_and(|s| s.moves_text()))
    }

    fn is_word_art(&self, slide: usize, id: u32) -> bool {
        let Some(s) = self.slide(slide) else { return false };
        let Some(f) = find_frame(&s.frames, id) else { return false };
        let (layout, master) = self.art.chain(s.layout.as_deref());
        if !art::frame_has_warp(f) && !layout.is_some_and(|l| l.has_wordart) && !master.is_some_and(|m| m.has_wordart) {
            return false;
        }
        wordart::of(&text::cascade_with(&self.doc, layout, master, f).bodies).is_some()
    }

    /// How a shape looks in three dimensions, if it isn't flat.
    fn solid(&self, slide: usize, id: u32) -> Option<solid::Solid> {
        let s = self.slide(slide)?;
        let f = find_frame(&s.frames, id)?;
        let (layout, master) = self.art.chain(s.layout.as_deref());
        let own_sp = f.origin.get().and_then(|o| o.child(office_core::xml::ns::P, "spPr"));
        let own_style = f
            .origin
            .get()
            .and_then(|o| o.child(office_core::xml::ns::P, "style"))
            .and_then(|st| st.child(office_core::xml::ns::A, "effectRef"));
        if !own_sp.is_some_and(art::sp_pr_has_solid)
            && !layout.is_some_and(|l| l.has_solid)
            && !master.is_some_and(|m| m.has_solid)
            && own_style.is_none_or(|e| e.attr("idx").is_none_or(|i| i == "0"))
        {
            return None;
        }
        draw::solid_of(&text::Paint::new(&self.doc, s), f, &text::cascade_with(&self.doc, layout, master, f))
    }

    /// The texts whose outlines the slides drawn so far still need, for the host to give.
    pub fn take_wanted_outlines(&mut self) -> Vec<wordart::Request> {
        self.graphics.outlines.take_wanted()
    }

    /// Outlines from the host, in the order they were asked for. The slides that show them have to be
    /// drawn again.
    pub fn give_outlines(&mut self, requests: Vec<wordart::Request>, answers: Vec<Option<wordart::Answer>>) {
        self.graphics.outlines.give(requests, answers);
    }

    /// Asks for the outlines of all the deck's WordArt, by drawing the slides that have any.
    pub fn want_outlines(&mut self, host: &mut dyn Measurer) {
        let any_art_warp = self.art.parts.values().any(|a| a.has_wordart);
        for i in 0..self.slides().len() {
            let has_warp = {
                let slide = &self.slides()[i];
                if art::frames_have_warp(&slide.frames) {
                    true
                } else if any_art_warp {
                    let (layout, master) = self.art.chain(slide.layout.as_deref());
                    if !layout.is_some_and(|l| l.has_wordart) && !master.is_some_and(|m| m.has_wordart) {
                        false
                    } else {
                        fn any(frames: &[Frame], bent: &dyn Fn(&Frame) -> bool) -> bool {
                            frames.iter().any(|f| match &f.content {
                                FrameContent::Group { frames } => any(frames, bent),
                                _ => bent(f),
                            })
                        }
                        let bent = |f: &Frame| wordart::of(&text::cascade_with(&self.doc, layout, master, f).bodies).is_some();
                        let art = [layout, master].into_iter().flatten().any(|a| any(&a.frames, &bent));
                        art || any(&slide.frames, &bent)
                    }
                } else {
                    false
                }
            };
            if has_warp {
                self.paint_standalone(host, i);
            }
        }
    }

    /// After a command: redraws the slide where an empty paragraph's bullet shows or goes as the
    /// caret moves into or out of it, and WordArt and 3-D shapes as editing them starts or ends.
    pub fn sync_caret(&mut self) {
        let active = self.sel.active;
        let flat = self.sel.editing.as_ref().map(|e| (active, e.frame));
        let flat = flat.filter(|&(slide, id)| self.is_word_art(slide, id) || self.solid(slide, id).is_some());
        if flat != self.flat_shown {
            for (slide, _) in [self.flat_shown, flat].into_iter().flatten() {
                self.touch(slide);
            }
            self.flat_shown = flat;
        }
        let now = self.caret_para(active).filter(|&(id, i)| {
            self.slide(active).and_then(|s| find_frame(&s.frames, id)).is_some_and(|f| match &f.content {
                FrameContent::Shape { text: Some(body), .. } => {
                    body.paragraphs.get(i as usize).is_some_and(|p| office_engine::text::flat(p).text.trim().is_empty())
                }
                _ => false,
            })
        });
        let now = now.map(|(id, i)| (active, id, i));
        if now != self.caret_shown {
            for (slide, _, _) in [self.caret_shown, now].into_iter().flatten() {
                self.touch(slide);
            }
            self.caret_shown = now;
        }
    }

    /// Draws a slide.
    pub fn paint(&mut self, host: &mut dyn Measurer, index: usize) -> SlidePaint {
        self.paint_with_caret(host, index, self.caret_para(index))
    }

    /// Draws for export without the empty bullet shown only at the editing caret.
    pub fn paint_standalone(&mut self, host: &mut dyn Measurer, index: usize) -> SlidePaint {
        self.paint_with_caret(host, index, None)
    }

    fn paint_with_caret(&mut self, host: &mut dyn Measurer, index: usize, caret: Option<(u32, u32)>) -> SlidePaint {
        let (w, h) = self.size();
        let SlidesView { doc, art, tables, measure, styles, cache, graphics, cached_math_fallback, .. } = self;
        let Some(slide) = designs::slide_in(doc, index) else { return SlidePaint { width: w, height: h, items: Vec::new() } };
        let mut items = Vec::new();
        let mut ctx = Ctx { host, measure, styles };
        let mut d = draw::Drawer { doc, art, tables, ctx: &mut ctx, cache, graphics, caret };
        d.slide(slide, &mut items, w, h);
        if on_demand::take_math_fallback() {
            *cached_math_fallback = true;
        }
        SlidePaint { width: display::r(w), height: display::r(h), items }
    }

    /// Draws a slide directly to escaped HTML, bypassing JSON display-list serialization.
    pub fn paint_html<F>(&mut self, host: &mut dyn Measurer, index: usize, prefix: &str, media: &mut F) -> String
    where
        F: FnMut(&str) -> Option<String>,
    {
        let p = self.paint(host, index);
        office_engine::html::render_items_html(&p.items, prefix, &self.styles, &mut self.measure, host, media)
    }

    /// Paint styles the host hasn't had yet.
    pub fn new_styles(&mut self) -> Vec<office_engine::style::PaintStyle> {
        let out = display::styles_since(&self.styles, self.styles_sent);
        self.styles_sent = self.styles.len();
        out
    }

    pub fn fonts_changed(&mut self) {
        self.measure.clear();
        self.cache.clear();
        self.cached_math_fallback = false;
        self.touch_all();
    }

    /// Clears caches that may hold fallback drawings or metadata from before
    /// `office_slides_on_demand.wasm` arrived, and bumps slide/element versions so the UI redraws.
    pub fn on_demand_arrived(&mut self) {
        self.graphics.clear_drawn();
        self.cache.clear();
        self.cached_math_fallback = false;
        self.elements_cache = None;
        self.touch_all();
        self.slides_meta_ver += 1;
    }

    /// Whether drawing since `on_demand::reset_draw_fallback` used a fallback, or this document's
    /// flow cache still holds an unloaded inline equation.
    pub fn had_draw_fallback(&self) -> bool {
        on_demand::had_draw_fallback() || (!on_demand::is_here() && self.cached_math_fallback)
    }

    /// A picture's bytes: from the presentation's media, or a part in the package (pictures on
    /// layouts, masters and backgrounds).
    pub fn media(&self, id: &str) -> Option<std::sync::Arc<[u8]>> {
        if let Ok(b) = self.doc.media_bytes(id) {
            return Some(b);
        }
        self.doc.package.as_ref()?.part_arc(id).ok()
    }

    /// [`Self::media`] piece by piece (see [`office_core::opc::Package::read_part`]).
    pub fn read_media(&self, id: &str, sink: &mut dyn FnMut(usize, &[u8]) -> bool) -> bool {
        if let Some(office_core::model::Media { data: office_core::model::MediaData::Bytes(b), .. }) = self.doc.media(id) {
            sink(b.len(), b);
            return true;
        }
        self.doc.package.as_ref().is_some_and(|p| p.read_part(id, sink).is_ok())
    }

    pub fn media_type(&self, id: &str) -> Option<String> {
        self.doc.media(id).map(|m| m.content_type.clone()).or_else(|| self.doc.package.as_ref()?.content_type(id).map(str::to_string))
    }
}

pub(crate) fn slide_has_slidenum(slide: &Slide) -> bool {
    frames_have_slidenum(&slide.frames)
}

fn frames_have_slidenum(frames: &[Frame]) -> bool {
    frames.iter().any(|f| {
        if f.placeholder.as_ref().is_some_and(|p| p.kind.as_deref() == Some("sldNum")) {
            return true;
        }
        match &f.content {
            FrameContent::Shape { text: Some(body), .. } => body.paragraphs.iter().any(|p| {
                p.content.iter().any(|i| {
                    matches!(i, office_core::model::Inline::Raw { xml } if xml.is(office_core::xml::ns::A, "fld") && xml.attr("type") == Some("slidenum"))
                })
            }),
            FrameContent::Group { frames } => frames_have_slidenum(frames),
            _ => false,
        }
    })
}

pub(crate) fn slides_of(doc: &Document) -> &[Slide] {
    match &doc.body {
        Body::Slides { slides, .. } => slides,
        _ => &[],
    }
}

/// A frame's paragraphs as blocks, for the engine's editing, and back.
pub(crate) fn text_blocks(body: &mut TextBody) -> Vec<Block> {
    std::mem::take(&mut body.paragraphs).into_iter().map(Block::Paragraph).collect()
}

pub(crate) fn from_blocks(body: &mut TextBody, blocks: Vec<Block>) {
    body.paragraphs = blocks
        .into_iter()
        .filter_map(|b| match b {
            Block::Paragraph(p) => Some(p),
            _ => None,
        })
        .collect();
    if body.paragraphs.is_empty() {
        body.paragraphs.push(Paragraph::default());
    }
}

/// The frame with `id`, searching into groups.
pub(crate) fn find_frame(frames: &[Frame], id: u32) -> Option<&Frame> {
    for f in frames {
        if f.id == id {
            return Some(f);
        }
        if let FrameContent::Group { frames } = &f.content {
            if let Some(x) = find_frame(frames, id) {
                return Some(x);
            }
        }
    }
    None
}

pub(crate) fn find_frame_mut(frames: &mut [Frame], id: u32) -> Option<&mut Frame> {
    for f in frames {
        if f.id == id {
            return Some(f);
        }
        if let FrameContent::Group { frames } = &mut f.content {
            if let Some(x) = find_frame_mut(frames, id) {
                return Some(x);
            }
        }
    }
    None
}

/// A frame id no frame on the slide (or in its groups) has, for a new frame. While shared, each
/// copy takes ids from its own range (`seed`, from [`SlidesView::frame_seed`]), so two people
/// adding frames to one slide at once don't give them the same id.
pub(crate) fn new_frame_id(frames: &[Frame], seed: Option<u32>) -> u32 {
    const BAND: u32 = 0x1000;
    let Some(seed) = seed else { return free_id(frames) };
    let start = 0x1_0000 + (seed % 0x7fff) * BAND;
    fn highest(frames: &[Frame], range: std::ops::Range<u32>) -> Option<u32> {
        frames
            .iter()
            .flat_map(|f| {
                let inner = match &f.content {
                    FrameContent::Group { frames } => highest(frames, range.clone()),
                    _ => None,
                };
                [Some(f.id).filter(|id| range.contains(id)), inner]
            })
            .flatten()
            .max()
    }
    match highest(frames, start..start + BAND) {
        None => start,
        Some(id) if id + 1 < start + BAND => id + 1,
        Some(_) => free_id(frames),
    }
}

/// A frame id no frame on the slide (or in its groups) has.
pub(crate) fn free_id(frames: &[Frame]) -> u32 {
    fn collect(frames: &[Frame], used: &mut std::collections::HashSet<u32>, max: &mut u32) {
        for f in frames {
            used.insert(f.id);
            *max = (*max).max(f.id);
            if let FrameContent::Group { frames } = &f.content {
                collect(frames, used, max);
            }
        }
    }
    let mut used = std::collections::HashSet::new();
    let mut max = 1u32;
    collect(frames, &mut used, &mut max);
    if let Some(next) = max.checked_add(1) {
        return next;
    }
    (2..=u32::MAX).find(|id| !used.contains(id)).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod chart_tests;
#[cfg(test)]
mod look_tests;
#[cfg(test)]
mod looks_tests;
#[cfg(test)]
mod painter_tests;
#[cfg(test)]
mod reopened_tests;
#[cfg(test)]
mod shapes_tests;
#[cfg(test)]
mod tests;
