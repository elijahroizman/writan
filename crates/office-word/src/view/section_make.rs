//! Making sections and setting what's particular to one: where it starts, its columns, and which headers and footers
//! its pages have. The app loads this when it's asked for (see [`super::on_demand`]).

use office_core::model::{Block, Paragraph};
use office_core::units::Emu;
use office_core::xml::{ns, Element, Node};
use office_engine::edit;
use office_engine::pos::{self, Path, Pos, Selection};
use office_engine::text;
use serde::Deserialize;

use super::section_edit::{ends_section, set_section_end};
use super::watermark::WatermarkDraft;
use super::{StoryId, WStep, WordView};
use crate::sections::{self, PagePatch, Section};
use crate::{StoryKind, EVEN_HEADERS};

/// A change to how pages are laid out, as the app asks for it. Lengths are in twips.
#[derive(Debug, Deserialize)]
#[serde(tag = "change", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum LayoutDraft {
    /// A section break at the caret. `start` is where what's after it starts, as [`crate::Section::start`] says it.
    Break { start: String },
    /// Takes out the break before the caret's section.
    RemoveBreak,
    /// Where the caret's section starts.
    Start { start: String },
    /// The paper and margins.
    Page { to: Scope, page: PagePatch },
    /// Columns of text. Without `widths` they're alike and `space` apart. Those are each one's, and the space after it.
    Columns {
        to: Scope,
        count: u32,
        space: Option<i64>,
        line: Option<bool>,
        #[serde(default)]
        widths: Vec<(i64, i64)>,
    },
    /// Whether the first page has a header and footer of its own.
    FirstPage { to: Scope, on: bool },
    /// Whether even pages do, all through the document.
    EvenPages { on: bool },
    /// Whether the header or footer being edited is the one of the section before.
    Linked { on: bool },
    /// The watermark behind every page's text, or none.
    Watermark { mark: Option<WatermarkDraft> },
}

#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Scope {
    /// The caret's section.
    Section,
    /// Every one.
    All,
    /// The selected paragraphs, in a section of their own.
    Text,
}

/// How a section can start.
const STARTS: [&str; 4] = ["nextPage", "continuous", "evenPage", "oddPage"];

/// The most columns Word has.
const MAX_COLUMNS: u32 = 45;

/// The widest page Word has, 22 inches.
const MAX_TWIPS: i64 = 31_680;

fn set_start(sect: &mut Element, start: &str) {
    // (A new page is what it means to say nothing.)
    let el = (start != "nextPage").then(|| Element::new(ns::W, "type").with_attr(ns::W, "val", start));
    sections::put(sect, ("type", ""), el);
}

/// Changes a section's settings by what they read as.
fn patch(sect: &mut Element, f: impl FnOnce(&mut Section)) {
    let mut s = Section::parse(sect);
    f(&mut s);
    s.patch(sect);
}

impl WordView {
    /// Changes the settings of the sections `f` changes any of, as one change.
    fn change_sections<F: FnMut(usize, &mut Element)>(&mut self, mut f: F) {
        let mut steps = Vec::new();
        for (i, place) in crate::section_places(&self.doc).into_iter().enumerate() {
            let was = self.settings_at(place);
            let mut to = was.clone();
            f(i, &mut to);
            if self.tracking() && !was.same_content(&to) {
                self.mark_section(&was, &mut to);
            }
            steps.extend(self.section_step(place, to));
        }
        self.record_steps(steps);
    }

    /// Marks a section whose settings changed with how they were, as Word does. Its headers aren't among them.
    fn mark_section(&self, was: &Element, to: &mut Element) {
        let bare = |sect: &Element| {
            let mut sect = sect.clone();
            sect.children.retain(|n| !matches!(n, Node::Element(e) if e.local.ends_with("Reference") || e.local == "sectPrChange"));
            sect
        };
        let old = bare(was);
        // Only the first change to one says how it was.
        if old.same_content(&bare(to)) || to.child(ns::W, "sectPrChange").is_some() {
            return;
        }
        let mut ids = self.change_ids();
        let change = super::track::change_element("sectPrChange", &ids.take()).with_child(old);
        sections::put(to, ("sectPrChange", ""), Some(change));
        self.ids_used(ids);
    }

