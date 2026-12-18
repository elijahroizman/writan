// Focus mode and typewriter scrolling for Word, following main's
// state/focus.ts, components/FocusMode.tsx and revealCaret in Pages.tsx.
// Focus mode hides the panels and veils every paragraph but the caret's.
// Typewriter scrolling keeps the caret's line 45% down the view.
use super::*;
use office_word::view::Overlay;

/// Where typewriter scrolling keeps the caret: this far down the visible area.
pub const TYPEWRITER_LINE: f64 = 0.45;
/// Room above the first page and below the last while typewriter scrolling
/// is on, as fractions of the view's height, so either end can sit at the
/// typewriter line. Main pads the pages with 40vh and 50vh.
const PAD_TOP: f64 = 0.40;
const PAD_BOTTOM: f64 = 0.50;
/// Main's veil: the page's white at 70%.
pub const VEIL: u32 = 0xffffffb3;

/// What the Word view draws and how it scrolls, copied from the workspace.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct View {
    pub typewriter: bool,
    /// Focus mode is on with dimming.
    pub veil: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FocusCommand {
    Toggle,
    Exit,
    Typewriter,
    Dim,
}

impl FocusCommand {
    pub fn parse(cmd: &str) -> Option<Self> {
        Some(match cmd {
            "Focus mode" => Self::Toggle,
            "Exit focus mode" => Self::Exit,
            "Typewriter" => Self::Typewriter,
            "Focus dim" => Self::Dim,
            _ => return None,
        })
    }
}

/// The scroll position that shows the caret, or None when it already shows.
/// `top` and `h` are the caret's place in the document, `height` the view's
/// height in screen pixels. Without typewriter scrolling the view moves only
/// once the caret nears an edge, keeping main's screen-space margins.
pub fn reveal_scroll(
    top: f64,
    h: f64,
    scroll: f64,
    zoom: f64,
    height: f64,
    typewriter: bool,
) -> Option<f64> {
    if typewriter {
        let want = top + h / 2. - height * TYPEWRITER_LINE / zoom;
        return ((want - scroll).abs() * zoom > 2.).then_some(want);
    }
    let y = (top - scroll) * zoom;
    if y < 24. {
        Some((top - 48. / zoom).max(0.))
    } else if y + h * zoom > height - 72. {
        Some((top + h + (96. - height) / zoom).max(0.))
    } else {
        None
    }
}

/// The scroll range in document units for a document `total` tall in a view
/// `height` tall, with typewriter scrolling's extra room at both ends.
pub fn scroll_range(total: f64, height: f64, typewriter: bool) -> (f64, f64) {
    if typewriter {
        (
            -height * PAD_TOP,
            (total - height + height * PAD_BOTTOM).max(0.),
        )
    } else {
        (0., (total - height).max(0.))
    }
}

/// The parts of page `page` (`w` by `h`) that focus mode veils: all of it but
/// a band across the caret's paragraph, or the caret's line in an empty one.
pub fn veils(page: usize, w: f64, h: f64, overlay: &Overlay) -> Vec<(f64, f64, f64, f64)> {
    let band = if overlay.paragraph.is_empty() {
        overlay
            .caret
            .filter(|c| c.0 == page)
            .map(|(_, _, y, ch)| (y, ch))
    } else {
        overlay
            .paragraph
            .iter()
            .find(|b| b.0 == page)
            .map(|&(_, _, y, _, bh)| (y, bh))
    };
    match band {
        None => vec![(0., 0., w, h)],
        Some((y, bh)) => {
            let (top, bottom) = ((y - 3.).max(0.), (y + bh + 3.).min(h));
            [(0., 0., w, top), (0., bottom, w, h - bottom)]
                .into_iter()
                .filter(|r| r.3 > 0.)
                .collect()
        }
    }
}

