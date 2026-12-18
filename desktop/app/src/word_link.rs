// The link popover, as on main: with the caret or selection on a link it
// previews the address, which opens on click, with Edit and Remove. Elsewhere
// Link edits a new address for the selected text.
use crate::theme::c as tc;
use crate::{Context, File, Host, Window, Workspace, document::Tab};
use gpui::{prelude::*, *};

/// What the preview's buttons do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LinkAction {
    Open,
    Edit,
    Remove,
}

/// An address as typed, made into a link as main does: no scheme gets
/// `https://`, an email address `mailto:`, and a `#bookmark` stays as it is.
pub fn normalize(url: &str) -> String {
    let url = url.trim();
    let scheme = url.split_once(':').is_some_and(|(s, _)| {
        s.starts_with(|c: char| c.is_ascii_alphabetic())
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
    });
    if url.is_empty() || url.starts_with('#') || scheme {
        return url.to_owned();
    }
    let email = url.split_once('@').is_some_and(|(user, host)| {
        let plain =
            |s: &str| !s.is_empty() && !s.contains(|c: char| c.is_whitespace() || "@/".contains(c));
        plain(user)
            && host
                .split_once('.')
                .is_some_and(|(a, b)| plain(a) && plain(b))
    });
    if email {
        format!("mailto:{url}")
    } else {
        format!("https://{url}")
    }
}

/// Addresses the app hands to the system to open.
pub fn openable(url: &str) -> bool {
    ["https://", "http://", "mailto:"]
        .iter()
        .any(|s| url.starts_with(s))
        && !url.chars().any(char::is_control)
}

impl Tab {
    /// Where the popover goes: under the selection's last line, from where
    /// the selection starts on it, as main's selectionRect. Editor pixels:
    /// left, top, bottom.
    pub fn selection_anchor(
        &mut self,
        host: &mut dyn office_engine::measure::Measurer,
        width: f64,
    ) -> Option<(f64, f64, f64)> {
        let o = self.doc.overlay(host);
        let z = self.zoom;
        let at = |t: &Self, page: usize, x: f64, y: f64| {
            t.page_origin(page, width)
                .map(|(ox, oy)| (ox + x * z, oy + y * z))
        };
        let (Some(first), Some(last)) = (o.rects.first(), o.rects.last()) else {
            let (page, x, y, h) = o.caret?;
            let (l, t) = at(self, page, x, y)?;
            return Some((l, t, t + h * z));
        };
        let start = o
            .rects
            .iter()
            .filter(|r| r.0 == last.0 && (r.2 - last.2).abs() < 2.)
            .map(|r| r.1)
            .fold(last.1, f64::min);
        let (left, _) = at(self, last.0, start, last.2)?;
        let (_, top) = at(self, first.0, first.1, first.2)?;
        let (_, bottom) = at(self, last.0, last.1, last.2 + last.4)?;
        Some((left, top, bottom))
    }
}

impl Workspace {
    /// Link from the inspector, the palette or Ctrl+Shift+K.
    pub fn open_link(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(self.active).and_then(File::word_mut) else {
            return;
        };
        if let Some(url) = tab.doc.link() {
            let width = f32::from(self.bounds.size.width).into();
            tab.link_anchor = tab.selection_anchor(&mut Host(w.text_system().clone()), width);
            tab.link_preview = Some(url);
            return cx.notify();
        }
        // A link needs words to sit on.
        if tab.doc.state().has_selection {
            self.edit_link(w, cx)
        }
    }

    fn edit_link(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(self.active).and_then(File::word_mut) else {
            return;
        };
        tab.link_preview = None;
        // Editing a link applies to all of it, as on main.
        tab.doc.select_link();
        let value = tab.doc.link().unwrap_or_default();
        let input = cx.new(|cx| gpui_component::input::InputState::new(w, cx).default_value(value));
        input.focus_handle(cx).focus(w, cx);
        self.dialog = Some(("Link".into(), input, None));
        cx.notify()
    }

    pub fn link_action(&mut self, a: LinkAction, w: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(self.active).and_then(File::word_mut) else {
            return;
        };
        match a {
            LinkAction::Open => {
                if let Some(url) = tab.link_preview.clone().filter(|u| openable(u)) {
                    cx.open_url(&url)
                }
            }
            LinkAction::Edit => return self.edit_link(w, cx),
            LinkAction::Remove => {
                tab.stamp();
                tab.link_preview = None;
                tab.doc.remove_link();
            }
        }
        self.focus_editor(w, cx);
        self.text_input_changed(w, cx)
    }

