// The first-run setup, as main's src/components/Setup.tsx: four steps in a
// panel over the app (welcome, a look, AI agents and the last details), with
// dots between them and Enter to continue. There's no skipping: the last step
// asks about usage data. Settings › General › Welcome tour shows it again.
use super::*;
use crate::theme::Mode;

pub const STEPS: usize = 4;

/// What the last step reads from the system: the command line and the default apps.
#[derive(Default)]
pub struct SetupDetails {
    cli: Option<writan_services::cli::CliStatus>,
    /// Extensions Writan doesn't open yet; None until read.
    missing: Option<Vec<String>>,
    busy: bool,
    /// Windows opened its Settings to confirm each type.
    windows_note: bool,
}

/// The kinds the default-app row covers, as main's: each by its extension, pictures last.
fn default_exts(latex: bool) -> Vec<String> {
    crate::ui::settings::KINDS
        .iter()
        .filter(|k| k.0 != "latex" || latex)
        .filter(|k| k.0 != "csv")
        .map(|k| k.3[0].to_owned())
        .collect()
}

/// "For .docx, .pptx, … and image files in your file manager."
pub(crate) fn defaults_hint(exts: &[String]) -> String {
    let mut names: Vec<String> = exts
        .iter()
        .filter(|e| e.as_str() != "png")
        .map(|e| format!(".{e}"))
        .collect();
    if exts.iter().any(|e| e == "png") {
        names.push("image".into());
    }
    let list = match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        Some((last, _)) => last.clone(),
        None => String::new(),
    };
    let place = if cfg!(target_os = "macos") {
        " in Finder"
    } else if cfg!(target_os = "linux") {
        " in your file manager"
    } else {
        ""
    };
    format!("For {list} files{place}.")
}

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
            if step == STEPS - 1 {
                self.read_setup_details(cx)
            }
        }
        cx.notify()
    }

    fn read_setup_details(&mut self, cx: &mut Context<Self>) {
        self.setup_details.cli = Some(writan_services::cli::cli_status(
            writan_services::Services::new(|_, _| {}),
        ));
        let exts = default_exts(self.prefs.latex_on());
        cx.spawn(async move |this, cx| {
            let found = writan_services::remote::client::run(async move {
                Ok(writan_services::defaults::default_apps(
                    writan_services::Services::new(|_, _| {}),
                    exts,
                )
                .await)
            })
            .await
            .unwrap_or_default();
            let _ = this.update(cx, |app, cx| {
                // Linux can't always tell: an unknown type is offered too.
                app.setup_details.missing = Some(
                    found
                        .into_iter()
                        .filter(|d| d.is_default != Some(true))
                        .map(|d| d.ext)
                        .collect(),
                );
                cx.notify()
            });
        })
        .detach();
    }

    fn setup_make_default(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let exts = self.setup_details.missing.clone().unwrap_or_default();
        self.setup_details.busy = true;
        cx.spawn_in(w, async move |this, cx| {
            let done =
                writan_services::remote::client::run(writan_services::defaults::set_default_apps(
                    writan_services::Services::new(|_, _| {}),
                    exts,
                ))
                .await;
            let _ = this.update_in(cx, |app, w, cx| {
                app.setup_details.busy = false;
                match done {
                    Ok(_) => app.setup_details.windows_note = cfg!(windows),
                    Err(e) => {
                        let mut ask = crate::prompt::Ask::notice(e, None);
                        ask.kind = crate::prompt::Kind::Error;
                        drop(crate::prompt::ask(ask, w, cx));
                    }
                }
                app.read_setup_details(cx)
            });
        })
        .detach()
    }

    fn setup_install_cli(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.setup_details.busy = true;
        cx.spawn_in(w, async move |this, cx| {
            let done = writan_services::remote::client::run(writan_services::cli::cli_install(
                writan_services::Services::new(|_, _| {}),
            ))
            .await;
            let _ = this.update_in(cx, |app, w, cx| {
                app.setup_details.busy = false;
                if let Err(e) = done {
                    let mut ask =
                        crate::prompt::Ask::notice("Couldn\u{2019}t install the command", Some(&e));
                    ask.kind = crate::prompt::Kind::Error;
                    drop(crate::prompt::ask(ask, w, cx));
                }
                app.read_setup_details(cx)
            });
        })
        .detach()
    }

    /// Main's last-step rows for the default apps, the writan command and LaTeX.
    fn setup_system_rows(
        &self,
        cx: &Context<Self>,
    ) -> Vec<(&'static str, String, String, AnyElement)> {
        use crate::ui::settings::{Variant, btn, on, switch};
        let d = &self.setup_details;
        let c = tc();
        let done = |label: &str| {
            row()
                .gap(px(6.))
                .text_color(c.fg_muted)
                .child(icon("Check").size(px(14.)))
                .child(label.to_owned())
                .into_any_element()
        };
        let mut rows = vec![];
        let exts = default_exts(self.prefs.latex_on());
        let hint = if d.windows_note {
            "Choose Writan for each file type in the Windows Settings window that opened.".into()
        } else {
            defaults_hint(&exts)
        };
        let control = match &d.missing {
            None => div().into_any_element(),
            Some(m) if m.is_empty() => done("Done"),
            Some(_) => btn(
                "setup-defaults",
                "Make default",
                Variant::Plain,
                !d.busy,
                cx,
                on(|app, w, cx| app.setup_make_default(w, cx)),
            )
            .into_any_element(),
        };
        rows.push((
            "AppWindow",
            "Make Writan the default app".into(),
            hint,
            control,
        ));
        if let Some(cli) = d.cli.as_ref().filter(|s| s.supported || s.installed) {
            let hint = if cli.taken {
                format!("Something else is already at {}.", cli.path)
            } else if cli.supported && !cli.installed {
                "writan . opens the folder you\u{2019}re in. Asks for your password.".into()
            } else {
                "writan . opens the folder you\u{2019}re in.".into()
            };
            let control = if cli.supported && !cli.taken && (!cli.installed || cli.outdated) {
                btn(
                    "setup-cli",
                    if cli.outdated { "Update" } else { "Install" },
                    Variant::Plain,
                    !d.busy,
                    cx,
                    on(|app, w, cx| app.setup_install_cli(w, cx)),
                )
                .into_any_element()
            } else if cli.installed {
                done("Installed")
            } else {
                div().into_any_element()
            };
            rows.push(("SquareTerminal", "Terminal command".into(), hint, control));
        }
        let latex = self.prefs.latex_on();
        let needs_tex = latex && self.tex.status.as_ref().is_some_and(|s| !s.installed);
        let hint = if self.tex.installing.is_some() {
            "Installing TeX\u{2026}".into()
        } else if needs_tex {
            "TeX isn\u{2019}t installed yet, so documents can\u{2019}t compile.".into()
        } else {
            "Edit .tex files with the PDF beside them.".into()
        };
        let mut control = row().gap(px(8.));
        if needs_tex || self.tex.installing.is_some() {
            let label = if self.tex.installing.is_some() {
                "Show progress"
            } else {
                "Install TeX\u{2026}"
            };
            if self.tex.installing.is_some() || !crate::typeset::install_choices().is_empty() {
                control = control.child(btn(
                    "setup-tex",
                    label,
                    Variant::Plain,
                    true,
                    cx,
                    on(|app, _, cx| app.tex_offer(cx)),
                ));
            }
        }
        control = control.child(switch(
            "setup-latex",
            latex,
            "Use LaTeX",
            true,
            cx,
            on(move |app, w, cx| {
                if latex {
                    app.turn_off_latex(w, cx)
                } else {
                    app.set_latex(true, cx)
                }
            }),
        ));
        rows.push((
            "Sigma",
            "Write LaTeX".into(),
            hint,
            control.into_any_element(),
        ));
        rows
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
                            .children(self.setup_system_rows(cx).into_iter().map(
                                |(ico, title, hint, control)| detail(ico, &title, &hint, control),
                            ))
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
                                .aria_label("Back")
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
                            .aria_label(if last { "Start" } else { "Continue" })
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

#[cfg(test)]
mod tests {
    use super::{default_exts, defaults_hint};

    #[test]
    fn the_default_app_row_names_each_type_and_pictures_last() {
        let exts = default_exts(false);
        assert!(!exts.contains(&"tex".to_owned()) && !exts.contains(&"csv".to_owned()));
        assert!(default_exts(true).contains(&"tex".to_owned()));
        let hint = defaults_hint(&exts);
        assert!(hint.starts_with("For .docx, .pptx, .xlsx, .pdf, .md, .txt and image files"));
    }
}
