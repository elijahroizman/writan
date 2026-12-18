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
            .text_color(rgb(MUTED));
        let mut content = div().flex_1().min_h_0().overflow_hidden();
        match &n.model {
            Model::Sheet(_) => {}
            Model::Slides(_) => unreachable!("slides_body draws presentations"),
            Model::Picture(_) => unreachable!("picture_body draws pictures and PDFs"),
            Model::Source {
                state,
                mode,
                preview,
                typeset,
                ..
            } => {
                use file::SourceMode;
                let md = matches!(file::extension(&n.name).as_str(), "md" | "markdown");
                let value = state.read(cx).value();
                if let Some(preview) = preview {
                    // The outline needs the text even while only the source shows.
                    if *mode != SourceMode::Edit || left {
                        preview.sync(&value, cx);
                    }
                    if self.find.is_none() && preview.finding() {
                        preview.clear_find(cx);
                    }
                }
                if let Some(tex) = typeset {
                    footer = footer
                        .child(button("TeX engine", cx).px(px(8.)).child(tex.engine))
                        .child(
                            button("Compile PDF", cx)
                                .px(px(9.))
                                .text_color(rgb(BLUE))
                                .child("Compile PDF"),
                        )
                        .child(spacer());
                    if let Some(out) = &tex.preview {
                        footer = footer
                            .child(button("TeX locate", cx).px(px(8.)).child("Show in PDF"))
                            .child(button("TeX preview", cx).px(px(8.)).child(
                                if tex.visible && !tex.show_log {
                                    "Hide preview"
                                } else {
                                    "Preview"
                                },
                            ))
                            .child(button("TeX open", cx).px(px(8.)).child("Open PDF"))
                            .child(button("TeX previous", cx).px(px(8.)).child("‹"))
                            .child(format!("{} / {}", out.page.page + 1, out.page.count))
                            .child(button("TeX next", cx).px(px(8.)).child("›"));
                    }
                    if !tex.log.is_empty() {
                        footer =
                            footer.child(button("TeX log", cx).px(px(8.)).child(if tex.show_log {
                                "Hide log"
                            } else {
                                "Build log"
                            }));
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
                                    .text_color(rgb(MUTED))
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
                                        b.bg(rgb(0xe1e8f6)).text_color(rgb(BLUE))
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
                            (SourceMode::Read, "Read"),
                            (SourceMode::Split, "Edit with preview"),
                            (SourceMode::Edit, "Edit source"),
                        ]
                        .into_iter()
                        .map(|(m, cmd)| {
                            button(cmd, cx)
                                .px(px(9.))
                                .child(cmd)
                                .when(m == *mode, |e| e.bg(rgb(0xe1e8f6)).text_color(rgb(BLUE)))
                        }),
                    );
                } else if typeset.is_none() {
                    // Plain text, as main's: undo, redo and where the cursor is.
                    let input = state.read(cx);
                    let cursor = input.cursor();
                    let before = &value[..cursor.min(value.len())];
                    let line = before.matches('\n').count() + 1;
                    let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
                    footer = footer
                        .child(tool("Undo", "Undo2", cx))
                        .child(tool("Redo", "Redo2", cx))
                        .child(div().w(px(1.)).h(px(14.)).mx(px(6.)).bg(rgb(0xe4e4e4)))
                        .child(format!("Line {line}, column {column}"));
                }
                content = content
                    .flex()
                    .bg(white())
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
                            .child(if typeset.is_none() {
                                crate::markdown::prose_editor(state)
                            } else {
                                gpui_component::input::Editor::new(state)
                            }
                            .size_full()),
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
                if let Some(tex) = typeset
                    && tex.visible
                {
                    if tex.show_log {
                        let log = tex
                            .log
                            .lines()
                            .rev()
                            .take(500)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect::<Vec<_>>()
                            .join("\n");
                        content = content.child(
                            div()
                                .id("tex-log")
                                .flex_1()
                                .h_full()
                                .min_w_0()
                                .overflow_y_scroll()
                                .bg(rgb(FIELD))
                                .p(px(14.))
                                .child(log),
                        );
                    } else if let Some(out) = &tex.preview {
                        let page = out.page.page as u32 + 1;
                        let (width, height) =
                            (out.page.dimensions.0 as f32, out.page.dimensions.1 as f32);
                        let bounds = out.bounds.clone();
                        let hit = bounds.clone();
                        let mark = out.mark;
                        let area = div()
                            .relative()
                            .size_full()
                            .cursor_crosshair()
                            .child(
                                img(out.page.image.for_display(w, cx))
                                    .absolute()
                                    .inset_0()
                                    .size_full()
                                    .max_w_full()
                                    .max_h_full()
                                    .object_fit(ObjectFit::Contain),
                            )
                            .child(
                                canvas(
                                    |_, _, _| (),
                                    move |b, _, w, _| {
                                        let scale =
                                            (b.size.width / width).min(b.size.height / height);
                                        let rect = Bounds::centered_at(
                                            b.center(),
                                            size(scale * width, scale * height),
                                        );
                                        bounds.set(rect);
                                        if let Some((x, y)) = mark {
                                            let origin = rect.origin
                                                + point(scale * x - px(6.), scale * y - px(7.));
                                            w.paint_quad(fill(
                                                Bounds::new(origin, size(px(38.), px(12.))),
                                                rgba(0xffba005e),
                                            ));
                                        }
                                    },
                                )
                                .size_full(),
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |app, e: &MouseDownEvent, w, cx| {
                                    let b = hit.get();
                                    if b.contains(&e.position) {
                                        let pos = e.position - b.origin;
                                        app.tex_jump(
                                            writan_services::tex::sync::Location::Pdf {
                                                page,
                                                x: (pos.x / b.size.width * width) as f64,
                                                y: (pos.y / b.size.height * height) as f64,
                                            },
                                            w,
                                            cx,
                                        );
                                        cx.stop_propagation();
                                    }
                                }),
                            );
                        content = content.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .p(px(12.))
                                .bg(rgb(FIELD))
                                .child(area),
                        )
                    }
                }
                if let Some(bar) = &self.find
                    && preview.is_some()
                {
                    content = content.relative().child(self.find_bar(bar, cx));
                }
                return body.child(center.child(content).child(footer));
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
}
