// The PDF and picture editors' window: the layout, what draws over each
// page (selection, matches, fields, annotations, drawing, typing), the
// inspector's Annotate, Sign and Form sections, the signature pad and the
// picture editor. Buttons send typed `PdfCmd`s (pdf_view.rs). The page
// list, page commands and zoom bar are in pdf_nav.rs.
use super::*;
use crate::annotation::{self, Grip, SignChoice, Tool};
use crate::forms::FieldKind;
use crate::pdf_view::{Gesture, ImageTool, PdfCmd, Zoom};
use crate::picture::Action;
use gpui_component::input::Textarea;

fn pb(id: impl Into<SharedString>, cmd: PdfCmd, cx: &Context<Workspace>) -> Button {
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
        .on_click(cx.listener(move |a, _, w, cx| a.pdf_cmd(cmd.clone(), w, cx)))
}
fn ptool(
    tip: &'static str,
    ico: &'static str,
    cmd: PdfCmd,
    on: bool,
    cx: &Context<Workspace>,
) -> Button {
    pb(tip, cmd, cx)
        .justify_center()
        .flex_1()
        .min_w(px(28.))
        .child(icon(ico))
        .aria_label(tip)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .when(on, |e| e.bg(tc().accent_soft).text_color(tc().accent_ink))
        .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(tip).build(w, cx))
}
fn pact(
    label: impl Into<SharedString>,
    ico: &'static str,
    cmd: PdfCmd,
    cx: &Context<Workspace>,
) -> Button {
    let label = label.into();
    pb(label.clone(), cmd, cx)
        .flex_1()
        .px(px(6.))
        .gap(px(6.))
        .child(icon(ico).size(px(15.)))
        .child(label)
}
fn dots(colors: &[u32], on: u32, cmd: impl Fn(u32) -> PdfCmd, cx: &Context<Workspace>) -> Div {
    row()
        .gap(px(6.))
        .px(px(6.))
        .children(colors.iter().map(|&c| {
            pb(format!("Color {c:06X}"), cmd(c), cx)
                .size(px(20.))
                .rounded_full()
                .bg(rgb(c))
                .border_2()
                .border_color(if c == on { tc().accent } else { tc().line })
        }))
}
fn stepper(
    label: &'static str,
    value: f32,
    step: f32,
    cmd: fn(f32) -> PdfCmd,
    cx: &Context<Workspace>,
) -> Div {
    row()
        .px(px(8.))
        .gap(px(4.))
        .text_color(tc().fg_muted)
        .child(label)
        .child(spacer())
        .child(
            pb(format!("{label} less"), cmd(value - step), cx)
                .w(px(24.))
                .justify_center()
                .child(icon("Minus")),
        )
        .child(
            div()
                .w(px(28.))
                .text_center()
                .text_color(tc().fg)
                .child(format!("{value:.0}")),
        )
        .child(
            pb(format!("{label} more"), cmd(value + step), cx)
                .w(px(24.))
                .justify_center()
                .child(icon("Plus")),
        )
}
fn px_rect(b: Bounds<Pixels>, size: (f32, f32), r: [f32; 4]) -> Bounds<Pixels> {
    let sx = f32::from(b.size.width) / size.0;
    let sy = f32::from(b.size.height) / size.1;
    Bounds::new(
        b.origin + point(px(r[0] * sx), px(r[1] * sy)),
        gpui::size(px((r[2] - r[0]) * sx), px((r[3] - r[1]) * sy)),
    )
}

impl Workspace {
    pub(super) fn picture_body(
        &mut self,
        [left, right]: [bool; 2],
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        self.refresh_native_find(cx);
        let mut stats = (0, 0);
        let mut read = false;
        if let Some(n) = self.tabs.get_mut(self.active).and_then(File::native)
            && let Model::Picture(p) = &mut n.model
        {
            if p.has_form() {
                stats = p.form_stats();
            }
            // Pages record where they are as they paint.
            p.view.bounds.clear();
            if self.find.is_none() {
                p.view.reading.matches.clear();
            }
            if let Some(pad) = &mut p.view.pad
                && pad.mode == crate::signatures::Mode::Type
                && let Some(name) = pad.name.clone()
            {
                let text = name.read(cx).value().to_string();
                pad.refresh_previews(&text);
            }
            read = p.view.reading.wanted && p.view.reading.task.is_none();
            p.view.reading.wanted = false;
            if let Some(pages) = &mut n.pages {
                pages.sync(p, if n.fit { 0. } else { n.zoom });
            }
        }
        // Find asked for a picture's words before they were read.
        if read && let Err(e) = self.read_picture(w, cx) {
            self.status = e.to_string();
        }
        // Pictures opened together show their set on the left.
        let set = left.then(|| self.image_set_sidebar(cx)).flatten();
        let tab = &self.tabs[self.active];
        crate::set_title(w, format!("{} — Writan", tab.title()));
        let File::Other(n) = tab else { unreachable!() };
        let Model::Picture(p) = &n.model else {
            unreachable!()
        };
        let pdf = p.pdf();
        let mut body = row().size_full();
        if pdf && left {
            body = body.child(self.pdf_navigator(cx));
        } else if let Some(set) = set {
            body = body.child(set);
        }
        let mut content = div().flex_1().min_h_0().overflow_hidden().relative();
        if let Some(pages) = &n.pages {
            content = content.child(pages.render(cx));
        } else {
            content = content.child(self.image_canvas(w, cx));
        }
        if let Some(bar) = &self.find {
            content = content.child(self.find_bar(bar, cx));
        }
        if let Some(menu) = self.page_menu(cx) {
            content = content.child(menu);
        }
        if p.view.pad.is_some() {
            content = content.child(self.signature_pad(cx));
        }
        let footer = if pdf {
            self.pdf_footer(cx)
        } else {
            self.image_footer(cx)
        }
        .when(self.in_focus_mode(), |f| {
            f.opacity(0.).hover(|s| s.opacity(1.))
        });
        let center = col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(content)
            .child(footer);
        let mut panel = col()
            .gap(px(8.))
            .p(px(8.))
            .w(px(272.))
            .h_full()
            .id("inspector")
            .overflow_y_scroll();
        if pdf {
            let mut parts = vec![
                ("annotate", self.annotate_section(cx).into_any_element()),
                ("sign", self.sign_section(cx).into_any_element()),
            ];
            if p.has_form() {
                parts.push(("form", self.form_section(stats, cx).into_any_element()));
            }
            parts.extend(self.page_sections(cx));
            panel = crate::ui::word_inspector::lay_out(
                panel,
                parts,
                &self.prefs.blocks("pdf"),
                &crate::ui::word_inspector::PDF_BLOCKS,
            );
        } else {
            panel = panel.children(self.image_sections(cx));
        }
        body.child(center).when(right, |b| b.child(panel))
    }

