// Keys and input methods in the presentation editor. Keys follow main's
// SlideCanvas.tsx: the word modifier is Alt on macOS and Ctrl elsewhere, and
// typed text arrives through the platform input handler so that dead keys
// and input methods work as they do in Word.
use super::*;
use crate::slides::SlideCmd;
use office_engine::pos::{Path, Pos, Selection};
use office_slides::view::SlidesView;
use std::ops::Range;

/// What a key does in the slide editor.
#[derive(Clone, Debug, PartialEq)]
pub enum KeyAction {
    Cmd(SlideCmd),
    Caret(&'static str, bool),
    Backspace(bool),
    DeleteForward(bool),
    Enter,
    LineBreak,
    Tab(bool),
    EndEdit,
    BeginEdit,
    Deselect,
    Nudge(f64, f64),
    /// Let the input handler insert the typed text.
    Type,
    None,
}

pub fn key_action(v: &SlidesView, k: &Keystroke, mac: bool) -> KeyAction {
    use KeyAction::*;
    let m = &k.modifiers;
    let primary = if mac { m.platform } else { m.control };
    let by_word = if mac { m.alt } else { m.control };
    let key = k.key.as_str();
    let editing = v.selection().editing.is_some();
    let picked = !v.selection().frames.is_empty();
    if primary {
        let cmd = match key {
            "c" => SlideCmd::Copy,
            "x" => SlideCmd::Cut,
            "v" => SlideCmd::Paste,
            "z" if m.shift => SlideCmd::Redo,
            "z" => SlideCmd::Undo,
            "y" => SlideCmd::Redo,
            "b" => SlideCmd::Bold,
            "i" => SlideCmd::Italic,
            "u" => SlideCmd::Underline,
            "d" => SlideCmd::Duplicate,
            "a" => SlideCmd::SelectAll,
            "m" => SlideCmd::NewSlide,
            "g" if m.shift => SlideCmd::Ungroup,
            "g" => SlideCmd::Group,
            _ if !editing => return None,
            "left" | "right" if mac => {
                return Caret(
                    if key == "left" {
                        "lineStart"
                    } else {
                        "lineEnd"
                    },
                    m.shift,
                );
            }
            "up" | "down" if mac => {
                return Caret(if key == "up" { "start" } else { "end" }, m.shift);
            }
            "left" | "right" if by_word => {
                return Caret(
                    if key == "left" {
                        "wordLeft"
                    } else {
                        "wordRight"
                    },
                    m.shift,
                );
            }
            "home" | "end" => return Caret(if key == "home" { "start" } else { "end" }, m.shift),
            "backspace" if by_word => return Backspace(true),
            "delete" if by_word => return DeleteForward(true),
            _ => return None,
        };
        return Cmd(cmd);
    }
    if editing {
        return match key {
            "escape" => EndEdit,
            "enter" if m.shift => LineBreak,
            "enter" => Enter,
            "tab" => Tab(m.shift),
            "backspace" => Backspace(by_word),
            "delete" => DeleteForward(by_word),
            "left" | "right" if by_word => Caret(
                if key == "left" {
                    "wordLeft"
                } else {
                    "wordRight"
                },
                m.shift,
            ),
            "left" | "right" | "up" | "down" => Caret(
                match key {
                    "left" => "left",
                    "right" => "right",
                    "up" => "up",
                    _ => "down",
                },
                m.shift,
            ),
            "home" => Caret("lineStart", m.shift),
            "end" => Caret("lineEnd", m.shift),
            _ => Type,
        };
    }
    match key {
        "pageup" => Cmd(SlideCmd::Previous),
        "pagedown" => Cmd(SlideCmd::Next),
        "delete" | "backspace" if picked => Cmd(SlideCmd::Delete),
        "escape" if picked => Deselect,
        "enter" | "f2" if v.selection().frames.len() == 1 => BeginEdit,
        "left" | "right" | "up" | "down" if picked => {
            let d = if m.shift { 10. } else { 1. };
            let (x, y) = match key {
                "left" => (-d, 0.),
                "right" => (d, 0.),
                "up" => (0., -d),
                _ => (0., d),
            };
            Nudge(x, y)
        }
        "left" | "up" => Cmd(SlideCmd::Previous),
        "right" | "down" => Cmd(SlideCmd::Next),
        "home" => Cmd(SlideCmd::Go(0)),
        "end" => Cmd(SlideCmd::Go(v.slides().len().saturating_sub(1))),
        _ if picked && v.selection().frames.len() == 1 && k.key_char.is_some() => Type,
        _ => None,
    }
}

/// Runs a key action that edits text or objects directly. Answers whether it
/// changed anything the window shows.
pub fn act(v: &mut SlidesView, host: &mut Host, a: &KeyAction) -> bool {
    use KeyAction::*;
    match a {
        Caret(to, extend) => v.move_caret(host, to, *extend),
        Backspace(word) => v.backspace(*word),
        DeleteForward(word) => v.delete_forward(*word),
        Enter => v.enter(),
        LineBreak => v.line_break(),
        Tab(shift) => v.tab(*shift),
        EndEdit => v.end_edit(),
        BeginEdit => {
            let id = v.selection().frames[0];
            v.begin_edit(host, id, Option::None);
        }
        Deselect => v.select_frames(vec![]),
        Nudge(x, y) => {
            let ids = v.selection().frames.clone();
            v.move_frames(host, &ids, *x, *y)
        }
        Cmd(_) | Type | None => return false,
    }
    true
}

impl Workspace {
    /// Handles a key in the slide editor. Answers whether it was used.
    pub fn slide_key(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return false;
        };
        // While cropping, Enter keeps the crop and Escape drops it.
        if n.slides.crop.is_some() {
            cx.stop_propagation();
            match k.key.as_str() {
                "enter" => self.slide_cmd(SlideCmd::CropDone, w, cx),
                "escape" => self.slide_cmd(SlideCmd::CropCancel, w, cx),
                _ => {}
            }
            return true;
        }
        if n.slides.spelling.menu.is_some() && k.key == "escape" {
            n.slides.spelling.menu = None;
            cx.stop_propagation();
            self.redraw(w, cx);
            return true;
        }
        if self.strip_key(k, w, cx) {
            return true;
        }
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return false;
        };
        let Model::Slides(v) = &mut n.model else {
            return false;
        };
        n.slides.context = None;
        let action = key_action(v, k, cfg!(target_os = "macos"));
        match action {
            KeyAction::None => false,
            KeyAction::Type => {
                // Typing on one picked object starts editing it. The input
                // handler then inserts the text.
                if v.selection().editing.is_none() {
                    let id = v.selection().frames[0];
                    v.begin_edit(&mut Host(w.text_system().clone()), id, None);
                }
                false
            }
            KeyAction::Cmd(cmd) => {
                self.slide_cmd(cmd, w, cx);
                cx.stop_propagation();
                true
            }
            a => {
                n.slides.marked = None;
                act(v, &mut Host(w.text_system().clone()), &a);
                cx.stop_propagation();
                self.text_input_changed(w, cx);
                true
            }
        }
    }
}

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

