// Resting the pointer on the pages: a link shows where it goes and how to
// open it, and commented text shows its comment, as on main.
use crate::theme::c as tc;
use crate::{Context, File, Host, Window, Workspace, document::Tab};
use gpui::{prelude::*, *};
use office_engine::display::Item;
use std::time::Duration;

const REST: Duration = Duration::from_millis(350);

/// Link boxes on one page, for hovering: revision, page, boxes and addresses.
pub type LinkBoxes = (u64, usize, Vec<[f64; 4]>, Vec<String>);

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Link(String),
    Comment(String),
}

pub struct Hover {
    /// The box the tip sits under, or over near the bottom: left, top, bottom
    /// in editor pixels. A link's box is the pointer, a comment's its line.
    pub at: (f64, f64, f64),
    pub target: Target,
    pub shown: bool,
    /// Ctrl (Command on macOS) is held, so a link would open on click.
    pub ctrl: bool,
}

/// The modifier that opens links on click.
pub fn link_modifier(m: &Modifiers) -> bool {
    if crate::word_keys::MAC {
        m.platform
    } else {
        m.control
    }
}

/// A text box's height around its baseline, from its CSS font size.
fn extent(style: Option<&office_engine::style::PaintStyle>) -> (f64, f64) {
    let size = style
        .and_then(|s| {
            s.font
                .split_whitespace()
                .find_map(|w| w.strip_suffix("px")?.parse::<f64>().ok())
        })
        .unwrap_or(14.67);
    (size * 0.95, size * 0.3)
}

fn links_in(
    items: &[Item],
    styles: &[office_engine::style::PaintStyle],
    out: &mut Vec<[f64; 4]>,
    urls: &mut Vec<String>,
) {
    for item in items {
        match item {
            Item::Text {
                x,
                y,
                w,
                s,
                link: Some(url),
                ..
            } => {
                let (up, down) = extent(styles.get(*s as usize));
                out.push([*x, y - up, *w, up + down]);
                urls.push(url.clone());
            }
            Item::Group { items, .. } => links_in(items, styles, out, urls),
            _ => {}
        }
    }
}

impl Tab {
    /// The link drawn under a point on a page.
    fn link_at(
        &mut self,
        host: &mut dyn office_engine::measure::Measurer,
        page: usize,
        x: f64,
        y: f64,
    ) -> Option<String> {
        let revision = self.doc.revision();
        if self
            .link_boxes
            .as_ref()
            .is_none_or(|c| c.0 != revision || c.1 != page)
        {
            let paint = self.doc.paint(host, page);
            self.styles.extend(self.doc.new_styles());
            let (mut boxes, mut urls) = (Vec::new(), Vec::new());
            links_in(&paint.items, &self.styles, &mut boxes, &mut urls);
            self.link_boxes = Some((revision, page, boxes, urls));
        }
        let (_, _, boxes, urls) = self.link_boxes.as_ref()?;
        boxes
            .iter()
            .position(|b| x >= b[0] && x <= b[0] + b[2] && y >= b[1] && y <= b[1] + b[3])
            .map(|i| urls[i].clone())
    }

    /// What is under a point in editor pixels, and the box to show its tip at.
    pub fn hover_target(
        &mut self,
        host: &mut dyn office_engine::measure::Measurer,
        x: f64,
        y: f64,
        width: f64,
    ) -> Option<(Target, (f64, f64, f64))> {
        let (page, px, py) = self.page_point(x, y, width)?;
        if let Some(url) = self.link_at(host, page, px, py) {
            return Some((Target::Link(url), (x, y, y)));
        }
        // Most documents have no comments; skip the highlight boxes then.
        if !self
            .comment_marks
            .as_ref()
            .is_some_and(|k| k.2.is_some_and(|c| c.0 > 0))
        {
            return None;
        }
        let (id, [mx, my, _, mh]) = self.comment_mark_at(host, page, px, py)?;
        let (ox, oy) = self.page_origin(page, width)?;
        let z = self.zoom;
        Some((
            Target::Comment(id),
            (ox + mx * z, oy + my * z, oy + (my + mh) * z),
        ))
    }

    /// The link under the pointer, for Ctrl+Click.
    pub fn link_under(
        &mut self,
        host: &mut dyn office_engine::measure::Measurer,
        x: f64,
        y: f64,
        width: f64,
    ) -> Option<String> {
        let (page, px, py) = self.page_point(x, y, width)?;
        self.link_at(host, page, px, py)
    }
}

