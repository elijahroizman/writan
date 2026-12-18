// Questions and alerts drawn in the window, as main's src/lib/dialogs.ts and
// components/Dialogs.tsx draw them, so they look the same on macOS, Windows
// and Linux instead of using the system's message boxes. One shows at a time;
// the rest wait their turn. Enter presses the primary button unless it is
// also a danger button, Escape and a click outside give the cancel answer,
// and Tab moves between the buttons.
use crate::{icons::icon, theme};
use gpui::{
    AnyElement, App, AppContext as _, FocusHandle, FontWeight, Global, KeyDownEvent, PromptButton,
    PromptHandle, PromptLevel, PromptResponse, Render, RenderablePromptHandle, Role, SharedString,
    Window, div, prelude::*, px, relative, rgb,
};
use std::{collections::VecDeque, rc::Rc};
use tokio::sync::oneshot;

/// What a dialog's buttons and keys call with the chosen answer.
type OnAnswer = Rc<dyn Fn(usize, &mut Window, &mut App)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub label: SharedString,
    /// Enter presses it, unless it is also `danger`.
    pub primary: bool,
    /// Throws something away: drawn red, and never where focus starts.
    pub danger: bool,
}

/// A question: its title, an optional message and its buttons, in the order
/// they are drawn. `cancel` is what Escape or a click outside answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub kind: Kind,
    pub title: String,
    pub message: Option<String>,
    pub choices: Vec<Choice>,
    pub cancel: usize,
}

impl Ask {
    fn new(kind: Kind, title: impl Into<String>) -> Self {
        Self {
            kind,
            title: title.into(),
            message: None,
            choices: vec![],
            cancel: 0,
        }
    }
    pub fn info(title: impl Into<String>) -> Self {
        Self::new(Kind::Info, title)
    }
    pub fn warning(title: impl Into<String>) -> Self {
        Self::new(Kind::Warning, title)
    }
    pub fn error(title: impl Into<String>) -> Self {
        Self::new(Kind::Error, title)
    }
    pub fn message(mut self, message: impl Into<String>) -> Self {
        self.message = Some(message.into());
        self
    }
    fn push(mut self, label: &str, primary: bool, danger: bool) -> Self {
        self.choices.push(Choice {
            label: SharedString::from(label.to_owned()),
            primary,
            danger,
        });
        self
    }
    /// A plain button.
    pub fn button(self, label: &str) -> Self {
        self.push(label, false, false)
    }
    /// The button the dialog leads to: Enter presses it.
    pub fn primary(self, label: &str) -> Self {
        self.push(label, true, false)
    }
    /// A button that throws something away, drawn red.
    pub fn danger(self, label: &str) -> Self {
        self.push(label, false, true)
    }
    /// The highlighted button that throws something away. Enter doesn't press
    /// it and focus starts elsewhere, so Enter can't lose work by accident.
    pub fn primary_danger(self, label: &str) -> Self {
        self.push(label, true, true)
    }
    /// A plain button that Escape and a click outside answer.
    pub fn cancel(mut self, label: &str) -> Self {
        self.cancel = self.choices.len();
        self.push(label, false, false)
    }

    /// main's `confirmDialog`: Cancel, then `ok`, which is primary and red
    /// when `danger`. Answers 1 for `ok`.
    pub fn confirm(
        title: impl Into<String>,
        message: Option<&str>,
        ok: &str,
        danger: bool,
    ) -> Self {
        let mut ask = Ask::warning(title).cancel("Cancel");
        ask = if danger {
            ask.primary_danger(ok)
        } else {
            ask.primary(ok)
        };
        ask.message = message.map(str::to_owned);
        ask
    }
    /// main's `askSaveChanges`: 0 is Don't Save, 1 Cancel and 2 Save.
    pub fn save_changes(name: &str) -> Self {
        Ask::warning(format!(
            "Do you want to save the changes you made to \u{201c}{name}\u{201d}?"
        ))
        .message("Your changes will be lost if you don\u{2019}t save them.")
        .danger("Don\u{2019}t Save")
        .cancel("Cancel")
        .primary("Save")
    }
    /// main's `showMessage`: one OK button.
    pub fn notice(title: impl Into<String>, message: Option<&str>) -> Self {
        let mut ask = Ask::info(title).cancel("OK");
        ask.choices[0].primary = true;
        ask.message = message.map(str::to_owned);
        ask
    }

