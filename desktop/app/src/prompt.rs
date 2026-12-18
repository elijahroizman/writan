// Dialogs drawn in the window where the platform has none of its own (Linux). gpui's
// fallback keeps each text on one line, so a long message runs out of the box; this
// one wraps it, as main's dialogs do, and answers Enter and Escape.
use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, FontWeight, KeyDownEvent, PromptButton,
    PromptHandle, PromptLevel, PromptResponse, Render, RenderablePromptHandle, Window, div,
    prelude::*, px, rgb, rgba,
};

pub fn render(
    _level: PromptLevel,
    message: &str,
    detail: Option<&str>,
    actions: &[PromptButton],
    handle: PromptHandle,
    window: &mut Window,
    cx: &mut App,
) -> RenderablePromptHandle {
    let view = cx.new(|cx| Dialog {
        message: message.to_owned(),
        detail: detail.map(str::to_owned),
        actions: actions.to_vec(),
        focus: cx.focus_handle(),
    });
    handle.with_view(view, window, cx)
}

/// The answer Escape gives: the Cancel button, or the only button. With neither, Escape
/// does nothing, as in macOS and Windows dialogs, so it never picks "Allow" by accident.
fn escape_answer(actions: &[PromptButton]) -> Option<usize> {
    match actions.iter().position(PromptButton::is_cancel) {
        Some(ix) => Some(ix),
        None if actions.len() == 1 => Some(0),
        None => None,
    }
}

struct Dialog {
    message: String,
    detail: Option<String>,
    actions: Vec<PromptButton>,
    focus: FocusHandle,
}

impl EventEmitter<PromptResponse> for Dialog {}

impl Focusable for Dialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Dialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let escape = escape_answer(&self.actions);
        let buttons = self.actions.iter().enumerate().map(|(ix, action)| {
            // The first answer is the one Enter gives, so it looks like it.
            let primary = ix == 0;
            div()
                .id(ix)
                .px(px(14.))
                .h(px(30.))
                .flex()
                .items_center()
                .rounded(px(7.))
                .cursor_pointer()
                .text_size(px(13.))
                .when(primary, |b| b.bg(rgb(0x3275dc)).text_color(rgb(0xffffff)))
                .when(!primary, |b| {
                    b.bg(rgb(0xf0f0f1))
                        .text_color(rgb(0x1d1d1f))
                        .hover(|s| s.bg(rgb(0xe6e6e8)))
                })
                .child(action.label().clone())
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(PromptResponse(ix));
                    cx.stop_propagation();
                }))
        });
        let dialog = div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(move |_, e: &KeyDownEvent, _, cx| {
                match (e.keystroke.key.as_str(), escape) {
                    ("enter", _) => cx.emit(PromptResponse(0)),
                    ("escape", Some(ix)) => cx.emit(PromptResponse(ix)),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .w(px(380.))
            .p(px(18.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .rounded(px(12.))
            .bg(rgb(0xffffff))
            .shadow_lg()
            .cursor_default()
            .child(
                div()
                    .w_full()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(0x1d1d1f))
                    .child(self.message.clone()),
            )
            .children(self.detail.clone().map(|detail| {
                div()
                    .w_full()
                    .text_size(px(13.))
                    .text_color(rgb(0x3c3c43))
                    .child(detail)
            }))
            .child(
                div()
                    .pt(px(8.))
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .children(buttons),
            );
        // The window behind takes no clicks while the dialog is up.
        div()
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x0000_0040))
            .child(dialog)
    }
}

#[cfg(test)]
mod tests {
    use super::escape_answer;
    use gpui::PromptButton;

    #[test]
    fn escape_cancels_and_never_picks_another_answer() {
        let yes_no = [PromptButton::ok("Yes"), PromptButton::cancel("No")];
        assert_eq!(escape_answer(&yes_no), Some(1));
        let ok_cancel: Vec<PromptButton> = vec!["OK".into(), "Cancel".into()];
        assert_eq!(escape_answer(&ok_cancel), Some(1));
        let ok: Vec<PromptButton> = vec!["OK".into()];
        assert_eq!(escape_answer(&ok), Some(0));
        let cancel_first: Vec<PromptButton> = vec!["Cancel".into(), "Discard".into()];
        assert_eq!(escape_answer(&cancel_first), Some(0));
        let decline_allow: Vec<PromptButton> = vec!["Decline".into(), "Allow".into()];
        assert_eq!(escape_answer(&decline_allow), None);
    }
}
