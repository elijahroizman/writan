use super::*;

pub struct Presentation {
    pub slide: usize,
    entered_fullscreen: bool,
}

fn visible_slide(
    current: usize,
    len: usize,
    key: &str,
    visible: impl Fn(usize) -> bool,
) -> Option<usize> {
    match key {
        "escape" => None,
        "end" => (0..len).rev().find(|&i| visible(i)),
        "home" => (0..len).find(|&i| visible(i)),
        "left" | "up" | "pageup" | "backspace" => {
            (0..current).rev().find(|&i| visible(i)).or(Some(current))
        }
        "right" | "down" | "pagedown" | "space" | "enter" => {
            (current + 1..len).find(|&i| visible(i))
        }
        _ => Some(current),
    }
}

impl Workspace {
    pub fn play(&mut self, from_start: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return;
        };
        let Model::Slides(deck) = &n.model else {
            return;
        };
        let start = if from_start {
            0
        } else {
            deck.selection().active
        };
        let Some(slide) = (start..deck.slides().len()).find(|&i| !deck.slides()[i].hidden) else {
            self.status = "No visible slides to present".into();
            cx.notify();
            return;
        };
        let entered_fullscreen = !w.is_fullscreen();
        self.presentation = Some(Presentation {
            slide,
            entered_fullscreen,
        });
        self.focus.focus(w, cx);
        if entered_fullscreen {
            w.toggle_fullscreen()
        }
        self.redraw(w, cx)
    }
    pub fn navigate_show(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(mut show) = self.presentation.take() else {
            return;
        };
        if let Some(File::Other(n)) = self.tabs.get(self.active)
            && let Model::Slides(deck) = &n.model
            && let Some(slide) = visible_slide(show.slide, deck.slides().len(), key, |i| {
                !deck.slides()[i].hidden
            })
        {
            show.slide = slide;
            self.presentation = Some(show);
        } else if show.entered_fullscreen && w.is_fullscreen() {
            w.toggle_fullscreen()
        }
        self.redraw(w, cx)
    }
    pub fn stage(&self, slide: usize, cx: &Context<Self>) -> Div {
        let view = cx.entity();
        div()
            .size_full()
            .bg(black())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|a, _, w, cx| a.navigate_show("right", w, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|a, _, w, cx| a.navigate_show("left", w, cx)),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |b, _, w, cx| {
                        view.update(cx, |a, cx| {
                            if let Some(t) = a.tabs.get_mut(a.active).and_then(File::native) {
                                t.slide_preview(slide, b, w, cx)
                            }
                        })
                    },
                )
                .size_full(),
            )
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn hidden_slides_are_skipped_in_both_directions() {
    let next = |i, k| visible_slide(i, 5, k, |i| matches!(i, 1 | 3));
    assert_eq!(next(1, "right"), Some(3));
    assert_eq!(next(3, "pageup"), Some(1));
    assert_eq!(next(1, "left"), Some(1));
    assert_eq!(next(3, "space"), None);
    assert_eq!(next(1, "escape"), None);
    assert_eq!(next(3, "home"), Some(1));
    assert_eq!(next(1, "end"), Some(3));
}
