//! Screen View: the document laid out to a phone's width, as Pages' Screen View and Word's Mobile
//! View do. Every section's page becomes a column as wide as the screen with a small margin on
//! each side, no headers or footers, and pages only as tall as what's on them, so they stack into
//! one continuous strip. It's how the document is shown, never what it says: the document's own
//! page setup is untouched, saving writes the same file, and page setup and inserted tables and
//! pictures still go by the real pages.

use office_core::units::Emu;
use serde::Deserialize;

use super::{NoteSlice, Page, WordView, NOTE_SEPARATOR};
use crate::sections::Section;

/// How tall a stretch of the strip is before it's cut into the next "page". Pages are drawn one
/// at a time, so this is a few screens' worth: tall enough that cuts are rare, short enough that
/// drawing one is quick.
const STRETCH: f64 = 2400.0;

/// A layout width and side margin, in the layout's pixels.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct ScreenView {
    pub width: f64,
    pub margin: f64,
}

fn px_emu(px: f64) -> Emu {
    Emu((px * 9525.0).round() as i64)
}

impl ScreenView {
    /// The section as Screen View lays it out.
    pub(crate) fn apply(&self, real: &Section) -> Section {
        let width = self.width.max(120.0);
        let margin = self.margin.clamp(0.0, width / 4.0);
        Section {
            page_width: px_emu(width),
            page_height: px_emu(STRETCH),
            landscape: false,
            margin_top: Emu(0),
            margin_right: px_emu(margin),
            margin_bottom: Emu(0),
            margin_left: px_emu(margin),
            header: Emu(0),
            footer: Emu(0),
            columns: 1,
            title_page: false,
            start: real.start.clone(),
            headers: Vec::new(),
            footers: Vec::new(),
        }
    }
}

/// Each page as tall as its stretch of text and its notes, so the next one carries on right
/// below it: no leftover space where a paragraph or picture moved on.
pub(crate) fn fit_pages(pages: &mut [Page]) {
    let height = |s: &[NoteSlice]| -> f64 { s.iter().map(|s| s.bottom - s.top).sum() };
    for p in pages {
        let mut end = p.body_y + (p.bottom - p.top).max(0.0);
        if !p.endnotes.is_empty() {
            end = end.max(p.endnotes_y + height(&p.endnotes));
        }
        if !p.footnotes.is_empty() {
            end += NOTE_SEPARATOR + height(&p.footnotes);
        }
        p.notes_bottom = end;
        p.height = end.max(1.0);
    }
}

impl WordView {
    /// Lays the document out for a screen `width` wide (Screen View), or on its pages (`None`).
    pub fn set_screen_view(&mut self, screen: Option<ScreenView>) {
        if self.screen == screen {
            return;
        }
        self.screen = screen;
        self.specs.fit_objects = screen.is_some();
        self.dirty = super::Dirty::Full;
        self.stale = true;
        // A header or footer being edited has nowhere to show.
        if screen.is_some() && matches!(self.story, super::StoryId::Story(_)) {
            self.exit_header_footer();
        }
    }

    pub fn screen_view(&self) -> Option<ScreenView> {
        self.screen
    }
}
