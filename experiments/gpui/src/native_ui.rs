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
                if left {
                    body = body.child(
                        col()
                            .w(px(244.))
                            .p(px(8.))
                            .h_full()
                            .id("sheets")
                            .overflow_y_scroll()
                            .child(
                                card("Sheets")
                                    .child(
                                        tool("New sheet", "Plus", cx)
                                            .absolute()
                                            .top(px(6.))
                                            .right(px(6.)),
                                    )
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
                                                    .when(i == j, |e| {
                                                        e.bg(rgb(0xeeeeef)).text_color(rgb(INK))
                                                    })
                                            }),
                                    ),
                            ),
                    );
                }
                center = center.child(
                    row()
                        .h(px(46.))
                        .gap(px(10.))
                        .child(
                            row()
                                .h(px(30.))
                                .bg(white())
                                .rounded(px(7.))
                                .w(px(72.))
                                .px(px(10.))
                                .child(info.address.clone()),
                        )
                        .child(div().italic().text_color(rgb(MUTED)).child("fx"))
                        .child(
                            button("Edit cell", cx)
                                .flex_1()
                                .h(px(30.))
                                .min_w_0()
                                .bg(white())
                                .px(px(10.))
                                .child(div().truncate().child(info.input)),
                        ),
                );
                content = content.bg(white()).child(self.native_canvas(cx));
                let count = s.sheets().len();
                footer = footer
                    .child(format!(
                        "{count} sheet{}",
                        if count == 1 { "" } else { "s" }
                    ))
                    .child(spacer())
                    .child(s.sheets()[i].name.clone());
                panel = panel
                    .child(
                        card("Cells")
                            .child(
                                row()
                                    .absolute()
                                    .top(px(10.))
                                    .right(px(12.))
                                    .text_color(rgb(MUTED))
                                    .child(info.address),
                            )
                            .child(field("Number format", info.number_format, cx))
                            .child(
                                row()
                                    .gap(px(6.))
                                    .child(
                                        field(
                                            "Cell font",
                                            info.font.unwrap_or_else(|| "Calibri".to_owned()),
                                            cx,
                                        )
                                        .flex_1(),
                                    )
                                    .child(
                                        button("Cell size", cx)
                                            .bg(rgb(FIELD))
                                            .w(px(54.))
                                            .justify_center()
                                            .child(format!("{}", info.size)),
                                    ),
                            )
                            .child(tools(
                                &[
                                    ("Bold", info.bold),
                                    ("Italic", info.italic),
                                    ("Underline", info.underline),
                                    ("Strikethrough", info.strike),
                                ],
                                cx,
                            )),
                    )
                    .child(
                        card("Alignment")
                            .child(tools(
                                &[
                                    ("AlignLeft", info.align.as_deref() == Some("left")),
                                    ("AlignCenter", info.align.as_deref() == Some("center")),
                                    ("AlignRight", info.align.as_deref() == Some("right")),
                                ],
                                cx,
                            ))
                            .child(
                                row().justify_between().children(
                                    ["Borders", "Wrap", "Merge"]
                                        .into_iter()
                                        .map(|cmd| button(cmd, cx).px(px(8.)).child(cmd)),
                                ),
                            ),
                    )
                    .child(if n.chart.is_some_and(|j| j < s.sheets()[i].charts.len()) {
                        group(
                            "Chart",
                            &[
                                "Chart title",
                                "Column chart",
                                "Bar chart",
                                "Line chart",
                                "Pie chart",
                                "Area chart",
                                "Doughnut",
                                "Scatter",
                                "Delete chart",
                            ],
                            cx,
                        )
                    } else {
                        card("Chart")
                            .child(button("Insert chart", cx).px(px(8.)).child("Insert chart"))
                    })
                    .child(card("Table").child(item("Make table", "Table", cx)))
                    .child(group(
                        "Rows and columns",
                        &[
                            "Row above",
                            "Row below",
                            "Column left",
                            "Column right",
                            "Delete row",
                            "Delete column",
                            "Fit columns",
                            "Clear",
                        ],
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
                let notes = office_slides::notes_text(&v.doc, v.selection().active);
                content = content
                    .flex()
                    .flex_col()
                    .child(div().flex_1().min_h_0().child(self.native_canvas(cx)))
                    .child(
                        card("Notes").h(px(132.)).child(
                            button("Notes", cx)
                                .h(px(88.))
                                .items_start()
                                .px(px(8.))
                                .overflow_hidden()
                                .child(if notes.is_empty() {
                                    "Click to add speaker notes".to_owned()
                                } else {
                                    notes
                                }),
                        ),
                    );
                panel = panel
                    .child(
                        card("Insert")
                            .child(row().child(item("Text box", "FileText", cx)).child(item(
                                "Rectangle",
                                "Square",
                                cx,
                            )))
                            .child(
                                row()
                                    .child(item("Insert table", "Table", cx))
                                    .child(item("Image", "Image", cx)),
                            )
                            .child(row().child(item("Equation", "Sigma", cx)).child(item(
                                "New slide",
                                "Plus",
                                cx,
                            ))),
                    )
                    .child(group(
                        "Slide",
                        &[
                            "Duplicate slide",
                            "Delete slide",
                            "Move up",
                            "Move down",
                            "Hide slide",
                        ],
                        cx,
                    ))
                    .child(group(
                        "Transition",
                        &["None", "Fade", "Push", "Wipe", "Use on every slide"],
                        cx,
                    ));
                panel = panel.child(
                    card("Present")
                        .child(
                            button("Play from this slide", cx)
                                .px(px(8.))
                                .child("▷  Play from this slide"),
                        )
                        .child(
                            button("Play from start", cx)
                                .px(px(8.))
                                .child("▷  Play from start"),
                        ),
                );
                if !v.selection().frames.is_empty() {
                    panel = panel
                        .child(
                            card("Text")
                                .child(tools(
                                    &[("Bold", false), ("Italic", false), ("Underline", false)],
                                    cx,
                                ))
                                .child(button("Edit text", cx).child("Edit text")),
                        )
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
                        &[
                            "Rotate left",
                            "Rotate right",
                            "Move up",
                            "Move down",
                            "Duplicate",
                            "Delete page",
                        ]
                    } else {
                        &[
                            "Rotate left",
                            "Rotate right",
                            "Flip horizontal",
                            "Flip vertical",
                        ]
                    },
                    cx,
                ));
                if p.pdf() {
                    panel = panel.child(
                        card("Document")
                            .child(
                                row()
                                    .px(px(8.))
                                    .child("Pages")
                                    .child(spacer())
                                    .child(p.count.to_string()),
                            )
                            .child(
                                row()
                                    .px(px(8.))
                                    .child("Page size")
                                    .child(spacer())
                                    .child(format!("{width} × {height} pt")),
                            ),
                    );
                } else {
                    footer = footer.child(format!("{width} × {height}"))
                }
            }
            Model::Source { state, mode, .. } => {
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
                if *mode != SourceMode::Edit {
                    content = content.child(
                        div()
                            .id("preview")
                            .h_full()
                            .flex_1()
                            .min_w_0()
                            .overflow_y_scroll()
                            .child(
                                col()
                                    .mx_auto()
                                    .w_full()
                                    .max_w(px(740.))
                                    .py(px(40.))
                                    .px(px(36.))
                                    .text_size(px(16.))
                                    .line_height(px(26.))
                                    .child(gpui_component::text::markdown(value)),
                            ),
                    );
                }
                return body.child(center.child(content).child(footer));
            }
        }
        if let Some((kind, i, count)) = list {
            if left {
                let slides = kind == "Slide";
                let view = cx.entity();
                let heading = if slides { "Slides" } else { "Pages" };
                let list = uniform_list("navigator", count, move |range, w, cx| {
                    range
                        .map(|j| {
                            let cmd = format!("{kind} {j}");
                            let app = view.clone();
                            let preview = if slides {
                                let target = view.clone();
                                div()
                                    .w(px(194.))
                                    .h(px(108.))
                                    .bg(white())
                                    .overflow_hidden()
                                    .child(
                                        canvas(
                                            |_, _, _| (),
                                            move |b, _, w, cx| {
                                                target.update(cx, |a, cx| {
                                                    if let Some(n) = a
                                                        .tabs
                                                        .get_mut(a.active)
                                                        .and_then(File::native)
                                                    {
                                                        n.slide_preview(j, b, w, cx)
                                                    }
                                                })
                                            },
                                        )
                                        .size_full(),
                                    )
                            } else {
                                let id = match view.read(cx).tabs.get(view.read(cx).active) {
                                    Some(File::Other(n)) => match &n.model {
                                        Model::Picture(p) => p.image.id,
                                        _ => 0,
                                    },
                                    _ => 0,
                                };
                                let tile = w.use_keyed_state(
                                    SharedString::from(format!("pdf-{id}-{j}")),
                                    cx,
                                    |_, cx| {
                                        let a = view.read(cx);
                                        if let Some(File::Other(n)) = a.tabs.get(a.active)
                                            && let Model::Picture(p) = &n.model
                                        {
                                            p.thumbnail(j)
                                        } else {
                                            None
                                        }
                                    },
                                );
                                div().w(px(155.)).h(px(196.)).bg(white()).when_some(
                                    tile.read(cx).clone(),
                                    |e, image| {
                                        e.child(
                                            img(image).size_full().object_fit(ObjectFit::Contain),
                                        )
                                    },
                                )
                            };
                            let preview = preview
                                .rounded(px(4.))
                                .border_1()
                                .border_color(rgb(if j == i { BLUE } else { 0xe5e5e6 }));
                            let label = div().w(px(22.)).text_center().child((j + 1).to_string());
                            let line = if slides {
                                row().items_start().h(px(116.)).child(label).child(preview)
                            } else {
                                col()
                                    .items_center()
                                    .h(px(230.))
                                    .gap(px(4.))
                                    .child(preview)
                                    .child(label)
                            };
                            line.id(("thumb", j))
                                .w_full()
                                .cursor_pointer()
                                .text_color(rgb(if i == j { INK } else { MUTED }))
                                .on_click(move |_, w, cx| {
                                    app.update(cx, |a, cx| a.action(&cmd, w, cx))
                                })
                        })
                        .collect::<Vec<_>>()
                })
                .flex_1()
                .min_h_0()
                .w_full();
                body = body.child(
                    col().h_full().w(px(244.)).p(px(8.)).child(
                        card(heading)
                            .flex_1()
                            .min_h_0()
                            .when(slides, |e| {
                                e.child(
                                    tool("New slide", "Plus", cx)
                                        .absolute()
                                        .top(px(5.))
                                        .right(px(6.)),
                                )
                            })
                            .child(list),
                    ),
                );
            }
            footer = footer
                .child(format!(
                    "{count} {}",
                    kind.to_lowercase() + if count == 1 { "" } else { "s" }
                ))
                .child(spacer());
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
                    a.redraw(w, cx)
                }),
            )
            .on_mouse_move(cx.listener(|a, e: &MouseMoveEvent, w, cx| {
                if a.dragging
                    && e.dragging()
                    && let Some(t) = a.tabs.get_mut(a.active).and_then(File::native)
                {
                    t.pointer(e.position, None, &mut Host(w.text_system().clone()));
                    a.redraw(w, cx)
                }
            }))
            .on_scroll(cx.listener(|a, e: &ScrollEvent, w, cx| {
                if let Some(t) = a.tabs.get_mut(a.active).and_then(File::native) {
                    let delta = e.delta.pixel_delta(px(32.));
                    t.offset.0 -= f32::from(delta.x) as f64 / t.zoom;
                    t.offset.1 -= f32::from(delta.y) as f64 / t.zoom;
                    a.redraw(w, cx)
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
