use super::*;

pub struct Presentation {
    pub slide: usize,
    entered_fullscreen: bool,
    advance: Option<Task<()>>,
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
            advance: None,
        });
        self.schedule_advance(w, cx);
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
            let moved = show.slide != slide;
            show.slide = slide;
            self.presentation = Some(show);
            if moved {
                self.schedule_advance(w, cx)
            }
        } else if show.entered_fullscreen && w.is_fullscreen() {
            w.toggle_fullscreen()
        }
        self.redraw(w, cx)
    }
    fn schedule_advance(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(show) = &mut self.presentation else {
            return;
        };
        // Dropping a timer cancels it on navigation and when leaving the show.
        show.advance = None;
        let index = show.slide;
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return;
        };
        let Model::Slides(deck) = &n.model else {
            return;
        };
        let slides = deck.slides();
        if !slides.iter().skip(index + 1).any(|slide| !slide.hidden) {
            return;
        }
        let Some(t) = slides.get(index).and_then(office_slides::transition) else {
            return;
        };
        let Some(delay) = t.after_ms else { return };
        let duration = if t.kind.is_empty() {
            0
        } else {
            t.duration_ms.unwrap_or(500)
        };
        let wait = std::time::Duration::from_millis(u64::from(delay) + u64::from(duration));
        show.advance = Some(cx.spawn_in(w, async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update_in(cx, |app, w, cx| {
                if app.presentation.as_ref().is_some_and(|p| p.slide == index) {
                    app.navigate_show("right", w, cx)
                }
            });
        }));
    }
    fn click_stage(&mut self, event: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(show) = &self.presentation
            && let Some(File::Other(n)) = self.tabs.get_mut(self.active)
            && let Model::Slides(deck) = &mut n.model
        {
            if show.slide >= deck.slides().len() {
                return;
            }
            let size = w.viewport_size();
            let (width, height) = deck.size();
            let scale = (f64::from(f32::from(size.width)) / width)
                .min(f64::from(f32::from(size.height)) / height);
            let x = f64::from(f32::from(event.position.x - size.width / 2.)) / scale + width / 2.;
            let y = f64::from(f32::from(event.position.y - size.height / 2.)) / scale + height / 2.;
            // A presentation may be showing a different slide from the editor.
            // Resolve the link against the displayed slide without moving focus.
            let mut host = Host(w.text_system().clone());
            if let Some(el) = deck
                .elements(&mut host, show.slide)
                .iter()
                .rev()
                .find(|e| x >= e.x && y >= e.y && x <= e.x + e.width && y <= e.y + e.height)
                && let Some(link) = el.link.as_ref().and_then(|l| l.url.as_deref())
                && crate::native::allowed_link(link)
            {
                cx.open_url(link);
                return;
            }
            if office_slides::transition(&deck.slides()[show.slide]).is_some_and(|t| !t.on_click) {
                return;
            }
        }
        self.navigate_show("right", w, cx)
    }
    pub fn stage(&self, slide: usize, cx: &Context<Self>) -> Div {
        let view = cx.entity();
        div()
            .size_full()
            .bg(black())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::click_stage))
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
