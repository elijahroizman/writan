use super::*;

impl Workspace {
    pub(super) fn native_body(
        &mut self,
        [left, right]: [bool; 2],
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        if matches!(self.tabs[self.active].native(), Some(n) if matches!(n.model, Model::Sheet(_)))
        {
            return self.sheet_body([left, right], w, cx);
        }
        if matches!(self.tabs[self.active].native(), Some(n) if matches!(n.model, Model::Slides(_)))
        {
            return self.slides_body([left, right], w, cx);
        }
        if matches!(self.tabs[self.active].native(), Some(n) if matches!(n.model, Model::Picture(_)))
        {
            return self.picture_body([left, right], w, cx);
        }
        if self.tex_active() {
            return self.tex_body([left, right], w, cx);
        }
        self.refresh_native_find(cx);
        let tab = &self.tabs[self.active];
        w.set_window_title(&format!("{} — Writan", tab.title()));
        let File::Other(n) = tab else { unreachable!() };
        let mut body = row().size_full();
        let center = col().flex_1().min_w_0().h_full();
        let panel = col()
            .gap(px(8.))
            .p(px(8.))
            .w(px(272.))
            .h_full()
            .id("inspector")
            .overflow_y_scroll();
        let mut footer = row()
            .h(px(32.))
            .px(px(12.))
            .text_size(px(12.))
            .text_color(tc().fg_faint);
        let mut content = div().flex_1().min_h_0().overflow_hidden();
        match &n.model {
            Model::Sheet(_) => {}
            Model::Slides(_) => unreachable!("slides_body draws presentations"),
            Model::Picture(_) => unreachable!("picture_body draws pictures and PDFs"),
            Model::Source {
                state,
                mode,
                preview,
                ..
            } => {
                use file::SourceMode;
                let md = matches!(file::extension(&n.name).as_str(), "md" | "markdown");
                if let Some(preview) = preview {
                    // The outline needs the text even while only the source shows.
                    if *mode != SourceMode::Edit || left {
                        preview.sync(state, cx);
                    }
                    if self.find.is_none() && preview.finding() {
                        preview.clear_find(cx);
                    }
                }
                if md {
                    if left && let Some(preview) = preview {
                        let headings = preview.headings();
                        let top = headings.iter().map(|h| h.level).min().unwrap_or(1);
                        let active = preview.active().filter(|_| *mode != SourceMode::Edit);
                        let list = if headings.is_empty() {
                            card("Outline").child(
                                div()
                                    .px(px(8.))
                                    .py(px(4.))
                                    .text_size(px(12.5))
                                    .text_color(tc().fg_faint)
                                    .child("No headings"),
                            )
                        } else {
                            card("Outline").children(headings.iter().enumerate().map(|(i, h)| {
                                let title = if h.text.is_empty() {
                                    "Untitled".to_owned()
                                } else {
                                    h.text.clone()
                                };
                                button(format!("Heading {}", h.offset), cx)
                                    .pl(px(8. + ((h.level - top) * 14) as f32))
                                    .when(active == Some(i), |b| {
                                        b.bg(tc().accent_soft).text_color(tc().accent_ink)
                                    })
                                    .child(div().truncate().child(title))
                            }))
                        };
                        body = body.child(
                            col()
                                .w(px(244.))
                                .p(px(8.))
                                .h_full()
                                .id("source-outline")
                                .overflow_y_scroll()
                                .child(list),
                        );
                    }
                    footer = footer.child(spacer()).children(
                        [
                            (SourceMode::Read, "Read", "BookOpen"),
                            (SourceMode::Split, "Edit with preview", "Columns2"),
                            (SourceMode::Edit, "Edit source", "SquarePen"),
                        ]
                        .into_iter()
                        .map(|(m, cmd, ico)| {
                            let on = m == *mode;
                            button(cmd, cx)
                                .px(px(9.))
                                .gap(px(6.))
                                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                                .child(icon(ico).size(px(13.)))
                                .child(cmd)
                                .when(on, |e| e.bg(tc().accent_soft).text_color(tc().accent_ink))
                        }),
                    );
                } else {
                    // Plain text, as main's: undo, redo and where the cursor is.
                    let at = state.read(cx).cursor_position();
                    let (line, column) = (at.line + 1, at.character + 1);
                    footer = footer
                        .child(tool("Undo", "Undo2", cx))
                        .child(tool("Redo", "Redo2", cx))
                        .child(div().w(px(1.)).h(px(14.)).mx(px(6.)).bg(tc().line))
                        .child(format!("Line {line}, column {column}"));
                }
                content = content
                    .flex()
                    .bg(tc().block)
                    .rounded(px(10.))
                    .mt(px(8.))
                    .mr(px(8.));
                if *mode == SourceMode::Read && state.focus_handle(cx).is_focused(w) {
                    content = content.child(
                        div()
                            .absolute()
                            .size(px(1.))
                            .overflow_hidden()
                            .opacity(0.)
                            .child(gpui_component::input::Editor::new(state).size_full()),
                    );
                }
                if *mode != SourceMode::Read {
                    content = content.child(
                        div()
                            .id("source-editor")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .p(px(14.))
                            // The preview follows the source's scrolling in split view.
                            .on_scroll(cx.listener(|_, _, w, cx| {
                                let app = cx.entity().downgrade();
                                w.on_next_frame(move |_, cx| {
                                    let _ = app.update(cx, |_, cx| cx.notify());
                                });
                            }))
                            .child(crate::markdown::prose_editor(state).size_full()),
                    );
                }
                if *mode != SourceMode::Edit
                    && let Some(preview) = preview
                {
                    if *mode == SourceMode::Split {
                        preview.follow(state, cx);
                    }
                    let dir = tab.path().and_then(|p| p.parent()).map(|p| p.to_owned());
                    content = content.child(preview.render(state, dir, cx));
                }
                if let Some(bar) = &self.find
                    && preview.is_some()
                {
                    content = content.relative().child(self.find_bar(bar, cx));
                }
                let footer = footer.when(self.in_focus_mode(), |f| {
                    f.opacity(0.).hover(|s| s.opacity(1.))
                });
                let body = body.child(center.child(content).child(footer));
                return body.when(md && right, |b| b.child(self.markdown_inspector(panel, cx)));
            }
        }
        footer = footer
            .child(spacer())
            .child(tool("Undo", "Undo2", cx))
            .child(tool("Redo", "Redo2", cx))
            .child(tool("Minus", "Minus", cx))
            .child(button("Fit", cx).child(if n.fit {
                "Fit".to_owned()
            } else {
                format!("{:.0}%", n.zoom * 100.)
            }))
            .child(tool("Plus", "Plus", cx));
        if let Some(bar) = &self.find {
            content = content.relative().child(self.find_bar(bar, cx));
        }
        let footer = footer.when(self.in_focus_mode(), |f| {
            f.opacity(0.).hover(|s| s.opacity(1.))
        });
        body.child(center.child(content).child(footer))
            .when(right, |b| b.child(panel))
    }
}

impl Workspace {
    pub(super) fn finish_gesture(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.sheet_release(w, cx) || self.slide_release(w, cx) {
            return;
        }
        self.pdf_release(w, cx);
    }

    /// Main's Markdown inspector: one Export block, which Settings › Sidebars can hide.
    fn markdown_inspector(&self, panel: Stateful<Div>, cx: &Context<Self>) -> Stateful<Div> {
        let act = |cmd: &'static str, label: &'static str, ico: &'static str| {
            button(cmd, cx)
                .aria_label(label)
                .px(px(7.))
                .gap(px(8.))
                .child(icon(ico).text_color(tc().fg_faint))
                .child(label)
        };
        let export = card("Export")
            .child(act("Save As", "Save a copy…", "Copy"))
            .child(act("Print", "Print or save as PDF…", "Printer"));
        crate::ui::word_inspector::lay_out(
            panel,
            vec![("export", export.into_any_element())],
            &self.prefs.blocks("md"),
            &crate::ui::word_inspector::MD_BLOCKS,
        )
    }
}
