use super::*;
pub use crate::slides::allowed_link;
use anyhow::{Result, bail};
use file::SourceMode;

impl Workspace {
    pub fn native_command(&mut self, cmd: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        if matches!(n.model, Model::Sheet(_)) {
            // Commands that do not apply to a workbook, such as Page break, do nothing.
            self.sheet_named(cmd, w, cx);
            return;
        }
        if matches!(&n.model, Model::Slides(_))
            && let Some(cmd) = crate::slides::SlideCmd::from_name(cmd)
        {
            return self.slide_cmd(cmd, w, cx);
        }
        if matches!(cmd, "Add text" | "Add initials" | "Date")
            && matches!(&n.model,Model::Picture(p) if p.pdf())
        {
            let value = if cmd == "Date" {
                time::OffsetDateTime::now_local()
                    .unwrap_or_else(|_| time::OffsetDateTime::now_utc())
                    .date()
                    .to_string()
            } else {
                String::new()
            };
            let state = cx.new(|cx| InputState::new(w, cx).default_value(value));
            state.focus_handle(cx).focus(w, cx);
            state.update(cx, |s, cx| s.select_all(w, cx));
            self.dialog = Some((cmd.into(), state, None));
            cx.notify();
            return;
        }
        if let Model::Source {
            state,
            mode,
            preview,
            ..
        } = &mut n.model
        {
            use gpui_component::input;
            if let Some(offset) = cmd
                .strip_prefix("Heading ")
                .and_then(|s| s.parse::<usize>().ok())
            {
                if *mode != SourceMode::Edit
                    && let Some(preview) = preview
                {
                    let source = state.read(cx).value();
                    let title = source.get(offset..).unwrap_or_default();
                    let content = title.trim_start().trim_start_matches('#').trim_start();
                    preview.jump(offset + title.len() - content.len(), cx);
                }
                if *mode != SourceMode::Read {
                    state.update(cx, |e, cx| e.set_selected_range(offset..offset, cx));
                    state.focus_handle(cx).focus(w, cx);
                }
                cx.notify();
                return;
            }
            if *mode == SourceMode::Read
                && let Some(preview) = preview
            {
                match cmd {
                    "Undo" | "Redo" => {
                        // Route history through the editor even while the preview
                        // is the only visible pane. Wait for its dispatch node.
                        let editor = state.focus_handle(cx);
                        let restore = self.focus.clone();
                        let undo = cmd == "Undo";
                        editor.focus(w, cx);
                        cx.notify();
                        w.on_next_frame(move |w, cx| {
                            if !editor.is_focused(w) {
                                return;
                            }
                            if undo {
                                editor.dispatch_action(&input::Undo, w, cx)
                            } else {
                                editor.dispatch_action(&input::Redo, w, cx)
                            }
                            restore.focus(w, cx);
                            w.refresh();
                        });
                        return;
                    }
                    "Copy" => {
                        let text = preview.view.read(cx).selected_text();
                        if !text.is_empty() {
                            cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                        }
                        return;
                    }
                    "Select All" => {
                        preview.view.update(cx, |v, cx| v.select_all(cx));
                        return;
                    }
                    "Cut" | "Paste" => return,
                    _ => {}
                }
            }
            match cmd {
                "Find" | "Replace" => {
                    *mode = SourceMode::Edit;
                    state.update(cx, |input, cx| input.open_search(cmd == "Replace", cx));
                    state.focus_handle(cx).focus(w, cx);
                    cx.notify();
                    return;
                }
                "Cut" | "Copy" | "Paste" | "Undo" | "Redo" | "Select All" => {
                    let action: &dyn Action = match cmd {
                        "Undo" => &input::Undo,
                        "Redo" => &input::Redo,
                        "Copy" => &input::Copy,
                        "Paste" => &input::Paste,
                        "Cut" => &input::Cut,
                        _ => &input::SelectAll,
                    };
                    let focus = state.focus_handle(cx);
                    focus.focus(w, cx);
                    focus.dispatch_action(action, w, cx);
                    return;
                }
                _ => {}
            }
        }
        if let Model::Picture(p) = &mut n.model
            && let Some(id) = cmd
                .strip_prefix("PDF field ")
                .and_then(|s| s.parse::<usize>().ok())
        {
            let Some(field) = p.fields.get(id) else {
                return;
            };
            if field.button {
                if let Err(e) = p.fill_field(id, "") {
                    self.status = e.to_string()
                }
            } else {
                let state = cx.new(|cx| InputState::new(w, cx).default_value(field.value.clone()));
                state.focus_handle(cx).focus(w, cx);
                state.update(cx, |s, cx| s.select_all(w, cx));
                self.dialog = Some((cmd.into(), state, None));
            }
            cx.notify();
            return;
        }
        if let Err(e) = n.command(cmd, cx) {
            self.status = e.to_string();
        } else {
            self.focus_editor(w, cx)
        }
        cx.notify()
    }

