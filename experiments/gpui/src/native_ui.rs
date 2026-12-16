use super::*;

fn group(title: &'static str, commands: &[&'static str], cx: &Context<Workspace>) -> Div {
    card(title).children(commands.chunks(2).map(|pair| {
        row().gap(px(4.)).children(
            pair.iter()
                .map(|&cmd| button(cmd, cx).flex_1().px(px(7.)).child(cmd)),
        )
    }))
}
impl Workspace {
    pub(super) fn native_body(
        &self,
        [left, right]: [bool; 2],
        w: &mut Window,
        cx: &Context<Self>,
    ) -> Div {
        let tab = &self.tabs[self.active];
        w.set_window_title(&format!("{} — Writan", tab.title()));
        let File::Other(n) = tab else { unreachable!() };
        let mut body = row().size_full();
        let mut center = col().flex_1().min_w_0().h_full();
        let mut panel = col()
            .gap(px(8.))
            .p(px(8.))
            .w(px(272.))
            .h_full()
            .id("inspector")
            .overflow_y_scroll();
        let mut list = None;
        let mut footer = row()
            .h(px(32.))
            .px(px(12.))
            .text_size(px(12.))
            .text_color(rgb(MUTED));
        let mut content = div().flex_1().min_h_0().overflow_hidden();
        match &n.model {
            Model::Sheet(s) => {
                let sel = s.selection();
                let i = sel.sheet;
                let info = s.cell_info(
                    i,
                    office_core::model::CellRef::new(sel.focus.0, sel.focus.1),
                );
                center = center.child(
                    row()
                        .h(px(38.))
                        .px(px(10.))
                        .gap(px(10.))
                        .child(info.address)
                        .child(div().italic().text_color(rgb(MUTED)).child("fx"))
                        .child(
                            button("Edit cell", cx)
                                .flex_1()
                                .min_w_0()
                                .bg(white())
                                .px(px(10.))
                                .child(div().truncate().child(info.input)),
                        ),
                );
                content = content.bg(white()).child(self.native_canvas(cx));
                footer = footer
                    .child(
                        row()
                            .id("sheet-tabs")
                            .min_w_0()
                            .flex_1()
                            .overflow_x_scroll()
                            .children(
                                s.sheets()
                                    .iter()
                                    .enumerate()
                                    .filter(|(_, s)| !s.hidden)
                                    .map(|(j, s)| {
                                        button(format!("Sheet {j}"), cx)
                                            .flex_none()
                                            .px(px(10.))
                                            .child(s.name.clone())
                                            .when(i == j, |b| b.bg(white()).text_color(rgb(BLUE)))
                                    }),
                            ),
                    )
                    .child(tool("New sheet", "Plus", cx));
                panel = panel
                    .child(card("Text").child(tools(
                        &[
                            ("Bold", info.bold),
                            ("Italic", info.italic),
                            ("Underline", info.underline),
                        ],
                        cx,
                    )))
                    .child(group(
                        "Cell",
                        &[
                            "Edit cell",
                            "Merge",
                            "Wrap",
                            "Fill",
                            "Borders",
                            "Fit columns",
                            "Percent",
                            "General",
                            "Left",
                            "Center",
                            "Right",
                            "Clear",
                        ],
                        cx,
                    ))
                    .child(group(
                        "Table",
                        &["Insert row", "Delete row", "Insert column", "Delete column"],
                        cx,
                    ))
                    .child(group(
                        "Sheet",
                        &["Rename sheet", "Delete sheet", "Find", "Replace"],
                        cx,
                    ));
            }
            Model::Slides(v) => {
                list = Some(("Slide", v.selection().active, v.slides().len()));
                content = content.child(self.native_canvas(cx));
                panel = panel
                    .child(group(
                        "Slide",
                        &[
                            "New slide",
                            "Duplicate slide",
                            "Hide slide",
                            "Delete slide",
                            "Notes",
                        ],
                        cx,
                    ))
                    .child(group(
                        "Insert",
                        &["Text box", "Rectangle", "Ellipse", "Insert table"],
                        cx,
                    ))
                    .child(group(
                        "Text",
                        &[
                            "Edit text",
                            "Bold",
                            "Italic",
                            "Underline",
                            "Find",
                            "Replace",
                        ],
                        cx,
                    ))
                    .child(group(
                        "Arrange",
                        &[
                            "Group",
                            "Ungroup",
                            "Front",
                            "Back",
                            "Fill",
                            "No fill",
                            "Duplicate",
                            "Delete",
                        ],
                        cx,
                    ));
            }
            Model::Picture(p) => {
                if p.pdf() {
                    list = Some(("Page", p.page, p.count))
                }
                let (width, height) = p.dimensions;
                let image = img(p.image.clone()).object_fit(ObjectFit::Contain);
                content = content.child(
                    div()
                        .size_full()
                        .id("picture")
                        .overflow_scroll()
                        .flex()
                        .justify_center()
                        .items_center()
                        .child(if n.fit {
                            image.size_full()
                        } else {
                            image
                                .flex_none()
                                .w(px((width as f64 * n.zoom) as f32))
                                .h(px((height as f64 * n.zoom) as f32))
                        }),
                );
                panel = panel.child(group(
                    if p.pdf() { "Page" } else { "Image" },
                    if p.pdf() {
                        &["Rotate right", "Delete page"]
                    } else {
                        &["Rotate right", "Flip horizontal"]
                    },
                    cx,
                ));
                footer = footer.child(format!("{width} × {height}"));
            }
            Model::Source { state, preview, .. } => {
                let md = matches!(file::extension(&n.name).as_str(), "md" | "markdown");
                if md {
                    footer = footer
                        .child(button("Source", cx).px(px(8.)).child("Source"))
                        .child(button("Preview", cx).px(px(8.)).child("Preview"))
                }
                let editor = gpui_component::input::Editor::new(state).size_full();
                content = content.bg(white()).p(px(18.));
                if *preview {
                    let value = state.read(cx).value();
                    content = content.child(
                        div()
                            .id("preview")
                            .size_full()
                            .overflow_y_scroll()
                            .child(gpui_component::text::markdown(value)),
                    );
                } else {
                    content = content.child(editor)
                }
                return body.child(center.child(content).child(footer));
            }
        }
        if let Some((kind, i, count)) = list {
            if left {
                body = body.child(
                    col()
                        .id("navigator")
                        .w(px(236.))
                        .p(px(12.))
                        .gap(px(6.))
                        .h_full()
                        .overflow_y_scroll()
                        .children((0..count).map(|j| {
                            button(format!("{kind} {j}"), cx)
                                .flex_none()
                                .pl(px(10.))
                                .child(format!("{kind} {}", j + 1))
                                .when(j == i, |e| e.bg(white()).text_color(rgb(BLUE)))
                        })),
                );
            }
            footer = footer
                .child(button("Previous", cx).px(px(8.)).child("‹"))
                .child(format!("{} / {}", i + 1, count))
                .child(button("Next", cx).px(px(8.)).child("›"));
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
        body.child(center.child(content).child(footer))
            .when(right, |b| b.child(panel))
    }
    fn native_canvas(&self, cx: &Context<Self>) -> Div {
        let view = cx.entity();
        div()
            .size_full()
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|a, e: &MouseDownEvent, w, cx| {
                    if a.busy {
                        return;
                    }
                    a.focus.focus(w, cx);
                    a.dragging = true;
                    if let Some(t) = a.tabs.get_mut(a.active).and_then(File::native)
                        && t.pointer(e.position, Some(e), &mut Host(w.text_system().clone()))
                    {
                        a.dragging = false;
                        a.action("Edit cell", w, cx)
                    }
                    cx.notify()
                }),
            )
            .on_mouse_move(cx.listener(|a, e: &MouseMoveEvent, w, cx| {
                if a.dragging
                    && e.dragging()
                    && let Some(t) = a.tabs.get_mut(a.active).and_then(File::native)
                {
                    t.pointer(e.position, None, &mut Host(w.text_system().clone()));
                    cx.notify()
                }
            }))
            .on_scroll(cx.listener(|a, e: &ScrollEvent, _, cx| {
                if let Some(t) = a.tabs.get_mut(a.active).and_then(File::native) {
                    let delta = e.delta.pixel_delta(px(32.));
                    t.offset.0 -= f32::from(delta.x) as f64 / t.zoom;
                    t.offset.1 -= f32::from(delta.y) as f64 / t.zoom;
                    cx.notify()
                }
            }))
            .child(
                canvas(
                    |_, _, _| (),
                    move |b, _, w, cx| {
                        view.update(cx, |a, cx| {
                            a.bounds = b;
                            if let Some(t) = a.tabs.get_mut(a.active).and_then(File::native) {
                                t.paint(b, w, cx)
                            }
                        })
                    },
                )
                .size_full(),
            )
    }
}
