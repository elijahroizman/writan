//! Editing presentations: picking and arranging frames, formatting them, typing in them, slides
//! and their notes and transitions, and undo.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use office_core::drawing::{Fill, Xfrm};
use office_core::formats::common::{from_media_ref, from_slide_ref, media_ref, name_pictures};
use office_core::formats::{
    common::names_parts,
    dml::{keep_link_color, PPR},
    pptx::{
        self,
        chart_table::ChartTable,
        comments::{follow_text, without},
    },
    xlsx::chart::CHART_TYPE,
};
use office_core::model::{
    Align, Baseline, Block, Cell, ChartEdit, ChartField, ChartGrouping, ChartKind, Frame, FrameContent, Image, Inline, LineSpacing, Origin,
    ParaProps, Paragraph, Row, RunProps, Slide, Strike, Table, TextBody,
};
use office_core::units::{Angle, Emu, FontSize, Percent};
use office_core::xml::{ns, Element};
use office_engine::collab::{self, Stays};
use office_engine::display::{self, r, Rect};
use office_engine::edit::{self, Edit};
use office_engine::flow;
use office_engine::measure::Measurer;
use office_engine::para::{self, Ctx, LineEnd};
use office_engine::pos::{self, Path, Pos, Press, Selection};
use office_engine::text;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::draw::{Boxed, Drawer, Map};
use super::placeholder;
use super::text::{TextFlow, LVL_NAMES};
use super::{find_frame, find_frame_mut, from_blocks, new_frame_id, text_blocks, Editing, SStep, Sel, SlidesView};
use crate::timing::Timing;

pub(super) fn px_emu(v: f64) -> Emu {
    Emu((v * 9525.0).round() as i64)
}

/// Where the caret and selection show while text is edited: in the frame's own coordinates,
/// with the frame's box (which may be rotated).
#[derive(Clone, Debug, Default, Serialize)]
pub struct TextOverlay {
    pub frame: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub rot: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caret: Option<(f64, f64, f64)>,
    pub rects: Vec<Rect>,
}

/// Where someone else is on the slide shown (see `SlidesView::remote_overlay`).
#[derive(Clone, Debug, Default, Serialize)]
pub struct RemoteOverlay {
    pub boxes: Vec<FrameBox>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<TextOverlay>,
}

/// A frame's box on the slide, in pixels.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct FrameBox {
    pub id: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub rot: f64,
}

/// Where ranges of a frame's text are: the frame's box, and rectangles inside it tagged with
/// the index of the range they underline (see `SlidesView::text_ranges`).
#[derive(Clone, Debug, Serialize)]
pub struct RangeBoxes {
    pub frame: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub rot: f64,
    pub rects: Vec<(usize, f64, f64, f64, f64)>,
}

/// A change to a frame's text formatting, from the inspector.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TextPatch {
    pub font_family: Option<String>,
    /// Points.
    pub font_size: Option<f64>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strikethrough: Option<bool>,
    /// As [`office_core::drawing::look::say`] says it.
    pub color: Option<String>,
    pub align: Option<String>,
    /// `super`, `sub` or `none`.
    pub script: Option<String>,
    /// A color as `color` is, or `none`.
    pub highlight: Option<String>,
    /// Times a single line's.
    pub line_spacing: Option<f64>,
    /// Points.
    pub space_before: Option<f64>,
    pub space_after: Option<f64>,
}

/// Frame media ids belong to the source deck. Carry the referenced bytes so paste can
/// allocate ids in a different deck, including when that deck already uses the same ids.
#[derive(Serialize, Deserialize)]
struct FrameClipboard {
    frames: Vec<Frame>,
    #[serde(default)]
    media: BTreeMap<String, ClipboardMedia>,
    /// The markup each frame was read from, which holds what the model doesn't (a shape's
    /// theme outline, where its text sits), in [`for_each_origin`] order. Markup that names
    /// the source slide's other parts is left out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    origins: Vec<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    charts: Option<ClipboardCharts>,
    /// How they're animated ([`crate::timing::copied`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    animations: Vec<(usize, crate::timing::Start, String)>,
    /// How its videos and sounds play, by the ids they had.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    clips: Vec<(u32, crate::timing::Playing)>,
    /// The deck whose slides its clicks go to, and which has the media that's too big to come along ([`MOST_COPIED`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    deck: Option<[u8; 16]>,
}

/// The biggest video or sound, in bytes, that's copied as it is: the clipboard is text.
const MOST_COPIED: usize = 16 << 20;

#[derive(Serialize, Deserialize)]
struct ClipboardCharts {
    scope: [u8; 16],
    parts: Vec<String>,
    /// The parts and what they need (a chart's workbook), for pasting in another deck.
    #[serde(default)]
    carried: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClipboardMedia {
    content_type: String,
    bytes: Vec<u8>,
}

impl TextPatch {
    fn apply(&self, r: &mut RunProps) {
        if let Some(f) = &self.font_family {
            r.font = Some(f.clone());
        }
        if let Some(s) = self.font_size {
            r.size = Some(FontSize::from_points(s.clamp(1.0, 4000.0)));
        }
        if let Some(b) = self.bold {
            r.bold = Some(b);
        }
        if let Some(i) = self.italic {
            r.italic = Some(i);
        }
        if let Some(u) = self.underline {
            r.underline = Some(if u { "single".into() } else { "none".into() });
        }
        if let Some(s) = self.strikethrough {
            r.strike = Some(if s { Strike::Single } else { Strike::None });
        }
        if let Some(c) = &self.color {
            r.color = office_core::drawing::color::said(c);
        }
        if let Some(s) = &self.script {
            r.baseline = match s.as_str() {
                "super" => Some(Baseline::Superscript),
                "sub" => Some(Baseline::Subscript),
                _ => None,
            };
        }
        if let Some(c) = &self.highlight {
            r.highlight = office_core::drawing::color::said(c);
        }
    }

    /// Whether any of it is for letters.
    fn has_letters(&self) -> bool {
        let TextPatch { font_family, font_size, bold, italic, underline, strikethrough, color, script, highlight, .. } = self;
        let flags = [bold, italic, underline, strikethrough].iter().any(|f| f.is_some());
        flags || font_size.is_some() || [font_family, color, script, highlight].iter().any(|s| s.is_some())
    }

    /// What of it is for whole paragraphs, if any is.
    fn paragraph(&self) -> Option<ParaProps> {
        let points = |v: Option<f64>| v.map(|v| Emu::from_points(v.clamp(0.0, 1584.0)));
        let props = ParaProps {
            align: self.align.as_deref().map(|align| match align {
                "center" => Align::Center,
                "right" => Align::Right,
                "justify" => Align::Justify,
                _ => Align::Left,
            }),
            line_spacing: self
                .line_spacing
                .map(|v| LineSpacing::Multiple(Percent((v.clamp(0.1, 10.0) * Percent::WHOLE as f64).round() as i32))),
            space_before: points(self.space_before),
            space_after: points(self.space_after),
            ..Default::default()
        };
        (!props.is_empty()).then_some(props)
    }
}

impl SlidesView {
    // ---- recording changes ----

    pub(crate) fn record(&mut self, mut steps: Vec<SStep>, before: Sel, kind: Option<&'static str>) {
        if !self.placed.is_empty() {
            // After a new theme, which the places are on.
            let at = steps.iter().take_while(|s| matches!(s, SStep::Design { .. })).count();
            steps.splice(at..at, std::mem::take(&mut self.placed));
        }
        let after = self.sel.clone();
        self.shared_made(&steps);
        self.note_retyped(&steps);
        self.history.record(steps, before, after, kind);
        self.goal_x = None;
    }

    /// Changes slide `index` through `f`, as one undo step.
    pub(crate) fn change_slide(&mut self, index: usize, kind: Option<&'static str>, f: impl FnOnce(&mut Slide)) {
        if index >= super::DESIGNS {
            return self.change_design(index, kind, f);
        }
        let rev = self.revisions.get(index).copied().unwrap_or(0);
        let before = match self.last_slide_arc.as_ref() {
            Some((i, r, arc)) if *i == index && *r == rev => Arc::clone(arc),
            _ => {
                let Some(s) = self.slides().get(index) else { return };
                Arc::new(s.clone())
            }
        };
        let sel = self.sel.clone();
        let mut after = (*before).clone();
        f(&mut after);
        if super::comments::has_any(&before) {
            follow_text(&before, &mut after);
            super::comments::follow_cells(&before, &mut after);
        }
        self.follow_lines(&before, &mut after);
        if crate::timing::has(&before) {
            crate::timing::follow(&before, &mut after);
        }
        // Origins never make two slides unequal, so a change only to a frame's XML (a crop that
        // keeps the picture's box) shows as a new origin.
        if after == *before && after.origin.id() == before.origin.id() && same_origins(&after.frames, &before.frames) {
            return;
        }
        let meta_changed = slide_meta_changed(&before, &after);
        let after_arc = Arc::new(after);
        self.slides_mut_keeping_cache()[index] = (*after_arc).clone();
        self.touch(index);
        let new_rev = self.revisions.get(index).copied().unwrap_or(0);
        self.last_slide_arc = Some((index, new_rev, Arc::clone(&after_arc)));
        if meta_changed {
            self.slides_meta_ver += 1;
        }
        self.record(vec![SStep::Slide { index, before, after: after_arc }], sel, kind);
    }

    /// Before slides move: the slide showing an editing-only bullet draws without it. Its new
    /// revision moves with it, where `sync_caret` would touch whichever slide took its index.
    pub(crate) fn release_caret_bullet(&mut self) {
        if let Some((slide, _, _)) = self.caret_shown.take() {
            self.touch(slide);
        }
    }

    /// Records a structural deck change: granular undo step locally, or `SStep::Deck` while
    /// collaborating so the collab wire protocol stays unchanged.
    pub(crate) fn record_deck_step(&mut self, before: Option<Vec<Slide>>, granular: SStep, sel: Sel) {
        self.record_deck_steps(before, vec![granular], sel);
    }

    fn record_deck_steps(&mut self, before: Option<Vec<Slide>>, granular: Vec<SStep>, sel: Sel) {
        let steps = match before {
            Some(before) => vec![SStep::Deck { before, after: self.slides().to_vec() }],
            None => granular,
        };
        self.record(steps, sel, None);
    }

    /// Undoes the last change made here that can be. One that can't, since someone else changed
    /// the same thing after it, is let go for the one before it (see [`Self::undo_stays`]).
    pub fn undo(&mut self) -> bool {
        self.undo_stays = Stays::Nothing;
        loop {
            match self.step_back(true) {
                Some(false) => {}
                done => return done.is_some(),
            }
        }
    }

    /// Redoes the last change undone that can be, as [`Self::undo`] undoes.
    pub fn redo(&mut self) -> bool {
        self.undo_stays = Stays::Nothing;
        loop {
            match self.step_back(false) {
                Some(false) => {}
                done => return done.is_some(),
            }
        }
    }

    /// What the last undo or redo left as it is, since someone else changed it after.
    pub fn undo_stays(&self) -> Stays {
        self.undo_stays
    }

    /// Undoes (or redoes) the last entry: `None` when there's none, `Some(false)` when nothing of
    /// it could be.
    fn step_back(&mut self, undo: bool) -> Option<bool> {
        let mut e = if undo { self.history.undo() } else { self.history.redo() }?;
        let mixed = self.history.is_mixed(&e);
        if self.replica.is_some() || mixed {
            let steps = match e.stuck {
                true => {
                    self.undo_stays = Stays::Unable;
                    Vec::new()
                }
                false if undo => e.steps.iter().rev().map(SStep::inverse).collect(),
                false => e.steps.clone(),
            };
            let whole = e.undoes.is_some();
            let done = collab::undoing(self, e.undoes.clone(), |v| v.shared_replay(steps, whole));
            let nothing = done.is_empty();
            // Others may have added, deleted or moved slides since: go to one it changed.
            let sel = if undo { &mut e.before } else { &mut e.after };
            let changed = |s: &SStep| match s {
                SStep::Slide { index, .. } | SStep::Notes { index, .. } => Some(*index),
                SStep::Template { after, .. } => after.part.as_deref().and_then(|p| self.design_index(p)).map(|at| super::DESIGNS + at),
                SStep::Layout { after: Some(l), .. } => self.design_index(&l.part).map(|at| super::DESIGNS + at),
                // Gone: what took its place, or its master.
                SStep::Layout { before: Some(l), after: None } => Some(self.sel.active)
                    .filter(|&at| at >= super::DESIGNS && self.shown().is_some())
                    .or_else(|| self.design_index(&l.master).map(|at| super::DESIGNS + at)),
                _ => None,
            };
            if mixed && !done.iter().filter_map(changed).any(|i| i == sel.active) {
                // A layout before the slides that changed with it, if one was shown.
                let near = |at: &usize| (*at >= super::DESIGNS) == (sel.active >= super::DESIGNS);
                let found = done.iter().rev().filter_map(changed).find(near);
                sel.active = found.or_else(|| done.iter().rev().find_map(changed)).unwrap_or(sel.active);
            }
            // What puts the slides back as they are now.
            if undo {
                self.history.undone(done.iter().rev().map(SStep::inverse).collect());
            } else {
                self.history.redone(done);
            }
            if nothing {
                return Some(false);
            }
        } else if undo {
            for step in e.steps.iter().rev() {
                self.apply(step, true);
            }
            let steps: Vec<SStep> = e.steps.iter().rev().flat_map(SStep::taken_back).collect();
            self.journal_made(steps.iter().cloned());
            collab::undoing(self, e.undoes, |v| collab::made_alone(v, &steps));
        } else {
            for step in &e.steps {
                self.apply(step, false);
            }
            self.journal_made(e.steps.iter().cloned());
            collab::undoing(self, e.undoes, |v| collab::made_alone(v, &e.steps));
        }
        self.sel = if undo { e.before } else { e.after };
        self.clamp_sel();
        Some(true)
    }

    pub(crate) fn apply(&mut self, step: &SStep, undo: bool) {
        match step {
            SStep::Slide { index, before, after } => {
                if let Some(s) = self.slides_mut().get_mut(*index) {
                    *s = if undo { super::collab::taken_back(before, after) } else { (**after).clone() };
                }
                self.last_slide_arc = None;
                self.touch(*index);
                if slide_meta_changed(before, after) {
                    self.slides_meta_ver += 1;
                }
            }
            SStep::InsertSlides { at, slides } => {
                self.last_slide_arc = None;
                if undo {
                    for _ in 0..slides.len() {
                        if *at < self.slides().len() {
                            self.slides_mut().remove(*at);
                            if *at < self.revisions.len() {
                                self.revisions.remove(*at);
                            }
                        }
                    }
                    self.bump_slidenums(*at);
                } else {
                    for (k, s) in slides.iter().enumerate() {
                        let idx = (*at + k).min(self.slides().len());
                        self.slides_mut().insert(idx, s.clone());
                        let rev = self.next_revision;
                        self.next_revision += 1;
                        self.revisions.insert(idx.min(self.revisions.len()), rev);
                    }
                    self.bump_slidenums(*at + slides.len());
                }
            }
            SStep::RemoveSlides { removed, fallback } => {
                self.last_slide_arc = None;
                let first = removed.first().map(|(i, _)| *i).unwrap_or(0);
                if undo {
                    if fallback.is_some() && !self.slides().is_empty() {
                        self.slides_mut().pop();
                        self.revisions.pop();
                    }
                    for (i, s) in removed {
                        let idx = (*i).min(self.slides().len());
                        self.slides_mut().insert(idx, s.clone());
                        let rev = self.next_revision;
                        self.next_revision += 1;
                        self.revisions.insert(idx.min(self.revisions.len()), rev);
                    }
                    self.bump_slidenums(first);
                } else {
                    for (i, _) in removed.iter().rev() {
                        if *i < self.slides().len() {
                            self.slides_mut().remove(*i);
                            if *i < self.revisions.len() {
                                self.revisions.remove(*i);
                            }
                        }
                    }
                    if let Some(fb) = fallback {
                        self.slides_mut().push((**fb).clone());
                        let rev = self.next_revision;
                        self.next_revision += 1;
                        self.revisions.push(rev);
                    }
                    self.bump_slidenums(first);
                }
            }
            SStep::MoveSlide { from, to } => {
                self.last_slide_arc = None;
                let (src, dst) = if undo { (*to, *from) } else { (*from, *to) };
                let n = self.slides().len();
                if src < n && dst < n && src != dst {
                    let s = self.slides_mut().remove(src);
                    self.slides_mut().insert(dst, s);
                    if src < self.revisions.len() {
                        let r = self.revisions.remove(src);
                        self.revisions.insert(dst.min(self.revisions.len()), r);
                    }
                    self.bump_slidenums(src.min(dst));
                }
            }
            SStep::SetHidden { changes } => {
                self.last_slide_arc = None;
                for &(i, before, after) in changes {
                    if let Some(s) = self.slides_mut().get_mut(i) {
                        s.hidden = if undo { before } else { after };
                        self.touch(i);
                    }
                }
                self.slides_meta_ver += 1;
            }
            SStep::Deck { before, after } => {
                *self.slides_mut() = if undo { before.clone() } else { after.clone() };
                self.touch_all();
            }
            SStep::Notes { index, before, after, named, .. } => {
                let seed = self.notes_part_seed(*index);
                crate::set_notes_in(&mut self.doc, *index, if undo { before.clone() } else { after.clone() }, seed.as_deref());
                // Taken back on a slide that had no part: it has none again, as on the others.
                if undo && *named {
                    crate::unname_notes(&mut self.doc, *index);
                }
                self.last_slide_arc = None;
                self.touch(*index);
                self.slides_meta_ver += 1;
            }
            SStep::Design { before, after } => self.put_design(if undo { before } else { after }),
            SStep::Resize { before, after, .. } => self.put_deck(if undo { before } else { after }),
            SStep::Place { parts, .. } => {
                self.put_templates(parts.iter().map(|(part, was, now)| (part, if undo { was } else { now })));
            }
            SStep::Sections { before, after, slides } => {
                let list = if undo { before } else { after };
                self.put_sections(list, slides.iter().map(|(i, _, was, now)| (*i, if undo { was } else { now }.clone())));
            }
            SStep::Template { before, after } => _ = self.put_design_slide(if undo { before } else { after }),
            SStep::Layout { before, after } => {
                let (from, to) = if undo { (after, before) } else { (before, after) };
                self.put_layout(from.as_deref(), to.as_deref());
            }
            SStep::Master { before, after } => {
                let (from, to) = if undo { (after, before) } else { (before, after) };
                self.put_master(from.as_deref(), to.as_deref());
            }
            SStep::Theme { part, key, before, after } => _ = self.put_theme(part, key, if undo { before } else { after }),
            SStep::Setting { name, before, after } => self.put_setting(name, if undo { before } else { after }.as_deref()),
        }
    }

    pub(crate) fn clamp_sel(&mut self) {
        if self.shown().is_none() {
            self.sel.active = self.sel.active.min(self.slides().len().saturating_sub(1));
        }
        let frames: Vec<u32> = self.shown().map(|s| s.frames.iter().map(|f| f.id).collect()).unwrap_or_default();
        self.sel.frames.retain(|id| frames.contains(id));
        if self.sel.editing.as_ref().is_some_and(|e| !frames.contains(&e.frame)) {
            self.sel.editing = None;
        }
        self.stay_in_table();
    }