    /// Makes the change `draft` says. Says whether it could.
    pub(super) fn save_layout(&mut self, draft: &LayoutDraft) -> bool {
        self.history.seal();
        self.begin_group();
        let done = self.make_layout(draft);
        // Another header may be open than before.
        self.history.group_goes_to((self.story, self.sel.clone()));
        self.end_group();
        self.history.seal();
        done.is_some()
    }

    fn make_layout(&mut self, draft: &LayoutDraft) -> Option<()> {
        match draft {
            LayoutDraft::Break { start } => self.break_section(STARTS.iter().find(|s| *s == start)?),
            LayoutDraft::RemoveBreak => {
                let before = self.section_here().checked_sub(1)?;
                let at = crate::section_places(&self.doc).get(before).copied().flatten()?;
                self.remove_break(at);
                Some(())
            }
            LayoutDraft::Start { start } => {
                let start = STARTS.iter().find(|s| *s == start)?;
                let here = self.section_here();
                self.change_sections(|i, sect| {
                    if i == here {
                        set_start(sect, start);
                    }
                });
                Some(())
            }
            LayoutDraft::Page { to, page } => {
                let within = self.sections_of(*to, "nextPage")?;
                self.change_sections(|i, sect| {
                    if within.contains(&i) {
                        patch(sect, |s| page.apply(s));
                    }
                });
                Some(())
            }
            LayoutDraft::Columns { to, count, space, line, widths } => {
                let within = self.sections_of(*to, "continuous")?;
                self.change_sections(|i, sect| {
                    if within.contains(&i) {
                        patch(sect, |s| {
                            s.columns = (*count).clamp(1, MAX_COLUMNS);
                            s.column_space = space.map_or(s.column_space, |s| Emu::from_twips(s.clamp(0, MAX_TWIPS)));
                            s.column_line = line.unwrap_or(s.column_line);
                            let twips = |v: i64, least| Emu::from_twips(v.clamp(least, MAX_TWIPS));
                            s.column_widths = widths.iter().map(|(w, s)| (twips(*w, 1), twips(*s, 0))).collect();
                            if s.columns < 2 || s.column_widths.len() != s.columns as usize {
                                s.column_widths.clear();
                            }
                        });
                    }
                });
                Some(())
            }
            LayoutDraft::FirstPage { to, on } => {
                let within = self.sections_of(*to, "nextPage")?;
                self.change_sections(|i, sect| {
                    if within.contains(&i) {
                        patch(sect, |s| s.title_page = *on);
                    }
                });
                self.follow_header();
                Some(())
            }
            LayoutDraft::EvenPages { on } => {
                self.change_style(EVEN_HEADERS, on.then(|| Element::new(ns::W, "evenAndOddHeaders")));
                self.follow_header();
                Some(())
            }
            LayoutDraft::Linked { on } => self.link_header(*on),
            LayoutDraft::Watermark { mark } => self.set_watermark(mark.as_ref()),
        }
    }

    /// The sections a change is for. Selected text gets one of its own, which starts as `start` says, as what's after it does.
    fn sections_of(&mut self, to: Scope, start: &str) -> Option<std::ops::RangeInclusive<usize>> {
        let last = crate::section_places(&self.doc).len() - 1;
        match to {
            Scope::All => Some(0..=last),
            Scope::Section => Some(self.section_here()).map(|i| i..=i),
            Scope::Text => {
                if self.story != StoryId::Body {
                    return None;
                }
                let (from, to) = self.sel.ordered();
                let (first, mut end) = (from.path.0[0] as usize, to.path.0[0] as usize + 1);
                // The start of a paragraph isn't any of it, unless it's empty and that's all there is.
                let empty = pos::para(self.blocks(StoryId::Body), &to.path).is_some_and(|p| text::len(p) == 0);
                if to.offset == 0 && !empty && to.path.0.len() == 1 && end - 1 > first {
                    end -= 1;
                }
                if end < self.blocks(StoryId::Body).len() {
                    self.cut_section(end, start);
                }
                // (The document starts with one.)
                let more = if first > 0 { self.cut_section(first, start) } else { 0 };
                let (first, end) = (first + more, end + more);
                let places = crate::section_places(&self.doc);
                let of = |block: usize| places.iter().flatten().take_while(|e| **e < block).count();
                Some(of(first)..=of(end - 1))
            }
        }
    }

