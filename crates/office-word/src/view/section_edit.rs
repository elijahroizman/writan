//! Changing the document's sections, and keeping their settings through other edits.
//!
//! A section's settings (`w:sectPr`) are in the paragraph that ends it, and the last section's in the document. So a
//! change to one is a change to that paragraph's text, or for the last section one to [`SECTION`], which goes the way a
//! style's does. Either way undo and the other copies of a shared document get along with it.
//!
//! Text takes a section break with it when it goes. What the next section leaves to the one before it, its headers for
//! one, is written into it then.

use office_core::model::{Block, Origin, Paragraph};
use office_core::xml::{ns, Element};
use office_engine::edit::{self, Edit, Splice};
use office_engine::pos::{self, Path, Pos, Selection};

use super::style_edit::StyleStep;
use super::{StoryId, WStep, WordView};
use crate::sections::{self, slot};
use crate::{style_markup, StoryKind, SECTION};

/// The section break a paragraph ends with.
pub(crate) fn section_end(p: &Paragraph) -> Option<&Element> {
    p.origin.get()?.path(ns::W, &["pPr", "sectPr"])
}

pub(super) fn ends_section(b: &Block) -> Option<&Element> {
    if let Block::Paragraph(p) = b {
        section_end(p)
    } else {
        None
    }
}

pub(crate) fn set_section_end(p: &mut Paragraph, end: Option<Element>) {
    let mut origin = p.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "p"));
    let pr = origin.child_or_insert(ns::W, "pPr");
    pr.remove_children(ns::W, "sectPr");
    if let Some(end) = end {
        pr.place(end, office_core::formats::docx::PPR);
    } else if pr.elements().next().is_none() {
        // As it was before it got one, so that nobody's change seems to be to more than that.
        origin.remove_children(ns::W, "pPr");
    }
    p.origin = Origin::new(origin);
}

/// Two changes to one paragraph put together, each made from `base`. Those to the section it ends are too, setting by
/// setting: `ours` counts where both changed one.
pub(super) fn merge_paragraph(base: &Paragraph, ours: &Paragraph, theirs: &Paragraph) -> Option<Paragraph> {
    let all = [base, ours, theirs];
    if let [Some(b), Some(o), Some(t)] = all.map(section_end) {
        let (ours_is, theirs_is) = (b.same_content(o), b.same_content(t));
        if !ours_is || !theirs_is {
            let end = match (ours_is, theirs_is || o.same_content(t)) {
                (_, true) => o.clone(),
                (true, _) => t.clone(),
                _ => sections::merge(o, b, t)?,
            };
            // What's left to merge is the rest of the paragraph.
            let [base, ours, theirs] = all.map(|p| {
                let mut p = p.clone();
                set_section_end(&mut p, Some(end.clone()));
                p
            });
            return office_engine::merge::paragraph(&base, &ours, &theirs);
        }
    }
    office_engine::merge::paragraph(base, ours, theirs)
}

impl WordView {
    /// Which section the caret is in.
    pub(super) fn section_here(&self) -> usize {
        let at = self.open.as_ref().map_or(&self.sel.focus.path, |o| &o.place.id.path).0[0];
        match self.host_story() {
            StoryId::Body => crate::section_places(&self.doc).iter().flatten().take_while(|end| **end < at as usize).count(),
            // A header is edited on a page, and that page's section is the one it's the header of.
            _ => self.pages.get(self.story_page).map_or(0, |p| p.section),
        }
    }

    /// The last section's settings, as they're kept.
    pub(super) fn last_section(&self) -> Option<&Element> {
        crate::revisions::last_section(&self.doc)
    }

    /// Those with the change tracked in them accepted or rejected. `only` is which of the body's changes to settle.
    pub(super) fn settled_section(&self, only: Option<usize>, accept: bool) -> Option<Element> {
        let mut sect = self.last_section().filter(|s| crate::revisions::section_change(s).is_some())?.clone();
        if only.is_some_and(|i| i != crate::revisions::list_in(self.blocks(StoryId::Body)).len()) {
            return None;
        }
        crate::revisions::resolve_section(&mut sect, accept);
        Some(sect)
    }