    /// Takes the caret to the nearest cell there is, when the table being edited hasn't got what's selected any more, or
    /// it's under a merged cell.
    fn stay_in_table(&mut self) {
        let Some(e) = &self.sel.editing else { return };
        let Some(FrameContent::Table { table }) = self.frame(e.frame).map(|f| &f.content) else { return };
        let there = |p: &Pos| {
            let at = p.path.cell().map(|(_, r, c)| (r as usize, c as usize));
            let cell = at.and_then(|(r, c)| table.rows.get(r)?.cells.get(c)).filter(|c| !c.covered);
            cell.is_some_and(|c| (p.path.block() as usize) < c.blocks.len())
        };
        if there(&e.sel.anchor) && there(&e.sel.focus) {
            return;
        }
        let (r, c) = e.sel.start().path.cell().map_or((0, 0), |(_, r, c)| (r as usize, c as usize));
        let r = r.min(table.rows.len().saturating_sub(1));
        let c = c.min(table.rows.get(r).map_or(0, |row| row.cells.len()).saturating_sub(1));
        let (r, c) = table.owner(r, c).unwrap_or((r, c));
        let (r, c) = (r as u32, c as u32);
        if let Some(e) = &mut self.sel.editing {
            (e.sel, e.cell) = (Selection::caret(Pos::new(Path(vec![0, r, c, 0]), 0)), Some((r, c)));
        }
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    pub fn begin_group(&mut self) {
        self.history.begin_group(self.sel.clone());
    }

    pub fn end_group(&mut self) {
        self.history.end_group();
    }

    pub fn selection(&self) -> &Sel {
        &self.sel
    }

    // ---- slides ----

    pub fn set_active(&mut self, index: usize) {
        if index != self.sel.active && self.slide(index).is_some() {
            self.sel = Sel { active: index, frames: Vec::new(), editing: None };
            self.history.seal();
            self.elements_ver += 1;
        }
    }

    /// Adds a slide after `after` on layout `layout` (a layout's part), or on the layout of the
    /// slide it follows. Becomes the active slide.
    pub fn add_slide(&mut self, after: usize, layout: Option<&str>) {
        self.release_caret_bullet();
        let layout = layout
            .map(str::to_string)
            .or_else(|| self.slides().get(after).and_then(|s| s.layout.clone()))
            .or_else(|| crate::layouts(&self.doc).first().map(|t| t.part.clone()));
        let before = self.replica.is_some().then(|| self.slides().to_vec());
        let sel = self.sel.clone();
        let seed = self.new_part_seed();
        let added = match &layout {
            Some(l) => crate::add_slide_in(&mut self.doc, l, seed.as_deref()),
            None => {
                let part = self.new_part();
                self.slides_mut().push(Slide { part, ..Default::default() });
                Some(self.slides().len() - 1)
            }
        };
        let Some(i) = added else { return };
        let to = after.saturating_add(1).min(self.slides().len() - 1);
        let mut s = self.slides_mut().remove(i);
        s.section = self.section_at(after.min(self.slides().len().saturating_sub(1)));
        self.add_footers(&mut s, to);
        let inserted = before.is_none().then(|| s.clone());
        self.slides_mut().insert(to, s);
        let rev = self.next_revision;
        self.next_revision += 1;
        self.revisions.insert(to, rev);
        self.bump_slidenums(to + 1);
        self.sel = Sel { active: to, frames: Vec::new(), editing: None };
        let step = SStep::InsertSlides { at: to, slides: inserted.into_iter().collect() };
        self.record_deck_step(before, step, sel);
    }

    #[inline(never)]
    pub fn duplicate_slides(&mut self, indexes: &[usize]) {
        let mut idx: Vec<usize> = indexes.to_vec();
        idx.sort_unstable();
        idx.dedup();
        idx.retain(|&i| i < self.slides().len());
        if idx.is_empty() {
            return;
        }
        let last = *idx.last().unwrap();
        // A copy is a new slide: its own part when saved, written from the model, named now
        // when it takes its original's speaker notes, or while shared.
        let seed = self.new_part_seed();
        let parts = crate::copy_notes_in(&mut self.doc, &idx, seed.as_deref());
        self.share_copied_notes(&parts);
        self.release_caret_bullet();
        let before = self.replica.is_some().then(|| self.slides().to_vec());
        let sel = self.sel.clone();
        let section = self.section_at(last);
        let copies: Vec<Slide> = {
            let slides = self.slides();
            idx.iter()
                .zip(parts)
                .map(|(&i, part)| Slide {
                    part,
                    section: section.clone(),
                    relationship_source: slides[i].relationship_part().map(str::to_owned),
                    // Its comments stay where they were made, as in PowerPoint.
                    origin: slides[i].origin.get().map(|o| Origin::new(without(o))).unwrap_or_default(),
                    ..slides[i].clone()
                })
                .collect()
        };
        let at = last.saturating_add(1).min(self.slides().len());
        let recorded = if before.is_none() { copies.clone() } else { Vec::new() };
        for (k, s) in copies.into_iter().enumerate() {
            self.slides_mut().insert(at + k, s);
            let rev = self.next_revision;
            self.next_revision += 1;
            self.revisions.insert(at + k, rev);
        }
        self.bump_slidenums(at);
        self.sel = Sel { active: last.saturating_add(1).min(self.slides().len().saturating_sub(1)), frames: Vec::new(), editing: None };
        self.record_deck_step(before, SStep::InsertSlides { at, slides: recorded }, sel);
    }

    /// Deletes slides; a deck keeps at least one (deleting them all leaves a blank one).
    #[inline(never)]
    pub fn delete_slides(&mut self, indexes: &[usize]) {
        let mut idx: Vec<usize> = indexes.to_vec();
        idx.sort_unstable();
        idx.dedup();
        idx.retain(|&i| i < self.slides().len());
        if idx.is_empty() {
            return;
        }
        let blank_layout = crate::layout(&self.doc, "blank").map(|t| t.part.clone());
        let first_removed = idx[0];
        self.release_caret_bullet();
        let before = self.replica.is_some().then(|| self.slides().to_vec());
        let sel = self.sel.clone();
        let mut removed = Vec::with_capacity(idx.len());
        for &i in idx.iter().rev() {
            if i < self.slides().len() {
                let s = self.slides_mut().remove(i);
                if before.is_none() {
                    removed.push((i, s));
                }
                if i < self.revisions.len() {
                    self.revisions.remove(i);
                }
            }
        }
        removed.reverse();
        let fallback = if self.slides().is_empty() {
            let fb = Slide { layout: blank_layout, part: self.new_part(), ..Default::default() };
            let saved = before.is_none().then(|| Box::new(fb.clone()));
            self.slides_mut().push(fb);
            let rev = self.next_revision;
            self.next_revision += 1;
            self.revisions.push(rev);
            saved
        } else {
            None
        };
        self.bump_slidenums(first_removed);
        self.sel = Sel { active: first_removed.min(self.slides().len().saturating_sub(1)), frames: Vec::new(), editing: None };
        self.record_deck_step(before, SStep::RemoveSlides { removed, fallback }, sel);
    }

    pub fn move_slide(&mut self, from: usize, to: usize) {
        self.move_slide_to(from, to, None);
    }

    /// Moves a slide, into the section `section` or else the one that has the place it goes to.
    pub fn move_slide_to(&mut self, from: usize, to: usize, section: Option<&str>) {
        let n = self.slides().len();
        if from >= n || to >= n {
            return;
        }
        let was = self.slides()[from].section.clone();
        let section = section.map(str::to_string).filter(|id| self.section_list().iter().any(|s| s.id == *id));
        let section = section.or_else(|| self.section_at(to));
        if from == to && was == section {
            return;
        }
        self.release_caret_bullet();
        let before = self.replica.is_some().then(|| self.slides().to_vec());
        let sel = self.sel.clone();
        let mut s = self.slides_mut().remove(from);
        s.section.clone_from(&section);
        let part = s.part.clone();
        self.slides_mut().insert(to, s);
        if from < self.revisions.len() {
            let r = self.revisions.remove(from);
            self.revisions.insert(to.min(self.revisions.len()), r);
        }
        self.bump_slidenums(from.min(to));
        self.sel.active = to;
        let mut steps = vec![SStep::MoveSlide { from, to }];
        if was != section {
            let list = self.section_list().to_vec();
            steps.push(SStep::Sections { before: list.clone(), after: list, slides: vec![(to, part, was, section)] });
        }
        self.record_deck_steps(before, steps, sel);
    }

    pub fn toggle_hidden(&mut self, indexes: &[usize]) {
        if !indexes.iter().any(|&i| i < self.slides().len()) {
            return;
        }
        let all_hidden = indexes.iter().filter(|&&i| i < self.slides().len()).all(|&i| self.slides()[i].hidden);
        let next_hidden = !all_hidden;
        self.release_caret_bullet();
        let before = self.replica.is_some().then(|| self.slides().to_vec());
        let sel = self.sel.clone();
        let mut seen = std::collections::HashSet::new();
        let mut changes = Vec::new();
        for &i in indexes {
            if !seen.insert(i) {
                continue;
            }
            if let Some(s) = self.slides_mut().get_mut(i) {
                let prev = s.hidden;
                s.hidden = next_hidden;
                if before.is_none() {
                    changes.push((i, prev, next_hidden));
                }
                self.touch(i);
            }
        }
        self.slides_meta_ver += 1;
        self.record_deck_step(before, SStep::SetHidden { changes }, sel);
    }

    /// Puts the active slide on another layout.
    pub fn apply_layout(&mut self, layout: &str) {
        let active = self.sel.active;
        let Some(mut after) = self.slides().get(active).filter(|s| s.layout.as_deref() != Some(layout)).cloned() else { return };
        self.put_on_layout(&mut after, active, layout);
        self.change_slide(active, None, |s| *s = after);
    }

    pub fn set_notes(&mut self, index: usize, text_: &str) {
        let before = crate::notes_of(&self.doc, index);
        let after: Vec<Paragraph> = text_.split('\n').map(Paragraph::text).collect();
        if !before.iter().map(|p| p.plain_text()).eq(after.iter().map(|p| p.plain_text())) {
            self.put_notes(index, after, Some("notes"));
        }
    }

    fn put_notes(&mut self, index: usize, after: Vec<Paragraph>, kind: Option<&'static str>) {
        let before = crate::notes(&self.doc, index);
        let sel = self.sel.clone();
        let seed = self.notes_part_seed(index);
        let named = self.slides().get(index).is_some_and(|s| s.part.is_none());
        crate::set_notes_in(&mut self.doc, index, after.clone(), seed.as_deref());
        self.last_slide_arc = None;
        let part = self.slides().get(index).and_then(|s| s.part.clone());
        self.slides_meta_ver += 1;
        self.record(vec![SStep::Notes { index, before, after, part, named }], sel, kind);
    }

    #[inline(never)]
    pub fn set_transition(&mut self, indexes: &[usize], t: Option<crate::Transition>) {
        let before_sel = self.sel.clone();
        let mut steps = Vec::new();
        for &index in indexes {
            let Some(before) = self.slides().get(index).cloned() else { continue };
            let mut after = before.clone();
            crate::set_transition(&mut after, t.as_ref());
            self.slides_mut()[index] = after.clone();
            self.last_slide_arc = None;
            self.touch(index);
            self.slides_meta_ver += 1;
            steps.push(SStep::Slide { index, before: Arc::new(before), after: Arc::new(after) });
        }
        if !steps.is_empty() {
            self.record(steps, before_sel, None);
        }
    }

    /// A slide's animations.
    pub fn animations(&self, index: usize) -> Vec<crate::timing::SequenceView> {
        let Some(slide) = self.slides().get(index) else { return Vec::new() };
        let mut all = Timing::of(slide).views(&slide.frames);
        for sound in all.iter_mut().flat_map(|s| &mut s.effects).filter_map(|e| e.sound.as_mut()) {
            if let crate::timing::Sound::Play { media, .. } = sound {
                let part = slide.relationship_part().unwrap_or_default();
                if let Some(id) = self
                    .doc
                    .package
                    .as_ref()
                    .and_then(|p| super::draw::related(p, part, media))
                    .or_else(|| from_media_ref(media).map(str::to_string))
                {
                    *media = id;
                }
            }
        }
        all
    }

    /// The parts a chart or diagram can come in by.
    fn parts_of(&self, slide: &Slide, id: u32, by: crate::timing::Build) -> Vec<crate::timing::Part> {
        use crate::timing::{Build, Part};
        let Some(FrameContent::Raw { xml, chart_part, edits }) = slide.frames.iter().find(|f| f.id == id).map(|f| &f.content) else {
            return Vec::new();
        };
        if !matches!(by, Build::Each | Build::Level) {
            return self.chart_parts(slide, xml, chart_part.as_deref(), edits, by).unwrap_or_default();
        }
        let read = || {
            let data = xml.path(ns::A, &["graphic", "graphicData"]).filter(|d| office_core::formats::diagram::is_diagram(d))?;
            Some(office_core::formats::diagram::parts(self.doc.package.as_ref()?, slide.relationship_part()?, data))
        };
        let mut all = read().unwrap_or_default();
        let level = by == Build::Level;
        if level {
            all.sort_by_key(|(_, depth)| *depth);
        }
        let with = |i: usize| level && i > 0 && all[i].1 == all[i - 1].1;
        let shape = |id: &str| Element::new(ns::A, "dgm").with_attr("", "id", id);
        all.iter().enumerate().map(|(i, (id, _))| Part { el: shape(id), with: with(i) }).collect()
    }

    /// The parts of a chart as `edits` leave it.
    pub(super) fn chart_parts(
        &self,
        slide: &Slide,
        xml: &Element,
        own: Option<&str>,
        edits: &[office_core::model::ChartEdit],
        by: crate::timing::Build,
    ) -> Option<Vec<crate::timing::Part>> {
        use crate::timing::{chart_part, Build, Part};
        let pkg = self.doc.package.as_ref()?;
        let source = pptx::chart_source(pkg, slide.relationship_part(), xml, own)?;
        let chart = office_core::formats::xlsx::chart::read_chart(&pptx::chart::edited(pkg, &source, edits)?.root)?;
        let count = chart.series.len() as i64;
        let points = chart.series.iter().map(|s| s.cache.values.len()).max()? as i64;
        let one = |step: &str, s: i64, c: i64| Part { el: chart_part(step, s, c), with: false };
        let mut out = vec![one("gridLegend", -3, -3)];
        match by {
            Build::Series => out.extend((0..count).map(|s| one("series", s, -4))),
            Build::Category => out.extend((0..points).map(|c| one("category", -4, c))),
            Build::SeriesPoints => {
                out.extend((0..count).flat_map(|s| (0..points).map(move |c| (s, c))).map(|(s, c)| one("ptInSeries", s, c)))
            }
            Build::CategoryPoints => {
                out.extend((0..points).flat_map(|c| (0..count).map(move |s| (s, c))).map(|(s, c)| one("ptInCategory", s, c)));
            }
            _ => return None,
        }
        (out.len() <= 300).then_some(out)
    }

    /// Changes a slide's animations, and answers where those it was about are now.
    pub fn animate(&mut self, index: usize, op: &crate::timing::Op) -> Result<Vec<crate::timing::Place>, String> {
        let Some(slide) = self.slides().get(index) else { return Err("Animations go on slides, not on layouts".into()) };
        let mut timing = Timing::of(slide);
        let mut op = op.clone();
        if let crate::timing::Op::Set { sound: Some(crate::timing::Sound::Play { media, .. }), .. } = &mut op {
            if self.media(media).is_none() {
                return Err("That sound isn’t in the presentation".into());
            }
            *media = media_ref(media);
        }
        let places = timing.change(&op, &slide.frames, &|id, by| self.parts_of(slide, id, by))?;
        let timing = timing.write(&slide.frames);
        self.change_slide(index, None, |s| crate::timing::put(s, timing));
        Ok(places)
    }

    // ---- picking frames ----

    fn drawer_boxes(&mut self, _host: &mut dyn Measurer, index: usize) -> Vec<(u32, Boxed)> {
        let SlidesView { doc, .. } = self;
        let Some(slide) = super::designs::slide_in(doc, index) else { return Vec::new() };
        let (tpl_layout, tpl_master) = crate::slide_templates(doc, slide);
        slide
            .frames
            .iter()
            .filter(|f| !f.hidden)
            .map(|f| {
                let x = crate::resolve_xfrm_with_templates(tpl_layout, tpl_master, f).unwrap_or_default();
                (f.id, Boxed::of(&x))
            })
            .collect()
    }

    /// The topmost frame at a point on the active slide: in its box, or on text that runs past it.
    pub fn frame_at(&mut self, host: &mut dyn Measurer, x: f64, y: f64) -> Option<u32> {
        let active = self.sel.active;
        let boxes = self.drawer_boxes(host, active);
        boxes.into_iter().rev().find(|(id, b)| b.contains(x, y, 3.0) || self.text_at(host, *id, x, y)).map(|(id, _)| id)
    }

    /// Whether a frame's text is drawn at a slide point, in its box or past it. While the text is
    /// being edited, the ends of its short lines count too, so a click there moves the caret.
    fn text_at(&mut self, host: &mut dyn Measurer, id: u32, x: f64, y: f64) -> bool {
        const SLACK: f64 = 3.0;
        {
            let Some(slide) = self.shown() else { return false };
            let Some(f) = slide.frames.iter().find(|f| f.id == id) else { return false };
            // An equation is a drawing, and so is WordArt.
            if !has_text(f) || frame_math_tag(f).is_some() || self.is_bent(self.sel.active, id) {
                return false;
            }
        }
        let editing = self.sel.editing.as_ref().is_some_and(|e| e.frame == id);
        let Some((flow, ox, oy, b)) = self.edit_flow(host, id) else { return false };
        let (lx, ly) = b.to_local(x, y);
        let within = |v: f64, from: f64, to: f64| v >= from - SLACK && v <= to + SLACK;
        if editing && within(lx, 0.0, b.w) && within(ly - oy, 0.0, flow.height()) {
            return true;
        }
        let Some((tx, ty)) = flow.inside(lx - ox, ly - oy) else { return false };
        flow.flow.blocks.iter().any(|block| match block {
            flow::BlockBox::Para(p) => p
                .layout
                .lines
                .iter()
                .any(|l| within(ty, p.y + l.top, p.y + l.top + l.height) && l.frags.iter().any(|g| within(tx, g.x, g.x + g.width))),
            flow::BlockBox::Table(t) => within(tx, t.x, t.x + t.cols.last().copied().unwrap_or(0.0)) && within(ty, t.y, t.y + t.height),
            _ => false,
        })
    }

    /// A press on the slide: picks the frame under it (adding to or taking from the selection
    /// with `additive`), or nothing. Answers the frame picked.
    pub fn press(&mut self, host: &mut dyn Measurer, x: f64, y: f64, additive: bool) -> Option<u32> {
        let hit = self.frame_at(host, x, y);
        if let Some(e) = &self.sel.editing {
            if Some(e.frame) == hit {
                return hit;
            }
        }
        self.sel.editing = None;
        match (hit, additive) {
            (Some(id), true) => {
                if let Some(i) = self.sel.frames.iter().position(|f| *f == id) {
                    self.sel.frames.remove(i);
                } else {
                    self.sel.frames.push(id);
                }
            }
            (Some(id), false) => {
                if !self.sel.frames.contains(&id) {
                    self.sel.frames = vec![id];
                }
            }
            (None, false) => self.sel.frames.clear(),
            (None, true) => {}
        }
        self.history.seal();
        hit
    }

    pub fn select_frames(&mut self, ids: Vec<u32>) {
        self.sel.frames = ids;
        self.sel.editing = None;
        self.history.seal();
    }

    /// Picks every frame inside a rectangle (a marquee drag).
    pub fn select_in(&mut self, host: &mut dyn Measurer, x0: f64, y0: f64, x1: f64, y1: f64, additive: bool) {
        let (l, t, r, b) = (x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1));
        let active = self.sel.active;
        let inside: Vec<u32> = self
            .drawer_boxes(host, active)
            .into_iter()
            .filter(|(_, bx)| bx.x >= l && bx.y >= t && bx.x + bx.w <= r && bx.y + bx.h <= b)
            .map(|(id, _)| id)
            .collect();
        if additive {
            for id in inside {
                if !self.sel.frames.contains(&id) {
                    self.sel.frames.push(id);
                }
            }
        } else {
            self.sel.frames = inside;
        }
        self.sel.editing = None;
    }

    /// The selected frames' boxes, for drawing their handles.
    pub fn selected_boxes(&mut self, host: &mut dyn Measurer) -> Vec<(u32, Boxed)> {
        let active = self.sel.active;
        let ids = self.sel.frames.clone();
        self.drawer_boxes(host, active).into_iter().filter(|(id, _)| ids.contains(id)).collect()
    }

    // ---- arranging ----

    /// Frames on the active slide get their resolved positions written down, so moving a
    /// placeholder that inherits its place from the layout moves it from where it shows.
    fn with_frames(&mut self, host: &mut dyn Measurer, ids: &[u32], kind: Option<&'static str>, f: impl Fn(&mut Frame, Boxed)) {
        let active = self.sel.active;
        let boxes = self.drawer_boxes(host, active);
        self.change_slide(active, kind, |s| {
            for fr in &mut s.frames {
                if !ids.contains(&fr.id) {
                    continue;
                }
                let Some((_, b)) = boxes.iter().find(|(id, _)| *id == fr.id) else { continue };
                f(fr, *b);
            }
        });
    }

    /// Moves frames by (`dx`, `dy`) pixels.
    pub fn move_frames(&mut self, host: &mut dyn Measurer, ids: &[u32], dx: f64, dy: f64) {
        self.with_frames(host, ids, None, |fr, b| {
            let mut x = fr.shape.xfrm.clone().unwrap_or_else(|| xfrm_of(&b));
            x.x = px_emu(b.x + dx);
            x.y = px_emu(b.y + dy);
            if fr.shape.xfrm.is_none() {
                x.width = px_emu(b.w);
                x.height = px_emu(b.h);
            }
            fr.shape.xfrm = Some(x);
        });
    }

    /// Sets a frame's box (pixels) and rotation (degrees); its flips stay. A group's children
    /// move with it.
    pub fn set_box(&mut self, host: &mut dyn Measurer, id: u32, to: Boxed) {
        let Boxed { x, y, w, h, rot, .. } = to;
        let was = self.drawer_boxes(host, self.sel.active).into_iter().find(|(i, _)| *i == id);
        self.with_frames(host, &[id], None, |fr, b| {
            let mut xf = fr.shape.xfrm.clone().unwrap_or_else(|| xfrm_of(&b));
            xf.x = px_emu(x);
            xf.y = px_emu(y);
            // A line can be level.
            let least = if matches!(fr.content, FrameContent::Shape { connector: true, .. }) { 0.0 } else { 1.0 };
            xf.width = px_emu(w.max(least));
            xf.height = px_emu(h.max(least));
            xf.rotation = Angle::from_degrees(((rot % 360.0) + 360.0) % 360.0);
            if let FrameContent::Group { .. } = fr.content {
                // The children's space stays; the group stretches it over the new box.
                if xf.child.is_none() {
                    xf.child = Some((px_emu(b.x), px_emu(b.y), px_emu(b.w), px_emu(b.h)));
                }
            }
            if let FrameContent::Table { table } = &mut fr.content {
                // A table stretches its columns to the new width and its rows to the new height.
                let tw: i64 = table.columns.iter().map(|c| c.0).sum();
                if tw > 0 {
                    let k = xf.width.0 as f64 / tw as f64;
                    table.columns.iter_mut().for_each(|c| *c = Emu((c.0 as f64 * k).round() as i64));
                }
                let th: i64 = table.rows.iter().filter_map(|r| r.height.map(|h| h.0)).sum();
                if th > 0 {
                    let k = xf.height.0 as f64 / th as f64;
                    table.rows.iter_mut().for_each(|r| r.height = r.height.map(|h| Emu((h.0 as f64 * k).round() as i64)));
                }
            }
            if let FrameContent::Picture { image } = &mut fr.content {
                image.width = xf.width;
                image.height = xf.height;
            }
            fr.shape.xfrm = Some(xf);
        });
        if was.is_some_and(|(_, b)| (b.w - w).abs() > 0.01 || (b.h - h).abs() > 0.01) {
            self.note_resized(id);
        }
    }

    pub fn flip(&mut self, host: &mut dyn Measurer, horizontal: bool) {
        let ids = self.sel.frames.clone();
        self.with_frames(host, &ids, None, |fr, b| {
            let mut x = fr.shape.xfrm.clone().unwrap_or_else(|| xfrm_of(&b));
            if horizontal {
                x.flip_h = !x.flip_h;
            } else {
                x.flip_v = !x.flip_v;
            }
            fr.shape.xfrm = Some(x);
        });
    }

    pub fn delete_frames(&mut self) {
        let ids = self.sel.frames.clone();
        if ids.is_empty() {
            return;
        }
        let active = self.sel.active;
        self.sel.frames.clear();
        self.sel.editing = None;
        self.change_slide(active, None, |s| s.frames.retain(|f| !ids.contains(&f.id)));
    }