    /// The button focus starts on: the primary one unless it's a danger
    /// button, then the first that isn't one, then the first.
    pub fn start(&self) -> usize {
        self.choices
            .iter()
            .position(|c| c.primary && !c.danger)
            .or_else(|| self.choices.iter().position(|c| !c.danger))
            .unwrap_or(0)
    }
    /// What Enter answers with nothing focused: the primary button that
    /// isn't a danger button.
    pub fn enter(&self) -> Option<usize> {
        self.choices.iter().position(|c| c.primary && !c.danger)
    }
}

struct Request {
    id: u64,
    ask: Ask,
    buttons: Vec<FocusHandle>,
    reply: Option<oneshot::Sender<usize>>,
    /// What had focus when the dialog opened, for when it closes.
    restore: Option<FocusHandle>,
}

#[derive(Default)]
struct Dialogs {
    queue: VecDeque<Request>,
    next: u64,
}
impl Global for Dialogs {}

/// Asks `ask` once the dialogs before it are answered. The answer is the
/// index of the chosen button, or `ask.cancel` if the window closes first.
pub fn ask(ask: Ask, window: &mut Window, cx: &mut App) -> impl Future<Output = usize> + use<> {
    let cancel = ask.cancel;
    let (tx, rx) = oneshot::channel();
    let buttons = ask.choices.iter().map(|_| cx.focus_handle()).collect();
    let restore = window.focused(cx);
    let dialogs = cx.default_global::<Dialogs>();
    dialogs.next += 1;
    let first = dialogs.queue.is_empty();
    dialogs.queue.push_back(Request {
        id: dialogs.next,
        ask,
        buttons,
        reply: Some(tx),
        restore,
    });
    if first {
        focus_first(window, cx);
    }
    window.refresh();
    async move { rx.await.unwrap_or(cancel) }
}

impl crate::Workspace {
    /// Asks `question`, then hands its answer to `then`.
    pub fn ask(
        &mut self,
        question: Ask,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
        then: impl FnOnce(&mut Self, usize, &mut Window, &mut gpui::Context<Self>) + 'static,
    ) {
        let answer = ask(question, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let value = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                then(this, value, window, cx);
                cx.notify()
            });
        })
        .detach()
    }
}

/// Whether a dialog is showing, so the window behind takes no keys.
pub fn open(cx: &App) -> bool {
    cx.try_global::<Dialogs>()
        .is_some_and(|d| !d.queue.is_empty())
}

fn focus_first(window: &mut Window, cx: &mut App) {
    let handle = cx
        .try_global::<Dialogs>()
        .and_then(|d| d.queue.front())
        .and_then(|r| r.buttons.get(r.ask.start()).cloned());
    if let Some(handle) = handle {
        window.focus(&handle, cx)
    }
}

fn answer(id: u64, value: usize, window: &mut Window, cx: &mut App) {
    let dialogs = cx.default_global::<Dialogs>();
    if dialogs.queue.front().is_none_or(|r| r.id != id) {
        return;
    }
    let mut done = dialogs.queue.pop_front().unwrap();
    let more = !dialogs.queue.is_empty();
    if let Some(reply) = done.reply.take() {
        let _ = reply.send(value);
    }
    if more {
        focus_first(window, cx)
    } else if let Some(handle) = done.restore {
        window.focus(&handle, cx)
    }
    window.refresh();
}

/// The dialog on top, drawn over the whole window, if one is waiting.
pub fn layer(window: &Window, cx: &App) -> Option<AnyElement> {
    let request = cx.try_global::<Dialogs>()?.queue.front()?;
    let id = request.id;
    let ask = request.ask.clone();
    let buttons = request.buttons.clone();
    let on_answer: OnAnswer = Rc::new(move |value, window, cx| answer(id, value, window, cx));
    Some(draw(
        id as usize,
        &ask,
        &buttons,
        on_answer,
        window.viewport_size().height,
    ))
}

/// What a key does in a dialog: the answer it gives, or the button focus
/// moves to.
#[derive(Debug, PartialEq, Eq)]
enum KeyEffect {
    Answer(usize),
    Focus(usize),
    Nothing,
}

fn key_effect(ask: &Ask, key: &str, shift: bool, focused: Option<usize>) -> KeyEffect {
    let count = ask.choices.len();
    match key {
        "escape" => KeyEffect::Answer(ask.cancel),
        "enter" | "space" => {
            match focused.or_else(|| (key == "enter").then(|| ask.enter()).flatten()) {
                Some(i) => KeyEffect::Answer(i),
                None => KeyEffect::Nothing,
            }
        }
        "tab" if count > 0 => {
            let at = focused.unwrap_or(ask.start());
            KeyEffect::Focus(if shift {
                (at + count - 1) % count
            } else {
                (at + 1) % count
            })
        }
        "left" | "right" if count > 0 => {
            let at = focused.unwrap_or(ask.start());
            KeyEffect::Focus(if key == "left" {
                at.saturating_sub(1)
            } else {
                (at + 1).min(count - 1)
            })
        }
        _ => KeyEffect::Nothing,
    }
}