    /// The settings of the section that ends at `place`.
    pub(super) fn settings_at(&self, place: Option<usize>) -> Element {
        let el = match place {
            Some(i) => self.blocks(StoryId::Body).get(i).and_then(ends_section).cloned(),
            None => style_markup(&self.doc, SECTION).map(|(_, el)| el),
        };
        el.unwrap_or_else(|| Element::new(ns::W, "sectPr"))
    }

    /// Changes the settings of the section that ends at `place`. The step is for the caller to record.
    pub(super) fn section_step(&mut self, place: Option<usize>, to: Element) -> Option<WStep> {
        let now = self.settings_at(place);
        if now.same_content(&to) {
            return None;
        }
        match place {
            Some(i) => {
                let root = self.blocks_mut(StoryId::Body);
                let s = edit::change_para(root, &Path(vec![i as u32]), |p| set_section_end(p, Some(to)))?;
                self.noted(StoryId::Body, s)
            }
            None => {
                let step = StyleStep { id: SECTION.into(), at: 0, before: Some(now), after: Some(crate::styles::plain(to)) };
                self.put_step(&step, false);
                Some(WStep::Style(Box::new(step)))
            }
        }
    }

    /// Records steps made already, as one change.
    pub(super) fn record_steps(&mut self, steps: Vec<WStep>) {
        if !steps.is_empty() && !self.refuse_steps(&steps) {
            self.shared_made(&steps);
            let here = (self.story, self.sel.clone());
            self.history.record(steps, here.clone(), here, None);
            self.stale = true;
        }
    }

    /// What the sections whose breaks `splices` took out of the body said for the one after them goes into that one.
    pub(super) fn keep_sections(&mut self, splices: &[Splice]) -> Vec<WStep> {
        let top = || splices.iter().filter(|s| s.container.is_empty());
        if !top().any(|s| s.removed.iter().any(|b| ends_section(b).is_some())) {
            return Vec::new();
        }
        // The breaks there were, found by going back from the ones there are, and where each of them is now.
        let now = self.blocks(StoryId::Body).iter().enumerate();
        let mut was: Vec<Option<(&Element, Option<usize>)>> = now.map(|(i, b)| Some((ends_section(b)?, Some(i)))).collect();
        for s in top().rev() {
            let from = (s.index as usize).min(was.len());
            let to = (from + s.inserted.len()).min(was.len());
            let mut before: Vec<_> = s.removed.iter().map(|b| Some((ends_section(b)?, None))).collect();
            if before.len() == to - from {
                before.iter_mut().zip(&was[from..to]).for_each(|(b, a)| {
                    if let (Some(b), Some(a)) = (b, a) {
                        b.1 = a.1;
                    }
                });
            } else {
                // Paragraphs that were joined end as the last of them did.
                let kept = was[from..to].iter().rev().flatten().map(|w| w.1);
                before.iter_mut().rev().flatten().zip(kept).for_each(|(b, now)| b.1 = now);
            }
            was.splice(from..to, before);
        }
        // One that a splice took out of a paragraph after another had put it in the next is still there.
        for (i, b) in self.blocks(StoryId::Body).iter().enumerate() {
            let Some(end) = ends_section(b).filter(|_| !was.iter().flatten().any(|w| w.1 == Some(i))) else { continue };
            if let Some(moved) = was.iter_mut().flatten().find(|w| w.1.is_none() && w.0.same_content(end)) {
                moved.1 = Some(i);
            }
        }
        let mut next = None;
        let mut lost: Vec<(Option<usize>, Element)> = Vec::new();
        for (sect, place) in was.into_iter().rev().flatten() {
            match place {
                Some(place) => next = Some(place),
                None => lost.push((next, sect.clone())),
            }
        }
        let mut steps = Vec::new();
        while let Some(place) = lost.first().map(|l| l.0) {
            let mut to = self.settings_at(place);
            while lost.first().is_some_and(|l| l.0 == place) {
                sections::take_over(&mut to, &lost.remove(0).1);
            }
            steps.extend(self.section_step(place, to));
        }
        steps
    }

