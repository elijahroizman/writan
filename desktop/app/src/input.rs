use crate::word_keys::{WordKey, word_key};
use crate::{document::Tab, paint::Host};
use gpui::*;
use office_word::view::Move;
impl Tab {
    pub fn pointer(
        &mut self,
        pos: Point<Pixels>,
        event: Option<&MouseDownEvent>,
        b: Bounds<Pixels>,
        host: &mut Host,
    ) {
        let z = self.zoom;
        let width = f32::from(b.size.width) as f64 / z;
        let mouse = pos - b.origin;
        let mut y = f32::from(mouse.y) as f64 / z + self.scroll - 24. / z;
        for (i, (w, h)) in self.doc.page_sizes().into_iter().enumerate() {
            if (0. ..=h).contains(&y) {
                let x = f32::from(mouse.x) as f64 / z - self.page_x(width, w);
                if let Some(e) = event {
                    if e.click_count != 2 || !self.doc.edit_note(host, i, x, y) {
                        self.doc
                            .click(host, i, x, y, e.modifiers.shift, e.click_count as u32);
                    }
                } else {
                    self.doc.drag(host, i, x, y)
                }
                break;
            }
            y -= h + 16. / self.zoom;
        }
    }
    /// Handles a key the editor owns. Answers false for keys left to text input.
    pub fn key(&mut self, key: &Keystroke, window: &Window, cx: &mut App) -> bool {
        let Some(action) = word_key(key, crate::word_keys::MAC) else {
            return false;
        };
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
            // Keep the same screen-space margins at every zoom level.
            let height = f64::from(f32::from(window.viewport_size().height)) - 82.;
            let y = (top - self.scroll) * self.zoom;
            if y < 24. {
                self.scroll = (top - 48. / self.zoom).max(0.);
            } else if y + h * self.zoom > height - 72. {
                self.scroll = (top + h + (96. - height) / self.zoom).max(0.);
            }
        }
    }
}
