// The spreadsheet editor's window: sheets list, formula bar, grid, inspector and
// menus, following src/editors/xlsx and src/engine/sheets on main.
use super::*;
use crate::sheet::{
    self, CHART_KINDS, Drag, Entry, Field, FieldState, HEAD_H, HEAD_W, Handle, Paint, Pick,
    SheetCmd, Zoom,
};
use crate::sheet_formula as formula;
use gpui_component::Sizable as _;
use gpui_component::input::{InputEvent, Textarea};
use office_core::model::{CellRef, ChartGrouping, ChartKind};
use office_sheets::view::ChartPatch;

fn cmd_button(id: impl Into<SharedString>, cmd: SheetCmd, cx: &Context<Workspace>) -> Button {
    let id: SharedString = id.into();
    row()
        .id(ElementId::Name(id.clone()))
        .role(Role::Button)
        .aria_label(crate::ui::a11y_name(&id))
        .h(px(28.))
        .rounded(px(7.))
        .cursor_pointer()
        .text_color(tc().fg_muted)
        .hover(|s| s.bg(tc().hover).text_color(tc().fg))
        .on_click(cx.listener(move |a, _, w, cx| a.sheet_cmd(cmd.clone(), w, cx)))
}
/// A button that opens a menu where it was clicked.
fn menu_button(
    id: impl Into<SharedString>,
    open: impl Fn(gpui::Point<Pixels>) -> SheetCmd + 'static,
    cx: &Context<Workspace>,
) -> Button {
    let id: SharedString = id.into();
    row()
        .id(ElementId::Name(id.clone()))
        .role(Role::Button)
        .aria_label(crate::ui::a11y_name(&id))
        .h(px(28.))
        .rounded(px(7.))
        .cursor_pointer()
        .text_color(tc().fg_muted)
        .hover(|s| s.bg(tc().hover).text_color(tc().fg))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |a, e: &MouseDownEvent, w, cx| {
                cx.stop_propagation();
                a.sheet_cmd(open(e.position + point(px(0.), px(14.))), w, cx)
            }),
        )
}
fn icon_tool(
    id: &'static str,
    ico: &'static str,
    label: &'static str,
    on: bool,
    cmd: SheetCmd,
    cx: &Context<Workspace>,
) -> Button {
    cmd_button(id, cmd, cx)
        .justify_center()
        .flex_1()
        .child(icon(ico).text_color(if on { tc().accent_ink } else { tc().fg_muted }))
        .aria_label(label)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .when(on, |e| e.bg(tc().accent_soft))
        .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
}
fn act(
    id: &'static str,
    ico: &'static str,
    label: impl Into<SharedString>,
    cmd: SheetCmd,
    cx: &Context<Workspace>,
) -> Button {
    cmd_button(id, cmd, cx)
        .flex_1()
        .px(px(7.))
        .gap(px(8.))
        .child(icon(ico).text_color(tc().fg_faint))
        .child(label.into())
}
fn select_box(
    id: &'static str,
    label: impl Into<SharedString>,
    pick: Pick,
    cx: &Context<Workspace>,
) -> Button {
    menu_button(id, move |at| SheetCmd::Pick(pick, at), cx)
        .h(px(30.))
        .bg(tc().field)
        .text_color(tc().fg)
        .px(px(11.))
        .justify_between()
        .child(div().truncate().child(label.into()))
        .child(icon("ChevronDown").size(px(14.)).text_color(tc().fg_faint))
}
fn swatch(hex: Option<&str>) -> Div {
    div()
        .size(px(14.))
        .rounded(px(3.))
        .border_1()
        .border_color(tc().line)
        .when_some(hex.and_then(hex_color), |d, c| d.bg(c))
}
fn hex_color(hex: &str) -> Option<Rgba> {
    let hex = hex.trim_start_matches('#');
    (hex.len() == 6)
        .then(|| u32::from_str_radix(hex, 16).ok())
        .flatten()
        .map(rgb)
}
fn color_tool(
    id: &'static str,
    ico: &'static str,
    label: &'static str,
    value: Option<&str>,
    paint: Paint,
    cx: &Context<Workspace>,
) -> Button {
    let bar = value.and_then(hex_color);
    menu_button(id, move |at| SheetCmd::Pick(Pick::Color(paint), at), cx)
        .flex_1()
        .flex_col()
        .justify_center()
        .gap(px(1.))
        .child(icon(ico))
        .child(
            div()
                .w(px(14.))
                .h(px(3.))
                .rounded(px(1.))
                .when_some(bar, |d, c| d.bg(c)),
        )
        .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
}
fn segmented(
    items: Vec<(SharedString, bool, SheetCmd)>,
    id: &'static str,
    cx: &Context<Workspace>,
) -> Div {
    row()
        .bg(tc().field)
        .rounded(px(7.))
        .p(px(2.))
        .gap(px(2.))
        .children(items.into_iter().enumerate().map(|(i, (label, on, cmd))| {
            cmd_button(format!("{id}-{i}"), cmd, cx)
                .flex_1()
                .h(px(26.))
                .justify_center()
                .text_size(px(12.))
                .child(label)
                .when(on, |e| e.bg(tc().block).text_color(tc().fg).shadow_sm())
        }))
}
fn note(text: impl Into<SharedString>) -> Div {
    div()
        .px(px(6.))
        .text_size(px(12.))
        .text_color(tc().fg_faint)
        .child(text.into())
}
fn collapsible(
    title: &'static str,
    open: bool,
    block: &'static str,
    cx: &Context<Workspace>,
) -> Div {
    let head = cmd_button(format!("block-{block}"), SheetCmd::ToggleBlock(block), cx)
        .h(px(30.))
        .px(px(6.))
        .justify_between()
        .text_size(px(12.))
        .text_color(tc().fg_faint)
        .child(title)
        .child(icon(if open { "ChevronDown" } else { "ChevronRight" }).size(px(13.)));
    col()
        .bg(tc().block)
        .rounded(px(11.))
        .px(px(6.))
        .pb(px(if open { 8. } else { 2. }))
        .pt(px(4.))
        .gap(px(6.))
        .child(head)
}