    /// Joining a paragraph to the one before it takes away the end of that one, with its section break. The joined
    /// one ends where the later one did.
    pub(super) fn keep_section_end(&mut self, mut e: Edit) -> Edit {
        let end = e.splices.iter().find_map(|s| match (&s.removed[..], &s.inserted[..]) {
            ([_, .., Block::Paragraph(last)], [Block::Paragraph(joined)]) => {
                let (last, joined) = (section_end(last), section_end(joined));
                (!crate::styles::same(last, joined)).then(|| last.cloned())
            }
            _ => None,
        });
        let (Some(end), Some(at)) = (end, e.selection.as_ref().map(|s| s.focus.path.clone())) else { return e };
        let root = self.blocks_mut(self.story);
        if let Some(s) = edit::change_para(root, &at, |p| set_section_end(p, end)) {
            edit::push(&mut e.splices, s);
        }
        e
    }

    /// The body's block that ends a section where Backspace, or Delete with `forward`, comes to its end from `at`.
    pub(super) fn break_beside(&self, at: &Pos, len: u32, forward: bool) -> Option<usize> {
        let [block] = at.path.0[..] else { return None };
        let end = match forward {
            true if at.offset >= len => block,
            false if at.offset == 0 => block.checked_sub(1)?,
            _ => return None,
        };
        let there = self.story == StoryId::Body && self.blocks(StoryId::Body).get(end as usize).and_then(ends_section).is_some();
        there.then_some(end as usize)
    }

    /// Whether the end of the paragraph at `at` has no paragraph after it to join, for Delete with changes tracked.
    pub(super) fn before_table(&self, at: &Pos, forward: bool) -> bool {
        forward && !matches!(self.blocks(self.story).get(at.path.0[0] as usize + 1), Some(Block::Paragraph(_)))
    }

    /// Takes out the section break at the end of the body's block `at`. The text before it goes on in the section after.
    pub(super) fn remove_break(&mut self, at: usize) {
        if self.tracking() {
            return self.remove_tracked_break(at);
        }
        self.clear_break(at);
    }

    /// The same, without tracking it.
    pub(super) fn clear_break(&mut self, at: usize) {
        let root = self.blocks_mut(StoryId::Body);
        if let Some(s) = edit::change_para(root, &Path(vec![at as u32]), |p| set_section_end(p, None)) {
            self.history.seal();
            self.record_as(StoryId::Body, vec![s], (self.story, self.sel.clone()), None);
        }
    }

    /// Tracked, it's the end of the paragraph that's deleted.
    fn remove_tracked_break(&mut self, at: usize) {
        let body = self.blocks(StoryId::Body);
        let (Some(Block::Paragraph(p)), Some(next)) = (body.get(at), body.get(at + 1)) else { return };
        // It's deleted already.
        if p.origin.get().and_then(|o| o.path(ns::W, &["pPr", "rPr", "del"])).is_some() {
            return;
        }
        let only = body.iter().filter(|b| matches!(b, Block::Paragraph(_))).count() == 1;
        let (blocks, len) = (body.len(), office_engine::text::len(p));
        let path = Path(vec![at as u32]);
        let mut caret = self.sel.clone();
        let splices = if matches!(next, Block::Paragraph(_)) {
            let sel = Selection { anchor: Pos::new(path, len), focus: Pos::new(Path(vec![at as u32 + 1]), 0) };
            self.delete_sel(&sel).splices
        } else {
            // There's no paragraph after it for that to join it to.
            let mut ids = self.change_ids();
            let own = super::track::own_new_mark(p, &ids);
            let root = self.blocks_mut(StoryId::Body);
            let splice = match own {
                true if len == 0 && !only => Some(edit::replace(root, &[], at as u32, 1, Vec::new())),
                true => edit::change_para(root, &path, |p| set_section_end(p, None)),
                false => edit::change_para(root, &path, |p| super::track::delete_mark(p, &ids.take())),
            };
            self.ids_used(ids);
            splice.into_iter().collect()
        };
        // The caret stays in its text, which a paragraph of one's own that goes takes along.
        if self.story == StoryId::Body && self.blocks(StoryId::Body).len() < blocks {
            for end in [&mut caret.anchor, &mut caret.focus].into_iter().filter(|end| end.path.0[0] > at as u32) {
                if end.path.0[..] == [at as u32 + 1] {
                    end.offset += len;
                }
                end.path.0[0] -= 1;
            }
            // Or goes to the text after it, when that paragraph was where it is.
            let body = self.blocks(StoryId::Body);
            for end in [&mut caret.anchor, &mut caret.focus].into_iter().filter(|end| pos::para(body, &end.path).is_none()) {
                *end = pos::first_para_from(body, &[], at as u32).map_or(Pos::start(), |path| Pos::new(path, 0));
            }
        }
        self.history.seal();
        let here = (self.story, self.sel.clone());
        self.sel = self.clamp(caret);
        self.record_as(StoryId::Body, splices, here, None);
    }

