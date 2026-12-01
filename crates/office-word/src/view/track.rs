//! Recording edits as tracked changes, the way Word's Track Changes does.
//!
//! With tracking on (the document's `w:trackRevisions` setting), an edit to the body is made as
//! usual and then marked: text typed or pasted is marked inserted, text deleted stays, marked
//! deleted, and a run whose formatting changes keeps its old formatting in a `w:rPrChange`.
//! Text the same author inserted and hasn't been accepted yet goes when it's deleted, as in
//! Word. Every mark is part of the edit's splices, so undo, redo and sharing carry them.

use office_core::formats::docx::{patch_run_props, RPR};
use office_core::model::{Block, Change, Inline, Origin, Paragraph, Tracked};
use office_core::xml::{ns, Element, Node};
use office_engine::edit::{self, Edit, Splice};
use office_engine::pos::{self, Path, Pos, Selection};
use office_engine::text;
use serde_json::json;

use super::{Dirty, StoryId, WordView};
use crate::word;

/// The author name used when the host hasn't said whose edits these are.
const ANONYMOUS: &str = "Author";

/// Markup that marks a place rather than holding content: kept where text is marked deleted.
fn is_marker(xml: &Element) -> bool {
    xml.in_ns(ns::W)
        && matches!(
            xml.local.as_str(),
            "bookmarkStart"
                | "bookmarkEnd"
                | "commentRangeStart"
                | "commentRangeEnd"
                | "proofErr"
                | "permStart"
                | "permEnd"
                | "moveFromRangeStart"
                | "moveFromRangeEnd"
                | "moveToRangeStart"
                | "moveToRangeEnd"
                | "del"
                | "moveFrom"
        )
}

/// A revision element for a change: `<w:ins w:id w:author w:date/>` and the like.
fn change_element(local: &str, c: &Change) -> Element {
    let mut el = Element::new(ns::W, local).with_attr(ns::W, "id", &c.id).with_attr(ns::W, "author", &c.author);
    if let Some(date) = &c.date {
        el.set_attr(ns::W, "date", date);
    }
    el
}

/// Deleted text in markup: `w:t` as `w:delText`, field codes as `w:delInstrText`.
fn as_deleted(mut el: Element) -> Element {
    fn walk(e: &mut Element) {
        if e.in_ns(ns::W) {
            match e.local.as_str() {
                "t" => e.local = "delText".into(),
                "instrText" => e.local = "delInstrText".into(),
                _ => {}
            }
        }
        for c in e.elements_mut() {
            walk(c);
        }
    }
    walk(&mut el);
    el
}

/// Raw markup marked deleted: a run (a field's code, a note's reference) inside `w:del`, and
/// another author's raw insertion with its content in a `w:del` inside it.
fn wrap_deleted(xml: &Element, c: &Change) -> Element {
    if xml.is(ns::W, "ins") {
        let mut ins = xml.clone();
        let mut del = change_element("del", c);
        del.children = std::mem::take(&mut ins.children)
            .into_iter()
            .map(|n| if let Node::Element(e) = n { Node::Element(as_deleted(e)) } else { n })
            .collect();
        ins.push(del);
        return ins;
    }
    change_element("del", c).with_child(as_deleted(xml.clone()))
}

/// Raw markup that can sit inside a `w:del`.
fn can_wrap(xml: &Element) -> bool {
    xml.in_ns(ns::W) && matches!(xml.local.as_str(), "r" | "ins" | "sdt" | "smartTag" | "customXml")
}

/// The change on a paragraph's mark: `("ins" | "del", change)`.
pub(crate) fn mark_change(p: &Paragraph) -> Option<(String, Change)> {
    let rpr = p.origin.get()?.child(ns::W, "pPr")?.child(ns::W, "rPr")?;
    let el = rpr.elements().find(|e| e.is(ns::W, "ins") || e.is(ns::W, "del"))?;
    Some((
        el.local.clone(),
        Change {
            id: el.attr_ns(ns::W, "id").unwrap_or("").to_string(),
            author: el.attr_ns(ns::W, "author").unwrap_or("").to_string(),
            date: el.attr_ns(ns::W, "date").map(str::to_string),
        },
    ))
}