impl Workspace {
    /// An inspector text box: the same one while its key holds, a new one when it changes.
    pub(crate) fn sheet_input(
        &mut self,
        id: Field,
        key: String,
        value: impl Into<SharedString>,
        placeholder: &'static str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let Some(s) = self.sheet_ref() else {
            return cx.new(|cx| InputState::new(w, cx));
        };
        if let Some(f) = s.fields.iter().find(|f| f.id == id && f.key == key) {
            return f.input.clone();
        }
        let value: SharedString = value.into();
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(placeholder)
                .default_value(value)
        });
        let sub = cx.subscribe_in(&input, w, move |a, input, e: &InputEvent, w, cx| {
            let draft = matches!(
                id,
                Field::RuleValue1
                    | Field::RuleValue2
                    | Field::RuleText
                    | Field::RuleRank
                    | Field::RuleRange
                    | Field::Value1
                    | Field::Value2
                    | Field::Prompt
                    | Field::Error
            );
            let value = input.read(cx).value().to_string();
            match e {
                // Drafts follow every key; the rest commit on Enter or when focus leaves.
                InputEvent::Change if draft => a.sheet_field(id, value, w, cx),
                InputEvent::PressEnter { .. } if draft => {
                    a.sheet_field(id, value, w, cx);
                    let save = if matches!(
                        id,
                        Field::Value1 | Field::Value2 | Field::Prompt | Field::Error
                    ) {
                        SheetCmd::ApplyValidation
                    } else {
                        SheetCmd::SaveRule
                    };
                    a.sheet_cmd(save, w, cx)
                }
                InputEvent::PressEnter { .. } => {
                    a.sheet_field(id, value, w, cx);
                    a.focus.focus(w, cx)
                }
                InputEvent::Blur if !draft && id != Field::Hex => a.sheet_field(id, value, w, cx),
                _ => {}
            }
        });
        if let Some(s) = self.sheet_tab().and_then(sheet::parts).map(|p| p.0) {
            s.fields.retain(|f| f.id != id);
            s.fields.push(FieldState {
                id,
                key,
                input: input.clone(),
                _sub: sub,
            });
        }
        input
    }

    fn sheet_text(
        &mut self,
        id: Field,
        key: String,
        value: impl Into<SharedString>,
        placeholder: &'static str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let input = self.sheet_input(id, key, value, placeholder, w, cx);
        div()
            .h(px(30.))
            .rounded(px(7.))
            .bg(tc().field)
            .px(px(4.))
            .flex()
            .items_center()
            .child(
                Input::new(&input)
                    .appearance(false)
                    .bordered(false)
                    .text_size(px(13.)),
            )
    }
    #[allow(clippy::too_many_arguments)]
    fn sheet_labeled(
        &mut self,
        label: &'static str,
        id: Field,
        key: String,
        value: impl Into<SharedString>,
        placeholder: &'static str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        col()
            .gap(px(3.))
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .pl(px(4.))
                    .text_size(px(11.))
                    .text_color(tc().fg_faint)
                    .child(label),
            )
            .child(self.sheet_text(id, key, value, placeholder, w, cx))
    }

    pub(super) fn sheet_body(
        &mut self,
        [left, right]: [bool; 2],
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        self.refresh_native_find(cx);
        // A workbook that opens with a circular reference says so once it is on screen.
        if self.sheet_ref().is_some_and(|s| s.circular.is_none()) {
            cx.defer_in(w, |a, w, cx| a.sheet_after_change(w, cx));
        }
        // Where this copy is, for the others while shared, as main's presence() puts it:
        // the sheet by name and the selection's ends.
        if let Some(File::Other(n)) = self.tabs.get(self.active)
            && n.sharing.is_some()
            && let Model::Sheet(s) = &n.model
        {
            let st = s.selection();
            let at = serde_json::json!({
                "sheet": s.sheets()[st.sheet].name,
                "a": [st.anchor.0, st.anchor.1],
                "f": [st.focus.0, st.focus.1],
            });
            let _ = self.tabs[self.active].send_place(at.to_string());
        }
        // Overlays read the grid without changing the view.
        if let Some((s, ..)) = self.sheet_tab().and_then(sheet::parts) {
            let i = s.selection().sheet;
            s.grid(i);
        }
        let tab = &self.tabs[self.active];
        crate::set_title(w, format!("{} \u{2014} Writan", tab.title()));
        let mut body = row().size_full();
        if left {
            body = body.child(self.sheet_sidebar(w, cx));
        }
        let center = col()
            .flex_1()
            .min_w_0()
            .h_full()
            // Focus mode hides the formula bar, as main's does.
            .when(!self.in_focus_mode(), |c| {
                c.child(self.sheet_formula_bar(cx))
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .relative()
                    // The cells are a page: white, or the dark page in dark mode.
                    .bg(if crate::paint::dark::pages_dark() {
                        crate::paint::dark::rgba(crate::paint::dark::page(), 1.).into()
                    } else {
                        white()
                    })
                    .child(self.sheet_canvas(cx))
                    .children(self.sheet_overlays(cx))
                    .when_some(self.find.as_ref(), |d, bar| d.child(self.find_bar(bar, cx))),
            )
            .child(self.sheet_footer(cx).when(self.in_focus_mode(), |f| {
                f.opacity(0.).hover(|s| s.opacity(1.))
            }));
        body = body.child(center);
        if right {
            body = body.child(match self.range_history_panel(cx) {
                Some(history) => history,
                None => self.sheet_inspector(w, cx),
            });
        }
        // The text box binds Enter, Escape, arrows and Tab to its own actions,
        // which run before key listeners. Take them on the way down while a cell
        // is being typed into, and pass the rest on.
        fn key(name: &str, modifiers: Modifiers) -> Keystroke {
            Keystroke {
                modifiers,
                key: name.into(),
                key_char: None,
            }
        }
        fn take(a: &mut Workspace, k: Keystroke, w: &mut Window, cx: &mut Context<Workspace>) {
            if a.busy || !a.sheet_editing(w, cx) || !a.sheet_editor_key(&k, w, cx) {
                cx.propagate()
            }
        }
        use gpui_component::input::{Enter, Escape, IndentInline, MoveDown, MoveUp, OutdentInline};
        let none = Modifiers::default();
        let shift = Modifiers {
            shift: true,
            ..Default::default()
        };
        body.capture_action(cx.listener(|a, e: &Enter, w, cx| {
            let modifiers = Modifiers {
                shift: e.shift,
                control: e.secondary && !cfg!(target_os = "macos"),
                platform: e.secondary && cfg!(target_os = "macos"),
                ..Default::default()
            };
            take(a, key("enter", modifiers), w, cx)
        }))
        .capture_action(
            cx.listener(move |a, _: &Escape, w, cx| take(a, key("escape", none), w, cx)),
        )
        .capture_action(cx.listener(move |a, _: &MoveUp, w, cx| take(a, key("up", none), w, cx)))
        .capture_action(
            cx.listener(move |a, _: &MoveDown, w, cx| take(a, key("down", none), w, cx)),
        )
        .capture_action(
            cx.listener(move |a, _: &IndentInline, w, cx| take(a, key("tab", none), w, cx)),
        )
        .capture_action(
            cx.listener(move |a, _: &OutdentInline, w, cx| take(a, key("tab", shift), w, cx)),
        )
        .when_some(self.sheet_menu(cx), |b, m| b.child(m))
    }

    fn sheet_sidebar(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let _ = w;
        let s = self.sheet_ref().unwrap();
        let active = s.selection().sheet;
        let csv = s.csv();
        let renaming = s.rename.as_ref().map(|(i, input, _)| (*i, input.clone()));
        let mut list = card("Sheets");
        if !csv {
            list = list.child(
                cmd_button("add-sheet", SheetCmd::AddSheet, cx)
                    .justify_center()
                    .w(px(28.))
                    .child(icon("Plus"))
                    .absolute()
                    .top(px(6.))
                    .right(px(6.))
                    .tooltip(|w, cx| {
                        gpui_component::tooltip::Tooltip::new("Add sheet").build(w, cx)
                    }),
            );
        }
        // The colors of the people on each sheet, as main's PeerDots.
        let places = self.tabs[self.active].places();
        for (j, sh) in s.sheets().iter().enumerate() {
            if sh.hidden {
                continue;
            }
            let mut dots = row().gap(px(2.)).flex_none();
            for place in places
                .iter()
                .filter(|p| p.at["sheet"].as_str() == Some(sh.name.as_str()))
                .take(4)
            {
                dots = dots.child(div().size(px(7.)).rounded_full().bg(rgb(place.color)));
            }
            if let Some((_, input)) = renaming.as_ref().filter(|(i, _)| *i == j) {
                list = list.child(
                    div()
                        .h(px(28.))
                        .rounded(px(7.))
                        .bg(tc().field)
                        .px(px(4.))
                        .child(Input::new(input).appearance(false).bordered(false)),
                );
                continue;
            }
            list = list.child(
                row()
                    .id(ElementId::Name(format!("sheet-{j}").into()))
                    .h(px(28.))
                    .rounded(px(7.))
                    .px(px(10.))
                    .cursor_pointer()
                    .text_color(if j == active { tc().fg } else { tc().fg_muted })
                    .when(j == active, |e| e.bg(tc().field_hover))
                    .hover(|s| s.bg(tc().hover).text_color(tc().fg))
                    .gap(px(6.))
                    .child(div().flex_1().truncate().child(sh.name.clone()))
                    .child(dots)
                    .on_click(cx.listener(move |a, e: &ClickEvent, w, cx| {
                        if e.click_count() >= 2 {
                            a.sheet_cmd(SheetCmd::StartRename(j), w, cx)
                        } else {
                            a.sheet_cmd(SheetCmd::OpenSheet(j), w, cx)
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |a, e: &MouseDownEvent, w, cx| {
                            cx.stop_propagation();
                            a.sheet_cmd(SheetCmd::SheetMenu(j, e.position), w, cx)
                        }),
                    ),
            );
        }
        let count = s.sheets().len();
        col()
            .id("sheets")
            .w(px(244.))
            .p(px(8.))
            .h_full()
            .overflow_y_scroll()
            .child(list)
            .child(spacer())
            .child(
                div()
                    .px(px(8.))
                    .pt(px(8.))
                    .text_size(px(12.))
                    .text_color(tc().fg_faint)
                    .child(if count == 1 {
                        "1 sheet".to_owned()
                    } else {
                        format!("{count} sheets")
                    }),
            )
    }

    fn sheet_formula_bar(&self, cx: &Context<Self>) -> Div {
        let s = self.sheet_ref().unwrap();
        let info = s.info();
        let editing = s.edit.as_ref();
        let field = match editing {
            Some(e) if e.in_bar => div()
                .flex_1()
                .min_w_0()
                .min_h(px(30.))
                .bg(tc().block)
                .rounded(px(7.))
                .border_1()
                .border_color(tc().accent)
                .px(px(4.))
                .child(
                    Textarea::new(&e.input)
                        .appearance(false)
                        .bordered(false)
                        .px(px(6.))
                        .py(px(5.))
                        .text_size(px(13.)),
                ),
            _ => {
                let text = editing
                    .map(|e| e.input.read(cx).value().to_string())
                    .unwrap_or(info.input.clone());
                div().flex_1().min_w_0().child(
                    cmd_button("formula", SheetCmd::EditBar, cx)
                        .h(px(30.))
                        .bg(tc().block)
                        .px(px(10.))
                        .text_color(tc().fg)
                        .cursor_text()
                        .child(div().truncate().child(text.replace('\n', " "))),
                )
            }
        };
        row()
            .min_h(px(46.))
            .gap(px(10.))
            .px(px(2.))
            .child(
                row()
                    .h(px(30.))
                    .bg(tc().block)
                    .rounded(px(7.))
                    .w(px(72.))
                    .px(px(10.))
                    .child(info.address.clone()),
            )
            .child(div().italic().text_color(tc().fg_faint).child("fx"))
            .child(field)
    }

    fn sheet_footer(&self, cx: &Context<Self>) -> Div {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return row();
        };
        let Model::Sheet(s) = &n.model else {
            return row();
        };
        let st = s.selection();
        let sep = || div().w(px(1.)).h(px(14.)).mx(px(6.)).bg(tc().selected);
        let circular = s
            .circular()
            .iter()
            .find(|c| c.0 == st.sheet)
            .or(s.circular().first())
            .map(|&(sheet, at)| sheet::circular_name(s, sheet, at));
        row()
            .h(px(32.))
            .px(px(12.))
            .text_size(px(12.))
            .text_color(tc().fg_faint)
            .child(spacer())
            .child(
                cmd_button("undo", SheetCmd::Undo, cx)
                    .justify_center()
                    .w(px(24.))
                    .child(icon("Undo2"))
                    .when(!s.can_undo(), |e| e.opacity(0.3)),
            )
            .child(
                cmd_button("redo", SheetCmd::Redo, cx)
                    .justify_center()
                    .w(px(24.))
                    .child(icon("Redo2"))
                    .when(!s.can_redo(), |e| e.opacity(0.3)),
            )
            .child(sep())
            .child(
                div()
                    .px(px(6.))
                    .text_color(tc().fg_muted)
                    .child(s.sheets()[st.sheet].name.clone()),
            )
            .child(sep())
            .when_some(circular, |e, name| {
                e.child(
                    cmd_button("circular", SheetCmd::GoToCircular, cx)
                        .px(px(8.))
                        .text_color(tc().danger)
                        .child(format!("Circular reference: {name}"))
                        .tooltip(|w, cx| {
                            gpui_component::tooltip::Tooltip::new(
                                "A formula refers to its own cell. Click to go to it.",
                            )
                            .build(w, cx)
                        }),
                )
                .child(sep())
            })
            .child(
                cmd_button("zoom-out", SheetCmd::Zoom(Zoom::Out), cx)
                    .justify_center()
                    .w(px(28.))
                    .child(icon("Minus"))
                    .when(n.zoom <= sheet::ZOOM_STEPS[0] + 0.001, |e| e.opacity(0.3)),
            )
            .child(
                cmd_button("zoom-reset", SheetCmd::Zoom(Zoom::Reset), cx)
                    .justify_center()
                    .w(px(44.))
                    .child(format!("{:.0}%", n.zoom * 100.))
                    .tooltip(|w, cx| {
                        gpui_component::tooltip::Tooltip::new("Actual size").build(w, cx)
                    }),
            )
            .child(
                cmd_button("zoom-in", SheetCmd::Zoom(Zoom::In), cx)
                    .justify_center()
                    .w(px(28.))
                    .child(icon("Plus"))
                    .when(n.zoom >= sheet::ZOOM_STEPS[9] - 0.001, |e| e.opacity(0.3)),
            )
    }

    /// Things drawn over the grid: the cell editor, a list's arrow, an input
    /// message, and the formula suggestions.
    fn sheet_overlays(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return vec![];
        };
        let Model::Sheet(s) = &n.model else {
            return vec![];
        };
        let z = n.zoom;
        let st = s.selection();
        let Some(g) = s.cached_grid(st.sheet) else {
            return vec![];
        };
        let pane = sheet::Pane::new(g, z, n.offset);
        let rect = |r: u32, c: u32| {
            (
                pane.sx(g.x(c)),
                pane.sy(g.y(r)),
                g.width(c) * z,
                g.height(r) * z,
            )
        };
        let mut out = vec![];
        let info = s.info();
        let (fr, fc) = st.focus;
        let (cx0, cy0, cw, ch) = rect(fr, fc);
        let visible = cx0 >= HEAD_W - cw && cy0 >= HEAD_H - ch;
        if let Some(e) = &s.edit
            && !e.in_bar
            && e.sheet == st.sheet
        {
            let (x, y, w, h) = rect(e.at.row, e.at.col);
            let size = (info.size.max(1.) * 96. / 72. * z).max(11.);
            // Wide enough for what is typed without wrapping, as main's box grows
            // to fit its text. Measured in the font the box types in.
            let face = crate::paint::face(
                info.font.as_deref().unwrap_or("Calibri"),
                info.bold,
                info.italic,
            );
            let sys = cx.text_system();
            let id = sys.resolve_font(&face);
            let longest = e
                .input
                .read(cx)
                .value()
                .lines()
                .map(|l| {
                    l.chars()
                        .map(|c| {
                            sys.advance(id, px(size as f32), c)
                                .map_or(size * 0.6, |a| f32::from(a.width) as f64)
                        })
                        .sum::<f64>()
                })
                .fold(0., f64::max);
            // The text box pads its text on both sides inside the border.
            let w = w.max(longest + 36.).min(640.);
            out.push(
                div()
                    .absolute()
                    .left(px(x as f32))
                    .top(px(y as f32))
                    .min_w(px(w as f32))
                    .min_h(px(h as f32))
                    .max_w(px(640.))
                    .font_family(face.family)
                    .font_weight(face.weight)
                    .when(info.italic, |d| d.italic())
                    .bg(tc().raised)
                    .border_2()
                    .border_color(tc().accent)
                    .shadow_md()
                    .child(
                        Textarea::new(&e.input)
                            .appearance(false)
                            .bordered(false)
                            .with_size(gpui_component::Size::XSmall)
                            .px(px(2.))
                            .py(px(0.))
                            .line_height(px((size * 1.15) as f32))
                            .text_size(px(size as f32))
                            .min_w(px((w - 4.).max(20.) as f32)),
                    )
                    .into_any_element(),
            );
        }
        // What an input method is composing on the grid, on the cell it will start.
        if s.edit.is_none()
            && visible
            && let Some(marked) = s.ime.as_ref().and_then(|i| i.read(cx).marked.clone())
        {
            out.push(
                div()
                    .absolute()
                    .left(px(cx0 as f32))
                    .top(px(cy0 as f32))
                    .min_w(px(cw as f32))
                    .h(px(ch as f32))
                    .px(px(3.))
                    .bg(tc().block)
                    .border_2()
                    .border_color(tc().accent)
                    .text_size(px((info.size.max(1.) * 96. / 72. * z) as f32))
                    .underline()
                    .child(marked)
                    .into_any_element(),
            );
        }
        if s.edit.is_none()
            && s.chart.is_none()
            && visible
            && let Some(v) = &info.validation
        {
            {
                if let Some(list) = v.list.clone() {
                    out.push(
                        row()
                            .id("validation-list")
                            .absolute()
                            .left(px((cx0 + cw + 1.) as f32))
                            .top(px(cy0 as f32))
                            .w(px(18.))
                            .h(px(ch.max(16.) as f32))
                            .justify_center()
                            .bg(tc().field)
                            .border_1()
                            .border_color(tc().line)
                            .cursor_pointer()
                            .child("\u{25be}")
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |a, e: &MouseDownEvent, w, cx| {
                                    cx.stop_propagation();
                                    if let Some(s) =
                                        a.sheet_tab().and_then(sheet::parts).map(|p| p.0)
                                    {
                                        s.menu = Some(sheet::Menu {
                                            hex: None,
                                            at: e.position + point(px(0.), px(10.)),
                                            items: list
                                                .iter()
                                                .map(|v| {
                                                    Entry::item(
                                                        v.clone(),
                                                        SheetCmd::Choose(v.clone()),
                                                    )
                                                })
                                                .collect(),
                                        });
                                    }
                                    a.redraw(w, cx)
                                }),
                            )
                            .into_any_element(),
                    )
                }
                if let Some(prompt) = &v.prompt {
                    out.push(
                        col()
                            .absolute()
                            .left(px(cx0 as f32))
                            .top(px((cy0 + ch + 4.) as f32))
                            .max_w(px(260.))
                            .p(px(8.))
                            .rounded(px(7.))
                            .bg(rgb(0xfffbe6))
                            .border_1()
                            .border_color(tc().line)
                            .shadow_sm()
                            .text_size(px(12.))
                            .when_some(v.prompt_title.clone(), |d, t| {
                                d.child(div().font_weight(FontWeight::SEMIBOLD).child(t))
                            })
                            .child(prompt.clone())
                            .into_any_element(),
                    )
                }
            }
        }
        // Everyone else's selection on this sheet, in their color with their name.
        let here = &s.sheets()[st.sheet].name;
        for place in self.tabs[self.active].places() {
            let at = &place.at;
            let end = |k: &str| {
                let v = &at[k];
                Some((v[0].as_u64()? as u32, v[1].as_u64()? as u32))
            };
            let (Some(a), Some(f)) = (end("a"), end("f")) else {
                continue;
            };
            if at["sheet"].as_str() != Some(here.as_str()) {
                continue;
            }
            let (r0, c0) = (a.0.min(f.0).min(g.rows), a.1.min(f.1).min(g.cols));
            let (r1, c1) = (a.0.max(f.0).min(g.rows), a.1.max(f.1).min(g.cols));
            let (x, y) = (pane.sx(g.x(c0)), pane.sy(g.y(r0)));
            let (w, h) = (pane.sx(g.x(c1 + 1)) - x, pane.sy(g.y(r1 + 1)) - y);
            let color = rgb(place.color);
            out.push(
                div()
                    .absolute()
                    .left(px(x as f32))
                    .top(px(y as f32))
                    .w(px(w.max(0.) as f32))
                    .h(px(h.max(0.) as f32))
                    .border_2()
                    .border_color(color)
                    .into_any_element(),
            );
            out.push(
                div()
                    .absolute()
                    .left(px(x as f32))
                    .top(px((y - 16.).max(HEAD_H) as f32))
                    .h(px(16.))
                    .px(px(4.))
                    .rounded_t(px(3.))
                    .bg(color)
                    .text_color(tc().accent_fg)
                    .text_size(px(11.))
                    .child(place.name.to_string())
                    .into_any_element(),
            );
        }
        if let Some(help) = self.sheet_help(s, rect, cx) {
            out.push(help);
        }
        out
    }

    /// Under the box a formula is typed into: functions whose names start with
    /// what is typed, or inside a call, what the function takes.
    fn sheet_help(
        &self,
        s: &sheet::Sheet,
        rect: impl Fn(u32, u32) -> (f64, f64, f64, f64),
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let e = s.edit.as_ref()?;
        let state = e.input.read(cx);
        let text = state.value().to_string();
        let caret = state.cursor();
        let list = formula::suggestions(&text, caret, e.dismissed);
        let call = if list.is_empty() {
            formula::call_at(&text, caret)
                .and_then(|(name, arg)| Some((formula::function(&name)?, arg)))
        } else {
            None
        };
        if list.is_empty() && call.is_none() {
            return None;
        }
        // Below the cell, or above it when the grid has no room below.
        let room = f32::from(self.bounds.size.height) as f64;
        let (x, y, above) = if e.in_bar {
            (130., 4., None)
        } else {
            if e.sheet != s.selection().sheet {
                return None;
            }
            let (x, y, _, h) = rect(e.at.row, e.at.col);
            if room - (y + h) < 260. && y > room - (y + h) {
                (x, 0., Some(room - y + 4.))
            } else {
                (x, y + h + 4., None)
            }
        };
        let sig = |f: &formula::Function, arg: Option<usize>| {
            let (a, b, c) = formula::signature(f, arg);
            row()
                .flex_wrap()
                .font_family("Menlo")
                .text_size(px(12.))
                .child(a)
                .child(div().font_weight(FontWeight::BOLD).child(b))
                .child(c)
        };
        let mut boxed = col()
            .absolute()
            .left(px(x as f32))
            .map(|d| match above {
                Some(b) => d.bottom(px(b as f32)),
                None => d.top(px(y as f32)),
            })
            .w(px(320.))
            .bg(tc().raised)
            .rounded(px(9.))
            .border_1()
            .border_color(tc().line)
            .shadow_lg()
            .text_size(px(13.))
            .overflow_hidden();
        if !list.is_empty() {
            let pick = e.pick.min(list.len() - 1);
            let first = pick.saturating_sub(7).min(list.len().saturating_sub(8));
            let mut items = col().py(px(4.));
            for (i, f) in list.iter().enumerate().skip(first).take(8) {
                items = items.child(
                    row()
                        .id(ElementId::Name(format!("fn-{}", f.name).into()))
                        .h(px(26.))
                        .px(px(10.))
                        .cursor_pointer()
                        .justify_between()
                        .when(i == pick, |d| d.bg(tc().accent_soft))
                        .child(div().font_family("Menlo").text_size(px(12.)).child(f.name))
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(tc().fg_faint)
                                .child(f.group),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |a, _, w, cx| {
                                cx.stop_propagation();
                                a.sheet_cmd(SheetCmd::Accept(i), w, cx)
                            }),
                        ),
                );
            }
            let f = list[pick];
            boxed = boxed.child(items).child(
                col()
                    .p(px(10.))
                    .gap(px(4.))
                    .border_t_1()
                    .border_color(tc().line)
                    .child(sig(f, None))
                    .child(f.about)
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(tc().fg_faint)
                            .child("Tab to insert"),
                    ),
            );
        } else if let Some((f, arg)) = call {
            boxed = boxed.child(
                col()
                    .p(px(10.))
                    .gap(px(4.))
                    .child(sig(f, Some(arg)))
                    .child(f.about),
            );
        }
        Some(boxed.into_any_element())
    }

    fn sheet_menu(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let s = self.sheet_ref()?;
        let m = s.menu.as_ref()?;
        let mut list = col()
            .id("sheet-menu")
            .min_w(px(180.))
            .max_h(px(420.))
            .overflow_y_scroll()
            .p(px(4.))
            .bg(tc().raised)
            .rounded(px(9.))
            .border_1()
            .border_color(tc().line)
            .shadow_lg()
            .text_size(px(13.));
        // A color menu shows its colors as a grid of swatches.
        if m.hex.is_some() {
            let mut grid = div().flex().flex_wrap().gap(px(4.)).p(px(4.)).w(px(176.));
            for (i, entry) in m.items.iter().enumerate() {
                if let Entry::Item {
                    label,
                    cmd: cmd @ SheetCmd::Color(_, hex),
                    ..
                } = entry
                    && !hex.is_empty()
                {
                    let (cmd, label, hex) = (cmd.clone(), label.clone(), hex.clone());
                    grid = grid.child(
                        div()
                            .id(ElementId::Name(format!("swatch-{i}").into()))
                            .size(px(18.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(tc().line)
                            .cursor_pointer()
                            .when_some(hex_color(&hex), |d, c| d.bg(c))
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(label.clone()).build(w, cx)
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |a, _, w, cx| {
                                    cx.stop_propagation();
                                    a.sheet_cmd(cmd.clone(), w, cx)
                                }),
                            ),
                    );
                }
            }
            list = list.child(grid);
        }
        for (i, entry) in m.items.iter().enumerate() {
            if m.hex.is_some()
                && matches!(entry, Entry::Item { cmd: SheetCmd::Color(_, hex), .. } if !hex.is_empty())
            {
                continue;
            }
            list = match entry {
                Entry::Sep => list.child(div().h(px(1.)).my(px(4.)).bg(tc().selected)),
                Entry::Item {
                    label,
                    cmd,
                    danger,
                    disabled,
                    on,
                } => {
                    let color = match cmd {
                        SheetCmd::Color(_, hex) if !hex.is_empty() => Some(hex.clone()),
                        _ => None,
                    };
                    let cmd = cmd.clone();
                    list.child(
                        row()
                            .id(ElementId::Name(format!("menu-{i}").into()))
                            .h(px(28.))
                            .px(px(10.))
                            .gap(px(8.))
                            .rounded(px(6.))
                            .text_color(if *danger { tc().danger } else { tc().fg })
                            .when(*disabled, |e| e.opacity(0.4))
                            .when(!*disabled, |e| {
                                e.cursor_pointer()
                                    .hover(|s| s.bg(tc().hover))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |a, _, w, cx| {
                                            cx.stop_propagation();
                                            a.sheet_cmd(cmd.clone(), w, cx)
                                        }),
                                    )
                            })
                            .when_some(color, |e, hex| e.child(swatch(Some(&hex))))
                            .child(div().flex_1().child(label.clone()))
                            .when(*on, |e| {
                                e.child(icon("Check").size(px(13.)).text_color(tc().accent_ink))
                            }),
                    )
                }
            };
        }
        if m.hex.is_some()
            && let Some(f) = s.fields.iter().find(|f| f.id == Field::Hex)
        {
            list = list
                .child(div().h(px(1.)).my(px(4.)).bg(tc().selected))
                .child(
                    row()
                        .gap(px(6.))
                        .px(px(6.))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(tc().fg_faint)
                                .child("Other #"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .h(px(28.))
                                .rounded(px(6.))
                                .bg(tc().field)
                                .px(px(4.))
                                .child(Input::new(&f.input).appearance(false).bordered(false)),
                        ),
                );
        }
        Some(
            deferred(
                div()
                    .absolute()
                    .size_full()
                    .top_0()
                    .left_0()
                    .id("sheet-menu-away")
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|a, _, w, cx| a.sheet_cmd(SheetCmd::CloseMenu, w, cx)),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|a, _, w, cx| a.sheet_cmd(SheetCmd::CloseMenu, w, cx)),
                    )
                    .child(anchored().position(m.at).snap_to_window().child(
                        // Clicks inside the menu, such as in its hex box, keep it open.
                        list.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                    )),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    fn sheet_canvas(&self, cx: &Context<Self>) -> Div {
        let view = cx.entity();
        let zones_view = view.clone();
        div()
            .size_full()
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|a, e: &MouseDownEvent, w, cx| {
                    if a.busy {
                        return;
                    }
                    if !a.sheet_can_point(cx) {
                        a.focus.focus(w, cx);
                    }
                    a.dragging = true;
                    a.sheet_pointer(e.position, Some(e), w, cx)
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|a, e: &MouseDownEvent, w, cx| {
                    if !a.busy {
                        a.sheet_context(e.position, w, cx)
                    }
                }),
            )
            .on_mouse_move(cx.listener(|a, e: &MouseMoveEvent, w, cx| {
                if a.dragging && e.dragging() {
                    a.sheet_pointer(e.position, None, w, cx)
                }
            }))
            .on_scroll(cx.listener(|a, e: &ScrollEvent, w, cx| a.sheet_scroll(e, w, cx)))
            // A trackpad pinch zooms, as Ctrl with the wheel does.
            .on_pinch(cx.listener(|a, e: &PinchEvent, w, cx| a.sheet_pinch(e.delta as f64, w, cx)))
            .child(
                canvas(
                    // Where the pointer shows a resize, fill or move cursor.
                    move |b, w, cx| {
                        let zones = zones_view.update(cx, |a, _| {
                            a.tabs
                                .get_mut(a.active)
                                .and_then(File::native)
                                .map(|n| cursor_zones(n, b))
                                .unwrap_or_default()
                        });
                        zones
                            .into_iter()
                            .map(|(at, style)| (w.insert_hitbox(at, HitboxBehavior::Normal), style))
                            .collect::<Vec<_>>()
                    },
                    move |b, zones, w, cx| {
                        for (hitbox, style) in &zones {
                            w.set_cursor_style(*style, hitbox)
                        }
                        view.update(cx, |a, cx| {
                            a.bounds = b;
                            // The grid's own text input, for keys typed on it.
                            let weak = cx.entity().downgrade();
                            if let Some((s, ..)) = a.sheet_tab().and_then(sheet::parts) {
                                let ime = s
                                    .ime
                                    .get_or_insert_with(|| {
                                        cx.new(|_| crate::sheet_ime::SheetIme {
                                            workspace: weak,
                                            marked: None,
                                        })
                                    })
                                    .clone();
                                w.handle_input(&a.focus, ElementInputHandler::new(b, ime), cx);
                            }
                            if let Some(n) = a.tabs.get_mut(a.active).and_then(File::native) {
                                paint_sheet(n, b, w, cx)
                            }
                        })
                    },
                )
                .size_full(),
            )
    }

    fn sheet_inspector(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let panel = col()
            .gap(px(8.))
            .p(px(8.))
            .w(px(272.))
            .h_full()
            .id("inspector")
            .overflow_y_scroll();
        let s = self.sheet_ref().unwrap();
        let sheet = s.selection().sheet;
        if let Some(index) = s.chart.filter(|&c| c < s.sheets()[sheet].charts.len()) {
            return self.sheet_chart_panel(panel, index, w, cx);
        }
        let st = s.selection();
        let r = st.range();
        let info = s.info();
        let csv = s.csv();
        let title = if r.start == r.end {
            info.address.clone()
        } else {
            sheet::a1_range(r)
        };
        let format_label = sheet::NUMBER_FORMATS
            .iter()
            .find(|f| f.0 == info.number_format)
            .map(|f| f.1.to_owned())
            .unwrap_or_else(|| {
                if info.number_format.is_empty() {
                    "Custom".into()
                } else {
                    info.number_format.clone()
                }
            });
        let key = format!("{sheet}:{}:{}", info.address, info.size);
        let size = self
            .sheet_text(Field::FontSize, key, format!("{}", info.size), "11", w, cx)
            .w(px(58.));
        let s = self.sheet_ref().unwrap();
        let cells = card("Cells")
            .child(
                row()
                    .absolute()
                    .top(px(10.))
                    .right(px(12.))
                    .text_size(px(12.))
                    .text_color(tc().fg_faint)
                    .child(title),
            )
            .child(select_box(
                "number-format",
                format_label,
                Pick::NumberFormat,
                cx,
            ))
            .child(
                row()
                    .gap(px(6.))
                    .child(
                        select_box(
                            "font",
                            info.font.clone().unwrap_or_else(|| "Calibri".into()),
                            Pick::Font,
                            cx,
                        )
                        .flex_1(),
                    )
                    .child(size),
            )
            .child(
                row()
                    .gap(px(2.))
                    .child(icon_tool(
                        "bold",
                        "Bold",
                        "Bold",
                        info.bold,
                        SheetCmd::Bold,
                        cx,
                    ))
                    .child(icon_tool(
                        "italic",
                        "Italic",
                        "Italic",
                        info.italic,
                        SheetCmd::Italic,
                        cx,
                    ))
                    .child(icon_tool(
                        "underline",
                        "Underline",
                        "Underline",
                        info.underline,
                        SheetCmd::Underline,
                        cx,
                    ))
                    .child(icon_tool(
                        "strike",
                        "Strikethrough",
                        "Strikethrough",
                        info.strike,
                        SheetCmd::Strike,
                        cx,
                    ))
                    .child(color_tool(
                        "text-color",
                        "Baseline",
                        "Text color",
                        info.color.as_deref(),
                        Paint::Text,
                        cx,
                    ))
                    .child(color_tool(
                        "fill-color",
                        "PaintBucket",
                        "Fill",
                        info.fill.as_deref(),
                        Paint::Fill,
                        cx,
                    )),
            )
            .when(info.fill.is_some(), |c| {
                c.child(row().child(act(
                    "no-fill",
                    "PaintBucket",
                    "No fill",
                    SheetCmd::Color(Paint::Fill, String::new()),
                    cx,
                )))
            });
        let align = info.align.as_deref();
        let valign = info.valign.as_deref().unwrap_or("bottom");
        let alignment = card("Alignment")
            .child(
                row()
                    .gap(px(2.))
                    .child(icon_tool(
                        "al",
                        "AlignLeft",
                        "Align left",
                        align == Some("left"),
                        SheetCmd::Align("left"),
                        cx,
                    ))
                    .child(icon_tool(
                        "ac",
                        "AlignCenter",
                        "Center",
                        align == Some("center"),
                        SheetCmd::Align("center"),
                        cx,
                    ))
                    .child(icon_tool(
                        "ar",
                        "AlignRight",
                        "Align right",
                        align == Some("right"),
                        SheetCmd::Align("right"),
                        cx,
                    ))
                    .child(icon_tool(
                        "vt",
                        "AlignVerticalJustifyStart",
                        "Top",
                        valign == "top",
                        SheetCmd::VAlign("top"),
                        cx,
                    ))
                    .child(icon_tool(
                        "vc",
                        "AlignVerticalJustifyCenter",
                        "Middle",
                        valign == "center",
                        SheetCmd::VAlign("center"),
                        cx,
                    ))
                    .child(icon_tool(
                        "vb",
                        "AlignVerticalJustifyEnd",
                        "Bottom",
                        valign == "bottom",
                        SheetCmd::VAlign("bottom"),
                        cx,
                    )),
            )
            .child(
                row()
                    .child(
                        menu_button("borders", |at| SheetCmd::Pick(Pick::Borders, at), cx)
                            .flex_1()
                            .px(px(7.))
                            .gap(px(8.))
                            .child(icon("Grid2X2").text_color(tc().fg_faint))
                            .child("Borders"),
                    )
                    .child(
                        act("wrap", "WrapText", "Wrap", SheetCmd::Wrap, cx)
                            .when(info.wrap, |e| e.bg(tc().accent_soft)),
                    )
                    .child(act(
                        "merge",
                        "Merge",
                        if info.merged { "Unmerge" } else { "Merge" },
                        SheetCmd::Merge,
                        cx,
                    )),
            );
        let chart = card("Chart")
            .child(
                row().child(
                    menu_button("insert-chart", SheetCmd::ChartKinds, cx)
                        .flex_1()
                        .px(px(7.))
                        .gap(px(8.))
                        .when(csv, |e| e.opacity(0.4))
                        .child(icon("ChartColumn").text_color(tc().fg_faint))
                        .child("Insert chart"),
                ),
            )
            .when(csv, |c| {
                c.child(note(
                    "CSV files hold only cells. Save as an Excel workbook to add charts.",
                ))
            })
            .when_some(s.note_for(sheet::Note::Chart).filter(|_| !csv), |c, t| {
                c.child(note(t))
            });
        let table = s.table_at(sheet, s.focus());
        let table_note = s.note_for(sheet::Note::Table);
        // Each block by its id, laid out in the order Settings › Sidebars keeps.
        let mut blocks: Vec<(&'static str, AnyElement)> = vec![
            ("cells", cells.into_any_element()),
            ("alignment", alignment.into_any_element()),
            ("chart", chart.into_any_element()),
        ];
        let table_block = match table {
            Some(t) => {
                let key = format!("{sheet}:{}", t.name);
                let field =
                    self.sheet_labeled("Name", Field::TableName, key, t.name.clone(), "", w, cx);
                card("Table")
                    .child(
                        row()
                            .absolute()
                            .top(px(10.))
                            .right(px(12.))
                            .text_size(px(12.))
                            .text_color(tc().fg_faint)
                            .child(t.range),
                    )
                    .child(field)
                    .when_some(table_note, |c, t| c.child(note(t)))
            }
            None => card("Table")
                .child(
                    row().child(
                        act("make-table", "Table", "Make table", SheetCmd::MakeTable, cx)
                            .when(csv, |e| e.opacity(0.4)),
                    ),
                )
                .when(csv, |c| {
                    c.child(note(
                        "CSV files hold only cells. Save as an Excel workbook to make a table.",
                    ))
                })
                .when_some(table_note, |c, t| c.child(note(t))),
        };
        blocks.push(("table", table_block.into_any_element()));
        blocks.push((
            "conditional",
            self.sheet_conditional(w, cx).into_any_element(),
        ));
        blocks.push((
            "validation",
            self.sheet_validation(w, cx).into_any_element(),
        ));
        let s = self.sheet_ref().unwrap();
        let g = s.cached_grid(sheet).map_or((0, 0), |g| (g.rows, g.cols));
        let many_rows = r.end.row > r.start.row;
        let many_cols = r.end.col > r.start.col;
        let rows_field = self.sheet_labeled(
            "Rows",
            Field::Rows,
            format!("{sheet}:{}", g.0),
            g.0.to_string(),
            "",
            w,
            cx,
        );
        let cols_field = self.sheet_labeled(
            "Columns",
            Field::Cols,
            format!("{sheet}:{}", g.1),
            g.1.to_string(),
            "",
            w,
            cx,
        );
        blocks.push((
            "rows-columns",
            card("Rows and columns")
                .child(
                    row()
                        .child(act(
                            "row-above",
                            "ArrowUpToLine",
                            "Row above",
                            SheetCmd::InsertRows(true),
                            cx,
                        ))
                        .child(act(
                            "row-below",
                            "ArrowDownToLine",
                            "Row below",
                            SheetCmd::InsertRows(false),
                            cx,
                        )),
                )
                .child(
                    row()
                        .child(act(
                            "col-left",
                            "ArrowLeftToLine",
                            "Column left",
                            SheetCmd::InsertCols(true),
                            cx,
                        ))
                        .child(act(
                            "col-right",
                            "ArrowRightToLine",
                            "Column right",
                            SheetCmd::InsertCols(false),
                            cx,
                        )),
                )
                .child(
                    row()
                        .child(act(
                            "delete-rows",
                            "Minus",
                            if many_rows {
                                "Delete rows"
                            } else {
                                "Delete row"
                            },
                            SheetCmd::DeleteRows,
                            cx,
                        ))
                        .child(act(
                            "delete-cols",
                            "Minus",
                            if many_cols {
                                "Delete columns"
                            } else {
                                "Delete column"
                            },
                            SheetCmd::DeleteCols,
                            cx,
                        )),
                )
                .child(
                    menu_button("freeze", |at| SheetCmd::Pick(Pick::Freeze, at), cx)
                        .px(px(7.))
                        .gap(px(8.))
                        .child(icon("PanelTop").text_color(tc().fg_faint))
                        .child("Freeze"),
                )
                .child(row().gap(px(6.)).child(rows_field).child(cols_field))
                .into_any_element(),
        ));
        let s = self.sheet_ref().unwrap();
        let open = s.open;
        let count = s.sheets().iter().filter(|x| !x.hidden).count();
        let name = s.sheets()[sheet].name.clone();
        if !csv {
            let mut block = collapsible("Sheet", open.sheet, "sheet", cx);
            if open.sheet {
                let field = self.sheet_text(
                    Field::SheetName,
                    format!("{sheet}:{name}"),
                    name.clone(),
                    "",
                    w,
                    cx,
                );
                block = block.child(field).child(
                    cmd_button("delete-sheet", SheetCmd::DeleteSheet(sheet), cx)
                        .justify_center()
                        .gap(px(6.))
                        .bg(tc().field)
                        .text_color(tc().danger)
                        .child(icon("Trash2").text_color(tc().danger))
                        .child("Delete sheet")
                        .when(count <= 1, |e| e.opacity(0.4)),
                );
            }
            blocks.push(("sheet", block.into_any_element()));
        }
        blocks.push(("check", self.sheet_checks(cx).into_any_element()));
        let path = self.tabs[self.active]
            .path()
            .map(|p| home_short(p))
            .unwrap_or_else(|| "Not saved yet".into());
        let mut file = collapsible("File", open.file, "file", cx);
        if open.file {
            file = file.child(note(path));
        }
        blocks.push(("file", file.into_any_element()));
        crate::ui::word_inspector::lay_out(
            panel,
            blocks,
            &self.prefs.blocks("xlsx"),
            &crate::ui::word_inspector::SHEET_BLOCKS,
        )
    }

    fn sheet_checks(&self, cx: &Context<Self>) -> Div {
        let s = self.sheet_ref().unwrap();
        let mut block = card("Check");
        match &s.checks {
            None => {
                block = block.child(row().child(act(
                    "check-layout",
                    "Check",
                    "Check layout",
                    SheetCmd::CheckLayout,
                    cx,
                )))
            }
            Some(list) if list.is_empty() => block = block.child(note("No problems found")),
            Some(list) => {
                block = block.child(
                    row()
                        .absolute()
                        .top(px(10.))
                        .right(px(12.))
                        .text_size(px(12.))
                        .text_color(tc().fg_faint)
                        .child(list.len().to_string()),
                );
                for (i, p) in list.iter().enumerate() {
                    block = block.child(
                        col()
                            .gap(px(4.))
                            .p(px(6.))
                            .rounded(px(7.))
                            .child(
                                cmd_button(format!("check-{i}"), SheetCmd::ShowProblem(i), cx)
                                    .h_auto()
                                    .flex_col()
                                    .items_start()
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(tc().fg_faint)
                                            .child(p.place.clone()),
                                    )
                                    .child(div().text_color(tc().fg).child(p.text.clone())),
                            )
                            .when(p.fix, |c| {
                                c.child(
                                    cmd_button(format!("fix-{i}"), SheetCmd::FixProblem(i), cx)
                                        .px(px(8.))
                                        .bg(tc().field)
                                        .child("Make it a number"),
                                )
                            }),
                    );
                }
            }
        }
        block
    }

    fn sheet_conditional(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let s = self.sheet_ref().unwrap();
        let open = s.open.conditional;
        let mut block = collapsible("Conditional formatting", open, "conditional", cx);
        if !open {
            return block;
        }
        if s.csv() {
            return block.child(note(
                "CSV files hold only cells. Save as an Excel workbook to add rules.",
            ));
        }
        let rules = sheet::chart_rule_overlap(s);
        let draft = s.rule.clone();
        let note_text = s.note_for(sheet::Note::Rules);
        if rules.is_empty() && draft.is_none() {
            block = block.child(note("No rules on these cells"));
        }
        for rule in rules {
            let id = rule.id.clone();
            let editing = draft.as_ref().is_some_and(|d| d.id.as_deref() == Some(&id));
            let sw = &rule.spec;
            let swatch = match sw.kind.as_str() {
                "colorScale" | "dataBar" => swatch(sw.colors.first().map(String::as_str)),
                _ => swatch(sw.fill.as_deref()),
            };
            block = block.child(
                row()
                    .gap(px(6.))
                    .px(px(6.))
                    .min_h(px(30.))
                    .rounded(px(7.))
                    .when(editing, |e| e.bg(tc().accent_soft))
                    .child(swatch)
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().child(sheet::describe(&rule.spec)))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(tc().fg_faint)
                                    .child(rule.spec.range.clone()),
                            ),
                    )
                    .when(rule.editable, |e| {
                        e.child(
                            cmd_button(format!("edit-{id}"), SheetCmd::EditRule(id.clone()), cx)
                                .justify_center()
                                .w(px(24.))
                                .child(icon("Pencil").size(px(13.))),
                        )
                    })
                    .child(
                        cmd_button(format!("delete-{id}"), SheetCmd::DeleteRule(id.clone()), cx)
                            .justify_center()
                            .w(px(24.))
                            .child(icon("Trash2").size(px(13.))),
                    ),
            );
        }
        match draft {
            Some(d) => block = block.child(self.sheet_rule_form(d, w, cx)),
            None => {
                block = block.child(row().child(act(
                    "add-rule",
                    "Plus",
                    "Add rule",
                    SheetCmd::NewRule,
                    cx,
                )))
            }
        }
        if let Some(t) = note_text {
            block = block.child(note(t));
        }
        block
    }

    fn sheet_rule_form(
        &mut self,
        d: sheet::RuleDraft,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let spec = d.spec;
        let key = d.id.clone().unwrap_or_else(|| "new".into());
        let choice = sheet::rule_choice(&spec).to_owned();
        let label = sheet::RULES
            .iter()
            .find(|c| c.0 == choice)
            .map_or("Rule", |c| c.1);
        let mut form =
            col()
                .gap(px(6.))
                .child(select_box("rule-choice", label, Pick::RuleChoice, cx));
        let k = |f: &str| format!("{key}:{f}");
        match spec.kind.as_str() {
            "cellIs" if spec.operator.ends_with("etween") => {
                let a = self.sheet_labeled(
                    "From",
                    Field::RuleValue1,
                    k("v1"),
                    spec.value1.clone(),
                    "1",
                    w,
                    cx,
                );
                let b = self.sheet_labeled(
                    "To",
                    Field::RuleValue2,
                    k("v2"),
                    spec.value2.clone(),
                    "10",
                    w,
                    cx,
                );
                form = form.child(row().gap(px(6.)).child(a).child(b));
            }
            "cellIs" => {
                form = form.child(self.sheet_labeled(
                    "Value",
                    Field::RuleValue1,
                    k("v1"),
                    spec.value1.clone(),
                    "10, Done or =B1",
                    w,
                    cx,
                ))
            }
            "containsText" | "notContainsText" | "beginsWith" | "endsWith" => {
                form = form.child(self.sheet_labeled(
                    "Text",
                    Field::RuleText,
                    k("text"),
                    spec.text.clone(),
                    "",
                    w,
                    cx,
                ))
            }
            "expression" => {
                form = form.child(self.sheet_labeled(
                    "Formula",
                    Field::RuleValue1,
                    k("f"),
                    spec.value1.clone(),
                    "=$B2>100",
                    w,
                    cx,
                ))
            }
            "top10" => {
                let n = self.sheet_labeled(
                    "How many",
                    Field::RuleRank,
                    k("rank"),
                    spec.rank.to_string(),
                    "10",
                    w,
                    cx,
                );
                form = form.child(
                    row().gap(px(6.)).items_end().child(n).child(
                        segmented(
                            vec![
                                ("Cells".into(), !spec.percent, SheetCmd::RuleToggle("items")),
                                ("%".into(), spec.percent, SheetCmd::RuleToggle("percent")),
                            ],
                            "top-unit",
                            cx,
                        )
                        .w(px(100.)),
                    ),
                );
            }
            "colorScale" => {
                form = form.child(segmented(
                    vec![
                        (
                            "Two colors".into(),
                            spec.colors.len() != 3,
                            SheetCmd::RuleToggle("two"),
                        ),
                        (
                            "Three colors".into(),
                            spec.colors.len() == 3,
                            SheetCmd::RuleToggle("three"),
                        ),
                    ],
                    "scale",
                    cx,
                ));
                let n = spec.colors.len();
                for (i, c) in spec.colors.iter().enumerate() {
                    let name = if i == 0 {
                        "Lowest"
                    } else if i + 1 == n {
                        "Highest"
                    } else {
                        "Middle"
                    };
                    form = form.child(
                        menu_button(
                            SharedString::from(format!("scale-{i}")),
                            move |at| SheetCmd::Pick(Pick::Color(Paint::Scale(i)), at),
                            cx,
                        )
                        .px(px(8.))
                        .gap(px(8.))
                        .bg(tc().field)
                        .child(swatch(Some(c)))
                        .child(name),
                    );
                }
            }
            "dataBar" => {
                let c = spec
                    .colors
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "638EC6".into());
                form = form.child(
                    menu_button(
                        "bar-color",
                        |at| SheetCmd::Pick(Pick::Color(Paint::Bar), at),
                        cx,
                    )
                    .px(px(8.))
                    .gap(px(8.))
                    .bg(tc().field)
                    .child(swatch(Some(&c)))
                    .child("Bar"),
                );
            }
            _ => {}
        }
        if !matches!(spec.kind.as_str(), "colorScale" | "dataBar") {
            form = form.child(
                row()
                    .gap(px(2.))
                    .child(color_tool(
                        "rule-fill",
                        "PaintBucket",
                        "Fill",
                        spec.fill.as_deref(),
                        Paint::RuleFill,
                        cx,
                    ))
                    .child(color_tool(
                        "rule-color",
                        "Baseline",
                        "Text color",
                        spec.color.as_deref(),
                        Paint::RuleText,
                        cx,
                    ))
                    .child(icon_tool(
                        "rule-bold",
                        "Bold",
                        "Bold",
                        spec.bold,
                        SheetCmd::RuleToggle("bold"),
                        cx,
                    )),
            );
        }
        form = form.child(self.sheet_labeled(
            "Applies to",
            Field::RuleRange,
            k("range"),
            spec.range.clone(),
            "A1:A10",
            w,
            cx,
        ));
        form.child(
            row()
                .gap(px(6.))
                .child(
                    cmd_button("rule-cancel", SheetCmd::CancelRule, cx)
                        .flex_1()
                        .justify_center()
                        .bg(tc().field)
                        .child("Cancel"),
                )
                .child(
                    cmd_button("rule-save", SheetCmd::SaveRule, cx)
                        .flex_1()
                        .justify_center()
                        .bg(tc().accent)
                        .text_color(tc().accent_fg)
                        .child(if d.id.is_none() { "Add" } else { "Save" }),
                ),
        )
    }

    fn sheet_validation(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let s = self.sheet_ref().unwrap();
        let open = s.open.validation;
        let mut block = collapsible("Data validation", open, "validation", cx);
        if !open {
            return block;
        }
        if s.csv() {
            return block.child(note(
                "CSV files hold only cells. Save as an Excel workbook to add validation.",
            ));
        }
        let st = s.selection();
        let rule = s.info().validation_rule;
        let key = format!("{}|{}|{rule:?}", st.sheet, sheet::a1_range(st.range()));
        let note_text = s.note_for(sheet::Note::Validation);
        if s.validation.as_ref().is_none_or(|d| d.key != key)
            && let Some(s) = self.sheet_tab().and_then(sheet::parts).map(|p| p.0)
        {
            s.validation = Some(sheet::ValidationDraft {
                key: key.clone(),
                had: rule.is_some(),
                spec: rule.clone().unwrap_or_else(sheet::no_validation),
            });
            s.fields.retain(|f| {
                !matches!(
                    f.id,
                    Field::Value1 | Field::Value2 | Field::Prompt | Field::Error
                )
            });
        }
        let d = self.sheet_ref().unwrap().validation.clone().unwrap();
        let spec = d.spec.clone();
        let kind_label = sheet::ALLOW
            .iter()
            .find(|a| a.0 == spec.kind)
            .map_or("Any value", |a| a.1);
        block = block.child(select_box(
            "validation-kind",
            kind_label,
            Pick::ValidationKind,
            cx,
        ));
        let k = |f: &str| format!("{key}:{f}");
        if spec.kind == "list" {
            let field = self.sheet_labeled(
                "Choices",
                Field::Value1,
                k("v1"),
                spec.value1.clone(),
                "Yes, No or =$A$1:$A$5",
                w,
                cx,
            );
            block = block.child(field).child(check_row(
                "Show the list\u{2019}s arrow",
                spec.dropdown,
                SheetCmd::ValidationToggle("dropdown"),
                cx,
            ));
        }
        if matches!(
            spec.kind.as_str(),
            "whole" | "decimal" | "date" | "textLength"
        ) {
            let op = if spec.operator.is_empty() {
                "between"
            } else {
                spec.operator.as_str()
            };
            let op_label = sheet::OPERATORS
                .iter()
                .find(|o| o.0 == op)
                .map_or("Between", |o| o.1);
            block = block.child(select_box(
                "validation-op",
                op_label,
                Pick::ValidationOperator,
                cx,
            ));
            let example = if spec.kind == "date" {
                ("2026-01-01", "2026-12-31")
            } else {
                ("1", "10")
            };
            if matches!(op, "between" | "notBetween") {
                let a = self.sheet_labeled(
                    "From",
                    Field::Value1,
                    k("v1"),
                    spec.value1.clone(),
                    example.0,
                    w,
                    cx,
                );
                let b = self.sheet_labeled(
                    "To",
                    Field::Value2,
                    k("v2"),
                    spec.value2.clone(),
                    example.1,
                    w,
                    cx,
                );
                block = block.child(row().gap(px(6.)).child(a).child(b));
            } else {
                block = block.child(self.sheet_labeled(
                    "Value",
                    Field::Value1,
                    k("v1"),
                    spec.value1.clone(),
                    example.0,
                    w,
                    cx,
                ));
            }
        }
        if spec.kind == "custom" {
            block = block.child(self.sheet_labeled(
                "Formula",
                Field::Value1,
                k("f"),
                spec.value1.clone(),
                "=LEN(A1)<=10",
                w,
                cx,
            ));
        }
        if spec.kind != "any" {
            block = block.child(check_row(
                "Allow blank cells",
                spec.allow_blank,
                SheetCmd::ValidationToggle("blank"),
                cx,
            ));
        }
        block = block.child(self.sheet_labeled(
            "Message",
            Field::Prompt,
            k("prompt"),
            spec.prompt.clone(),
            "Shown when a cell is selected",
            w,
            cx,
        ));
        if spec.kind != "any" {
            let style = if spec.error_style.is_empty() {
                "stop"
            } else {
                spec.error_style.as_str()
            };
            block = block.child(segmented(
                vec![
                    (
                        "Refuse".into(),
                        style == "stop",
                        SheetCmd::ValidationStyle("stop"),
                    ),
                    (
                        "Warn".into(),
                        style == "warning",
                        SheetCmd::ValidationStyle("warning"),
                    ),
                    (
                        "Inform".into(),
                        style == "information",
                        SheetCmd::ValidationStyle("information"),
                    ),
                ],
                "error-style",
                cx,
            ));
            block = block.child(self.sheet_labeled(
                "Error",
                Field::Error,
                k("error"),
                spec.error.clone(),
                "Shown when a value doesn\u{2019}t fit",
                w,
                cx,
            ));
        }
        block = block.child(
            row()
                .gap(px(6.))
                .child(
                    cmd_button("validation-remove", SheetCmd::ClearValidation, cx)
                        .flex_1()
                        .justify_center()
                        .bg(tc().field)
                        .child("Remove")
                        .when(!d.had, |e| e.opacity(0.4)),
                )
                .child(
                    cmd_button("validation-apply", SheetCmd::ApplyValidation, cx)
                        .flex_1()
                        .justify_center()
                        .bg(tc().accent)
                        .text_color(tc().accent_fg)
                        .child("Apply"),
                ),
        );
        if let Some(t) = note_text {
            block = block.child(note(t));
        }
        block
    }

    fn sheet_chart_panel(
        &mut self,
        panel: Stateful<Div>,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(n) = self.sheet_tab() else {
            return panel;
        };
        let Some((s, ..)) = sheet::parts(n) else {
            return panel;
        };
        let sheet = s.selection().sheet;
        let Some(chart) = s.charts(sheet).into_iter().nth(index) else {
            return panel;
        };
        let stackable = matches!(
            chart.kind,
            ChartKind::Column | ChartKind::Bar | ChartKind::Line | ChartKind::Area
        );
        let pie = matches!(chart.kind, ChartKind::Pie | ChartKind::Doughnut);
        // Axis titles and Series are blocks Settings › Sidebars orders and hides.
        let mut blocks = crate::ui::word_inspector::Parts::new();
        let other = !CHART_KINDS.iter().any(|k| k.0 == chart.kind);
        let bar = chart.kind == ChartKind::Bar;
        let key = |f: &str| format!("{sheet}:{index}:{f}");
        let mut kinds = row().gap(px(2.));
        for (kind, label, ico) in CHART_KINDS {
            kinds = kinds.child(icon_tool(
                label,
                ico,
                label,
                chart.kind == kind,
                SheetCmd::SetChart(Box::new(ChartPatch {
                    kind: Some(kind),
                    ..Default::default()
                })),
                cx,
            ));
        }
        let title = self.sheet_labeled(
            "Title",
            Field::ChartTitle,
            key(&format!("t{:?}", chart.title)),
            chart.title.clone().unwrap_or_default(),
            "No title",
            w,
            cx,
        );
        let range = self.sheet_labeled(
            "Data",
            Field::ChartRange,
            key(&format!("r{:?}", chart.range)),
            chart.range.clone().unwrap_or_default(),
            "A1:C7",
            w,
            cx,
        );
        let legend = chart
            .legend
            .map(|l| format!("{l:?}").to_lowercase())
            .unwrap_or_else(|| "none".into());
        let legend_label = sheet::LEGENDS
            .iter()
            .find(|l| l.0 == legend)
            .map_or("No legend", |l| l.1);
        let mut main = card("Chart")
            .child(
                cmd_button("delete-chart", SheetCmd::DeleteChart, cx)
                    .absolute()
                    .top(px(6.))
                    .right(px(6.))
                    .w(px(28.))
                    .justify_center()
                    .child(icon("Trash2"))
                    .tooltip(|w, cx| {
                        gpui_component::tooltip::Tooltip::new("Delete chart").build(w, cx)
                    }),
            )
            .child(kinds);
        if other {
            main = main.child(note(
                "This kind of chart isn\u{2019}t drawn here. Picking a type replaces it.",
            ));
        }
        if stackable {
            let side = if matches!(chart.kind, ChartKind::Column | ChartKind::Bar) {
                "Side by side"
            } else {
                "Overlapping"
            };
            let g = |grouping| {
                SheetCmd::SetChart(Box::new(ChartPatch {
                    grouping: Some(grouping),
                    ..Default::default()
                }))
            };
            main = main.child(segmented(
                vec![
                    (
                        side.into(),
                        chart.grouping == ChartGrouping::Standard,
                        g(ChartGrouping::Standard),
                    ),
                    (
                        "Stacked".into(),
                        chart.grouping == ChartGrouping::Stacked,
                        g(ChartGrouping::Stacked),
                    ),
                    (
                        "100%".into(),
                        chart.grouping == ChartGrouping::PercentStacked,
                        g(ChartGrouping::PercentStacked),
                    ),
                ],
                "grouping",
                cx,
            ));
        }
        main = main.child(title).child(
            row().gap(px(6.)).items_end().child(range).child(
                col()
                    .gap(px(3.))
                    .w(px(118.))
                    .child(div().h(px(14.)))
                    .child(select_box("legend", legend_label, Pick::Legend, cx)),
            ),
        );
        let panel = panel.child(main);
        if !pie && !other {
            let (x_title, x_field, y_title, y_field) = if bar {
                (
                    chart.val_title.clone(),
                    Field::ValTitle,
                    chart.cat_title.clone(),
                    Field::CatTitle,
                )
            } else {
                (
                    chart.cat_title.clone(),
                    Field::CatTitle,
                    chart.val_title.clone(),
                    Field::ValTitle,
                )
            };
            let x = self.sheet_labeled(
                "X axis",
                x_field,
                key(&format!("x{x_title:?}")),
                x_title.unwrap_or_default(),
                "No title",
                w,
                cx,
            );
            let y = self.sheet_labeled(
                "Y axis",
                y_field,
                key(&format!("y{y_title:?}")),
                y_title.unwrap_or_default(),
                "No title",
                w,
                cx,
            );
            blocks.push((
                "chart-axes",
                card("Axis titles").child(x).child(y).into_any_element(),
            ));
        }
        if !pie && !chart.series.is_empty() {
            let mut series = card("Series");
            for (i, sv) in chart.series.iter().enumerate() {
                let color = sv
                    .color
                    .clone()
                    .or_else(|| chart.palette.get(i % chart.palette.len().max(1)).cloned())
                    .unwrap_or_default();
                series = series.child(
                    row()
                        .gap(px(8.))
                        .px(px(6.))
                        .child(div().flex_1().truncate().child(sv.name.clone()))
                        .child(
                            menu_button(
                                SharedString::from(format!("series-{i}")),
                                move |at| SheetCmd::Pick(Pick::Color(Paint::Series(i)), at),
                                cx,
                            )
                            .px(px(8.))
                            .bg(tc().field)
                            .child(swatch(Some(&color))),
                        ),
                );
            }
            blocks.push(("chart-series", series.into_any_element()));
        }
        crate::ui::word_inspector::lay_out(
            panel,
            blocks,
            &self.prefs.blocks("xlsx"),
            &crate::ui::word_inspector::SHEET_BLOCKS,
        )
    }
}

