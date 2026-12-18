// The comment and reply boxes in the inspector, as main's Composer: a box
// several lines tall, the person's name first when none is set, Ctrl+Enter
// (Command+Enter on macOS) to post and Escape to cancel. A new comment keeps
// the text it was started on, so clicking into the box doesn't lose it.
use super::*;
use gpui_component::input::{Textarea, TextareaState};
use office_engine::pos::Selection as Sel;

/// A new comment on the text that was selected.
pub struct Draft {
    pub quote: String,
    pub selection: Sel,
    pub text: Entity<TextareaState>,
    pub name: Option<Entity<InputState>>,
}

/// The reply box of the active thread.
pub struct Reply {
    pub thread: String,
    pub text: Entity<TextareaState>,
    pub name: Option<Entity<InputState>>,
}

#[derive(Default)]
pub struct Composer {
    pub draft: Option<Draft>,
    pub reply: Option<Reply>,
}

/// Which box a key or button is for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Which {
    Draft,
    Reply,
}

impl Composer {
    fn fields(&self) -> Vec<FocusHandleSource<'_>> {
        let mut out = vec![];
        if let Some(d) = &self.draft {
            out.push(FocusHandleSource::Area(&d.text, Which::Draft));
            if let Some(n) = &d.name {
                out.push(FocusHandleSource::Line(n, Which::Draft));
            }
        }
        if let Some(r) = &self.reply {
            out.push(FocusHandleSource::Area(&r.text, Which::Reply));
            if let Some(n) = &r.name {
                out.push(FocusHandleSource::Line(n, Which::Reply));
            }
        }
        out
    }
    /// The box whose field has the keyboard.
    pub fn focused(&self, w: &Window, cx: &App) -> Option<Which> {
        self.fields().into_iter().find_map(|f| match f {
            FocusHandleSource::Area(e, b) => e.focus_handle(cx).is_focused(w).then_some(b),
            FocusHandleSource::Line(e, b) => e.focus_handle(cx).is_focused(w).then_some(b),
        })
    }
}