    /// Copies of the selected frames, a little down and to the right, picked instead.
    pub fn duplicate_frames(&mut self) {
        let ids = self.sel.frames.clone();
        let active = self.sel.active;
        let copies = self.copies(active, &ids);
        let mut new_ids = Vec::new();
        let seed = self.frame_seed();
        self.change_slide(active, None, |s| {
            let from: Vec<u32> = copies.iter().map(|f| f.id).collect();
            let animated = if crate::timing::has(s) { crate::timing::copied(s, &from, &mut |id| Some(id.to_string())) } else { Vec::new() };
            let mut ids_alloc = IdAlloc::from_frames(&s.frames, seed);
            let mut copies: Vec<Frame> = copies
                .into_iter()
                .map(|mut f| {
                    renumber(&mut f, &mut ids_alloc);
                    if let Some(x) = &mut f.shape.xfrm {
                        x.x = Emu(x.x.0.saturating_add(182_880));
                        x.y = Emu(x.y.0.saturating_add(182_880));
                    }
                    new_ids.push(f.id);
                    f
                })
                .collect();
            copies.iter_mut().for_each(|f| super::connect::renamed(f, &ids_alloc.given));
            let clips = super::clips::playing_in(s, &copies, &ids_alloc.given);
            s.frames.extend(copies);
            super::clips::add_to(s, &clips);
            if !animated.is_empty() {
                crate::timing::paste(s, &animated, &new_ids, &mut |id| Some(id.to_string()));
            }
        });
        if !new_ids.is_empty() {
            self.sel.frames = new_ids;
            self.sel.editing = None;
        }
    }

    /// Copies of a slide's frames `ids`, looking as they do there: a copy of a placeholder isn't one,
    /// so it has what it inherits written out.
    pub(super) fn copies(&self, slide: usize, ids: &[u32]) -> Vec<Frame> {
        let Some(s) = self.slide(slide) else { return Vec::new() };
        let mut frames: Vec<Frame> = s.frames.iter().filter(|f| ids.contains(&f.id)).cloned().collect();
        for f in &mut frames {
            placeholder::write_out(&self.doc, &self.art, s, f);
            placeholder::write_out_members(&self.doc, &self.art, s, f);
        }
        frames
    }

    /// Names the pictures in a frame's markup by their media, not by `slide`'s relationships, so it
    /// means the same anywhere in the deck. Gives those media.
    pub(super) fn name_pictures_by_media(&self, slide: &Slide, f: &mut Frame) -> Vec<String> {
        let mut found = Vec::new();
        name_frame_pictures(f, &mut |id| {
            // A new slide has no part yet, and names what's on it itself.
            let related = || super::draw::related(self.doc.package.as_ref()?, slide.relationship_part()?, id);
            let media = from_media_ref(id).map(str::to_string).or_else(related)?;
            self.media(&media)?;
            self.media_type(&media)?;
            found.push(media.clone());
            Some(media_ref(&media))
        });
        found
    }

    /// The selected frames, for the clipboard (JSON).
    pub fn copy_frames(&self) -> String {
        self.copy_for::<true>()
    }

    /// The same clipboard format, without linking slide-only operations into the spreadsheet engine.
    pub fn copy_shapes(&self) -> String {
        self.copy_for::<false>()
    }

    fn copy_for<const DECK: bool>(&self) -> String {
        let Some(s) = self.shown() else { return "[]".into() };
        let mut frames = if DECK {
            self.copies(self.sel.active, &self.sel.frames)
        } else {
            s.frames.iter().filter(|f| self.sel.frames.contains(&f.id)).cloned().collect()
        };
        let charts = (|| {
            if !DECK {
                return Some(None);
            }
            let mut parts = Vec::new();
            visit_clipboard_charts(&mut frames, &mut |xml, chart_part| {
                let pkg = self.doc.package.as_ref()?;
                let target = pptx::chart_source(pkg, s.relationship_part(), xml, chart_part.take().as_deref())?;
                // Its edits say all of it.
                if target == pptx::chart::NEW {
                    return Some(());
                }
                if pkg.content_type(&target) != Some(chart_type(xml)?) {
                    return None;
                }
                pptx::chart_element_mut(xml)?.remove_attr(ns::R, "id");
                // A saved compatibility picture references the original slide's media.
                // Only the native chart part travels on this clipboard.
                if let Some(fallback) = xml.child_mut(ns::MC, "Fallback").filter(|f| names_parts(f)) {
                    fallback.children.clear();
                }
                // The frame's model carries ordinary hyperlinks. Raw actions and relationship
                // ids point at the old slide; never let them bind to unrelated destination ids.
                if let Some(nv) = xml.child_mut(ns::P, "nvGraphicFramePr").and_then(|nv| nv.child_mut(ns::P, "cNvPr")) {
                    nv.clear(ns::A, &["hlinkClick", "hlinkMouseOver"]);
                }
                if names_parts(xml) {
                    return None;
                }
                parts.push(target);
                Some(())
            })?;
            if parts.is_empty() {
                return Some(None);
            }
            let scope = self.clipboard_scope()?;
            let carried = super::on_demand::pack_chart_parts(self.doc.package.as_ref()?, &parts)?;
            Some(Some(ClipboardCharts { scope, parts, carried }))
        })();
        let Some(charts) = charts else { return "[]".into() };
        if frames.is_empty() {
            return "[]".into();
        }
        let mut ids = BTreeSet::new();
        // Pictures in markup, as a shape's fill, are named by the slide's own relationships.
        for f in &mut frames {
            ids.extend(self.name_pictures_by_media(s, f));
            if DECK {
                self.name_jumps_by_slide(s, f);
            }
        }
        for f in &mut frames {
            for_each_picture(f, &mut |image| {
                ids.insert(image.media.clone());
            });
        }
        let clips = if DECK { super::clips::playing_in(s, &frames, &[]) } else { Vec::new() };
        let animations = if DECK && crate::timing::has(s) {
            // Sounds too.
            let own: Vec<u32> = frames.iter().map(|f| f.id).collect();
            crate::timing::copied(s, &own, &mut |id| {
                let media = super::draw::related(self.doc.package.as_ref()?, s.relationship_part().unwrap_or_default(), id)?;
                self.media(&media)?;
                self.media_type(&media)?;
                ids.insert(media.clone());
                Some(media_ref(&media))
            })
        } else {
            Vec::new()
        };
        let mut left = false;
        let videos: BTreeSet<String> = frames.iter().flat_map(super::clips::media_in).collect();
        let media: Option<BTreeMap<_, _>> = ids
            .into_iter()
            .filter(|id| {
                let stays = videos.contains(id) && self.media(id).is_some_and(|b| b.len() > MOST_COPIED);
                left |= stays;
                !stays
            })
            .map(|id| {
                let bytes = self.media(&id)?;
                let content_type = self.media_type(&id)?;
                Some((id, ClipboardMedia { content_type, bytes: bytes.to_vec() }))
            })
            .collect();
        let Some(media) = media else { return "[]".into() };
        let mut origins = Vec::new();
        let mut jumps = false;
        for f in &mut frames {
            strip_raw_rel_attrs(f);
            for_each_origin(f, &mut |o| {
                jumps |= o.get().is_some_and(super::clicks::jumps_to_slide);
                origins.push(o.get().filter(|el| !names_parts_besides_media(el)).map(Element::to_xml_string));
            });
        }
        if origins.iter().all(Option::is_none) {
            origins.clear();
        }
        let deck = (DECK && (jumps || left)).then(|| self.clipboard_scope()).flatten();
        serde_json::to_string(&FrameClipboard { frames, media, origins, charts, animations, clips, deck }).unwrap_or_else(|_| "[]".into())
    }

    /// Frames from the clipboard, put on the active slide and picked.
    #[inline(never)]
    pub fn paste_frames(&mut self, json: &str) -> bool {
        self.paste_into::<true>(json)
    }

    /// A sheet accepts the drawings on the clipboard, without the presentation's parts or playback.
    pub fn paste_shapes(&mut self, json: &str) -> bool {
        self.paste_into::<false>(json)
    }

    fn paste_into<const DECK: bool>(&mut self, json: &str) -> bool {
        let Ok(clipboard) = serde_json::from_str::<FrameClipboard>(json) else {
            return false;
        };
        let FrameClipboard { mut frames, mut media, origins, charts, animations, clips, deck } = clipboard;
        restore_origins(&mut frames, origins);
        if !DECK {
            // PowerPoint tables and charts cannot become spreadsheet drawings. Keep any
            // independent shapes copied alongside them, without installing their chart parts.
            frames.retain_mut(|f| {
                !matches!(f.content, FrameContent::Table { .. })
                    && visit_clipboard_charts(std::slice::from_mut(f), &mut |_, _| None).is_some()
            });
        }
        // A layout's or master's click can't go to a slide, which could be deleted.
        let ours = deck.is_some() && self.chart_clipboard_scope.get() == Some(&deck) && self.sel.active < super::DESIGNS;
        frames.iter_mut().for_each(|f| super::clicks::name_jumps(f, &|id| ours.then(|| id.to_string())));
        let active = self.sel.active;
        if frames.is_empty() || self.slide(active).is_none() {
            return false;
        }
        let mut brought = None;
        let charts = if DECK { charts } else { None };
        let mut parts = match charts {
            Some(charts) if self.chart_clipboard_scope.get() == Some(&Some(charts.scope)) => charts.parts.into_iter(),
            Some(charts) if active >= super::DESIGNS => {
                let Some(parts) = super::on_demand::adopt_chart_parts(self, &charts.parts, &charts.carried) else { return false };
                parts.into_iter()
            }
            Some(charts) => {
                let Some((step, parts)) = super::on_demand::import_chart_parts(self, &charts.parts, &charts.carried) else { return false };
                brought = Some(step);
                parts.into_iter()
            }
            None => Vec::new().into_iter(),
        };
        let package = brought.as_ref().map_or(self.doc.package.as_ref(), |(_, after)| after.package());
        if visit_clipboard_charts(&mut frames, &mut |xml, chart_part| {
            if pptx::is_new_chart(xml) {
                return Some(());
            }
            let target = parts.next()?;
            let pkg = package?;
            if names_parts(xml) || !pkg.has(&target) || pkg.content_type(&target) != Some(chart_type(xml)?) {
                return None;
            }
            *chart_part = Some(target);
            Some(())
        })
        .is_none()
            || parts.next().is_some()
        {
            return false;
        }
        let mut ids = BTreeSet::new();
        // A big video is there already in the deck it's from, and pasted in another only its poster is.
        let same_deck = deck.is_some() && self.chart_clipboard_scope.get() == Some(&deck);
        let videos: BTreeSet<String> = frames.iter().flat_map(super::clips::media_in).filter(|id| !media.contains_key(id)).collect();
        for f in &mut frames {
            for_each_picture(f, &mut |image| {
                ids.insert(image.media.clone());
            });
            // A relationship's id is another slide's here.
            name_frame_pictures(f, &mut |id| {
                let media = from_media_ref(id)?;
                if videos.contains(media) {
                    return (same_deck && self.media(media).is_some()).then(|| id.to_string());
                }
                ids.insert(media.to_string());
                Some(id.to_string())
            });
        }
        if DECK && !animations.is_empty() {
            let mut heard = |id: &str| {
                ids.extend(from_media_ref(id).map(str::to_string));
                Some(id.to_string())
            };
            animations.iter().for_each(|(.., markup)| crate::timing::sounds_in(markup, &mut heard));
        }
        // Validate the whole payload before adding media or changing the slide.
        if ids.iter().any(|id| !media.contains_key(id)) {
            return false;
        }
        let remap: BTreeMap<_, _> = ids
            .into_iter()
            .map(|id| {
                let picture = media.remove(&id).unwrap();
                let imported = self.add_media(&picture.content_type, picture.bytes);
                (id, imported)
            })
            .collect();
        for f in &mut frames {
            for_each_picture(f, &mut |image| image.media = remap[&image.media].clone());
            name_frame_pictures(f, &mut |id| {
                let media = from_media_ref(id)?;
                Some(remap.get(media).map_or_else(|| id.to_string(), |new| media_ref(new)))
            });
        }
        if let Some(slide) = self.slide(active) {
            for f in &mut frames {
                if f.shape.xfrm.is_none() && f.placeholder.is_some() {
                    f.shape.xfrm = crate::resolve_xfrm(&self.doc, slide, f);
                }
            }
        }
        self.begin_group();
        if let Some((before, after)) = brought {
            self.put_design(&after);
            self.record(vec![SStep::Design { before: Box::new(before), after: Box::new(after) }], self.sel.clone(), None);
        }
        let mut new_ids = Vec::new();
        let seed = self.frame_seed();
        self.change_slide(active, None, |s| {
            let mut ids_alloc = IdAlloc::from_frames(&s.frames, seed);
            for mut f in frames {
                renumber(&mut f, &mut ids_alloc);
                f.placeholder = None;
                new_ids.push(f.id);
                s.frames.push(f);
            }
            let pasted = s.frames.iter_mut().filter(|f| new_ids.contains(&f.id));
            pasted.for_each(|f| super::connect::renamed(f, &ids_alloc.given));
            if DECK {
                if !animations.is_empty() {
                    crate::timing::paste(s, &animations, &new_ids, &mut |id| Some(media_ref(remap.get(from_media_ref(id)?)?)));
                }
                let given = |old: u32| ids_alloc.given.iter().find(|g| g.0 == old).map(|g| g.1);
                super::clips::add_to(s, &clips.iter().filter_map(|(old, how)| Some((given(*old)?, *how))).collect::<Vec<_>>());
            }
        });
        self.end_group();
        self.sel.frames = new_ids;
        self.sel.editing = None;
        true
    }

    /// Restacks the selected frames: `front`, `forward`, `backward` or `back`.
    pub fn restack(&mut self, how: &str) {
        let ids = self.sel.frames.clone();
        let active = self.sel.active;
        self.change_slide(active, None, |s| {
            let picked: Vec<Frame> = s.frames.iter().filter(|f| ids.contains(&f.id)).cloned().collect();
            let rest: Vec<Frame> = s.frames.iter().filter(|f| !ids.contains(&f.id)).cloned().collect();
            match how {
                "front" => s.frames = [rest, picked].concat(),
                "back" => s.frames = [picked, rest].concat(),
                "forward" => {
                    for i in (0..s.frames.len().saturating_sub(1)).rev() {
                        if ids.contains(&s.frames[i].id) && !ids.contains(&s.frames[i + 1].id) {
                            s.frames.swap(i, i + 1);
                        }
                    }
                }
                _ => {
                    for i in 1..s.frames.len() {
                        if ids.contains(&s.frames[i].id) && !ids.contains(&s.frames[i - 1].id) {
                            s.frames.swap(i, i - 1);
                        }
                    }
                }
            }
        });
    }

    /// Whether a restack would change anything.
    pub fn can_restack(&self, how: &str) -> bool {
        let Some(s) = self.shown() else { return false };
        let ids = &self.sel.frames;
        if ids.is_empty() {
            return false;
        }
        let picked: Vec<bool> = s.frames.iter().map(|f| ids.contains(&f.id)).collect();
        match how {
            "front" | "forward" => picked.iter().rposition(|p| !p).is_some_and(|last_unpicked| picked[..last_unpicked].iter().any(|p| *p)),
            _ => picked.iter().position(|p| !p).is_some_and(|first_unpicked| picked[first_unpicked..].iter().any(|p| *p)),
        }
    }

    /// Lines up the selected frames (`left`, `center`, `right`, `top`, `middle` or `bottom`), with
    /// each other or with the slide.
    pub fn align_frames(&mut self, host: &mut dyn Measurer, how: &str, to_slide: bool) {
        let boxes = self.selected_boxes(host);
        if boxes.len() < 2 && !to_slide {
            return;
        }
        // Edges are where a turned frame shows them: half its width and height across the slide.
        let half = |b: &Boxed| {
            let (sin, cos) = b.rot.to_radians().sin_cos();
            (((b.w * cos).abs() + (b.h * sin).abs()) / 2.0, ((b.w * sin).abs() + (b.h * cos).abs()) / 2.0)
        };
        let middle = |b: &Boxed| (b.x + b.w / 2.0, b.y + b.h / 2.0);
        let (l, t, r, bt) = if to_slide {
            let (w, h) = self.size();
            (0.0, 0.0, w, h)
        } else {
            boxes.iter().fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |(l, t, r, bt), (_, b)| {
                let ((x, y), (hw, hh)) = (middle(b), half(b));
                (l.min(x - hw), t.min(y - hh), r.max(x + hw), bt.max(y + hh))
            })
        };
        let ids: Vec<u32> = boxes.iter().map(|(id, _)| *id).collect();
        self.with_frames(host, &ids, None, |fr, b| {
            let ((x, y), (hw, hh)) = (middle(&b), half(&b));
            let (nx, ny) = match how {
                "left" => (l + hw, y),
                "center" => ((l + r) / 2.0, y),
                "right" => (r - hw, y),
                "top" => (x, t + hh),
                "middle" => (x, (t + bt) / 2.0),
                _ => (x, bt - hh),
            };
            let mut to = fr.shape.xfrm.clone().unwrap_or_else(|| xfrm_of(&b));
            to.x = px_emu(nx - b.w / 2.0);
            to.y = px_emu(ny - b.h / 2.0);
            fr.shape.xfrm = Some(to);
        });
    }

    /// Spaces three or more selected frames evenly across (`horizontal`) or down.
    pub fn distribute(&mut self, host: &mut dyn Measurer, horizontal: bool) {
        let mut boxes = self.selected_boxes(host);
        if boxes.len() < 3 {
            return;
        }
        boxes.sort_by(|a, b| if horizontal { a.1.x.total_cmp(&b.1.x) } else { a.1.y.total_cmp(&b.1.y) });
        let first = boxes[0].1;
        let last = boxes[boxes.len() - 1].1;
        let total: f64 = boxes.iter().map(|(_, b)| if horizontal { b.w } else { b.h }).sum();
        let span = if horizontal { last.x + last.w - first.x } else { last.y + last.h - first.y };
        let gap = (span - total) / (boxes.len() - 1) as f64;
        let mut at = if horizontal { first.x } else { first.y };
        let mut places = Vec::new();
        for (id, b) in &boxes {
            places.push((*id, at));
            at += (if horizontal { b.w } else { b.h }) + gap;
        }
        let ids: Vec<u32> = boxes.iter().map(|(id, _)| *id).collect();
        self.with_frames(host, &ids, None, |fr, b| {
            let Some((_, p)) = places.iter().find(|(id, _)| *id == fr.id) else { return };
            let mut x = fr.shape.xfrm.clone().unwrap_or_else(|| xfrm_of(&b));
            if horizontal {
                x.x = px_emu(*p);
            } else {
                x.y = px_emu(*p);
            }
            fr.shape.xfrm = Some(x);
        });
    }

    /// Groups the selected frames.
    #[inline(never)]
    pub fn group(&mut self, host: &mut dyn Measurer) {
        // A layout's placeholders have to stay its own.
        if self.sel.active >= super::DESIGNS && self.sel.frames.iter().any(|id| self.frame(*id).is_some_and(|f| f.placeholder.is_some())) {
            return;
        }
        let boxes = self.selected_boxes(host);
        if boxes.len() < 2 {
            return;
        }
        let ids: Vec<u32> = boxes.iter().map(|(id, _)| *id).collect();
        let l = boxes.iter().map(|(_, b)| b.x).fold(f64::MAX, f64::min);
        let t = boxes.iter().map(|(_, b)| b.y).fold(f64::MAX, f64::min);
        let r = boxes.iter().map(|(_, b)| b.x + b.w).fold(f64::MIN, f64::max);
        let bt = boxes.iter().map(|(_, b)| b.y + b.h).fold(f64::MIN, f64::max);
        let active = self.sel.active;
        let mut gid = 0;
        let seed = self.frame_seed();
        self.change_slide(active, None, |s| {
            gid = new_frame_id(&s.frames, seed);
            let at = s.frames.iter().position(|f| ids.contains(&f.id)).unwrap_or(s.frames.len());
            let mut members = Vec::new();
            for f in s.frames.iter_mut().filter(|f| ids.contains(&f.id)) {
                if let Some((_, b)) = boxes.iter().find(|(id, _)| *id == f.id) {
                    let mut x = f.shape.xfrm.clone().unwrap_or_else(|| xfrm_of(b));
                    x.x = px_emu(b.x);
                    x.y = px_emu(b.y);
                    x.width = px_emu(b.w);
                    x.height = px_emu(b.h);
                    f.shape.xfrm = Some(x);
                }
                members.push(f.clone());
            }
            s.frames.retain(|f| !ids.contains(&f.id));
            let rect = (px_emu(l), px_emu(t), px_emu(r - l), px_emu(bt - t));
            let group = Frame {
                id: gid,
                name: format!("Group {gid}"),
                description: None,
                decorative: false,
                hidden: false,
                shape: office_core::drawing::ShapeProps {
                    xfrm: Some(Xfrm { x: rect.0, y: rect.1, width: rect.2, height: rect.3, child: Some(rect), ..Default::default() }),
                    ..Default::default()
                },
                placeholder: None,
                link: None,
                content: FrameContent::Group { frames: members },
                origin: Origin::default(),
            };
            s.frames.insert(at.min(s.frames.len()), group);
        });
        self.sel.frames = vec![gid];
    }

