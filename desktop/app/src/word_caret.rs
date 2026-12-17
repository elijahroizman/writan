// The caret blinks as main's does (wp-blink: 1.05 s, half on), stays solid
// while it moves, and hides while the document doesn't have the keyboard.
use crate::{Context, File, Window, Workspace, document::Tab};
use std::time::{Duration, Instant};

const HALF: Duration = Duration::from_millis(525);

#[derive(Default)]
pub struct Blink {
    /// The caret's place when last drawn, and when it got there.
    moved: Option<(u64, office_engine::pos::Selection, Instant)>,
    pub focused: bool,
    ticking: bool,
}

impl Blink {
    /// Whether the caret shows now. Call once per frame.
    pub fn visible(
        &mut self,
        revision: u64,
        sel: &office_engine::pos::Selection,
        now: Instant,
    ) -> bool {
        let same = self
            .moved
            .as_ref()
            .is_some_and(|(r, s, _)| *r == revision && s == sel);
        if !same {
            self.moved = Some((revision, sel.clone(), now));
        }
        let since = self.moved.as_ref().map_or(Duration::ZERO, |m| now - m.2);
        self.focused && (since.as_millis() / HALF.as_millis()).is_multiple_of(2)
    }
}

impl Tab {
    pub fn caret_visible(&mut self) -> bool {
        let sel = self.doc.selection().clone();
        self.blink
            .visible(self.doc.revision(), &sel, Instant::now())
    }
}

impl Workspace {
    /// After each paint: keeps a frame coming every half blink while the caret shows.
    pub fn caret_tick(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let focused = self.focus.is_focused(w) && w.is_window_active();
        let index = self.active;
        let Some(tab) = self.tabs.get_mut(index).and_then(File::word_mut) else {
            return;
        };
        tab.blink.focused = focused;
        if !focused || tab.blink.ticking || !tab.doc.selection().is_collapsed() {
            return;
        }
        tab.blink.ticking = true;
        cx.spawn_in(w, async move |this, cx| {
            cx.background_executor().timer(HALF).await;
            let _ = this.update(cx, |a, cx| {
                if let Some(t) = a.tabs.get_mut(index).and_then(File::word_mut) {
                    t.blink.ticking = false;
                }
                cx.notify()
            });
        })
        .detach()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blinks_when_still_and_shows_after_a_move() {
        let mut b = Blink {
            focused: true,
            ..Default::default()
        };
        let sel = office_engine::pos::Selection::caret(office_engine::pos::Pos::new(
            office_engine::pos::Path::top(0),
            0,
        ));
        let t0 = Instant::now();
        assert!(b.visible(1, &sel, t0));
        assert!(!b.visible(1, &sel, t0 + Duration::from_millis(600)));
        assert!(b.visible(1, &sel, t0 + Duration::from_millis(1100)));
        // Typing restarts the cycle with the caret on.
        assert!(b.visible(2, &sel, t0 + Duration::from_millis(1600)));
        b.focused = false;
        assert!(!b.visible(2, &sel, t0 + Duration::from_millis(1601)));
    }
}