/// Sets (or with `None`, clears) the change on a paragraph's mark.
pub(crate) fn set_mark_change(p: &mut Paragraph, change: Option<(&str, &Change)>) {
    let mut o = p.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "p"));
    let ppr = o.child_or_insert(ns::W, "pPr");
    if ppr.child(ns::W, "rPr").is_none() {
        ppr.place(Element::new(ns::W, "rPr"), office_core::formats::docx::PPR);
    }
    let rpr = ppr.child_mut(ns::W, "rPr").unwrap();
    rpr.remove_children(ns::W, "ins");
    rpr.remove_children(ns::W, "del");
    if let Some((local, c)) = change {
        rpr.place(change_element(local, c), RPR);
    }
    // The writer leaves the mark's properties alone while the model's say the same.
    p.mark = Some(p.mark.clone().unwrap_or_default());
    p.origin = Origin::new(o);
}

/// Joins neighboring runs that look the same and carry the same marks, around inlines `lo..=hi`.
fn join_around(p: &mut Paragraph, lo: usize, hi: usize) {
    let mut i = lo.saturating_sub(1);
    let mut hi = hi.min(p.content.len());
    while i + 1 < p.content.len() && i <= hi {
        let join = match (&p.content[i], &p.content[i + 1]) {
            // Text inserted in one change is one run, whatever runs it was typed into.
            (Inline::Text(a), Inline::Text(b)) => {
                a.props == b.props
                    && a.link == b.link
                    && a.tracked == b.tracked
                    && (a.origin.id() == b.origin.id() || (a.tracked.inserted.is_some() && a.tracked.deleted.is_none()))
            }
            _ => false,
        };
        if join {
            let Inline::Text(b) = p.content.remove(i + 1) else { unreachable!() };
            if let Inline::Text(a) = &mut p.content[i] {
                a.text.push_str(&b.text);
            }
            hi = hi.saturating_sub(1);
        } else {
            i += 1;
        }
    }
    p.content.retain(|x| !matches!(x, Inline::Text(r) if r.text.is_empty()));
}

/// Marks the text between two offsets inserted by `me`. Joining an insertion of the same author
/// right before or after it, it takes that one's change, so typing a word is one change.
fn insert_in_para(p: &mut Paragraph, a: u32, b: u32, me: &Change) {
    if a >= b {
        return;
    }
    let i = text::boundary(p, a);
    let j = text::boundary(p, b);
    let theirs = |k: usize| match p.content.get(k) {
        Some(Inline::Text(r)) if r.tracked.deleted.is_none() => r.tracked.inserted.clone().filter(|c| c.author == me.author),
        _ => None,
    };
    let change = i.checked_sub(1).and_then(theirs).or_else(|| theirs(j)).unwrap_or_else(|| me.clone());
    for inline in &mut p.content[i..j] {
        if let Inline::Text(r) = inline {
            r.tracked = Tracked { inserted: Some(change.clone()), deleted: None };
        }
    }
    join_around(p, i, j);
}

/// Marks the text between two offsets deleted by `me`. Text `me` inserted goes, as do objects
/// that can't be marked (pictures, breaks). Returns how many bytes went.
fn delete_in_para(p: &mut Paragraph, a: u32, b: u32, me: &Change) -> u32 {
    if a >= b {
        return 0;
    }
    let i = text::boundary(p, a);
    let mut end = text::boundary(p, b);
    let theirs = |k: usize| match p.content.get(k) {
        Some(Inline::Text(r)) => r.tracked.deleted.clone().filter(|c| c.author == me.author),
        _ => None,
    };
    let change = i.checked_sub(1).and_then(theirs).or_else(|| theirs(end)).unwrap_or_else(|| me.clone());
    let mut removed = 0;
    let mut k = i;
    while k < end {
        let n = text::inline_len(&p.content[k]);
        let goes = match &mut p.content[k] {
            Inline::Text(r) if r.tracked.deleted.is_some() => false,
            Inline::Text(r) if r.tracked.inserted.as_ref().is_some_and(|c| c.author == me.author) => true,
            Inline::Text(r) => {
                r.tracked.deleted = Some(change.clone());
                false
            }
            Inline::Raw { xml } if is_marker(xml) => false,
            Inline::Raw { xml } if xml.is(ns::W, "ins") && xml.attr_ns(ns::W, "author") == Some(me.author.as_str()) => true,
            Inline::Raw { xml } if can_wrap(xml) => {
                *xml = wrap_deleted(xml, &change);
                false
            }
            Inline::Raw { .. } | Inline::Image(_) | Inline::Break { .. } => true,
        };
        if goes {
            p.content.remove(k);
            end -= 1;
            removed += n;
        } else {
            k += 1;
        }
    }
    join_around(p, i, end);
    removed
}