    /// Takes the selected group's frames out of it, in the group's place.
    #[inline(never)]
    pub fn ungroup(&mut self) {
        let Some(&id) = self.sel.frames.first() else { return };
        let active = self.sel.active;
        // Where a placeholder's layout puts it, so one that's still there follows its layout again.
        let mut places = BTreeMap::new();
        if let Some(s) = self.slide(active) {
            if let Some(FrameContent::Group { frames }) = s.frames.iter().find(|f| f.id == id).map(|f| &f.content) {
                for f in frames.iter().filter(|f| f.placeholder.is_some()) {
                    let mut bare = f.clone();
                    bare.shape.xfrm = None;
                    places.extend(crate::resolve_xfrm(&self.doc, s, &bare).map(|x| (f.id, x)));
                }
            }
        }
        let mut out_ids = Vec::new();
        self.change_slide(active, None, |s| {
            let Some(i) = s.frames.iter().position(|f| f.id == id) else { return };
            let FrameContent::Group { frames } = s.frames[i].content.clone() else { return };
            let gx = s.frames[i].shape.xfrm.clone().unwrap_or_default();
            let gb = Boxed::of(&gx);
            let (gcx, gcy) = (gb.x + gb.w / 2.0, gb.y + gb.h / 2.0);
            let g_rot = gb.rot;
            let (sin, cos) = g_rot.to_radians().sin_cos();
            let odd_flip = gx.flip_h ^ gx.flip_v;
            let map = Map::IDENTITY.child(&gx);
            let kids: Vec<Frame> = frames
                .into_iter()
                .map(|mut f| {
                    if let Some(x) = &f.shape.xfrm {
                        let b = map.apply(Boxed::of(x));
                        let (mut dx, mut dy) = (b.x + b.w / 2.0 - gcx, b.y + b.h / 2.0 - gcy);
                        if gx.flip_h {
                            dx = -dx;
                        }
                        if gx.flip_v {
                            dy = -dy;
                        }
                        let (rx, ry) = (dx * cos - dy * sin, dx * sin + dy * cos);
                        let mut nx = x.clone();
                        nx.x = px_emu(gcx + rx - b.w / 2.0);
                        nx.y = px_emu(gcy + ry - b.h / 2.0);
                        nx.width = px_emu(b.w);
                        nx.height = px_emu(b.h);
                        let rot = if odd_flip { g_rot - b.rot } else { g_rot + b.rot };
                        nx.rotation = Angle::from_degrees(rot.rem_euclid(360.0));
                        nx.flip_h = b.flip_h ^ gx.flip_h;
                        nx.flip_v = b.flip_v ^ gx.flip_v;
                        f.shape.xfrm = (places.get(&f.id) != Some(&nx)).then_some(nx);
                    }
                    out_ids.push(f.id);
                    f
                })
                .collect();
            s.frames.splice(i..=i, kids);
        });
        self.sel.frames = out_ids;
    }

    // ---- formatting frames ----

    /// Restyles all the text in the selected frames (or, while editing, the selected text).
    pub fn text_style(&mut self, patch: &TextPatch) {
        if self.sel.editing.is_some() {
            let paragraph = patch.paragraph();
            let sel = self.sel.editing.as_ref().map(|e| e.sel.clone()).unwrap();
            if sel.is_collapsed() && paragraph.is_none() {
                // What's typed next looks as the text there does, but for this.
                let there = || pos::para(&self.editing_blocks(), &sel.focus.path).map(|p| text::typing_props(p, sel.focus.offset));
                let mut props = self.pending.clone().or_else(there).unwrap_or_default();
                patch.apply(&mut props);
                self.pending = Some(props);
                return;
            }
            let letters = patch.has_letters();
            self.edit_text(None, |blocks, sel| {
                let mut splices = if letters { edit::format_runs(blocks, sel, &|r| patch.apply(r)) } else { Vec::new() };
                if patch.color.is_some() {
                    splices.extend(edit::change_runs(blocks, sel, &keep_link_color));
                }
                if let Some(props) = &paragraph {
                    splices.extend(edit::format_paras(blocks, sel, &|q| q.props.overlay(props)));
                }
                Edit { splices, selection: None }
            });
            return;
        }
        let ids = self.sel.frames.clone();
        let active = self.sel.active;
        let (paragraph, letters) = (patch.paragraph(), patch.has_letters());
        self.change_slide(active, None, |s| {
            for f in s.frames.iter_mut().filter(|f| ids.contains(&f.id)) {
                for_each_paragraph(f, &mut |q| {
                    for r in q.runs_mut() {
                        patch.apply(&mut r.props);
                        if patch.color.is_some() {
                            keep_link_color(r);
                        }
                    }
                    if letters {
                        let mut mark = q.mark.clone().unwrap_or_default();
                        patch.apply(&mut mark);
                        q.mark = Some(mark);
                    }
                    if let Some(props) = &paragraph {
                        q.props.overlay(props);
                    }
                });
            }
        });
    }

    /// The URL opened when a frame is clicked during a slideshow.
    pub fn set_link(&mut self, id: u32, url: Option<&str>) {
        let link = url.filter(|u| !u.is_empty()).map(|u| office_core::model::Link { url: Some(u.into()), ..Default::default() });
        self.change_slide(self.sel.active, None, |s| {
            if let Some(f) = find_frame_mut(&mut s.frames, id) {
                f.link = link;
                super::clicks::drop_action(f);
            }
        });
    }

    /// A frame's alt text. One whose description says what Writan made it from, a linked object or an
    /// equation, keeps that.
    pub fn set_alt_text(&mut self, id: u32, alt: &office_core::drawing::AltText) {
        self.change_slide(self.sel.active, None, |s| {
            let Some(f) = find_frame_mut(&mut s.frames, id).filter(|f| alt_text(f).is_some()) else { return };
            f.description = alt.description();
            f.decorative = alt.decorative;
            if let FrameContent::Picture { image } = &mut f.content {
                (image.description, image.decorative) = (f.description.clone(), f.decorative);
            }
        });
    }

    /// Bullets (`bullet`) or numbers (`numbered`) on the selected frames' paragraphs, or the ones selected in a
    /// table, or off when they already have them.
    pub fn toggle_bullets(&mut self, kind: &str) {
        let ids = self.sel.frames.clone();
        let editing = self.sel.editing.clone();
        let active = self.sel.active;
        let numbered = kind == "numbered";
        self.change_slide(active, None, |s| {
            let targets: Vec<u32> = match &editing {
                Some(e) => vec![e.frame],
                None => ids.clone(),
            };
            // On a layout or master they're in the list styles.
            let styles =
                |f: &Frame| if active >= super::DESIGNS && targets.contains(&f.id) { super::designs::own_styles(s, f) } else { Vec::new() };
            let styles: Vec<Vec<Element>> = s.frames.iter().map(styles).collect();
            for (f, styles) in s.frames.iter_mut().zip(&styles).filter(|(f, _)| targets.contains(&f.id)) {
                let mut all_on = true;
                let each = |f: &mut Frame, cb: &mut dyn FnMut(&mut Paragraph)| match (&f.content, &editing) {
                    (FrameContent::Table { .. }, Some(e)) => with_frame_blocks(f, |blocks| {
                        let (from, to) = e.sel.ordered();
                        for path in pos::paras_between(blocks, &from.path, &to.path) {
                            pos::para_mut(blocks, &path).into_iter().for_each(&mut *cb);
                        }
                    }),
                    _ => for_each_paragraph(f, cb),
                };
                each(f, &mut |q| {
                    let level = LVL_NAMES[q.props.level.unwrap_or(0).min(8) as usize];
                    let own = q.origin.get().and_then(|o| o.child(ns::A, "pPr"));
                    let said = own.into_iter().chain(styles.iter().filter_map(|l| l.child(ns::A, level)));
                    let marks = ["buNone", "buChar", "buAutoNum", "buBlip"];
                    let mark = said.flat_map(|p| p.elements()).find(|e| marks.contains(&e.local.as_str()));
                    all_on &= mark.is_some_and(|m| m.local.as_str() == if numbered { "buAutoNum" } else { "buChar" });
                });
                each(f, &mut |q| set_bullet(q, if all_on { None } else { Some(numbered) }));
            }
        });
    }

    /// Crops a picture frame: shares of the whole picture cut from each side (0 to 1), and the
    /// frame's new box in pixels.
    pub fn crop_picture(&mut self, id: u32, crop: [f64; 4], to: Boxed) {
        let active = self.sel.active;
        self.change_slide(active, None, |s| {
            let Some(f) = s.frames.iter_mut().find(|f| f.id == id) else { return };
            if !matches!(f.content, FrameContent::Picture { .. }) {
                return;
            }
            let mut origin = f.origin.get().cloned().unwrap_or_else(|| Element::new(ns::P, "pic"));
            let fill = origin.child_or_insert(ns::P, "blipFill");
            office_core::formats::dml::write_src_rect(fill, crop);
            f.origin = Origin::new(origin);
            let mut x = f.shape.xfrm.clone().unwrap_or_default();
            x.x = px_emu(to.x);
            x.y = px_emu(to.y);
            x.width = px_emu(to.w.max(1.0));
            x.height = px_emu(to.h.max(1.0));
            if let FrameContent::Picture { image } = &mut f.content {
                image.width = x.width;
                image.height = x.height;
            }
            f.shape.xfrm = Some(x);
        });
    }

    // ---- inserting ----

    pub(super) fn insert_frame(&mut self, mut frame: Frame) -> u32 {
        let active = self.sel.active;
        let mut id = 0;
        let seed = self.frame_seed();
        self.change_slide(active, None, |s| {
            id = new_frame_id(&s.frames, seed);
            frame.id = id;
            if frame.name.is_empty() {
                frame.name = format!("Shape {id}");
            }
            s.frames.push(frame);
        });
        self.sel.frames = vec![id];
        self.sel.editing = None;
        id
    }

    /// A text box in the middle of the slide, ready to type in.
    pub fn insert_text_box(&mut self) -> u32 {
        self.add_text_box(Origin::default())
    }

    /// Does [`Self::insert_text_box`], with the markup of the text's `body`.
    fn add_text_box(&mut self, body: Origin) -> u32 {
        let (w, h) = self.size();
        let (bw, bh) = (w * 0.4, 60.0);
        let xf = Xfrm { x: px_emu((w - bw) / 2.0), y: px_emu((h - bh) / 2.0), width: px_emu(bw), height: px_emu(bh), ..Default::default() };
        let mut f = Frame::text_box(0, xf, vec![Paragraph::default()]);
        f.name = String::new();
        if let FrameContent::Shape { text: Some(text), .. } = &mut f.content {
            text.origin = body;
        }
        let id = self.insert_frame(f);
        self.sel.editing = Some(Editing { frame: id, cell: None, sel: Selection::caret(Pos::start()) });
        id
    }

    /// A picture (its bytes and media type), `width` by `height` pixels, fitted inside most of
    /// the slide and centered.
    pub fn insert_image(&mut self, bytes: impl Into<std::sync::Arc<[u8]>>, content_type: &str, width: f64, height: f64, name: &str) -> u32 {
        let (w, h) = self.size();
        let k = (w * 0.6 / width.max(1.0)).min(h * 0.6 / height.max(1.0)).min(1.0);
        let (bw, bh) = (width * k, height * k);
        let media = self.add_media(content_type, bytes);
        let xf = Xfrm { x: px_emu((w - bw) / 2.0), y: px_emu((h - bh) / 2.0), width: px_emu(bw), height: px_emu(bh), ..Default::default() };
        let f = new_frame(
            if name.is_empty() { "Picture".into() } else { name.into() },
            None,
            office_core::drawing::ShapeProps { xfrm: Some(xf.clone()), preset: Some("rect".into()), ..Default::default() },
            picture_content(media, &xf),
        );
        self.insert_frame(f)
    }

    /// A table of `rows` by `cols`, in PowerPoint's default style with a header row.
    #[inline(never)]
    pub fn insert_table(&mut self, rows: u32, cols: u32) -> u32 {
        let (w, h) = self.size();
        let (rows, cols) = (rows.clamp(1, 50) as usize, cols.clamp(1, 20) as usize);
        let bw = w * 0.8;
        // A line of text and the cell's margins: a row can't be drawn shorter.
        let row_h = super::text::DEFAULT_LINE + 2.0 * 4.8;
        let col = px_emu(bw / cols as f64);
        let tbl_pr = Element::new(ns::A, "tblPr").with_attr("", "firstRow", "1").with_attr("", "bandRow", "1");
        let table = Table {
            columns: vec![col; cols],
            rows: (0..rows)
                .map(|_| Row {
                    cells: (0..cols).map(|_| Cell { blocks: vec![Block::Paragraph(Paragraph::default())], ..Default::default() }).collect(),
                    height: Some(px_emu(row_h)),
                    header: false,
                    origin: Origin::default(),
                })
                .collect(),
            style: Some("{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}".into()),
            origin: Origin::new(Element::new(ns::A, "tbl").with_child(tbl_pr)),
        };
        let th = row_h * rows as f64;
        let xf = Xfrm {
            x: px_emu((w - bw) / 2.0),
            y: px_emu(((h - th) / 2.0).max(0.0)),
            width: px_emu(bw),
            height: px_emu(th),
            ..Default::default()
        };
        let f = new_frame(
            "Table".into(),
            None,
            office_core::drawing::ShapeProps { xfrm: Some(xf), ..Default::default() },
            FrameContent::Table { table },
        );
        self.insert_frame(f)
    }

    /// A chart of some made-up data, to change, in the middle of the slide.
    pub fn insert_chart(&mut self, kind: ChartKind, grouping: ChartGrouping) -> u32 {
        let table = ChartTable::sample(kind, grouping);
        self.insert_chart_of(&table)
    }

    /// A chart of `table`. 0 when there can't be one.
    pub fn insert_chart_of(&mut self, table: &ChartTable) -> u32 {
        let value = serde_json::to_string(table).unwrap_or_default();
        let edits = vec![ChartEdit { field: ChartField::Table, series: 0, point: 0, value }];
        let made = self.doc.package.as_ref().and_then(|pkg| pptx::chart::edited(pkg, pptx::chart::NEW, &edits));
        if made.is_none() {
            return 0;
        }
        let (w, h) = self.size();
        // As big as PowerPoint makes one: two thirds of the slide.
        let (bw, bh) = (w * 2.0 / 3.0, h * 0.79);
        let xf = Xfrm { x: px_emu((w - bw) / 2.0), y: px_emu((h - bh) / 2.0), width: px_emu(bw), height: px_emu(bh), ..Default::default() };
        let shape = office_core::drawing::ShapeProps { xfrm: Some(xf), ..Default::default() };
        let content = FrameContent::Raw { xml: pptx::new_chart(), chart_part: None, edits };
        self.insert_frame(new_frame("Chart".into(), None, shape, content))
    }

    // ---- linked Excel ranges & charts ----

    /// Inserts a table populated from a linked Excel range, tagged in `frame.description`.
    pub fn insert_linked_table(&mut self, tag: &str, rows: &[Vec<LinkedCell>], name: &str) -> u32 {
        let (w, h) = self.size();
        let row_count = rows.len().clamp(1, 50);
        let col_count = rows.iter().map(Vec::len).max().unwrap_or(1).clamp(1, 20);
        let pref_w = w * 0.72;
        let pref_row_h = (32.0_f64).min((h * 0.45) / row_count as f64).max(20.0);
        let pref_h = pref_row_h * row_count as f64;
        let (x, y, bw, th) = self.place_linked_frame(pref_w, pref_h, false);
        let row_h = (th / row_count as f64).max(1.0);
        let table = build_linked_slide_table(rows, bw, row_h, None, None);
        let xf = Xfrm { x: px_emu(x), y: px_emu(y), width: px_emu(bw), height: px_emu(th), ..Default::default() };
        let f = new_frame(
            if name.is_empty() { format!("Linked Table ({row_count}x{col_count})") } else { name.into() },
            Some(tag.into()),
            office_core::drawing::ShapeProps { xfrm: Some(xf), ..Default::default() },
            FrameContent::Table { table },
        );
        self.insert_frame(f)
    }