/// A path with the home folder written `~`, as main's file block shows it.
fn home_short(p: &std::path::Path) -> String {
    match dirs::home_dir().and_then(|h| p.strip_prefix(h).ok().map(|r| r.to_path_buf())) {
        Some(rest) => format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display()),
        None => p.display().to_string(),
    }
}

/// The cursors over the grid, latest first to win: header edges resize, the fill handle
/// fills, charts move and resize, and the scroll bars point. A drag keeps its cursor
/// wherever the pointer goes.
fn cursor_zones(n: &mut Native, b: Bounds<Pixels>) -> Vec<(Bounds<Pixels>, CursorStyle)> {
    let Native {
        model: Model::Sheet(s),
        zoom,
        offset,
        ..
    } = n
    else {
        return vec![];
    };
    let z = *zoom;
    let (width, height) = (
        f32::from(b.size.width) as f64,
        f32::from(b.size.height) as f64,
    );
    let at = |x: f64, y: f64, w: f64, h: f64| {
        Bounds::new(
            b.origin + point(px(x as f32), px(y as f32)),
            size(px(w.max(0.) as f32), px(h.max(0.) as f32)),
        )
    };
    let whole = at(0., 0., width, height);
    match s.drag {
        Some(Drag::Column { .. }) => return vec![(whole, CursorStyle::ResizeColumn)],
        Some(Drag::Row { .. }) => return vec![(whole, CursorStyle::ResizeRow)],
        Some(Drag::Fill { .. }) => return vec![(whole, CursorStyle::Crosshair)],
        Some(Drag::Chart { handle, .. }) => return vec![(whole, handle_cursor(handle))],
        _ => {}
    }
    let sheet = s.selection().sheet;
    let range = s.selection().range();
    let plain = s.edit.is_none() && s.chart.is_none();
    let chosen = s.chart;
    let anchors: Vec<_> = s.sheets()[sheet].charts.iter().map(|c| c.anchor).collect();
    let g = s.grid(sheet);
    let pane = sheet::Pane::new(g, z, *offset);
    let (fx, fy) = pane.frozen;
    let (fr, fc) = pane.lines;
    let (view_w, view_h) = ((width - HEAD_W) / z, (height - HEAD_H) / z);
    let c0 = sheet::index_at(g.cols, offset.0 + fx, |i| g.x(i)).max(fc);
    let c1 = (sheet::index_at(g.cols, offset.0 + view_w, |i| g.x(i)) + 1).min(g.cols);
    let r0 = sheet::index_at(g.rows, offset.1 + fy, |i| g.y(i)).max(fr);
    let r1 = (sheet::index_at(g.rows, offset.1 + view_h, |i| g.y(i)) + 1).min(g.rows);
    let mut out = vec![];
    for i in (0..fc).chain(c0..c1) {
        if g.width(i) > 0. {
            let x = pane.sx(g.x(i + 1));
            out.push((at(x - 4., 0., 8., HEAD_H), CursorStyle::ResizeColumn));
        }
    }
    for i in (0..fr).chain(r0..r1) {
        if g.height(i) > 0. {
            let y = pane.sy(g.y(i + 1));
            out.push((at(0., y - 4., HEAD_W, 8.), CursorStyle::ResizeRow));
        }
    }
    for (k, anchor) in anchors.iter().enumerate() {
        let (x, y, w, h) = g.chart_rect(anchor);
        let (sx, sy) = (pane.sx(x), pane.sy(y));
        out.push((at(sx, sy, w * z, h * z), CursorStyle::OpenHand));
        if chosen == Some(k) {
            for hd in Handle::all() {
                let (hx, hy) = hd.at();
                let (cx, cy) = (sx + w * z * hx, sy + h * z * hy);
                out.push((at(cx - 6., cy - 6., 12., 12.), handle_cursor(hd)));
            }
        }
    }
    if plain {
        let (x, y) = (
            pane.sx(g.x(range.end.col + 1)),
            pane.sy(g.y(range.end.row + 1)),
        );
        if x >= HEAD_W && y >= HEAD_H {
            out.push((at(x - 5., y - 5., 10., 10.), CursorStyle::Crosshair));
        }
    }
    for (i, bar) in sheet::bars(g, z, *offset, (width, height))
        .into_iter()
        .enumerate()
    {
        if let Some(bar) = bar {
            let zone = if i == 0 {
                at(width - sheet::BAR, bar.start, sheet::BAR, bar.len)
            } else {
                at(bar.start, height - sheet::BAR, bar.len, sheet::BAR)
            };
            out.push((zone, CursorStyle::Arrow));
        }
    }
    out
}