/// Records a formatting change on each run of `new` whose formatting differs from what it was
/// in `old` (the same paragraph before), keeping the old formatting in `w:rPrChange`. A run
/// with a change recorded keeps the first; text `me` inserted needs none.
fn format_in_para(old: &Paragraph, new: &mut Paragraph, me: &Change, theme: &office_core::drawing::Theme) -> bool {
    let mut changed = false;
    let mut at = 0;
    for inline in &mut new.content {
        let n = text::inline_len(inline);
        if let Inline::Text(r) = inline {
            let before = text::props_at(old, at + 1);
            let own = r.tracked.inserted.as_ref().is_some_and(|c| c.author == me.author);
            let has = r.origin.get().and_then(|o| o.path(ns::W, &["rPr", "rPrChange"])).is_some();
            if n > 0 && before != r.props && !own && !has {
                let mut o = r.origin.get().cloned().filter(|o| o.is(ns::W, "r")).unwrap_or_else(|| Element::new(ns::W, "r"));
                let mut old_rpr = o.child(ns::W, "rPr").cloned().unwrap_or_else(|| Element::new(ns::W, "rPr"));
                patch_run_props(&before, &mut old_rpr, theme);
                if o.child(ns::W, "rPr").is_none() {
                    o.children.insert(0, Node::Element(Element::new(ns::W, "rPr")));
                }
                let mut now = o.child(ns::W, "rPr").cloned().unwrap();
                patch_run_props(&r.props, &mut now, theme);
                now.place(change_element("rPrChange", me).with_child(old_rpr), RPR);
                *o.child_mut(ns::W, "rPr").unwrap() = now;
                r.origin = Origin::new(o);
                changed = true;
            }
        }
        at += n;
    }
    changed
}

/// The highest revision id in use, counting marks in markup and on runs.
fn max_id(blocks: &[Block]) -> u64 {
    fn el(e: &Element, max: &mut u64) {
        let revision = e.in_ns(ns::W)
            && (matches!(e.local.as_str(), "ins" | "del" | "moveFrom" | "moveTo")
                || e.local.ends_with("Change")
                || e.local.ends_with("RangeStart"));
        if revision {
            if let Some(n) = e.attr_ns(ns::W, "id").and_then(|v| v.parse::<u64>().ok()) {
                *max = (*max).max(n);
            }
        }
        for c in e.elements() {
            el(c, max);
        }
    }
    fn origin(o: &Origin, max: &mut u64) {
        if let Some(e) = o.get() {
            el(e, max);
        }
    }
    fn walk(blocks: &[Block], max: &mut u64) {
        for b in blocks {
            match b {
                Block::Paragraph(p) => {
                    origin(&p.origin, max);
                    for i in &p.content {
                        match i {
                            Inline::Text(r) => {
                                for c in [&r.tracked.inserted, &r.tracked.deleted].into_iter().flatten() {
                                    if let Ok(n) = c.id.parse::<u64>() {
                                        *max = (*max).max(n);
                                    }
                                }
                                origin(&r.origin, max);
                            }
                            Inline::Raw { xml } => el(xml, max),
                            _ => {}
                        }
                    }
                }
                Block::Table(t) => {
                    origin(&t.origin, max);
                    for row in &t.rows {
                        origin(&row.origin, max);
                        for cell in &row.cells {
                            origin(&cell.origin, max);
                            walk(&cell.blocks, max);
                        }
                    }
                }
                Block::Raw { xml, .. } => el(xml, max),
            }
        }
    }
    let mut max = 0;
    walk(blocks, &mut max);
    max
}

impl WordView {
    /// Whether edits are recorded as tracked changes: the document's own setting.
    pub fn tracking(&self) -> bool {
        word(&self.doc).is_some_and(|w| w.track_revisions())
    }

    /// Turns recording tracked changes on or off. It's the document's setting: saved with it,
    /// and shared with the other copies.
    pub fn set_tracking(&mut self, on: bool) {
        if self.tracking() == on {
            return;
        }
        crate::word_mut(&mut self.doc).set_track_revisions(on);
        self.settings_changed = true;
        self.shared_extra(json!({ "track": on }));
    }

