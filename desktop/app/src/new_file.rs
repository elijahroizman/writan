// Ctrl+N, as main's src/components/NewFile.tsx: the kinds with their
// extensions and number keys, a name, Cancel and Create. The file stays
// unsaved until it's saved, and the name is what Save suggests.
use super::settings::{Variant, btn, kind_icon, on};
use super::*;
use gpui_component::input::{Input, InputState};

/// What the picker remembers while it shows.
pub struct NewFile {
    pub index: usize,
    pub name: Entity<InputState>,
}

/// Main's kinds that can be created: id, name, extension and untitled name.
const KINDS: [(&str, &str, &str, &str); 6] = [
    ("docx", "Document", "docx", "Untitled Document"),
    ("pptx", "Presentation", "pptx", "Untitled Presentation"),
    ("xlsx", "Workbook", "xlsx", "Untitled Workbook"),
    ("md", "Markdown", "md", "Untitled Note"),
    ("txt", "Text file", "txt", "Untitled Text"),
    ("latex", "LaTeX document", "tex", "Untitled LaTeX"),
];

/// The file name a new file gets: the typed name, or the kind's untitled one.
/// A typed extension isn't doubled, and folders can't be named.
pub(crate) fn new_file_name(typed: &str, ext: &str, untitled: &str) -> String {
    let typed = typed.trim().replace(['/', '\\'], "-");
    let base = typed
        .strip_suffix(&format!(".{ext}"))
        .unwrap_or(&typed)
        .trim();
    let base = if base.is_empty() || base.chars().all(|c| c == '.') {
        untitled
    } else {
        base
    };
    format!("{base}.{ext}")
}

