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
                ..
            } => {
                use file::SourceMode;
                let md = matches!(file::extension(&n.name).as_str(), "md" | "markdown");
                let value = state.read(cx).value();
                if md {
                    if left {
                        let headers = crate::source::headings(&value);
                        body = body.child(
                            col()
                                .w(px(244.))
                                .p(px(8.))
                                .h_full()
                                .id("source-outline")
                                .overflow_y_scroll()
                                .child(card("Outline").children(headers.into_iter().map(
                                    |(offset, depth, title)| {
                                        button(format!("Heading {offset}"), cx)
                                            .pl(px((depth * 14) as f32))
                                            .child(div().truncate().child(title.to_owned()))
                                    },
                                ))),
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
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .p(px(14.))
                            .child(gpui_component::input::Editor::new(state).size_full()),
                    );
                }
                if *mode != SourceMode::Edit
                    && let Some(preview) = preview
                {
                    content = content.child(preview.render(state));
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
