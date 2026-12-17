// The presentation editor's window: slide strip, canvas, notes, inspector,
// popover menus and context menus. Buttons send typed `SlideCmd`s.
use super::*;
use crate::slides::{
    DIRECTIONS, FONTS, SHAPES, SWATCHES, SlideCmd, SlideField, SlideMenu, TABLE_STYLES, TEMPLATES,
    TRANSITIONS, directional,
};
use office_slides::view::Element;

/// What a context menu acts on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Popup {
    Object,
    Strip(usize),
}

fn sb(id: impl Into<SharedString>, cmd: SlideCmd, cx: &Context<Workspace>) -> Button {
    row()
        .id(ElementId::Name(id.into()))
        .h(px(28.))
        .rounded(px(7.))
        .cursor_pointer()
        .text_color(rgb(SECONDARY))
        .hover(|s| s.bg(rgba(0x0000000d)).text_color(rgb(INK)))
        .on_click(cx.listener(move |a, _, w, cx| a.slide_cmd(cmd.clone(), w, cx)))
}
fn sitem(label: &'static str, ico: &'static str, cmd: SlideCmd, cx: &Context<Workspace>) -> Button {
    sb(label, cmd, cx)
        .flex_1()
        .px(px(7.))
        .gap(px(8.))
        .child(icon(ico).text_color(rgb(MUTED)))
        .child(label)
}
fn stool(
    tip: &'static str,
    ico: &'static str,
    cmd: SlideCmd,
    on: bool,
    cx: &Context<Workspace>,
) -> Button {
    sb(tip, cmd, cx)
        .justify_center()
        .flex_1()
        .min_w(px(28.))
        .child(icon(ico))
        .when(on, |e| e.bg(rgb(0xeaf0fc)).text_color(rgb(BLUE)))
        .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(tip).build(w, cx))
}
fn sfield(
    id: &'static str,
    label: impl Into<SharedString>,
    value: impl Into<SharedString>,
    cmd: SlideCmd,
    cx: &Context<Workspace>,
) -> Button {
    sb(id, cmd, cx)
        .flex_1()
        .h(px(30.))
        .bg(rgb(FIELD))
        .text_color(rgb(INK))
        .px(px(9.))
        .gap(px(6.))
        .child(div().text_color(rgb(MUTED)).child(label.into()))
        .child(spacer())
        .child(value.into())
}
fn swatch(id: String, hex: &'static str, cmd: SlideCmd, cx: &Context<Workspace>) -> Button {
    sb(id, cmd, cx)
        .w(px(20.))
        .h(px(20.))
        .rounded(px(10.))
        .border_1()
        .border_color(rgb(0xd5d5da))
        .bg(rgb(u32::from_str_radix(hex, 16).unwrap_or(0)))
}
fn title_case(kind: &str) -> String {
    TRANSITIONS
        .iter()
        .find(|(_, k)| *k == kind)
        .map_or_else(|| kind.to_owned(), |(l, _)| (*l).to_owned())
}
fn n(x: f64) -> String {
    format!("{}", (x * 10.).round() / 10.)
}