/// The paragraph being edited: frame, path and text.
pub fn paragraph(v: &SlidesView) -> Option<(u32, Path, String)> {
    let e = v.selection().editing.as_ref()?;
    v.slide_text()
        .into_iter()
        .find(|(id, path, _)| *id == e.frame && *path == e.sel.focus.path)
}
fn select_units(v: &mut SlidesView, r: Range<usize>) {
    if let Some((id, path, s)) = paragraph(v) {
        let at = |n| Pos::new(path.clone(), byte(&s, n) as u32);
        let sel = Selection {
            anchor: at(r.start),
            focus: at(r.end),
        };
        if v.selection().editing.as_ref().is_some_and(|e| e.sel != sel) {
            v.select_text(id, sel);
        }
    }
}

/// Input-method entry points for the slide editor. Each answers `None` when
/// the active tab is not a presentation, so Word's handler runs instead.
impl Workspace {
    fn slides_tab(&mut self) -> Option<&mut Native> {
        let n = self.tabs.get_mut(self.active).and_then(File::native)?;
        matches!(n.model, Model::Slides(_)).then_some(n)
    }
    fn slides_view(&mut self) -> Option<(&mut SlidesView, &mut crate::slides::SlideUi)> {
        let n = self.slides_tab()?;
        let Model::Slides(v) = &mut n.model else {
            return None;
        };
        Some((v, &mut n.slides))
    }
    pub fn slide_text_for_range(
        &mut self,
        r: &Range<usize>,
        actual: &mut Option<Range<usize>>,
    ) -> Option<Option<String>> {
        let (v, _) = self.slides_view()?;
        Some(paragraph(v).and_then(|(_, _, s)| {
            let (a, b) = (byte(&s, r.start), byte(&s, r.end));
            *actual = Some(units(&s, a)..units(&s, b));
            s.get(a..b).map(str::to_owned)
        }))
    }
    pub fn slide_selected_range(&mut self) -> Option<Option<UTF16Selection>> {
        let (v, _) = self.slides_view()?;
        Some((|| {
            let (_, _, s) = paragraph(v)?;
            let sel = &v.selection().editing.as_ref()?.sel;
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
        })())
    }
    pub fn slide_set_selected_range(&mut self, r: Range<usize>) -> bool {
        let Some((v, _)) = self.slides_view() else {
            return false;
        };
        select_units(v, r);
        true
    }
    pub fn slide_text_length(&mut self) -> Option<Option<usize>> {
        let (v, _) = self.slides_view()?;
        Some(paragraph(v).map(|(_, _, s)| s.encode_utf16().count()))
    }
    pub fn slide_marked_range(&self) -> Option<Option<Range<usize>>> {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return None;
        };
        matches!(n.model, Model::Slides(_)).then(|| n.slides.marked.clone())
    }
    pub fn slide_unmark(&mut self) -> bool {
        let Some((_, ui)) = self.slides_view() else {
            return false;
        };
        ui.marked = None;
        true
    }
    pub fn slide_caret_bounds(&self) -> Option<Option<Bounds<Pixels>>> {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return None;
        };
        matches!(n.model, Model::Slides(_)).then_some(n.slides.caret)
    }
    /// Inserts text from the input handler. Answers whether a slide tab took it.
    pub fn slide_insert(
        &mut self,
        range: Option<Range<usize>>,
        value: &str,
        composing: bool,
        selected: Option<Range<usize>>,
        w: &mut Window,
    ) -> bool {
        let host = &mut Host(w.text_system().clone());
        let Some((v, ui)) = self.slides_view() else {
            return false;
        };
        insert(v, ui, host, range, value, composing, selected);
        true
    }
}

