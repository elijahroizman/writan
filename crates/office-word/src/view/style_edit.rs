//! Changes to styles, as steps in the undo history.
//!
//! A style is changed in its own markup, setting by setting, so what Writan doesn't read of it
//! stays. Each change is a step with the style before and after, which other copies of a shared document
//! merge as they do text (`collab`). What makes the changes is in `style_make`.

use office_core::formats::docx::val;
use office_core::model::{Block, Inline, Origin, Paragraph, RunProps};
use office_core::xml::{ns, Element, Node};

use office_engine::edit;
use office_engine::pos;
use office_engine::text;

use super::WordView;
use crate::{put_style, word};

/// A style before and after a change: `None` where there's no such style.
#[derive(Clone, Debug)]
pub struct StyleStep {
    pub id: String,
    /// Its place in the style sheet.
    pub at: usize,
    pub before: Option<Element>,
    pub after: Option<Element>,
}

impl WordView {
    /// What's typed next isn't in a style that's gone.
    pub(super) fn settle_pending(&mut self) {
        if let Some(style) = self.pending.as_mut().map(|p| &mut p.style) {
            if style.as_ref().is_some_and(|id| word(&self.doc).is_none_or(|w| w.styles.get(id).is_none())) {
                *style = None;
            }
        }
    }

    /// Puts a style as it is after a step, or before it when a change is taken back to be made again.
    pub(super) fn put_step(&mut self, s: &StyleStep, undo: bool) {
        let to = if undo { &s.before } else { &s.after };
        put_style(&mut self.doc, &s.id, s.at, to.as_ref());
        // (What cites a source is changed on its own.)
        if s.id.starts_with(crate::sources::SOURCE) {
            self.revision += 1;
            return;
        }
        if s.id == crate::SECTION {
            self.revisions_changed();
        }
        self.styles_changed();
    }

    /// Lays everything out again, with the styles as they're now.
    pub(super) fn styles_changed(&mut self) {
        self.reread_extras();
        self.specs.clear();
        self.story_cache.clear();
        self.style_index = Default::default();
        self.pagination_cache.pages.clear();
        self.pagination_cache.endnotes = None;
        self.dirty = super::Dirty::Full;
        self.styles_version += 1;
        self.revision += 1;
        self.stale = true;
    }

    /// Puts paragraphs in place of the selected ones, one for each.
    pub(super) fn put_selected(&mut self, paras: Vec<Paragraph>) {
        let paras = std::cell::RefCell::new(paras.into_iter());
        self.para_change(&|p| {
            if let Some(new) = paras.borrow_mut().next() {
                *p = new;
            }
        });
    }

    /// Gives the selected text the formatting `to` has beside its own, a list for each paragraph.
    pub(super) fn swap_formats(&mut self, to: &[Vec<(RunProps, RunProps)>]) {
        let swap = |r: &mut RunProps, to: &[(RunProps, RunProps)]| {
            if let Some((_, new)) = to.iter().find(|(was, _)| was == r) {
                r.clone_from(new);
            }
        };
        if self.sel.is_collapsed() {
            return self.format(&|r| to.iter().for_each(|to| swap(r, to)));
        }
        let (from, end) = self.sel.ordered();
        let (from, end) = (from.clone(), end.clone());
        let root = self.blocks_mut(self.story);
        let mut splices = Vec::new();
        for (path, to) in pos::paras_between(root, &from.path, &end.path).iter().zip(to) {
            let len = pos::para(root, path).map_or(0, text::len);
            let a = if *path == from.path { from.offset } else { 0 };
            let b = if *path == end.path { end.offset } else { len };
            if a < b || len == 0 {
                splices.extend(edit::change_para(root, path, |p| text::format(p, a, b, &|r| swap(r, to))));
            }
        }
        self.record_formatting(splices);
    }

    /// Whether anything in the text has a style, or another style is based on it.
    pub(super) fn style_used(&self, id: &str) -> bool {
        word(&self.doc).is_some_and(|w| w.styles.styles.iter().any(|s| s.based_on.as_deref() == Some(id)))
            || self.stories().any(|story| uses(self.blocks(story), id) > 0)
    }
}

/// The most space Word puts between letters, in twentieths of a point.
pub(super) const MOST_SPACING: i64 = 31_680;

/// How many paragraphs and tables in some blocks have a style, on them or on text in them.
pub(super) fn uses(blocks: &[Block], id: &str) -> usize {
    let mut n = 0;
    for b in blocks {
        match b {
            Block::Paragraph(p) => n += usize::from(styles_in(p).any(|s| s == id)),
            Block::Table(t) => {
                n += usize::from(t.style.as_deref() == Some(id));
                for row in &t.rows {
                    for cell in &row.cells {
                        n += uses(&cell.blocks, id);
                    }
                }
            }
            Block::Raw { .. } => {}
        }
    }
    n
}

/// Takes styles off a paragraph and the text in it.
pub(super) fn take_styles(p: &mut Paragraph, gone: &dyn Fn(&str) -> bool) {
    let marks = p.mark.iter_mut().map(|m| &mut m.style);
    let runs = p.content.iter_mut().filter_map(|i| if let Inline::Text(r) = i { Some(&mut r.props.style) } else { None });
    for s in marks.chain(runs).chain([&mut p.props.style]) {
        if s.as_deref().is_some_and(gone) {
            *s = None;
        }
    }
}

/// Takes styles off all the paragraphs in some blocks.
pub(super) fn take_all(blocks: &mut [Block], gone: &dyn Fn(&str) -> bool) {
    for b in blocks {
        match b {
            Block::Paragraph(p) => take_styles(p, gone),
            Block::Table(t) => {
                if t.style.as_deref().is_some_and(gone) {
                    t.style = None;
                }
                for row in &mut t.rows {
                    for cell in &mut row.cells {
                        take_all(&mut cell.blocks, gone);
                    }
                }
            }
            Block::Raw { .. } => {}
        }
    }
}

/// What a style is based on.
pub(super) fn base_of(style: &Element) -> Option<&str> {
    style.child(ns::W, "basedOn").and_then(val)
}

/// The styles of a paragraph and the text in it.
pub(super) fn styles_in(p: &Paragraph) -> impl Iterator<Item = &str> {
    let mark = p.mark.iter().filter_map(|m| m.style.as_deref());
    p.props.style.as_deref().into_iter().chain(mark).chain(p.runs().filter_map(|r| r.props.style.as_deref()))
}

/// Takes markup a style has taken over out of what's at `path` in `origin`.
pub(super) fn take_markup(origin: &mut Origin, path: &[&str], taken: &[Element]) {
    let has = |e: &Element| taken.iter().any(|t| t.same_content(e));
    if !origin.get().and_then(|o| o.path(ns::W, path)).is_some_and(|e| e.elements().any(has)) {
        return;
    }
    let Some(mut root) = origin.get().cloned() else { return };
    let mut el = &mut root;
    for name in path {
        el = el.child_or_insert(ns::W, name);
    }
    el.children.retain(|n| !matches!(n, Node::Element(e) if has(e)));
    *origin = Origin::new(root);
}