impl Workspace {
    /// Keeps the notes editor on the active slide's notes.
    fn sync_notes(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        let Model::Slides(v) = &n.model else { return };
        let slide = v.selection().active;
        if !n.notes.open(w) {
            n.notes.editor = None;
            return;
        }
        let value = office_slides::notes_text(&v.doc, slide);
        if n.notes
            .editor
            .as_ref()
            .is_some_and(|e| e.slide == slide && e.state.read(cx).value().as_str() == value)
        {
            return;
        }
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

    pub(super) fn slides_body(
        &mut self,
        [left, right]: [bool; 2],
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        self.refresh_native_find(cx);
        self.sync_notes(w, cx);
        let host = &mut Host(w.text_system().clone());
        let tab = &mut self.tabs[self.active];
        w.set_window_title(&format!("{} — Writan", tab.title()));
        let File::Other(n) = tab else { unreachable!() };
        let notes_open = n.notes.open(w);
        let (fit, zoom) = (n.fit, n.zoom);
        let context = n.slides.context;
        let picked = n.slides.picked.clone();
        let strip_drag = n.slides.strip_drag;
        let Model::Slides(v) = &mut n.model else {
            unreachable!()
        };
        let index = v.selection().active;
        let count = v.slides().len();
        let selected: Vec<Element> = if v.selection().frames.is_empty() {
            Vec::new()
        } else {
            let ids = v.selection().frames.clone();
            v.elements(host, index)
                .into_iter()
                .filter(|e| e.id.parse::<u32>().ok().is_some_and(|id| ids.contains(&id)))
                .collect()
        };
        let panel = self.slides_inspector(&selected, &picked, cx);
        let File::Other(n) = &self.tabs[self.active] else {
            unreachable!()
        };
        let mut content = div()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().child(self.slide_canvas(cx)))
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
        if let Some(bar) = &self.find {
            content = content.relative().child(self.find_bar(bar, cx));
        }
        let footer = row()
            .h(px(32.))
            .px(px(12.))
            .text_size(px(12.))
            .text_color(rgb(MUTED))
            .child(format!(
                "{count} slide{}",
                if count == 1 { "" } else { "s" }
            ))
            .child(spacer())
            .child(sb("Previous", SlideCmd::Previous, cx).px(px(8.)).child("‹"))
            .child(format!("{} / {}", index + 1, count))
            .child(sb("Next", SlideCmd::Next, cx).px(px(8.)).child("›"))
            .child(spacer())
            .child(stool("Undo", "Undo2", SlideCmd::Undo, false, cx).flex_none())
            .child(stool("Redo", "Redo2", SlideCmd::Redo, false, cx).flex_none())
            .child(tool("Minus", "Minus", cx))
            .child(button("Fit", cx).child(if fit {
                "Fit".to_owned()
            } else {
                format!("{:.0}%", zoom * 100.)
            }))
            .child(tool("Plus", "Plus", cx))
            .child(
                stool(
                    "Speaker notes",
                    "StickyNote",
                    SlideCmd::ToggleNotes,
                    notes_open,
                    cx,
                )
                .flex_none(),
            )
            .child(
                stool(
                    "Play from this slide",
                    "Play",
                    SlideCmd::Play { from_start: false },
                    false,
                    cx,
                )
                .flex_none(),
            );
        let mut body = row().size_full();
        if left {
            body = body.child(self.slide_strip(index, count, &picked, strip_drag, cx));
        }
        body.child(
            col()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(content)
                .child(footer),
        )
        .when(right, |b| b.child(panel))
        .when_some(context, |b, (at, popup)| {
            b.child(self.slide_context(at, popup, cx))
        })
    }

    fn slide_strip(
        &self,
        active: usize,
        count: usize,
        picked: &[usize],
        drag: Option<(usize, usize)>,
        cx: &Context<Self>,
    ) -> Div {
        let view = cx.entity();
        let picked = picked.to_vec();
        let list = uniform_list("slide-strip", count, move |range, _, cx| {
            let hidden: Vec<(bool, bool)> = {
                let a = view.read(cx);
                match a.tabs.get(a.active) {
                    Some(File::Other(n)) => match &n.model {
                        Model::Slides(v) => range
                            .clone()
                            .map(|j| {
                                v.slides().get(j).map_or((false, false), |s| {
                                    (s.hidden, office_slides::transition(s).is_some())
                                })
                            })
                            .collect(),
                        _ => vec![(false, false); range.len()],
                    },
                    _ => vec![(false, false); range.len()],
                }
            };
            range
                .zip(hidden)
                .map(|(j, (hidden, transition))| {
                    let target = view.clone();
                    let on = j == active || picked.contains(&j);
                    let preview = div()
                        .w(px(194.))
                        .h(px(108.))
                        .bg(white())
                        .overflow_hidden()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(rgb(if on { BLUE } else { 0xe5e5e6 }))
                        .when(hidden, |e| e.opacity(0.45))
                        .child(
                            canvas(
                                |_, _, _| (),
                                move |b, _, w, cx| {
                                    target.update(cx, |a, cx| {
                                        if let Some(n) =
                                            a.tabs.get_mut(a.active).and_then(File::native)
                                        {
                                            n.slide_preview(j, b, w, cx)
                                        }
                                    })
                                },
                            )
                            .size_full(),
                        );
                    let label = col()
                        .w(px(22.))
                        .items_center()
                        .gap(px(4.))
                        .child((j + 1).to_string())
                        .when(transition, |e| e.child(icon("Play").size(px(11.))))
                        .when(hidden, |e| e.child(icon("EyeOff").size(px(11.))));
                    let line = |above: bool| {
                        div()
                            .absolute()
                            .left(px(22.))
                            .right_0()
                            .h(px(2.))
                            .bg(rgb(BLUE))
                            .when_else(above, |e| e.top_0(), |e| e.bottom_0())
                    };
                    let press = view.clone();
                    let over = view.clone();
                    let up = view.clone();
                    let menu = view.clone();
                    row()
                        .id(("thumb", j))
                        .relative()
                        .items_start()
                        .h(px(116.))
                        .w_full()
                        .cursor_pointer()
                        .text_color(rgb(if on { INK } else { MUTED }))
                        .child(label)
                        .child(preview)
                        .when_some(
                            drag.filter(|(from, to)| *to == j && from != to),
                            |e, (from, _)| e.child(line(from > j)),
                        )
                        .on_mouse_down(MouseButton::Left, move |e, w, cx| {
                            press.update(cx, |a, cx| a.strip_press(j, e.modifiers, w, cx))
                        })
                        .on_mouse_move(move |e, w, cx| {
                            if e.dragging() {
                                over.update(cx, |a, cx| a.strip_over(j, w, cx))
                            }
                        })
                        .on_mouse_up(MouseButton::Left, move |_, w, cx| {
                            up.update(cx, |a, cx| a.strip_release(w, cx))
                        })
                        .on_mouse_down(MouseButton::Right, move |e, w, cx| {
                            menu.update(cx, |a, cx| a.strip_context(j, e.position, w, cx))
                        })
                })
                .collect::<Vec<_>>()
        })
        .flex_1()
        .min_h_0()
        .w_full();
        col().h_full().w(px(244.)).p(px(8.)).child(
            card("Slides")
                .flex_1()
                .min_h_0()
                .child(
                    stool(
                        "New slide",
                        "Plus",
                        SlideCmd::Menu(SlideMenu::NewSlide),
                        false,
                        cx,
                    )
                    .flex_none()
                    .absolute()
                    .top(px(5.))
                    .right(px(6.)),
                )
                .child(list),
        )
    }

