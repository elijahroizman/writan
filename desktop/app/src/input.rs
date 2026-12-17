use crate::word_keys::{WordKey, word_key};
use crate::{document::Tab, paint::Host};
use gpui::*;
use office_word::view::Move;
impl Tab {
    /// Handles a key the editor owns. Answers false for keys left to text input.
    pub fn key(&mut self, key: &Keystroke, window: &Window, cx: &mut App) -> bool {
        // A modifier alone keeps the tip, so Ctrl can turn the pointer into a hand.
        if !matches!(
            key.key.as_str(),
            "control" | "shift" | "alt" | "platform" | "function"
        ) {
            self.hover = None;
            self.link_preview = None;
            self.history.tip = None;
            self.history.rest += 1;
        }
        // While cropping, Enter keeps the crop, Escape drops it, and typing waits.
        if self.crop.is_some() {
            self.crop_key(&key.key);
            return true;
        }
        // Any key closes the right-click menu, and Escape does nothing else.
        if self.menu.take().is_some() && key.key == "escape" {
            return true;
        }
        let Some(action) = word_key(key, crate::word_keys::MAC) else {
            return false;
        };
        self.stamp();
        let mut host = Host(window.text_system().clone());
        let v = &mut self.doc;
        let mut reveal = true;
        match action {
            WordKey::SelectAll => {
                self.clipboard("Select All", cx);
                return true;
            }
            WordKey::Copy => {
                self.clipboard("Copy", cx);
                return true;
            }
            WordKey::Cut => self.clipboard("Cut", cx),
            WordKey::Paste => self.clipboard("Paste", cx),
            WordKey::Undo => crate::commands::history(v, true),
            WordKey::Redo => crate::commands::history(v, false),
            WordKey::Toggle(t) => {
                v.toggle(t);
                reveal = false
            }
            WordKey::Backspace { word } => v.backspace(word),
            WordKey::DeleteToLineStart => {
                if v.selection().is_collapsed() {
                    v.move_caret(&mut host, Move::LineStart, true)
                }
                v.backspace(false)
            }
            WordKey::Delete { word } => v.delete_forward(word),
            WordKey::Enter => v.enter(),
            WordKey::LineBreak => v.line_break(),
            WordKey::PageBreak => v.page_break(),
            WordKey::Tab { shift } => v.tab(shift),
            WordKey::Escape => {
                let s = v.state();
                if s.header_footer.is_none() && s.note.is_none() {
                    return false;
                }
                v.exit_header_footer()
            }
            WordKey::Move(m, extend) => v.move_caret(&mut host, m, extend),
        }
        if reveal {
            self.reveal(window);
        }
        true
    }
    pub fn clipboard(&mut self, cmd: &str, cx: &mut App) {
        match cmd {
            "Select All" => self.doc.select_all(),
            "Cut" | "Copy" => {
                let (s, data) = if cmd == "Copy" {
                    self.doc.copy()
                } else {
                    self.doc.cut()
                };
                cx.write_to_clipboard(ClipboardItem::new_string_with_metadata(s, data))
            }
            "Paste" => {
                // A copied picture goes in as a picture, as on main.
                if let Some(item) = cx.read_from_clipboard()
                    && let Some(bytes) = item.entries().iter().find_map(|e| match e {
                        ClipboardEntry::Image(i) => Some(i.bytes.clone()),
                        _ => None,
                    })
                    && self.insert_picture(bytes).is_ok()
                {
                    return;
                }
                if let Some(item) = cx.read_from_clipboard()
                    && let Some(text) = item.text()
                {
                    self.doc.paste(&text, item.metadata().map(String::as_str))
                }
            }
            _ => {}
        }
    }
    pub fn reveal(&mut self, window: &Window) {
        let mut host = Host(window.text_system().clone());
        let v = &mut self.doc;
        v.layout(&mut host);
        if let Some((i, _, y, h)) = v.overlay(&mut host).caret {
            let top = 24. / self.zoom
                + v.page_sizes()
                    .iter()
                    .take(i)
                    .map(|(_, h)| h + 16. / self.zoom)
                    .sum::<f64>()
                + y;
            let height = f64::from(f32::from(window.viewport_size().height)) - 82.;
            if let Some(scroll) = crate::ui::word_focus::reveal_scroll(
                top,
                h,
                self.scroll,
                self.zoom,
                height,
                self.focus.typewriter,
            ) {
                self.scroll = scroll
            }
        }
    }
}
