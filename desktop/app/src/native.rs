use super::*;
pub use crate::slides::allowed_link;
use anyhow::{Result, bail};
use file::SourceMode;

impl Workspace {
    pub fn native_command(&mut self, cmd: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.tex_active() && self.tex_named(cmd, w, cx) {
            return;
        }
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
        if matches!(n.model, Model::Picture(_)) {
            if !self.picture_named(cmd, w, cx) && !self.page_named(cmd, w, cx) {
                self.status = "Action unavailable for this file".into();
                cx.notify();
            }
            return;
        }
        if let Model::Source {
            state,
            mode,
            preview,
            typeset,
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
                    preview.jump(crate::markdown::content_start(&source, offset), cx);
                }
                if *mode != SourceMode::Read {
                    state.update(cx, |e, cx| e.set_selected_range(offset..offset, cx));
                    state.focus_handle(cx).focus(w, cx);
                }
                cx.notify();
                return;
            }
            if *mode == SourceMode::Read && typeset.is_some() && matches!(cmd, "Undo" | "Redo") {
                // The source isn't on screen in PDF view: focus it, then undo once it's drawn.
                let editor = state.focus_handle(cx);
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
                    w.refresh();
                });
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
                // Reading, Find searches the preview. Replace needs the
                // source, so Read shows it beside the preview, as on main.
                "Find" if *mode != SourceMode::Edit && preview.is_some() => {
                    return self.open_find(false, w, cx);
                }
                "Find" | "Replace" => {
                    if *mode == SourceMode::Read {
                        *mode = SourceMode::Split;
                    }
                    let state = state.clone();
                    self.clear_find();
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
        if matches!(n.model, Model::Picture(_)) {
            if self.picture_key(k, w, cx) {
                cx.stop_propagation();
            }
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
            match key {
                "left" | "pageup" | "up" => "Previous",
                "right" | "pagedown" | "down" => "Next",
                _ => return,
            }
        };
        self.action(cmd, w, cx);
        cx.stop_propagation();
    }
}
impl Native {
    fn apply(&mut self, _name: &str, _text: &str, _by: &str) -> Result<()> {
        bail!("Unavailable command")
    }
    fn command(&mut self, cmd: &str, _cx: &mut App) -> Result<()> {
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
            Model::Picture(p) => p.command(cmd)?,
            Model::Slides(_) => bail!("Unavailable command"),
        }
        Ok(())
    }
}
