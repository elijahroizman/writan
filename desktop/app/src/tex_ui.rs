// A LaTeX tab on screen, as main's plugins/latex/editor.ts and
// src/components/TexInstall.tsx: the sidebar's PDF, Problems and Outline
// sections, the source beside Writan's PDF viewer, the view switch, the engine
// menu, and the install and remove dialogs.
use super::*;
use crate::{
    file::SourceMode,
    tex_log::Severity,
    tex_outline::{ENGINES, engine_label},
    typeset::{self, Stage, install_choices, tex_tab},
};
use gpui_component::input::Editor;

const RED: u32 = 0xd93036;
const AMBER: u32 = 0xb86e00;

/// A sidebar row that does nothing yet, drawn like a button.
fn idle(label: &'static str) -> Div {
    row()
        .h(px(28.))
        .px(px(8.))
        .rounded(px(7.))
        .text_color(tc().fg_faint)
        .child(label)
}

fn hint(text: &'static str) -> Div {
    div()
        .px(px(8.))
        .py(px(4.))
        .text_size(px(12.))
        .text_color(tc().fg_faint)
        .child(text)
}

fn size(bytes: u64) -> String {
    let mb = bytes as f64 / 1_048_576.;
    if mb >= 1024. {
        format!("{:.1} GB", mb / 1024.)
    } else {
        format!("{mb:.0} MB")
    }
}

