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
        &mut self,
        [left, right]: [bool; 2],
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        self.refresh_native_find(cx);
        let dimensions = if right
            && let Some(Native {
                model: Model::Sheet(v),
                ..
            }) = self.tabs[self.active].native()
        {
            let g = v.grid(v.selection().sheet);
            (g.rows, g.cols)
        } else {
            (0, 0)
        };
        if let Some(n) = self.tabs.get_mut(self.active).and_then(File::native)
            && let (Some(pages), Model::Picture(p)) = (&mut n.pages, &n.model)
        {
            pages.sync(p, if n.fit { 0. } else { n.zoom });
        }
        if let Some(n) = self.tabs.get_mut(self.active).and_then(File::native)
            && let Model::Slides(v) = &n.model
        {
            let slide = v.selection().active;
            if n.notes.open(w) {
                let value = office_slides::notes_text(&v.doc, slide);
                if n.notes
                    .editor
                    .as_ref()
                    .is_none_or(|e| e.slide != slide || e.state.read(cx).value().as_str() != value)
                {
                    use gpui_component::input::{EditorState, InputEvent};
                    let state = cx.new(|cx| {
                        EditorState::new(w, cx)
                            .line_number(false)
                            .soft_wrap(true)
                            .placeholder("Click to add speaker notes")
                            .default_value(value)
                    });
                    let changes = cx.subscribe(&state, move |a, editor, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change)
                            && let Some(tab) = a.tabs.get_mut(a.active).and_then(File::native)
                            && tab.notes.editor.as_ref().is_some_and(|e| e.state == editor)
                            && let Model::Slides(v) = &mut tab.model
                            && v.selection().active == slide
                        {
                            v.set_notes(slide, &editor.read(cx).value());
                            cx.notify()
                        }
                    });
                    n.notes.editor = Some(Box::new(file::NotesEditor {
                        slide,
                        state,
                        _changes: changes,
                    }));
                }
            } else {
                n.notes.editor = None
            }
        }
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
                                    ("Baseline", info.color.is_some()),
                                    ("PaintBucket", info.fill.is_some()),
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
                                    (
                                        "AlignVerticalJustifyStart",
                                        info.valign.as_deref() == Some("top"),
                                    ),
                                    (
                                        "AlignVerticalJustifyCenter",
                                        info.valign.as_deref() == Some("center"),
                                    ),
                                    (
                                        "AlignVerticalJustifyEnd",
                                        info.valign.as_deref().unwrap_or("bottom") == "bottom",
                                    ),
                                ],
                                cx,
                            ))
                            .child(
                                row()
                                    .justify_between()
                                    .child(item("Borders", "Grid2X2", cx))
                                    .child(
                                        item("Wrap", "WrapText", cx)
                                            .when(info.wrap, |e| e.bg(rgb(0xe9f0ff))),
                                    )
                                    .child(item(
                                        if info.merged { "Unmerge" } else { "Merge" },
                                        "Merge",
                                        cx,
                                    )),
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
                        card("Chart").child(item("Insert chart", "ChartColumn", cx))
                    })
                    .child(
                        if let Some(table) = s.table_at(
                            i,
                            office_core::model::CellRef::new(sel.focus.0, sel.focus.1),
                        ) {
                            card("Table")
                                .child(field("Rename table", table.name, cx))
                                .child(table.range)
                        } else {
                            card("Table").child(item("Make table", "Table", cx))
                        },
                    )
                    .children(
                        ["Conditional formatting", "Data validation"]
                            .into_iter()
                            .map(|name| {
                                button(name, cx)
                                    .bg(white())
                                    .h(px(38.))
                                    .px(px(12.))
                                    .gap(px(6.))
                                    .text_color(rgb(MUTED))
                                    .child(name)
                                    .child(icon("ChevronRight").size(px(13.)))
                            }),
                    )
                    .child(
                        card("Rows and columns")
                            .child(
                                row()
                                    .child(item("Row above", "ArrowUpToLine", cx))
                                    .child(item("Row below", "ArrowDownToLine", cx)),
                            )
                            .child(
                                row()
                                    .child(item("Column left", "ArrowLeftToLine", cx))
                                    .child(item("Column right", "ArrowRightToLine", cx)),
                            )
                            .child(row().child(item("Delete row", "Minus", cx)).child(item(
                                "Delete column",
                                "Minus",
                                cx,
                            )))
                            .child(
                                row().gap(px(6.)).children(
                                    [("Rows", dimensions.0), ("Columns", dimensions.1)]
                                        .into_iter()
                                        .map(|(cmd, n)| {
                                            button(cmd, cx)
                                                .flex_1()
                                                .bg(rgb(FIELD))
                                                .gap(px(8.))
                                                .px(px(9.))
                                                .child(cmd)
                                                .child(
                                                    div().text_color(rgb(INK)).child(n.to_string()),
                                                )
                                        }),
                                ),
                            ),
                    )
                    .child(group(
                        "Sheet",
                        &[
                            "Rename sheet",
                            "Delete sheet",
                            "Fit columns",
                            "Clear",
                            "Find",
                            "Replace",
                        ],
                        cx,
                    ));
                if let Some(validation) = info.validation {
                    if let Some(prompt) = validation.prompt {
                        panel = panel.child(card("Input message").child(prompt))
                    }
                    if let Some(list) = validation.list {
                        panel = panel.child(card("Choose a value").children(
                            list.into_iter().enumerate().map(|(index, value)| {
                                button(format!("Choose value {index}"), cx).child(value)
                            }),
                        ))
                    }
                }
            }
            Model::Slides(v) => {
                list = Some(("Slide", v.selection().active, v.slides().len()));
                content = content
                    .flex()
                    .flex_col()
                    .child(div().flex_1().min_h_0().child(self.native_canvas(cx)))
                    .when_some(n.notes.editor.as_ref(), |e, notes| {
                        e.child(
                            card("Notes").mt(px(10.)).h(px(132.)).flex_none().child(
                                div().flex_1().min_h_0().overflow_hidden().child(
                                    gpui_component::input::Editor::new(&notes.state)
                                        .appearance(false)
                                        .bordered(false)
                                        .font_family("Inter")
                                        .text_size(px(13.))
                                        .size_full(),
                                ),
                            ),
                        )
                    });
                let index = v.selection().active;
                let slide = &v.slides()[index];
                let settings = office_slides::transition(slide);
                let transition = settings
                    .as_ref()
                    .map(|t| {
                        let mut label = t.kind.clone();
                        if let Some(ch) = label.get_mut(..1) {
                            ch.make_ascii_uppercase()
                        }
                        label
                    })
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "None".into());
                let named = |cmd: &'static str, label: &'static str, ico: &'static str| {
                    button(cmd, cx)
                        .flex_1()
                        .px(px(7.))
                        .gap(px(8.))
                        .child(icon(ico).text_color(rgb(MUTED)))
                        .child(label)
                };
                panel = panel
                    .child(
                        card("Insert")
                            .child(
                                row()
                                    .child(item("Text box", "Type", cx))
                                    .child(item("Shape", "Shapes", cx)),
                            )
                            .child(
                                row()
                                    .child(named("Insert table", "Table", "Table"))
                                    .child(item("Image", "Image", cx)),
                            )
                            .child(
                                row()
                                    .child(item("Excel", "FileSpreadsheet", cx))
                                    .child(item("Video", "Video", cx)),
                            )
                            .child(row().child(item("Equation", "Sigma", cx)).child(named(
                                "New slide",
                                "Slide",
                                "Plus",
                            ))),
                    )
                    .child(
                        card("Slide")
                            .child(
                                row()
                                    .absolute()
                                    .top(px(10.))
                                    .right(px(12.))
                                    .text_color(rgb(MUTED))
                                    .child(format!("{} of {}", index + 1, v.slides().len())),
                            )
                            .child(
                                row()
                                    .justify_between()
                                    .child(tool("Duplicate slide", "Copy", cx))
                                    .child(
                                        tool("Move up", "ArrowUpToLine", cx)
                                            .when(index == 0, |b| b.opacity(0.35)),
                                    )
                                    .child(
                                        tool("Move down", "ArrowDownToLine", cx)
                                            .when(index + 1 == v.slides().len(), |b| {
                                                b.opacity(0.35)
                                            }),
                                    )
                                    .child(tool(
                                        "Hide slide",
                                        if slide.hidden { "Eye" } else { "EyeOff" },
                                        cx,
                                    ))
                                    .child(tool("Delete slide", "Trash2", cx)),
                            ),
                    )
                    .child(
                        card("Transition")
                            .child(field("Transition", transition, cx))
                            .when_some(settings.as_ref(), |e, t| {
                                let e = e.when(
                                    matches!(
                                        t.kind.as_str(),
                                        "push" | "cover" | "uncover" | "wipe"
                                    ),
                                    |e| {
                                        e.child(
                                            row().children(
                                                [
                                                    ("From right", "l", "ArrowLeft"),
                                                    ("From left", "r", "ArrowRight"),
                                                    ("From bottom", "u", "ArrowUp"),
                                                    ("From top", "d", "ArrowDown"),
                                                ]
                                                .map(|(label, dir, ico)| {
                                                    tool(label, ico, cx)
                                                        .flex_1()
                                                        .when(
                                                            t.direction.as_deref().unwrap_or("l")
                                                                == dir,
                                                            |e| {
                                                                e.bg(rgb(0xeaf0fc))
                                                                    .text_color(rgb(BLUE))
                                                            },
                                                        )
                                                        .tooltip(move |w, cx| {
                                                            gpui_component::tooltip::Tooltip::new(
                                                                label,
                                                            )
                                                            .build(w, cx)
                                                        })
                                                }),
                                            ),
                                        )
                                    },
                                );
                                e.when(!matches!(t.kind.as_str(), "" | "none" | "cut"), |e| {
                                    e.child(
                                        button("Duration (s)", cx)
                                            .px(px(7.))
                                            .child("Duration")
                                            .child(spacer())
                                            .child(format!(
                                                "{} s",
                                                t.duration_ms.unwrap_or(700) as f64 / 1000.
                                            )),
                                    )
                                })
                                .child(
                                    row()
                                        .child(
                                            button("On click", cx)
                                                .flex_1()
                                                .gap(px(4.))
                                                .px(px(6.))
                                                .child(icon("Check").opacity(if t.on_click {
                                                    1.
                                                } else {
                                                    0.15
                                                }))
                                                .child("On click"),
                                        )
                                        .child(button("Advance after (s)", cx).flex_1().child(
                                            t.after_ms.map_or_else(
                                                || "After…".to_string(),
                                                |ms| format!("After {} s", ms as f64 / 1000.),
                                            ),
                                        )),
                                )
                            })
                            .child(item("Use on every slide", "Copy", cx)),
                    )
                    .child(card("Design").child(
                        row().child(item("Theme", "Palette", cx)).child(item(
                            "Layout",
                            "LayoutTemplate",
                            cx,
                        )),
                    ))
                    .child(
                        button("Linked Excel", cx)
                            .bg(white())
                            .h(px(38.))
                            .px(px(12.))
                            .gap(px(6.))
                            .text_color(rgb(MUTED))
                            .child("Linked Excel")
                            .child(icon("ChevronRight").size(px(13.))),
                    )
                    .child(
                        card("Present")
                            .child(item("Play from this slide", "Play", cx))
                            .child(item("Play from start", "Play", cx)),
                    )
                    .child(
                        card("Check").child(
                            button("Check layout", cx)
                                .bg(rgb(FIELD))
                                .justify_center()
                                .child("Check layout"),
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
                                .child(row().child(item("Bullets", "List", cx)).child(item(
                                    "Numbering",
                                    "ListOrdered",
                                    cx,
                                )))
                                .child(
                                    row()
                                        .child(item("Edit text", "Type", cx))
                                        .child(item("Link", "Link", cx)),
                                )
                                .child(row().child(item("Open link", "Link", cx))),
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
                if let Some(pages) = &n.pages
                    && !n.fit
                {
                    content = content.child(pages.render(width, cx));
                } else {
                    let image = div()
                        .relative()
                        .flex_none()
                        .when_else(
                            n.fit,
                            |e| e.size_full(),
                            |e| {
                                e.w(px((width as f64 * n.zoom) as f32))
                                    .h(px((height as f64 * n.zoom) as f32))
                            },
                        )
                        .child(
                            img(p.image.for_display(w, cx))
                                .absolute()
                                .inset_0()
                                .max_h_full()
                                .max_w_full()
                                .object_fit(ObjectFit::Contain)
                                .size_full(),
                        )
                        .when(p.pdf(), |e| e.child(Self::picture_overlay(cx)));
                    content = content.child(
                        div()
                            .size_full()
                            .id("picture")
                            .overflow_scroll()
                            .flex()
                            .child(image.mx_auto().my_auto()),
                    );
                }
                if !p.fields.is_empty() {
                    let mut fields = card("Form fields");
                    for (i, field) in p.fields.iter().enumerate() {
                        fields = fields.child(
                            button(format!("PDF field {i}"), cx)
                                .px(px(6.))
                                .gap(px(5.))
                                .child(div().flex_1().truncate().child(field.label.clone()))
                                .child(
                                    div()
                                        .max_w(relative(0.50))
                                        .truncate()
                                        .text_color(rgb(BLUE))
                                        .child(field.value.clone()),
                                ),
                        );
                    }
                    panel = panel.child(fields);
                }
                if p.pdf() {
                    let icon_button =
                        |cmd: &'static str, name: &'static str, label: &'static str| {
                            tool(cmd, name, cx).flex_1().tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(label).build(w, cx)
                            })
                        };
                    let act = |cmd: &'static str, name: &'static str, label: &'static str| {
                        button(cmd, cx)
                            .flex_1()
                            .px(px(6.))
                            .gap(px(6.))
                            .child(icon(name).size(px(15.)))
                            .child(label)
                    };
                    panel = panel.child(
                        card("Annotate").child(
                            row().gap(px(2.)).children(
                                [
                                    ("Pointer", "MousePointer2", "Select"),
                                    ("Highlighter", "Highlighter", "Highlight"),
                                    ("Add text", "Type", "Add text"),
                                    ("Pen", "PenLine", "Draw"),
                                    ("Image", "ImagePlus", "Place an image"),
                                ]
                                .map(|(cmd, name, label)| {
                                    icon_button(cmd, name, label).when(
                                        annotation::Tool::from_name(cmd) == Some(p.tool),
                                        |e| e.bg(rgb(0xeaf0fc)).text_color(rgb(BLUE)),
                                    )
                                }),
                            ),
                        ),
                    );
                    panel = panel.child(
                        card("Sign")
                            .child(
                                row().gap(px(3.)).children(
                                    [
                                        ("Add signature", annotation::Tool::Signature),
                                        ("Add initials", annotation::Tool::Initials),
                                    ]
                                    .map(|(cmd, tool)| {
                                        act(cmd, "Plus", cmd)
                                            .px(px(2.))
                                            .gap(px(2.))
                                            .text_size(px(11.5))
                                            .justify_center()
                                            .bg(rgb(0xf4f4f6))
                                            .when(p.tool == tool, |e| {
                                                e.bg(rgb(0xeaf0fc)).text_color(rgb(BLUE))
                                            })
                                    }),
                                ),
                            )
                            .child(row().children(
                                [("Date", "Calendar"), ("Check", "Check"), ("Cross", "X")].map(
                                    |(cmd, name)| {
                                        act(cmd, name, cmd).px(px(3.)).gap(px(4.)).when(
                                            annotation::Tool::from_name(cmd) == Some(p.tool),
                                            |e| e.bg(rgb(0xeaf0fc)).text_color(rgb(BLUE)),
                                        )
                                    },
                                ),
                            )),
                    );
                    if p.pending.is_some() {
                        footer = footer.child(if p.tool == annotation::Tool::Image {
                            "Click to place or drag to size the image"
                        } else {
                            "Click to place text"
                        });
                    }
                    panel = panel.child(
                        card(format!("Page {}", p.page + 1))
                            .child(
                                row().children(
                                    [
                                        ("Rotate left", "RotateCcw", true),
                                        ("Rotate right", "RotateCw", true),
                                        ("Move up", "ArrowUp", p.page > 0),
                                        ("Move down", "ArrowDown", p.page + 1 < p.count),
                                    ]
                                    .map(
                                        |(cmd, name, enabled)| {
                                            if enabled {
                                                icon_button(cmd, name, cmd).into_any_element()
                                            } else {
                                                row()
                                                    .flex_1()
                                                    .h(px(28.))
                                                    .justify_center()
                                                    .opacity(0.35)
                                                    .child(icon(name))
                                                    .into_any_element()
                                            }
                                        },
                                    ),
                                ),
                            )
                            .child(
                                row()
                                    .child(act("Duplicate", "Copy", "Duplicate"))
                                    .child(act("Insert PDF", "FilePlus", "Insert")),
                            )
                            .child(
                                row()
                                    .child(act("Extract", "FileOutput", "Extract"))
                                    .when_else(
                                        p.count > 1,
                                        |e| e.child(act("Delete page", "Trash2", "Delete")),
                                        |e| {
                                            e.child(
                                                row()
                                                    .flex_1()
                                                    .px(px(6.))
                                                    .gap(px(6.))
                                                    .opacity(0.35)
                                                    .child(icon("Trash2"))
                                                    .child("Delete"),
                                            )
                                        },
                                    ),
                            )
                            .child(
                                act("Save flattened copy", "Stamp", "Save flattened copy…")
                                    .flex_none(),
                            ),
                    );
                    panel = panel.child(
                        card("Edit")
                            .child(
                                act("Word (.docx)", "FileText", "Edit as Word document")
                                    .flex_none(),
                            )
                            .child(act("Recognize text", "Search", "Recognize text").flex_none()),
                    );
                    let (size, version) = p.info();
                    let paper = match (width.min(height), width.max(height)) {
                        (612, 792) => "US Letter".to_string(),
                        (595..=596, 841..=842) => "A4".to_string(),
                        (612, 1008) => "US Legal".to_string(),
                        (419..=420, 595..=596) => "A5".to_string(),
                        _ => format!("{width} × {height} pt"),
                    };
                    panel = panel.child(
                        card("Document").children(
                            [
                                ("Pages", p.count.to_string()),
                                ("Page size", paper),
                                ("File size", size),
                                ("PDF version", version),
                            ]
                            .into_iter()
                            .map(|(name, value)| {
                                row()
                                    .px(px(8.))
                                    .text_color(rgb(SECONDARY))
                                    .child(name)
                                    .child(spacer())
                                    .child(div().text_color(rgb(INK)).child(value))
                            }),
                        ),
                    );
                } else {
                    panel = panel.child(group(
                        "Image",
                        &[
                            "Rotate left",
                            "Rotate right",
                            "Flip horizontal",
                            "Flip vertical",
                        ],
                        cx,
                    ));
                    footer = footer.child(format!("{width} × {height}"))
                }
            }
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
                return body.child(center.child(content).child(footer));
            }
        }
        if let Some((kind, i, count)) = list {
            if left {
                let slides = kind == "Slide";
                let view = cx.entity();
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
                                        Model::Picture(p) => p.generation,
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
                                            img(image.for_display(w, cx))
                                                .size_full()
                                                .object_fit(ObjectFit::Contain),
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
                .when_some(n.pages.as_ref(), |list, pages| {
                    list.track_scroll(&pages.thumbs)
                })
                .w_full();
                let navigator = if let Model::Picture(p) = &n.model {
                    let outline = p.outline.is_some();
                    let tabs = row()
                        .mx(px(6.))
                        .h(px(28.))
                        .rounded(px(8.))
                        .bg(rgb(0xf1f1f3))
                        .children(
                            [
                                ("Pages", "PDF thumbnails", !outline),
                                ("Outline", "PDF outlines", outline),
                            ]
                            .map(|(label, cmd, on)| {
                                button(cmd, cx)
                                    .flex_1()
                                    .justify_center()
                                    .when(on, |e| e.bg(rgb(0xe1e6f3)).text_color(rgb(BLUE)))
                                    .child(label)
                            }),
                        );
                    let panel = col()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .gap(px(8.))
                        .pt(px(10.))
                        .rounded(px(11.))
                        .bg(white())
                        .child(tabs);
                    if let Some(entries) = &p.outline {
                        if entries.is_empty() {
                            panel.child(div().p(px(14.)).text_color(rgb(MUTED)).child("No outline"))
                        } else {
                            let view = cx.entity();
                            panel.child(
                                uniform_list("pdf-outline", entries.len(), move |range, _, cx| {
                                    let a = view.read(cx);
                                    let Some(File::Other(n)) = a.tabs.get(a.active) else {
                                        return Vec::new();
                                    };
                                    let Model::Picture(p) = &n.model else {
                                        return Vec::new();
                                    };
                                    let Some(items) = &p.outline else {
                                        return Vec::new();
                                    };
                                    range
                                        .filter_map(|index| {
                                            let entry = items.get(index)?;
                                            let app = view.clone();
                                            Some(
                                                row()
                                                    .id(("bookmark", index))
                                                    .w_full()
                                                    .h(px(30.))
                                                    .pr(px(12.))
                                                    .pl(px(12. + entry.depth.min(8) as f32 * 12.))
                                                    .gap(px(6.))
                                                    .text_color(rgb(SECONDARY))
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .truncate()
                                                            .child(entry.title.clone()),
                                                    )
                                                    .when_some(entry.page, |r, page| {
                                                        r.cursor_pointer()
                                                            .hover(|s| s.bg(rgb(0xf1f1f3)))
                                                            .when(p.page == page, |r| {
                                                                r.text_color(rgb(BLUE))
                                                            })
                                                            .child((page + 1).to_string())
                                                            .on_click(move |_, w, cx| {
                                                                app.update(cx, |a, cx| {
                                                                    a.action(
                                                                        &format!("Page {page}"),
                                                                        w,
                                                                        cx,
                                                                    )
                                                                })
                                                            })
                                                    }),
                                            )
                                        })
                                        .collect::<Vec<_>>()
                                })
                                .flex_1()
                                .min_h_0()
                                .w_full(),
                            )
                        }
                    } else {
                        panel.child(list)
                    }
                } else {
                    card("Slides")
                        .flex_1()
                        .min_h_0()
                        .child(
                            tool("New slide", "Plus", cx)
                                .absolute()
                                .top(px(5.))
                                .right(px(6.)),
                        )
                        .child(list)
                };
                body = body.child(col().h_full().w(px(244.)).p(px(8.)).child(navigator));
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
            .child(tool("Plus", "Plus", cx))
            .when(matches!(n.model, Model::Slides(_)), |e| {
                e.child(
                    tool("Toggle notes", "StickyNote", cx)
                        .when(n.notes.open(w), |e| {
                            e.bg(rgb(0xeaf0fc)).text_color(rgb(BLUE))
                        })
                        .tooltip(|w, cx| {
                            gpui_component::tooltip::Tooltip::new("Speaker notes").build(w, cx)
                        }),
                )
                .child(tool("Play from this slide", "Play", cx).tooltip(|w, cx| {
                    gpui_component::tooltip::Tooltip::new("Play from this slide").build(w, cx)
                }))
            });
        if let Some(bar) = &self.find {
            content = content.relative().child(self.find_bar(bar, cx));
        }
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

impl Workspace {
    fn pdf_point(&mut self, position: Point<Pixels>, clicks: usize) {
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        let Model::Picture(p) = &mut n.model else {
            return;
        };
        if !self.bounds.contains(&position) {
            return;
        }

        let at = position - self.bounds.origin;
        let coord = [
            at.x / self.bounds.size.width * p.dimensions.0 as f32,
            at.y / self.bounds.size.height * p.dimensions.1 as f32,
        ];
        if p.tool == annotation::Tool::Select {
            if clicks > 0 {
                if let Some(layer) = p.text_layer() {
                    layer.begin(coord, clicks)
                }
            } else if let Some(layer) = &mut p.selection {
                layer.extend(coord)
            }
            return;
        }
        if clicks > 0 {
            p.stroke.clear()
        } else if p.stroke.is_empty() {
            return;
        }
        if p.stroke.last() != Some(&coord) {
            p.stroke.push(coord)
        }
    }
    pub(super) fn finish_gesture(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(n) = self.tabs.get_mut(self.active).and_then(File::native)
            && n.finish_sheet_drag()
        {
            self.redraw(w, cx);
            return;
        }
        if let Some(n) = self.tabs.get_mut(self.active).and_then(File::native)
            && let Model::Picture(p) = &mut n.model
            && !p.stroke.is_empty()
        {
            if let Err(e) = p.finish_stroke() {
                self.status = e.to_string()
            }
            self.redraw(w, cx)
        }
    }
    pub(crate) fn picture_overlay(cx: &Context<Self>) -> Div {
        let view = cx.entity();
        div()
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|a, e: &MouseDownEvent, w, cx| {
                    if a.bounds.contains(&e.position)
                        && let Some(File::Other(n)) = a.tabs.get(a.active)
                        && let Model::Picture(p) = &n.model
                        && p.tool == annotation::Tool::Select
                    {
                        let pos = e.position - a.bounds.origin;
                        let x = pos.x / a.bounds.size.width;
                        let y = pos.y / a.bounds.size.height;
                        if let Some(i) = p.fields.iter().position(|field| {
                            let [l, t, r, b] = field.rect;
                            (l..=r).contains(&x) && (t..=b).contains(&y)
                        }) {
                            cx.stop_propagation();
                            a.action(&format!("PDF field {i}"), w, cx);
                            return;
                        }
                    }
                    a.pdf_point(e.position, e.click_count);
                    a.redraw(w, cx)
                }),
            )
            .on_mouse_move(cx.listener(|a, e: &MouseMoveEvent, w, cx| {
                if e.dragging() {
                    a.pdf_point(e.position, 0);
                    a.redraw(w, cx)
                }
            }))
            .child(
                canvas(
                    |_, _, _| (),
                    move |b, _, w, cx| {
                        view.update(cx, |a, _| {
                            let Some(n) = a.tabs.get_mut(a.active).and_then(File::native) else {
                                return;
                            };
                            let Model::Picture(p) = &n.model else { return };
                            let (width, height) = (p.dimensions.0 as f32, p.dimensions.1 as f32);
                            let scale = (b.size.width / width).min(b.size.height / height);
                            a.bounds = Bounds::centered_at(
                                b.center(),
                                size(scale * width, scale * height),
                            );
                            if p.tool == annotation::Tool::Select {
                                if let Some(text) = &p.selection {
                                    for &[l, t, r, b] in &text.boxes {
                                        w.paint_quad(fill(
                                            Bounds::new(
                                                a.bounds.origin + point(scale * l, scale * t),
                                                gpui::size(scale * (r - l), scale * (b - t)),
                                            ),
                                            rgba(0x438bff50),
                                        ));
                                    }
                                }
                                for field in &p.fields {
                                    let [l, t, r, b] = field.rect;
                                    let size = a.bounds.size;
                                    let origin =
                                        a.bounds.origin + point(size.width * l, size.height * t);
                                    let extent =
                                        gpui::size(size.width * (r - l), size.height * (b - t));
                                    w.paint_quad(fill(
                                        Bounds::new(origin, extent),
                                        rgba(0x478aeb22),
                                    ));
                                }
                            }
                            if let Some(first) = p.stroke.first() {
                                let at = |pt: &[f32; 2]| {
                                    a.bounds.origin + point(scale * pt[0], scale * pt[1])
                                };
                                let mut line = PathBuilder::stroke(scale * p.tool.width());
                                line.move_to(at(first));
                                for pt in p.stroke.iter().skip(1) {
                                    line.line_to(at(pt))
                                }
                                if let Ok(path) = line.build() {
                                    w.paint_path(
                                        path,
                                        if p.tool == annotation::Tool::Highlight {
                                            rgba(0xffdf005e)
                                        } else {
                                            rgb(0x143078)
                                        },
                                    );
                                }
                            }
                        })
                    },
                )
                .size_full(),
            )
    }
}