    /// Starts a section at the body's block `at`, unless one does. Returns how many blocks were put in before it.
    fn cut_section(&mut self, at: usize, start: &str) -> usize {
        let body = self.blocks(StoryId::Body);
        let before = at.checked_sub(1).and_then(|i| body.get(i));
        if before.is_some_and(|b| ends_section(b).is_some()) {
            return 0;
        }
        // The break goes in the paragraph before, or one of its own. A tracked one is always in a new one.
        let holds = matches!(before, Some(Block::Paragraph(_))) && !self.tracking();
        let end = self.section_from(at, start);
        let here = (self.story, self.sel.clone());
        let splice = if holds {
            let root = self.blocks_mut(StoryId::Body);
            edit::change_para(root, &Path(vec![at as u32 - 1]), |p| set_section_end(p, Some(end)))
        } else {
            let mut p = Paragraph::default();
            if self.tracking() {
                self.mark_new_paragraph(&mut p);
            }
            set_section_end(&mut p, Some(end));
            let root = self.blocks_mut(StoryId::Body);
            let splice = edit::replace(root, &[], at as u32, 0, vec![Block::Paragraph(p)]);
            for end in [&mut self.sel.anchor, &mut self.sel.focus] {
                if self.story == StoryId::Body && end.path.0[0] >= at as u32 {
                    end.path.0[0] += 1;
                }
            }
            Some(splice)
        };
        self.record_as(StoryId::Body, splice.into_iter().collect(), here, None);
        usize::from(!holds)
    }

    /// Makes the section around the body's block `at` start there, and returns the settings for what's before it.
    ///
    /// What was its start is now the other's, and so are its headers: this one goes on with them.
    fn section_from(&mut self, at: usize, start: &str) -> Element {
        let place = crate::section_places(&self.doc).into_iter().find(|p| p.is_none_or(|end| end >= at)).flatten();
        let whole = self.settings_at(place);
        let mut rest = whole.clone();
        rest.children.retain(|n| !matches!(n, Node::Element(e) if e.local.ends_with("Reference")));
        let starts = |sect: &mut Element| {
            set_start(sect, start);
            if let Some(mut numbers) = sect.child(ns::W, "pgNumType").cloned() {
                numbers.remove_attr(ns::W, "start");
                sections::put(sect, ("pgNumType", ""), Some(numbers).filter(|n| !n.attrs.is_empty()));
            }
        };
        starts(&mut rest);
        sections::with_old(&mut rest, starts);
        let step = self.section_step(place, rest);
        self.record_steps(step.into_iter().collect());
        whole
    }

    fn break_section(&mut self, start: &str) -> Option<()> {
        if self.story != StoryId::Body || self.sel.focus.path.0.len() != 1 || self.sel.anchor.path.0.len() != 1 {
            return None;
        }
        if !self.sel.is_collapsed() {
            let sel = self.sel.clone();
            let e = self.delete_sel(&sel);
            self.record(e.splices, e.selection, None);
        }
        let at = self.sel.focus.clone();
        let block = at.path.0[0] as usize;
        let len = pos::para(self.blocks(StoryId::Body), &at.path).map(text::len)?;
        if at.offset == 0 && (len > 0 || block > 0 && !self.tracking()) {
            // A break that's there already is left, and this section starts as asked.
            if block > 0 && ends_section(&self.blocks(StoryId::Body)[block - 1]).is_some() {
                let mut p = Paragraph::default();
                if self.tracking() {
                    self.mark_new_paragraph(&mut p);
                }
                let root = self.blocks_mut(StoryId::Body);
                let s = edit::replace(root, &[], block as u32, 0, vec![Block::Paragraph(p)]);
                let after = Selection::caret(Pos::new(Path(vec![block as u32 + 1]), 0));
                self.record(vec![s], Some(after), None);
                self.hold_break(block, start);
            } else {
                self.cut_section(block, start);
            }
        } else {
            let e = self.split_here(None);
            self.record(e.splices, e.selection, None);
            self.hold_break(block, start);
        }
        Some(())
    }