fn draw(
    id: usize,
    ask: &Ask,
    buttons: &[FocusHandle],
    on_answer: OnAnswer,
    height: gpui::Pixels,
) -> AnyElement {
    let c = theme::c();
    let (icon_name, icon_color) = match ask.kind {
        Kind::Info => ("Info", c.fg_muted),
        Kind::Warning => ("TriangleAlert", rgb(0xe0a32e).into()),
        Kind::Error => ("CircleAlert", c.danger),
    };
    let count = ask.choices.len();
    let row = ask.choices.iter().enumerate().map(|(i, choice)| {
        let answer = on_answer.clone();
        let (bg, fg, hover) = match (choice.primary, choice.danger) {
            (true, true) => (c.danger, gpui::white(), c.danger),
            (true, false) => (c.accent, c.accent_fg, c.accent),
            (false, true) => (c.field, c.danger, c.field_hover),
            (false, false) => (c.field, c.fg, c.field_hover),
        };
        // "Don't Save" stands apart from Cancel and Save.
        let apart = choice.danger && !choice.primary && i == 0 && count > 2;
        div()
            .id(("dialog-button", id * 16 + i))
            .role(Role::Button)
            .aria_label(choice.label.clone())
            .track_focus(&buttons[i])
            .h(px(28.))
            .min_w(px(76.))
            .px(px(11.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(7.))
            .cursor_pointer()
            .bg(bg)
            .text_color(fg)
            .when(choice.primary, |b| b.font_weight(FontWeight::MEDIUM))
            .hover(move |s| s.bg(hover))
            .focus_visible(move |s| s.border_2().border_color(c.focus_strong))
            .when(apart, |b| b.mr_auto())
            .child(choice.label.clone())
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                answer(i, window, cx)
            })
    });
    let keys = on_answer.clone();
    let cancel = ask.cancel;
    let outside = on_answer.clone();
    let key_ask = ask.clone();
    let key_buttons = buttons.to_vec();
    let dialog = div()
        .id(("dialog", id))
        .role(if ask.kind == Kind::Info {
            Role::Dialog
        } else {
            Role::AlertDialog
        })
        .aria_label(SharedString::from(ask.title.clone()))
        .when_some(ask.message.clone(), |d, m| d.aria_description(m))
        .occlude()
        .w(px(420.))
        .max_w(relative(1.))
        .pt(px(18.))
        .px(px(18.))
        .pb(px(14.))
        .flex()
        .flex_col()
        .gap(px(16.))
        .rounded(px(12.))
        .bg(c.raised)
        .border_1()
        .border_color(c.line)
        .shadow_lg()
        .cursor_default()
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .flex()
                .gap(px(12.))
                .items_start()
                .child(
                    icon(icon_name)
                        .flex_none()
                        .mt(px(1.))
                        .size(px(20.))
                        .text_color(icon_color),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(c.fg)
                                .child(ask.title.clone()),
                        )
                        .children(
                            ask.message
                                .clone()
                                .map(|m| div().text_color(c.fg_muted).child(m)),
                        ),
                ),
        )
        .child(div().flex().justify_end().gap(px(8.)).children(row));
    div()
        .id(("dialog-layer", id))
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .justify_center()
        .items_start()
        .pt(height * 0.18)
        .px(px(16.))
        .bg(if c.dark {
            gpui::rgba(0x00000073)
        } else {
            gpui::rgba(0x00000040)
        })
        .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            outside(cancel, window, cx)
        })
        // Nothing behind the dialog sees a key while it's up.
        .capture_key_down(move |e: &KeyDownEvent, window, cx| {
            cx.stop_propagation();
            let focused = key_buttons.iter().position(|b| b.is_focused(window));
            let key = e.keystroke.key.as_str();
            match key_effect(&key_ask, key, e.keystroke.modifiers.shift, focused) {
                KeyEffect::Answer(i) => keys(i, window, cx),
                KeyEffect::Focus(i) => window.focus(&key_buttons[i], cx),
                KeyEffect::Nothing => {}
            }
        })
        .child(dialog)
        .into_any_element()
}

