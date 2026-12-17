use super::*;

use crate::slides_builds as builds;
use std::collections::HashSet;
use std::time::Instant;

pub struct Presentation {
    pub slide: usize,
    from: Option<usize>,
    started: Instant,
    entered_fullscreen: bool,
    advance: Option<Task<()>>,
    /// The slide's object animations, how many have played, and the steps
    /// the last click started, from when.
    steps: Vec<office_slides::AnimationStep>,
    done: usize,
    play_from: usize,
    step_started: Instant,
}
impl Presentation {
    fn enter(&mut self, deck: &office_slides::view::SlidesView, slide: usize, built: bool) {
        self.slide = slide;
        self.steps = deck
            .slides()
            .get(slide)
            .map(office_slides::animation_steps)
            .unwrap_or_default();
        self.play_from = 0;
        self.done = if built {
            self.steps.len()
        } else {
            builds::leading(&self.steps)
        };
        if built {
            self.play_from = self.done
        }
        self.step_started = Instant::now();
    }
}

fn visible_slide(
    current: usize,
    len: usize,
    key: &str,
    visible: impl Fn(usize) -> bool,
) -> Option<usize> {
    match key {
        "escape" => None,
        "n" => (current + 1..len).find(|&i| visible(i)),
        "p" => (0..current).rev().find(|&i| visible(i)).or(Some(current)),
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
        let mut show = Presentation {
            slide,
            from: None,
            started: Instant::now(),
            entered_fullscreen,
            advance: None,
            steps: Vec::new(),
            done: 0,
            play_from: 0,
            step_started: Instant::now(),
        };
        show.enter(deck, slide, false);
        self.presentation = Some(show);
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
        let forward = matches!(key, "right" | "down" | "pagedown" | "space" | "enter" | "n");
        let backward = matches!(key, "left" | "up" | "pageup" | "backspace" | "p");
        // Clicks play the slide's builds before the show moves on.
        if forward && let Some(done) = builds::advance(&show.steps, show.done) {
            show.play_from = show.done;
            show.done = done;
            show.step_started = Instant::now();
            self.presentation = Some(show);
            self.schedule_advance(w, cx);
            return self.redraw(w, cx);
        }
        if backward && let Some(done) = builds::back(&show.steps, show.done) {
            show.done = done;
            show.play_from = done;
            self.presentation = Some(show);
            return self.redraw(w, cx);
        }
        if let Some(File::Other(n)) = self.tabs.get(self.active)
            && let Model::Slides(deck) = &n.model
            && let Some(slide) = visible_slide(show.slide, deck.slides().len(), key, |i| {
                !deck.slides()[i].hidden
            })
        {
            let moved = show.slide != slide;
            if moved {
                show.from = Some(show.slide);
                show.started = Instant::now();
                show.enter(deck, slide, backward);
            }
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
        let done = show.done;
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
        // Timed slides wait for their builds, as each click step plays.
        if show.done < show.steps.len() {
            return;
        }
        let duration = if show.play_from == 0 || show.done == builds::leading(&show.steps) {
            transition_duration(&t)
        } else {
            0
        };
        let wait = std::time::Duration::from_millis(u64::from(delay) + u64::from(duration))
            + builds::length(&show.steps, show.play_from, show.done);
        show.advance = Some(cx.spawn_in(w, async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update_in(cx, |app, w, cx| {
                if app
                    .presentation
                    .as_ref()
                    .is_some_and(|p| p.slide == index && p.done == done)
                {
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
                && crate::slides::allowed_link(link)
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
    pub fn stage(&self, show: &Presentation, w: &mut Window, cx: &Context<Self>) -> Div {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return div();
        };
        let Model::Slides(v) = &n.model else {
            return div();
        };
        let slide = show.slide;
        let size = w.viewport_size();
        let (sw, sh) = v.size();
        let scale = (f32::from(size.width) / sw as f32).min(f32::from(size.height) / sh as f32);
        let (width, height) = (px(sw as f32 * scale), px(sh as f32 * scale));
        let moving = builds::playing(
            &show.steps,
            show.play_from,
            show.done,
            show.step_started.elapsed(),
        );
        if !moving.is_empty() {
            w.request_animation_frame();
        }
        let mut hide = builds::hidden_after(&show.steps, show.done);
        hide.extend(moving.iter().map(|(f, _)| *f));
        let hide = std::rc::Rc::new(hide);
        let layer = |index: usize,
                     x: f32,
                     y: f32,
                     z: f32,
                     opacity: f32,
                     only: Option<u32>,
                     hide: std::rc::Rc<HashSet<u32>>| {
            let view = cx.entity();
            div()
                .absolute()
                .left(width * (x + (1. - z) * 0.5))
                .top(height * (y + (1. - z) * 0.5))
                .w(width * z)
                .h(height * z)
                .opacity(opacity)
                .overflow_hidden()
                .child(
                    canvas(
                        |_, _, _| (),
                        move |b, _, w, cx| {
                            view.update(cx, |a, cx| {
                                if let Some(t) = a.tabs.get_mut(a.active).and_then(File::native) {
                                    t.slide_layer(index, b, w, cx, &|id| match (only, id) {
                                        (Some(f), id) => id == Some(f),
                                        (None, Some(id)) => !hide.contains(&id),
                                        (None, None) => true,
                                    })
                                }
                            })
                        },
                    )
                    .size_full(),
                )
        };
        // The slide shown with its builds: frames still to come are hidden,
        // and frames mid-effect draw on their own layers.
        let built = |index: usize| {
            let mut stage = div().absolute().size_full().child(layer(
                index,
                0.,
                0.,
                1.,
                1.,
                None,
                hide.clone(),
            ));
            for &(f, look) in moving.iter() {
                stage = stage.child(layer(
                    index,
                    look.dx,
                    look.dy,
                    1.,
                    look.opacity,
                    Some(f),
                    hide.clone(),
                ));
            }
            stage
        };
        let frame = |index, x: f32, y: f32, z: f32, opacity: f32| {
            let view = cx.entity();
            div()
                .absolute()
                .left(width * (x + (1. - z) * 0.5))
                .top(height * (y + (1. - z) * 0.5))
                .w(width * z)
                .h(height * z)
                .opacity(opacity)
                .overflow_hidden()
                .child(
                    canvas(
                        |_, _, _| (),
                        move |b, _, w, cx| {
                            view.update(cx, |a, cx| {
                                if let Some(t) = a.tabs.get_mut(a.active).and_then(File::native) {
                                    t.slide_preview(index, b, w, cx)
                                }
                            })
                        },
                    )
                    .size_full(),
                )
        };
        let still = |index| frame(index, 0., 0., 1., 1.);
        let current = |index: usize| {
            if show.steps.is_empty() {
                still(index)
            } else {
                built(index)
            }
        };
        let mut stage = div().relative().w(width).h(height).overflow_hidden();
        if let Some(t) = v.slides().get(slide).and_then(office_slides::transition)
            && let Some(progress) = progress(transition_duration(&t), show.started.elapsed())
        {
            w.request_animation_frame();
            let z = 1. - progress;
            let (dx, dy) = direction(t.direction.as_deref());
            let old = show.from.filter(|i| *i < v.slides().len());
            if t.kind == "uncover" {
                stage = stage.child(still(slide)).when_some(old, |s, i| {
                    s.child(frame(i, dx * progress, dy * progress, 1., 1.))
                });
            } else {
                stage = stage.when_some(old, |s, i| {
                    s.child(if t.kind == "push" {
                        frame(i, dx * progress, dy * progress, 1., 1.)
                    } else {
                        still(i)
                    })
                });
                let incoming = match t.kind.as_str() {
                    "push" | "cover" => frame(slide, -dx * z, -dy * z, 1., 1.),
                    "wipe" | "split" => {
                        let split = t.kind == "split";
                        let dw = if dy == 0. || split { progress } else { 1. };
                        let dh = if dx == 0. && !split { progress } else { 1. };
                        let x = if split {
                            z * 0.5
                        } else if dx < 0. {
                            z
                        } else {
                            0.
                        };
                        let y = if dy < 0. && !split { z } else { 0. };
                        div()
                            .absolute()
                            .left(width * x)
                            .top(height * y)
                            .w(width * dw)
                            .h(height * dh)
                            .overflow_hidden()
                            .child(frame(slide, -x, -y, 1., 1.))
                    }
                    "zoom" => frame(slide, 0., 0., 0.2 + 0.8 * progress, progress),
                    _ => frame(slide, 0., 0., 1., progress),
                };
                stage = stage.child(incoming);
            }
        } else {
            stage = stage.child(current(slide));
        }
        div()
            .relative()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(black())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::click_stage))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|a, _, w, cx| a.navigate_show("left", w, cx)),
            )
            .child(stage)
            .child(
                div()
                    .absolute()
                    .bottom(px(14.))
                    .right(px(20.))
                    .text_size(px(12.))
                    .text_color(rgba(0xffffff70))
                    .child(format!(
                        "{} / {} · Esc to exit",
                        slide + 1,
                        v.slides().len()
                    )),
            )
    }
}

fn transition_duration(t: &office_slides::Transition) -> u32 {
    if matches!(t.kind.as_str(), "" | "none" | "cut") {
        0
    } else {
        t.duration_ms.unwrap_or(700)
    }
}
fn direction(code: Option<&str>) -> (f32, f32) {
    match code {
        Some("u") => (0., -1.),
        Some("d") => (0., 1.),
        Some("r") => (1., 0.),
        _ => (-1., 0.),
    }
}
fn progress(ms: u32, elapsed: std::time::Duration) -> Option<f32> {
    if elapsed >= std::time::Duration::from_millis(ms.into()) {
        return None;
    }
    let p = elapsed.as_secs_f32() * 1000. / ms as f32;
    Some(p * p * (3. - 2. * p))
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

#[cfg(test)]
mod transition_tests {
    use super::{direction, progress, transition_duration};
    #[test]
    fn timed_transitions_finish_and_cuts_do_not_wait() {
        use std::time::Duration;
        let mut t = office_slides::Transition {
            kind: "push".into(),
            direction: Some("u".into()),
            duration_ms: None,
            on_click: true,
            after_ms: None,
        };
        assert_eq!(transition_duration(&t), 700);
        assert_eq!(direction(t.direction.as_deref()), (0., -1.));
        assert_eq!(progress(700, Duration::from_millis(350)), Some(0.5));
        assert_eq!(progress(700, Duration::from_millis(700)), None);
        t.kind = "cut".into();
        assert_eq!(transition_duration(&t), 0);
        assert_eq!(progress(0, Duration::ZERO), None);
    }
}