    /// The preview under the link at the caret.
    pub fn link_popover(&self, tab: &Tab, cx: &Context<Self>) -> Option<AnyElement> {
        let url = tab.link_preview.clone()?;
        let size = self.bounds.size;
        let at = tab.link_anchor?;
        let (x, y) = crate::word_hover::place(
            at,
            f32::from(size.width).into(),
            f32::from(size.height).into(),
        );
        let action = |id: &'static str, label: &'static str, a: LinkAction| {
            div()
                .id(id)
                .size(px(26.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .cursor_pointer()
                .text_color(tc().fg_muted)
                .hover(|s| s.bg(tc().field))
                .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
                .on_click(cx.listener(move |ws, _, w, cx| ws.link_action(a, w, cx)))
                .child(
                    crate::icons::icon(if a == LinkAction::Edit { "Pencil" } else { "X" })
                        .size(px(14.)),
                )
        };
        Some(
            div()
                .absolute()
                .left(px(x as f32))
                .map(|d| match y {
                    Ok(top) => d.top(px(top as f32)),
                    Err(bottom) => d.bottom(px(bottom as f32)),
                })
                .max_w(px(360.))
                .p(px(5.))
                .pl(px(10.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(9.))
                .bg(tc().raised)
                .shadow_lg()
                .border_1()
                .border_color(tc().line)
                .text_size(px(13.))
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("Open link")
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .cursor_pointer()
                        .text_color(tc().accent_ink)
                        .hover(|s| s.underline())
                        .on_click(
                            cx.listener(|ws, _, w, cx| ws.link_action(LinkAction::Open, w, cx)),
                        )
                        .child(url),
                )
                .child(action("Edit link", "Edit link", LinkAction::Edit))
                .child(action("Remove link", "Remove link", LinkAction::Remove))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use office_engine::measure::FixedMeasurer;
    use office_engine::pos::{Path, Pos, Selection};

    #[test]
    fn addresses_are_completed_as_main_does() {
        assert_eq!(normalize("example.com"), "https://example.com");
        assert_eq!(normalize("  example.com/a b "), "https://example.com/a b");
        assert_eq!(normalize("ada@example.com"), "mailto:ada@example.com");
        assert_eq!(normalize("#intro"), "#intro");
        assert_eq!(normalize("http://x.org"), "http://x.org");
        assert_eq!(normalize("ftp://x.org"), "ftp://x.org");
        assert_eq!(
            normalize("mailto:ada@example.com"),
            "mailto:ada@example.com"
        );
        // Not an email: no dot after the @, or a slash in it.
        assert_eq!(normalize("ada@localhost"), "https://ada@localhost");
        assert_eq!(normalize("x.org/@me"), "https://x.org/@me");
        assert_eq!(normalize(""), "");
        assert!(openable("https://x.org") && openable("mailto:a@b.c"));
        assert!(
            !openable("#intro") && !openable("file:///etc/passwd") && !openable("javascript:x")
        );
    }

    #[test]
    fn the_popover_sits_under_the_selection() {
        let mut host = FixedMeasurer::default();
        let mut t = Tab::blank();
        t.doc.insert_text("see example here");
        t.doc.layout(&mut host);
        t.doc.set_selection(Selection {
            anchor: Pos::new(Path::top(0), 4),
            focus: Pos::new(Path::top(0), 11),
        });
        let (left, top, bottom) = t.selection_anchor(&mut host, 1200.).unwrap();
        let r = t.doc.overlay(&mut host).rects[0];
        let (ox, oy) = t.page_origin(0, 1200.).unwrap();
        assert!((left - (ox + r.1)).abs() < 0.01);
        assert!((top - (oy + r.2)).abs() < 0.01 && (bottom - (oy + r.2 + r.4)).abs() < 0.01);
        // A caret: under its line.
        t.doc
            .set_selection(Selection::caret(Pos::new(Path::top(0), 2)));
        let (_, top, bottom) = t.selection_anchor(&mut host, 1200.).unwrap();
        assert!(bottom > top);
    }
}
