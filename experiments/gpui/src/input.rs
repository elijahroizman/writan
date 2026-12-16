use crate::{
    document::{Document, Tab},
    paint::{Host, cell_index},
};
use gpui::*;
use office_word::view::{Move, Toggle};

impl Tab {
    pub fn click(&mut self, event: &MouseDownEvent, b: Bounds<Pixels>, host: &mut Host) {
        let z = self.zoom;
        let width = f32::from(b.size.width) as f64 / z;
        let height = f32::from(b.size.height) as f64 / z;
        let mouse = event.position - b.origin;
        let x = f32::from(mouse.x) as f64 / z;
        let y = f32::from(mouse.y) as f64 / z;
        match &mut self.doc {
            Document::Word(v) => {
                let mut top = 18. - self.scroll;
                for (i, (w, h)) in v.page_sizes().into_iter().enumerate() {
                    if y >= top && y <= top + h {
                        v.click(
                            host,
                            i,
                            x - (width - w) / 2.,
                            y - top,
                            event.modifiers.shift,
                            event.click_count as u32,
                        );
                        break;
                    }
                    top += h + 18.;
                }
            }
            Document::Slides(v) => {
                let (w, h) = v.size();
                let (x, y) = (x - (width - w) / 2., y - (height - h) / 2.);
                v.end_edit();
                if let Some(id) = v.frame_at(host, x, y) {
                    v.begin_edit(host, id, Some((x, y)));
                }
            }
            Document::Sheet(v) => {
                let i = v.selection().sheet;
                let g = v.grid(i);
                let at = (
                    cell_index(g.rows, y + self.scroll, |r| g.y(r)),
                    cell_index(g.cols, x + self.left, |c| g.x(c)),
                );
                v.select(i, at, at);
            }
            _ => {}
        }
    }

    pub fn key(&mut self, key: &Keystroke, window: &Window, cx: &mut App) {
        let primary = key.modifiers.platform || key.modifiers.control;
        let shift = key.modifiers.shift;
        let mut host = Host(window.text_system().clone());
        let k = key.key.as_str();
        let text = if primary && k == "v" {
            cx.read_from_clipboard().and_then(|i| i.text())
        } else if primary {
            None
        } else {
            key.key_char
                .clone()
                .filter(|s| !s.chars().any(char::is_control))
        };
        let copy = |s: String, cx: &mut App| cx.write_to_clipboard(ClipboardItem::new_string(s));
        match &mut self.doc {
            Document::Word(v) => {
                match (primary, k) {
                    (true, "a") => v.select_all(),
                    (true, "z") if !shift => {
                        v.undo();
                    }
                    (true, "z" | "y") => {
                        v.redo();
                    }
                    (true, "b") => v.toggle(Toggle::Bold),
                    (true, "i") => v.toggle(Toggle::Italic),
                    (true, "u") => v.toggle(Toggle::Underline),
                    (true, "c") => copy(v.copy().0, cx),
                    (true, "x") => copy(v.cut().0, cx),
                    (true, "v") => {
                        if let Some(s) = text {
                            v.paste(&s, None)
                        }
                    }
                    (_, "backspace") => v.backspace(primary),
                    (_, "delete") => v.delete_forward(primary),
                    (_, "enter") if shift => v.line_break(),
                    (_, "enter") => v.enter(),
                    (_, "tab") => v.tab(shift),
                    (
                        _,
                        "left" | "right" | "up" | "down" | "home" | "end" | "pageup" | "pagedown",
                    ) => {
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
                    _ => {
                        if let Some(s) = text {
                            v.insert_text(&s)
                        }
                    }
                }
                v.layout(&mut host);
                if let Some((i, _, y, h)) = v.overlay(&mut host).caret {
                    let top = 18.
                        + v.page_sizes()
                            .iter()
                            .take(i)
                            .map(|(_, h)| h + 18.)
                            .sum::<f64>()
                        + y;
                    let view = (f32::from(window.viewport_size().height) as f64 - 138.) / self.zoom;
                    self.scroll = self.scroll.min(top - 8.).max(top + h + 8. - view).max(0.);
                }
            }
            Document::Slides(v) => match (primary, k) {
                (true, "z") if !shift => {
                    v.undo();
                }
                (true, "z" | "y") => {
                    v.redo();
                }
                (true, "a") => v.select_all_text(),
                (true, "c") => copy(v.copy_text(), cx),
                (_, "backspace") => v.backspace(primary),
                (_, "delete") => v.delete_forward(primary),
                (_, "escape") => v.end_edit(),
                (_, "enter") => v.enter(),
                (_, "left" | "right" | "up" | "down") => v.move_caret(&mut host, k, shift),
                _ => {
                    if let Some(s) = text {
                        v.insert_text(&s)
                    }
                }
            },
            Document::Sheet(v) => {
                let sel = v.selection();
                let i = sel.sheet;
                let at = sel.range().start;
                let (mut r, mut c) = sel.focus;
                match (primary, k) {
                    (true, "z") if !shift => {
                        v.undo();
                    }
                    (true, "z" | "y") => {
                        v.redo();
                    }
                    (true, "c") => copy(v.copy(i, sel.range(), None).0, cx),
                    (true, "v") => {
                        if let Some(t) = text {
                            v.paste(i, sel.range(), &t, None)
                        }
                    }
                    (_, "delete") => v.set_input(i, at, ""),
                    (_, "left" | "right" | "up" | "down" | "enter" | "tab") => {
                        let g = v.grid(i);
                        match k {
                            "left" => c = c.saturating_sub(1),
                            "up" => r = r.saturating_sub(1),
                            "right" | "tab" => c = (c + 1).min(g.cols.saturating_sub(1)),
                            _ => r = (r + 1).min(g.rows.saturating_sub(1)),
                        }
                        let size = window.viewport_size();
                        self.left = self
                            .left
                            .min(g.x(c))
                            .max(g.x(c + 1) - f32::from(size.width) as f64 / self.zoom);
                        self.scroll = self
                            .scroll
                            .min(g.y(r))
                            .max(g.y(r + 1) - (f32::from(size.height) as f64 - 138.) / self.zoom);
                        v.select(i, (r, c), (r, c));
                    }
                    _ => {
                        let mut value = v.cell_info(i, at).input;
                        if k == "backspace" {
                            value.pop();
                        } else if let Some(s) = text {
                            value.push_str(&s)
                        } else {
                            return;
                        }
                        v.set_input(i, at, &value);
                    }
                }
            }
            _ => {}
        }
    }
}
