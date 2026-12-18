// Native text services address UTF-16 ranges. Word uses byte positions within a
// paragraph. Keep an IME's surrounding context local to the current paragraph.
use crate::File;
use crate::{Tab, Workspace};
use gpui::{Bounds, Context, EntityInputHandler, Pixels, Point, UTF16Selection, Window};
use office_engine::{
    pos::{self, Pos, Selection},
    text,
};
use std::ops::Range;
fn byte(s: &str, n: usize) -> usize {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > n {
            return i;
        }
    }
    s.len()
}
fn units(s: &str, n: usize) -> usize {
    s[..s.floor_char_boundary(n.min(s.len()))]
        .encode_utf16()
        .count()
}
impl Tab {
    fn paragraph(&self) -> Option<String> {
        pos::para(self.doc.current_blocks(), &self.doc.selection().focus.path)
            .map(|p| text::flat(p).text)
    }
    fn select_units(&mut self, r: Range<usize>) {
        if let Some(s) = self.paragraph() {
            let at = |n| Pos::new(self.doc.selection().focus.path.clone(), byte(&s, n) as u32);
            let sel = Selection {
                anchor: at(r.start),
                focus: at(r.end),
            };
            if &sel != self.doc.selection() {
                self.doc.set_selection(sel)
            }
        }
    }
    fn insert(
        &mut self,
        range: Option<Range<usize>>,
        value: &str,
        composing: bool,
        selected: Option<Range<usize>>,
    ) {
        if self.crop.is_some() {
            return;
        }
        self.stamp();
        let marked = self.marked.take();
        // A composition, from its first reading to what is committed, is one undo step.
        if composing && marked.is_none() {
            self.doc.begin_group()
        }
        if let Some(r) = range.or(marked.clone()) {
            self.select_units(r)
        }
        if value.is_empty() {
            if !self.doc.selection().is_collapsed() {
                self.doc.backspace(false)
            }
        } else {
            self.doc.insert_text(value)
        }
        if !composing && marked.is_some() {
            self.doc.end_group()
        }
        if composing && let Some(s) = self.paragraph() {
            let end = units(&s, self.doc.selection().focus.offset as usize);
            let start = end.saturating_sub(value.encode_utf16().count());
            self.marked = Some(start..end);
            if let Some(r) = selected {
                self.select_units(start + r.start..start + r.end)
            }
        }
    }
}
impl Tab {
    /// Leaves a composition where it stands, closing its undo step.
    pub fn end_composition(&mut self) {
        if self.marked.take().is_some() {
            self.doc.end_group()
        }
    }
}
impl EntityInputHandler for Workspace {
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        if let Some(text) = self.slide_text_for_range(&r, actual) {
            return text;
        }
        let s = self.tabs.get(self.active)?.word()?.paragraph()?;
        let a = byte(&s, r.start);
        let b = byte(&s, r.end);
        *actual = Some(units(&s, a)..units(&s, b));
        s.get(a..b).map(str::to_owned)
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        if let Some(sel) = self.slide_selected_range() {
            return sel;
        }
        let t = self.tabs.get(self.active)?.word()?;
        let s = t.paragraph()?;
        let sel = t.doc.selection();
        let (a, b) = sel.ordered();
        let to = |p: &Pos| units(&s, p.offset as usize);
        let range = if a.path == b.path {
            to(&a)..to(&b)
        } else {
            to(&sel.focus)..to(&sel.focus)
        };
        Some(UTF16Selection {
            range,
            reversed: sel.anchor > sel.focus,
        })
    }
    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.slide_set_selected_range(range.clone()) {
            w.notify_text_selection_changed(&self.focus);
            return cx.notify();
        }
        if let Some(t) = self.tabs.get_mut(self.active).and_then(File::word_mut) {
            t.select_units(range);
            w.notify_text_selection_changed(&self.focus);
            cx.notify()
        }
    }
    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        if let Some(n) = self.slide_text_length() {
            return n;
        }
        Some(
            self.tabs
                .get(self.active)?
                .word()?
                .paragraph()?
                .encode_utf16()
                .count(),
        )
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        if let Some(r) = self.slide_marked_range() {
            return r;
        }
        self.tabs.get(self.active)?.word()?.marked.clone()
    }
    fn unmark_text(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.slide_unmark() {
            w.notify_text_input_changed(&self.focus);
            return cx.notify();
        }
        if let Some(t) = self.tabs.get_mut(self.active).and_then(File::word_mut) {
            t.end_composition();
            w.notify_text_input_changed(&self.focus);
            cx.notify()
        }
    }
    fn replace_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        s: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.dialog.is_some() {
            return;
        }
        if self.slide_insert(r.clone(), s, false, None, w) {
            return self.text_input_changed(w, cx);
        }
        if let Some(t) = self.tabs.get_mut(self.active).and_then(File::word_mut) {
            t.insert(r, s, false, None);
            t.reveal(w);
            self.text_input_changed(w, cx)
        }
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        s: &str,
        sel: Option<Range<usize>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.dialog.is_some() {
            return;
        }
        if self.slide_insert(r.clone(), s, true, sel.clone(), w) {
            return self.text_input_changed(w, cx);
        }
        if let Some(t) = self.tabs.get_mut(self.active).and_then(File::word_mut) {
            t.insert(r, s, true, sel);
            t.reveal(w);
            self.text_input_changed(w, cx)
        }
    }
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if let Some(b) = self.slide_caret_bounds() {
            return b;
        }
        self.tabs.get(self.active)?.word()?.caret_rect
    }
    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

#[test]
fn replace_marked_text_after_surrogate_pair() {
    let mut t = Tab::blank();
    t.insert(None, "😀 ", false, None);
    t.insert(None, "ni", true, Some(2..2));
    assert_eq!(t.marked, Some(3..5));
    t.insert(None, "に", false, None);
    assert_eq!(t.paragraph().unwrap(), "😀 に");
    t.insert(Some(0..2), "A", false, None);
    assert_eq!(t.paragraph().unwrap(), "A に")
}

#[cfg(test)]
mod tests {
    use crate::document::Tab;
    use office_core::model::blocks_text;

    #[test]
    fn a_composition_is_one_undo_step() {
        let mut t = Tab::blank();
        t.doc.insert_text("a ");
        // Placing the caret ends the typing step, as a click would.
        let caret = t.doc.selection().clone();
        t.doc.set_selection(caret);
        for (s, composing) in [("n", true), ("ni", true), ("你", true), ("你好", false)] {
            t.insert(None, s, composing, None);
        }
        assert_eq!(blocks_text(t.doc.body()), "a 你好");
        assert!(t.marked.is_none());
        assert!(t.doc.undo());
        // No half-typed reading is left to undo through.
        assert_eq!(blocks_text(t.doc.body()), "a ");
        assert!(t.doc.redo());
        assert_eq!(blocks_text(t.doc.body()), "a 你好");
    }
}
