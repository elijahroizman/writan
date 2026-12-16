use crate::{document::Tab, paint::Host};
use gpui::*;
use office_word::view::{Move, Toggle};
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
    pub fn key(&mut self, key: &Keystroke, window: &Window, cx: &mut App) {
        let primary = key.modifiers.platform || key.modifiers.control;
        let shift = key.modifiers.shift;
        let mut host = Host(window.text_system().clone());
        let k = key.key.as_str();
        if primary
            && let Some(cmd) = match k {
                "a" => Some("Select All"),
                "c" => Some("Copy"),
                "x" => Some("Cut"),
                "v" => Some("Paste"),
                _ => None,
            }
        {
            self.clipboard(cmd, cx);
            self.reveal(window);
            return;
        }
        let v = &mut self.doc;
        match (primary, k) {
            (true, "z") if !shift => {
                crate::commands::history(v, true);
            }
            (true, "z" | "y") => {
                crate::commands::history(v, false);
            }
            (true, "b") => v.toggle(Toggle::Bold),
            (true, "i") => v.toggle(Toggle::Italic),
            (true, "u") => v.toggle(Toggle::Underline),
            (_, "backspace") => v.backspace(primary),
            (_, "delete") => v.delete_forward(primary),
            (_, "enter") if shift => v.line_break(),
            (_, "enter") => v.enter(),
            (_, "tab") => v.tab(shift),
            (_, "left" | "right" | "up" | "down" | "home" | "end" | "pageup" | "pagedown") => {
                let m = match k {
                    "left" if primary => Move::WordLeft,
                    "right" if primary => Move::WordRight,
                    "left" => Move::Left,
                    "right" => Move::Right,
                    "up" => Move::Up,
                    "down" => Move::Down,
                    "home" if primary => Move::DocStart,
                    "end" if primary => Move::DocEnd,
                    "home" => Move::LineStart,
                    "end" => Move::LineEnd,
                    "pageup" => Move::PageUp,
                    _ => Move::PageDown,
                };
                v.move_caret(&mut host, m, shift);
            }
            _ => {}
        }
        self.reveal(window);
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
