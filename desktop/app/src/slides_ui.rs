// The presentation editor's window: slide strip, canvas, notes, inspector,
// popover menus and context menus. Buttons send typed `SlideCmd`s.
use super::*;
use crate::slides::{
    DIRECTIONS, FONTS, SHAPES, SWATCHES, SlideCmd, SlideField, SlideMenu, TABLE_STYLES, TEMPLATES,
    TRANSITIONS, directional,
};
use crate::ui::word_inspector::Parts;
use office_slides::view::Element;

/// What a context menu acts on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Popup {
    Object,
    Strip(usize),
}

fn sb(id: impl Into<SharedString>, cmd: SlideCmd, cx: &Context<Workspace>) -> Button {
    sbo(id, Some(cmd), cx)
}
/// A button, dimmed and inert without a command: what it does isn't possible now.
fn sbo(id: impl Into<SharedString>, cmd: Option<SlideCmd>, cx: &Context<Workspace>) -> Button {
    let id: SharedString = id.into();
    let b = row()
        .id(ElementId::Name(id.clone()))
        .role(Role::Button)
        .aria_label(crate::ui::a11y_name(&id))
        .h(px(28.))
        .rounded(px(7.))
        .text_color(tc().fg_muted);
    let Some(cmd) = cmd else {
        return b.opacity(0.35);
    };
    b.cursor_pointer()
        .hover(|s| s.bg(tc().hover).text_color(tc().fg))
        .on_click(cx.listener(move |a, e: &ClickEvent, w, cx| {
            // A menu hangs under what opened it.
            if matches!(cmd, SlideCmd::Menu(_) | SlideCmd::NewSlideAfter(_))
                && let Some(n) = a.tabs.get_mut(a.active).and_then(File::native)
            {
                // Kept inside the window: menus are 226 px wide.
                let at = e.position() + point(px(0.), px(14.));
                let right = w.viewport_size().width - px(242.);
                n.slides.menu_at = Some(point(at.x.min(right), at.y))
            }
            a.slide_cmd(cmd.clone(), w, cx)
        }))
}
fn sitem(label: &'static str, ico: &'static str, cmd: SlideCmd, cx: &Context<Workspace>) -> Button {
    sitem_if(label, ico, cmd, true, cx)
}
fn sitem_if(
    label: &'static str,
    ico: &'static str,
    cmd: SlideCmd,
    enabled: bool,
    cx: &Context<Workspace>,
) -> Button {
    sbo(label, enabled.then_some(cmd), cx)
        .flex_1()
        .px(px(7.))
        .gap(px(8.))
        .child(icon(ico).text_color(tc().fg_faint))
        .child(label)
}
fn stool(
    tip: &'static str,
    ico: &'static str,
    cmd: SlideCmd,
    on: bool,
    cx: &Context<Workspace>,
) -> Button {
    stool_if(tip, ico, cmd, on, true, cx)
}
fn stool_if(
    tip: &'static str,
    ico: &'static str,
    cmd: SlideCmd,
    on: bool,
    enabled: bool,
    cx: &Context<Workspace>,
) -> Button {
    sbo(tip, enabled.then_some(cmd), cx)
        .justify_center()
        .flex_1()
        .min_w(px(28.))
        .child(icon(ico))
        .aria_label(tip)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .when(on, |e| e.bg(tc().accent_soft).text_color(tc().accent_ink))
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
        .bg(tc().field)
        .text_color(tc().fg)
        .px(px(9.))
        .gap(px(6.))
        .child(div().text_color(tc().fg_faint).child(label.into()))
        .child(spacer())
        .child(value.into())
}
fn swatch(id: String, hex: &'static str, cmd: SlideCmd, cx: &Context<Workspace>) -> Button {
    sb(id, cmd, cx)
        .w(px(20.))
        .h(px(20.))
        .rounded(px(10.))
        .border_1()
        .border_color(tc().line)
        .bg(rgb(u32::from_str_radix(hex, 16).unwrap_or(0)))
}
/// Main's table stepper: the count with fewer and more buttons.
fn stepper(
    label: &'static str,
    value: usize,
    max: usize,
    rows: bool,
    cx: &Context<Workspace>,
) -> Div {
    row()
        .flex_1()
        .h(px(30.))
        .rounded(px(7.))
        .bg(tc().field)
        .px(px(6.))
        .gap(px(4.))
        .child(div().flex_1().text_color(tc().fg_faint).child(label))
        .child(
            sbo(
                format!("Fewer {}", label.to_lowercase()),
                (value > 1).then_some(SlideCmd::TableStep { rows, by: -1 }),
                cx,
            )
            .w(px(22.))
            .justify_center()
            .child(icon("Minus").size(px(13.))),
        )
        .child(value.to_string())
        .child(
            sbo(
                format!("More {}", label.to_lowercase()),
                (value < max).then_some(SlideCmd::TableStep { rows, by: 1 }),
                cx,
            )
            .w(px(22.))
            .justify_center()
            .child(icon("Plus").size(px(13.))),
        )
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
        use gpui_component::input::{InputEvent, TextareaState};
        // A plain text area, as main's notes are, with spelling.
        let state = cx.new(|cx| {
            TextareaState::new(w, cx)
                .placeholder("Click to add speaker notes")
                .default_value(value)
                .spell_checker(crate::slides_spelling::FieldSpelling::default())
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
        self.slide_spelling_tick(w, cx);
        self.recheck_slides(w, cx);
        // Focus mode hides the speaker notes, as main's does.
        let focus = self.in_focus_mode();
        let history = if right {
            self.slide_history_panel(w, cx)
        } else {
            None
        };
        let host = &mut Host(w.text_system().clone());
        let tab = &mut self.tabs[self.active];
        w.set_window_title(&format!("{} — Writan", tab.title()));
        let File::Other(n) = tab else { unreachable!() };
        let notes_open = n.notes.open(w);
        let zoom = crate::slides_canvas::relative_zoom(n);
        let context = n.slides.context;
        let picked = n.slides.picked.clone();
        let strip_drag = n.slides.strip_drag;
        let Model::Slides(v) = &mut n.model else {
            unreachable!()
        };
        let index = v.selection().active;
        let count = v.slides().len();
        // The strip keeps the active slide in view, as main's does.
        if n.slides.strip_seen != Some(index) {
            n.slides.strip_seen = Some(index);
            n.slides
                .strip_scroll
                .scroll_to_item(index, ScrollStrategy::Nearest);
        }
        // The transition preview draws frame by frame while it plays.
        if let Some((slide, at)) = n.slides.preview {
            if slide != index || at.elapsed() > std::time::Duration::from_secs(12) {
                n.slides.preview = None
            } else {
                w.request_animation_frame()
            }
        }
        let selected: Vec<Element> = if v.selection().frames.is_empty() {
            Vec::new()
        } else {
            let ids = v.selection().frames.clone();
            v.elements(host, index)
                .into_iter()
                .filter(|e| e.id.parse::<u32>().ok().is_some_and(|id| ids.contains(&id)))
                .collect()
        };
        let croppable = crate::slides_crop::croppable(v, host);
        n.slides.chart_names = match selected.as_slice() {
            [e] => e
                .chart
                .as_ref()
                .map(|c| c.series.iter().map(|s| s.name.clone()).collect())
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let panel = match history {
            Some(h) => h,
            None => self.slides_inspector(&selected, croppable, cx),
        };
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
            .when_some(n.notes.editor.as_ref().filter(|_| !focus), |e, notes| {
                e.child(
                    card("Notes").mt(px(10.)).h(px(132.)).flex_none().child(
                        div().flex_1().min_h_0().overflow_hidden().child(
                            gpui_component::input::Textarea::new(&notes.state)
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
        let Model::Slides(v) = &n.model else {
            unreachable!()
        };
        let (can_undo, can_redo) = (v.can_undo(), v.can_redo());
        let footer = row()
            .h(px(32.))
            .px(px(12.))
            .text_size(px(12.))
            .text_color(tc().fg_faint)
            .child(format!(
                "{count} slide{}",
                if count == 1 { "" } else { "s" }
            ))
            .child(spacer())
            .child(
                sbo("Previous", (index > 0).then_some(SlideCmd::Previous), cx)
                    .px(px(8.))
                    .child("‹"),
            )
            .child(format!("{} / {}", index + 1, count))
            .child(
                sbo("Next", (index + 1 < count).then_some(SlideCmd::Next), cx)
                    .px(px(8.))
                    .child("›"),
            )
            .child(spacer())
            .child(stool_if("Undo", "Undo2", SlideCmd::Undo, false, can_undo, cx).flex_none())
            .child(stool_if("Redo", "Redo2", SlideCmd::Redo, false, can_redo, cx).flex_none())
            .child(tool("Minus", "Minus", cx).when(zoom <= 0.251, |b| b.opacity(0.35)))
            .child(
                button("Fit", cx)
                    .px(px(6.))
                    .child(format!("{:.0}%", zoom * 100.)),
            )
            .child(tool("Plus", "Plus", cx).when(zoom >= 3.999, |b| b.opacity(0.35)))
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
        body.child(col().flex_1().min_w_0().h_full().child(content).child(
            footer.when(self.in_focus_mode(), |f| {
                f.opacity(0.).hover(|s| s.opacity(1.))
            }),
        ))
        .when(right, |b| b.child(panel))
        .when_some(context, |b, (at, popup)| {
            b.child(self.slide_context(at, popup, croppable, cx))
        })
        .when_some(self.slide_word_menu_view(cx), |b, m| b.child(m))
    }

    /// Once checked, the layout check runs again when the deck settles after a change.
    fn recheck_slides(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let index = self.active;
        let Some(n) = self.tabs.get_mut(index).and_then(File::native) else {
            return;
        };
        let Model::Slides(v) = &n.model else { return };
        let now = crate::slides::deck_revision(v);
        let Some((seen, _)) = n.slides.checks else {
            return;
        };
        if seen == now || n.slides.check_due == Some(now) {
            return;
        }
        n.slides.check_due = Some(now);
        cx.spawn_in(w, async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(800))
                .await;
            let _ = this.update_in(cx, |a, w, cx| {
                let installed = w.text_system().all_font_names();
                let Some(n) = a.tabs.get_mut(index).and_then(File::native) else {
                    return;
                };
                let Model::Slides(v) = &mut n.model else {
                    return;
                };
                if n.slides.check_due != Some(crate::slides::deck_revision(v))
                    || n.slides.checks.is_none()
                {
                    return;
                }
                n.slides.check_due = None;
                let mut host = Host(w.text_system().clone());
                let found = crate::slides_check::check(v, &mut host, &mut n.styles, &installed);
                n.slides.checks = Some((crate::slides::deck_revision(v), found));
                a.redraw(w, cx)
            });
        })
        .detach()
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
        let strip_scroll = match self.tabs.get(self.active) {
            Some(File::Other(n)) => n.slides.strip_scroll.clone(),
            _ => Default::default(),
        };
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
                        .bg(tc().block)
                        .overflow_hidden()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(if on { tc().accent } else { tc().line })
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
                            .bg(tc().accent)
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
                        .text_color(if on { tc().fg } else { tc().fg_faint })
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
        .track_scroll(&strip_scroll)
        .flex_1()
        .min_h_0()
        .w_full();
        // Dragging a slide near the top or bottom of the strip scrolls it, as main's does.
        let edge_scroll = strip_scroll.clone();
        col()
            .h_full()
            .w(px(244.))
            .p(px(8.))
            .on_mouse_move(cx.listener(move |a, e: &MouseMoveEvent, w, cx| {
                let dragging = matches!(a.tabs.get(a.active), Some(File::Other(n)) if n.slides.strip_drag.is_some());
                if !dragging || !e.dragging() {
                    return;
                }
                let handle = &edge_scroll.0.borrow().base_handle;
                let b = handle.bounds();
                let step = if e.position.y < b.top() + px(30.) {
                    px(12.)
                } else if e.position.y > b.bottom() - px(30.) {
                    px(-12.)
                } else {
                    return;
                };
                let max = handle.max_offset().y;
                let mut at = handle.offset();
                at.y = (at.y + step).min(px(0.)).max(-max);
                handle.set_offset(at);
                a.redraw(w, cx)
            }))
            .child(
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

    /// A press in the strip, as main's SlideStrip: Ctrl (Cmd on macOS) adds or
    /// takes a slide, Shift picks a run from the last pick, and a plain press
    /// picks one slide and may start a drag.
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
        ui.strip_keys = true;
        let active = v.selection().active;
        let toggle = if cfg!(target_os = "macos") {
            m.platform
        } else {
            m.control
        };
        if m.shift {
            let from = ui.anchor.unwrap_or(active);
            ui.picked = (from.min(j)..=from.max(j)).collect();
            v.set_active(j);
        } else if toggle {
            let picked = ui.targets(active, v.slides().len());
            if picked.contains(&j) {
                if picked.len() > 1 {
                    let rest: Vec<usize> = picked.into_iter().filter(|&i| i != j).collect();
                    ui.anchor = rest.first().copied();
                    // Put down the active slide, and the nearest picked one takes over.
                    if j == active
                        && let Some(&near) = rest.iter().min_by_key(|&&i| i.abs_diff(j))
                    {
                        v.set_active(near)
                    }
                    ui.picked = rest;
                }
            } else {
                ui.picked = picked.into_iter().chain([j]).collect();
                ui.anchor = Some(j);
                v.set_active(j);
            }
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
    /// Delete, Backspace and the arrow keys in the strip, as main's slide list.
    pub fn strip_key(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return false;
        };
        let Model::Slides(v) = &mut n.model else {
            return false;
        };
        let m = &k.modifiers;
        if !n.slides.strip_keys || m.control || m.platform || m.alt {
            return false;
        }
        let (active, len) = (v.selection().active, v.slides().len());
        match k.key.as_str() {
            "delete" | "backspace" => {
                cx.stop_propagation();
                self.slide_cmd(SlideCmd::DeleteSlides, w, cx);
                true
            }
            key @ ("up" | "down" | "left" | "right") => {
                let next = if matches!(key, "down" | "right") {
                    active + 1
                } else {
                    active.wrapping_sub(1)
                };
                if next < len {
                    let ui = &mut n.slides;
                    if m.shift {
                        let from = ui.anchor.unwrap_or(active);
                        ui.picked = (from.min(next)..=from.max(next)).collect();
                    } else {
                        ui.picked.clear();
                        ui.anchor = Some(next);
                    }
                    v.set_active(next);
                }
                cx.stop_propagation();
                self.redraw(w, cx);
                true
            }
            _ => false,
        }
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
            n.slides.anchor = Some(j);
            v.set_active(j);
        }
        n.slides.strip_keys = true;
        n.slides.context = Some((at, Popup::Strip(j)));
        self.menu.clear();
        self.redraw(w, cx)
    }

    fn slide_context(
        &self,
        at: Point<Pixels>,
        popup: Popup,
        croppable: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return div().into_any_element();
        };
        let Model::Slides(v) = &n.model else {
            return div().into_any_element();
        };
        let entry = |label: String, cmd: Option<SlideCmd>| {
            sbo(label.clone(), cmd, cx).px(px(10.)).child(label)
        };
        let line = || div().h(px(1.)).my(px(3.)).bg(tc().selected);
        let mut list = col()
            .w(px(220.))
            .rounded(px(10.))
            .bg(tc().raised)
            .shadow_lg()
            .p(px(6.))
            .gap(px(2.))
            .text_size(px(13.));
        match popup {
            Popup::Object => {
                let frames = v.selection().frames.len();
                if frames == 0 {
                    list = list
                        .child(entry("Paste".into(), Some(SlideCmd::Paste)))
                        .child(entry("Select all".into(), Some(SlideCmd::SelectAll)))
                        .child(entry(
                            "New slide".into(),
                            Some(SlideCmd::NewSlideAfter(v.selection().active)),
                        ));
                } else {
                    let group = frames == 1
                        && v.frame(v.selection().frames[0]).is_some_and(|f| {
                            matches!(f.content, office_core::model::FrameContent::Group { .. })
                        });
                    let layer = |label: &str, how: &'static str| {
                        entry(
                            label.into(),
                            v.can_restack(how).then_some(SlideCmd::Restack(how)),
                        )
                    };
                    list = list
                        .child(entry("Cut".into(), Some(SlideCmd::Cut)))
                        .child(entry("Copy".into(), Some(SlideCmd::Copy)))
                        .child(entry("Paste".into(), Some(SlideCmd::Paste)))
                        .when(crate::slides::selected_math(v).is_some(), |l| {
                            l.child(entry(
                                "Edit equation".into(),
                                Some(SlideCmd::Dialog(SlideField::Equation)),
                            ))
                        })
                        .child(entry("Duplicate".into(), Some(SlideCmd::Duplicate)))
                        .when(croppable, |l| {
                            l.child(entry("Crop".into(), Some(SlideCmd::Crop)))
                        })
                        .when(frames > 1 || group, |l| l.child(line()))
                        .when(frames > 1, |l| {
                            l.child(entry("Group".into(), Some(SlideCmd::Group)))
                        })
                        .when(group, |l| {
                            l.child(entry("Ungroup".into(), Some(SlideCmd::Ungroup)))
                        })
                        .child(line())
                        .child(layer("Bring to front", "front"))
                        .child(layer("Bring forward", "forward"))
                        .child(layer("Send backward", "backward"))
                        .child(layer("Send to back", "back"))
                        .child(line())
                        .child(entry("Delete".into(), Some(SlideCmd::Delete)));
                }
            }
            Popup::Strip(j) => {
                let targets = n.slides.targets(v.selection().active, v.slides().len());
                let many = targets.len() > 1;
                let hidden = if many {
                    targets.iter().all(|&i| v.slides()[i].hidden)
                } else {
                    v.slides().get(j).is_some_and(|s| s.hidden)
                };
                let what = if many {
                    format!("{} slides", targets.len())
                } else {
                    "slide".into()
                };
                list = list
                    .when(!many, |l| {
                        l.child(entry(
                            "New slide after".into(),
                            Some(SlideCmd::NewSlideAfter(j)),
                        ))
                    })
                    .child(entry(
                        format!("Duplicate {what}"),
                        Some(SlideCmd::DuplicateSlides),
                    ))
                    .child(entry(
                        if hidden {
                            "Show in slideshow"
                        } else {
                            "Hide in slideshow"
                        }
                        .into(),
                        Some(SlideCmd::ToggleHidden),
                    ))
                    .when(!many && j > 0, |l| {
                        l.child(entry("Move up".into(), Some(SlideCmd::MoveUp)))
                    })
                    .when(!many && j + 1 < v.slides().len(), |l| {
                        l.child(entry("Move down".into(), Some(SlideCmd::MoveDown)))
                    })
                    .when(!many, |l| {
                        l.child(line())
                            .child(entry("History".into(), Some(SlideCmd::History(j))))
                    })
                    .child(line())
                    .child(entry(
                        format!("Delete {what}"),
                        Some(SlideCmd::DeleteSlides),
                    ));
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
        croppable: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return div().id("inspector");
        };
        let Model::Slides(v) = &n.model else {
            return div().id("inspector");
        };
        let panel = col()
            .gap(px(8.))
            .p(px(8.))
            .w(px(272.))
            .h_full()
            .id("inspector")
            .overflow_y_scroll();
        let mut insert = card("Insert")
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
                    .child(
                        sitem("Table", "Table", SlideCmd::TablePicker, cx)
                            .when(n.slides.table_pick.is_some(), |b| {
                                b.bg(tc().accent_soft).text_color(tc().accent_ink)
                            }),
                    )
                    .child(sitem("Image", "Image", SlideCmd::InsertImages, cx)),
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
            );
        if let Some(pick) = n.slides.table_pick {
            insert = insert.child(self.table_picker(pick, cx));
        }
        let mut parts: Parts = vec![("insert", insert.into_any_element())];
        if !selected.is_empty() {
            return self.object_inspector(panel, parts, selected, croppable, cx);
        }
        let index = v.selection().active;
        let count = v.slides().len();
        let slide = &v.slides()[index];
        let targets = n.slides.targets(index, count);
        let many = targets.len() > 1;
        let layouts = v.layout_infos();
        let layout = layouts
            .iter()
            .find(|l| slide.layout.as_deref() == Some(l.path.as_str()))
            .map_or_else(|| "Layout".to_owned(), |l| l.name.clone());
        let mut slide_card = card(if many {
            format!("{} slides", targets.len())
        } else {
            "Slide".into()
        });
        if many {
            let hidden = targets.iter().all(|&i| v.slides()[i].hidden);
            slide_card = slide_card.child(
                row()
                    .gap(px(2.))
                    .child(stool(
                        "Duplicate",
                        "Copy",
                        SlideCmd::DuplicateSlides,
                        false,
                        cx,
                    ))
                    .child(stool(
                        if hidden {
                            "Show in slideshow"
                        } else {
                            "Hide in slideshow"
                        },
                        if hidden { "Eye" } else { "EyeOff" },
                        SlideCmd::ToggleHidden,
                        false,
                        cx,
                    ))
                    .child(stool("Delete", "Trash2", SlideCmd::DeleteSlides, false, cx)),
            );
        } else {
            slide_card = slide_card
                .child(
                    row()
                        .absolute()
                        .top(px(10.))
                        .right(px(12.))
                        .text_color(tc().fg_faint)
                        .child(format!("{} of {}", index + 1, count)),
                )
                .when(layouts.len() > 1, |c| {
                    c.child(sfield(
                        "Layout field",
                        "Layout",
                        layout,
                        SlideCmd::Menu(SlideMenu::Layout),
                        cx,
                    ))
                })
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
                        .child(stool_if(
                            "Move up",
                            "ArrowUpToLine",
                            SlideCmd::MoveUp,
                            false,
                            index > 0,
                            cx,
                        ))
                        .child(stool_if(
                            "Move down",
                            "ArrowDownToLine",
                            SlideCmd::MoveDown,
                            false,
                            index + 1 < count,
                            cx,
                        ))
                        .child(stool(
                            if slide.hidden {
                                "Show slide in slideshow"
                            } else {
                                "Hide slide in slideshow"
                            },
                            "EyeOff",
                            SlideCmd::ToggleHidden,
                            slide.hidden,
                            cx,
                        ))
                        .child(stool(
                            "History",
                            "History",
                            SlideCmd::History(index),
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
                );
        }
        parts.push(("slide", slide_card.into_any_element()));
        let settings = office_slides::transition(slide);
        let kind_of = |i: usize| {
            office_slides::transition(&v.slides()[i])
                .map(|t| t.kind)
                .filter(|k| !k.is_empty() && k != "none")
        };
        let kind = settings
            .as_ref()
            .map(|t| t.kind.clone())
            .filter(|k| !k.is_empty());
        let mixed = targets.iter().any(|&i| kind_of(i) != kind_of(index));
        let mut transition = card("Transition").child(sfield(
            "Transition field",
            "Effect",
            if mixed {
                "Mixed".to_owned()
            } else {
                kind.as_deref()
                    .map_or_else(|| "None".to_owned(), title_case)
            },
            SlideCmd::Menu(SlideMenu::Transition),
            cx,
        ));
        if let Some(t) = &settings
            && !mixed
        {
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
                transition = transition
                    .child(sfield(
                        "Duration field",
                        "Duration",
                        format!("{} s", t.duration_ms.unwrap_or(700) as f64 / 1000.),
                        SlideCmd::Dialog(SlideField::Duration),
                        cx,
                    ))
                    .child(self.transition_preview(index, n.slides.preview, cx));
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
            .child(sitem_if(
                "Use on every slide",
                "Copy",
                SlideCmd::TransitionEverywhere,
                count > 1,
                cx,
            ));
        parts.push(("transition", transition.into_any_element()));
        parts.push((
            "design",
            card("Design")
                .child(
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
                )
                .into_any_element(),
        ));
        parts.push((
            "linked-excel",
            button("Linked Excel", cx)
                .bg(tc().block)
                .h(px(38.))
                .px(px(12.))
                .gap(px(6.))
                .text_color(tc().fg_faint)
                .child("Linked Excel")
                .child(icon("ChevronRight").size(px(13.)))
                .into_any_element(),
        ));
        parts.push((
            "present",
            card("Present")
                .child(sitem_if(
                    "Play from this slide",
                    "Play",
                    SlideCmd::Play { from_start: false },
                    count > 0,
                    cx,
                ))
                .child(sitem_if(
                    "Play from start",
                    "Play",
                    SlideCmd::Play { from_start: true },
                    count > 0,
                    cx,
                ))
                .into_any_element(),
        ));
        parts.push(("check", self.slide_check_card(cx).into_any_element()));
        self.lay_out_slides(panel, parts)
    }

    /// Main's table size picker: up to 12 rows and 10 columns.
    fn table_picker(&self, (rows, cols): (usize, usize), cx: &Context<Self>) -> Div {
        let mut grid = col().gap(px(2.)).items_center();
        for r in 1..=12 {
            let mut line = row().gap(px(2.));
            for c in 1..=10 {
                let on = r <= rows && c <= cols;
                line = line.child(
                    div()
                        .id(("table-cell", r * 16 + c))
                        .size(px(14.))
                        .rounded(px(2.))
                        .border_1()
                        .border_color(if on { tc().accent } else { tc().line })
                        .when(on, |d| d.bg(tc().accent_soft))
                        .cursor_pointer()
                        .on_hover(cx.listener(move |a, hovered: &bool, _, cx| {
                            if *hovered
                                && let Some(n) = a.tabs.get_mut(a.active).and_then(File::native)
                                && n.slides.table_pick.is_some()
                            {
                                n.slides.table_pick = Some((r, c));
                                cx.notify()
                            }
                        }))
                        .on_click(cx.listener(move |a, _, w, cx| {
                            a.slide_cmd(SlideCmd::InsertTableOf { rows: r, cols: c }, w, cx)
                        })),
                );
            }
            grid = grid.child(line);
        }
        col().gap(px(6.)).items_center().child(grid).child(
            div()
                .text_size(px(12.))
                .text_color(tc().fg_faint)
                .child(format!("{rows} × {cols}")),
        )
    }

    /// The transition played from the slide before into this one, as main's
    /// SlideSwap: it plays when the transition changes, and on a click.
    fn transition_preview(
        &self,
        index: usize,
        playing: Option<(usize, std::time::Instant)>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return div().id("transition-preview");
        };
        let Model::Slides(v) = &n.model else {
            return div().id("transition-preview");
        };
        let (sw, sh) = v.size();
        let width = 244.;
        let height = (width * sh / sw) as f32;
        let t = v.slides().get(index).and_then(office_slides::transition);
        let elapsed = playing.filter(|p| p.0 == index).map(|p| p.1.elapsed());
        let stage = match (t, elapsed) {
            (Some(t), Some(elapsed)) => crate::presentation::transition_stage(
                cx,
                &t,
                elapsed,
                index.checked_sub(1),
                index,
                (sw, sh),
                px(width as f32),
                px(height),
            ),
            _ => None,
        };
        let stage = stage.unwrap_or_else(|| {
            crate::presentation::still_slide(cx, index, px(width as f32), px(height))
        });
        div()
            .id("transition-preview")
            .w(px(width as f32))
            .h(px(height))
            .rounded(px(6.))
            .overflow_hidden()
            .border_1()
            .border_color(tc().line)
            .cursor_pointer()
            .bg(black())
            .child(stage)
            .tooltip(|w, cx| {
                gpui_component::tooltip::Tooltip::new("Play the transition").build(w, cx)
            })
            .on_click(cx.listener(|a, _, w, cx| a.slide_cmd(SlideCmd::PreviewTransition, w, cx)))
    }

    /// Main's Check block: the layout check's problems; clicking one selects
    /// it, and its button fixes it.
    fn slide_check_card(&self, cx: &Context<Self>) -> Div {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return div();
        };
        let mut c = card("Check");
        match &n.slides.checks {
            None => {
                c = c.child(
                    sb("Check layout", SlideCmd::CheckLayout, cx)
                        .bg(tc().field)
                        .justify_center()
                        .child("Check layout"),
                )
            }
            Some((_, list)) if list.is_empty() => {
                c = c.child(
                    div()
                        .px(px(6.))
                        .text_size(px(13.))
                        .text_color(tc().fg_faint)
                        .child("No problems found"),
                )
            }
            Some((_, list)) => {
                c = c.child(
                    row()
                        .absolute()
                        .top(px(10.))
                        .right(px(12.))
                        .text_color(tc().fg_faint)
                        .child(list.len().to_string()),
                );
                for (i, p) in list.iter().enumerate() {
                    c = c.child(
                        col()
                            .gap(px(4.))
                            .px(px(6.))
                            .py(px(4.))
                            .child(
                                sb(format!("Show issue {i}"), SlideCmd::ShowIssue(i), cx)
                                    .h_auto()
                                    .items_start()
                                    .flex_col()
                                    .text_size(px(13.))
                                    .text_color(tc().fg)
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(tc().fg_faint)
                                            .child(p.place.clone()),
                                    )
                                    .child(div().whitespace_normal().child(p.text.clone())),
                            )
                            .when_some(p.fix_label.clone(), |d, label| {
                                d.child(
                                    sb(format!("Fix issue {i}"), SlideCmd::CheckFix(i), cx)
                                        .bg(tc().field)
                                        .px(px(8.))
                                        .justify_center()
                                        .child(label),
                                )
                            }),
                    );
                }
            }
        }
        c
    }

    fn object_inspector(
        &self,
        panel: Stateful<Div>,
        mut parts: Parts,
        selected: &[Element],
        croppable: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let Some(File::Other(tab)) = self.tabs.get(self.active) else {
            return self.lay_out_slides(panel, parts);
        };
        let Model::Slides(v) = &tab.model else {
            return self.lay_out_slides(panel, parts);
        };
        let one = (selected.len() == 1).then(|| &selected[0]);
        // Text in every picked object, groups' too; a value shows only where
        // they all agree, as main's GroupTextSection.
        fn looks<'a>(els: &'a [Element], out: &mut Vec<&'a office_slides::view::TextLook>) {
            for e in els {
                if let Some(t) = e
                    .text_style
                    .as_ref()
                    .or_else(|| e.table.as_ref()?.text_style.as_ref())
                {
                    out.push(t)
                }
                looks(&e.children, out)
            }
        }
        let mut all = Vec::new();
        looks(selected, &mut all);
        let mixed_font = all.windows(2).any(|p| p[0].font_family != p[1].font_family);
        let merged = all.first().map(|first| {
            let mut t = (*first).clone();
            let same =
                |f: &dyn Fn(&office_slides::view::TextLook) -> bool| all.iter().all(|x| f(x));
            if mixed_font {
                t.font_family = None
            }
            if !same(&|x| x.font_size == first.font_size) {
                t.font_size = None
            }
            if !same(&|x| x.color == first.color) {
                t.color = None
            }
            if !same(&|x| x.align == first.align) {
                t.align = ""
            }
            t.bold = same(&|x| x.bold);
            t.italic = same(&|x| x.italic);
            t.underline = same(&|x| x.underline);
            t.strikethrough = same(&|x| x.strikethrough);
            t
        });
        let text = merged.as_ref();
        // An equation has no text or fill to style, as on main.
        let math = one.is_some_and(|e| e.math_tag.is_some());
        let has_text = !math
            && (text.is_some()
                || selected
                    .iter()
                    .any(|e| matches!(e.kind, "text" | "shape" | "table")));
        if let Some(math) = one.filter(|e| e.math_tag.is_some()) {
            let _ = math;
            parts.push((
                "equation",
                card("Equation")
                    .child(sitem(
                        "Edit equation",
                        "Sigma",
                        SlideCmd::Dialog(SlideField::Equation),
                        cx,
                    ))
                    .into_any_element(),
            ));
        }
        if let Some(chart) = one.and_then(|e| Some((e.id.parse::<u32>().ok()?, e.chart.as_ref()?)))
        {
            parts.push((
                "chart",
                self.chart_card(chart.0, chart.1, cx).into_any_element(),
            ));
        }
        if let Some(t) = one.and_then(|e| e.table.as_ref()) {
            // The deck's own accent comes first, on main's first look.
            let look = TABLE_STYLES
                .iter()
                .find(|(_, id)| t.style.as_deref() == Some(*id))
                .map_or(
                    "Custom",
                    |(l, id)| {
                        if *id == TABLE_STYLES[0].1 { "Theme" } else { l }
                    },
                );
            parts.push((
                "table",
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
                            .child(stepper("Rows", t.rows, 50, true, cx))
                            .child(stepper("Columns", t.columns, 20, false, cx)),
                    )
                    .into_any_element(),
            ));
        }
        if has_text {
            let font = text.and_then(|t| t.font_family.clone()).unwrap_or_else(|| {
                if mixed_font {
                    "Mixed fonts"
                } else {
                    "Theme font"
                }
                .into()
            });
            let size = text
                .and_then(|t| t.font_size)
                .map_or_else(|| "Size".into(), |s| format!("{} pt", n(s)));
            let on = |b: Option<bool>| b.unwrap_or(false);
            let align = text.map_or("left", |t| t.align);
            parts.push((
                "text",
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
                    })
                    .into_any_element(),
            ));
        }
        if !math && selected.iter().any(|e| e.shape_style.is_some()) {
            let look = selected.iter().find_map(|e| e.shape_style.as_ref());
            let fill = look
                .and_then(|l| l.fill_color.clone())
                .filter(|_| look.is_some_and(|l| l.fill_mode == "solid"));
            parts.push((
                "fill",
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
                    )
                    .into_any_element(),
            ));
        }
        if let Some(e) = one {
            parts.push((
                "object",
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
                    )
                    .into_any_element(),
            ));
        }
        if let Some(e) = one.filter(|e| e.kind == "image") {
            // As main, a linked or equation picture doesn't open in the Images editor.
            let editable = e.media.is_some() && e.link_tag.is_none() && e.math_tag.is_none();
            parts.push((
                "object",
                card("Picture")
                    .child(
                        row()
                            .child(
                                sitem_if("Crop", "Crop", SlideCmd::Crop, croppable, cx).tooltip(
                                    move |w, cx| {
                                        gpui_component::tooltip::Tooltip::new(if croppable {
                                            "Crop"
                                        } else {
                                            "A turned or flipped picture can\u{2019}t be cropped here"
                                        })
                                        .build(w, cx)
                                    },
                                ),
                            )
                            .when(editable, |r| {
                                r.child(
                                    sitem_if("Edit", "Pencil", SlideCmd::EditPicture, true, cx)
                                        .tooltip(|w, cx| {
                                            gpui_component::tooltip::Tooltip::new(
                                                "Edit in the Images editor",
                                            )
                                            .build(w, cx)
                                        }),
                                )
                            }),
                    )
                    .into_any_element(),
            ));
        }
        let layer = |tip: &'static str, ico: &'static str, how: &'static str| {
            stool_if(
                tip,
                ico,
                SlideCmd::Restack(how),
                false,
                v.can_restack(how),
                cx,
            )
        };
        let group = one.is_some_and(|e| e.kind == "group");
        let mut arrange = card("Arrange")
            .child(
                row()
                    .gap(px(2.))
                    .child(layer("Bring to front", "ArrowUpToLine", "front"))
                    .child(layer("Bring forward", "ArrowUp", "forward"))
                    .child(layer("Send backward", "ArrowDown", "backward"))
                    .child(layer("Send to back", "ArrowDownToLine", "back")),
            )
            .child(
                row()
                    .child(sitem_if(
                        "Group",
                        "Merge",
                        SlideCmd::Group,
                        selected.len() > 1,
                        cx,
                    ))
                    .child(sitem_if("Ungroup", "Grid2X2", SlideCmd::Ungroup, group, cx)),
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
        let video = linked
            .as_deref()
            .and_then(crate::slides::video_link)
            .is_some_and(|l| l.provider != "other");
        parts.push(("object", arrange.into_any_element()));
        if one.is_some() {
            parts.push((
                "link",
                card("Link")
                    .when(video, |c| {
                        c.child(sitem("Play video", "Play", SlideCmd::PlayVideo, cx))
                    })
                    .child(sfield(
                        "Link field",
                        "Link",
                        linked.clone().unwrap_or_default(),
                        SlideCmd::Dialog(SlideField::Link),
                        cx,
                    ))
                    .when(linked.is_some(), |c| {
                        c.child(
                            row()
                                .child(sitem("Open link", "Link", SlideCmd::OpenLink, cx))
                                .child(sitem("Remove link", "X", SlideCmd::RemoveLink, cx)),
                        )
                    })
                    .into_any_element(),
            ));
        }
        self.lay_out_slides(panel, parts)
    }

    /// The slide inspector's blocks in Settings › Sidebars' order.
    fn lay_out_slides(&self, panel: Stateful<Div>, parts: Parts) -> Stateful<Div> {
        crate::ui::word_inspector::lay_out(
            panel,
            parts,
            &self.prefs.blocks("pptx"),
            &crate::ui::word_inspector::SLIDE_BLOCKS,
        )
    }

    /// Main's chart section: title, series, its name and color, and its points
    /// in pages of 50, each edited in place.
    fn chart_card(
        &self,
        id: u32,
        chart: &office_slides::view::ChartInfo,
        cx: &Context<Self>,
    ) -> Div {
        use crate::slides::ChartCell;
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return div();
        };
        let (seen, series, page) = n.slides.chart;
        let (series, page) = if seen == id { (series, page) } else { (0, 0) };
        let editing = n.slides.editing.as_ref();
        let cell = |cell: ChartCell, text: String, placeholder: &'static str, numeric: bool| {
            let base = row()
                .flex_1()
                .min_w_0()
                .h(px(28.))
                .rounded(px(6.))
                .bg(tc().field)
                .px(px(6.))
                .text_size(px(12.));
            match editing.filter(|e| e.0 == cell) {
                Some((_, input, _)) => base
                    .child(
                        Input::new(input)
                            .appearance(false)
                            .bordered(false)
                            .text_size(px(12.)),
                    )
                    .into_any_element(),
                None => {
                    base.id(SharedString::from(format!("chart {cell:?}")))
                        .cursor_pointer()
                        .hover(|s| s.bg(tc().hover))
                        .when(numeric, |d| d.justify_end())
                        .child(if text.is_empty() {
                            div().text_color(tc().fg_faint).child(placeholder)
                        } else {
                            div().truncate().child(text)
                        })
                        .on_click(cx.listener(move |a, _, w, cx| {
                            a.slide_cmd(SlideCmd::EditChart(cell), w, cx)
                        }))
                        .into_any_element()
                }
            }
        };
        let mut c = card("Chart").child(cell(
            ChartCell::Title,
            chart.title.clone(),
            "Chart title",
            false,
        ));
        let Some(s) = chart
            .series
            .get(series.min(chart.series.len().saturating_sub(1)))
        else {
            return c;
        };
        if chart.series.len() > 1 {
            c = c.child(sfield(
                "Series field",
                "Series",
                if s.name.is_empty() {
                    format!("Series {}", series + 1)
                } else {
                    s.name.clone()
                },
                SlideCmd::Menu(SlideMenu::ChartSeries),
                cx,
            ));
        }
        let swatch_color =
            u32::from_str_radix(s.color.trim_start_matches('#'), 16).unwrap_or(0x888888);
        c = c.child(
            row()
                .gap(px(4.))
                .child(cell(ChartCell::Name, s.name.clone(), "Series name", false))
                .child(
                    row()
                        .gap(px(4.))
                        .w(px(96.))
                        .child(div().size(px(14.)).rounded(px(7.)).bg(rgb(swatch_color)))
                        .child(cell(
                            ChartCell::Color,
                            s.color.trim_start_matches('#').to_owned(),
                            "Color",
                            false,
                        )),
                ),
        );
        const SIZE: usize = 50;
        let pages = s.values.len().div_ceil(SIZE).max(1);
        let page = page.min(pages - 1);
        let start = page * SIZE;
        if pages > 1 {
            c = c.child(
                row()
                    .gap(px(4.))
                    .child(
                        sbo(
                            "Earlier points",
                            (page > 0).then(|| SlideCmd::ChartPage(page - 1)),
                            cx,
                        )
                        .px(px(8.))
                        .child("‹"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.))
                            .text_color(tc().fg_faint)
                            .child(format!(
                                "{} to {}",
                                start + 1,
                                s.values.len().min(start + SIZE)
                            )),
                    )
                    .child(
                        sbo(
                            "Later points",
                            (page + 1 < pages).then(|| SlideCmd::ChartPage(page + 1)),
                            cx,
                        )
                        .px(px(8.))
                        .child("›"),
                    ),
            );
        }
        let labels = !s.categories.is_empty();
        let bubbles = !s.sizes.is_empty();
        let colors = !s.colors.is_empty();
        c = c.child(
            row()
                .gap(px(4.))
                .text_size(px(11.))
                .text_color(tc().fg_faint)
                .child(div().flex_1().child(if labels {
                    if s.numeric { "X" } else { "Category" }
                } else {
                    "Point"
                }))
                .child(div().flex_1().child(if s.numeric { "Y" } else { "Value" }))
                .when(bubbles, |r| r.child(div().flex_1().child("Size")))
                .when(colors, |r| r.child(div().w(px(70.)).child("Color"))),
        );
        for i in start..s.values.len().min(start + SIZE) {
            let value = s.values[i].map_or_else(String::new, |v| v.to_string());
            c = c.child(
                row()
                    .gap(px(4.))
                    .child(if i < s.categories.len() {
                        cell(
                            ChartCell::Category(i),
                            s.categories[i].clone(),
                            "",
                            s.numeric,
                        )
                    } else {
                        div()
                            .flex_1()
                            .text_size(px(12.))
                            .text_color(tc().fg_faint)
                            .child((i + 1).to_string())
                            .into_any_element()
                    })
                    .child(cell(ChartCell::Value(i), value, "", true))
                    .when(bubbles, |r| {
                        r.child(cell(
                            ChartCell::Size(i),
                            s.sizes.get(i).cloned().unwrap_or_default(),
                            "",
                            true,
                        ))
                    })
                    .when(colors, |r| {
                        let hex = s.colors.get(i).cloned().unwrap_or_default();
                        r.child(
                            row()
                                .w(px(70.))
                                .gap(px(3.))
                                .child(
                                    div().size(px(12.)).rounded(px(6.)).bg(rgb(
                                        u32::from_str_radix(hex.trim_start_matches('#'), 16)
                                            .unwrap_or(0x888888),
                                    )),
                                )
                                .child(cell(
                                    ChartCell::PointColor(i),
                                    hex.trim_start_matches('#').to_owned(),
                                    "",
                                    false,
                                )),
                        )
                    }),
            );
        }
        c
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
        // The menu hangs under what opened it.
        if let Some(at) = n.slides.menu_at {
            let x = (at.x - px(8.)).max(px(8.));
            list = list.left(x).top(at.y);
        }
        match menu {
            SlideMenu::NewSlide => {
                // As main: starters until a design theme brings its own
                // layouts, then the deck's layouts when it has several.
                let layouts = v.layout_infos();
                let design = |p: &str| p.starts_with("ppt/writan-design/");
                let default = |p: &str| p.starts_with("ppt/writan-design/default/");
                let themed = layouts.len() > 1
                    && layouts.iter().any(|l| design(&l.path) && !default(&l.path));
                if !themed {
                    for (id, label) in TEMPLATES {
                        list = list.child(entry(
                            format!("Template {id}"),
                            label.into(),
                            SlideCmd::NewFromTemplate(id),
                        ));
                    }
                }
                if layouts.len() > 1 {
                    for (i, info) in layouts.iter().filter(|l| !default(&l.path)).enumerate() {
                        if i == 0 && !themed {
                            list = list.child(div().h(px(1.)).my(px(3.)).bg(tc().selected));
                        }
                        list = list.child(entry(
                            format!("New {}", info.path),
                            info.name.clone(),
                            SlideCmd::NewFromLayout(info.path.clone()),
                        ));
                    }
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
                // The theme's fonts first, as main lists them.
                let theme = v
                    .doc
                    .theme
                    .clone()
                    .unwrap_or_else(office_core::drawing::Theme::office);
                let mut fonts: Vec<String> = Vec::new();
                for font in [
                    theme.fonts.minor.latin.as_str(),
                    theme.fonts.major.latin.as_str(),
                ]
                .into_iter()
                .chain(FONTS)
                {
                    if !font.is_empty() && !fonts.iter().any(|f| f == font) {
                        fonts.push(font.to_owned())
                    }
                }
                for font in fonts {
                    list = list.child(entry(
                        format!("Font {font}"),
                        font.clone(),
                        SlideCmd::Font(font),
                    ));
                }
            }
            SlideMenu::ChartSeries => {
                for (i, name) in n.slides.chart_names.iter().cloned().enumerate() {
                    list = list.child(entry(
                        format!("Series {i}"),
                        if name.is_empty() {
                            format!("Series {}", i + 1)
                        } else {
                            name
                        },
                        SlideCmd::ChartSeries(i),
                    ));
                }
            }
            SlideMenu::TableStyle => {
                // The deck's own accent first, on the first look's style.
                list = list.child(entry(
                    "Look Theme".into(),
                    "Theme".into(),
                    SlideCmd::Table("style", Some(TABLE_STYLES[0].1.into())),
                ));
                for (label, id) in TABLE_STYLES {
                    list = list.child(entry(
                        format!("Look {label}"),
                        label.into(),
                        SlideCmd::Table("style", Some(id.into())),
                    ));
                }
            }
            SlideMenu::Checks => {}
        }
        list
    }
}
