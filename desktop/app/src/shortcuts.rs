// The capture handler runs before editor bindings, including the old
// accelerator after a shortcut is moved. Leave text input and IME alone.
use super::*;
use std::collections::BTreeMap;
#[derive(Clone, Copy, PartialEq)]
enum Scope {
    Global,
    Word,
    Slides,
    Source,
    Text,
}
use self::Scope::*;
type Binding = (&'static str, &'static str, &'static str, Scope);
const KEYS: &[Binding] = &[
    ("Home", "New tab", "Ctrl+T", Global),
    ("New", "New file…", "Ctrl+N", Global),
    ("Open", "Open…", "Ctrl+O", Global),
    ("Open folder", "Open folder…", "", Global),
    ("Close folder", "Close folder", "", Global),
    ("Save", "Save", "Ctrl+S", Global),
    ("Save As", "Save as…", "Ctrl+Shift+S", Global),
    ("Reload", "Reload from disk", "Ctrl+R", Global),
    ("Recognize text", "Recognize text", "Ctrl+Alt+O", Global),
    ("Copy as Markdown", "Copy as Markdown", "", Global),
    ("Export Markdown", "Export Markdown", "", Global),
    ("Export PDF", "Export PDF", "", Global),
    (
        "Bundle open files to PDF",
        "Bundle open files to PDF",
        "",
        Global,
    ),
    ("Close", "Close tab", "Ctrl+W", Global),
    ("Reopen", "Reopen closed tab", "Ctrl+Shift+T", Global),
    ("Duplicate tab", "Duplicate tab", "Ctrl+Shift+D", Global),
    ("Version history", "Version history", "", Global),
    ("Share", "Share", "", Global),
    ("Ask an Agent…", "Ask an agent", "Ctrl+J", Global),
    ("Settings", "Settings", "Ctrl+,", Global),
    ("Focus mode", "Focus mode", "Ctrl+.", Global),
    ("Command palette", "Command palette", "Ctrl+K", Global),
    ("Find", "Find", "Ctrl+F", Global),
    ("Replace", "Replace", "Ctrl+H", Global),
    ("Toggle Folder", "Toggle folder", "Ctrl+Shift+E", Global),
    ("Outline", "Toggle left panel", "Ctrl+\\", Global),
    ("Inspector", "Toggle right panel", "Ctrl+Alt+\\", Global),
    ("Plus", "Zoom in", "Ctrl+=", Global),
    ("Minus", "Zoom out", "Ctrl+-", Global),
    ("Actual size", "Actual size", "Ctrl+0", Global),
    ("Full screen", "Full screen", "F11", Global),
    ("Read", "Read", "Ctrl+Alt+1", Source),
    (
        "Edit with preview",
        "Edit with preview",
        "Ctrl+Alt+2",
        Source,
    ),
    ("Edit source", "Edit source", "Ctrl+Alt+3", Source),
    ("Cycle view", "Cycle source and preview", "Ctrl+E", Source),
    ("Bold", "Bold", "Ctrl+B", Text),
    ("Italic", "Italic", "Ctrl+I", Text),
    ("Underline", "Underline", "Ctrl+U", Text),
    ("Link", "Insert link", "Ctrl+Shift+K", Word),
    // Main: Option+Command+A on macOS, Alt+Ctrl+M elsewhere.
    (
        "Comment",
        "Add comment",
        if cfg!(target_os = "macos") {
            "Ctrl+Alt+A"
        } else {
            "Ctrl+Alt+M"
        },
        Word,
    ),
    ("Header", "Edit header", "", Word),
    ("Footer", "Edit footer", "", Word),
    ("Equation", "Insert equation", "Alt+=", Word),
    ("Track", "Track changes", "", Word),
    ("Show markup", "Show tracked changes markup", "", Word),
    ("Typewriter", "Typewriter scrolling", "Ctrl+Alt+T", Word),
    ("Focus dim", "Dim other paragraphs in focus mode", "", Word),
    ("New slide", "New slide", "Ctrl+M", Slides),
    ("Duplicate", "Duplicate selection", "Ctrl+D", Slides),
    ("Group", "Group", "Ctrl+G", Slides),
    ("Ungroup", "Ungroup", "Ctrl+Shift+G", Slides),
    ("Front", "Bring to front", "Ctrl+Shift+F", Slides),
    ("Forward", "Bring forward", "Ctrl+Alt+Shift+F", Slides),
    ("Backward", "Send backward", "Ctrl+Alt+Shift+B", Slides),
    ("Back", "Send to back", "Ctrl+Shift+B", Slides),
    ("Notes", "Speaker notes", "", Slides),
    (
        "Play from this slide",
        "Present from this slide",
        "Ctrl+Enter",
        Slides,
    ),
    (
        "Play from start",
        "Present from start",
        "Ctrl+Shift+Enter",
        Slides,
    ),
    ("Equation", "Insert equation", "Alt+=", Slides),
];
fn id(b: &Binding) -> &'static str {
    match (b.0, b.3) {
        ("Equation", Slides) => "Slide equation",
        _ => b.0,
    }
}
type Keys = BTreeMap<String, String>;
fn assigned<'a>(prefs: &'a Keys, b: &Binding) -> &'a str {
    prefs.get(id(b)).map(String::as_str).unwrap_or(b.2)
}
fn shown(key: &str) -> String {
    if cfg!(target_os = "macos") {
        key.replace("Ctrl+", "⌘")
            .replace("Shift+", "⇧")
            .replace("Alt+", "⌥")
    } else {
        key.to_owned()
    }
}
fn applies(scope: Scope, editor: Scope) -> bool {
    scope == Global || scope == editor || (scope == Text && matches!(editor, Word | Slides))
}
fn conflict(prefs: &Keys, current: &Binding, key: &str) -> Option<&'static str> {
    if key.is_empty() {
        return None;
    }
    KEYS.iter()
        .find(|b| {
            id(b) != id(current)
                && (applies(b.3, current.3) || applies(current.3, b.3))
                && assigned(prefs, b) == key
        })
        .map(|b| b.1)
}
fn chord(k: &Keystroke) -> Option<String> {
    let m = k.modifiers;
    let primary = if cfg!(target_os = "macos") {
        m.platform
    } else {
        m.control
    };
    let function = k
        .key
        .strip_prefix('f')
        .and_then(|s| s.parse::<u8>().ok())
        .is_some_and(|n| (1..=24).contains(&n));
    if k.is_modifier_key()
        || (!primary && !m.alt && !function)
        || (cfg!(target_os = "macos") && m.control)
        || (!cfg!(target_os = "macos") && m.platform)
    {
        return None;
    }
    let mut key = String::new();
    if primary {
        key.push_str("Ctrl+")
    }
    if m.alt {
        key.push_str("Alt+")
    }
    if m.shift {
        key.push_str("Shift+")
    }
    if k.key == "enter" {
        key.push_str("Enter")
    } else {
        key.push_str(&k.key.to_uppercase())
    }
    Some(key)
}
pub fn hint(prefs: &Keys, cmd: &str) -> Option<String> {
    KEYS.iter()
        .find(|b| b.0 == cmd)
        .map(|b| shown(assigned(prefs, b)))
}
const TITLE: &str = "Keyboard shortcuts";
impl Workspace {
    pub fn shortcut_command(&mut self, cmd: &str, cx: &mut Context<Self>) {
        if self.settings.is_none() {
            self.menu = TITLE.into();
        }
        self.record_key = None;
        if cmd == "Reset all shortcuts" {
            self.prefs.shortcuts.clear();
            self.save_preferences();
            menus::install(cx, &self.prefs.shortcuts);
        } else if let Some(index) = cmd
            .strip_prefix("Record shortcut ")
            .and_then(|s| s.parse::<usize>().ok())
        {
            self.record_key = Some(index);
        } else if let Some(b) = cmd
            .strip_prefix("Restore shortcut ")
            .and_then(|s| s.parse::<usize>().ok())
            .and_then(|i| KEYS.get(i))
        {
            self.assign(b, b.2, cx);
        }
    }
    fn assign(&mut self, b: &Binding, key: &str, cx: &mut Context<Self>) {
        if let Some(other) = conflict(&self.prefs.shortcuts, b, key) {
            self.status = format!("{} is already assigned to {other}", shown(key));
            return;
        }
        if key == b.2 {
            self.prefs.shortcuts.remove(id(b));
        } else {
            self.prefs.shortcuts.insert(id(b).into(), key.into());
        }
        self.status.clear();
        self.record_key = None;
        self.save_preferences();
        menus::install(cx, &self.prefs.shortcuts);
    }
    pub fn shortcut_key(
        &mut self,
        key: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // Settings › Keyboard shortcuts records in place of the old dialog.
        let in_settings = self.settings.is_some();
        if self.menu == TITLE || (in_settings && self.record_key.is_some()) {
            if key.key == "escape" {
                if self.record_key.take().is_none() && !in_settings {
                    self.menu.clear();
                    self.focus_editor(w, cx);
                }
                self.status.clear();
            } else if let Some(binding) = self.record_key.and_then(|i| KEYS.get(i)) {
                if key.key == "backspace" || key.key == "delete" {
                    self.assign(binding, "", cx)
                } else if let Some(keys) = chord(key) {
                    if matches!(
                        keys.as_str(),
                        "Ctrl+C"
                            | "Ctrl+V"
                            | "Ctrl+X"
                            | "Ctrl+A"
                            | "Ctrl+Z"
                            | "Ctrl+Y"
                            | "Ctrl+Shift+Z"
                            | "Ctrl+Q"
                            | "Alt+F4"
                    ) {
                        self.status = "This shortcut is reserved for editing or the system".into();
                    } else {
                        self.assign(binding, &keys, cx)
                    }
                } else if !key.is_modifier_key() {
                    self.status = "Include a modifier or use a function key".into();
                }
            }
            cx.notify();
            return true;
        }
        // Nothing behind Settings runs from a shortcut.
        if in_settings {
            return false;
        }
        if self.find.as_ref().is_some_and(|bar| {
            bar.query.focus_handle(cx).is_focused(w)
                || bar.replacement.focus_handle(cx).is_focused(w)
        }) {
            return false;
        }
        let Some(keys) = chord(key) else { return false };
        let scope = match self.tabs.get(self.active) {
            Some(File::Word(_)) => Word,
            Some(File::Other(n)) => match n.model {
                Model::Source {
                    preview: Some(_), ..
                }
                | Model::Source {
                    typeset: Some(_), ..
                } => Source,
                Model::Slides(_) => Slides,
                _ => Global,
            },
            _ => Global,
        };
        let keys = if keys == "Ctrl++" || keys == "Ctrl+Shift+=" {
            "Ctrl+=".to_owned()
        } else {
            keys
        };
        let mut moved = false;
        for b in KEYS {
            if !applies(b.3, scope) {
                continue;
            }
            if assigned(&self.prefs.shortcuts, b) == keys {
                self.action(b.0, w, cx);
                return true;
            }
            moved |= keys == b.2;
        }
        moved
    }
    pub fn shortcuts(&self, body: Div, cx: &Context<Self>) -> Div {
        let mut rows = col().id("key-list").min_h_0().flex_1().overflow_y_scroll();
        let mut last = None;
        for (i, b) in KEYS.iter().enumerate() {
            if last != Some(b.3) {
                last = Some(b.3);
                rows = rows.child(
                    div()
                        .pt(px(12.))
                        .pb(px(4.))
                        .text_size(px(12.))
                        .text_color(tc().fg_faint)
                        .child(match b.3 {
                            Global => "Files, tabs and view",
                            Word => "Word",
                            Slides => "Presentations",
                            Source => "Markdown",
                            Text => "Documents and presentations",
                        }),
                );
            }
            let key = assigned(&self.prefs.shortcuts, b);
            let recording = self.record_key == Some(i);
            rows = rows.child(
                row()
                    .h(px(34.))
                    .flex_none()
                    .gap(px(8.))
                    .child(b.1)
                    .child(spacer())
                    .child(
                        button(format!("Record shortcut {i}"), cx)
                            .w(px(156.))
                            .justify_center()
                            .bg(if recording {
                                tc().accent_soft
                            } else {
                                tc().field
                            })
                            .child(if recording {
                                "Press keys…".to_owned()
                            } else if key.is_empty() {
                                "Add shortcut".to_owned()
                            } else {
                                shown(key)
                            }),
                    )
                    .child(div().w(px(58.)).when(key != b.2, |e| {
                        e.child(button(format!("Restore shortcut {i}"), cx).child("Reset"))
                    })),
            );
        }
        body.w(px(568.))
            .h(relative(0.78))
            .p(px(18.))
            .gap(px(10.))
            .child(
                row()
                    .child(
                        div()
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(TITLE),
                    )
                    .child(spacer())
                    .child(
                        button("Reset all shortcuts", cx)
                            .px(px(9.))
                            .child("Reset all"),
                    )
                    .child(button("Settings", cx).px(px(9.)).child("Done")),
            )
            .child(rows)
            .child(
                div()
                    .text_color(tc().fg_faint)
                    .child(if self.status.is_empty() {
                        "Select a shortcut to change it. Backspace clears it and Esc cancels."
                            .to_owned()
                    } else {
                        self.status.clone()
                    }),
            )
    }
}
#[cfg(test)]
mod tests {
    use super::{KEYS, Keys, Scope, applies, assigned, conflict, id};
    #[test]
    fn focus_mode_works_in_every_kind_of_file() {
        let b = KEYS.iter().find(|b| b.0 == "Focus mode").unwrap();
        for editor in [Scope::Word, Scope::Slides, Scope::Source, Scope::Global] {
            assert!(applies(b.3, editor));
        }
    }
    #[test]
    fn defaults_are_unique_in_each_editor_and_remapping_releases_the_old_key() {
        let mut keys = Keys::new();
        for b in KEYS {
            assert_eq!(KEYS.iter().filter(|x| id(x) == id(b)).count(), 1);
            assert_eq!(conflict(&keys, b, b.2), None);
        }
        let save = KEYS.iter().find(|b| b.0 == "Save").unwrap();
        assert_eq!(conflict(&keys, save, "Ctrl+G"), Some("Group"));
        keys.insert("Save".into(), "Ctrl+Alt+S".into());
        assert_eq!(assigned(&keys, save), "Ctrl+Alt+S");
        assert_eq!(conflict(&keys, &KEYS[0], "Ctrl+S"), None);
    }
}