    /// What draws over one page and takes the mouse there.
    pub fn page_overlay(&mut self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity();
        let Some(File::Other(n)) = self.tabs.get_mut(self.active) else {
            return div().into_any_element();
        };
        let Some(p) = crate::typeset::viewed(&mut n.model) else {
            return div().into_any_element();
        };
        let Some(size) = p.page_size(index) else {
            return div().into_any_element();
        };
        let cursor = match p.view.tool {
            Tool::Select | Tool::Highlight => CursorStyle::IBeam,
            Tool::Draw | Tool::Sign => CursorStyle::Crosshair,
            Tool::Text => CursorStyle::IBeam,
            Tool::Image => CursorStyle::Arrow,
        };
        // Read the page's text now when something on it needs boxes.
        if p.selection
            .is_some_and(|s| s.on(index, usize::MAX).is_some())
            || !p.hits.is_empty()
        {
            p.page_text(index);
        }
        let mut layer = div()
            .absolute()
            .inset_0()
            .cursor(cursor)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |a, e: &MouseDownEvent, w, cx| {
                    cx.stop_propagation();
                    a.pdf_press(index, e.position, e.click_count, e.modifiers.shift, w, cx)
                }),
            )
            .on_mouse_move(cx.listener(|a, e: &MouseMoveEvent, w, cx| {
                if e.dragging() {
                    a.pdf_drag(e.position, e.modifiers.shift, w, cx)
                }
            }))
            .child(
                canvas(
                    |_, _, _| (),
                    move |b, _, w, cx| {
                        view.update(cx, |a, _| a.paint_page(index, b, w));
                    },
                )
                .size_full(),
            );
        let fraction = |r: [f32; 4]| {
            (
                relative(r[0] / size.0),
                relative(r[1] / size.1),
                relative((r[2] - r[0]) / size.0),
                relative((r[3] - r[1]) / size.1),
            )
        };
        let unit_now = p
            .view
            .bounds
            .iter()
            .find(|(i, _)| *i == index)
            .map_or(1.33, |(_, b)| f32::from(b.size.width) / size.0);
        if let Some(editor) = &p.view.editing
            && editor.page == index
        {
            let (l, t, w, h) = fraction(editor.field.rect);
            layer = layer.child(
                div()
                    .absolute()
                    .left(l)
                    .top(t)
                    .w(w)
                    .h(h)
                    .min_h(px(24.))
                    .min_w(px(60.))
                    .bg(tc().block)
                    .when(editor.field.font_size > 0., |e| {
                        e.text_size(px(editor.field.font_size * unit_now))
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(Input::new(&editor.input).h_full().appearance(false)),
            );
        }
        if let Some(draft) = &p.view.draft
            && draft.page == index
        {
            let size_pt = p.view.font_size;
            let (l, t, _, _) = fraction([
                draft.at[0],
                draft.at[1] - size_pt * 0.6,
                draft.at[0] + 1.,
                draft.at[1] + 1.,
            ]);
            layer = layer.child(
                div()
                    .absolute()
                    .left(l)
                    .top(t)
                    .min_w(px(160.))
                    .border_1()
                    .border_color(tc().accent)
                    .bg(rgba(0xffffffcc))
                    .text_color(rgb(p.view.ink))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        Textarea::new(&draft.input)
                            .h(px(size_pt * 3.))
                            .appearance(false),
                    ),
            );
        }
        if let Some((page, field)) = &p.view.choosing
            && *page == index
        {
            let (l, _, w, _) = fraction(field.rect);
            let top = relative(field.rect[3] / size.1);
            let mut list = col()
                .absolute()
                .left(l)
                .top(top)
                .min_w(w)
                .max_h(px(240.))
                .id("field-choices")
                .overflow_y_scroll()
                .bg(tc().raised)
                .shadow_lg()
                .rounded(px(8.))
                .p(px(4.))
                .text_size(px(13.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
            for (i, (_, label)) in field.options.iter().enumerate() {
                list = list.child(
                    pb(format!("Choice {i}"), PdfCmd::Choose(i), cx)
                        .px(px(8.))
                        .when(field.selected == Some(i), |e| e.text_color(tc().accent_ink))
                        .child(label.clone()),
                );
            }
            layer = layer.child(list);
        }
        layer.into_any_element()
    }

    // Selection, matches, fields, the picked annotation and drawing in
    // progress, over one page.
    fn paint_page(&mut self, index: usize, b: Bounds<Pixels>, w: &mut Window) {
        let Some(File::Other(n)) = self.tabs.get_mut(self.active) else {
            return;
        };
        let Some(p) = crate::typeset::viewed(&mut n.model) else {
            return;
        };
        p.view.bounds.retain(|(i, _)| *i != index);
        p.view.bounds.push((index, b));
        let Some(size) = p.page_size(index) else {
            return;
        };
        let unit = f32::from(b.size.width) / size.0;
        for (r, current) in p.hit_boxes(index) {
            let r = [r[0] - 1., r[1] - 1., r[2] + 1., r[3] + 1.];
            w.paint_quad(fill(
                px_rect(b, size, r),
                rgba(if current { 0xff8c008c } else { 0xffd60a66 }),
            ));
        }
        for r in p.selection_boxes(index) {
            w.paint_quad(fill(px_rect(b, size, r), rgba(0x438bff50)));
        }
        if p.view.show_fields && matches!(p.view.tool, Tool::Select | Tool::Highlight) {
            let annots = p.annotations(index);
            for field in p.fields(index).iter() {
                // A signed signature field shows the signature alone.
                if field.kind == FieldKind::Signature
                    && annots.iter().any(|a| {
                        matches!(a.grip, Grip::Movable { .. })
                            && crate::pdf_view::covers(a.rect, field.rect)
                    })
                {
                    continue;
                }
                let color = if field.kind == FieldKind::Signature {
                    0xffd60a44
                } else {
                    0x478aeb22
                };
                w.paint_quad(fill(px_rect(b, size, field.rect), rgba(color)));
            }
        }
        let dragged = Self::dragged_rect(p);
        if let Some((page, annot)) = &p.view.selected
            && *page == index
        {
            let r = match dragged {
                Some((page, r)) if page == index => r,
                _ => annot.rect,
            };
            let boxes = if annot.grip == Grip::Markup && !annot.boxes.is_empty() {
                annot.boxes.clone()
            } else {
                vec![r]
            };
            for r in boxes {
                w.paint_quad(outline(
                    px_rect(b, size, [r[0] - 2., r[1] - 2., r[2] + 2., r[3] + 2.]),
                    tc().accent,
                    BorderStyle::Dashed,
                ));
            }
            if matches!(
                annot.grip,
                Grip::Movable {
                    resizable: true,
                    ..
                }
            ) {
                let corner =
                    b.origin + point(px(r[2] * unit), px(r[3] * unit)) - point(px(4.), px(4.));
                w.paint_quad(fill(
                    Bounds::new(corner, gpui::size(px(8.), px(8.))),
                    tc().accent,
                ));
            }
        }
        let ink = p.view.ink;
        let width = p.view.thickness * unit;
        let mut strokes: Vec<&[[f32; 2]]> = vec![];
        if let Some(s) = &p.view.session
            && s.page == index
        {
            strokes.extend(s.strokes.iter().map(Vec::as_slice));
        }
        if let Some(Gesture::Draw { page, points }) = &p.view.gesture
            && *page == index
        {
            strokes.push(points);
        }
        for stroke in strokes {
            let Some(first) = stroke.first() else {
                continue;
            };
            let at = |pt: &[f32; 2]| b.origin + point(px(pt[0] * unit), px(pt[1] * unit));
            let mut line = PathBuilder::stroke(px(width.max(1.)));
            line.move_to(at(first));
            for pt in stroke.iter().skip(1) {
                line.line_to(at(pt));
            }
            if stroke.len() == 1 {
                line.line_to(at(first) + point(px(0.5), px(0.)));
            }
            if let Ok(path) = line.build() {
                w.paint_path(path, rgb(ink));
            }
        }
    }

    pub(super) fn annotate_section(&self, cx: &Context<Self>) -> Div {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return div();
        };
        let Model::Picture(p) = &n.model else {
            return div();
        };
        let tool = p.view.tool;
        let mut section = card("Annotate").child(
            row().gap(px(2.)).children(
                [
                    (Tool::Select, "MousePointer2", "Select text and annotations"),
                    (
                        Tool::Highlight,
                        "Highlighter",
                        "Select text to highlight it",
                    ),
                    (Tool::Text, "Type", "Click on a page to add text"),
                    (Tool::Draw, "PenLine", "Draw freehand on a page"),
                    (Tool::Image, "ImagePlus", "Place an image on a page"),
                ]
                .map(|(t, ico, tip)| ptool(tip, ico, PdfCmd::Tool(t), tool == t, cx)),
            ),
        );
        match tool {
            Tool::Highlight => {
                section = section.child(dots(
                    &annotation::HIGHLIGHT_COLORS,
                    p.view.highlight,
                    PdfCmd::HighlightColor,
                    cx,
                ))
            }
            Tool::Draw => {
                section = section
                    .child(dots(
                        &annotation::INK_COLORS,
                        p.view.ink,
                        PdfCmd::InkColor,
                        cx,
                    ))
                    .child(stepper(
                        "Thickness",
                        p.view.thickness,
                        1.,
                        PdfCmd::Thickness,
                        cx,
                    ))
            }
            Tool::Text => {
                section = section
                    .child(dots(
                        &annotation::INK_COLORS,
                        p.view.ink,
                        PdfCmd::InkColor,
                        cx,
                    ))
                    .child(stepper("Size", p.view.font_size, 2., PdfCmd::FontSize, cx))
            }
            _ => {}
        }
        if let Some(note) = p.warning() {
            section = section.child(
                div()
                    .px(px(8.))
                    .text_size(px(11.5))
                    .text_color(tc().fg_faint)
                    .child(note),
            );
        }
        section
    }

    pub(super) fn sign_section(&self, cx: &Context<Self>) -> Div {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return div();
        };
        let Model::Picture(p) = &n.model else {
            return div();
        };
        let signing = p.view.tool == Tool::Sign;
        let chosen = |c: &SignChoice| signing && p.view.sign.as_ref() == Some(c);
        let saved = crate::signatures::list();
        let mut section = card("Sign");
        for initials in [false, true] {
            let mut items = col().gap(px(4.));
            for s in saved.iter().filter(|s| s.initials == initials) {
                let choice = SignChoice::Saved(s.id.clone());
                let on = chosen(&choice);
                let picture = crate::signatures::picture(&s.id)
                    .map(|png| std::sync::Arc::new(Image::from_bytes(ImageFormat::Png, png)));
                items = items.child(
                    row()
                        .gap(px(4.))
                        .child(
                            pb(format!("Sign with {}", s.id), PdfCmd::Sign(choice), cx)
                                .flex_1()
                                .h(px(44.))
                                .px(px(6.))
                                .rounded(px(8.))
                                .border_1()
                                .border_color(if on { tc().accent } else { tc().line })
                                .when_some(picture, |e, image| {
                                    e.child(
                                        img(image)
                                            .h(px(36.))
                                            .max_w(px(180.))
                                            .object_fit(ObjectFit::Contain),
                                    )
                                }),
                        )
                        .child(
                            pb(
                                format!("Forget {}", s.id),
                                PdfCmd::ForgetSignature(s.id.clone()),
                                cx,
                            )
                            .w(px(24.))
                            .justify_center()
                            .child(icon("X").size(px(13.)))
                            .tooltip(|w, cx| {
                                gpui_component::tooltip::Tooltip::new("Forget").build(w, cx)
                            }),
                        ),
                );
            }
            let label = if initials {
                "Add initials"
            } else {
                "Add signature"
            };
            items =
                items.child(pact(label, "Plus", PdfCmd::NewSignature { initials }, cx).flex_none());
            section = section.child(items);
        }
        section.child(
            row().children(
                [
                    ("Date", "Calendar", SignChoice::Date),
                    ("Check", "Check", SignChoice::Check),
                    ("Cross", "X", SignChoice::Cross),
                ]
                .map(|(label, ico, choice)| {
                    let on = chosen(&choice);
                    pact(label, ico, PdfCmd::Sign(choice), cx)
                        .px(px(3.))
                        .gap(px(4.))
                        .when(on, |e| e.bg(tc().accent_soft).text_color(tc().accent_ink))
                }),
            ),
        )
    }

    pub(super) fn form_section(&self, (filled, total): (usize, usize), cx: &Context<Self>) -> Div {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return div();
        };
        let Model::Picture(p) = &n.model else {
            return div();
        };
        let show = p.view.show_fields;
        card(format!("Form · {filled} of {total} filled"))
            .child(pact("Next empty", "StepForward", PdfCmd::NextEmpty, cx).flex_none())
            .child(
                pact(
                    if show { "Hide fields" } else { "Show fields" },
                    "SquareDashed",
                    PdfCmd::ShowFields(!show),
                    cx,
                )
                .flex_none(),
            )
            .child(pact("Save flattened copy…", "Stamp", PdfCmd::Flatten, cx).flex_none())
    }

    fn signature_pad(&self, cx: &Context<Self>) -> AnyElement {
        use crate::signatures::{INKS, Mode, PAD_H, PAD_W};
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return div().into_any_element();
        };
        let Model::Picture(p) = &n.model else {
            return div().into_any_element();
        };
        let Some(pad) = &p.view.pad else {
            return div().into_any_element();
        };
        let view = cx.entity();
        let what = if pad.initials {
            "initials"
        } else {
            "signature"
        };
        let mode = pad.mode;
        let tabs = row().gap(px(4.)).children(
            [
                (Mode::Draw, "Draw"),
                (Mode::Type, "Type"),
                (Mode::Picture, "Picture"),
            ]
            .map(|(m, label)| {
                row()
                    .id(label)
                    .px(px(10.))
                    .h(px(28.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .when(m == mode, |e| {
                        e.bg(tc().accent_soft).text_color(tc().accent_ink)
                    })
                    .child(label)
                    .on_click(cx.listener(move |a, _, w, cx| {
                        a.pad_update(w, cx, |pad| pad.mode = m);
                        // Typing starts in the name box.
                        if let Some(File::Other(n)) = a.tabs.get(a.active)
                            && let Model::Picture(p) = &n.model
                            && let Some(name) = p.view.pad.as_ref().and_then(|pad| pad.name.clone())
                            && m == Mode::Type
                        {
                            name.focus_handle(cx).focus(w, cx);
                        }
                    }))
            }),
        );
        let area = div()
            .w(px(PAD_W * 0.75))
            .h(px(PAD_H * 0.75))
            .rounded(px(8.))
            .border_1()
            .border_color(tc().line)
            .bg(tc().block)
            .relative()
            .cursor(CursorStyle::Crosshair)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|a, e: &MouseDownEvent, w, cx| {
                    cx.stop_propagation();
                    let at = e.position;
                    a.pad_update(w, cx, |pad| {
                        if pad.mode == Mode::Draw {
                            let p = pad_point(pad, at);
                            pad.strokes.push(vec![p]);
                            pad.drawing = true;
                        }
                    })
                }),
            )
            .on_mouse_move(cx.listener(|a, e: &MouseMoveEvent, w, cx| {
                let at = e.position;
                if e.dragging() {
                    a.pad_update(w, cx, |pad| {
                        if pad.drawing {
                            let p = pad_point(pad, at);
                            if let Some(s) = pad.strokes.last_mut() {
                                s.push(p)
                            }
                        }
                    })
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|a, _, w, cx| a.pad_update(w, cx, |pad| pad.drawing = false)),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |b, _, w, cx| {
                        view.update(cx, |a, _| {
                            let Some(File::Other(n)) = a.tabs.get_mut(a.active) else {
                                return;
                            };
                            let Model::Picture(p) = &mut n.model else {
                                return;
                            };
                            let Some(pad) = &mut p.view.pad else { return };
                            pad.bounds = b;
                            if pad.mode != Mode::Draw {
                                return;
                            }
                            let k = f32::from(b.size.width) / PAD_W;
                            for stroke in &pad.strokes {
                                let Some(first) = stroke.first() else {
                                    continue;
                                };
                                let at =
                                    |q: &[f32; 2]| b.origin + point(px(q[0] * k), px(q[1] * k));
                                let mut line = PathBuilder::stroke(px(3.2 * k));
                                line.move_to(at(first));
                                for q in stroke.iter().skip(1) {
                                    line.line_to(at(q));
                                }
                                if stroke.len() == 1 {
                                    line.line_to(at(first) + point(px(0.5), px(0.)));
                                }
                                if let Ok(path) = line.build() {
                                    w.paint_path(path, rgb(pad.ink));
                                }
                            }
                        })
                    },
                )
                .size_full(),
            )
            .when(mode == Mode::Type, |e| {
                let preview = pad
                    .previews
                    .as_ref()
                    .and_then(|p| p.2.get(pad.style).cloned());
                e.child(
                    div()
                        .absolute()
                        .inset_0()
                        .p(px(16.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .children(preview.map(|image| {
                            img(image)
                                .max_w_full()
                                .max_h_full()
                                .object_fit(ObjectFit::Contain)
                        })),
                )
            })
            .when(mode == Mode::Picture, |e| {
                let preview = pad.picture.as_ref().and_then(|pic| {
                    let mut pic = pic.clone();
                    if pad.knock_out {
                        crate::signatures::knock_out(&mut pic);
                    }
                    crate::image_edit::encode(&pic, image::ImageFormat::Png).ok()
                });
                e.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .children(preview.map(|png| {
                            img(std::sync::Arc::new(Image::from_bytes(
                                ImageFormat::Png,
                                png,
                            )))
                            .max_w_full()
                            .max_h_full()
                            .object_fit(ObjectFit::Contain)
                        })),
                )
            });
        let inks = row().gap(px(6.)).children(INKS.iter().map(|&c| {
            div()
                .id(SharedString::from(format!("Ink {c:06X}")))
                .size(px(20.))
                .rounded_full()
                .cursor_pointer()
                .bg(rgb(c))
                .border_2()
                .border_color(if c == pad.ink { tc().accent } else { tc().line })
                .on_click(cx.listener(move |a, _, w, cx| a.pad_update(w, cx, |pad| pad.ink = c)))
        }));
        let tools = match mode {
            Mode::Draw => row().gap(px(10.)).child(inks).child(spacer()).child(
                row()
                    .id("pad-clear")
                    .px(px(10.))
                    .h(px(28.))
                    .cursor_pointer()
                    .child("Clear")
                    .on_click(
                        cx.listener(|a, _, w, cx| a.pad_update(w, cx, |pad| pad.strokes.clear())),
                    ),
            ),
            Mode::Type => {
                let previews = pad
                    .previews
                    .as_ref()
                    .map(|p| p.2.clone())
                    .unwrap_or_default();
                col()
                    .gap(px(8.))
                    .when_some(pad.name.as_ref(), |c, name| c.child(Input::new(name)))
                    .child(
                        row().gap(px(6.)).children(
                            crate::signatures::SCRIPTS
                                .iter()
                                .enumerate()
                                .map(|(i, (label, _))| {
                                    let on = i == pad.style;
                                    row()
                                        .id(SharedString::from(format!("Style {label}")))
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .h(px(44.))
                                        .px(px(6.))
                                        .justify_center()
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(if on { tc().accent } else { tc().line })
                                        .cursor_pointer()
                                        .child(match previews.get(i) {
                                            Some(image) => img(image.clone())
                                                .h(px(34.))
                                                .max_w_full()
                                                .object_fit(ObjectFit::Contain)
                                                .into_any_element(),
                                            None => div().child(*label).into_any_element(),
                                        })
                                        .on_click(cx.listener(move |a, _, w, cx| {
                                            a.pad_update(w, cx, |pad| pad.style = i)
                                        }))
                                }),
                        ),
                    )
                    .child(inks)
            }
            Mode::Picture => row()
                .gap(px(10.))
                .child(
                    row()
                        .id("pad-choose")
                        .px(px(10.))
                        .h(px(28.))
                        .rounded(px(7.))
                        .bg(tc().field)
                        .cursor_pointer()
                        .child("Choose picture…")
                        .on_click(cx.listener(|a, _, w, cx| a.pad_choose_picture(w, cx))),
                )
                .child(
                    row()
                        .id("pad-paper")
                        .gap(px(6.))
                        .cursor_pointer()
                        .child(icon(if pad.knock_out {
                            "SquareCheck"
                        } else {
                            "Square"
                        }))
                        .child("Remove the paper")
                        .on_click(cx.listener(|a, _, w, cx| {
                            a.pad_update(w, cx, |pad| pad.knock_out = !pad.knock_out)
                        })),
                ),
        };
        let ready = pad.ready();
        let dialog = col()
            .w(px(PAD_W * 0.75 + 32.))
            .p(px(16.))
            .gap(px(12.))
            .rounded(px(12.))
            .bg(tc().raised)
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                row()
                    .child(
                        div()
                            .text_size(px(15.))
                            .text_color(tc().fg)
                            .child(format!("New {what}")),
                    )
                    .child(spacer())
                    .child(tabs),
            )
            .child(area)
            .child(tools)
            .child(
                row()
                    .justify_end()
                    .gap(px(10.))
                    .child(
                        row()
                            .id("pad-cancel")
                            .px(px(12.))
                            .h(px(30.))
                            .cursor_pointer()
                            .child("Cancel")
                            .on_click(cx.listener(|a, _, w, cx| a.pdf_cmd(PdfCmd::Escape, w, cx))),
                    )
                    .child(
                        row()
                            .id("pad-save")
                            .px(px(12.))
                            .h(px(30.))
                            .rounded(px(7.))
                            .bg(if ready { tc().accent } else { tc().press })
                            .text_color(tc().accent_fg)
                            .cursor_pointer()
                            .child("Save")
                            .on_click(cx.listener(|a, _, w, cx| a.pad_save(w, cx))),
                    ),
            );
        div()
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(40.))
            .bg(tc().scrim)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(dialog)
            .into_any_element()
    }

    fn pad_update(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut crate::signatures::Pad),
    ) {
        if let Some(File::Other(n)) = self.tabs.get_mut(self.active)
            && let Model::Picture(p) = &mut n.model
            && let Some(pad) = &mut p.view.pad
        {
            f(pad);
        }
        self.redraw(w, cx)
    }
    fn pad_choose_picture(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let _ = self.pick_files(w, cx, |a, paths, _, _| {
            let Some(path) = paths.first() else { return };
            match std::fs::read(path)
                .map_err(anyhow::Error::from)
                .and_then(|b| crate::signatures::read_picture(&b))
            {
                Ok(picture) => {
                    if let Some(File::Other(n)) = a.tabs.get_mut(a.active)
                        && let Model::Picture(p) = &mut n.model
                        && let Some(pad) = &mut p.view.pad
                    {
                        pad.picture = Some(picture);
                    }
                }
                Err(_) => a.status = "That picture couldn't be read".into(),
            }
        });
    }
    fn pad_save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let result: anyhow::Result<()> = (|| {
            let Some(File::Other(n)) = self.tabs.get_mut(self.active) else {
                return Ok(());
            };
            let Model::Picture(p) = &mut n.model else {
                return Ok(());
            };
            let Some(pad) = &p.view.pad else {
                return Ok(());
            };
            if !pad.ready() {
                return Ok(());
            }
            let (png, width, height) = pad.render()?;
            let saved = crate::signatures::add(pad.initials, png, width, height)?;
            crate::pdf_view::pad_saved(p, saved)
        })();
        if let Err(e) = result {
            self.status = e.to_string();
        }
        self.focus_editor(w, cx);
        self.redraw(w, cx)
    }

    // The picture editor.

    fn image_canvas(&self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return div().into_any_element();
        };
        let Model::Picture(p) = &n.model else {
            return div().into_any_element();
        };
        let view = cx.entity();
        let (width, height) = p.dimensions;
        let zoom = p.view.image_zoom;
        let picture = div()
            .relative()
            .flex_none()
            .when_else(
                zoom.is_none(),
                // Fitting never enlarges a picture past its own size, as on main.
                |e| {
                    e.size_full()
                        .max_w(px(width as f32))
                        .max_h(px(height as f32))
                },
                |e| {
                    let z = zoom.unwrap_or(1.);
                    e.w(px(width as f32 * z)).h(px(height as f32 * z))
                },
            )
            .child(
                img(p.image.for_display(w, cx))
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Contain),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .cursor(if p.view.image_tool == ImageTool::Pan {
                        CursorStyle::OpenHand
                    } else {
                        CursorStyle::Crosshair
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|a, e: &MouseDownEvent, w, cx| {
                            cx.stop_propagation();
                            a.image_press(e.position, e.click_count, w, cx)
                        }),
                    )
                    .on_mouse_move(cx.listener(|a, e: &MouseMoveEvent, w, cx| {
                        if e.dragging() {
                            a.image_drag(e.position, e.modifiers.shift, w, cx)
                        }
                    }))
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |b, _, w, cx| {
                                view.update(cx, |a, cx| {
                                    // The zoom in the status bar follows the drawn size.
                                    if a.paint_picture(b, w) {
                                        cx.notify()
                                    }
                                })
                            },
                        )
                        .size_full(),
                    ),
            );
        div()
            .size_full()
            .id("picture")
            .overflow_scroll()
            .track_scroll(&p.view.image_scroll)
            .flex()
            .bg(tc().field_hover)
            .on_scroll(cx.listener(|a, e: &ScrollEvent, w, cx| {
                if e.modifiers.control || e.modifiers.platform {
                    let dy = f32::from(e.delta.pixel_delta(px(32.)).y);
                    let zoom = if dy < 0. { Zoom::In } else { Zoom::Out };
                    a.pdf_cmd(PdfCmd::ImageZoom(zoom), w, cx);
                    cx.stop_propagation();
                }
            }))
            .child(picture.mx_auto().my_auto())
            .into_any_element()
    }

    // The picture's drawn area, marks in progress and the crop selection.
    fn paint_picture(&mut self, b: Bounds<Pixels>, w: &mut Window) -> bool {
        let Some(File::Other(n)) = self.tabs.get_mut(self.active) else {
            return false;
        };
        let Model::Picture(p) = &mut n.model else {
            return false;
        };
        let (width, height) = (p.dimensions.0 as f32, p.dimensions.1 as f32);
        if width <= 0. || height <= 0. {
            return false;
        }
        let scale = (f32::from(b.size.width) / width).min(f32::from(b.size.height) / height);
        let shown = Bounds::centered_at(
            b.center(),
            gpui::size(px(width * scale), px(height * scale)),
        );
        let moved = p.view.image_bounds.size != shown.size;
        p.view.image_bounds = shown;
        let at = |q: [f32; 2]| shown.origin + point(px(q[0] * scale), px(q[1] * scale));
        if let Some(Gesture::Mark { tool, points }) = &p.view.gesture
            && let Some(edit) = crate::pdf_view::mark_edit(p, *tool, points)
        {
            use crate::image_edit::ImageEdit;
            let (color, width, path): (u32, f32, Vec<[f32; 2]>) = match &edit {
                ImageEdit::Stroke {
                    color,
                    width,
                    points,
                    ..
                } => (*color, *width, points.clone()),
                ImageEdit::Line {
                    color,
                    width,
                    from,
                    to,
                    ..
                } => (*color, *width, vec![*from, *to]),
                ImageEdit::Box { color, width, rect } => (
                    *color,
                    *width,
                    vec![
                        [rect[0], rect[1]],
                        [rect[2], rect[1]],
                        [rect[2], rect[3]],
                        [rect[0], rect[3]],
                        [rect[0], rect[1]],
                    ],
                ),
                _ => (0, 0., vec![]),
            };
            if let Some(first) = path.first() {
                let mut line = PathBuilder::stroke(px((width * scale).max(1.)));
                line.move_to(at(*first));
                for q in path.iter().skip(1) {
                    line.line_to(at(*q));
                }
                if let Ok(built) = line.build() {
                    let alpha = if *tool == ImageTool::Highlight {
                        0x61
                    } else {
                        0xff
                    };
                    w.paint_path(built, rgba((color << 8) | alpha));
                }
            }
        }
        // Find's matches over the picture: the current one orange, others yellow.
        let pad = 1.5 / scale.max(1e-3);
        for (i, boxes) in p.view.reading.matches.iter().enumerate() {
            let color = if i == p.view.reading.current {
                rgba(0xff8c008c)
            } else {
                rgba(0xffd60a66)
            };
            for b in boxes {
                w.paint_quad(fill(
                    Bounds::from_corners(
                        at([b[0] - pad, b[1] - pad]),
                        at([b[2] + pad, b[3] + pad]),
                    ),
                    color,
                ));
            }
        }
        if let Some([l, t, r, bot]) = p.view.crop {
            let dim = rgba(0x00000073);
            let full = shown;
            let sel = Bounds::from_corners(at([l, t]), at([r, bot]));
            for part in [
                Bounds::from_corners(full.origin, point(full.right(), sel.top())),
                Bounds::from_corners(point(full.left(), sel.bottom()), full.bottom_right()),
                Bounds::from_corners(
                    point(full.left(), sel.top()),
                    point(sel.left(), sel.bottom()),
                ),
                Bounds::from_corners(
                    point(sel.right(), sel.top()),
                    point(full.right(), sel.bottom()),
                ),
            ] {
                w.paint_quad(fill(part, dim));
            }
            w.paint_quad(outline(sel, white(), BorderStyle::Dashed));
        }
        moved
    }

    fn image_footer(&self, cx: &Context<Self>) -> Div {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return row();
        };
        let Model::Picture(p) = &n.model else {
            return row();
        };
        let (width, height) = p.dimensions;
        let scale = p.view.image_zoom.unwrap_or_else(|| Self::image_scale(p));
        row()
            .h(px(32.))
            .px(px(12.))
            .text_size(px(12.))
            .text_color(tc().fg_faint)
            .child(format!(
                "{width} × {height} · {} · {:.0}%",
                p.format().to_uppercase(),
                scale * 100.
            ))
            .child(spacer())
            .child(
                ptool("Undo", "Undo2", PdfCmd::Act(Action::Undo), false, cx)
                    .flex_none()
                    .w(px(28.)),
            )
            .child(
                ptool("Redo", "Redo2", PdfCmd::Act(Action::Redo), false, cx)
                    .flex_none()
                    .w(px(28.)),
            )
            .child(
                ptool("Zoom out", "Minus", PdfCmd::ImageZoom(Zoom::Out), false, cx)
                    .flex_none()
                    .w(px(28.)),
            )
            .child(
                pb("Fit picture", PdfCmd::ImageZoom(Zoom::Page), cx)
                    .px(px(6.))
                    .child(if p.view.image_zoom.is_none() {
                        "Fit".to_string()
                    } else {
                        format!("{:.0}%", scale * 100.)
                    }),
            )
            .child(
                ptool("Zoom in", "Plus", PdfCmd::ImageZoom(Zoom::In), false, cx)
                    .flex_none()
                    .w(px(28.)),
            )
    }

    fn image_sections(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return vec![];
        };
        let Model::Picture(p) = &n.model else {
            return vec![];
        };
        // Lossy WebP would come back as a much bigger lossless file, so it
        // gets a copy to edit, as on main.
        let editable =
            crate::picture::writable(p.format()) && !matches!(p.format(), "gif" | "ico" | "webp");
        let tool = p.view.image_tool;
        let mut sections = vec![];
        if editable {
            let mut tools = card("Mark up").child(
                row().gap(px(2.)).children(
                    ImageTool::ALL
                        .map(|(t, ico, tip)| ptool(tip, ico, PdfCmd::ImageTool(t), t == tool, cx)),
                ),
            );
            if let Some(i) = match tool {
                ImageTool::Highlight => Some(0),
                ImageTool::Pen => Some(1),
                ImageTool::Line => Some(2),
                ImageTool::Arrow => Some(3),
                ImageTool::Box => Some(4),
                _ => None,
            } {
                let colors = crate::image_edit::COLORS.map(|c| c.0);
                tools = tools.child(dots(&colors, p.view.colors[i], PdfCmd::MarkColor, cx));
            }
            if p.view.crop.is_some() {
                tools = tools.child(
                    row()
                        .gap(px(4.))
                        .child(pact("Crop", "Crop", PdfCmd::Crop, cx))
                        .child(pact("Cancel", "X", PdfCmd::CancelCrop, cx)),
                );
            }
            sections.push(tools.into_any_element());
            sections.push(
                card("Picture")
                    .child(
                        row()
                            .child(ptool(
                                "Turn left",
                                "RotateCcw",
                                PdfCmd::Act(Action::Rotate(-90)),
                                false,
                                cx,
                            ))
                            .child(ptool(
                                "Turn right",
                                "RotateCw",
                                PdfCmd::Act(Action::Rotate(90)),
                                false,
                                cx,
                            ))
                            .child(ptool(
                                "Flip horizontal",
                                "FlipHorizontal",
                                PdfCmd::Act(Action::Flip(true)),
                                false,
                                cx,
                            ))
                            .child(ptool(
                                "Flip vertical",
                                "FlipVertical",
                                PdfCmd::Act(Action::Flip(false)),
                                false,
                                cx,
                            )),
                    )
                    .into_any_element(),
            );
        } else {
            let photo = matches!(p.format(), "heic" | "heif" | "webp" | "avif");
            sections.push(
                card("Picture")
                    .child(
                        pact(
                            if photo {
                                "Edit a JPEG copy"
                            } else {
                                "Edit a PNG copy"
                            },
                            "Pencil",
                            PdfCmd::EditCopy,
                            cx,
                        )
                        .flex_none(),
                    )
                    .into_any_element(),
            );
        }
        let reading = &p.view.reading;
        sections.push(
            card("Share")
                .child(
                    pact(
                        if p.view.crop.is_some() {
                            "Copy the selection"
                        } else {
                            "Copy picture"
                        },
                        "Copy",
                        PdfCmd::CopyPicture,
                        cx,
                    )
                    .flex_none(),
                )
                .child(
                    pact(
                        "Save a copy as PNG…",
                        "Download",
                        PdfCmd::SaveCopy("png"),
                        cx,
                    )
                    .flex_none(),
                )
                .child(
                    pact(
                        "Save a copy as JPEG…",
                        "Download",
                        PdfCmd::SaveCopy("jpg"),
                        cx,
                    )
                    .flex_none(),
                )
                .child(pact("Recognize text", "Search", PdfCmd::ShowText, cx).flex_none())
                .child(
                    button("Print", cx)
                        .px(px(6.))
                        .gap(px(6.))
                        .child(icon("Printer").size(px(15.)))
                        .child("Print…"),
                )
                .into_any_element(),
        );
        if reading.panel {
            let geometry = p.geometry();
            let text = reading.current(&geometry).map(|r| r.text());
            let busy = reading.task.is_some();
            let mut panel = card("Recognized text");
            if !reading.status.is_empty() {
                panel = panel.child(
                    div()
                        .px(px(8.))
                        .text_color(tc().fg_faint)
                        .child(reading.status.clone()),
                );
            }
            if let Some(text) = text.filter(|t| !t.is_empty()) {
                panel = panel
                    .child(
                        div()
                            .id("recognized-text")
                            .max_h(px(220.))
                            .overflow_y_scroll()
                            .mx(px(6.))
                            .p(px(8.))
                            .rounded(px(8.))
                            .bg(tc().field)
                            .text_size(px(12.5))
                            .text_color(tc().fg)
                            .child(text),
                    )
                    .when(!busy, |c| {
                        c.child(pact("Copy text", "Copy", PdfCmd::CopyText, cx).flex_none())
                            .child(
                                pact("Copy Markdown", "Copy", PdfCmd::CopyMarkdown, cx).flex_none(),
                            )
                            .child(
                                pact("Save as DOCX…", "FileText", PdfCmd::SaveDocx, cx).flex_none(),
                            )
                            .child(
                                pact(
                                    "Save as searchable PDF…",
                                    "Download",
                                    PdfCmd::SearchablePdf,
                                    cx,
                                )
                                .flex_none(),
                            )
                    });
            }
            panel = panel.child(
                pact(
                    if busy { "Cancel" } else { "Close" },
                    "X",
                    PdfCmd::CloseText,
                    cx,
                )
                .flex_none(),
            );
            sections.push(panel.into_any_element());
        }
        if let Some(back) = &p.view.return_to {
            sections.insert(
                0,
                card(format!("Picture from {}", back.label))
                    .child(
                        row()
                            .gap(px(4.))
                            .child(
                                pb("Done", PdfCmd::ReturnPicture, cx)
                                    .flex_1()
                                    .justify_center()
                                    .bg(tc().accent)
                                    .text_color(tc().accent_fg)
                                    .child("Done"),
                            )
                            .child(pact("Cancel", "X", PdfCmd::CancelPicture, cx)),
                    )
                    .into_any_element(),
            );
        }
        sections
    }
}

fn pad_point(pad: &crate::signatures::Pad, at: Point<Pixels>) -> [f32; 2] {
    let b = pad.bounds;
    let k = crate::signatures::PAD_W / f32::from(b.size.width).max(1.);
    let p = at - b.origin;
    [
        (f32::from(p.x) * k).clamp(0., crate::signatures::PAD_W),
        (f32::from(p.y) * k).clamp(0., crate::signatures::PAD_H),
    ]
}