    /// Whose edits these are, for the tracked changes they make.
    pub fn set_author(&mut self, name: &str) {
        self.author = name.trim().to_string();
    }

    /// The time now (a W3C date-time), for the tracked changes edits make.
    pub fn set_now(&mut self, date: &str) {
        self.now = Some(date.to_string()).filter(|d| !d.is_empty());
    }

    /// Whether tracked changes show with their marks (Word's "All Markup"), or as the text
    /// would be with them all accepted ("No Markup").
    /// The color (`RRGGBB`) an author's tracked changes show in.
    pub fn author_color(&mut self, author: &str) -> &'static str {
        self.specs.author_color(author)
    }

    pub fn markup_shown(&self) -> bool {
        !self.specs.hide_markup
    }

    pub fn show_markup(&mut self, show: bool) {
        if self.specs.hide_markup != show {
            return;
        }
        self.specs.hide_markup = !show;
        self.specs.clear();
        self.dirty = Dirty::Full;
        self.stale = true;
        self.revision += 1;
    }

    /// Where the tracked change at `index` in [`WordView::revisions`] is: its text selected, or
    /// the caret at it (a paragraph mark's, a table's). Moves the caret to the body.
    pub fn select_revision(&mut self, index: usize) -> bool {
        let Some((_, Some(place))) = crate::revisions::list_placed(&self.doc).into_iter().nth(index) else { return false };
        if self.story != StoryId::Body {
            self.exit_header_footer();
        }
        let path = Path(place.path);
        self.set_selection(Selection { anchor: Pos::new(path.clone(), place.from), focus: Pos::new(path, place.to) });
        true
    }

    /// Edits are being recorded: tracking is on and the caret is in the body (the inspector
    /// lists the body's changes; headers, footers and notes are edited directly).
    pub(crate) fn recording(&self) -> bool {
        self.story == StoryId::Body && self.tracking()
    }

    fn author_name(&self) -> String {
        if self.author.is_empty() {
            ANONYMOUS.to_string()
        } else {
            self.author.clone()
        }
    }

    /// A new change by this copy's author, under an id no revision in the body has.
    ///
    /// The next id is kept between edits; a shared copy looks again each time, since the others
    /// add changes of their own.
    pub(crate) fn new_change(&self) -> Change {
        let id = match self.next_change_id.get() {
            0 => max_id(self.blocks(StoryId::Body)) + 1,
            _ if self.replica.is_some() => max_id(self.blocks(StoryId::Body)) + 1,
            n => n,
        };
        self.next_change_id.set(id + 1);
        Change { id: id.to_string(), author: self.author_name(), date: self.now.clone() }
    }

    /// Marks `sel` deleted instead of removing it. The caret goes to the start, or with
    /// `to_end`, past the deleted text (where Word types over a selection, and where Delete
    /// moves to).
    pub(crate) fn tracked_delete(&mut self, sel: &Selection, to_end: bool) -> Edit {
        let (from, to) = sel.ordered();
        if from == to {
            return Edit { splices: Vec::new(), selection: Some(Selection::caret(from)) };
        }
        let me = self.new_change();
        let mine = me.author.clone();
        let root = self.blocks_mut(StoryId::Body);
        let paths = pos::paras_between(root, &from.path, &to.path);
        let mut splices = Vec::new();
        let mut end = to.clone();
        for (k, path) in paths.iter().enumerate().rev() {
            let Some(len) = pos::para(root, path).map(text::len) else { continue };
            let last = k + 1 == paths.len();
            let a = if k == 0 { from.offset } else { 0 };
            let b = if last { to.offset } else { len };
            // The mark between this paragraph and the next goes too, when they're neighbors.
            let next = (!last).then(|| paths[k + 1].clone()).filter(|n| *n == path.sibling(path.block() + 1));
            let mut join = false;
            let mut removed = 0;
            if let Some(s) = edit::change_para(root, path, |p| {
                removed = delete_in_para(p, a, b, &me);
                if next.is_some() {
                    match mark_change(p) {
                        Some((kind, c)) if kind == "ins" && c.author == mine => join = true,
                        Some((kind, _)) if kind == "del" => {}
                        _ => set_mark_change(p, Some(("del", &me))),
                    }
                }
            }) {
                splices.push(s);
            }
            if last {
                end.offset = end.offset.saturating_sub(removed);
            }
            if let (true, Some(next)) = (join, next) {
                // A paragraph mark this author inserted goes: the paragraphs join, taking the
                // next one's mark and properties, as Word does.
                let (Some(p), Some(n)) = (pos::para(root, path).cloned(), pos::para(root, &next).cloned()) else { continue };
                let shift = text::len(&p);
                let mut joined = n;
                let mut content = p.content;
                let at = content.len();
                content.append(&mut joined.content);
                joined.content = content;
                join_around(&mut joined, at, at);
                splices.push(edit::replace(root, path.container(), path.block(), 2, vec![Block::Paragraph(joined)]));
                let level = path.0.len() - 1;
                if end.path == next {
                    end = Pos::new(path.clone(), end.offset + shift);
                } else if end.path.0.len() > level && end.path.0[..level] == path.0[..level] && end.path.0[level] > next.block() {
                    end.path.0[level] -= 1;
                }
            }
        }
        let at = if to_end { end } else { from };
        Edit { splices, selection: Some(Selection::caret(at)) }
    }

    /// Marks what an edit put in between `from` and `to` inserted: the text, and the paragraph
    /// marks of the paragraphs it ended.
    pub(crate) fn mark_inserted(&mut self, from: &Pos, to: &Pos) -> Vec<Splice> {
        if from >= to {
            return Vec::new();
        }
        let me = self.new_change();
        let root = self.blocks_mut(StoryId::Body);
        let paths = pos::paras_between(root, &from.path, &to.path);
        let mut splices = Vec::new();
        for (k, path) in paths.iter().enumerate() {
            let Some(len) = pos::para(root, path).map(text::len) else { continue };
            let last = k + 1 == paths.len();
            let a = if k == 0 { from.offset } else { 0 };
            let b = if last { to.offset } else { len };
            let ends = !last && paths[k + 1] == path.sibling(path.block() + 1);
            if let Some(s) = edit::change_para(root, path, |p| {
                insert_in_para(p, a, b, &me);
                if ends {
                    set_mark_change(p, Some(("ins", &me)));
                }
            }) {
                edit::push(&mut splices, s);
            }
        }
        splices
    }

    /// Records the formatting changes `splices` (from `edit::format_runs`) made, as more splices.
    pub(crate) fn mark_formatted(&mut self, splices: &[Splice]) -> Vec<Splice> {
        let me = self.new_change();
        let theme = self.doc.theme.clone().unwrap_or_else(office_core::drawing::Theme::office);
        let root = self.blocks_mut(StoryId::Body);
        let mut out = Vec::new();
        for s in splices {
            for (i, (old, new)) in s.removed.iter().zip(&s.inserted).enumerate() {
                let (Block::Paragraph(old), Block::Paragraph(_)) = (old, new) else { continue };
                let mut path = s.container.clone();
                path.push(s.index + i as u32);
                // Only the runs' markup changes, which comparing blocks doesn't see.
                let path = Path(path);
                if pos::para(root, &path).is_some_and(|p| format_in_para(old, &mut p.clone(), &me, &theme)) {
                    if let Some(splice) = edit::change_para(root, &path, |p| {
                        format_in_para(old, p, &me, &theme);
                    }) {
                        out.push(splice);
                    }
                }
            }
        }
        out
    }

    /// Copied text as it reads: tracked deletions left out and insertions as plain text.
    pub(crate) fn without_changes(blocks: &mut [Block]) {
        for b in blocks {
            match b {
                Block::Paragraph(p) => {
                    p.content.retain(|i| !matches!(i, Inline::Text(r) if r.tracked.deleted.is_some()));
                    p.content.retain(|i| !matches!(i, Inline::Raw { xml } if xml.is(ns::W, "del") || xml.is(ns::W, "moveFrom")));
                    for r in p.runs_mut() {
                        r.tracked = Tracked::default();
                    }
                }
                Block::Table(t) => t.rows.iter_mut().flat_map(|r| &mut r.cells).for_each(|c| Self::without_changes(&mut c.blocks)),
                Block::Raw { .. } => {}
            }
        }
    }

    /// Another copy turned tracking on or off.
    pub(crate) fn take_tracking(&mut self, on: bool) -> bool {
        if self.tracking() == on {
            return false;
        }
        crate::word_mut(&mut self.doc).set_track_revisions(on);
        self.settings_changed = true;
        true
    }
}