impl Workspace {
    pub fn focus_command(&mut self, c: FocusCommand) {
        match c {
            FocusCommand::Toggle => self.focus_mode = !self.focus_mode,
            FocusCommand::Exit => self.focus_mode = false,
            FocusCommand::Typewriter => {
                self.prefs.typewriter = !self.prefs.typewriter;
                self.save_preferences()
            }
            FocusCommand::Dim => {
                self.prefs.focus_dim = !self.prefs.focus_dim;
                self.save_preferences()
            }
        }
    }
    /// Focus mode applies to Word tabs only.
    pub fn in_focus_mode(&self) -> bool {
        // Every kind of file, as main's; Home has nothing to focus on.
        self.focus_mode && self.active < self.tabs.len()
    }
    pub fn word_view(&self) -> View {
        View {
            typewriter: self.prefs.typewriter,
            veil: self.focus_mode && self.prefs.focus_dim,
        }
    }
    /// Focus mode's controls along the top, shown while the pointer is there.
    pub fn focus_hud(&self, cx: &Context<Self>) -> Stateful<Div> {
        let word = matches!(self.tabs.get(self.active), Some(File::Word(_)));
        let hud = |cmd: &'static str, icon_name: &'static str, label: &'static str, on: bool| {
            let tip = match shortcuts::hint(&self.prefs.shortcuts, cmd).filter(|k| !k.is_empty()) {
                Some(k) if cmd == "Focus mode" => format!("{label} ({k}) or Esc"),
                Some(k) => format!("{label} ({k})"),
                None if cmd == "Focus mode" => format!("{label} or Esc"),
                None => label.to_owned(),
            };
            let cmd = if cmd == "Focus mode" {
                "Exit focus mode"
            } else {
                cmd
            };
            row()
                .id(cmd)
                .h(px(26.))
                .px(px(9.))
                .gap(px(5.))
                .rounded(px(7.))
                .cursor_pointer()
                .text_size(px(12.))
                .text_color(if on { tc().fg } else { tc().fg_faint })
                .when(on, |e| e.bg(tc().accent_soft))
                .hover(|s| s.bg(tc().hover).text_color(tc().fg))
                .child(icon(icon_name).size(px(14.)))
                .child(match cmd {
                    "Typewriter" => "Typewriter",
                    "Focus dim" => "Dim",
                    _ => "Exit",
                })
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                })
                .on_click(cx.listener(move |a, _, w, cx| a.action(cmd, w, cx)))
        };
        // A strip across the top wakes the controls, as main's pointer check does.
        row()
            .id("focus-hud-zone")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .right(px(0.))
            .h(px(96.))
            .pt(px(10.))
            .justify_center()
            .items_start()
            .occlude()
            .opacity(0.)
            .hover(|s| s.opacity(1.))
            .child(
                row()
                    .gap(px(2.))
                    .p(px(4.))
                    .rounded(px(10.))
                    .bg(tc().raised)
                    .shadow_lg()
                    .child(
                        div()
                            .px(px(8.))
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tc().fg_faint)
                            .child("Focus"),
                    )
                    // Typewriter scrolling and dimming follow a Word document's caret.
                    .when(word, |r| {
                        r.child(hud(
                            "Typewriter",
                            "AlignVerticalJustifyCenter",
                            "Typewriter scrolling",
                            self.prefs.typewriter,
                        ))
                        .child(hud(
                            "Focus dim",
                            "Eye",
                            "Dim other paragraphs",
                            self.prefs.focus_dim,
                        ))
                        .child(div().w(px(1.)).h(px(18.)).mx(px(4.)).bg(tc().selected))
                    })
                    .child(hud("Focus mode", "X", "Leave focus mode", false)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{FocusCommand, Overlay, reveal_scroll, scroll_range, veils};

    #[test]
    fn typewriter_keeps_the_caret_at_45_percent() {
        // A caret 20 high at 1000 in an 800 pixel view at 100%.
        let want = reveal_scroll(1000., 20., 0., 1., 800., true).unwrap();
        assert_eq!(want, 1000. + 10. - 360.);
        // At 200% the same line sits at the same height on screen.
        let want2 = reveal_scroll(1000., 20., 0., 2., 800., true).unwrap();
        assert_eq!(((1000. + 10.) - want2) * 2., 360.);
        // Already there: no scroll, as main skips moves of 2 pixels or less.
        assert_eq!(reveal_scroll(1000., 20., want, 1., 800., true), None);
    }

    #[test]
    fn plain_reveal_scrolls_only_near_an_edge() {
        assert_eq!(reveal_scroll(300., 20., 0., 1., 800., false), None);
        assert_eq!(reveal_scroll(1000., 20., 0., 1., 800., false), Some(316.));
        assert_eq!(reveal_scroll(100., 20., 500., 1., 800., false), Some(52.));
    }

    #[test]
    fn typewriter_room_lets_the_first_line_reach_the_line() {
        let (min, max) = scroll_range(5000., 800., true);
        assert_eq!((min, max), (-320., 4600.));
        // The first line of a page with a 96 pixel margin can sit at 45%.
        let first = reveal_scroll(24. + 96., 20., 0., 1., 800., true).unwrap();
        assert!(first >= min);
        assert_eq!(scroll_range(5000., 800., false), (0., 4200.));
        assert_eq!(scroll_range(100., 800., false), (0., 0.));
    }

    #[test]
    fn veils_leave_a_band_on_the_caret_paragraph() {
        let mut o = Overlay {
            paragraph: vec![(1, 96., 200., 600., 40.)],
            caret: Some((1, 100., 210., 16.)),
            ..Default::default()
        };
        assert_eq!(veils(0, 816., 1056., &o), vec![(0., 0., 816., 1056.)]);
        assert_eq!(
            veils(1, 816., 1056., &o),
            vec![(0., 0., 816., 197.), (0., 243., 816., 813.)]
        );
        // An empty paragraph has no boxes, so the band is the caret's line.
        o.paragraph.clear();
        assert_eq!(
            veils(1, 816., 1056., &o),
            vec![(0., 0., 816., 207.), (0., 229., 816., 827.)]
        );
    }

    #[test]
    fn commands_parse() {
        assert_eq!(
            FocusCommand::parse("Focus mode"),
            Some(FocusCommand::Toggle)
        );
        assert_eq!(
            FocusCommand::parse("Typewriter"),
            Some(FocusCommand::Typewriter)
        );
        assert_eq!(FocusCommand::parse("Focus dim"), Some(FocusCommand::Dim));
        assert_eq!(
            FocusCommand::parse("Exit focus mode"),
            Some(FocusCommand::Exit)
        );
        assert_eq!(FocusCommand::parse("Focus"), None);
    }
}