    pub fn native_apply(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.slide_apply(w, cx) {
            return;
        }
        let Some((name, a, b)) = &self.dialog else {
            return;
        };
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        let text = a.read(cx).value();
        let by = b.as_ref().map(|v| v.read(cx).value()).unwrap_or_default();
        if let Err(err) = n.apply(name, &text, &by) {
            self.status = err.to_string()
        } else {
            self.dialog = None;
            self.focus_editor(w, cx)
        }
        cx.notify()
    }
    pub fn native_key(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        if matches!(n.model, Model::Sheet(_)) {
            return self.sheet_key(k, w, cx);
        }
        if let Model::Source { mode, .. } = &n.model {
            if *mode == SourceMode::Read && (k.modifiers.control || k.modifiers.platform) {
                let command = match k.key.as_str() {
                    "z" if k.modifiers.shift => "Redo",
                    "z" => "Undo",
                    "y" => "Redo",
                    "c" => "Copy",
                    "a" => "Select All",
                    _ => return,
                };
                self.native_command(command, w, cx)
            }
            return;
        }
        if matches!(n.model, Model::Slides(_)) {
            self.slide_key(k, w, cx);
            return;
        }
        let key = k.key.as_str();
        let primary = k.modifiers.platform || k.modifiers.control;
        let cmd = if primary {
            match key {
                "c" => "Copy",
                "x" => "Cut",
                "v" => "Paste",
                "z" if k.modifiers.shift => "Redo",
                "z" => "Undo",
                "y" => "Redo",
                "b" => "Bold",
                "i" => "Italic",
                "u" => "Underline",
                "d" => "Duplicate",
                "a" => "Select All",
                _ => return,
            }
        } else {
            match &mut n.model {
                Model::Picture(p) if p.pdf() && key == "escape" => "Pointer",
                Model::Picture(p) if p.pdf() && !n.fit && matches!(key, "up" | "down") => {
                    if let Some(pages) = &n.pages {
                        pages
                            .list
                            .scroll_by(px(if key == "up" { -48. } else { 48. }));
                        crate::pages::Pages::after_scroll(cx.entity().downgrade(), p.generation, w);
                        cx.notify();
                        cx.stop_propagation();
                    }
                    return;
                }
                _ => match key {
                    "left" | "pageup" | "up" => "Previous",
                    "right" | "pagedown" | "down" => "Next",
                    _ => return,
                },
            }
        };
        self.action(cmd, w, cx);
        cx.stop_propagation();
    }
}
impl Native {
    fn apply(&mut self, name: &str, text: &str, _by: &str) -> Result<()> {
        match &mut self.model {
            Model::Picture(p) if matches!(name, "Add text" | "Add initials" | "Date") => {
                anyhow::ensure!(
                    !text.trim().is_empty() && text.chars().count() <= 256,
                    "Enter up to 256 characters"
                );
                crate::forms::latin_hex(text)?;
                p.tool = match name {
                    "Date" => annotation::Tool::Date,
                    "Add initials" => annotation::Tool::Initials,
                    _ => annotation::Tool::Text,
                };
                p.pending = Some(annotation::Mark::Text(text.into()));
            }
            Model::Picture(p) if name.starts_with("PDF field ") => {
                p.fill_field(name[10..].parse()?, text)?
            }
            _ => bail!("Unavailable command"),
        }
        Ok(())
    }
    fn command(&mut self, cmd: &str, cx: &mut App) -> Result<()> {
        match cmd {
            "Plus" | "Minus" if matches!(self.model, Model::Slides(_)) => {
                crate::slides_canvas::zoom_step(self, cmd == "Plus");
                return Ok(());
            }
            "Plus" | "Minus" => {
                self.fit = false;
                self.zoom = (self.zoom + if cmd == "Plus" { 0.1 } else { -0.1 }).clamp(0.1, 4.);
                return Ok(());
            }
            "Fit" | "Actual size" if cmd == "Fit" || matches!(self.model, Model::Slides(_)) => {
                self.fit = true;
                self.zoom = 1.;
                self.offset = (0., 0.);
                return Ok(());
            }
            _ => {}
        }
        match &mut self.model {
            Model::Source {
                mode,
                preview: Some(_),
                ..
            } => match cmd {
                "Cycle view" => {
                    *mode = match *mode {
                        SourceMode::Read => SourceMode::Split,
                        SourceMode::Split => SourceMode::Edit,
                        SourceMode::Edit => SourceMode::Read,
                    }
                }
                "Read" => *mode = SourceMode::Read,
                "Edit with preview" => *mode = SourceMode::Split,
                "Edit source" => *mode = SourceMode::Edit,
                _ => bail!("Use the editor keyboard shortcut"),
            },
            Model::Source { .. } => bail!("This view is available for Markdown files"),
            Model::Sheet(_) => bail!("Unavailable command"),
            Model::Picture(p) => {
                if cmd == "Copy" && p.pdf() {
                    if let Some(s) = &p.selection
                        && !s.selected().is_empty()
                    {
                        cx.write_to_clipboard(ClipboardItem::new_string(s.selected().into()));
                    }
                } else if cmd == "Select All" && p.pdf() {
                    p.command("Pointer")?;
                    if let Some(s) = p.text_layer() {
                        s.all()
                    }
                } else if let Some(i) = cmd.strip_prefix("Page ") {
                    p.go(i.parse()?)?
                } else {
                    p.command(cmd)?
                }
            }
            Model::Slides(_) => bail!("Unavailable command"),
        }
        Ok(())
    }
}
