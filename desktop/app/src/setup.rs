// The first-run setup, as main's src/components/Setup.tsx: four steps in a
// panel over the app (welcome, a look, AI agents and the last details), with
// dots between them and Enter to continue. There's no skipping: the last step
// asks about usage data. Settings › General › Welcome tour shows it again.
use super::*;
use crate::theme::Mode;

pub const STEPS: usize = 4;

impl Workspace {
    pub fn start_setup(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        self.setup = Some(0);
        cx.notify()
    }

    fn setup_step(&mut self, step: usize, cx: &mut Context<Self>) {
        if step >= STEPS {
            self.setup = None;
            self.prefs.setup_done = true;
            // The usage data choice is made: what the switch showed.
            let on = self.analytics_on();
            self.set_analytics(on);
            let latex = self.prefs.latex_on();
            self.track(
                "onboarding_finished",
                serde_json::json!({
                    "steps_seen": STEPS,
                    "steps_total": STEPS,
                    "agents_connected": 0,
                    "latex_enabled": latex,
                    "cli_installed": false,
                    "upgraded": false,
                }),
            );
        } else {
            self.setup = Some(step);
        }
        cx.notify()
    }

    /// Enter continues, as on main.
    pub fn setup_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(step) = self.setup else { return false };
        if key.key == "enter" {
            self.setup_step(step + 1, cx);
        }
        true
    }

    pub fn setup_layer(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let step = self.setup?;
        let c = tc();
        let head = |title: &str, line: &str| {
            col()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c.fg)
                        .child(title.to_owned()),
                )
                .child(div().text_color(c.fg_muted).child(line.to_owned()))
        };
        let page = match step {
            0 => col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(18.))
                .child(
                    row()
                        .size(px(64.))
                        .rounded(px(14.))
                        .border_1()
                        .border_color(c.line)
                        .justify_center()
                        .child(logo(44.)),
                )
                .child(head(
                    "Welcome to Writan",
                    "Word, PowerPoint, Excel and PDF, on your computer.",
                )),
            1 => {
                let mode = match self.prefs.theme_mode {
                    Mode::System => 0,
                    Mode::Light => 1,
                    Mode::Dark => 2,
                };
                let mut themes = vec![];
                themes.extend(self.themes.omarchy.clone());
                themes.extend(crate::theme::presets());
                col()
                    .flex_1()
                    .items_center()
                    .gap(px(14.))
                    .pt(px(40.))
                    .child(head(
                        "Pick a look",
                        "You can change it any time in Settings.",
                    ))
                    .child(crate::ui::settings::mode_picker(mode, cx))
                    .child(self.theme_grid(&themes, false, cx).max_w(px(620.)))
            }
            2 => col()
                .flex_1()
                .items_center()
                .gap(px(14.))
                .pt(px(40.))
                .child(head(
                    "AI agents",
                    "They edit beside you. Connect one now or later in Settings.",
                ))
                .child(self.setup_agents(cx)),
            _ => {
                let nightly = self.prefs.update_channel == "nightly";
                let analytics = self.analytics_on();
                let detail =
                    |icon_name: &'static str, title: &str, hint: &str, control: AnyElement| {
                        row()
                            .w_full()
                            .gap(px(12.))
                            .py(px(10.))
                            .child(
                                row()
                                    .size(px(30.))
                                    .rounded(px(8.))
                                    .bg(c.hover)
                                    .justify_center()
                                    .text_color(c.fg_muted)
                                    .child(icon(icon_name).size(px(16.))),
                            )
                            .child(
                                col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.))
                                    .child(title.to_owned())
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(c.fg_muted)
                                            .child(hint.to_owned()),
                                    ),
                            )
                            .child(control)
                    };
                col()
                    .flex_1()
                    .items_center()
                    .gap(px(14.))
                    .pt(px(40.))
                    .child(head("Last details", "All of these are in Settings too."))
                    .child(
                        col()
                            .w(px(460.))
                            .child(detail(
                                "Download",
                                "Updates",
                                if nightly {
                                    "New features as soon as they land. May break things."
                                } else {
                                    "Tested releases."
                                },
                                crate::ui::settings::channel_picker(nightly, cx).into_any_element(),
                            ))
                            .child(detail(
                                "ChartBar",
                                "Send anonymous usage data",
                                "Never your documents or their names.",
                                crate::ui::settings::analytics_switch(analytics, cx)
                                    .into_any_element(),
                            )),
                    )
            }
        };
        let mut dots = row().gap(px(6.));
        for i in 0..STEPS {
            dots = dots.child(
                div()
                    .id(("setup-dot", i))
                    .role(Role::Tab)
                    .aria_label(SharedString::from(format!("Step {}", i + 1)))
                    .aria_selected(i == step)
                    .h(px(7.))
                    .w(px(if i == step { 16. } else { 7. }))
                    .rounded_full()
                    .bg(if i == step { c.fg_muted } else { c.press })
                    .when(i <= step, |d| {
                        d.cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| this.setup_step(i, cx)))
                    }),
            );
        }
        let last = step + 1 == STEPS;
        let foot = row()
            .w_full()
            .px(px(28.))
            .pb(px(22.))
            .child(div().w(px(160.)))
            .child(spacer())
            .child(dots)
            .child(spacer())
            .child(
                row()
                    .w(px(160.))
                    .justify_end()
                    .gap(px(8.))
                    .when(step > 0, |d| {
                        d.child(
                            div()
                                .id("setup-back")
                                .role(Role::Button)
                                .px(px(11.))
                                .h(px(28.))
                                .flex()
                                .items_center()
                                .rounded(px(7.))
                                .cursor_pointer()
                                .text_color(c.fg_muted)
                                .hover(|s| s.bg(c.hover).text_color(c.fg))
                                .on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.setup_step(step - 1, cx)
                                    }),
                                )
                                .child("Back"),
                        )
                    })
                    .child(
                        div()
                            .id("setup-continue")
                            .role(Role::Button)
                            .px(px(18.))
                            .h(px(30.))
                            .flex()
                            .items_center()
                            .rounded(px(7.))
                            .cursor_pointer()
                            .bg(c.accent)
                            .text_color(c.accent_fg)
                            .font_weight(FontWeight::MEDIUM)
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.setup_step(step + 1, cx)),
                            )
                            .child(if last { "Start" } else { "Continue" }),
                    ),
            );
        Some(
            div()
                .id("setup-layer")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(c.scrim)
                .child(
                    col()
                        .id("setup")
                        .role(Role::Dialog)
                        .aria_label("Welcome to Writan")
                        .w(px(680.))
                        .h(px(540.))
                        .rounded(px(14.))
                        .bg(c.panel)
                        .border_1()
                        .border_color(c.line)
                        .shadow_lg()
                        .child(page)
                        .child(foot),
                )
                .into_any_element(),
        )
    }
}