impl Workspace {
    fn new_kinds(&self) -> Vec<&'static (&'static str, &'static str, &'static str, &'static str)> {
        let latex = self.prefs.latex_on();
        KINDS.iter().filter(|k| k.0 != "latex" || latex).collect()
    }

    pub fn open_new_file(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.menu.clear();
        let name = cx.new(|cx| InputState::new(w, cx).placeholder(KINDS[0].3));
        self.new_file = Some(NewFile { index: 0, name });
        cx.notify()
    }

    fn close_new_file(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.new_file = None;
        self.focus_editor(w, cx);
        cx.notify()
    }

    fn new_file_pick(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let kinds = self.new_kinds();
        let Some(&&(_, _, ext, untitled)) = kinds.get(index) else {
            return;
        };
        let typed = self
            .new_file
            .as_ref()
            .map(|f| f.name.read(cx).value().to_string())
            .unwrap_or_default();
        self.new_file = None;
        self.create(&new_file_name(&typed, ext, untitled), w, cx);
    }

    fn new_file_select(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let kinds = self.new_kinds();
        let Some(f) = &mut self.new_file else { return };
        f.index = index % kinds.len().max(1);
        let untitled = kinds[f.index].3;
        f.name
            .update(cx, |s, cx| s.set_placeholder(untitled, w, cx));
        cx.notify()
    }

    /// Arrows choose, Enter creates, Esc closes, and the number beside a kind
    /// creates it while the name field doesn't have the focus. Nothing behind runs.
    pub fn new_file_key(
        &mut self,
        key: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(f) = &self.new_file else {
            return false;
        };
        let typing = f.name.read(cx).focus_handle(cx).is_focused(w);
        let count = self.new_kinds().len();
        let index = f.index;
        let plain = !key.modifiers.platform && !key.modifiers.control && !key.modifiers.alt;
        match key.key.as_str() {
            "escape" => self.close_new_file(w, cx),
            "down" => self.new_file_select(index + 1, w, cx),
            "up" => self.new_file_select(index + count - 1, w, cx),
            "enter" => self.new_file_pick(index, w, cx),
            k if !typing && plain => {
                if let Some(n) = k
                    .parse::<usize>()
                    .ok()
                    .filter(|n| (1..=count.min(9)).contains(n))
                {
                    self.new_file_pick(n - 1, w, cx)
                }
            }
            _ => return !typing,
        }
        true
    }

    pub fn new_file_layer(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let f = self.new_file.as_ref()?;
        let c = tc();
        let kinds = self.new_kinds();
        let mut list = col()
            .id("new-file-kinds")
            .gap(px(1.))
            .role(Role::ListBox)
            .aria_label("Kind");
        for (i, &&(id, name, ext, _)) in kinds.iter().enumerate() {
            let on = i == f.index;
            list = list.child(
                row()
                    .id(SharedString::from(format!("new-{id}")))
                    .role(Role::ListBoxOption)
                    .aria_label(name)
                    .aria_selected(on)
                    .h(px(34.))
                    .px(px(10.))
                    .gap(px(10.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .text_color(c.fg)
                    .when(on, |r| r.bg(c.selected))
                    .on_hover(cx.listener(move |this, hovered: &bool, w, cx| {
                        if *hovered && this.new_file.as_ref().is_some_and(|f| f.index != i) {
                            this.new_file_select(i, w, cx)
                        }
                    }))
                    .on_click(cx.listener(move |this, _, w, cx| this.new_file_pick(i, w, cx)))
                    .child(icon(kind_icon(id)).size(px(15.)).text_color(if on {
                        c.fg
                    } else {
                        c.fg_faint
                    }))
                    .child(name)
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(c.fg_faint)
                            .child(format!(".{ext}")),
                    )
                    .child(spacer())
                    .when(i < 9, |r| {
                        r.child(
                            div()
                                .text_size(px(12.))
                                .text_color(c.fg_faint)
                                .child((i + 1).to_string()),
                        )
                    }),
            );
        }
        let ext = kinds.get(f.index).map_or("", |k| k.2);
        let panel = col()
            .w(px(440.))
            .gap(px(6.))
            .p(px(8.))
            .rounded(px(12.))
            .bg(c.raised)
            .shadow_lg()
            .id("new-file")
            .role(Role::Dialog)
            .aria_label("New file")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                row()
                    .h(px(36.))
                    .pl(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(c.fg)
                            .child("New file"),
                    )
                    .child(
                        row()
                            .id("new-file-close")
                            .role(Role::Button)
                            .aria_label("Close (Esc)")
                            .size(px(28.))
                            .justify_center()
                            .rounded(px(7.))
                            .cursor_pointer()
                            .text_color(c.fg_muted)
                            .hover(|s| s.bg(c.hover))
                            .on_click(cx.listener(|this, _, w, cx| this.close_new_file(w, cx)))
                            .child(icon("X").size(px(15.))),
                    ),
            )
            .child(list)
            .child(
                row()
                    .h(px(34.))
                    .mt(px(4.))
                    .mx(px(2.))
                    .px(px(11.))
                    .gap(px(8.))
                    .rounded(px(7.))
                    .bg(c.hover)
                    .border_1()
                    .border_color(c.line)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.))
                            .child(Input::new(&f.name).appearance(false)),
                    )
                    .child(div().text_color(c.fg_faint).child(format!(".{ext}"))),
            )
            .child(
                row()
                    .justify_end()
                    .gap(px(6.))
                    .pt(px(8.))
                    .px(px(2.))
                    .pb(px(2.))
                    .child(btn(
                        "new-file-cancel",
                        "Cancel",
                        Variant::Quiet,
                        true,
                        cx,
                        on(|this, w, cx| this.close_new_file(w, cx)),
                    ))
                    .child(btn(
                        "new-file-create",
                        "Create",
                        Variant::Primary,
                        true,
                        cx,
                        on(|this, w, cx| {
                            let i = this.new_file.as_ref().map_or(0, |f| f.index);
                            this.new_file_pick(i, w, cx)
                        }),
                    )),
            );
        Some(
            div()
                .absolute()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .pt(px(72.))
                .px(px(16.))
                .bg(c.scrim.opacity(0.4))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, w, cx| this.close_new_file(w, cx)),
                )
                .child(panel)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::new_file_name;

    #[test]
    fn the_name_takes_the_kind_extension_once() {
        assert_eq!(
            new_file_name("", "docx", "Untitled Document"),
            "Untitled Document.docx"
        );
        assert_eq!(new_file_name("  Plan ", "docx", "x"), "Plan.docx");
        assert_eq!(new_file_name("Plan.docx", "docx", "x"), "Plan.docx");
        assert_eq!(new_file_name("Plan.md", "docx", "x"), "Plan.md.docx");
        assert_eq!(new_file_name("a/b", "md", "x"), "a-b.md");
        assert_eq!(
            new_file_name("..", "md", "Untitled Note"),
            "Untitled Note.md"
        );
    }
}