    fn strip_press(&mut self, j: usize, m: Modifiers, w: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        let Model::Slides(v) = &mut n.model else {
            return;
        };
        n.slides.context = None;
        self.menu.clear();
        let ui = &mut n.slides;
        if m.control || m.platform {
            if let Some(at) = ui.picked.iter().position(|&p| p == j) {
                ui.picked.remove(at);
            } else {
                ui.picked.push(j);
                // The active slide stays picked once another joins it.
                let active = v.selection().active;
                if !ui.picked.contains(&active) {
                    ui.picked.push(active);
                }
            }
        } else if m.shift {
            let from = ui.anchor.unwrap_or(v.selection().active);
            ui.picked = (from.min(j)..=from.max(j)).collect();
            v.set_active(j);
        } else {
            ui.picked.clear();
            ui.anchor = Some(j);
            ui.strip_drag = Some((j, j));
            v.set_active(j);
        }
        self.dragging = true;
        self.focus.focus(w, cx);
        self.redraw(w, cx)
    }
    fn strip_over(&mut self, j: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        if let Some((_, to)) = &mut n.slides.strip_drag
            && *to != j
        {
            *to = j;
            self.redraw(w, cx)
        }
    }
    fn strip_release(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        if let Some((from, to)) = n.slides.strip_drag.take()
            && from != to
        {
            self.slide_cmd(SlideCmd::MoveSlide { from, to }, w, cx)
        } else {
            self.redraw(w, cx)
        }
    }
    fn strip_context(
        &mut self,
        j: usize,
        at: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        let Model::Slides(v) = &mut n.model else {
            return;
        };
        // Right-clicking inside the picked set acts on all of it.
        if !n
            .slides
            .targets(v.selection().active, v.slides().len())
            .contains(&j)
        {
            n.slides.picked.clear();
            v.set_active(j);
        }
        n.slides.context = Some((at, Popup::Strip(j)));
        self.menu.clear();
        self.redraw(w, cx)
    }