    /// Ends a section with the paragraph `at`.
    pub(super) fn hold_break(&mut self, at: usize, start: &str) {
        let end = self.section_from(at, start);
        let root = self.blocks_mut(StoryId::Body);
        let s = edit::change_para(root, &Path(vec![at as u32]), |p| set_section_end(p, Some(end)));
        self.record_as(StoryId::Body, s.into_iter().collect(), (self.story, self.sel.clone()), None);
    }

    /// Goes on editing the header or footer the page has now, if the change gave it another one.
    fn follow_header(&mut self) {
        let Some(kind) = self.editing_header_footer() else { return };
        let page = self.story_page;
        let si = self.pages.get(page).map_or(0, |p| p.section);
        // What the page shows is known once it's laid out again: the changes say which it'll be.
        self.reread_sections();
        let slot = self.page_kind(page);
        match self.header_of(si, kind, slot) {
            Some(story) if StoryId::Story(story) == self.story => {}
            Some(story) => self.go_to_header(story),
            None => {
                let mark = self.document_look();
                match self.new_story(kind, mark) {
                    Some(story) if self.give_header(si, slot, story).is_some() => self.go_to_header(story),
                    _ => self.exit_header_footer(),
                }
            }
        }
    }

    fn go_to_header(&mut self, story: usize) {
        self.story = StoryId::Story(story);
        self.sel = Selection::caret(pos::story_start(self.blocks(self.story)).unwrap_or(Pos::start()));
        self.stale = true;
    }

    /// The sections' settings as they are, for what's asked before the next layout.
    fn reread_sections(&mut self) {
        for (flow, s) in self.sections.iter_mut().zip(crate::sections(&self.doc)) {
            flow.section.title_page = s.title_page;
            flow.section.headers = s.headers;
            flow.section.footers = s.footers;
        }
        self.dirty = super::Dirty::Full;
    }

    /// Makes the header or footer being edited the one of the section before, or one of its own that says the same.
    fn link_header(&mut self, on: bool) -> Option<()> {
        if self.refused_here() {
            return None;
        }
        let kind = self.editing_header_footer()?;
        let page = self.story_page;
        let si = self.pages.get(page)?.section;
        let place = crate::section_places(&self.doc).get(si).copied()?;
        let slot = self.page_kind(page);
        let name = if kind == StoryKind::Header { "headerReference" } else { "footerReference" };
        let mut sect = self.settings_at(place);
        if si == 0 || on != sections::find(&sect, (name, slot)).is_some() {
            return None;
        }
        if on {
            sections::put(&mut sect, (name, slot), None);
            let step = self.section_step(place, sect);
            self.record_steps(step.into_iter().collect());
            self.reread_sections();
            match self.header_of(si, kind, slot) {
                Some(story) => self.go_to_header(story),
                None => self.exit_header_footer(),
            }
            return Some(());
        }
        let from = self.header_of(si, kind, slot);
        let story = self.new_story(kind, None)?;
        sections::put(&mut sect, (name, slot), self.reference(story, slot));
        let mut steps: Vec<WStep> = self.section_step(place, sect).into_iter().collect();
        if let Some(from) = from {
            steps.extend(self.copy_story(from, story));
        }
        let caret = self.sel.clone();
        self.record_steps(steps);
        self.reread_sections();
        self.go_to_header(story);
        self.sel = self.clamp(caret);
        Some(())
    }

    /// Fills a new header with what another says, and relates its part to the same pictures and links.
    fn copy_story(&mut self, from: usize, to: usize) -> Option<WStep> {
        let part = |i| super::drawings::story_part(&self.doc, StoryId::Story(i));
        let (old, new) = (part(from)?, part(to)?);
        let rels = self.doc.package.as_ref()?.rels(&old).ok()?;
        for r in rels.0.iter() {
            self.share_relation(&new, r);
            self.relate(&new, r.clone());
        }
        let mut blocks = self.blocks(StoryId::Story(from)).to_vec();
        super::history::drop_ids(&mut blocks);
        let count = self.blocks(StoryId::Story(to)).len();
        let root = self.blocks_mut(StoryId::Story(to));
        let mut s = [edit::replace(root, &[], 0, count, blocks)];
        self.give_new_paragraphs_ids(StoryId::Story(to), &mut s);
        let [s] = s;
        self.noted(StoryId::Story(to), s)
    }
}
