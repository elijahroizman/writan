// Settings › LaTeX: whether LaTeX is on, which TeX compiles and how soon the PDF updates. Main
// had LaTeX as its one optional plugin; here it's a feature behind one switch, off until it's
// turned on, as main's plugin was. With it off, .tex files open as plain text and the LaTeX
// entries leave Home, New and the palette. Turning it off can remove TeX too.
use super::settings::{on, row_of, section, switch};
use super::*;
use std::sync::atomic::{AtomicU8, Ordering};

/// Whether LaTeX is on, for code that has no preferences at hand: 0 not read yet, 1 on, 2 off.
static LATEX: AtomicU8 = AtomicU8::new(0);

/// Whether the Tauri app had its LaTeX plugin on (`workspace.plugins`).
fn carried_over() -> bool {
    crate::migrate::legacy("workspace.plugins")
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .is_some_and(|v| v["latex"] == true)
}

impl crate::storage::Preferences {
    /// Whether LaTeX documents are offered.
    pub fn latex_on(&self) -> bool {
        let on = self
            .latex
            .unwrap_or_else(|| match LATEX.load(Ordering::Relaxed) {
                1 => true,
                2 => false,
                _ => carried_over(),
            });
        LATEX.store(if on { 1 } else { 2 }, Ordering::Relaxed);
        on
    }
}

/// Whether LaTeX is on: opening a .tex file gives a LaTeX tab, not plain text.
pub fn latex_enabled() -> bool {
    match LATEX.load(Ordering::Relaxed) {
        1 => true,
        2 => false,
        _ => crate::storage::Preferences::read().latex_on(),
    }
}

impl Workspace {
    pub(crate) fn set_latex(&mut self, on: bool, cx: &mut Context<Self>) {
        self.prefs.latex = Some(on);
        LATEX.store(if on { 1 } else { 2 }, Ordering::Relaxed);
        self.save_preferences();
        if on {
            self.tex_look(cx);
            // As main's: turning LaTeX on offers TeX when the computer has none.
            cx.spawn(async move |this, cx| {
                let status = writan_services::remote::client::run(async {
                    Ok(writan_services::tex::tex_status().await)
                })
                .await
                .unwrap_or_default();
                let _ = this.update(cx, |app, cx| {
                    if !status.installed
                        && app.prefs.latex_on()
                        && !crate::typeset::install_choices().is_empty()
                    {
                        app.tex_offer(cx)
                    }
                });
            })
            .detach();
        }
        cx.notify()
    }
    /// Turns LaTeX off. Its tabs close first, and TeX can go too.
    pub(crate) fn turn_off_latex(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let open: Vec<usize> = (0..self.tabs.len())
            .filter(|&i| file::extension(self.tabs[i].name()) == "tex")
            .collect();
        if !open.is_empty() {
            let tabs = if open.len() == 1 {
                format!("“{}”", self.tabs[open[0]].title())
            } else {
                format!("{} tabs", open.len())
            };
            let ask = crate::prompt::Ask::confirm(
                format!("Close {tabs} and turn off LaTeX?"),
                Some(&format!(
                    "LaTeX can’t turn off while {tabs} {} open. Writan asks before closing anything with unsaved changes.",
                    if open.len() == 1 { "is" } else { "are" }
                )),
                if open.len() == 1 {
                    "Close Tab"
                } else {
                    "Close Tabs"
                },
                false,
            );
            return self.ask(ask, w, cx, |app, answer, w, cx| {
                if answer != 1 {
                    return;
                }
                // Clean tabs close now; one with changes asks, and LaTeX stays on until it's closed.
                for i in (0..app.tabs.len()).rev() {
                    if file::extension(app.tabs[i].name()) != "tex" {
                        continue;
                    }
                    app.active = i;
                    if app.tabs[i].dirty(cx) {
                        return app.action("Close", w, cx);
                    }
                    app.action("Discard", w, cx);
                }
                app.turn_off_latex(w, cx)
            });
        }
        // LaTeX uses the computer's own TeX; offer to remove that too.
        let mut ask = crate::prompt::Ask::warning("Turn off LaTeX?")
            .message("LaTeX documents will open as plain text.")
            .cancel("Cancel");
        let remove =
            self.tex.removal.is_some() && self.tex.status.as_ref().is_some_and(|s| s.installed);
        if remove {
            ask = ask.danger("Turn Off and Remove TeX");
        }
        ask = ask.primary("Turn Off");
        self.ask(ask, w, cx, move |app, answer, w, cx| {
            match (answer, remove) {
                (1, true) => {
                    app.set_latex(false, cx);
                    app.tex_remove(w, cx)
                }
                (1, false) | (2, true) => app.set_latex(false, cx),
                _ => {}
            }
        });
    }

    pub fn settings_latex(&self, cx: &Context<Self>) -> Div {
        let latex = self.prefs.latex_on();
        let control = switch(
            "latex-on",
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
        );
        let mut rows = vec![row_of(
            "LaTeX",
            Some("Write LaTeX and watch the PDF update as you go. Compiles with the TeX on your computer (MacTeX, MiKTeX or TeX Live), which Writan can install. .tex, License: MIT".into()),
            Some(control.into_any_element()),
        )];
        if latex {
            rows.push(
                div()
                    .px(px(16.))
                    .py(px(10.))
                    .child(self.tex_settings(cx))
                    .into_any_element(),
            );
        }
        div().child(section(
            "LaTeX",
            Some("Off until you turn it on.".into()),
            None,
            rows,
        ))
    }
}