/// Where a tip goes in an editor of this size: under the box, or over it
/// when there is no room below, and inside the editor's sides, as on main.
pub fn place(at: (f64, f64, f64), width: f64, height: f64) -> (f64, Result<f64, f64>) {
    let (left, top, bottom) = at;
    let x = left.min(width - 300.).max(8.);
    if bottom + 180. < height {
        (x, Ok(bottom + 6.))
    } else {
        (x, Err(height - top + 6.))
    }
}

impl Workspace {
    /// The pointer moved over the pages with no button down.
    pub fn word_hover(
        &mut self,
        x: f64,
        y: f64,
        ctrl: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let width = f32::from(self.bounds.size.width).into();
        let index = self.active;
        let Some(tab) = self.tabs.get_mut(index).and_then(File::word_mut) else {
            return;
        };
        let found = tab.hover_target(&mut Host(w.text_system().clone()), x, y, width);
        if tab.hover.as_ref().map(|h| &h.target) == found.as_ref().map(|f| &f.0) {
            return self.word_modifiers(ctrl, cx);
        }
        let was_shown = tab.hover.as_ref().is_some_and(|h| h.shown);
        let was_link = matches!(tab.hover.as_ref().map(|h| &h.target), Some(Target::Link(_)));
        // Moving straight from one tip to the next shows it at once, as on main.
        tab.hover = found.map(|(target, at)| Hover {
            at,
            target,
            shown: was_shown,
            ctrl,
        });
        tab.hover_generation += 1;
        let is_link = matches!(tab.hover.as_ref().map(|h| &h.target), Some(Target::Link(_)));
        if was_shown || was_link != is_link {
            cx.notify();
        }
        if tab.hover.as_ref().is_none_or(|h| h.shown) {
            return;
        }
        let generation = tab.hover_generation;
        let id = tab.id;
        cx.spawn_in(w, async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let _ = this.update(cx, |a, cx| {
                if let Some(t) = a.tab_mut(id).and_then(File::word_mut)
                    && t.hover_generation == generation
                    && let Some(h) = &mut t.hover
                {
                    h.shown = true;
                    cx.notify()
                }
            });
        })
        .detach()
    }

    /// The pointer left the pages.
    pub fn word_unhover(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get_mut(self.active).and_then(File::word_mut)
            && tab.hover.take().is_some()
        {
            tab.hover_generation += 1;
            cx.notify()
        }
    }

    /// Ctrl or Command went down or up: the pointer over a link follows it.
    pub fn word_modifiers(&mut self, ctrl: bool, cx: &mut Context<Self>) {
        if let Some(h) = self
            .tabs
            .get_mut(self.active)
            .and_then(File::word_mut)
            .and_then(|t| t.hover.as_mut())
            && h.ctrl != ctrl
        {
            h.ctrl = ctrl;
            if matches!(h.target, Target::Link(_)) {
                cx.notify()
            }
        }
    }

    /// Over a link with Ctrl (Command on macOS) held, the pointer is a hand.
    pub fn word_link_cursor(&self) -> bool {
        self.tabs
            .get(self.active)
            .and_then(File::word)
            .and_then(|t| t.hover.as_ref())
            .is_some_and(|h| h.ctrl && matches!(h.target, Target::Link(_)))
    }

    /// The tooltip for what the pointer rests on.
    pub fn word_tooltip(&self, tab: &Tab) -> Option<AnyElement> {
        let h = tab.hover.as_ref().filter(|h| h.shown)?;
        let size = self.bounds.size;
        let at = match h.target {
            // A link's tip clears the pointer, like a system tooltip.
            Target::Link(_) => (h.at.0, h.at.1, h.at.2 + 14.),
            Target::Comment(_) => h.at,
        };
        let (x, y) = place(
            at,
            f32::from(size.width).into(),
            f32::from(size.height).into(),
        );
        let mut tip = div()
            .absolute()
            .left(px(x as f32))
            .map(|d| match y {
                Ok(top) => d.top(px(top as f32)),
                Err(bottom) => d.bottom(px(bottom as f32)),
            })
            .max_w(px(300.))
            .p(px(8.))
            .flex()
            .flex_col()
            .gap(px(3.))
            .rounded(px(8.))
            .bg(tc().raised)
            .shadow_lg()
            .border_1()
            .border_color(tc().line)
            .text_size(px(12.));
        match &h.target {
            Target::Link(url) => {
                let open = if crate::word_keys::MAC {
                    "⌘Click to open"
                } else {
                    "Ctrl+Click to open"
                };
                tip = tip
                    .child(div().truncate().child(url.clone()))
                    .child(div().text_color(tc().fg_faint).child(open));
            }
            Target::Comment(id) => {
                let thread = crate::word_comments::threads(&tab.doc)
                    .into_iter()
                    .find(|t| &t.root.id == id)?;
                let replies = thread.replies.len();
                tip = tip
                    .child(crate::ui::word_inspector::note_head(&thread.root))
                    .child(div().text_color(tc().fg).child(thread.root.text()))
                    .when(replies > 0, |d| {
                        d.child(div().text_color(tc().fg_faint).child(if replies == 1 {
                            "1 reply".to_string()
                        } else {
                            format!("{replies} replies")
                        }))
                    });
            }
        }
        Some(tip.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::Target;
    use crate::document::Tab;
    use office_engine::measure::FixedMeasurer;
    use office_engine::pos::{Path, Pos, Selection};

    #[test]
    fn links_and_commented_text_are_found_under_the_pointer() {
        let mut host = FixedMeasurer::default();
        let mut t = Tab::blank();
        t.doc.insert_text("see example here");
        t.doc.set_selection(Selection {
            anchor: Pos::new(Path::top(0), 4),
            focus: Pos::new(Path::top(0), 11),
        });
        t.doc.set_link("https://example.com");
        t.doc.layout(&mut host);
        t.doc.set_selection(Selection {
            anchor: Pos::new(Path::top(0), 4),
            focus: Pos::new(Path::top(0), 11),
        });
        let (ox, oy) = t.page_origin(0, 1200.).unwrap();
        let start = t.doc.overlay(&mut host).rects[0];
        let (x, y) = (ox + start.1 + 5., oy + start.2 + start.4 / 2.);
        let target = |t: &mut Tab, host: &mut FixedMeasurer, x, y| {
            t.hover_target(host, x, y, 1200.).map(|f| f.0)
        };
        assert_eq!(
            target(&mut t, &mut host, x, y),
            Some(Target::Link("https://example.com".into()))
        );
        assert_eq!(
            t.link_under(&mut host, x, y, 1200.).as_deref(),
            Some("https://example.com")
        );
        // Plain text beside it is nothing to show.
        assert_eq!(target(&mut t, &mut host, ox + 97., y), None);
        assert_eq!(t.link_under(&mut host, ox + 97., y, 1200.), None);
        // Far below the text, too.
        assert_eq!(target(&mut t, &mut host, x, y + 300.), None);
    }

    #[test]
    fn a_comment_peek_sits_under_its_line() -> anyhow::Result<()> {
        let mut host = FixedMeasurer::default();
        let mut t = Tab::blank();
        t.doc.insert_text("before commented after");
        t.doc.set_selection(Selection {
            anchor: Pos::new(Path::top(0), 7),
            focus: Pos::new(Path::top(0), 16),
        });
        let id = crate::word_comments::add(&mut t.doc, "Ada", "2026-12-17T00:00:00Z", "look")?;
        t.doc
            .set_selection(Selection::caret(Pos::new(Path::top(0), 0)));
        t.doc.layout(&mut host);
        t.refresh_comment_marks();
        let &(page, mx, my, mw, mh, _, _) = t
            .doc
            .overlay(&mut host)
            .marks
            .iter()
            .find(|m| m.5 == crate::word_comments::SET)
            .expect("highlight");
        let (ox, oy) = t.page_origin(page, 1200.).unwrap();
        let (x, y) = (ox + mx + mw / 2., oy + my + mh / 2.);
        let (target, at) = t.hover_target(&mut host, x, y, 1200.).expect("comment");
        assert_eq!(target, Target::Comment(id));
        assert!((at.0 - (ox + mx)).abs() < 0.01 && (at.2 - (oy + my + mh)).abs() < 0.01);
        // Nothing outside the highlight.
        assert_eq!(t.hover_target(&mut host, ox + mx - 30., y, 1200.), None);
        Ok(())
    }

    #[test]
    fn tips_stay_inside_the_editor() {
        // Room below: under the line.
        assert_eq!(
            super::place((100., 200., 220.), 1000., 800.),
            (100., Ok(226.))
        );
        // Near the bottom: over the line.
        assert_eq!(
            super::place((100., 700., 720.), 1000., 800.),
            (100., Err(106.))
        );
        // Near the right edge: pulled in, and never off the left.
        assert_eq!(super::place((900., 10., 20.), 1000., 800.).0, 700.);
        assert_eq!(super::place((-50., 10., 20.), 200., 800.).0, 8.);
    }
}
