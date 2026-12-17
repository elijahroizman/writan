// Resting the pointer on the pages: a link shows where it goes and how to
// open it, and commented text shows its comment, as on main.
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
    pub x: f64,
    pub y: f64,
    pub target: Target,
    pub shown: bool,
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

    /// What is under a point in window pixels.
    pub fn hover_target(
        &mut self,
        host: &mut dyn office_engine::measure::Measurer,
        x: f64,
        y: f64,
        width: f64,
    ) -> Option<Target> {
        let (page, px, py) = self.page_point(x, y, width)?;
        if let Some(url) = self.link_at(host, page, px, py) {
            return Some(Target::Link(url));
        }
        self.comment_at(host, page, px, py).map(Target::Comment)
    }
}

impl Workspace {
    /// The pointer moved over the pages with no button down.
    pub fn word_hover(&mut self, x: f64, y: f64, w: &mut Window, cx: &mut Context<Self>) {
        let width = f32::from(self.bounds.size.width).into();
        let index = self.active;
        let Some(tab) = self.tabs.get_mut(index).and_then(File::word_mut) else {
            return;
        };
        let target = tab.hover_target(&mut Host(w.text_system().clone()), x, y, width);
        if tab.hover.as_ref().map(|h| &h.target) == target.as_ref() {
            return;
        }
        let was_shown = tab.hover.as_ref().is_some_and(|h| h.shown);
        tab.hover = target.map(|target| Hover {
            x,
            y,
            target,
            shown: false,
        });
        tab.hover_generation += 1;
        if was_shown {
            cx.notify();
        }
        if tab.hover.is_none() {
            return;
        }
        let generation = tab.hover_generation;
        cx.spawn_in(w, async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let _ = this.update(cx, |a, cx| {
                if let Some(t) = a.tabs.get_mut(index).and_then(File::word_mut)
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

    /// The tooltip for what the pointer rests on.
    pub fn word_tooltip(&self, tab: &Tab) -> Option<AnyElement> {
        let h = tab.hover.as_ref().filter(|h| h.shown)?;
        let mut tip = div()
            .absolute()
            .left(px(h.x as f32))
            .top(px(h.y as f32 + 18.))
            .max_w(px(300.))
            .p(px(8.))
            .flex()
            .flex_col()
            .gap(px(3.))
            .rounded(px(8.))
            .bg(white())
            .shadow_lg()
            .border_1()
            .border_color(rgba(0x0000001a))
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
                    .child(div().text_color(rgb(0x8b8b93)).child(open));
            }
            Target::Comment(id) => {
                let thread = crate::word_comments::threads(&tab.doc)
                    .into_iter()
                    .find(|t| &t.root.id == id)?;
                let replies = thread.replies.len();
                tip = tip
                    .child(
                        div()
                            .text_color(rgb(0x18181a))
                            .child(thread.root.author.clone()),
                    )
                    .child(div().child(thread.root.text()))
                    .when(replies > 0, |d| {
                        d.child(div().text_color(rgb(0x8b8b93)).child(if replies == 1 {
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
        assert_eq!(
            t.hover_target(&mut host, x, y, 1200.),
            Some(Target::Link("https://example.com".into()))
        );
        // Plain text beside it is nothing to show.
        assert_eq!(t.hover_target(&mut host, ox + 97., y, 1200.), None);
        // Far below the text, too.
        assert_eq!(t.hover_target(&mut host, x, y + 300., 1200.), None);
    }
}