    /// Computes a non-overlapping `(x, y, width, height)` in pixels for a newly inserted linked object
    /// on the active slide, keeping clear of title/subtitle frames and existing linked objects.
    fn place_linked_frame(&self, pref_w: f64, pref_h: f64, preserve_aspect: bool) -> (f64, f64, f64, f64) {
        let (w, h) = self.size();
        let margin_x = 24.0;
        let margin_y = 24.0;
        let gap = 16.0;
        let max_w = (w - 2.0 * margin_x).max(40.0);
        let bw = pref_w.min(max_w).max(40.0);
        let bh = pref_h.max(24.0);
        let center_x = |width: f64| ((w - width) / 2.0).max(margin_x);

        let mut header_top: Option<f64> = None;
        let mut header_bottom: Option<f64> = None;
        let mut linked_spans: Vec<(f64, f64)> = Vec::new();

        if let Some(slide) = self.shown() {
            for f in &slide.frames {
                if f.hidden {
                    continue;
                }
                let Some(xf) = crate::resolve(&self.doc, slide, f).xfrm else { continue };
                let top = xf.y.0 as f64 / 9525.0;
                let bottom = (xf.y.0 + xf.height.0) as f64 / 9525.0;
                if bottom <= top {
                    continue;
                }
                if f.description.as_deref().is_some_and(|t| t.starts_with(EXCEL_LINK_PREFIX)) {
                    linked_spans.push((top, bottom));
                } else if is_title_or_subtitle_frame(f) {
                    header_top = Some(header_top.map_or(top, |t| t.min(top)));
                    header_bottom = Some(header_bottom.map_or(bottom, |b| b.max(bottom)));
                }
            }
        }

        let mut bands: Vec<(f64, f64)> = Vec::new();
        if let (Some(ht), Some(hb)) = (header_top, header_bottom) {
            let below_top = hb + gap;
            let below_bottom = h - margin_y;
            if below_bottom > below_top + 40.0 {
                bands.push((below_top, below_bottom));
            }
            let above_top = margin_y;
            let above_bottom = ht - gap;
            if above_bottom > above_top + 40.0 {
                bands.push((above_top, above_bottom));
            }
        }
        if bands.is_empty() {
            bands.push(((h * 0.12).max(margin_y), (h - margin_y).max(margin_y + 40.0)));
        }

        let mut best_fit: Option<(f64, f64)> = None;
        for &(band_top, band_bottom) in &bands {
            let lowest =
                linked_spans.iter().filter(|&&(t, b)| b > band_top - 1.0 && t < band_bottom + 1.0).map(|&(_, b)| b).reduce(f64::max);
            let start_y = lowest.map_or(band_top, |lb| lb + gap);
            let avail_h = band_bottom - start_y;
            if avail_h >= bh {
                return (center_x(bw), start_y, bw, bh);
            }
            if best_fit.is_none_or(|(_, ah)| ah < 100.0 && avail_h > ah) {
                best_fit = Some((start_y, avail_h));
            }
        }

        if let Some((start_y, avail_h)) = best_fit.filter(|&(_, ah)| ah >= 60.0) {
            let fit_h = avail_h.min(bh);
            let fit_w = if preserve_aspect { (bw * (fit_h / bh)).min(max_w).max(40.0) } else { bw };
            return (center_x(fit_w), start_y, fit_w, fit_h);
        }

        let (band_top, band_bottom) =
            bands.iter().copied().max_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0))).unwrap_or((margin_y, h - margin_y));
        let band_h = (band_bottom - band_top).max(40.0);
        let fit_h = bh.min(band_h);
        let fit_w = if preserve_aspect { (bw * (fit_h / bh)).min(max_w).max(40.0) } else { bw };
        (center_x(fit_w), band_top, fit_w, fit_h)
    }

    /// Updates every table frame carrying `tag` in place across all slides (including inside groups), preserving position and style.
    pub fn update_linked_table(&mut self, tag: &str, rows: &[Vec<LinkedCell>]) -> bool {
        if rows.is_empty() {
            return false;
        }
        let matching_slides = self.showing(|s| has_linked_frame(&s.frames, tag, |f| matches!(f.content, FrameContent::Table { .. })));
        if matching_slides.is_empty() {
            return false;
        }
        let rows = rows.to_vec();
        let grouped = matching_slides.len() > 1;
        if grouped {
            self.begin_group();
        }
        for slide_index in matching_slides {
            let tag = tag.to_string();
            let rows = rows.clone();
            self.change_slide(slide_index, None, |s| {
                update_linked_tables_in_frames(&mut s.frames, &tag, &rows);
            });
        }
        if grouped {
            self.end_group();
        }
        true
    }

    /// Inserts a picture tagged with `tag` in `frame.description` (for linked Excel charts).
    pub fn insert_linked_image(
        &mut self,
        tag: &str,
        bytes: impl Into<std::sync::Arc<[u8]>>,
        content_type: &str,
        width: f64,
        height: f64,
        name: &str,
    ) -> u32 {
        let (w, h) = self.size();
        let k = (w * 0.55 / width.max(1.0)).min(h * 0.45 / height.max(1.0)).min(1.0);
        let (pref_w, pref_h) = (width * k, height * k);
        let media = self.add_media(content_type, bytes);
        let (x, y, bw, bh) = self.place_linked_frame(pref_w, pref_h, true);
        let xf = Xfrm { x: px_emu(x), y: px_emu(y), width: px_emu(bw), height: px_emu(bh), ..Default::default() };
        let f = new_frame(
            if name.is_empty() { "Linked Chart".into() } else { name.into() },
            Some(tag.into()),
            office_core::drawing::ShapeProps { xfrm: Some(xf.clone()), preset: Some("rect".into()), ..Default::default() },
            picture_content(media, &xf),
        );
        self.insert_frame(f)
    }

    /// Puts `bytes` in place of the picture `media` on every slide that shows it (inside groups
    /// too), as one change that undo takes back whole. `reshape`, the new height over width when
    /// the picture's shape changed (cropped or turned in the image editor): each frame keeps its
    /// width, takes that height and loses its crop, which was made on the old shape. Returns the
    /// new picture's media id, or `None` if no slide or layout shows `media`.
    pub fn replace_media(
        &mut self,
        media: &str,
        bytes: impl Into<std::sync::Arc<[u8]>>,
        content_type: &str,
        reshape: Option<f64>,
    ) -> Option<String> {
        fn shows(frames: &[Frame], media: &str) -> bool {
            frames.iter().any(|f| match &f.content {
                FrameContent::Picture { image } => image.media == media,
                FrameContent::Group { frames } => shows(frames, media),
                _ => false,
            })
        }
        /// The pictures showing `media` whose box comes from the layout (a placeholder's).
        fn boxless<'a>(frames: &'a [Frame], media: &str, out: &mut Vec<&'a Frame>) {
            for f in frames {
                match &f.content {
                    FrameContent::Picture { image } if image.media == media && f.shape.xfrm.is_none() => out.push(f),
                    FrameContent::Group { frames } => boxless(frames, media, out),
                    _ => {}
                }
            }
        }
        fn replace(frames: &mut [Frame], media: &str, id: &str, reshape: Option<f64>, boxes: &[(u32, Xfrm)]) {
            for f in frames {
                match &mut f.content {
                    FrameContent::Picture { image } if image.media == media => {
                        image.media = id.to_string();
                        let Some(ratio) = reshape else { continue };
                        // A picture in a placeholder needs a box of its own to change.
                        if f.shape.xfrm.is_none() {
                            f.shape.xfrm = boxes.iter().find(|(frame, _)| *frame == f.id).map(|(_, x)| x.clone());
                        }
                        if let Some(x) = f.shape.xfrm.as_mut() {
                            x.height = Emu(((x.width.0 as f64) * ratio).round().max(1.0) as i64);
                            image.width = x.width;
                            image.height = x.height;
                        }
                        if f.origin.get().and_then(office_core::formats::dml::read_src_rect).is_some_and(|c| c.iter().any(|x| *x != 0.0)) {
                            let mut origin = f.origin.get().cloned().unwrap_or_else(|| Element::new(ns::P, "pic"));
                            office_core::formats::dml::write_src_rect(origin.child_or_insert(ns::P, "blipFill"), [0.0; 4]);
                            f.origin = Origin::new(origin);
                        }
                    }
                    FrameContent::Group { frames } => replace(frames, media, id, reshape, boxes),
                    _ => {}
                }
            }
        }
        let slides = self.showing(|s| shows(&s.frames, media));
        if slides.is_empty() {
            return None;
        }
        let reshape = reshape.filter(|r| r.is_finite() && *r > 0.0);
        let id = self.add_media(content_type, bytes);
        let grouped = slides.len() > 1;
        if grouped {
            self.begin_group();
        }
        for slide in slides {
            let mut boxes = Vec::new();
            if let (Some(_), Some(s)) = (reshape, self.slide(slide)) {
                let mut frames = Vec::new();
                boxless(&s.frames, media, &mut frames);
                boxes = frames.into_iter().filter_map(|f| crate::resolve_xfrm(&self.doc, s, f).map(|x| (f.id, x))).collect();
            }
            self.change_slide(slide, None, |s| replace(&mut s.frames, media, &id, reshape, &boxes));
        }
        if grouped {
            self.end_group();
        }
        Some(id)
    }

    /// Replaces the image bytes of every picture frame carrying `tag` in place (including inside groups), preserving position and size.
    pub fn update_linked_image(&mut self, tag: &str, bytes: impl Into<std::sync::Arc<[u8]>>, content_type: &str) -> bool {
        let matching_slides = self.showing(|s| has_linked_frame(&s.frames, tag, |f| matches!(f.content, FrameContent::Picture { .. })));
        if matching_slides.is_empty() {
            return false;
        }
        let media = self.add_media(content_type, bytes);
        let grouped = matching_slides.len() > 1;
        if grouped {
            self.begin_group();
        }
        for slide_index in matching_slides {
            let tag = tag.to_string();
            let media = media.clone();
            self.change_slide(slide_index, None, |s| {
                update_linked_images_in_frames(&mut s.frames, &tag, &media);
            });
        }
        if grouped {
            self.end_group();
        }
        true
    }

    /// Clears `tag` from every frame carrying it (including inside groups) without deleting the frames.
    pub fn clear_link_tag(&mut self, tag: &str) -> bool {
        let matching_slides = self.showing(|s| has_linked_frame(&s.frames, tag, |_| true));
        if matching_slides.is_empty() {
            return false;
        }
        let grouped = matching_slides.len() > 1;
        if grouped {
            self.begin_group();
        }
        for slide_index in matching_slides {
            let tag = tag.to_string();
            self.change_slide(slide_index, None, |s| {
                clear_link_tag_in_frames(&mut s.frames, &tag);
            });
        }
        if grouped {
            self.end_group();
        }
        true
    }

    /// Every `(slide_index, frame_id, tag)` for linked Excel frames in the deck, including grouped frames.
    pub fn linked_tags(&mut self) -> Vec<(usize, u32, String)> {
        // Layouts are read as slides only once they're needed, as for one with a link on it.
        let mut out = Vec::new();
        self.art.parts.values().for_each(|a| collect_linked_tags_in_frames(&a.frames, 0, &mut out));
        if !std::mem::take(&mut out).is_empty() {
            self.load_designs();
        }
        for (si, s) in self.all_slides() {
            collect_linked_tags_in_frames(&s.frames, si, &mut out);
        }
        out
    }

    // ---- inline LaTeX math (real PowerPoint Office Math / a14:m OMML) ----

    /// Inserts a native PowerPoint Office Math (`a14:m` / `m:oMathPara`) text-box frame on the
    /// active slide, tagged with `tag` in `p:cNvPr/@descr` so Writan draws it from its LaTeX and
    /// re-edits the LaTeX source while PowerPoint opens it as a native editable equation.
    pub fn insert_math(&mut self, tag: &str, omml_xml: &str, fallback_text: &str, width: f64, height: f64) -> u32 {
        let Some(body) = build_slide_math_body(omml_xml, fallback_text) else {
            return 0;
        };
        let (w, h) = self.size();
        let k = (w * 0.8 / width.max(1.0)).min(h * 0.6 / height.max(1.0)).min(1.0);
        let (bw, bh) = ((width * k).max(8.0), (height * k).max(8.0));
        let x = ((w - bw) / 2.0).max(24.0);
        let y = ((h - bh) / 2.0).max(24.0);
        let xf = Xfrm { x: px_emu(x), y: px_emu(y), width: px_emu(bw), height: px_emu(bh), ..Default::default() };
        let f = Frame {
            id: 0,
            name: "Equation".into(),
            description: Some(tag.into()),
            decorative: false,
            hidden: false,
            shape: office_core::drawing::ShapeProps { xfrm: Some(xf), preset: Some("rect".into()), ..Default::default() },
            placeholder: None,
            link: None,
            content: FrameContent::Shape { text: Some(body), connector: false },
            origin: Origin::default(),
        };
        self.insert_frame(f)
    }

    /// Replaces a LaTeX math frame's Office Math XML, tag, and dimensions in place while preserving
    /// its center position. Accepts both OMML `<p:sp>` frames and legacy tagged `<p:pic>` frames.
    pub fn update_math(&mut self, id: u32, tag: &str, omml_xml: &str, fallback_text: &str, width: f64, height: f64) -> bool {
        let active = self.sel.active;
        let Some(slide) = self.slide(active) else {
            return false;
        };
        let is_math_frame = find_frame(&slide.frames, id).is_some_and(|f| {
            matches!(f.content, FrameContent::Shape { .. } | FrameContent::Picture { .. })
                && f.description.as_deref().is_some_and(|d| d.starts_with(LATEX_MATH_PREFIX))
        });
        if !is_math_frame {
            return false;
        }
        let Some(body) = build_slide_math_body(omml_xml, fallback_text) else {
            return false;
        };
        let (w, h) = self.size();
        let k = (w * 0.8 / width.max(1.0)).min(h * 0.6 / height.max(1.0)).min(1.0);
        let (bw, bh) = ((width * k).max(8.0), (height * k).max(8.0));
        let tag = tag.to_string();
        let new_w = px_emu(bw);
        let new_h = px_emu(bh);
        self.change_slide(active, None, |s| {
            if let Some(f) = find_frame_mut(&mut s.frames, id) {
                f.description = Some(tag.clone());
                f.name = "Equation".into();
                if let Some(xf) = f.shape.xfrm.as_mut() {
                    let cx = xf.x.0 + xf.width.0 / 2;
                    let cy = xf.y.0 + xf.height.0 / 2;
                    xf.width = new_w;
                    xf.height = new_h;
                    xf.x = Emu((cx - new_w.0 / 2).max(0));
                    xf.y = Emu((cy - new_h.0 / 2).max(0));
                }
                f.content = FrameContent::Shape { text: Some(body.clone()), connector: false };
                f.origin = Origin::default();
            }
        });
        true
    }

    /// Changes the selected table: `header`/`banded` turn those looks on or off, `rows`/`cols`
    /// set the counts, `style` sets its table style.
    #[inline(never)]
    pub fn table_op(&mut self, op: &str, value: Option<&str>) {
        let Some(&id) = self.sel.frames.first() else { return };
        let active = self.sel.active;
        self.change_slide(active, None, |s| {
            let Some(f) = s.frames.iter_mut().find(|f| f.id == id) else { return };
            let FrameContent::Table { table } = &mut f.content else { return };
            match op {
                "header" | "banded" => {
                    let key = if op == "header" { "firstRow" } else { "bandRow" };
                    let mut origin = table.origin.get().cloned().unwrap_or_else(|| Element::new(ns::A, "tbl"));
                    let pr = origin.child_or_insert(ns::A, "tblPr");
                    let on = pr.attr(key).and_then(office_core::units::parse_bool).unwrap_or(false);
                    pr.set_attr("", key, if on { "0" } else { "1" });
                    table.origin = Origin::new(origin);
                }
                "rows" => {
                    let n = value.and_then(|v| v.parse::<usize>().ok()).unwrap_or(table.rows.len()).clamp(1, 50);
                    let cols = table.columns.len();
                    let h = table.rows.last().and_then(|r| r.height);
                    while table.rows.len() < n {
                        table.rows.push(Row {
                            cells: (0..cols)
                                .map(|_| Cell { blocks: vec![Block::Paragraph(Paragraph::default())], ..Default::default() })
                                .collect(),
                            height: h,
                            header: false,
                            origin: Origin::default(),
                        });
                    }
                    table.rows.truncate(n);
                }
                "cols" => {
                    let n = value.and_then(|v| v.parse::<usize>().ok()).unwrap_or(table.columns.len()).clamp(1, 20);
                    let total: i64 = table.columns.iter().map(|c| c.0).sum();
                    let each = Emu(total / n as i64);
                    table.columns = vec![each; n];
                    for row in &mut table.rows {
                        while row.cells.len() < n {
                            row.cells.push(Cell { blocks: vec![Block::Paragraph(Paragraph::default())], ..Default::default() });
                        }
                        row.cells.truncate(n);
                    }
                }
                "style" => {
                    table.style = value.map(str::to_string);
                    // Direct colors and borders would otherwise conceal the chosen look.
                    for cell in table.rows.iter_mut().flat_map(|r| &mut r.cells) {
                        cell.fill = None;
                        if let Some(o) = cell.origin.get() {
                            let mut o = o.clone();
                            if let Some(pr) = o.child_mut(ns::A, "tcPr") {
                                for local in [
                                    "solidFill",
                                    "gradFill",
                                    "noFill",
                                    "pattFill",
                                    "blipFill",
                                    "lnL",
                                    "lnR",
                                    "lnT",
                                    "lnB",
                                    "lnTlToBr",
                                    "lnBlToTr",
                                ] {
                                    pr.remove_children(ns::A, local);
                                }
                            }
                            cell.origin = Origin::new(o);
                        }
                        for block in &mut cell.blocks {
                            if let Block::Paragraph(p) = block {
                                for r in p.runs_mut() {
                                    r.props.color = None;
                                }
                                if let Some(mark) = &mut p.mark {
                                    mark.color = None;
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
            super::table_cells::fit_spans(table);
            if let Some(x) = &mut f.shape.xfrm {
                let rows_h: i64 = table.rows.iter().filter_map(|r| r.height.map(|h| h.0)).sum();
                if rows_h > 0 {
                    x.height = Emu(rows_h);
                }
            }
        });
        self.stay_in_table();
    }

    // ---- editing text ----

    /// Starts editing a frame's text: at a point on the slide (or with all of it selected).
    pub fn begin_edit(&mut self, host: &mut dyn Measurer, id: u32, at: Option<(f64, f64)>) -> bool {
        let (blocks, is_table) = {
            let Some(slide) = self.shown() else { return false };
            let Some(f) = slide.frames.iter().find(|f| f.id == id) else { return false };
            if !matches!(&f.content, FrameContent::Shape { .. } | FrameContent::Table { .. }) {
                return false;
            }
            // Native OMML equation frames are edited through the LaTeX modal, never raw text editing.
            if frame_math_tag(f).is_some() {
                return false;
            }
            (frame_blocks(f), matches!(f.content, FrameContent::Table { .. }))
        };
        let sel = match at.and_then(|(x, y)| self.text_hit(host, id, x, y)) {
            Some(p) => Selection::caret(p),
            // A table starts in its first cell; a shape's text is all selected.
            None if is_table => Selection::caret(pos::story_start(&blocks).unwrap_or(Pos::start())),
            None => match (pos::story_start(&blocks), pos::story_end(&blocks)) {
                (Some(a), Some(b)) => Selection { anchor: a, focus: b },
                _ => Selection::caret(Pos::start()),
            },
        };
        let cell = sel.focus.path.cell().map(|(_, r, c)| (r, c));
        self.sel.frames = vec![id];
        self.sel.editing = Some(Editing { frame: id, cell, sel });
        self.pending = None;
        self.history.seal();
        true
    }

    pub fn end_edit(&mut self) {
        if let Some(e) = self.sel.editing.take() {
            self.sel.frames = vec![e.frame];
        }
        self.pending = None;
        self.history.seal();
    }

    /// A frame's laid-out text, where it sits in its own space, and that space on the slide
    /// ([`Boxed::for_text`]). A frame in a group (the editing frame never is) is placed through the
    /// groups it sits in.
    pub(super) fn edit_flow(&mut self, host: &mut dyn Measurer, id: u32) -> Option<(TextFlow, f64, f64, Boxed)> {
        let active = self.sel.active;
        let caret = self.caret_para(active);
        let SlidesView { doc, art, tables, measure, styles, cache, graphics, .. } = self;
        let slide = super::designs::slide_in(doc, active)?;
        let mut ctx = Ctx { host, measure, styles };
        let mut d = Drawer { doc, art, tables, ctx: &mut ctx, cache, graphics, caret };
        let mut groups = Vec::new();
        let (f, map) = locate(&d, slide, &slide.frames, id, Map::IDENTITY, &mut groups)?;
        let b = d.boxed(slide, f, map);
        let mut turn = 0;
        let (x, y, flow) = match &f.content {
            FrameContent::Shape { text: Some(body), .. } => {
                let look = d.look(slide, f);
                let (x, y, settings, flow) = d.text_flow(slide, f, body, &b, &look);
                turn = settings.vertical;
                (x, y, flow)
            }
            FrameContent::Table { table } => {
                let paint = super::text::Paint::new(doc, slide);
                let style = super::table_style::style_for(tables, table);
                let mut r = TableText { paint: &paint, style, table, equations: Default::default() };
                let flow = flow::layout_table(d.ctx, d.cache, &mut r, table, Path::top(0), b.w);
                (0.0, 0.0, TextFlow { flow, columns: vec![(f64::MIN, f64::MAX, 0.0)], equations: r.equations })
            }
            _ => return None,
        };
        Some((flow, x, y, in_groups(b, &groups).for_text(turn)))
    }

    /// The text position at a slide point inside a frame.
    fn text_hit(&mut self, host: &mut dyn Measurer, id: u32, x: f64, y: f64) -> Option<Pos> {
        let (flow, ox, oy, b) = self.edit_flow(host, id)?;
        let (lx, ly) = b.to_local(x, y);
        let mut ctx = Ctx { host, measure: &mut self.measure, styles: &mut self.styles };
        let (tx, ty) = flow.at(lx - ox, (ly - oy).max(0.0));
        flow::hit(&mut ctx, &flow.flow, tx, ty)
    }

    /// A click (or double click, `count` 2, for a word; 3 for a paragraph) in the editing frame.
    pub fn text_click(&mut self, host: &mut dyn Measurer, x: f64, y: f64, extend: bool, count: u32) {
        let Some(e) = self.sel.editing.clone() else { return };
        let Some(at) = self.text_hit(host, e.frame, x, y) else { return };
        let blocks = self.editing_blocks();
        let flat = pos::para(&blocks, &at.path).map(text::flat).unwrap_or_default();
        let sel = if extend {
            Selection { anchor: e.sel.anchor.clone(), focus: at }
        } else if count == 2 {
            let (a, b) = para::word_at(&flat.text, at.offset);
            Selection { anchor: Pos::new(at.path.clone(), a), focus: Pos::new(at.path, b) }
        } else if count >= 3 {
            Selection { anchor: Pos::new(at.path.clone(), 0), focus: Pos::new(at.path, flat.text.len() as u32) }
        } else {
            Selection::caret(at)
        };
        self.pressed = (!extend).then(|| Press::new(sel.clone(), count));
        self.set_text_sel(sel);
    }

    /// Dragging on from a click in the editing frame.
    pub fn text_drag(&mut self, host: &mut dyn Measurer, x: f64, y: f64) {
        let Some(e) = self.sel.editing.clone() else { return };
        let Some(at) = self.text_hit(host, e.frame, x, y) else { return };
        let text = pos::para(&self.editing_blocks(), &at.path).map(|p| text::flat(p).text).unwrap_or_default();
        let sel = Press::drag(&mut self.pressed, &e.sel, at, &text);
        self.set_text_sel(sel);
        if let Some(e) = &self.sel.editing {
            Press::settle(&mut self.pressed, &e.sel);
        }
    }

    /// A selection between cells of a table, of the whole cells.
    fn in_whole_cells(&self, sel: Selection) -> Selection {
        match sel.anchor.path.cell() == sel.focus.path.cell() {
            true => sel,
            false => pos::whole_cells(&self.editing_blocks(), sel),
        }
    }

    pub(super) fn set_text_sel(&mut self, sel: Selection) {
        let sel = self.in_whole_cells(sel);
        if let Some(e) = &mut self.sel.editing {
            e.cell = sel.focus.path.cell().map(|(_, r, c)| (r, c));
            e.sel = sel;
        }
        self.pending = None;
        self.goal_x = None;
        self.history.seal();
    }

    /// The editing frame's text as blocks (a copy).
    pub(super) fn editing_blocks(&self) -> Vec<Block> {
        let Some(e) = &self.sel.editing else { return Vec::new() };
        self.shown().and_then(|s| s.frames.iter().find(|f| f.id == e.frame)).map(frame_blocks).unwrap_or_default()
    }

    /// Runs a text edit on the editing frame's blocks, as an undo step (joining a run of typing).
    pub(super) fn edit_text(&mut self, kind: Option<&'static str>, f: impl FnOnce(&mut Vec<Block>, &Selection) -> Edit) {
        let Some(e) = self.sel.editing.clone() else { return };
        let active = self.sel.active;
        let mut new_sel = None;
        if active >= super::DESIGNS {
            self.change_slide(active, kind, |s| {
                let Some(fr) = s.frames.iter_mut().find(|fr| fr.id == e.frame) else { return };
                with_frame_blocks(fr, |blocks| {
                    let edit = f(blocks, &e.sel);
                    new_sel = edit.selection;
                });
            });
        } else {
            let Some(fi) = self.slides().get(active).and_then(|s| s.frames.iter().position(|fr| fr.id == e.frame)) else {
                return;
            };
            let rev = self.revisions.get(active).copied().unwrap_or(0);
            let before = match self.last_slide_arc.as_ref() {
                Some((i, r, arc)) if *i == active && *r == rev => Arc::clone(arc),
                _ => Arc::new(self.slides()[active].clone()),
            };
            let sel = self.sel.clone();
            with_frame_blocks(&mut self.slides_mut_keeping_cache()[active].frames[fi], |blocks| {
                let edit = f(blocks, &e.sel);
                new_sel = edit.selection;
            });
            let has_comments = super::comments::has_any(&before);
            let has_timing = crate::timing::has(&before);
            if has_comments || has_timing {
                let slide = &mut self.slides_mut_keeping_cache()[active];
                if has_comments {
                    follow_text(&before, slide);
                    super::comments::follow_cells(&before, slide);
                }
                if has_timing {
                    crate::timing::follow(&before, slide);
                }
            }
            let cur = &self.slides()[active];
            let unchanged = cur.frames[fi] == before.frames[fi]
                && same_origins(std::slice::from_ref(&cur.frames[fi]), std::slice::from_ref(&before.frames[fi]))
                && cur.origin.id() == before.origin.id();
            if !unchanged {
                let is_footer = super::footers::kind_of(&cur.frames[fi]).is_some();
                let meta_changed = has_comments
                    || cur.origin.id() != before.origin.id()
                    || (is_footer && super::footers::shown(&before) != super::footers::shown(cur));
                let should_fit = super::autofit::can_fit(&cur.frames[fi]);
                let after = Arc::new(cur.clone());
                self.touch_frame(active, e.frame);
                let new_rev = self.revisions.get(active).copied().unwrap_or(0);
                self.last_slide_arc = Some((active, new_rev, Arc::clone(&after)));
                if meta_changed {
                    self.slides_meta_ver += 1;
                }
                if should_fit {
                    self.to_fit.push((active, vec![e.frame]));
                }
                let mut steps = vec![SStep::Slide { index: active, before, after }];
                if !self.placed.is_empty() {
                    let at = steps.iter().take_while(|s| matches!(s, SStep::Design { .. })).count();
                    steps.splice(at..at, std::mem::take(&mut self.placed));
                }
                let after_sel = self.sel.clone();
                self.shared_made(&steps);
                self.history.record(steps, sel, after_sel, kind);
                self.goal_x = None;
            }
        }
        if let Some(sel) = new_sel {
            if let Some(ed) = &mut self.sel.editing {
                ed.cell = sel.focus.path.cell().map(|(_, r, c)| (r, c));
                ed.sel = sel;
            }
        }
    }

    pub fn insert_text(&mut self, s: &str) {
        if self.sel.editing.is_none() {
            return;
        }
        let props = self.pending.take();
        let typing = s.chars().count() == 1;
        let s = s.to_string();
        self.edit_text(if typing { Some("typing") } else { None }, |blocks, sel| type_over(blocks, sel, &s, props.as_ref()));
    }

    /// Pastes text where the caret is. With no text being edited it goes at the end of the one shape that's selected,
    /// as in PowerPoint, or else in a new text box in the middle of the slide, as tall as the text.
    pub fn paste_text(&mut self, host: &mut dyn Measurer, s: &str) {
        self.paste_with(host, &mut |v, _| v.insert_text(s));
    }

    /// [`Self::paste_text`] with `put`, which puts it at the caret and hears whether the text box is a new one.
    pub(super) fn paste_with(&mut self, host: &mut dyn Measurer, put: &mut dyn FnMut(&mut Self, bool)) {
        if self.sel.editing.is_some() {
            return put(self, false);
        }
        // Not in an equation's box, which `begin_edit` doesn't open either.
        let is_math = |f: &Frame| f.description.as_deref().is_some_and(|d| d.starts_with(LATEX_MATH_PREFIX));
        let holds_text = |f: &&Frame| matches!(f.content, FrameContent::Shape { connector: false, .. }) && !is_math(f);
        let into = if let [id] = self.sel.frames[..] { self.frame(id).filter(holds_text).map(|f| f.id) } else { None };
        self.begin_group();
        let id = into.unwrap_or_else(|| {
            let fits = Element::new(ns::A, "bodyPr").with_attr("", "wrap", "square").with_child(Element::new(ns::A, "spAutoFit"));
            self.add_text_box(Origin::new(Element::new(ns::P, "txBody").with_child(fits).with_child(Element::new(ns::A, "lstStyle"))))
        });
        let end = self.frame(id).and_then(|f| pos::story_end(&frame_blocks(f))).unwrap_or(Pos::start());
        self.pending = None;
        self.sel.editing = Some(Editing { frame: id, cell: None, sel: Selection::caret(end) });
        put(self, into.is_none());
        if into.is_none() {
            self.fit_text(host);
            let height = px_emu(self.size().1).0;
            self.change_slide(self.sel.active, None, |s| {
                if let Some(x) = find_frame_mut(&mut s.frames, id).and_then(|f| f.shape.xfrm.as_mut()) {
                    x.y = Emu(((height - x.height.0) / 2).max(0));
                }
            });
        }
        self.end_edit();
        self.history.group_goes_to(self.sel.clone());
        self.end_group();
    }

    pub fn backspace(&mut self, word: bool) {
        self.delete_dir(false, word);
    }

    pub fn delete_forward(&mut self, word: bool) {
        self.delete_dir(true, word);
    }

    fn delete_dir(&mut self, forward: bool, word: bool) {
        let Some(e) = self.sel.editing.clone() else { return };
        let blocks = self.editing_blocks();
        let range = if e.sel.is_collapsed() {
            let at = e.sel.focus.clone();
            let Some(p) = pos::para(&blocks, &at.path) else { return };
            let flat = text::flat(p);
            let other = if forward && at.offset as usize >= flat.text.len() {
                pos::next_para(&blocks, &at.path).filter(|n| n.container() == at.path.container()).map(|n| Pos::new(n, 0))
            } else if !forward && at.offset == 0 {
                pos::prev_para(&blocks, &at.path).filter(|n| n.container() == at.path.container()).map(|n| {
                    let l = pos::para(&blocks, &n).map(text::len).unwrap_or(0);
                    Pos::new(n, l)
                })
            } else {
                let off = match (forward, word) {
                    (true, true) => para::word_move(&flat.text, at.offset, true),
                    (false, true) => para::word_move(&flat.text, at.offset, false),
                    (true, false) => para::next_boundary(&flat.text, at.offset),
                    (false, false) => para::backspace_boundary(&flat.text, at.offset),
                };
                Some(Pos::new(at.path.clone(), off))
            };
            let Some(other) = other else { return };
            Selection { anchor: at, focus: other }
        } else {
            e.sel.clone()
        };
        self.edit_text(if word { None } else { Some("deleting") }, |blocks, _| delete_text(blocks, &range));
    }

    pub fn enter(&mut self) {
        // In a table cell, Enter is a new paragraph in the cell, like anywhere else.
        self.history.seal();
        self.edit_text(None, |blocks, sel| {
            let sel = &typed_bullets(blocks, sel);
            let mut e = delete_text(blocks, sel);
            let at = e.selection.clone().map(|s| s.focus).unwrap_or_else(|| sel.focus.clone());
            // A slide paragraph's bullet is in its own `a:pPr`, which the model keeps in the
            // origin; the new paragraph takes it so the list carries on.
            let origin = pos::para(blocks, &at.path).and_then(|p| p.origin.get()).map(|o| {
                let mut o = o.clone();
                o.remove_children(ns::A, "endParaRPr");
                Origin::new(o)
            });
            let s = edit::split_para(blocks, &at, None);
            if let (Some(origin), Some(next)) = (origin, &s.selection) {
                if let Some(p) = pos::para_mut(blocks, &next.focus.path) {
                    p.origin = origin;
                }
            }
            e.splices.extend(s.splices);
            e.selection = s.selection;
            e
        });
    }

    pub fn line_break(&mut self) {
        let props = self.pending.take();
        self.edit_text(None, |blocks, sel| {
            let mut e = delete_text(blocks, sel);
            let at = e.selection.clone().map(|s| s.focus).unwrap_or_else(|| sel.focus.clone());
            if let Some(s) = edit::change_para(blocks, &at.path, |p| text::insert_text(p, at.offset, "\n", props.as_ref())) {
                e.splices.push(s);
            }
            e.selection = Some(Selection::caret(Pos::new(at.path, at.offset + 1)));
            e
        });
    }

    /// Tab: the next table cell, a list's next level, or a tab character.
    pub fn tab(&mut self, shift: bool) {
        let Some(e) = self.sel.editing.clone() else { return };
        if let Some((_, r, c)) = e.sel.focus.path.cell() {
            let blocks = self.editing_blocks();
            let Some(Block::Table(t)) = blocks.first() else { return };
            let mut slots = Vec::new();
            for (ri, row) in t.rows.iter().enumerate() {
                for (ci, cell) in row.cells.iter().enumerate() {
                    if !cell.covered {
                        slots.push((ri as u32, ci as u32));
                    }
                }
            }
            let i = slots.iter().position(|s| *s == (r, c)).unwrap_or(0);
            let next = if shift { i.checked_sub(1) } else { (i + 1 < slots.len()).then_some(i + 1) };
            if let Some(n) = next {
                let (nr, nc) = slots[n];
                if let Some(p) = pos::first_para_from(&blocks, &[0, nr, nc], 0) {
                    let len = pos::para(&blocks, &p).map(text::len).unwrap_or(0);
                    self.set_text_sel(Selection { anchor: Pos::new(p.clone(), 0), focus: Pos::new(p, len) });
                }
            }
            return;
        }
        if !self.tab_level(shift) && !shift {
            self.insert_text("\t");
        }
    }

    pub fn select_all_text(&mut self) {
        let blocks = self.editing_blocks();
        if let (Some(a), Some(b)) = (pos::story_start(&blocks), pos::story_end(&blocks)) {
            self.set_text_sel(Selection { anchor: a, focus: b });
        }
    }

    /// Moves the caret in the editing frame: `left`, `right`, `up`, `down`, `wordLeft`,
    /// `wordRight`, `lineStart`, `lineEnd`, `start`, `end`.
    pub fn move_caret(&mut self, host: &mut dyn Measurer, to: &str, extend: bool) {
        let Some(e) = self.sel.editing.clone() else { return };
        // The arrows go the way they point: down goes on along text that runs down the page.
        let vertical = self.shown().is_some_and(|s| {
            let frame = s.frames.iter().find(|f| f.id == e.frame);
            frame.is_some_and(|f| super::text::cascade(&self.doc, &self.art, s, f).body().vertical != 0)
        });
        // With its shape's own turn and flip, to the nearest quarter.
        let turn = if vertical { self.edit_flow(host, e.frame) } else { None };
        let turn = turn.map(|(_, _, _, b)| ((b.rot / 90.0).round() as i32 * 90).rem_euclid(360));
        let to = match (turn, to) {
            (Some(180), "up") => "down",
            (Some(180), "down") => "up",
            (Some(180), "left") => "right",
            (Some(180), "right") => "left",
            (Some(90), "up") | (Some(270), "down") => "left",
            (Some(90), "down") | (Some(270), "up") => "right",
            (Some(90), "left") | (Some(270), "right") => "down",
            (Some(90), "right") | (Some(270), "left") => "up",
            _ => to,
        };
        // In a right-to-left paragraph the text goes on to the left: the arrows swap.
        let rtl = matches!(to, "left" | "right" | "wordLeft" | "wordRight")
            && self
                .edit_flow(host, e.frame)
                .is_some_and(|(flow, _, _, _)| flow.flow.find(&e.sel.focus.path).is_some_and(|(pb, _, _)| pb.spec.rtl));
        let to = match (to, rtl) {
            ("left", true) => "right",
            ("right", true) => "left",
            ("wordLeft", true) => "wordRight",
            ("wordRight", true) => "wordLeft",
            (to, _) => to,
        };
        let blocks = self.editing_blocks();
        let focus = e.sel.focus.clone();
        let collapse = !extend && !e.sel.is_collapsed();
        let flat = pos::para(&blocks, &focus.path).map(text::flat).unwrap_or_default();
        let step = |forward: bool| -> Pos {
            if forward {
                if (focus.offset as usize) < flat.text.len() {
                    return Pos::new(focus.path.clone(), para::next_boundary(&flat.text, focus.offset));
                }
                pos::next_para(&blocks, &focus.path).map(|n| Pos::new(n, 0)).unwrap_or(focus.clone())
            } else {
                if focus.offset > 0 {
                    return Pos::new(focus.path.clone(), para::prev_boundary(&flat.text, focus.offset));
                }
                pos::prev_para(&blocks, &focus.path)
                    .map(|n| Pos::new(n.clone(), pos::para(&blocks, &n).map(text::len).unwrap_or(0)))
                    .unwrap_or(focus.clone())
            }
        };
        let target = match to {
            "left" if collapse => e.sel.start().clone(),
            "right" if collapse => e.sel.end().clone(),
            "left" => step(false),
            "right" => step(true),
            "wordLeft" => Pos::new(focus.path.clone(), para::word_move(&flat.text, focus.offset, false)),
            "wordRight" => Pos::new(focus.path.clone(), para::word_move(&flat.text, focus.offset, true)),
            "start" => pos::story_start(&blocks).unwrap_or(focus.clone()),
            "end" => pos::story_end(&blocks).unwrap_or(focus.clone()),
            "up" | "down" | "lineStart" | "lineEnd" => {
                let Some((TextFlow { flow, .. }, _, _, _)) = self.edit_flow(host, e.frame) else { return };
                let Some((pb, dx, _)) = flow.find(&focus.path) else { return };
                let pb = pb.clone();
                let mut ctx = Ctx { host, measure: &mut self.measure, styles: &mut self.styles };
                let (cx, li) = pb.layout.caret(&mut ctx, &pb.spec, focus.offset, false);
                match to {
                    "lineStart" => Pos::new(focus.path.clone(), pb.layout.lines[li].start),
                    "lineEnd" => {
                        let line = &pb.layout.lines[li];
                        let off = if line.ends == LineEnd::Wrap {
                            pb.layout.offset_at(&mut ctx, &pb.spec, li, f64::MAX)
                        } else {
                            line.end.saturating_sub(if line.ends == LineEnd::Para { 0 } else { 1 })
                        };
                        Pos::new(focus.path.clone(), off)
                    }
                    _ => {
                        let x = self.goal_x.unwrap_or(dx + cx);
                        let down = to == "down";
                        let next = if down { li + 1 } else { li.wrapping_sub(1) };
                        let t = if next < pb.layout.lines.len() {
                            Pos::new(focus.path.clone(), pb.layout.offset_at(&mut ctx, &pb.spec, next, x - dx))
                        } else {
                            let other = if down { pos::next_para(&blocks, &focus.path) } else { pos::prev_para(&blocks, &focus.path) };
                            match other.and_then(|o| flow.find(&o).map(|(b, odx, _)| (o, b.clone(), odx))) {
                                Some((o, ob, odx)) => {
                                    let line = if down { 0 } else { ob.layout.lines.len() - 1 };
                                    Pos::new(o, ob.layout.offset_at(&mut ctx, &ob.spec, line, x - odx))
                                }
                                None => {
                                    if down {
                                        pos::story_end(&blocks).unwrap_or(focus.clone())
                                    } else {
                                        pos::story_start(&blocks).unwrap_or(focus.clone())
                                    }
                                }
                            }
                        };
                        let anchor = if extend { e.sel.anchor.clone() } else { t.clone() };
                        let sel = self.in_whole_cells(Selection { anchor, focus: t });
                        if let Some(ed) = &mut self.sel.editing {
                            ed.sel = sel;
                        }
                        self.goal_x = Some(x);
                        self.history.seal();
                        return;
                    }
                }
            }
            _ => return,
        };
        let anchor = if extend { e.sel.anchor.clone() } else { target.clone() };
        self.set_text_sel(Selection { anchor, focus: target });
    }

    /// The selected text, plain.
    pub fn copy_text(&self) -> String {
        let Some(e) = &self.sel.editing else { return String::new() };
        let mut blocks = self.editing_blocks();
        // Of a table, only the cells that are selected, which no other one reaches into.
        if let (Some([a, b]), [Block::Table(t)]) = (pos::cells_between(&blocks, &e.sel.anchor.path, &e.sel.focus.path), &mut blocks[..]) {
            t.rows = t.rows.drain(..).take(b.1 + 1).skip(a.1).collect();
            t.columns = t.columns.drain(..).take(b.2 + 1).skip(a.2).collect();
            for row in &mut t.rows {
                row.cells = row.cells.drain(..).take(b.2 + 1).skip(a.2).collect();
            }
            return office_core::model::blocks_text(&blocks);
        }
        office_core::model::blocks_text(&edit::copy(&blocks, &e.sel))
    }

    /// Where the caret and selection show in the editing frame.
    pub fn text_overlay(&mut self, host: &mut dyn Measurer) -> Option<TextOverlay> {
        let e = self.sel.editing.clone()?;
        let blocks = self.editing_blocks();
        self.text_overlay_in(host, e.frame, &blocks, &e.sel)
    }

    /// The caret and selection `sel` in frame `id`'s text, `blocks`, on the current slide.
    fn text_overlay_in(&mut self, host: &mut dyn Measurer, id: u32, blocks: &[Block], sel: &Selection) -> Option<TextOverlay> {
        let (flow, ox, oy, b) = self.edit_flow(host, id)?;
        let mut ctx = Ctx { host, measure: &mut self.measure, styles: &mut self.styles };
        let mut out = TextOverlay { frame: id.to_string(), x: b.x, y: b.y, w: b.w, h: b.h, rot: b.rot, caret: None, rects: Vec::new() };
        let (from, to) = sel.ordered();
        if let Some([a, b]) = pos::cells_between(blocks, &from.path, &to.path) {
            let cells = (a.1..=b.1).flat_map(|r| (a.2..=b.2).map(move |c| (r, c)));
            let rects = cells.filter_map(|(r, c)| flow.flow.cell_rect(&Path(a.0.clone()), r as u32, c as u32));
            out.rects.extend(rects.map(|(x, y, w, h)| (r(ox + x), r(oy + y), r(w), r(h))));
        } else if !sel.is_collapsed() {
            for path in pos::paras_between(blocks, &from.path, &to.path) {
                let Some((pb, dx, dy)) = flow.flow.find(&path) else { continue };
                let len = pos::para(blocks, &path).map(text::len).unwrap_or(0);
                let a = if path == from.path { from.offset } else { 0 };
                let bb = if path == to.path { to.offset } else { len };
                for (x, y, w, h) in display::selection_rects(&mut ctx, pb, dx, dy, a, bb, path != to.path) {
                    let (sx, sy) = flow.shift(y);
                    out.rects.push((r(ox + x + sx), r(oy + y + sy), w, h));
                }
            }
        } else if let Some((pb, dx, dy)) = flow.flow.find(&sel.focus.path) {
            let (x, y, h) = display::caret_rect(&mut ctx, pb, dx, dy, sel.focus.offset, false);
            let (sx, sy) = flow.shift(y);
            out.caret = Some((r(ox + x + sx), r(oy + y + sy), h));
        }
        Some(out)
    }

    // ---- others' places, when shared ----

    /// A slide's id, the same on every copy: its part's name, or for a slide not saved yet,
    /// a name for this session.
    pub fn slide_id(&self, index: usize) -> Option<String> {
        let s = self.slide(index)?;
        Some(s.part.clone().unwrap_or_else(|| format!("new-{}", self.revisions.get(index).copied().unwrap_or(0))))
    }

    /// Where this copy is, for the others to draw: the slide, the frames picked, and the caret
    /// and selection in the text being edited (`[path, byte offset]` ends).
    pub fn collab_presence(&self) -> Value {
        let end = |p: &Pos| json!([p.path.0, p.offset]);
        let editing = self.sel.editing.as_ref().map(|e| json!({ "frame": e.frame, "a": end(&e.sel.anchor), "f": end(&e.sel.focus) }));
        json!({ "slide": self.slide_id(self.sel.active), "frames": self.sel.frames, "e": editing })
    }

    /// Where another copy (its `collab_presence`) is on the slide shown here: the boxes of the
    /// frames it picked and its caret and selection in text. Nothing when it's on another slide.
    /// A frame or paragraph this copy doesn't have yet is left out.
    pub fn remote_overlay(&mut self, host: &mut dyn Measurer, presence: &Value) -> RemoteOverlay {
        let mut out = RemoteOverlay::default();
        let active = self.sel.active;
        if presence["slide"].as_str().is_none() || presence["slide"].as_str() != self.slide_id(active).as_deref() {
            return out;
        }
        let ids: Vec<u32> = presence["frames"].as_array().into_iter().flatten().filter_map(|v| v.as_u64().map(|n| n as u32)).collect();
        out.boxes = self
            .drawer_boxes(host, active)
            .into_iter()
            .filter(|(id, _)| ids.contains(id))
            .map(|(id, b)| FrameBox { id: id.to_string(), x: b.x, y: b.y, w: b.w, h: b.h, rot: b.rot })
            .collect();
        let e = &presence["e"];
        let Some(frame) = e["frame"].as_u64().map(|n| n as u32) else { return out };
        let Some(blocks) = self.slide(active).and_then(|s| s.frames.iter().find(|f| f.id == frame && has_text(f))).map(frame_blocks) else {
            return out;
        };
        let end = |v: &Value| -> Option<Pos> {
            let path = Path(v.get(0)?.as_array()?.iter().map(|n| n.as_u64().map(|n| n as u32)).collect::<Option<_>>()?);
            let flat = text::flat(pos::para(&blocks, &path)?);
            let mut offset = (v.get(1)?.as_u64()? as u32).min(flat.text.len() as u32);
            while offset > 0 && !flat.text.is_char_boundary(offset as usize) {
                offset -= 1;
            }
            Some(Pos::new(path, offset))
        };
        // WordArt is bent here while someone else edits it: only its box shows them.
        if let (Some(anchor), Some(focus), false) = (end(&e["a"]), end(&e["f"]), self.is_bent(active, frame)) {
            out.text = self.text_overlay_in(host, frame, &blocks, &Selection { anchor, focus });
        }
        out
    }

    // ---- spelling ----

    /// The text of each frame on the current slide that holds text, paragraph by paragraph:
    /// (frame id, paragraph path, text). Spelling checks it.
    pub fn slide_text(&self) -> Vec<(u32, Path, String)> {
        // Frames in groups too, by their own ids. Hidden frames stay listed, as the slides agent
        // reads shapes' text here; `text_ranges` places nothing for them.
        fn collect(frames: &[Frame], out: &mut Vec<(u32, Path, String)>) {
            for f in frames {
                if let FrameContent::Group { frames } = &f.content {
                    collect(frames, out);
                    continue;
                }
                if !has_text(f) {
                    continue;
                }
                let blocks = frame_blocks(f);
                let mut at = pos::story_start(&blocks).map(|p| p.path);
                while let Some(path) = at {
                    if let Some(p) = pos::para(&blocks, &path) {
                        out.push((f.id, path.clone(), text::flat(p).text));
                    }
                    at = pos::next_para(&blocks, &path);
                }
            }
        }
        let mut out = Vec::new();
        if let Some(slide) = self.shown() {
            collect(&slide.frames, &mut out);
        }
        out
    }

    /// Where ranges of text in frames on the current slide are, for underlining misspelled
    /// words: per frame, its box and the rectangles under each range (one per line), tagged with
    /// the range's index in `ranges` and placed like `text_overlay`'s selection. A range stays
    /// within one paragraph. A frame in a group gets its box as the slide shows it, turned with
    /// the groups it sits in.
    pub fn text_ranges(&mut self, host: &mut dyn Measurer, ranges: &[(u32, Pos, Pos)]) -> Vec<RangeBoxes> {
        let mut ids: Vec<u32> = ranges.iter().map(|r| r.0).collect();
        ids.sort_unstable();
        ids.dedup();
        let mut out = Vec::new();
        for id in ids {
            if self.is_bent(self.sel.active, id) {
                continue;
            }
            let Some((flow, ox, oy, b)) = self.edit_flow(host, id) else { continue };
            let mut ctx = Ctx { host, measure: &mut self.measure, styles: &mut self.styles };
            let mut boxes = RangeBoxes { frame: id.to_string(), x: b.x, y: b.y, w: b.w, h: b.h, rot: b.rot, rects: Vec::new() };
            for (i, (_, from, to)) in ranges.iter().enumerate().filter(|(_, r)| r.0 == id) {
                if from.path != to.path {
                    continue;
                }
                let Some((pb, dx, dy)) = flow.flow.find(&from.path) else { continue };
                for (x, y, w, h) in display::selection_rects(&mut ctx, pb, dx, dy, from.offset, to.offset, false) {
                    let (sx, sy) = flow.shift(y);
                    boxes.rects.push((i, r(ox + x + sx), r(oy + y + sy), w, h));
                }
            }
            out.push(boxes);
        }
        out
    }

    /// Starts editing frame `id` with `sel` selected (a misspelled word, to replace it).
    pub fn select_text(&mut self, id: u32, sel: Selection) -> bool {
        let Some(slide) = self.shown() else { return false };
        if !slide.frames.iter().any(|f| f.id == id && has_text(f)) {
            return false;
        }
        let cell = sel.focus.path.cell().map(|(_, r, c)| (r, c));
        self.sel.frames = vec![id];
        self.sel.editing = Some(Editing { frame: id, cell, sel });
        self.pending = None;
        self.history.seal();
        true
    }

    /// Replaces the text from `from` to `to` in frame `id` on the current slide, a frame in a
    /// group too, as one undo step. The new text takes the formatting at `from`, as typing over
    /// a selection does. False when the range isn't in the frame's text.
    pub fn replace_text(&mut self, id: u32, from: Pos, to: Pos, s: &str) -> bool {
        let active = self.sel.active;
        let fits = |blocks: &[Block], at: &Pos| pos::para(blocks, &at.path).is_some_and(|p| at.offset as usize <= text::flat(p).text.len());
        let ok = self.slide(active).and_then(|sl| find_frame(&sl.frames, id)).is_some_and(|f| {
            let blocks = frame_blocks(f);
            has_text(f) && fits(&blocks, &from) && fits(&blocks, &to)
        });
        if !ok {
            return false;
        }
        let sel = Selection { anchor: from, focus: to };
        let mut caret = None;
        self.history.seal();
        self.change_slide(active, None, |sl| {
            if let Some(f) = find_frame_mut(&mut sl.frames, id) {
                with_frame_blocks(f, |blocks| caret = type_over(blocks, &sel, s, None).selection);
            }
        });
        self.history.seal();
        // Text typed in the frame being edited carries on after the new text.
        if let (Some(e), Some(c)) = (self.sel.editing.as_mut().filter(|e| e.frame == id), caret) {
            e.cell = c.focus.path.cell().map(|(_, r, c)| (r, c));
            e.sel = c;
            self.pending = None;
        }
        true
    }

    // ---- find and replace ----

    /// What holds `query` (any case), slide by slide: each frame, then the speaker notes, which have no frame.
    #[inline(never)]
    pub fn find(&self, query: &str) -> Vec<(usize, Option<u32>)> {
        let q = text::Needle::new(query.trim());
        let holds = |p: &Paragraph| q.is_in(&text::flat(p).text);
        let mut out = Vec::new();
        for (i, s) in self.slides().iter().enumerate() {
            out.extend(s.frames.iter().filter(|f| f.paragraphs().into_iter().any(holds)).map(|f| (i, Some(f.id))));
            if crate::notes_of(&self.doc, i).iter().any(holds) {
                out.push((i, None));
            }
        }
        out
    }

    /// Replaces `query` (any case) with `by` in the frames and notes given, one undo step.
    /// Returns how many of them it changed.
    #[inline(never)]
    pub fn replace(&mut self, matches: &[(usize, Option<u32>)], query: &str, by: &str) -> usize {
        let q = query.trim();
        if q.is_empty() {
            return 0;
        }
        // Keep repeated ids in order. A replacement can itself contain the query.
        let mut by_slide = BTreeMap::<usize, Vec<Option<u32>>>::new();
        for &(slide, id) in matches {
            by_slide.entry(slide).or_default().push(id);
        }
        let mut changed = 0;
        self.begin_group();
        for (slide, found) in by_slide {
            if found.contains(&None) {
                let mut notes = crate::notes_of(&self.doc, slide).to_vec();
                let did = notes.iter_mut().fold(false, |did, p| replace_in(p, q, by) | did);
                if did && notes != crate::notes_of(&self.doc, slide) {
                    self.put_notes(slide, notes, None);
                }
                changed += usize::from(did);
            }
            self.change_slide(slide, None, |s| {
                for id in found.into_iter().flatten() {
                    let Some(f) = find_frame_mut(&mut s.frames, id) else { continue };
                    let mut did = false;
                    for_each_paragraph(f, &mut |p| did |= replace_in(p, q, by));
                    changed += usize::from(did);
                }
            });
        }
        self.end_group();
        changed
    }

    /// The frame with `id` on the active slide.
    pub fn frame(&self, id: u32) -> Option<&Frame> {
        find_frame(&self.shown()?.frames, id)
    }
}

/// A box as an `a:xfrm`.
pub(super) fn xfrm_of(b: &Boxed) -> Xfrm {
    Xfrm {
        x: px_emu(b.x),
        y: px_emu(b.y),
        width: px_emu(b.w),
        height: px_emu(b.h),
        rotation: Angle::from_degrees(b.rot),
        flip_h: b.flip_h,
        flip_v: b.flip_v,
        child: None,
    }
}

struct IdAlloc {
    used: BTreeSet<u32>,
    next: u32,
    /// The ids copies had, and have now.
    given: Vec<(u32, u32)>,
}

impl IdAlloc {
    fn from_frames(frames: &[Frame], seed: Option<u32>) -> Self {
        fn collect(frames: &[Frame], used: &mut BTreeSet<u32>) {
            for f in frames {
                used.insert(f.id);
                if let FrameContent::Group { frames } = &f.content {
                    collect(frames, used);
                }
            }
        }
        let mut used = BTreeSet::new();
        collect(frames, &mut used);
        let next = new_frame_id(frames, seed);
        Self { used, next, given: Vec::new() }
    }

    fn alloc(&mut self) -> u32 {
        let mut candidate = self.next;
        while candidate == 0 || !self.used.insert(candidate) {
            candidate = candidate.checked_add(1).unwrap_or(2);
        }
        self.next = candidate.checked_add(1).unwrap_or(2);
        candidate
    }
}

/// Gives a frame (and a group's frames) new ids that don't collide with existing ones.
fn renumber(f: &mut Frame, ids: &mut IdAlloc) {
    let id = ids.alloc();
    ids.given.push((f.id, id));
    f.id = id;
    f.origin = strip_ids(&f.origin);
    if let FrameContent::Group { frames } = &mut f.content {
        for c in frames {
            renumber(c, ids);
        }
    }
}

fn strip_rel_attrs(el: &mut Element) {
    el.attrs.retain(|a| a.is_ns_decl() || !a.ns.as_deref().is_some_and(|n| ns::same(n, ns::R)));
    el.elements_mut().for_each(strip_rel_attrs);
}

/// Removes `r:*` relationship attributes from raw XML inside a copied frame (except chart parts
/// already validated by `visit_clipboard_charts`).
pub(super) fn strip_raw_rel_attrs(f: &mut Frame) {
    for_each_raw(f, &mut strip_rel_attrs);
}

/// Everything in a frame that's kept as markup, besides the origins ([`for_each_origin`]).
pub(super) fn for_each_raw(f: &mut Frame, cb: &mut dyn FnMut(&mut Element)) {
    fn para(p: &mut Paragraph, cb: &mut dyn FnMut(&mut Element)) {
        for i in &mut p.content {
            if let Inline::Raw { xml } = i {
                cb(xml);
            }
        }
    }
    fn table(t: &mut Table, cb: &mut dyn FnMut(&mut Element)) {
        for row in &mut t.rows {
            for cell in &mut row.cells {
                for b in &mut cell.blocks {
                    match b {
                        Block::Paragraph(p) => para(p, cb),
                        Block::Table(t) => table(t, cb),
                        Block::Raw { xml, .. } => cb(xml),
                    }
                }
            }
        }
    }
    match &mut f.content {
        FrameContent::Shape { text: Some(body), .. } => body.paragraphs.iter_mut().for_each(|p| para(p, cb)),
        FrameContent::Table { table: t } => table(t, cb),
        FrameContent::Group { frames } => frames.iter_mut().for_each(|f| for_each_raw(f, cb)),
        FrameContent::Raw { xml, .. } => cb(xml),
        FrameContent::Shape { text: None, .. } | FrameContent::Picture { .. } => {}
    }
}

fn chart_type(xml: &Element) -> Option<&'static str> {
    Some(if pptx::chart_element(xml)?.in_ns(ns::CX) { "application/vnd.ms-office.chartex+xml" } else { CHART_TYPE })
}

fn visit_clipboard_charts(frames: &mut [Frame], visit: &mut impl FnMut(&mut Element, &mut Option<String>) -> Option<()>) -> Option<()> {
    for frame in frames {
        match &mut frame.content {
            FrameContent::Group { frames } => visit_clipboard_charts(frames, visit)?,
            FrameContent::Raw { xml, chart_part, .. } if pptx::chart_element(xml).is_some() => visit(xml, chart_part)?,
            FrameContent::Raw { xml, .. } if xml.descendant(ns::C, "chart").is_some() || xml.descendant(ns::CX, "chart").is_some() => {
                return None
            }
            _ => {}
        }
    }
    Some(())
}

/// Keeps the typing style on the paragraph mark when a deletion leaves no text runs. Between cells of a table, it empties
/// each of them.
pub(super) fn delete_text(blocks: &mut Vec<Block>, sel: &Selection) -> Edit {
    if let Some([a, _]) = pos::cells_between(blocks, &sel.anchor.path, &sel.focus.path) {
        let mut paths = pos::paras_between(blocks, &sel.start().path, &sel.ordered().1.path);
        // From the last one, so that those before it stay where they are.
        while let Some(last) = paths.pop() {
            let mut first = last.clone();
            while let Some(path) = paths.pop_if(|p| p.cell() == last.cell()) {
                first = path;
            }
            let end = pos::para(blocks, &last).map_or(0, text::len);
            delete_text(blocks, &Selection { anchor: Pos::new(first, 0), focus: Pos::new(last, end) });
        }
        let first = [&a.0[..], &[a.1 as u32, a.2 as u32, 0]].concat();
        return Edit { splices: Vec::new(), selection: Some(Selection::caret(Pos::new(Path(first), 0))) };
    }
    let start = sel.start();
    let style = if !sel.is_collapsed() && start.offset == 0 {
        pos::para(blocks, &start.path).and_then(|p| {
            let mut style = p.runs().next()?.props.clone();
            if let Some(mark) = &p.mark {
                style.overlay(mark);
            }
            (!style.is_empty()).then_some(style)
        })
    } else {
        None
    };
    let mut e = edit::delete(blocks, sel);
    if let (Some(style), Some(caret)) = (style, &e.selection) {
        let path = &caret.focus.path;
        if pos::para(blocks, path).is_some_and(|p| p.content.is_empty() && p.mark.as_deref() != Some(&style)) {
            if let Some(splice) = edit::change_para(blocks, path, |p| p.mark = Some(Box::new(style))) {
                edit::push(&mut e.splices, splice);
            }
        }
    }
    e
}

/// Types `s` over `sel`: the selection goes first, then `s` goes in with the formatting there.
fn type_over(blocks: &mut Vec<Block>, sel: &Selection, s: &str, props: Option<&RunProps>) -> Edit {
    if sel.is_collapsed() {
        return edit::insert_text(blocks, sel, s, props);
    }
    let mut e = delete_text(blocks, sel);
    if let Some(at) = e.selection.as_ref() {
        let inserted = edit::insert_text(blocks, at, s, props);
        for splice in inserted.splices {
            edit::push(&mut e.splices, splice);
        }
        e.selection = inserted.selection;
    }
    e
}

/// A frame's markup with its non-visual id removed, so the writer gives the copy its own.
fn strip_ids(o: &Origin) -> Origin {
    match o.get() {
        Some(el) => {
            let mut el = el.clone();
            if let Some(nv) = el.elements_mut().find(|e| e.local.starts_with("nv")) {
                if let Some(c) = nv.child_mut(ns::P, "cNvPr") {
                    c.remove_attr("", "id");
                }
            }
            Origin::new(el)
        }
        None => Origin::default(),
    }
}

/// Every origin in a frame and what it holds, in a fixed order: the frame's, then its text's,
/// table's or children's.
pub(super) fn for_each_origin(f: &mut Frame, cb: &mut dyn FnMut(&mut Origin)) {
    fn paragraph(p: &mut Paragraph, cb: &mut dyn FnMut(&mut Origin)) {
        cb(&mut p.origin);
        for i in &mut p.content {
            match i {
                office_core::model::Inline::Text(r) => cb(&mut r.origin),
                office_core::model::Inline::Break { origin, .. } => cb(origin),
                office_core::model::Inline::Image(image) => cb(&mut image.origin),
                office_core::model::Inline::Raw { .. } => {}
            }
        }
    }
    fn table(t: &mut Table, cb: &mut dyn FnMut(&mut Origin)) {
        cb(&mut t.origin);
        for row in &mut t.rows {
            cb(&mut row.origin);
            for cell in &mut row.cells {
                cb(&mut cell.origin);
                for b in &mut cell.blocks {
                    match b {
                        Block::Paragraph(p) => paragraph(p, cb),
                        Block::Table(t) => table(t, cb),
                        Block::Raw { .. } => {}
                    }
                }
            }
        }
    }
    cb(&mut f.origin);
    match &mut f.content {
        FrameContent::Shape { text: Some(body), .. } => {
            cb(&mut body.origin);
            body.paragraphs.iter_mut().for_each(|p| paragraph(p, cb));
        }
        FrameContent::Picture { image } => cb(&mut image.origin),
        FrameContent::Table { table: t } => table(t, cb),
        FrameContent::Group { frames } => frames.iter_mut().for_each(|c| for_each_origin(c, cb)),
        FrameContent::Shape { text: None, .. } | FrameContent::Raw { .. } => {}
    }
}

/// Puts a clipboard's markup back on its frames, if it is all there and readable.
fn restore_origins(frames: &mut [Frame], origins: Vec<Option<String>>) {
    let mut count = 0;
    frames.iter_mut().for_each(|f| for_each_origin(f, &mut |_| count += 1));
    if origins.len() != count {
        return;
    }
    let Ok(parsed) = origins
        .into_iter()
        .map(|o| {
            o.map(|xml| {
                office_core::xml::parse_element(&xml).map(|mut el| {
                    drop_ns_decls(&mut el);
                    Origin::new(el)
                })
            })
            .transpose()
        })
        .collect::<Result<Vec<_>, _>>()
    else {
        return;
    };
    let mut parsed = parsed.into_iter();
    for f in frames {
        for_each_origin(f, &mut |o| *o = parsed.next().flatten().unwrap_or_default());
    }
}

/// Removes the namespace declarations a standalone origin carries, which the slide it is
/// pasted into already has; the writer adds back any it lacks.
pub(super) fn drop_ns_decls(el: &mut Element) {
    el.attrs.retain(|a| !a.is_ns_decl());
    el.elements_mut().for_each(drop_ns_decls);
}

/// Gives each picture a frame is filled with the id `name` gives for the one it has, or none.
pub(super) fn name_fill_pictures(f: &mut Frame, name: &mut dyn FnMut(&str) -> Option<String>) {
    let line = f.shape.line.as_mut().and_then(|l| l.fill.as_mut());
    for fill in [f.shape.fill.as_mut(), line].into_iter().flatten() {
        if let Fill::Other { xml } = fill {
            name_pictures(xml, name);
        }
    }
    if let FrameContent::Group { frames } = &mut f.content {
        frames.iter_mut().for_each(|f| name_fill_pictures(f, name));
    }
}

/// [`name_fill_pictures`], and the ones in its markup.
fn name_frame_pictures(f: &mut Frame, name: &mut dyn FnMut(&str) -> Option<String>) {
    name_fill_pictures(f, name);
    for_each_origin(f, &mut |o| {
        if let Some(el) = o.get().filter(|el| names_parts(el)) {
            let mut el = el.clone();
            name_pictures(&mut el, name);
            drop_layers(&mut el);
            *o = Origin::new(el);
        }
    });
}

/// Takes away what else a picture's extensions name: the one an artistic effect was made from, which
/// only making another needs.
fn drop_layers(el: &mut Element) {
    let picture = el.is(ns::A, "blip");
    if let Some(list) = el.child_mut(ns::A, "extLst").filter(|_| picture) {
        list.children.retain(|n| !matches!(n, office_core::xml::Node::Element(e) if names_parts_besides_media(e)));
    }
    el.elements_mut().for_each(drop_layers);
}

/// Whether markup names other parts, not counting pictures that it names by their media, slides it names by their
/// parts, and the empty id of a click that goes elsewhere in the show.
pub(super) fn names_parts_besides_media(el: &Element) -> bool {
    let named = |a: &office_core::xml::Attr| {
        a.ns.as_deref().is_some_and(|n| ns::same(n, ns::R))
            && !a.is_ns_decl()
            && !a.value.is_empty()
            && from_media_ref(&a.value).or_else(|| from_slide_ref(&a.value)).is_none()
    };
    el.attrs.iter().any(named) || el.elements().any(names_parts_besides_media)
}

/// Every picture in a frame, including pictures inside nested groups.
/// The media a frame names, as pictures and in its markup.
pub(super) fn named_media(f: &Frame, found: &mut Vec<String>) {
    let mut f = f.clone();
    for_each_picture(&mut f, &mut |image| found.push(image.media.clone()));
    name_frame_pictures(&mut f, &mut |id| {
        found.extend(from_media_ref(id).map(str::to_string));
        None
    });
}

pub(super) fn for_each_picture(f: &mut Frame, cb: &mut dyn FnMut(&mut Image)) {
    match &mut f.content {
        FrameContent::Picture { image } => cb(image),
        FrameContent::Group { frames } => frames.iter_mut().for_each(|f| for_each_picture(f, cb)),
        _ => {}
    }
}

/// Every paragraph in a frame: a shape's text, a table's cells, a group's frames.
pub(super) fn for_each_paragraph(f: &mut Frame, cb: &mut dyn FnMut(&mut Paragraph)) {
    match &mut f.content {
        FrameContent::Shape { text: Some(body), .. } => body.paragraphs.iter_mut().for_each(cb),
        FrameContent::Table { table } => {
            for cell in table.rows.iter_mut().flat_map(|r| r.cells.iter_mut()) {
                for b in &mut cell.blocks {
                    if let Block::Paragraph(p) = b {
                        cb(p);
                    }
                }
            }
        }
        FrameContent::Group { frames } => frames.iter_mut().for_each(|c| for_each_paragraph(c, cb)),
        _ => {}
    }
}

/// Frame `id` among `frames` or in a group among them, skipping frames the slide doesn't show:
/// the frame and the map that places it on the slide. `groups` gets the boxes of the groups it
/// sits in, outermost first.
fn locate<'a>(d: &Drawer, slide: &Slide, frames: &'a [Frame], id: u32, map: Map, groups: &mut Vec<Boxed>) -> Option<(&'a Frame, Map)> {
    for f in frames.iter().filter(|f| !f.hidden) {
        if f.id == id {
            return Some((f, map));
        }
        if let FrameContent::Group { frames: kids } = &f.content {
            groups.push(d.boxed(slide, f, map));
            let child = map.child(&f.shape.xfrm.clone().unwrap_or_default());
            if let Some(found) = locate(d, slide, kids, id, child, groups) {
                return Some(found);
            }
            groups.pop();
        }
    }
    None
}

/// A box in groups as the slide shows it. A group turns its children about its own centre, so
/// each group, innermost first, moves the box's centre and adds its rotation. A flipped group
/// mirrors the centre, reverses the rotation and flips the box.
pub(super) fn in_groups(mut b: Boxed, groups: &[Boxed]) -> Boxed {
    for g in groups.iter().rev() {
        let (gx, gy) = (g.x + g.w / 2.0, g.y + g.h / 2.0);
        let (mut dx, mut dy) = (b.x + b.w / 2.0 - gx, b.y + b.h / 2.0 - gy);
        if g.flip_h {
            dx = -dx;
        }
        if g.flip_v {
            dy = -dy;
        }
        if g.flip_h != g.flip_v {
            b.rot = -b.rot;
        }
        b.flip_h ^= g.flip_h;
        b.flip_v ^= g.flip_v;
        let a = g.rot.to_radians();
        b.x = gx + dx * a.cos() - dy * a.sin() - b.w / 2.0;
        b.y = gy + dx * a.sin() + dy * a.cos() - b.h / 2.0;
        b.rot += g.rot;
    }
    b
}

/// A frame not yet in the deck, which takes its id when it's inserted.
pub(super) fn new_frame(
    name: String,
    description: Option<String>,
    shape: office_core::drawing::ShapeProps,
    content: FrameContent,
) -> Frame {
    Frame {
        id: 0,
        name,
        description,
        decorative: false,
        hidden: false,
        shape,
        placeholder: None,
        link: None,
        content,
        origin: Origin::default(),
    }
}

/// A picture of the media `media`, sized and placed by `xf`.
pub(super) fn picture_content(media: String, xf: &Xfrm) -> FrameContent {
    FrameContent::Picture {
        image: Image {
            media,
            width: xf.width,
            height: xf.height,
            name: String::new(),
            description: None,
            decorative: false,
            origin: Origin::default(),
        },
    }
}

/// A frame's text as engine blocks: a shape's paragraphs (paths `[i]`), or the table itself
/// (cells' paragraphs at `[0, row, col, i]`).
/// A frame whose text can be edited: a shape with text, or a table.
/// An empty text body in the middle of its shape, as PowerPoint starts a shape's.
pub(super) fn centered_text() -> TextBody {
    let mut p = Paragraph::default();
    p.props.align = Some(office_core::model::Align::Center);
    let pr = Element::new(ns::A, "bodyPr").with_attr("", "rtlCol", "0").with_attr("", "anchor", "ctr");
    TextBody { paragraphs: vec![p], origin: Origin::new(Element::new(ns::P, "txBody").with_child(pr)) }
}

/// The markup of a new shape: PowerPoint's own style for one, with its text in the theme color `ink`.
pub(super) fn shape_style(ink: &str) -> Element {
    let scheme = |name: &str| Element::new(ns::A, "schemeClr").with_attr("", "val", name);
    let reference = |local: &str, idx: &str, color: &str| Element::new(ns::A, local).with_attr("", "idx", idx).with_child(scheme(color));
    let nv = Element::new(ns::P, "nvSpPr")
        .with_child(Element::new(ns::P, "cNvPr"))
        .with_child(Element::new(ns::P, "cNvSpPr"))
        .with_child(Element::new(ns::P, "nvPr"));
    let style = Element::new(ns::P, "style")
        .with_child(reference("lnRef", "2", "accent1"))
        .with_child(reference("fillRef", "1", "accent1"))
        .with_child(reference("effectRef", "0", "accent1"))
        .with_child(reference("fontRef", "minor", ink));
    Element::new(ns::P, "sp").with_child(nv).with_child(Element::new(ns::P, "spPr")).with_child(style)
}

/// Gives a shape's text the theme color `ink`, when its style has it in the theme's plain light or
/// dark one. A color picked for the text itself isn't in the style, and stays.
pub(super) fn set_style_ink(f: &mut Frame, ink: &str) {
    const PLAIN: [&str; 4] = ["lt1", "dk1", "bg1", "tx1"];
    let plain = |o: &Element| {
        let c = o.path(ns::P, &["style"]).and_then(|s| s.child(ns::A, "fontRef")).and_then(|r| r.child(ns::A, "schemeClr"));
        c.is_some_and(|c| c.elements().next().is_none() && c.attr("val").is_some_and(|v| v != ink && PLAIN.contains(&v)))
    };
    let Some(mut origin) = f.origin.get().filter(|o| plain(o)).cloned() else { return };
    let color = origin.child_mut(ns::P, "style").and_then(|s| s.child_mut(ns::A, "fontRef")).and_then(|r| r.child_mut(ns::A, "schemeClr"));
    if let Some(c) = color {
        c.set_attr("", "val", ink);
    }
    f.origin = Origin::new(origin);
}

fn has_text(f: &Frame) -> bool {
    matches!(&f.content, FrameContent::Shape { text: Some(_), .. } | FrameContent::Table { .. })
}

pub(super) fn frame_blocks(f: &Frame) -> Vec<Block> {
    match &f.content {
        FrameContent::Shape { text: Some(body), .. } => body.paragraphs.iter().cloned().map(Block::Paragraph).collect(),
        FrameContent::Shape { text: None, .. } => vec![Block::Paragraph(Paragraph::default())],
        FrameContent::Table { table } => vec![Block::Table(table.clone())],
        _ => Vec::new(),
    }
}

/// Runs `f` on a frame's text as engine blocks and puts the result back.
pub(super) fn with_frame_blocks(f: &mut Frame, edit: impl FnOnce(&mut Vec<Block>)) {
    match &mut f.content {
        FrameContent::Shape { text, .. } => {
            let body = text.get_or_insert_with(|| TextBody { paragraphs: vec![Paragraph::default()], origin: Origin::default() });
            let mut blocks = text_blocks(body);
            edit(&mut blocks);
            from_blocks(body, blocks);
        }
        FrameContent::Table { table } => {
            let mut blocks = vec![Block::Table(std::mem::take(table))];
            edit(&mut blocks);
            if let Some(Block::Table(t)) = blocks.into_iter().next() {
                *table = t;
            }
        }
        _ => {}
    }
}

/// A bullet typed as text at the start of a paragraph, as earlier starter slides made them.
const TYPED_BULLET: &str = "• ";

/// Whether a paragraph has its own bullet or number (not one it inherits).
fn has_own_bullet(p: &Paragraph) -> bool {
    p.origin
        .get()
        .and_then(|o| o.child(ns::A, "pPr"))
        .is_some_and(|pr| ["buChar", "buAutoNum", "buBlip"].iter().any(|k| pr.child(ns::A, k).is_some()))
}

/// When Enter is pressed in a paragraph whose bullet is typed text, that frame's typed bullets
/// become real ones, so the list carries on and wraps like a list. Returns the selection moved
/// with the text.
fn typed_bullets(blocks: &mut [Block], sel: &Selection) -> Selection {
    let typed = |p: &Paragraph| !has_own_bullet(p) && text::flat(p).text.starts_with(TYPED_BULLET);
    let top = |path: &Path| path.container().is_empty();
    // The paragraph Enter splits is the one where the selection starts.
    let at = sel.start();
    if !top(&at.path) || !pos::para(blocks, &at.path).is_some_and(typed) {
        return sel.clone();
    }
    let n = TYPED_BULLET.len() as u32;
    let mut sel = sel.clone();
    for (i, b) in blocks.iter_mut().enumerate() {
        let Block::Paragraph(p) = b else { continue };
        if !typed(p) {
            continue;
        }
        text::delete(p, 0, n);
        set_bullet(p, Some(false));
        for at in [&mut sel.anchor, &mut sel.focus] {
            if top(&at.path) && at.path.block() == i as u32 {
                at.offset = at.offset.saturating_sub(n);
            }
        }
    }
    sel
}

/// How far text is from its bullet.
pub(super) const HANGING: i64 = 342_900;

/// Sets a paragraph's bullet: a character, a number, or none.
pub(super) fn set_bullet(p: &mut Paragraph, numbered: Option<bool>) {
    let mut origin = p.origin.get().cloned().unwrap_or_else(|| Element::new(ns::A, "p"));
    let has_ppr = origin.child(ns::A, "pPr").is_some();
    if !has_ppr {
        origin.children.insert(0, office_core::xml::Node::Element(Element::new(ns::A, "pPr")));
    }
    let ppr = origin.child_mut(ns::A, "pPr").expect("pPr was just made");
    for k in ["buNone", "buChar", "buAutoNum", "buFont", "buBlip"] {
        ppr.remove_children(ns::A, k);
    }
    match numbered {
        Some(n) => {
            ppr.set_attr("", "marL", HANGING.to_string());
            ppr.set_attr("", "indent", (-HANGING).to_string());
            if n {
                ppr.place(Element::new(ns::A, "buFont").with_attr("", "typeface", "+mj-lt"), PPR);
                ppr.place(Element::new(ns::A, "buAutoNum").with_attr("", "type", "arabicPeriod"), PPR);
            } else {
                ppr.place(Element::new(ns::A, "buFont").with_attr("", "typeface", "Arial"), PPR);
                ppr.place(Element::new(ns::A, "buChar").with_attr("", "char", "•"), PPR);
            }
            p.props.indent_start = Some(Emu(HANGING));
            p.props.indent_first_line = Some(Emu(-HANGING));
        }
        None => {
            ppr.place(Element::new(ns::A, "buNone"), PPR);
            p.props.indent_start = Some(Emu(0));
            p.props.indent_first_line = Some(Emu(0));
        }
    }
    p.origin = Origin::new(origin);
}

/// Replaces `query` (any case) with `by` in a paragraph. A match that goes over several runs takes the look of its
/// first letter, as in PowerPoint.
fn replace_in(p: &mut Paragraph, query: &str, by: &str) -> bool {
    let mut found = text::find_ci(&text::flat(p).text, query);
    let mut end = 0;
    found.retain(|m| {
        let apart = m.0 >= end;
        if apart {
            end = m.1;
        }
        apart
    });
    // From the last one, so that those before it stay where they are.
    for &(from, to) in found.iter().rev() {
        let mut new = Some(by);
        let mut at = 0;
        p.content.retain_mut(|inline| {
            let start = at;
            at += text::inline_len(inline) as usize;
            let Inline::Text(r) = inline else { return true };
            if to <= start || at <= from {
                return true;
            }
            let first = new.take();
            r.text.replace_range(from.max(start) - start..to.min(at) - start, first.unwrap_or_default());
            first.is_some() || !r.text.is_empty()
        });
    }
    !found.is_empty()
}

/// Text in an editing table's cells, as it's drawn (see `draw::CellText`).
struct TableText<'a> {
    paint: &'a super::text::Paint<'a>,
    style: &'a super::table_style::TableStyle,
    table: &'a Table,
    equations: super::math::Equations,
}

impl flow::Resolver for TableText<'_> {
    fn para(&mut self, ctx: &mut Ctx, path: &Path, p: &Paragraph, width: f64) -> (std::sync::Arc<para::ParaSpec>, flow::Keep) {
        let (row, col) = path.cell().map(|(_, r, c)| (r as usize, c as usize)).unwrap_or((0, 0));
        let part = super::table_style::text_for(self.table, self.style, row, col);
        let mut base = RunProps { size: Some(FontSize::from_points(18.0)), ..Default::default() };
        if let Some(b) = part.bold {
            base.bold = Some(b);
        }
        let runs: Vec<RunProps> = p
            .runs()
            .map(|r| {
                let mut x = base.clone();
                x.overlay(&r.props);
                x
            })
            .collect();
        (
            std::sync::Arc::new(super::text::cell_spec(
                ctx,
                self.paint,
                p,
                &runs,
                part.color.as_ref(),
                None,
                (path, width),
                &mut self.equations,
                super::table_style::above(self.table, path),
            )),
            flow::Keep::default(),
        )
    }

    fn table(&mut self, _: &Path, t: &Table, width: f64) -> flow::TableLook {
        super::table_style::look(self.paint, t, self.style, width, "", &mut Default::default())
    }

    fn ephemeral_specs(&self) -> bool {
        true
    }
}

/// Whether fields represented in `SlideInfo` (other than `revision`) may differ between two
/// versions of a slide.
pub(crate) fn slide_meta_changed(a: &Slide, b: &Slide) -> bool {
    a.part != b.part
        || a.hidden != b.hidden
        || a.layout != b.layout
        || a.section != b.section
        || a.origin.id() != b.origin.id()
        || super::comments::has_any(b) && a.frames != b.frames
        || (a.origin.get().and_then(|o| o.child(ns::P, "timing")).is_some() && a.frames.len() != b.frames.len())
        || super::footers::shown(a) != super::footers::shown(b)
}

/// Fill and line controls affect shapes inside selected groups as well.
pub(super) fn for_each_shape(frame: &mut Frame, cb: &mut dyn FnMut(&mut Frame)) {
    match &mut frame.content {
        FrameContent::Group { frames } => {
            for frame in frames {
                for_each_shape(frame, cb);
            }
        }
        FrameContent::Shape { .. } => cb(frame),
        _ => {}
    }
}

/// Whether what's in a frame changed, its markup too.
pub(super) fn content_changed(was: &Frame, now: &Frame) -> bool {
    was.content != now.content || !same_origins(std::slice::from_ref(was), std::slice::from_ref(now))
}

/// Whether the frames (and everything inside them) still have the origins they had.
pub(super) fn same_origins(a: &[Frame], b: &[Frame]) -> bool {
    fn same_inline(x: &Inline, y: &Inline) -> bool {
        match (x, y) {
            (Inline::Text(a), Inline::Text(b)) => a.origin.id() == b.origin.id(),
            (Inline::Break { origin: a, .. }, Inline::Break { origin: b, .. }) => a.id() == b.id(),
            (Inline::Image(a), Inline::Image(b)) => a.origin.id() == b.origin.id(),
            (Inline::Raw { .. }, Inline::Raw { .. }) => true,
            _ => false,
        }
    }
    fn same_para(a: &Paragraph, b: &Paragraph) -> bool {
        a.origin.id() == b.origin.id()
            && a.content.len() == b.content.len()
            && a.content.iter().zip(&b.content).all(|(x, y)| same_inline(x, y))
    }
    fn same_block(x: &Block, y: &Block) -> bool {
        match (x, y) {
            (Block::Paragraph(a), Block::Paragraph(b)) => same_para(a, b),
            (Block::Table(a), Block::Table(b)) => same_table(a, b),
            (Block::Raw { .. }, Block::Raw { .. }) => true,
            _ => false,
        }
    }
    fn same_table(a: &Table, b: &Table) -> bool {
        a.origin.id() == b.origin.id()
            && a.rows.len() == b.rows.len()
            && a.rows.iter().zip(&b.rows).all(|(ra, rb)| {
                ra.origin.id() == rb.origin.id()
                    && ra.cells.len() == rb.cells.len()
                    && ra.cells.iter().zip(&rb.cells).all(|(ca, cb)| {
                        ca.origin.id() == cb.origin.id()
                            && ca.blocks.len() == cb.blocks.len()
                            && ca.blocks.iter().zip(&cb.blocks).all(|(ba, bb)| same_block(ba, bb))
                    })
            })
    }
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.origin.id() == y.origin.id()
                && match (&x.content, &y.content) {
                    (FrameContent::Shape { text: Some(a), .. }, FrameContent::Shape { text: Some(b), .. }) => {
                        a.origin.id() == b.origin.id()
                            && a.paragraphs.len() == b.paragraphs.len()
                            && a.paragraphs.iter().zip(&b.paragraphs).all(|(pa, pb)| same_para(pa, pb))
                    }
                    (FrameContent::Shape { text: None, .. }, FrameContent::Shape { text: None, .. }) => true,
                    (FrameContent::Picture { image: a }, FrameContent::Picture { image: b }) => a.origin.id() == b.origin.id(),
                    (FrameContent::Table { table: a }, FrameContent::Table { table: b }) => same_table(a, b),
                    (FrameContent::Group { frames: fx }, FrameContent::Group { frames: fy }) => same_origins(fx, fy),
                    (FrameContent::Raw { .. }, FrameContent::Raw { .. }) => true,
                    _ => false,
                }
        })
}