fn handle_cursor(h: Handle) -> CursorStyle {
    match (h.n || h.s, h.e || h.w) {
        (false, false) => CursorStyle::ClosedHand,
        (true, false) => CursorStyle::ResizeUpDown,
        (false, true) => CursorStyle::ResizeLeftRight,
        _ if h.n == h.w => CursorStyle::ResizeUpLeftDownRight,
        _ => CursorStyle::ResizeUpRightDownLeft,
    }
}

fn check_row(label: &'static str, on: bool, cmd: SheetCmd, cx: &Context<Workspace>) -> Button {
    cmd_button(label, cmd, cx)
        .px(px(6.))
        .gap(px(8.))
        .text_color(tc().fg)
        .child(
            div()
                .size(px(16.))
                .rounded(px(4.))
                .border_1()
                .border_color(if on { tc().accent } else { tc().fg_faint })
                .when(on, |d| {
                    d.bg(tc().accent)
                        .child(icon("Check").size(px(12.)).text_color(tc().accent_fg))
                }),
        )
        .child(label)
}

/// Draws the grid: cells, the selection, references being typed, charts,
/// pictures and the row and column headers.
fn paint_sheet(n: &mut Native, b: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    use crate::paint::Painter;
    let styles = &mut n.styles;
    let Native {
        model: Model::Sheet(s),
        zoom,
        offset,
        origin,
        ..
    } = n
    else {
        return;
    };
    let mut host = Host(window.text_system().clone());
    let (width, height) = (
        f32::from(b.size.width) as f64,
        f32::from(b.size.height) as f64,
    );
    let z = *zoom;
    // A CSV file keeps no widths: fit its columns to what they hold once, as main does.
    if s.csv() && !s.fitted {
        s.fitted = true;
        s.fit_columns(&mut host, 0);
    }
    let sel = s.selection();
    let sheet = sel.sheet;
    let g = s.grid(sheet);
    let (w, h) = ((width - HEAD_W) / z, (height - HEAD_H) / z);
    let x = offset.0.clamp(0., (g.x(g.cols) - w).max(0.));
    let y = offset.1.clamp(0., (g.y(g.rows) - h).max(0.));
    *offset = (x, y);
    let pane = sheet::Pane::new(g, z, *offset);
    let (fx, fy) = pane.frozen;
    let (fr, fc) = pane.lines;
    let c0 = sheet::index_at(g.cols, x + fx, |i| g.x(i)).max(fc);
    let c1 = (sheet::index_at(g.cols, x + w, |i| g.x(i)) + 1).min(g.cols);
    let r0 = sheet::index_at(g.rows, y + fy, |i| g.y(i)).max(fr);
    let r1 = (sheet::index_at(g.rows, y + h, |i| g.y(i)) + 1).min(g.rows);
    // Each pane: its rows and columns, where it is scrolled to, and its part of
    // the canvas. Frozen rows and columns stay put while the rest scrolls.
    let (left, top) = (HEAD_W + fx * z, HEAD_H + fy * z);
    let area = |x0: f64, y0: f64, x1: f64, y1: f64| {
        Bounds::new(
            b.origin + point(px(x0 as f32), px(y0 as f32)),
            size(px((x1 - x0).max(0.) as f32), px((y1 - y0).max(0.) as f32)),
        )
    };
    let mut panes = vec![(r0..r1, c0..c1, (x, y), area(left, top, width, height))];
    if fr > 0 {
        panes.push((0..fr, c0..c1, (x, 0.), area(left, HEAD_H, width, top)));
    }
    if fc > 0 {
        panes.push((r0..r1, 0..fc, (0., y), area(HEAD_W, top, left, height)));
    }
    if fr > 0 && fc > 0 {
        panes.push((0..fr, 0..fc, (0., 0.), area(HEAD_W, HEAD_H, left, top)));
    }
    let pictures = s.pictures(sheet);
    let view = s.charts(sheet);
    for (i, (rows, cols, (sx, sy), clip)) in panes.into_iter().enumerate() {
        let scene = s.paint(&mut host, sheet, rows.start, rows.end, cols.start, cols.end);
        styles.extend(s.new_styles());
        s.grid(sheet);
        let g = s.cached_grid(sheet).expect("grid worked out above");
        let origin_at = b.origin
            + point(
                px(((HEAD_W / z - sx) * z) as f32),
                px(((HEAD_H / z - sy) * z) as f32),
            );
        if i == 0 {
            *origin = origin_at;
        }
        // The part of the sheet this pane shows, for skipping what is off it.
        let (vx, vy) = (
            if cols.start < fc { 0. } else { x + fx },
            if rows.start < fr { 0. } else { y + fy },
        );
        let (vw, vh) = (
            if cols.start < fc { fx } else { w - fx },
            if rows.start < fr { fy } else { h - fy },
        );
        window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
            let origin = origin_at;
            let mut p = Painter {
                window,
                cx: &mut *cx,
                origin,
                scale: z,
            };
            p.items_on(
                &scene.items,
                styles,
                s.doc(),
                crate::paint::dark::pages_dark(),
            );
            // Pictures, back to front.
            for pic in &pictures {
                if pic.x + pic.w < vx || pic.x > vx + vw || pic.y + pic.h < vy || pic.y > vy + vh {
                    continue;
                }
                let item = office_engine::display::Item::Image {
                    x: pic.x,
                    y: pic.y,
                    w: pic.w,
                    h: pic.h,
                    media: pic.media.clone(),
                    crop: pic.crop,
                    id: None,
                };
                paint_picture(&mut p, s, &item);
            }
            let range = sel.range();
            let (a, bb) = (g.x(range.start.col), g.y(range.start.row));
            let (sw, sh) = (g.x(range.end.col + 1) - a, g.y(range.end.row + 1) - bb);
            if range.start != range.end {
                p.rect(a, bb, sw, sh, rgba(0x4084ed18));
            }
            p.outline(a, bb, sw, sh);
            let (fr, fc) = sel.focus;
            if range.start != range.end {
                let (fx, fy) = (g.x(fc), g.y(fr));
                p.outline(fx, fy, g.x(fc + 1) - fx, g.y(fr + 1) - fy);
            }
            // References in the formula being typed, in their colors.
            if let Some(e) = &s.edit {
                let text = e.input.read(p.cx).value().to_string();
                let here = s.sheets()[sheet].name.to_lowercase();
                for (i, r) in formula::refs_in(&text).into_iter().enumerate() {
                    let on_sheet = match &r.sheet {
                        Some(name) => name.to_lowercase() == here,
                        None => e.sheet == sheet,
                    };
                    if !on_sheet {
                        continue;
                    }
                    let color = rgb(formula::REF_COLORS[i % formula::REF_COLORS.len()]);
                    let (rx, ry) = (g.x(r.c0), g.y(r.r0));
                    let (rw, rh) = (g.x(r.c1 + 1) - rx, g.y(r.r1 + 1) - ry);
                    let mut fill = color;
                    fill.a = 0.08;
                    p.rect(rx, ry, rw, rh, fill);
                    p.outline_color(rx, ry, rw, rh, color);
                }
            }
            if s.edit.is_none() && s.chart.is_none() {
                let handle = 7. / z;
                p.rect(
                    a + sw - handle / 2.,
                    bb + sh - handle / 2.,
                    handle,
                    handle,
                    rgb(0x316ada),
                );
            }
            if let Some(Drag::Fill {
                target: Some(t), ..
            }) = s.drag
            {
                let (tx, ty) = (g.x(t.start.col), g.y(t.start.row));
                p.dashed(tx, ty, g.x(t.end.col + 1) - tx, g.y(t.end.row + 1) - ty);
            }
            for (index, cv) in view.iter().enumerate() {
                let (a, bb, cw, ch) = match s.drag {
                    Some(Drag::Chart { index: j, to, .. }) if j == index => to,
                    _ => (cv.x, cv.y, cv.w, cv.h),
                };
                if a + cw < vx || a > vx + vw || bb + ch < vy || bb > vy + vh {
                    continue;
                }
                p.rect(a, bb, cw, ch, rgb(0xffffff));
                if let Some((item, chart_styles)) = office_slides::view::paint_sheet_chart(
                    &mut host,
                    s.doc(),
                    s.sheets(),
                    &s.sheets()[sheet].charts[index],
                    cw,
                    ch,
                ) {
                    p.origin = p.point(a, bb);
                    p.items(&[item], &chart_styles, s.doc());
                    p.origin = origin;
                } else {
                    p.label(a + cw / 2., bb + ch / 2., "Chart preview unavailable")
                }
                if s.chart == Some(index) {
                    p.outline(a, bb, cw, ch);
                    let hs = 8. / z;
                    for hd in Handle::all() {
                        let (fx, fy) = hd.at();
                        let (hx, hy) = (a + cw * fx, bb + ch * fy);
                        p.rect(hx - hs / 2., hy - hs / 2., hs, hs, rgb(0xffffff));
                        p.outline_color(hx - hs / 2., hy - hs / 2., hs, hs, rgb(0x316ada));
                    }
                }
            }
        });
    }
    let mut p = Painter {
        window,
        cx,
        origin: b.origin,
        scale: z,
    };
    // The lines that frozen rows and columns end at.
    // Headers are the app's, as main's grid.css draws them: they follow the theme.
    let edge: Rgba = tc().fg_faint.into();
    if fr > 0 {
        p.rect(0., top / z, width / z, 1. / z, edge);
    }
    if fc > 0 {
        p.rect(left / z, 0., 1. / z, height / z, edge);
    }
    // Headers, in canvas units over the zoom: scrolled lines first, then the
    // frozen ones over them.
    let drag = s.drag;
    let g = s.grid(sheet);
    let range = sel.range();
    let bg: Rgba = tc().block.into();
    let line: Rgba = tc().line.into();
    let chosen: Rgba = tc().selected.into();
    let (hw, hh) = (HEAD_W / z, HEAD_H / z);
    p.rect(0., 0., width / z, hh, bg);
    for i in (c0..c1).chain(0..fc) {
        let (at, size) = (pane.sx(g.x(i)) / z, g.width(i));
        if size > 0. {
            if i < fc {
                p.rect(at, 0., size, hh, bg)
            }
            if (range.start.col..=range.end.col).contains(&i) {
                p.rect(at, 0., size, hh, chosen)
            }
            p.rect(at + size, 0., 1. / z, hh, line);
            p.label(at + size / 2., hh / 2., &CellRef::column_name(i))
        }
    }
    p.rect(0., 0., hw, height / z, bg);
    for i in (r0..r1).chain(0..fr) {
        let (at, size) = (pane.sy(g.y(i)) / z, g.height(i));
        if size > 0. {
            if i < fr {
                p.rect(0., at, hw, size, bg)
            }
            if (range.start.row..=range.end.row).contains(&i) {
                p.rect(0., at, hw, size, chosen)
            }
            p.rect(0., at + size, hw, 1. / z, line);
            p.label(hw / 2., at + size / 2., &(i + 1).to_string())
        }
    }
    p.rect(0., hh, width / z, 1. / z, line);
    p.rect(hw, 0., 1. / z, height / z, line);
    match drag {
        Some(Drag::Column { edge, .. }) => {
            p.rect(pane.sx(edge) / z, 0., 1.5 / z, height / z, rgb(0x316ada))
        }
        Some(Drag::Row { edge, .. }) => {
            p.rect(0., pane.sy(edge) / z, width / z, 1.5 / z, rgb(0x316ada))
        }
        _ => {}
    }
    // Scroll bars along the right and bottom edges, over the cells.
    let bar = sheet::BAR;
    for (i, b2) in sheet::bars(g, z, *offset, (width, height))
        .into_iter()
        .enumerate()
    {
        let Some(sb) = b2 else { continue };
        let held = matches!(drag, Some(Drag::Scroll { vertical, .. }) if vertical == (i == 0));
        let place = |x: f64, y: f64, w: f64, h: f64| {
            Bounds::new(
                b.origin + point(px(x as f32), px(y as f32)),
                size(px(w as f32), px(h as f32)),
            )
        };
        let (track, thumb) = if i == 0 {
            (
                place(width - bar, sb.start, bar, sb.len),
                place(width - bar + 2., sb.thumb, bar - 4., sb.thumb_len),
            )
        } else {
            (
                place(sb.start, height - bar, sb.len, bar),
                place(sb.thumb, height - bar + 2., sb.thumb_len, bar - 4.),
            )
        };
        p.window.paint_quad(fill(track, rgba(0x00000008)));
        p.window.paint_quad(
            fill(thumb, rgba(if held { 0x00000070 } else { 0x0000003d })).corner_radii(px(3.)),
        );
    }
}

fn paint_picture(
    p: &mut crate::paint::Painter,
    s: &sheet::Sheet,
    item: &office_engine::display::Item,
) {
    let office_engine::display::Item::Image {
        x,
        y,
        w,
        h,
        media,
        crop,
        ..
    } = item
    else {
        return;
    };
    let Some((bytes, mime)) = s.media(media) else {
        return;
    };
    let image = match mime.unwrap_or("") {
        "image/x-emf" | "image/x-wmf" | "image/emf" | "image/wmf" => {
            let Ok(drawing) = office_images_wasm::convert_metafile_bytes(&bytes) else {
                return;
            };
            Image::from_bytes(ImageFormat::Svg, drawing.svg)
        }
        mime => {
            let Some(format) = ImageFormat::from_mime_type(mime) else {
                return;
            };
            Image::from_bytes(format, bytes.to_vec())
        }
    };
    p.image(
        std::sync::Arc::new(image),
        *x,
        *y,
        *w,
        *h,
        crop.unwrap_or_default(),
    );
}