pub fn insert(
    v: &mut SlidesView,
    ui: &mut crate::slides::SlideUi,
    host: &mut dyn office_engine::measure::Measurer,
    range: Option<Range<usize>>,
    value: &str,
    composing: bool,
    selected: Option<Range<usize>>,
) {
    if v.selection().editing.is_none() {
        let &[id] = v.selection().frames.as_slice() else {
            return;
        };
        if !v.begin_edit(host, id, None) {
            return;
        }
    }
    let marked = ui.marked.take();
    if let Some(r) = range.or(marked) {
        select_units(v, r)
    }
    if value.is_empty() {
        if v.selection()
            .editing
            .as_ref()
            .is_some_and(|e| !e.sel.is_collapsed())
        {
            v.backspace(false)
        }
    } else {
        v.insert_text(value)
    }
    if composing && let Some((_, _, s)) = paragraph(v) {
        let offset = v
            .selection()
            .editing
            .as_ref()
            .map_or(0, |e| e.sel.focus.offset);
        let end = units(&s, offset as usize);
        let start = end.saturating_sub(value.encode_utf16().count());
        ui.marked = Some(start..end);
        if let Some(r) = selected {
            select_units(v, start + r.start..start + r.end)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use office_engine::measure::FixedMeasurer;

    fn key(s: &'static str) -> Keystroke {
        Keystroke::parse(s).unwrap()
    }
    fn edited() -> (SlidesView, u32) {
        let mut v = SlidesView::blank();
        let id = v.insert_text_box();
        assert!(v.begin_edit(&mut FixedMeasurer::default(), id, None));
        v.insert_text("one two three");
        (v, id)
    }

    #[::core::prelude::v1::test]
    fn home_and_end_go_to_the_line_and_ctrl_to_the_story() {
        let (v, _) = edited();
        assert_eq!(
            key_action(&v, &key("home"), false),
            KeyAction::Caret("lineStart", false)
        );
        assert_eq!(
            key_action(&v, &key("shift-end"), false),
            KeyAction::Caret("lineEnd", true)
        );
        assert_eq!(
            key_action(&v, &key("ctrl-home"), false),
            KeyAction::Caret("start", false)
        );
        assert_eq!(
            key_action(&v, &key("cmd-up"), true),
            KeyAction::Caret("start", false)
        );
        assert_eq!(
            key_action(&v, &key("ctrl-left"), false),
            KeyAction::Caret("wordLeft", false)
        );
        assert_eq!(
            key_action(&v, &key("alt-right"), true),
            KeyAction::Caret("wordRight", false)
        );
        assert_eq!(
            key_action(&v, &key("ctrl-backspace"), false),
            KeyAction::Backspace(true)
        );
        assert_eq!(
            key_action(&v, &key("alt-backspace"), true),
            KeyAction::Backspace(true)
        );
        assert_eq!(key_action(&v, &key("tab"), false), KeyAction::Tab(false));
        assert_eq!(key_action(&v, &key("a"), false), KeyAction::Type);
    }

    #[::core::prelude::v1::test]
    fn word_keys_edit_by_word() {
        let (mut v, _) = edited();
        let host = &mut FixedMeasurer::default();
        v.backspace(true);
        assert_eq!(paragraph(&v).unwrap().2, "one two ");
        v.move_caret(host, "lineStart", false);
        v.move_caret(host, "wordRight", true);
        v.insert_text("1");
        assert!(paragraph(&v).unwrap().2.starts_with('1'));
    }

    #[::core::prelude::v1::test]
    fn objects_and_slides_keys() {
        let mut v = SlidesView::blank();
        assert_eq!(
            key_action(&v, &key("pagedown"), false),
            KeyAction::Cmd(SlideCmd::Next)
        );
        let last = v.slides().len() - 1;
        assert_eq!(
            key_action(&v, &key("end"), false),
            KeyAction::Cmd(SlideCmd::Go(last))
        );
        let id = v.insert_shape("rect");
        v.select_frames(vec![id]);
        assert_eq!(key_action(&v, &key("f2"), false), KeyAction::BeginEdit);
        assert_eq!(key_action(&v, &key("enter"), false), KeyAction::BeginEdit);
        assert_eq!(
            key_action(&v, &key("shift-left"), false),
            KeyAction::Nudge(-10., 0.)
        );
        assert_eq!(
            key_action(&v, &key("delete"), false),
            KeyAction::Cmd(SlideCmd::Delete)
        );
        let mut x = key("x");
        x.key_char = Some("x".into());
        assert_eq!(key_action(&v, &x, false), KeyAction::Type);
        assert_eq!(
            key_action(&v, &key("ctrl-g"), false),
            KeyAction::Cmd(SlideCmd::Group)
        );
    }

    #[::core::prelude::v1::test]
    fn input_method_composes_and_commits() {
        let (mut v, _) = edited();
        let mut ui = crate::slides::SlideUi::default();
        let host = &mut FixedMeasurer::default();
        // Compose "に" then "日本", then commit it.
        insert(&mut v, &mut ui, host, None, "に", true, None);
        assert_eq!(ui.marked, Some(13..14));
        insert(&mut v, &mut ui, host, None, "日本", true, Some(2..2));
        assert_eq!(ui.marked, Some(13..15));
        insert(&mut v, &mut ui, host, None, "日本", false, None);
        assert_eq!(ui.marked, None);
        assert_eq!(paragraph(&v).unwrap().2, "one two three日本");
        // Typing on a picked shape starts editing it.
        let mut v = SlidesView::blank();
        let id = v.insert_shape("rect");
        v.select_frames(vec![id]);
        insert(&mut v, &mut ui, host, None, "é", false, None);
        assert_eq!(paragraph(&v).unwrap().2, "é");
    }
}