/// Prefix stored in `frame.description` (`p:cNvPr/@descr`) for linked Excel objects.
pub const EXCEL_LINK_PREFIX: &str = "writan:excel-link:";

/// Prefix stored in `frame.description` (`p:cNvPr/@descr`) for editable inline LaTeX math equations.
pub const LATEX_MATH_PREFIX: &str = "writan:latex:";

pub use office_engine::text::LinkedCell;

fn build_linked_slide_table(
    rows: &[Vec<LinkedCell>],
    width_px: f64,
    row_h_px: f64,
    style: Option<String>,
    origin_el: Option<Element>,
) -> Table {
    let row_count = rows.len().clamp(1, 50);
    let col_count = rows.iter().map(Vec::len).max().unwrap_or(1).clamp(1, 20);
    let col = px_emu(width_px / col_count as f64);
    let tbl_origin = origin_el.unwrap_or_else(|| {
        Element::new(ns::A, "tbl").with_child(Element::new(ns::A, "tblPr").with_attr("", "firstRow", "1").with_attr("", "bandRow", "1"))
    });
    let built_rows = rows
        .iter()
        .take(row_count)
        .map(|r| Row {
            cells: (0..col_count).map(|ci| office_engine::text::linked_cell_to_cell(r.get(ci))).collect(),
            height: Some(px_emu(row_h_px)),
            header: false,
            origin: Origin::default(),
        })
        .collect();
    Table {
        columns: vec![col; col_count],
        rows: built_rows,
        style: style.or_else(|| Some("{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}".into())),
        origin: Origin::new(tbl_origin),
    }
}