    fn slide_context(&self, at: Point<Pixels>, popup: Popup, cx: &Context<Self>) -> AnyElement {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return div().into_any_element();
        };
        let Model::Slides(v) = &n.model else {
            return div().into_any_element();
        };
        let entry =
            |label: String, cmd: SlideCmd| sb(label.clone(), cmd, cx).px(px(10.)).child(label);
        let mut list = col()
            .w(px(220.))
            .rounded(px(10.))
            .bg(white())
            .shadow_lg()
            .p(px(6.))
            .gap(px(2.))
            .text_size(px(13.));
        match popup {
            Popup::Object => {
                let frames = v.selection().frames.len();
                if frames == 0 {
                    list = list
                        .child(entry("Paste".into(), SlideCmd::Paste))
                        .child(entry("Select all".into(), SlideCmd::SelectAll))
                        .child(entry(
                            "New slide".into(),
                            SlideCmd::Menu(SlideMenu::NewSlide),
                        ));
                } else {
                    let group = frames == 1
                        && v.frame(v.selection().frames[0]).is_some_and(|f| {
                            matches!(f.content, office_core::model::FrameContent::Group { .. })
                        });
                    list = list
                        .child(entry("Cut".into(), SlideCmd::Cut))
                        .child(entry("Copy".into(), SlideCmd::Copy))
                        .child(entry("Paste".into(), SlideCmd::Paste))
                        .when(crate::slides::selected_math(v).is_some(), |l| {
                            l.child(entry(
                                "Edit equation".into(),
                                SlideCmd::Dialog(SlideField::Equation),
                            ))
                        })
                        .child(entry("Duplicate".into(), SlideCmd::Duplicate))
                        .when(frames > 1, |l| {
                            l.child(entry("Group".into(), SlideCmd::Group))
                        })
                        .when(group, |l| {
                            l.child(entry("Ungroup".into(), SlideCmd::Ungroup))
                        })
                        .child(entry("Bring to front".into(), SlideCmd::Restack("front")))
                        .child(entry("Bring forward".into(), SlideCmd::Restack("forward")))
                        .child(entry("Send backward".into(), SlideCmd::Restack("backward")))
                        .child(entry("Send to back".into(), SlideCmd::Restack("back")))
                        .child(entry("Delete".into(), SlideCmd::Delete));
                }
            }
            Popup::Strip(j) => {
                let targets = n.slides.targets(v.selection().active, v.slides().len());
                let many = targets.len() > 1;
                let hidden = v.slides().get(j).is_some_and(|s| s.hidden);
                let what = if many {
                    format!("{} slides", targets.len())
                } else {
                    "slide".into()
                };
                list = list
                    .when(!many, |l| {
                        l.child(entry("New slide after".into(), SlideCmd::NewSlide))
                    })
                    .child(entry(
                        format!("Duplicate {what}"),
                        SlideCmd::DuplicateSlides,
                    ))
                    .child(entry(
                        if hidden {
                            "Show in slideshow"
                        } else {
                            "Hide in slideshow"
                        }
                        .into(),
                        SlideCmd::ToggleHidden,
                    ))
                    .when(!many && j > 0, |l| {
                        l.child(entry("Move up".into(), SlideCmd::MoveUp))
                    })
                    .when(!many && j + 1 < v.slides().len(), |l| {
                        l.child(entry("Move down".into(), SlideCmd::MoveDown))
                    })
                    .child(entry(format!("Delete {what}"), SlideCmd::DeleteSlides));
            }
        }
        deferred(
            div()
                .absolute()
                .size_full()
                .top_0()
                .left_0()
                .id("slide-menu-away")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|a, _, w, cx| {
                        if let Some(n) = a.tabs.get_mut(a.active).and_then(File::native) {
                            n.slides.context = None
                        }
                        a.redraw(w, cx)
                    }),
                )
                .child(anchored().position(at).snap_to_window().child(
                    list.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                )),
        )
        .with_priority(2)
        .into_any_element()
    }

    fn slides_inspector(
        &self,
        selected: &[Element],
        picked: &[usize],
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return div().id("inspector");
        };
        let Model::Slides(v) = &n.model else {
            return div().id("inspector");
        };
        let mut panel = col()
            .gap(px(8.))
            .p(px(8.))
            .w(px(272.))
            .h_full()
            .id("inspector")
            .overflow_y_scroll();
        panel = panel.child(
            card("Insert")
                .child(
                    row()
                        .child(sitem("Text box", "Type", SlideCmd::TextBox, cx))
                        .child(sitem(
                            "Shape",
                            "Shapes",
                            SlideCmd::Menu(SlideMenu::Shape),
                            cx,
                        )),
                )
                .child(
                    row()
                        .child(sitem("Table", "Table", SlideCmd::InsertTable, cx))
                        .child(item("Image", "Image", cx)),
                )
                .child(
                    row()
                        .child(item("Excel", "FileSpreadsheet", cx))
                        .child(sitem(
                            "Video",
                            "Video",
                            SlideCmd::Dialog(SlideField::Video),
                            cx,
                        )),
                )
                .child(
                    row()
                        .child(sitem(
                            "Equation",
                            "Sigma",
                            SlideCmd::Dialog(SlideField::Equation),
                            cx,
                        ))
                        .child(sitem(
                            "Slide",
                            "Plus",
                            SlideCmd::Menu(SlideMenu::NewSlide),
                            cx,
                        )),
                ),
        );
        if !selected.is_empty() {
            return self.object_inspector(panel, selected, cx);
        }
        let index = v.selection().active;
        let count = v.slides().len();
        let slide = &v.slides()[index];
        let many = picked.len() > 1;
        let layout = v
            .layout_infos()
            .into_iter()
            .find(|l| slide.layout.as_deref() == Some(l.path.as_str()))
            .map_or_else(|| "Layout".to_owned(), |l| l.name);
        panel = panel.child(
            card(if many {
                format!("{} slides", picked.len())
            } else {
                "Slide".into()
            })
            .child(
                row()
                    .absolute()
                    .top(px(10.))
                    .right(px(12.))
                    .text_color(rgb(MUTED))
                    .child(format!("{} of {}", index + 1, count)),
            )
            .child(sfield(
                "Layout field",
                "Layout",
                layout,
                SlideCmd::Menu(SlideMenu::Layout),
                cx,
            ))
            .child(
                row()
                    .gap(px(2.))
                    .child(stool(
                        "Duplicate slide",
                        "Copy",
                        SlideCmd::DuplicateSlides,
                        false,
                        cx,
                    ))
                    .child(
                        stool("Move up", "ArrowUpToLine", SlideCmd::MoveUp, false, cx)
                            .when(index == 0 || many, |b| b.opacity(0.35)),
                    )
                    .child(
                        stool(
                            "Move down",
                            "ArrowDownToLine",
                            SlideCmd::MoveDown,
                            false,
                            cx,
                        )
                        .when(index + 1 == count || many, |b| b.opacity(0.35)),
                    )
                    .child(stool(
                        if slide.hidden {
                            "Show in slideshow"
                        } else {
                            "Hide in slideshow"
                        },
                        if slide.hidden { "Eye" } else { "EyeOff" },
                        SlideCmd::ToggleHidden,
                        false,
                        cx,
                    ))
                    .child(stool(
                        "Delete slide",
                        "Trash2",
                        SlideCmd::DeleteSlides,
                        false,
                        cx,
                    )),
            ),
        );
        let settings = office_slides::transition(slide);
        let kind = settings
            .as_ref()
            .map(|t| t.kind.clone())
            .filter(|k| !k.is_empty());
        let mut transition = card("Transition").child(sfield(
            "Transition field",
            "Effect",
            kind.as_deref()
                .map_or_else(|| "None".to_owned(), title_case),
            SlideCmd::Menu(SlideMenu::Transition),
            cx,
        ));
        if let Some(t) = &settings {
            if directional(&t.kind) {
                transition = transition.child(row().gap(px(2.)).children(DIRECTIONS.map(
                    |(label, dir, ico)| {
                        stool(
                            label,
                            ico,
                            SlideCmd::Direction(dir),
                            t.direction.as_deref().unwrap_or("l") == dir,
                            cx,
                        )
                    },
                )));
            }
            if !matches!(t.kind.as_str(), "" | "none" | "cut") {
                transition = transition.child(sfield(
                    "Duration field",
                    "Duration",
                    format!("{} s", t.duration_ms.unwrap_or(700) as f64 / 1000.),
                    SlideCmd::Dialog(SlideField::Duration),
                    cx,
                ));
            }
        }
        let on_click = settings.as_ref().is_none_or(|t| t.on_click);
        let after = settings.as_ref().and_then(|t| t.after_ms);
        transition = transition
            .child(
                row()
                    .gap(px(4.))
                    .child(
                        sb("On click", SlideCmd::ToggleOnClick, cx)
                            .flex_1()
                            .gap(px(4.))
                            .px(px(6.))
                            .child(icon("Check").opacity(if on_click { 1. } else { 0.15 }))
                            .child("On click"),
                    )
                    .child(
                        sb(
                            "Advance after",
                            SlideCmd::Dialog(SlideField::AdvanceAfter),
                            cx,
                        )
                        .flex_1()
                        .child(after.map_or_else(
                            || "After…".to_string(),
                            |ms| format!("After {} s", ms as f64 / 1000.),
                        )),
                    ),
            )
            .child(sitem(
                "Use on every slide",
                "Copy",
                SlideCmd::TransitionEverywhere,
                cx,
            ));
        panel
            .child(transition)
            .child(
                card("Design").child(
                    row()
                        .child(sitem(
                            "Theme",
                            "Palette",
                            SlideCmd::Menu(SlideMenu::Theme),
                            cx,
                        ))
                        .child(sitem(
                            "Layout",
                            "LayoutTemplate",
                            SlideCmd::Menu(SlideMenu::Layout),
                            cx,
                        )),
                ),
            )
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
                    .child(sitem(
                        "Play from this slide",
                        "Play",
                        SlideCmd::Play { from_start: false },
                        cx,
                    ))
                    .child(sitem(
                        "Play from start",
                        "Play",
                        SlideCmd::Play { from_start: true },
                        cx,
                    )),
            )
            .child(
                card("Check").child(
                    sb("Check layout", SlideCmd::CheckLayout, cx)
                        .bg(rgb(FIELD))
                        .justify_center()
                        .child("Check layout"),
                ),
            )
    }

    fn object_inspector(
        &self,
        mut panel: Stateful<Div>,
        selected: &[Element],
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let one = (selected.len() == 1).then(|| &selected[0]);
        let text = selected.iter().find_map(|e| {
            e.text_style
                .as_ref()
                .or_else(|| e.table.as_ref()?.text_style.as_ref())
        });
        let has_text = text.is_some()
            || selected
                .iter()
                .any(|e| matches!(e.kind, "text" | "shape" | "table"));
        if let Some(math) = one.filter(|e| e.math_tag.is_some()) {
            let _ = math;
            panel = panel.child(card("Equation").child(sitem(
                "Edit equation",
                "Sigma",
                SlideCmd::Dialog(SlideField::Equation),
                cx,
            )));
        }
        if let Some(chart) = one.filter(|e| e.kind == "chart") {
            let _ = chart;
            panel = panel.child(card("Chart").child(sitem(
                "Chart title",
                "Type",
                SlideCmd::Dialog(SlideField::ChartTitle),
                cx,
            )));
        }
        if let Some(t) = one.and_then(|e| e.table.as_ref()) {
            let look = TABLE_STYLES
                .iter()
                .find(|(_, id)| t.style.as_deref() == Some(*id))
                .map_or("Custom", |(l, _)| l);
            panel = panel.child(
                card("Table")
                    .child(sfield(
                        "Table look",
                        "Look",
                        look,
                        SlideCmd::Menu(SlideMenu::TableStyle),
                        cx,
                    ))
                    .child(
                        row()
                            .gap(px(4.))
                            .child(stool(
                                "Header row",
                                "PanelTop",
                                SlideCmd::Table("header", None),
                                t.header,
                                cx,
                            ))
                            .child(stool(
                                "Banded rows",
                                "Grid2X2",
                                SlideCmd::Table("banded", None),
                                t.banded,
                                cx,
                            )),
                    )
                    .child(
                        row()
                            .gap(px(4.))
                            .child(sfield(
                                "Rows field",
                                "Rows",
                                t.rows.to_string(),
                                SlideCmd::Dialog(SlideField::Rows),
                                cx,
                            ))
                            .child(sfield(
                                "Columns field",
                                "Columns",
                                t.columns.to_string(),
                                SlideCmd::Dialog(SlideField::Columns),
                                cx,
                            )),
                    ),
            );
        }
        if has_text {
            let font = text
                .and_then(|t| t.font_family.clone())
                .unwrap_or_else(|| "Font".into());
            let size = text
                .and_then(|t| t.font_size)
                .map_or_else(|| "Size".into(), |s| format!("{} pt", n(s)));
            let on = |b: Option<bool>| b.unwrap_or(false);
            let align = text.map_or("left", |t| t.align);
            panel = panel.child(
                card("Text")
                    .child(sfield(
                        "Font field",
                        "Font",
                        font,
                        SlideCmd::Menu(SlideMenu::Font),
                        cx,
                    ))
                    .child(
                        row()
                            .gap(px(4.))
                            .child(sfield(
                                "Size field",
                                "Size",
                                size,
                                SlideCmd::Dialog(SlideField::FontSize),
                                cx,
                            ))
                            .child(sfield(
                                "Color field",
                                "Color",
                                text.and_then(|t| t.color.clone()).unwrap_or_default(),
                                SlideCmd::Dialog(SlideField::TextColor),
                                cx,
                            )),
                    )
                    .child(
                        row()
                            .gap(px(4.))
                            .justify_between()
                            .children(SWATCHES.iter().map(|&hex| {
                                swatch(
                                    format!("Text {hex}"),
                                    hex,
                                    SlideCmd::TextColor(hex.into()),
                                    cx,
                                )
                            })),
                    )
                    .child(
                        row()
                            .gap(px(2.))
                            .child(stool(
                                "Bold",
                                "Bold",
                                SlideCmd::Bold,
                                on(text.map(|t| t.bold)),
                                cx,
                            ))
                            .child(stool(
                                "Italic",
                                "Italic",
                                SlideCmd::Italic,
                                on(text.map(|t| t.italic)),
                                cx,
                            ))
                            .child(stool(
                                "Underline",
                                "Underline",
                                SlideCmd::Underline,
                                on(text.map(|t| t.underline)),
                                cx,
                            ))
                            .child(stool(
                                "Strikethrough",
                                "Strikethrough",
                                SlideCmd::Strikethrough,
                                on(text.map(|t| t.strikethrough)),
                                cx,
                            )),
                    )
                    .child(
                        row()
                            .gap(px(2.))
                            .child(stool(
                                "Align left",
                                "AlignLeft",
                                SlideCmd::TextAlign("left"),
                                align == "left",
                                cx,
                            ))
                            .child(stool(
                                "Align center",
                                "AlignCenter",
                                SlideCmd::TextAlign("center"),
                                align == "center",
                                cx,
                            ))
                            .child(stool(
                                "Align right",
                                "AlignRight",
                                SlideCmd::TextAlign("right"),
                                align == "right",
                                cx,
                            ))
                            .child(stool(
                                "Justify",
                                "AlignJustify",
                                SlideCmd::TextAlign("justify"),
                                align == "justify",
                                cx,
                            )),
                    )
                    .child(
                        row()
                            .child(sitem("Bullets", "List", SlideCmd::Bullets, cx))
                            .child(sitem("Numbering", "ListOrdered", SlideCmd::Numbering, cx)),
                    )
                    .when(one.is_some(), |c| {
                        c.child(row().child(sitem("Edit text", "Type", SlideCmd::EditText, cx)))
                    }),
            );
        }
        if selected.iter().any(|e| e.shape_style.is_some()) {
            let look = selected.iter().find_map(|e| e.shape_style.as_ref());
            let fill = look
                .and_then(|l| l.fill_color.clone())
                .filter(|_| look.is_some_and(|l| l.fill_mode == "solid"));
            panel = panel.child(
                card("Fill and line")
                    .child(
                        row()
                            .gap(px(4.))
                            .child(sfield(
                                "Fill field",
                                "Fill",
                                fill.unwrap_or_else(|| "None".into()),
                                SlideCmd::Dialog(SlideField::FillColor),
                                cx,
                            ))
                            .child(
                                sb("No fill", SlideCmd::Fill(None), cx)
                                    .px(px(8.))
                                    .child("None"),
                            ),
                    )
                    .child(
                        row()
                            .gap(px(4.))
                            .justify_between()
                            .children(SWATCHES.iter().map(|&hex| {
                                swatch(
                                    format!("Fill {hex}"),
                                    hex,
                                    SlideCmd::Fill(Some(hex.into())),
                                    cx,
                                )
                            })),
                    )
                    .child(
                        row()
                            .gap(px(4.))
                            .child(sfield(
                                "Line field",
                                "Line",
                                look.and_then(|l| l.stroke_color.clone())
                                    .unwrap_or_else(|| "None".into()),
                                SlideCmd::Dialog(SlideField::LineColor),
                                cx,
                            ))
                            .child(sfield(
                                "Width field",
                                "Width",
                                format!("{} pt", n(look.map_or(0., |l| l.stroke_width))),
                                SlideCmd::Dialog(SlideField::LineWidth),
                                cx,
                            )),
                    )
                    .child(
                        sb("No line", SlideCmd::LineColor(None), cx)
                            .px(px(8.))
                            .child("No line"),
                    ),
            );
        }
        if let Some(e) = one {
            panel = panel.child(
                card("Position and size")
                    .child(
                        row()
                            .gap(px(4.))
                            .child(sfield(
                                "X field",
                                "X",
                                n(e.x),
                                SlideCmd::Dialog(SlideField::X),
                                cx,
                            ))
                            .child(sfield(
                                "Y field",
                                "Y",
                                n(e.y),
                                SlideCmd::Dialog(SlideField::Y),
                                cx,
                            )),
                    )
                    .child(
                        row()
                            .gap(px(4.))
                            .child(sfield(
                                "W field",
                                "W",
                                n(e.width),
                                SlideCmd::Dialog(SlideField::Width),
                                cx,
                            ))
                            .child(sfield(
                                "H field",
                                "H",
                                n(e.height),
                                SlideCmd::Dialog(SlideField::Height),
                                cx,
                            )),
                    )
                    .child(
                        row()
                            .gap(px(4.))
                            .child(sfield(
                                "Angle field",
                                "∠",
                                format!("{}°", n(e.rotation)),
                                SlideCmd::Dialog(SlideField::Rotation),
                                cx,
                            ))
                            .child(
                                stool(
                                    "Flip horizontal",
                                    "ArrowRightToLine",
                                    SlideCmd::Flip { horizontal: true },
                                    e.flip_horizontal,
                                    cx,
                                )
                                .flex_none(),
                            )
                            .child(
                                stool(
                                    "Flip vertical",
                                    "ArrowDownToLine",
                                    SlideCmd::Flip { horizontal: false },
                                    e.flip_vertical,
                                    cx,
                                )
                                .flex_none(),
                            ),
                    ),
            );
        }
        let mut arrange = card("Arrange")
            .child(
                row()
                    .gap(px(2.))
                    .child(stool(
                        "Bring to front",
                        "ArrowUpToLine",
                        SlideCmd::Restack("front"),
                        false,
                        cx,
                    ))
                    .child(stool(
                        "Bring forward",
                        "ArrowUp",
                        SlideCmd::Restack("forward"),
                        false,
                        cx,
                    ))
                    .child(stool(
                        "Send backward",
                        "ArrowDown",
                        SlideCmd::Restack("backward"),
                        false,
                        cx,
                    ))
                    .child(stool(
                        "Send to back",
                        "ArrowDownToLine",
                        SlideCmd::Restack("back"),
                        false,
                        cx,
                    )),
            )
            .child(
                row()
                    .child(sitem("Group", "Merge", SlideCmd::Group, cx))
                    .child(sitem("Ungroup", "Grid2X2", SlideCmd::Ungroup, cx)),
            )
            .child(
                row()
                    .child(sitem("Duplicate", "Copy", SlideCmd::Duplicate, cx))
                    .child(sitem("Delete", "Trash2", SlideCmd::Delete, cx)),
            );
        if selected.len() > 1 {
            arrange = arrange
                .child(
                    row()
                        .gap(px(2.))
                        .child(stool(
                            "Align left edges",
                            "AlignLeft",
                            SlideCmd::Align("left"),
                            false,
                            cx,
                        ))
                        .child(stool(
                            "Align centers",
                            "AlignCenter",
                            SlideCmd::Align("center"),
                            false,
                            cx,
                        ))
                        .child(stool(
                            "Align right edges",
                            "AlignRight",
                            SlideCmd::Align("right"),
                            false,
                            cx,
                        ))
                        .child(stool(
                            "Align top edges",
                            "AlignVerticalJustifyStart",
                            SlideCmd::Align("top"),
                            false,
                            cx,
                        ))
                        .child(stool(
                            "Align middles",
                            "AlignVerticalJustifyCenter",
                            SlideCmd::Align("middle"),
                            false,
                            cx,
                        ))
                        .child(stool(
                            "Align bottom edges",
                            "AlignVerticalJustifyEnd",
                            SlideCmd::Align("bottom"),
                            false,
                            cx,
                        )),
                )
                .when(selected.len() > 2, |c| {
                    c.child(
                        row()
                            .child(sitem(
                                "Space across",
                                "AlignJustify",
                                SlideCmd::Distribute { horizontal: true },
                                cx,
                            ))
                            .child(sitem(
                                "Space down",
                                "SeparatorHorizontal",
                                SlideCmd::Distribute { horizontal: false },
                                cx,
                            )),
                    )
                });
        }
        let linked = one
            .and_then(|e| e.link.as_ref())
            .and_then(|l| l.url.clone());
        panel.child(arrange).child(
            card("Link")
                .child(sfield(
                    "Link field",
                    "Link",
                    linked.clone().unwrap_or_default(),
                    SlideCmd::Dialog(SlideField::Link),
                    cx,
                ))
                .when(linked.is_some(), |c| {
                    c.child(sitem("Open link", "Link", SlideCmd::OpenLink, cx))
                }),
        )
    }

    /// Rows of the open presentation popover menu.
    pub(super) fn slide_menu_items(
        &self,
        menu: SlideMenu,
        mut list: Stateful<Div>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return list;
        };
        let Model::Slides(v) = &n.model else {
            return list;
        };
        let entry =
            |id: String, label: String, cmd: SlideCmd| sb(id, cmd, cx).px(px(10.)).child(label);
        match menu {
            SlideMenu::NewSlide => {
                // Starters are offered until a design theme brings its own layouts.
                let themed = v
                    .layout_infos()
                    .iter()
                    .any(|l| l.path.contains("writan-design"));
                if !themed {
                    for (id, label) in TEMPLATES {
                        list = list.child(entry(
                            format!("Template {id}"),
                            label.into(),
                            SlideCmd::NewFromTemplate(id),
                        ));
                    }
                }
                for info in v.layout_infos() {
                    list = list.child(entry(
                        format!("New {}", info.path),
                        info.name.clone(),
                        SlideCmd::NewFromLayout(info.path.clone()),
                    ));
                }
            }
            SlideMenu::Shape => {
                for (label, preset) in SHAPES {
                    list = list.child(entry(label.into(), label.into(), SlideCmd::Shape(preset)));
                }
            }
            SlideMenu::Transition => {
                for (label, kind) in TRANSITIONS {
                    list = list.child(entry(
                        format!("Transition {label}"),
                        label.into(),
                        SlideCmd::Transition(kind),
                    ));
                }
            }
            SlideMenu::Theme => {
                if v.can_apply_theme() {
                    for name in office_slides::view::SlidesView::theme_names() {
                        list = list.child(entry(
                            format!("Theme {name}"),
                            (*name).into(),
                            SlideCmd::Theme((*name).into()),
                        ));
                    }
                } else {
                    list = list.child("Theme changes are unavailable while sharing.")
                }
            }
            SlideMenu::Layout => {
                for info in v.layout_infos() {
                    list = list.child(entry(
                        format!("Layout {}", info.path),
                        info.name.clone(),
                        SlideCmd::Layout(info.path.clone()),
                    ));
                }
            }
            SlideMenu::Font => {
                for font in FONTS {
                    list = list.child(entry(
                        format!("Font {font}"),
                        font.into(),
                        SlideCmd::Font(font.into()),
                    ));
                }
            }
            SlideMenu::TableStyle => {
                for (label, id) in TABLE_STYLES {
                    list = list.child(entry(
                        format!("Look {label}"),
                        label.into(),
                        SlideCmd::Table("style", Some(id.into())),
                    ));
                }
            }
            SlideMenu::Checks => {
                list = list.w(px(325.));
                if self.slide_checks.is_empty() {
                    list = list.child("No slide layout issues found.")
                }
                for (i, (slide, _, description)) in self.slide_checks.iter().enumerate() {
                    list = list.child(
                        sb(format!("Show issue {i}"), SlideCmd::ShowIssue(i), cx)
                            .min_h(px(46.))
                            .child(format!("Slide {} · {description}", slide + 1)),
                    );
                }
            }
        }
        list
    }
}