enum FocusHandleSource<'a> {
    Area(&'a Entity<TextareaState>, Which),
    Line(&'a Entity<InputState>, Which),
}

/// The name a comment is posted under: the one set, else the one typed. Empty when neither.
fn name_from(field: &Option<Entity<InputState>>, cx: &App) -> String {
    match field {
        Some(f) => f.read(cx).value().trim().to_owned(),
        None => crate::word_author::author(),
    }
}

/// A comment's quote as the draft card shows it: one line.
pub fn quote(text: &str) -> String {
    let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let mut out: String = line.trim().chars().take(120).collect();
    if line.trim().chars().count() > 120 || text.trim().lines().count() > 1 {
        out.push('…');
    }
    out
}

fn text_box(
    w: &mut Window,
    cx: &mut Context<Workspace>,
    placeholder: &'static str,
) -> Entity<TextareaState> {
    cx.new(|cx| {
        TextareaState::new(w, cx)
            .auto_grow(2, 8)
            .placeholder(placeholder)
    })
}

fn name_box(w: &mut Window, cx: &mut Context<Workspace>) -> Option<Entity<InputState>> {
    crate::word_author::author()
        .is_empty()
        .then(|| cx.new(|cx| InputState::new(w, cx).placeholder("Your name")))
}

impl Workspace {
    /// Whether a Word field owns the keyboard: the equation editor, or a
    /// comment box with the focus.
    pub fn word_field_open(&self, w: &Window, cx: &App) -> bool {
        self.tabs
            .get(self.active)
            .and_then(File::word)
            .is_some_and(|t| {
                t.equation.is_some()
                    || t.history.versions.is_some()
                    || t.composer.focused(w, cx).is_some()
            })
    }

    /// Ctrl+Enter and Escape for the equation editor and Word's comment boxes.
    pub fn word_field_key(
        &mut self,
        key: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.equation_key(key, w, cx) || self.versions_key(key, w, cx) {
            return true;
        }
        let Some(b) = self
            .tabs
            .get(self.active)
            .and_then(File::word)
            .and_then(|t| t.composer.focused(w, cx))
        else {
            return false;
        };
        let primary = if cfg!(target_os = "macos") {
            key.modifiers.platform
        } else {
            key.modifiers.control
        };
        match key.key.as_str() {
            "enter" if primary => self.post_comment(b, w, cx),
            "escape" => {
                if b == Which::Draft {
                    self.cancel_comment(w, cx)
                } else {
                    self.focus.focus(w, cx);
                    cx.notify()
                }
            }
            _ => return false,
        }
        true
    }

    /// What goes over the whole window: the equation editor, or Word's Version history.
    pub fn word_layer(&self, cx: &Context<Self>) -> Option<Div> {
        self.equation_layer(cx).or_else(|| self.versions_layer(cx))
    }

    /// Starts a comment on the selected text, in the inspector.
    pub fn begin_comment(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.get_mut(self.active).and_then(File::word_mut) else {
            return;
        };
        if !t.doc.state().has_selection {
            return;
        }
        let selection = t.doc.selection().clone();
        let (text, _) = t.doc.copy();
        let draft = Draft {
            quote: quote(&text),
            selection,
            text: text_box(w, cx, "Add a comment"),
            name: name_box(w, cx),
        };
        draft.text.focus_handle(cx).focus(w, cx);
        t.composer.draft = Some(draft);
        cx.notify()
    }

    pub fn cancel_comment(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.tabs.get_mut(self.active).and_then(File::word_mut) {
            t.composer.draft = None;
        }
        self.focus.focus(w, cx);
        self.redraw(w, cx)
    }

    /// Posts the comment or reply in box `b`.
    pub fn post_comment(&mut self, b: Which, w: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.get_mut(self.active).and_then(File::word_mut) else {
            return;
        };
        let (text, name) = match (b, &t.composer.draft, &t.composer.reply) {
            (Which::Draft, Some(d), _) => {
                (d.text.read(cx).value().to_string(), name_from(&d.name, cx))
            }
            (Which::Reply, _, Some(r)) => {
                (r.text.read(cx).value().to_string(), name_from(&r.name, cx))
            }
            _ => return,
        };
        // As on main, both the words and a name are needed.
        if text.trim().is_empty() || name.is_empty() {
            return;
        }
        if crate::word_author::author() != name
            && let Err(e) = crate::word_author::set_author(&name)
        {
            self.status = e.to_string();
        }
        t.stamp();
        let now = crate::word_author::now();
        let result = match b {
            Which::Draft => {
                let d = t.composer.draft.take().expect("draft");
                t.doc.set_selection(d.selection);
                crate::word_comments::add(&mut t.doc, &name, &now, &text).map(|id| {
                    t.active_comment = Some(id);
                })
            }
            Which::Reply => {
                let r = t.composer.reply.take().expect("reply");
                crate::word_comments::reply(&mut t.doc, &r.thread, &name, &now, &text).map(|_| ())
            }
        };
        match result {
            Ok(()) => {
                if b == Which::Draft {
                    self.focus.focus(w, cx);
                }
                self.sync_composer(w, cx);
                if b == Which::Reply
                    && let Some(r) = self
                        .tabs
                        .get(self.active)
                        .and_then(File::word)
                        .and_then(|t| t.composer.reply.as_ref())
                {
                    r.text.focus_handle(cx).focus(w, cx)
                }
            }
            Err(e) => self.status = e.to_string(),
        }
        self.text_input_changed(w, cx)
    }

    /// Keeps the reply box on the active open thread, as main shows it there.
    pub fn sync_composer(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.get_mut(self.active).and_then(File::word_mut) else {
            return;
        };
        let open = t.active_comment.clone().filter(|id| {
            crate::word_comments::threads(&t.doc)
                .iter()
                .any(|th| &th.root.id == id && !th.root.done)
        });
        match (&t.composer.reply, open) {
            (Some(r), Some(id)) if r.thread == id => {}
            (_, Some(id)) => {
                t.composer.reply = Some(Reply {
                    thread: id,
                    text: text_box(w, cx, "Reply"),
                    name: name_box(w, cx),
                })
            }
            (Some(_), None) => t.composer.reply = None,
            (None, None) => {}
        }
    }

    /// A box with its name field, text and buttons, as main's Composer.
    pub(super) fn composer_box(
        &self,
        b: Which,
        text: &Entity<TextareaState>,
        name: Option<&Entity<InputState>>,
        cx: &Context<Self>,
    ) -> Div {
        let ready = !text.read(cx).value().trim().is_empty()
            && name.is_none_or(|n| !n.read(cx).value().trim().is_empty());
        let label = if b == Which::Draft {
            "Comment"
        } else {
            "Reply"
        };
        let field = |d: Div| {
            d.rounded(px(7.))
                .border_1()
                .border_color(tc().line)
                .bg(tc().block)
        };
        col()
            .gap(px(6.))
            .when_some(name, |c, n| c.child(field(div()).child(Input::new(n))))
            .child(
                field(div()).child(
                    Textarea::new(text)
                        .appearance(false)
                        .bordered(false)
                        .px(px(8.))
                        .py(px(6.))
                        .text_size(px(13.)),
                ),
            )
            .child(
                row()
                    .gap(px(6.))
                    .child(
                        div()
                            .id(SharedString::from(format!("Post {label}")))
                            .px(px(12.))
                            .h(px(28.))
                            .flex()
                            .items_center()
                            .rounded(px(7.))
                            .map(|d| {
                                if ready {
                                    d.bg(tc().accent)
                                        .text_color(tc().accent_fg)
                                        .cursor_pointer()
                                } else {
                                    d.bg(tc().press).text_color(tc().fg_faint)
                                }
                            })
                            .child(label)
                            .on_click(cx.listener(move |a, _, w, cx| {
                                cx.stop_propagation();
                                a.post_comment(b, w, cx)
                            })),
                    )
                    .when(b == Which::Draft, |r| {
                        r.child(
                            div()
                                .id("Cancel comment")
                                .px(px(12.))
                                .h(px(28.))
                                .flex()
                                .items_center()
                                .rounded(px(7.))
                                .bg(tc().field)
                                .cursor_pointer()
                                .child("Cancel")
                                .on_click(cx.listener(|a, _, w, cx| a.cancel_comment(w, cx))),
                        )
                    }),
            )
    }

    /// The new comment's card: its quote and box.
    pub(super) fn draft_card(&self, t: &Tab, cx: &Context<Self>) -> Option<Div> {
        let d = t.composer.draft.as_ref()?;
        Some(
            col()
                .p(px(8.))
                .gap(px(6.))
                .rounded(px(9.))
                .border_1()
                .border_color(tc().accent)
                .child(
                    div()
                        .pl(px(6.))
                        .border_l_2()
                        .border_color(rgb(0xffc400))
                        .text_size(px(12.))
                        .text_color(tc().fg_faint)
                        .truncate()
                        .child(d.quote.clone()),
                )
                .child(self.composer_box(Which::Draft, &d.text, d.name.as_ref(), cx)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn a_quote_is_one_line() {
        assert_eq!(quote("plain words"), "plain words");
        assert_eq!(quote("\nfirst\nsecond"), "first…");
        assert_eq!(quote(&"x".repeat(130)).chars().count(), 121);
    }
}