fn has_linked_frame(frames: &[Frame], tag: &str, pred: fn(&Frame) -> bool) -> bool {
    frames.iter().any(|f| {
        (f.description.as_deref() == Some(tag) && pred(f))
            || match &f.content {
                FrameContent::Group { frames: children } => has_linked_frame(children, tag, pred),
                _ => false,
            }
    })
}

fn update_linked_tables_in_frames(frames: &mut [Frame], tag: &str, rows: &[Vec<LinkedCell>]) {
    for f in frames {
        if f.description.as_deref() == Some(tag) {
            if let FrameContent::Table { table } = &mut f.content {
                let bw = f.shape.xfrm.as_ref().map(|x| x.width.0 as f64 / 9525.0).filter(|&w| w > 10.0).unwrap_or(900.0);
                let row_h = table.rows.first().and_then(|r| r.height).map(|e| e.0 as f64 / 9525.0).filter(|&h| h >= 1.0).unwrap_or(32.0);
                let style = table.style.clone();
                let origin = table.origin.get().cloned();
                let next = build_linked_slide_table(rows, bw, row_h, style, origin);
                let next_h = row_h * next.rows.len() as f64;
                if let Some(xf) = f.shape.xfrm.as_mut() {
                    xf.height = px_emu(next_h);
                }
                *table = next;
            }
        }
        if let FrameContent::Group { frames: children } = &mut f.content {
            update_linked_tables_in_frames(children, tag, rows);
        }
    }
}