    // ---- headers and footers ----

    /// Which of its section's headers and footers a page shows: `first`, `even` or `default`.
    pub(crate) fn page_kind(&self, page: usize) -> &'static str {
        let Some(p) = self.pages.get(page) else { return "default" };
        let first = !p.joins && self.pages[..page].iter().all(|o| o.section != p.section);
        if first && self.sections.get(p.section).is_some_and(|s| s.section.title_page) {
            "first"
        } else if p.shown.is_multiple_of(2) && self.extras.even_headers {
            "even"
        } else {
            "default"
        }
    }

    /// Which header or footer a section has on its pages of `slot`: its own, or that of the last one before it that has.
    pub(super) fn header_of(&self, si: usize, kind: StoryKind, slot: &str) -> Option<usize> {
        let sections = crate::sections(&self.doc);
        sections.get(..=si)?.iter().rev().find_map(|s| {
            let own = super::paginate::section_stories(&self.doc, s, kind);
            own.into_iter().find(|(ty, _)| ty == slot).map(|(_, i)| i)
        })
    }

    /// A header or footer for section `si`'s pages of `kind` that doesn't have one, which `story` is. It's made by going
    /// into it, which isn't a change to undo: what undo goes back to has it too.
    pub(super) fn give_header(&mut self, si: usize, kind: &str, story: usize) -> Option<()> {
        let place = crate::section_places(&self.doc).get(si).copied()?;
        let reference = self.reference(story, kind)?;
        let mut to = self.settings_at(place);
        sections::put(&mut to, slot(&reference), Some(reference.clone()));
        let step = self.section_step(place, to)?;
        self.shared_made(std::slice::from_ref(&step));
        let id = place.and_then(|i| match self.blocks(StoryId::Body).get(i) {
            Some(Block::Paragraph(p)) => super::history::para_id(p).map(str::to_string),
            _ => None,
        });
        let with = |sect: &mut Element| {
            if sections::find(sect, slot(&reference)).is_none() {
                sections::put(sect, slot(&reference), Some(reference.clone()));
            }
        };
        self.history.each_step(&mut |s| match s {
            WStep::Text(StoryId::Body, s) if id.is_some() => {
                for b in s.removed.iter_mut().chain(&mut s.inserted) {
                    let Block::Paragraph(p) = b else { continue };
                    if let Some(mut end) = section_end(p).filter(|_| super::history::para_id(p) == id.as_deref()).cloned() {
                        with(&mut end);
                        set_section_end(p, Some(end));
                    }
                }
            }
            WStep::Style(s) if place.is_none() && s.id == SECTION => s.before.iter_mut().chain(&mut s.after).for_each(with),
            _ => {}
        });
        Some(())
    }

    /// What a section says to have `story` as its header or footer on its pages of `kind`.
    pub(super) fn reference(&self, story: usize, kind: &str) -> Option<Element> {
        let s = crate::word(&self.doc)?.headers.get(story)?;
        let pkg = self.doc.package.as_ref()?;
        let main = pkg.main_part().ok()?;
        let (name, rel) = if s.kind == StoryKind::Header {
            ("headerReference", crate::stories::HEADER)
        } else {
            ("footerReference", crate::stories::FOOTER)
        };
        let related = pkg.related(&main, rel).ok()?;
        let id = related.into_iter().find(|(_, part)| *part == s.part)?.0.id;
        Some(Element::new(ns::W, name).with_attr(ns::W, "type", kind).with_attr(ns::R, "id", id))
    }
}