impl Workspace {
    pub(super) fn tex_body(
        &mut self,
        [left, _]: [bool; 2],
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        // Pages record where they are as they paint, and follow the zoom. Fit
        // fits the pane the preview has, measured as it paints.
        if let Some(File::Other(n)) = self.tabs.get_mut(self.active) {
            let (fit, zoom) = (n.fit, n.zoom);
            let pane = match &n.model {
                Model::Source {
                    typeset: Some(t), ..
                } => t.pane.get(),
                _ => Size::default(),
            };
            if let (Some(pages), Some(p)) = (&mut n.pages, typeset::viewed(&mut n.model)) {
                p.view.bounds.clear();
                let zoom = if fit {
                    typeset::fit_zoom(pane, p)
                } else {
                    zoom
                };
                pages.sync(p, zoom);
            }
        }
        let tab = &self.tabs[self.active];
        crate::set_title(w, format!("{} — Writan", tab.title()));
        let File::Other(n) = tab else { unreachable!() };
        let Model::Source {
            state,
            mode,
            typeset: Some(tex),
            ..
        } = &n.model
        else {
            unreachable!()
        };
        let mode = *mode;
        let mut body = row().size_full();
        if left {
            body = body.child(self.tex_sidebar(tex, mode, cx));
        }
        let mut content = div()
            .flex_1()
            .min_h_0()
            .flex()
            .overflow_hidden()
            .bg(tc().block)
            .rounded(px(10.))
            .mt(px(8.))
            .mr(px(8.))
            .when(!left, |d| d.ml(px(8.)));
        // The source stays in the tree while it has focus, so undo works from PDF view.
        if mode == SourceMode::Read && state.focus_handle(cx).is_focused(w) {
            content = content.child(
                div()
                    .absolute()
                    .size(px(1.))
                    .overflow_hidden()
                    .opacity(0.)
                    .child(Editor::new(state).size_full()),
            );
        }
        if mode != SourceMode::Read {
            content = content.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .p(px(14.))
                    // Tab picks a suggestion, then moves through a command's arguments.
                    .capture_action(cx.listener(
                        |app, _: &gpui_base::input::IndentInline, w, cx| {
                            if app.tex_tab_key(w, cx) {
                                cx.stop_propagation()
                            }
                        },
                    ))
                    .child(Editor::new(state).size_full()),
            );
        }
        if mode != SourceMode::Edit {
            let mut pane = div()
                .id("tex-preview")
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .bg(tc().field)
                .when(mode == SourceMode::Split, |d| {
                    d.border_l_1().border_color(tc().line)
                });
            let measured = tex.pane.clone();
            let entity = cx.entity().downgrade();
            pane = pane.child(
                canvas(
                    move |b, _, cx| {
                        if measured.replace(b.size) != b.size {
                            let _ = entity.update(cx, |_, cx| cx.notify());
                        }
                    },
                    |_, _, _, _| (),
                )
                .absolute()
                .inset_0(),
            );
            let shown = tex.preview.as_ref().filter(|o| !o.hidden);
            if let (Some(out), Some(pages)) = (shown, &n.pages) {
                let view = cx.entity();
                let mark = tex.mark;
                let size = out.picture.page_size(mark.map_or(0, |m| m.0));
                pane = pane
                    .child(pages.render(cx))
                    // Show in PDF marks the point it found for two seconds.
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |_, _, w, cx| {
                                let (Some((page, x, y)), Some(size)) = (mark, size) else {
                                    return;
                                };
                                let bounds = view.update(cx, |app, _| {
                                    let n = app.tabs.get_mut(app.active)?.native()?;
                                    let p = typeset::viewed(&mut n.model)?;
                                    p.view.bounds.iter().find(|(i, _)| *i == page).map(|b| b.1)
                                });
                                let Some(b) = bounds else { return };
                                let unit = f32::from(b.size.width) / size.0;
                                let at = b.origin + point(px(x * unit), px(y * unit));
                                let r = px(12.);
                                let rect = Bounds::new(
                                    at - point(r, px(24. * 0.65)),
                                    gpui::size(r * 2., r * 2.),
                                );
                                w.paint_quad(quad(
                                    rect,
                                    r,
                                    tc().accent_soft,
                                    px(2.),
                                    tc().accent,
                                    BorderStyle::Solid,
                                ));
                            },
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .capture_any_mouse_down(cx.listener(|app, _, _, _| app.tex_cancel_click()))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|app, e: &MouseUpEvent, w, cx| {
                            let m = e.modifiers;
                            if e.click_count == 1 && !(m.shift || m.control || m.alt || m.platform)
                            {
                                app.tex_click(e.position, w, cx)
                            }
                        }),
                    );
            }
            if let Some(text) = tex.empty.filter(|_| shown.is_none()) {
                pane = pane.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .p(px(24.))
                        .text_color(tc().fg_faint)
                        .child(text),
                );
            }
            content = content.child(pane);
        }
        let footer = row()
            .h(px(32.))
            .px(px(12.))
            .text_size(px(12.))
            .text_color(tc().fg_faint)
            .child(spacer())
            .children(
                [
                    (SourceMode::Read, "Read", "PDF"),
                    (SourceMode::Split, "Edit with preview", "Source and PDF"),
                    (SourceMode::Edit, "Edit source", "Source"),
                ]
                .into_iter()
                .map(|(m, cmd, label)| {
                    button(cmd, cx)
                        .px(px(9.))
                        .child(label)
                        .when(m == mode, |e| {
                            e.bg(tc().accent_soft).text_color(tc().accent_ink)
                        })
                }),
            );
        body.child(col().flex_1().min_w_0().h_full().child(content).child(
            footer.when(self.in_focus_mode(), |f| {
                f.opacity(0.).hover(|s| s.opacity(1.))
            }),
        ))
    }

    fn tex_sidebar(
        &self,
        tex: &typeset::Typeset,
        mode: SourceMode,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let host = &self.tex;
        let installed = host.status.as_ref().is_none_or(|s| s.installed);
        let engine = if tex.engine_picked.is_empty() {
            format!("Automatic ({})", engine_label(tex.engine_auto))
        } else {
            engine_label(tex.engine_picked).to_owned()
        };
        let pdf = tex.pdf.is_some();
        let mut actions = card("PDF")
            .child(
                div()
                    .px(px(8.))
                    .text_size(px(12.))
                    .text_color(if tex.compiling.is_some() {
                        tc().accent_ink
                    } else {
                        tc().fg_muted
                    })
                    .child(tex.status(host)),
            )
            .child(
                row()
                    .gap(px(8.))
                    .px(px(8.))
                    .child(div().text_color(tc().fg_faint).child("Engine"))
                    .child(
                        button("TeX engine", cx)
                            .flex_1()
                            .min_w_0()
                            .h(px(30.))
                            .bg(tc().field)
                            .text_color(tc().fg)
                            .px(px(10.))
                            .gap(px(4.))
                            .child(div().flex_1().min_w_0().truncate().child(engine))
                            .child(icon("ChevronDown").size(px(14.)).text_color(tc().fg_faint)),
                    ),
            );
        if !installed && !install_choices().is_empty() {
            actions = actions.child(
                button("TeX install", cx)
                    .px(px(8.))
                    .bg(tc().accent)
                    .text_color(tc().accent_fg)
                    .child("Install TeX…"),
            );
        }
        let action = |cmd: &'static str, label: &'static str, on: bool| {
            if on {
                button(cmd, cx).px(px(8.)).child(label).into_any_element()
            } else {
                idle(label).into_any_element()
            }
        };
        actions = actions
            .child(action(
                "TeX locate",
                "Show in PDF",
                mode != SourceMode::Read,
            ))
            .child(action("TeX open", "Open PDF in a new tab", pdf))
            .child(action("TeX save", "Save PDF as…", pdf))
            .child(action(
                "TeX compile",
                "Compile now",
                tex.compiling.is_none(),
            ));
        let mut problems = card("Problems");
        let mut any = false;
        for (i, p) in tex.all_problems().enumerate() {
            any = true;
            let detail = p
                .line
                .map(|l| format!("Line {l}"))
                .or_else(|| p.file.clone());
            let color = if p.severity == Severity::Error {
                RED
            } else {
                AMBER
            };
            let cmd = match p.line {
                Some(l) => format!("TeX line {l}"),
                None => format!("TeX problem {i}"),
            };
            problems = problems.child(
                button(cmd, cx)
                    .h_auto()
                    .min_h(px(28.))
                    .py(px(4.))
                    .px(px(8.))
                    .gap(px(8.))
                    .items_start()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(rgb(color))
                            .child(p.message.clone()),
                    )
                    .when_some(detail, |e, d| {
                        e.child(
                            div()
                                .flex_none()
                                .text_size(px(11.))
                                .text_color(tc().fg_faint)
                                .child(d),
                        )
                    }),
            );
        }
        if !any {
            problems = problems.child(hint(if tex.compiled_at.is_some() {
                "No errors or warnings."
            } else {
                "Errors and warnings show here after a compile."
            }));
        }
        let mut outline = card("Outline");
        if tex.outline.is_empty() {
            outline = outline.child(hint("Sections will appear here as an outline."));
        }
        let top = tex.outline.iter().map(|h| h.level).min().unwrap_or(0);
        for h in &tex.outline {
            outline = outline.child(
                button(format!("TeX line {}", h.line), cx)
                    .pl(px(8. + (h.level - top) as f32 * 14.))
                    .child(div().truncate().child(h.title.clone())),
            );
        }
        col()
            .w(px(244.))
            .h_full()
            .p(px(8.))
            .gap(px(8.))
            .id("tex-sidebar")
            .overflow_y_scroll()
            .child(actions)
            .child(problems)
            .child(outline)
    }

    /// Tab in the source: pick the highlighted suggestion, or go to a command's next argument.
    fn tex_tab_key(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(t) = self.tabs.get_mut(self.active).and_then(tex_tab) else {
            return false;
        };
        let state = t.state.clone();
        if state.read(cx).completion_menu_state().open {
            state.focus_handle(cx).dispatch_action(
                &gpui_base::input::Enter {
                    secondary: false,
                    shift: false,
                },
                w,
                cx,
            );
            return true;
        }
        let completion = t.tex.completion.clone();
        state.update(cx, |e, cx| completion.next_field(e, cx))
    }

    pub(super) fn tex_engine_menu(&self, body: Div, cx: &Context<Self>) -> Div {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return body;
        };
        let Model::Source {
            typeset: Some(tex), ..
        } = &n.model
        else {
            return body;
        };
        let check = |on: bool| {
            div().w(px(16.)).child(if on {
                icon("Check").size(px(14.)).into_any_element()
            } else {
                div().into_any_element()
            })
        };
        let mut menu = body
            .absolute()
            .left(px(64.))
            .top(px(136.))
            .w(px(220.))
            .child(
                button("TeX engine auto", cx)
                    .px(px(8.))
                    .gap(px(6.))
                    .child(check(tex.engine_picked.is_empty()))
                    .child(format!("Automatic ({})", engine_label(tex.engine_auto))),
            );
        for (id, label) in ENGINES {
            menu = menu.child(
                button(format!("TeX engine {id}"), cx)
                    .px(px(8.))
                    .gap(px(6.))
                    .child(check(tex.engine_picked == id))
                    .child(label),
            );
        }
        menu
    }

    pub(super) fn tex_install_dialog(&self, body: Div, cx: &Context<Self>) -> Div {
        let host = &self.tex;
        let mut dialog = body
            .w(px(440.))
            .p(px(18.))
            .gap(px(10.))
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Install TeX for LaTeX documents?"),
            )
            .child(div().text_color(tc().fg_muted).child(
                "Writan compiles LaTeX with the TeX on your computer, and it doesn’t have one yet. You can install it now, or later from Settings.",
            ));
        let choices = install_choices();
        if choices.is_empty() {
            dialog = dialog.child(div().text_color(tc().fg_muted).child(
                "Install TeX Live with your system’s package manager, then reopen the document.",
            ));
        }
        match host.installing {
            None => {
                for (i, (variant, name, size, hint)) in choices.iter().enumerate() {
                    dialog =
                        dialog.child(
                            button(format!("TeX variant {variant}"), cx)
                                .h_auto()
                                .flex_col()
                                .items_start()
                                .p(px(10.))
                                .border_1()
                                .border_color(if i == 0 { tc().accent } else { tc().line })
                                .child(row().gap(px(6.)).text_color(tc().fg).child(*name).child(
                                    div().text_color(tc().fg_faint).child(format!("· {size}")),
                                ))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(tc().fg_muted)
                                        .child(*hint),
                                ),
                        );
                }
            }
            Some(progress) => {
                let stage = match progress.stage {
                    Stage::Download if progress.total > 0 => format!(
                        "Downloading… {} of {}",
                        size(progress.received),
                        size(progress.total)
                    ),
                    Stage::Download => "Downloading…".into(),
                    Stage::Verify => "Checking the installer’s signature…".into(),
                    Stage::Install => "Installing… this can take several minutes.".into(),
                };
                dialog = dialog.child(row().gap(px(8.)).child(stage));
                if progress.stage == Stage::Download && progress.total > 0 {
                    let part = (progress.received as f32 / progress.total as f32).min(1.);
                    dialog = dialog.child(
                        div()
                            .h(px(4.))
                            .w_full()
                            .rounded(px(2.))
                            .bg(tc().field)
                            .child(
                                div()
                                    .h_full()
                                    .rounded(px(2.))
                                    .bg(tc().accent)
                                    .w(relative(part)),
                            ),
                    );
                }
            }
        }
        if let Some(e) = &host.error {
            dialog = dialog.child(div().text_color(tc().danger).child(e.clone()));
        }
        dialog.child(
            row()
                .justify_end()
                .child(
                    button("TeX hide", cx)
                        .px(px(10.))
                        .child(if host.installing.is_some() {
                            "Hide"
                        } else if host.error.is_some() {
                            "Close"
                        } else {
                            "Not now"
                        }),
                ),
        )
    }

    pub(super) fn tex_remove_dialog(&self, body: Div, cx: &Context<Self>) -> Div {
        let host = &self.tex;
        let method = host.removal.unwrap_or("its installer");
        let mut dialog = body
            .w(px(420.))
            .p(px(18.))
            .gap(px(10.))
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Remove TeX from this computer?"),
            )
            .child(div().text_color(tc().fg_muted).child(format!(
                "Uninstalls it with {method}. Other programs that use TeX lose it too, and putting it back means downloading it again."
            )));
        if host.removing {
            dialog = dialog.child("Removing TeX… this can take a few minutes.");
        }
        if let Some(e) = &host.error {
            dialog = dialog.child(div().text_color(tc().danger).child(e.clone()));
        }
        dialog.child(
            row()
                .justify_end()
                .gap(px(10.))
                .child(button("Settings", cx).px(px(10.)).child("Cancel"))
                .child(
                    button("TeX remove", cx)
                        .px(px(10.))
                        .bg(tc().accent)
                        .text_color(tc().accent_fg)
                        .child("Remove TeX"),
                ),
        )
    }

    /// Settings' LaTeX rows, as main's TexSettings: which TeX compiles, and how soon.
    pub(super) fn tex_settings(&self, cx: &Context<Self>) -> Div {
        let host = &self.tex;
        let line = match (&host.installing, &host.status) {
            (Some(_), _) => "Installing TeX…".to_owned(),
            (None, None) => "Looking for TeX…".to_owned(),
            (None, Some(s)) if s.installed => format!(
                "LaTeX compiles with {} ({}).",
                s.distribution.as_deref().unwrap_or("TeX"),
                s.engines.join(", ")
            ),
            (None, Some(_)) => "TeX isn’t installed, so documents can’t compile.".to_owned(),
        };
        let mut rows = col().gap(px(4.)).child(
            div()
                .py(px(4.))
                .text_size(px(12.))
                .text_color(tc().fg_faint)
                .child(line),
        );
        if host.installing.is_some() {
            rows = rows.child(button("TeX install", cx).child("Show TeX install progress"));
        } else if host.status.as_ref().is_some_and(|s| !s.installed)
            && !install_choices().is_empty()
        {
            rows = rows.child(button("TeX install", cx).child("Install TeX…"));
        } else if host.removal.is_some() {
            rows = rows.child(button("TeX confirm remove", cx).child("Remove TeX…"));
        }
        rows.child(
            button("TeX delay", cx)
                .child(format!("Update PDF after {} s", self.prefs.preview_delay)),
        )
    }
}

pub(super) use typeset::TEX_INSTALL as INSTALL_MENU;
pub(super) use typeset::TEX_REMOVE as REMOVE_MENU;