fn update_linked_images_in_frames(frames: &mut [Frame], tag: &str, media: &str) {
    for f in frames {
        if f.description.as_deref() == Some(tag) {
            if let FrameContent::Picture { image } = &mut f.content {
                image.media = media.to_string();
            }
        }
        if let FrameContent::Group { frames: children } = &mut f.content {
            update_linked_images_in_frames(children, tag, media);
        }
    }
}

fn clear_link_tag_in_frames(frames: &mut [Frame], tag: &str) {
    for f in frames {
        if f.description.as_deref() == Some(tag) {
            f.description = None;
        }
        if let FrameContent::Group { frames: children } = &mut f.content {
            clear_link_tag_in_frames(children, tag);
        }
    }
}

fn collect_linked_tags_in_frames(frames: &[Frame], slide_index: usize, out: &mut Vec<(usize, u32, String)>) {
    for f in frames {
        if let Some(tag) = f.description.as_deref().filter(|t| t.starts_with(EXCEL_LINK_PREFIX)) {
            out.push((slide_index, f.id, tag.to_string()));
        }
        if let FrameContent::Group { frames: children } = &f.content {
            collect_linked_tags_in_frames(children, slide_index, out);
        }
    }
}

fn is_title_or_subtitle_frame(f: &Frame) -> bool {
    if f.hidden {
        return false;
    }
    if let Some(ph) = &f.placeholder {
        if matches!(ph.kind.as_deref(), Some("title" | "ctrTitle" | "subTitle")) {
            return true;
        }
    }
    matches!(f.name.trim().to_ascii_lowercase().as_str(), "title" | "subtitle")
}

/// Builds a DrawingML `TextBody` containing a native PowerPoint equation:
/// `<mc:AlternateContent><mc:Choice Requires="a14"><a14:m>...</a14:m></mc:Choice><mc:Fallback><a:r>...</a:r></mc:Fallback></mc:AlternateContent>`.
fn build_slide_math_body(omml_xml: &str, fallback_text: &str) -> Option<TextBody> {
    let omml = office_core::xml::parse_element(omml_xml).ok()?;
    if !(omml.is(ns::M, "oMath") || omml.is(ns::M, "oMathPara")) {
        return None;
    }
    let math_para = if omml.is(ns::M, "oMathPara") { omml } else { Element::new(ns::M, "oMathPara").with_child(omml) };
    let a14_m = Element::new(ns::A14, "m").with_child(math_para);
    let mut choice = Element::new(ns::MC, "Choice").with_attr("", "Requires", "a14").with_child(a14_m);
    // ECMA-376 Part 3 requires the prefix named in mc:Choice/@Requires to be declared in scope on mc:Choice itself.
    choice.attrs.push(office_core::xml::Attr { prefix: Some("xmlns".into()), local: "a14".into(), ns: None, value: ns::A14.into() });
    let fallback_run = Element::new(ns::A, "r")
        .with_child(Element::new(ns::A, "rPr").with_attr("", "lang", "en-US"))
        .with_child(Element::new(ns::A, "t").with_text(fallback_text));
    let fallback = Element::new(ns::MC, "Fallback").with_child(fallback_run);
    let alt = Element::new(ns::MC, "AlternateContent").with_child(choice).with_child(fallback);
    let mut para = Paragraph::default();
    para.props.align = Some(Align::Center);
    para.content.push(Inline::Raw { xml: alt });
    Some(TextBody { paragraphs: vec![para], ..Default::default() })
}

/// A LaTeX equation frame's drawing: the equation scaled to fit the `w` by `h` frame and centred
/// in it, as the math font's outlines. Nothing until the app has sent the math font.
#[cfg(feature = "math")]
pub(super) fn paint_math_inner(tag: &str, w: f64, h: f64) -> Vec<display::Item> {
    let Some(raw) = tag.strip_prefix(LATEX_MATH_PREFIX) else { return Vec::new() };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw.trim()) else { return Vec::new() };
    let Some(latex) = val.get("latex").and_then(|v| v.as_str()) else { return Vec::new() };
    let display = val.get("display").and_then(|v| v.as_bool()).unwrap_or(false);
    let color = val.get("color").and_then(|v| v.as_str()).unwrap_or("#000000").to_string();
    let key = office_math::hash_str(raw, 0x736c_6964);
    let Some(l) = office_math::cached(key, || office_math::tex::parse(latex, display).ok().and_then(|m| office_math::layout(&m, 100.0)))
    else {
        return Vec::new();
    };
    let (lw, lh) = (l.width.max(1e-6), (l.ascent + l.descent).max(1e-6));
    // The frame was sized to the equation with a margin; fit inside that margin.
    let k = (w / lw).min(h / lh) * 0.9;
    let (x, y) = ((w - lw * k) / 2.0, (h - lh * k) / 2.0 + l.ascent * k);
    office_math::cached_paths(key, k, &l)
        .iter()
        .map(|(c, d)| display::Item::Path {
            x: display::r(x),
            y: display::r(y),
            d: d.clone(),
            fill: Some(c.map(|c| format!("#{c:06X}")).unwrap_or_else(|| color.clone())),
            stroke: None,
            sw: 0.0,
            dash: "",
            ink: true,
        })
        .collect()
}

/// A frame's alt text, unless its description is a tag of Writan's.
pub(crate) fn alt_text(f: &Frame) -> Option<office_core::drawing::AltText> {
    let own = |d: &str| d.starts_with(EXCEL_LINK_PREFIX) || d.starts_with(LATEX_MATH_PREFIX);
    (!f.description.as_deref().is_some_and(own)).then(|| office_core::drawing::AltText::new(f.description.as_deref(), f.decorative))
}

/// The `writan:latex:...` tag on `f`, unless its equation was changed in PowerPoint since: then its LaTeX says something
/// else than the Office Math, or there's other text beside it.
pub(crate) fn frame_math_tag(f: &Frame) -> Option<&str> {
    let tag = f.description.as_deref().filter(|t| t.starts_with(LATEX_MATH_PREFIX))?;
    let spec: Option<Value> = serde_json::from_str(tag[LATEX_MATH_PREFIX.len()..].trim()).ok();
    if let (Some(spec), FrameContent::Shape { text: Some(body), .. }) = (spec, &f.content) {
        let inlines = || body.paragraphs.iter().flat_map(|p| &p.content);
        let live = || inlines().filter_map(|i| if let Inline::Raw { xml } = i { Some(xml) } else { None });
        if let Some(text) = spec["f"].as_str() {
            if live().map(office_core::xml::omml_text_fingerprint).collect::<String>() != text {
                return None;
            }
        }
        let typed = inlines().any(|i| matches!(i, Inline::Text(r) if !r.text.trim().is_empty()));
        // Without `math`, as in Excel's module, nothing makes or edits these.
        #[cfg(feature = "math")]
        let changed = {
            let by_powerpoint = |xml: &Element| {
                xml.descendant(ns::M, "ctrlPr").is_some() || xml.descendant(ns::A, "latin").is_some_and(|l| l.attr("panose").is_some())
            };
            live().any(|xml| by_powerpoint(xml) && super::on_demand::equation_changed_since(xml, &spec))
        };
        #[cfg(not(feature = "math"))]
        let changed = false;
        if typed || changed {
            return None;
        }
    }
    Some(tag)
}