/// GPUI's own `window.prompt`, for any that the app or a library still
/// makes, drawn the same way. The app itself asks through `ask`.
pub fn render(
    level: PromptLevel,
    message: &str,
    detail: Option<&str>,
    actions: &[PromptButton],
    handle: PromptHandle,
    window: &mut Window,
    cx: &mut App,
) -> RenderablePromptHandle {
    let ask = from_prompt(level, message, detail, actions);
    let view = cx.new(|cx| Prompt {
        buttons: ask.choices.iter().map(|_| cx.focus_handle()).collect(),
        ask,
    });
    let start = view.read(cx).ask.start();
    let focus = view.read(cx).buttons.get(start).cloned();
    let handle = handle.with_view(view, window, cx);
    if let Some(focus) = focus {
        window.focus(&focus, cx)
    }
    handle
}

/// GPUI's buttons as a question: the first is primary, as GPUI's Enter gives
/// it; the Cancel button, or the only one, is what Escape answers.
fn from_prompt(
    level: PromptLevel,
    message: &str,
    detail: Option<&str>,
    actions: &[PromptButton],
) -> Ask {
    let mut ask = match level {
        PromptLevel::Info => Ask::info(message),
        PromptLevel::Warning => Ask::warning(message),
        PromptLevel::Critical => Ask::error(message),
    };
    ask.message = detail.map(str::to_owned);
    for (i, action) in actions.iter().enumerate() {
        ask = if action.is_cancel() {
            ask.cancel(action.label())
        } else if i == 0 {
            ask.primary(action.label())
        } else {
            ask.button(action.label())
        };
    }
    if !actions.iter().any(PromptButton::is_cancel) && actions.len() > 1 {
        // With no Cancel button, Escape answers the last, as no answer.
        ask.cancel = actions.len() - 1;
    }
    ask
}

struct Prompt {
    ask: Ask,
    buttons: Vec<FocusHandle>,
}

impl gpui::EventEmitter<PromptResponse> for Prompt {}

impl gpui::Focusable for Prompt {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.buttons[self.ask.start()].clone()
    }
}

impl Render for Prompt {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let entity = cx.entity().downgrade();
        let on_answer: OnAnswer = Rc::new(move |value, _, cx| {
            let _ = entity.update(cx, |_, cx| cx.emit(PromptResponse(value)));
        });
        draw(
            usize::MAX / 32,
            &self.ask,
            &self.buttons,
            on_answer,
            window.viewport_size().height,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn save_question() -> Ask {
        Ask::warning("Save changes?")
            .danger("Don't Save")
            .cancel("Cancel")
            .primary("Save")
    }

    #[test]
    fn focus_starts_on_the_primary_button_unless_it_is_dangerous() {
        assert_eq!(save_question().start(), 2);
        let revert = Ask::warning("Revert?")
            .cancel("Cancel")
            .primary_danger("Revert");
        assert_eq!(revert.start(), 0);
        assert_eq!(revert.enter(), None);
    }

    #[test]
    fn keys_answer_as_main_does() {
        let ask = save_question();
        assert_eq!(
            key_effect(&ask, "escape", false, Some(2)),
            KeyEffect::Answer(1)
        );
        assert_eq!(key_effect(&ask, "enter", false, None), KeyEffect::Answer(2));
        assert_eq!(
            key_effect(&ask, "enter", false, Some(0)),
            KeyEffect::Answer(0)
        );
        assert_eq!(key_effect(&ask, "space", false, None), KeyEffect::Nothing);
        assert_eq!(key_effect(&ask, "tab", false, Some(2)), KeyEffect::Focus(0));
        assert_eq!(key_effect(&ask, "tab", true, Some(0)), KeyEffect::Focus(2));
        assert_eq!(key_effect(&ask, "a", false, Some(0)), KeyEffect::Nothing);
        let revert = Ask::warning("Revert?")
            .cancel("Cancel")
            .primary_danger("Revert");
        assert_eq!(
            key_effect(&revert, "enter", false, None),
            KeyEffect::Nothing
        );
    }

    #[test]
    fn gpui_prompts_keep_their_cancel_answer() {
        let ask = from_prompt(
            PromptLevel::Warning,
            "Discard?",
            None,
            &[PromptButton::cancel("Cancel"), PromptButton::ok("Discard")],
        );
        assert_eq!(ask.cancel, 0);
        let ok: Vec<PromptButton> = vec!["OK".into()];
        assert_eq!(from_prompt(PromptLevel::Info, "Done", None, &ok).cancel, 0);
        let decline_allow: Vec<PromptButton> = vec!["Allow".into(), "Decline".into()];
        let ask = from_prompt(PromptLevel::Info, "Allow?", None, &decline_allow);
        assert_eq!((ask.start(), ask.cancel), (0, 1));
    }
}
