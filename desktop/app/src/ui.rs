#[path = "native_ui.rs"]
mod native_ui;
#[path = "palette.rs"]
pub mod palette;
#[path = "shortcuts.rs"]
mod shortcuts;
// Geometry and colors follow src/styles/app.css and the Word inspector.
use super::*;
use icons::icon;
use office_engine::pos::{Pos, Selection};
const MUTED: u32 = 0x8b8b93;
const SECONDARY: u32 = 0x66666d;
const PANEL: u32 = 0xf7f7f7;
const FIELD: u32 = 0xf1f1f2;
const BLUE: u32 = 0x2f66d8;
const INK: u32 = 0x18181a;

fn row() -> Div {
    div().flex().flex_row().items_center().flex_none()
}
fn col() -> Div {
    div().flex().flex_col().flex_none()
}
fn spacer() -> Div {
    div().flex_1()
}
fn card(title: impl Into<SharedString>) -> Div {
    let title = title.into();
    col()
        .bg(white())
        .rounded(px(11.))
        .px(px(6.))
        .pb(px(8.))
        .gap(px(6.))
        .child(
            row()
                .h(px(30.))
                .pt(px(6.))
                .pl(px(6.))
                .text_size(px(12.))
                .text_color(rgb(MUTED))
                .child(title),
        )
}
// Same color stops as the custom color swatch in blocks.css. Reuse the
// monochrome atlas used by the other icons, tinting one sector at a time.
fn color_wheel() -> Div {
    let mut wheel = div().relative().size(px(16.));
    for (i, color) in [
        0xf2555a, 0xf9914c, 0xffc83d, 0x9ecb65, 0x3ecf8e, 0x46aec7, 0x4f8cff, 0x7c8cff, 0xa98bff,
        0xce70ad,
    ]
    .into_iter()
    .enumerate()
    {
        let angle = i * 36;
        let sector = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><path transform="rotate({angle} 16 16)" d="M16 16L15 0A16 16 0 0 1 26 3.51Z"/></svg>"#
        );
        wheel = wheel.child(
            svg()
                .absolute()
                .inset_0()
                .size_full()
                .data(sector.as_bytes())
                .text_color(rgb(color)),
        );
    }
    wheel
}

fn logo(size: f32) -> Div {
    let mut mark = div().relative().size(px(size));
    for (d, c) in [
        ("M45 56 H67 L93 148 H71 Z", 0x7faaff),
        ("M133 56 H155 L129 148 H107 Z", 0x2f66d8),
        (
            "M71 148 L89 88 H111 L129 148 H107 L100 124.7 L93 148 Z",
            PANEL,
        ),
        ("M71 148 L89 88 H100 V124.7 L93 148 Z", 0x4f8cff),
        ("M100 88 H111 L129 148 H107 L100 124.7 Z", 0x3b74ea),
    ] {
        mark=mark.child(svg().absolute().inset_0().size_full().data(format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="120" viewBox="40 42 120 120"><path d="{d}" stroke="black" stroke-linejoin="round" stroke-width="4"/></svg>"#).as_bytes()).text_color(rgb(c)));
    }
    mark
}
type Button = Stateful<Div>;
fn button(cmd: impl Into<String>, cx: &Context<Workspace>) -> Button {
    let cmd = cmd.into();
    row()
        .id(SharedString::from(cmd.clone()))
        .h(px(28.))
        .rounded(px(7.))
        .cursor_pointer()
        .text_color(rgb(SECONDARY))
        .hover(|s| s.bg(rgba(0x0000000d)).text_color(rgb(INK)))
        .on_click(cx.listener(move |a, _, w, cx| a.action(&cmd, w, cx)))
}
fn tool(cmd: &'static str, name: &'static str, cx: &Context<Workspace>) -> Button {
    button(cmd, cx)
        .justify_center()
        .w(px(28.))
        .child(icon(name))
}
fn field(cmd: &'static str, label: impl Into<SharedString>, cx: &Context<Workspace>) -> Button {
    button(cmd, cx)
        .h(px(30.))
        .bg(rgb(FIELD))
        .text_color(rgb(INK))
        .px(px(11.))
        .justify_between()
        .child(label.into())
        .child(icon("ChevronDown").size(px(14.)).text_color(rgb(MUTED)))
}
fn tools(items: &[(&'static str, bool)], cx: &Context<Workspace>) -> Div {
    row().gap(px(2.)).children(items.iter().map(|&(name, on)| {
        button(name, cx)
            .justify_center()
            .flex_1()
            .child(icon(name).text_color(rgb(if on { BLUE } else { SECONDARY })))
            .when(on, |e| e.bg(rgb(0xe9f0ff)).text_color(rgb(BLUE)))
    }))
}
fn item(cmd: &'static str, name: &'static str, cx: &Context<Workspace>) -> Button {
    button(cmd, cx)
        .flex_1()
        .px(px(7.))
        .gap(px(8.))
        .child(icon(name).text_color(rgb(MUTED)))
        .child(cmd)
}
impl Workspace {
    pub fn visible(&self, width: Pixels) -> [bool; 2] {
        let width_px = f32::from(width);
        let [l, r] = self.prefs.panels;
        if width_px >= 560. + if l { 236. } else { 0. } + if r { 272. } else { 0. } {
            return self.prefs.panels;
        }
        if let Some((i, w)) = self.requested
            && self.prefs.panels[i]
            && width >= w
        {
            return [i == 0, i == 1];
        }
        if r && width_px >= 832. {
            [false, true]
        } else {
            [l && width_px >= 796., false]
        }
    }
    fn header(&self, w: &Window, cx: &Context<Self>) -> Div {
        let mut bar = row().h(px(42.)).px(px(8.)).gap(px(2.));
        if cfg!(target_os = "macos") {
            bar = bar.pl(px(84.))
        } else if w.viewport_size().width < px(600.) {
            bar = bar.child(tool("File", "Menu", cx))
        } else {
            for name in ["File", "View", "Help"] {
                bar = bar.child(button(name, cx).px(px(8.)).child(name))
            }
        }
        let home = self.active >= self.tabs.len();
        bar = bar.child(
            button("Home", cx)
                .mx(px(10.))
                .w(px(40.))
                .mt(px(8.))
                .h(px(34.))
                .justify_center()
                .when(home, |s| {
                    s.bg(rgb(PANEL)).rounded_t(px(10.)).rounded_b(px(0.))
                })
                .child(logo(16.)),
        );
        let mut tabs = row()
            .id("strip")
            .track_scroll(&self.strip)
            .flex_shrink(1.)
            .min_w_0()
            .overflow_x_scroll()
            .gap(px(2.))
            .pt(px(8.));
        for (i, t) in self.tabs.iter().enumerate() {
            let active = i == self.active;
            tabs = tabs.child(
                row()
                    .id(("tab", i))
                    .group("tab")
                    .h(px(34.))
                    .rounded_t(px(10.))
                    .pl(px(10.))
                    .pr(px(5.))
                    .gap(px(8.))
                    .cursor_pointer()
                    .when(active, |s| s.bg(rgb(PANEL)))
                    .when(!active, |s| {
                        s.text_color(rgb(SECONDARY))
                            .hover(|s| s.bg(rgba(0x00000008)))
                    })
                    .on_click(cx.listener(move |a, _, w, cx| {
                        if !a.busy {
                            a.activate(i, w, cx)
                        }
                    }))
                    .child(icon(t.icon()).text_color(rgb(SECONDARY)))
                    .child(div().max_w(px(170.)).truncate().child(t.title()))
                    .child(
                        row()
                            .id(("close", i))
                            .when(!active && !t.dirty(cx), |e| {
                                e.opacity(0.).group_hover("tab", |s| s.opacity(1.))
                            })
                            .size(px(18.))
                            .justify_center()
                            .text_color(rgb(MUTED))
                            .rounded(px(5.))
                            .hover(|s| s.bg(rgba(0x0000000e)))
                            .on_click(cx.listener(move |a, _, w, cx| {
                                cx.stop_propagation();
                                if !a.busy {
                                    a.activate(i, w, cx);
                                    a.action("Close", w, cx)
                                }
                            }))
                            .when_else(
                                t.dirty(cx),
                                |e| e.child("•"),
                                |e| e.child(icon("X").size(px(12.))),
                            ),
                    ),
            );
        }
        bar = bar
            .child(tabs)
            .child(tool("New", "Plus", cx).ml(px(10.)).text_color(rgb(MUTED)))
            .child(
                spacer()
                    .h_full()
                    .on_mouse_down(MouseButton::Left, |ev, w, _| {
                        if ev.click_count == 2 {
                            w.titlebar_double_click()
                        } else {
                            w.start_window_move()
                        }
                    }),
            );
        if !home {
            bar = bar.child(tool("Save", "Save", cx).text_color(rgb(MUTED)))
        }
        bar = bar.child(
            tool("About", "CircleArrowUp", cx)
                .text_color(rgb(MUTED))
                .mx(px(4.)),
        );
        if !home {
            if matches!(&self.tabs[self.active], File::Word(_))
                || matches!(&self.tabs[self.active],File::Other(n) if matches!(n.model,Model::Sheet(_)|Model::Slides(_)))
            {
                bar = bar.child(
                    button("Share", cx)
                        .bg(rgba(0x0000000c))
                        .text_color(rgb(INK))
                        .px(px(11.))
                        .mr(px(10.))
                        .child(self.tabs[self.active].sharing_label()),
                );
            }
            for (i, n) in ["PanelLeft", "PanelRight"].into_iter().enumerate() {
                bar = bar.child(
                    tool(n, n, cx).when(self.visible(w.viewport_size().width)[i], |s| {
                        s.text_color(rgb(INK))
                    }),
                );
            }
        }
        if !cfg!(target_os = "macos") {
            for (cmd, n) in [("Minimize", "Minus"), ("Maximize", "Square"), ("Quit", "X")] {
                bar = bar.child(tool(cmd, n, cx).w(px(31.)));
            }
        }
        bar
    }
    fn outline(&self, t: &Tab, cx: &Context<Self>) -> impl IntoElement {
        let headings = t.doc.outline();
        let mut body = card("Outline").gap(px(3.)).pb(px(9.));
        if headings.is_empty() {
            body = body.child(
                row()
                    .h(px(28.))
                    .pl(px(8.))
                    .text_size(px(12.))
                    .text_color(rgb(MUTED))
                    .child("No headings"),
            )
        }
        for (i, (label, level, path)) in headings.into_iter().enumerate() {
            body = body.child(
                row()
                    .id(("heading", i))
                    .h(px(28.))
                    .pl(px(8. + level as f32 * 10.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(FIELD)))
                    .child(div().truncate().child(label))
                    .on_click(cx.listener(move |a, _, w, cx| {
                        let Some(t) = a.tabs.get_mut(a.active).and_then(File::word_mut) else {
                            return;
                        };
                        t.doc.exit_header_footer();
                        t.doc
                            .set_selection(Selection::caret(Pos::new(path.clone(), 0)));
                        t.goto(&mut Host(w.text_system().clone()));
                        a.focus.focus(w, cx);
                        cx.notify()
                    })),
            );
        }
        col()
            .id("outline")
            .w(px(236.))
            .h_full()
            .overflow_y_scroll()
            .p(px(8.))
            .pr(px(0.))
            .child(body)
    }
    fn footer(&self, t: &Tab, cx: &Context<Self>) -> Div {
        let count = t.doc.page_count();
        let words = t.summary().words;
        let sep = || div().w(px(1.)).h(px(14.)).mx(px(6.)).bg(rgba(0x00000012));
        row()
            .h(px(32.))
            .pl(px(16.))
            .pr(px(6.))
            .text_size(px(12.))
            .text_color(rgb(MUTED))
            .child(format!("{count} page{}", if count == 1 { "" } else { "s" }))
            .child(
                div()
                    .ml(px(16.))
                    .child(format!("{words} word{}", if words == 1 { "" } else { "s" })),
            )
            .child(spacer())
            .child(
                tool("Undo", "Undo2", cx)
                    .w(px(24.))
                    .when(!t.doc.can_undo(), |s| s.opacity(0.3)),
            )
            .child(
                tool("Redo", "Redo2", cx)
                    .w(px(24.))
                    .when(!t.doc.can_redo(), |s| s.opacity(0.3)),
            )
            .child(sep())
            .child(div().px(px(9.)).text_color(rgb(SECONDARY)).child(format!(
                "{} / {}",
                t.page + 1,
                count
            )))
            .child(sep())
            .child(tool("Minus", "Minus", cx))
            .child(
                button("Fit", cx)
                    .justify_center()
                    .w(px(40.))
                    .child(format!("{:.0}%", 100. * t.zoom)),
            )
            .child(tool("Plus", "Plus", cx))
    }
    fn inspector(&self, t: &Tab, cx: &Context<Self>) -> impl IntoElement {
        let v = &t.doc;
        let s = v.state();
        let mut stack = col()
            .id("inspector")
            .w(px(272.))
            .h_full()
            .overflow_y_scroll()
            .py(px(8.))
            .pr(px(8.))
            .gap(px(8.));
        if let Some(h) = s.header_footer {
            stack = stack.child(
                card(if h == "footer" { "Footer" } else { "Header" })
                    .child(
                        row()
                            .child(item("Page number", "FileText", cx))
                            .child(item("Remove", "Trash2", cx)),
                    )
                    .child(button("Done", cx).child("Done")),
            );
        }
        if s.table.is_some() {
            let mut table = card("Table");
            for labels in [
                ["Row above", "Row below", "Delete row"],
                ["Column left", "Column right", "Delete column"],
                ["All", "Outside", "None"],
            ] {
                table = table.child(row().children(labels.into_iter().map(|l| {
                    button(l, cx)
                        .flex_1()
                        .justify_center()
                        .text_size(px(11.))
                        .child(l)
                })));
            }
            stack = stack.child(table.child(item("Delete table", "Trash2", cx)));
        }
        if let Some(img) = s.image {
            stack = stack.child(
                card("Image")
                    .child(
                        row()
                            .gap(px(6.))
                            .child(
                                field(
                                    "Image width",
                                    format!("W  {:.2}", img.width_emu as f64 / 914400.),
                                    cx,
                                )
                                .flex_1(),
                            )
                            .child(
                                field(
                                    "Image height",
                                    format!("H  {:.2}", img.height_emu as f64 / 914400.),
                                    cx,
                                )
                                .flex_1(),
                            ),
                    )
                    .child(button("Reset size", cx).child("Reset size")),
            );
        }
        let style = v
            .style_options()
            .into_iter()
            .find(|o| Some(&o.style_id) == s.style.as_ref())
            .map(|o| o.name)
            .unwrap_or_else(|| "Normal".into());
        let mut colors = row().h(px(30.)).px(px(6.)).gap(px(8.));
        for hex in ["000000", "203864", "305496", "548235", "C00000", "808080"] {
            colors = colors.child(
                button(format!("Color {hex}"), cx)
                    .size(px(16.))
                    .rounded_full()
                    .bg(rgb(u32::from_str_radix(hex, 16).unwrap()))
                    .when(s.color.as_deref() == Some(hex), |e| {
                        e.border_1().border_color(rgb(BLUE))
                    }),
            );
        }
        colors = colors
            .child(
                button("Custom color", cx)
                    .size(px(16.))
                    .rounded_full()
                    .child(color_wheel()),
            )
            .child(spacer())
            .child(tool("Highlight", "Highlighter", cx).w(px(18.)));
        let text = card("Text")
            .child(field("Style", style, cx))
            .child(
                row()
                    .gap(px(4.))
                    .child(field("Font", s.font.unwrap_or_else(|| "Calibri".into()), cx).flex_1())
                    .child(
                        button("Size", cx)
                            .bg(rgb(FIELD))
                            .text_color(rgb(INK))
                            .h(px(30.))
                            .w(px(56.))
                            .justify_center()
                            .child(format!("{}", s.size.unwrap_or(22) as f32 / 2.)),
                    ),
            )
            .child(tools(
                &[
                    ("Bold", s.bold),
                    ("Italic", s.italic),
                    ("Underline", s.underline),
                    ("Strikethrough", s.strike),
                    ("Superscript", s.superscript),
                    ("Subscript", s.subscript),
                    ("RemoveFormatting", false),
                ],
                cx,
            ))
            .child(colors);
        let align = s.align.unwrap_or("left");
        let para = card("Paragraph")
            .child(tools(
                &[
                    ("AlignLeft", align == "left"),
                    ("AlignCenter", align == "center"),
                    ("AlignRight", align == "right"),
                    ("AlignJustify", align == "justify"),
                    ("PilcrowRight", !s.rtl),
                    ("PilcrowLeft", s.rtl),
                ],
                cx,
            ))
            .child(tools(
                &[
                    ("List", s.list.as_deref() == Some("bullet")),
                    ("ListOrdered", s.list.as_deref() == Some("numbered")),
                    ("IndentDecrease", false),
                    ("IndentIncrease", false),
                ],
                cx,
            ))
            .child(
                button("Spacing", cx)
                    .h(px(30.))
                    .bg(rgb(FIELD))
                    .px(px(11.))
                    .gap(px(8.))
                    .text_color(rgb(MUTED))
                    .text_size(px(12.))
                    .child("Line spacing")
                    .child(
                        div().text_color(rgb(INK)).text_size(px(13.)).child(
                            s.line_spacing
                                .map(|n| n.to_string())
                                .unwrap_or_else(|| "From style".into()),
                        ),
                    )
                    .child(spacer())
                    .child(icon("ChevronDown")),
            );
        let mut insert = card("Insert").pt(px(2.)).gap(px(4.5));
        for ((a, i), (b, j)) in [
            (("Table", "Table"), ("Image", "Image")),
            (("Link", "Link"), ("Equation", "Sigma")),
            (("Header", "PanelTop"), ("Footer", "PanelBottom")),
            (
                ("Page break", "SeparatorHorizontal"),
                ("Excel", "FileSpreadsheet"),
            ),
        ] {
            insert = insert.child(
                row()
                    .child(
                        item(a, i, cx).when(a == "Link" && !s.has_selection, |s| s.opacity(0.35)),
                    )
                    .child(item(b, j, cx)),
            );
        }
        stack = stack.child(text).child(para).child(insert);
        let mut comments = col()
            .bg(white())
            .rounded(px(11.))
            .p(px(6.))
            .gap(px(4.))
            .child(
                row()
                    .pl(px(6.))
                    .text_size(px(12.))
                    .text_color(rgb(MUTED))
                    .child("Comments")
                    .child(spacer())
                    .child(
                        tool("Comment", "MessageSquarePlus", cx)
                            .when(!s.has_selection, |s| s.opacity(0.35)),
                    ),
            )
            .child(
                button("Track", cx)
                    .px(px(8.))
                    .justify_between()
                    .child("Track changes")
                    .child(
                        row()
                            .w(px(28.))
                            .h(px(16.))
                            .px(px(2.))
                            .rounded_full()
                            .bg(rgb(0xededed))
                            .when(v.tracking(), |r| r.justify_end().bg(rgb(BLUE)))
                            .child(div().size(px(12.)).rounded_full().bg(if v.tracking() {
                                rgb(0xffffff)
                            } else {
                                rgb(SECONDARY)
                            })),
                    ),
            );
        if let Some(word) = office_word::word(&v.doc) {
            for c in &word.comments {
                comments = comments.child(
                    row()
                        .child(div().flex_1().child(format!("{}   {}", c.author, c.text())))
                        .child(
                            button(format!("Delete comment {}", c.id), cx).child(icon("Trash2")),
                        ),
                );
            }
        }
        let summary = t.summary();
        let revisions = &summary.revisions;
        if !revisions.is_empty() {
            comments = comments
                .child(
                    button("Show markup", cx)
                        .px(px(8.))
                        .justify_between()
                        .child("Show markup")
                        .when(s.markup, |e| e.child(icon("Check"))),
                )
                .child(
                    row()
                        .gap(px(4.))
                        .children(["Accept all", "Reject all"].map(|name| {
                            button(name, cx)
                                .flex_1()
                                .bg(rgb(FIELD))
                                .justify_center()
                                .child(name)
                        })),
                );
        }
        for (i, r) in revisions.iter().enumerate() {
            comments = comments.child(
                row()
                    .child(
                        button(format!("Revision {i}"), cx)
                            .flex_1()
                            .overflow_hidden()
                            .child(format!("{} {:?}", r.author, r.kind)),
                    )
                    .child(button(format!("Accept {i}"), cx).child(icon("Check")))
                    .child(button(format!("Reject {i}"), cx).child(icon("X"))),
            );
        }
        let section = |label: &'static str, cmd: &'static str, open: bool| {
            col()
                .p(px(6.))
                .bg(white())
                .rounded(px(11.))
                .gap(px(4.))
                .child(
                    button(cmd, cx)
                        .h(px(26.))
                        .pl(px(6.))
                        .gap(px(4.))
                        .text_color(rgb(MUTED))
                        .text_size(px(12.))
                        .child(label)
                        .child(
                            icon(if open { "ChevronDown" } else { "ChevronRight" }).size(px(12.)),
                        ),
                )
        };
        stack =
            stack
                .child(comments)
                .child(section("Linked Excel", "Links", self.excel_open).when(
                    self.excel_open,
                    |e| {
                        e.child(
                            button("Excel", cx)
                                .child(format!("{} linked items", v.linked_tags().len())),
                        )
                    },
                ));
        let mut page = section("Page", "Page", self.page_open);
        if self.page_open {
            let setup = v.page_setup_state();
            let m = setup.margins_twips;
            let name = match setup.page_width_twips.min(setup.page_height_twips) {
                12240 if setup.page_width_twips.max(setup.page_height_twips) == 20160 => "Legal",
                16836..=16840 => "A3",
                12240 => "Letter",
                11900..=11915 => "A4",
                _ => "Custom",
            };
            page = page
                .gap(px(8.))
                .child(field("Paper", name, cx))
                .child(
                    row()
                        .h(px(30.))
                        .rounded(px(7.))
                        .bg(rgb(FIELD))
                        .p(px(2.))
                        .children(["Portrait", "Landscape"].map(|n| {
                            button(n, cx)
                                .h(px(26.))
                                .justify_center()
                                .flex_1()
                                .when(setup.orientation.eq_ignore_ascii_case(n), |e| {
                                    e.bg(rgb(0xe3eaf7)).text_color(rgb(BLUE))
                                })
                                .child(n)
                        })),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(MUTED))
                        .child("Margins, inches"),
                );
            for pair in [
                [("T", m.top), ("B", m.bottom)],
                [("L", m.left), ("R", m.right)],
            ] {
                page = page.child(row().gap(px(8.)).children(pair.map(|(label, n)| {
                    button(label, cx)
                        .flex_1()
                        .h(px(30.))
                        .px(px(11.))
                        .bg(rgb(FIELD))
                        .gap(px(9.))
                        .child(label)
                        .child(
                            div()
                                .text_color(rgb(INK))
                                .child(format!("{}", (n as f64 / 14.4).round() / 100.)),
                        )
                })));
            }
        }
        let mut check = card("Check");
        match &t.check {
            None => {
                check = check.child(
                    button("Check layout", cx)
                        .justify_center()
                        .bg(rgb(FIELD))
                        .child("Check layout"),
                )
            }
            Some((_, list)) if list.is_empty() => {
                check = check.child(
                    div()
                        .px(px(6.))
                        .text_color(rgb(MUTED))
                        .child("No problems found"),
                )
            }
            Some((_, list)) => {
                for (i, problem) in list.iter().enumerate() {
                    check = check.child(
                        button(format!("Problem {i}"), cx)
                            .h_auto()
                            .p(px(6.))
                            .child(div().flex_1().child(problem.label.clone())),
                    );
                    if let Some(label) = problem.button() {
                        check = check.child(
                            button(format!("Fix {i}"), cx)
                                .justify_center()
                                .bg(rgb(FIELD))
                                .child(label),
                        );
                    }
                }
            }
        }
        stack
            .child(page)
            .child(check)
            .child(
                section("File", "Path", self.file_open).when(self.file_open, |e| {
                    e.child(
                        t.path
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| "Not saved yet".into()),
                    )
                }),
            )
    }
    fn home(&self, cx: &Context<Self>) -> Div {
        col()
            .flex_1()
            .items_center()
            .pt(px(72.))
            .child(
                row()
                    .size(px(44.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgba(0x00000012))
                    .justify_center()
                    .child(logo(30.)),
            )
            .child(
                row()
                    .mt(px(26.))
                    .w(relative(0.85))
                    .max_w(px(640.))
                    .h(px(46.))
                    .px(px(10.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgba(0x00000012))
                    .bg(rgb(0xececec))
                    .child(
                        button("Command palette", cx)
                            .flex_1()
                            .gap(px(10.))
                            .text_color(rgb(MUTED))
                            .child(icon("Search"))
                            .child("Search files and commands")
                            .child(spacer())
                            .child(
                                shortcuts::hint(&self.prefs.shortcuts, "Command palette")
                                    .unwrap_or_default(),
                            ),
                    )
                    .child(tool("Browse", "FolderOpen", cx)),
            )
            .child(
                row()
                    .mt(px(16.))
                    .gap(px(8.))
                    .flex_wrap()
                    .justify_center()
                    .children(
                        [
                            ("Document", "FileText"),
                            ("Presentation", "Presentation"),
                            ("Workbook", "FileSpreadsheet"),
                            ("Markdown", "FileCode"),
                            ("Plain text", "NotepadText"),
                        ]
                        .into_iter()
                        .map(|(label, icon)| item(label, icon, cx).flex_none()),
                    ),
            )
            .child(
                col()
                    .mt(px(56.))
                    .max_w(px(900.))
                    .w(relative(0.8))
                    .gap(px(10.))
                    .text_color(rgb(MUTED))
                    .child("Recent")
                    .when(self.prefs.recent.is_empty(), |e| {
                        e.child(
                            row()
                                .justify_center()
                                .h(px(100.))
                                .rounded(px(12.))
                                .border_1()
                                .border_color(rgba(0x00000012))
                                .child("Files and folders you open show up here."),
                        )
                    })
                    .children(self.prefs.recent.iter().enumerate().map(|(i, p)| {
                        button(format!("Recent {i}"), cx).child(p.display().to_string())
                    })),
            )
    }
    fn popover(&self, cx: &Context<Self>) -> Div {
        let layer = div().absolute().inset_0().occlude().on_mouse_down(
            MouseButton::Left,
            cx.listener(|a, _, w, cx| {
                a.dialog = None;
                a.menu.clear();
                a.focus.focus(w, cx);
                cx.notify()
            }),
        );
        let body = col()
            .rounded(px(10.))
            .bg(white())
            .shadow_lg()
            .p(px(8.))
            .gap(px(4.))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        if self.menu == "Keyboard shortcuts" {
            return layer
                .flex()
                .justify_center()
                .items_center()
                .bg(rgba(0x00000020))
                .child(self.shortcuts(body, cx));
        }
        if let Some((name, input, second)) = &self.dialog {
            let field = name
                .strip_prefix("PDF field ")
                .and_then(|s| s.parse::<usize>().ok())
                .and_then(|i| {
                    let File::Other(n) = self.tabs.get(self.active)? else {
                        return None;
                    };
                    let Model::Picture(p) = &n.model else {
                        return None;
                    };
                    p.fields.get(i)
                });
            let mut dialog = body
                .w(px(320.))
                .gap(px(10.))
                .p(px(14.))
                .child(field.map_or_else(|| name.clone(), |f| f.label.clone()))
                .child(Input::new(input));
            if let Some(field) = field
                && !field.choices.is_empty()
            {
                let mut options = col()
                    .max_h(px(200.))
                    .id("field-options")
                    .overflow_y_scroll();
                for (index, value) in field.choices.iter().enumerate() {
                    let value = value.clone();
                    let input = input.clone();
                    options = options.child(
                        row()
                            .id(("option", index))
                            .cursor_pointer()
                            .px(px(6.))
                            .h(px(26.))
                            .hover(|e| e.bg(rgb(FIELD)))
                            .child(value.clone())
                            .on_click(cx.listener(move |app, _, w, cx| {
                                input.update(cx, |s, cx| s.set_value(value.clone(), w, cx));
                                app.apply_dialog(w, cx)
                            })),
                    );
                }
                dialog = dialog.child(options);
            }
            if let Some(input) = second {
                dialog = dialog.child(Input::new(input))
            }
            return layer
                .flex()
                .justify_center()
                .items_center()
                .bg(rgba(0x00000020))
                .child(
                    dialog.child(
                        row()
                            .justify_end()
                            .gap(px(10.))
                            .child(button("Cancel", cx).px(px(10.)).child("Cancel"))
                            .child(
                                button("Apply", cx)
                                    .px(px(10.))
                                    .bg(rgb(BLUE))
                                    .text_color(white())
                                    .child("Apply"),
                            ),
                    ),
                );
        }
        let (x, y, items): (f32, f32, &[&str]) = match self.menu.as_str() {
            "New" => (
                160.,
                38.,
                &[
                    "Document",
                    "Presentation",
                    "Workbook",
                    "Markdown",
                    "Plain text",
                    "Open",
                ],
            ),
            "Convert File…" => (
                8.,
                38.,
                &[
                    "Word (.docx)",
                    "Excel (.xlsx)",
                    "PowerPoint (.pptx)",
                    "CSV (.csv)",
                    "Markdown (.md)",
                    "Plain text (.txt)",
                ],
            ),
            "Computers" => (12., 38., &[]),
            "Share" => (
                -1.,
                38.,
                &[
                    "Share this file",
                    "Share on this network",
                    "Join shared file…",
                ],
            ),
            "Connecting" => (-1., 38., &["Stop sharing"]),
            "Hosting" => (-1., 38., &["Copy join code", "Stop sharing"]),
            "Guest" => (-1., 38., &["Leave session"]),
            "Shape" => (
                -1.,
                96.,
                &[
                    "Rectangle",
                    "Rounded rectangle",
                    "Ellipse",
                    "Triangle",
                    "Diamond",
                    "Arrow",
                    "Star",
                    "Heart",
                    "Hexagon",
                    "Line",
                ],
            ),
            "Transition" => (
                -1.,
                252.,
                &[
                    "None",
                    "Fade",
                    "Push",
                    "Wipe",
                    "Split",
                    "Cover",
                    "Uncover",
                    "Cut transition",
                    "Dissolve",
                    "Zoom",
                    "Blinds",
                    "Checker",
                    "Circle",
                    "Comb",
                    "Diamond transition",
                    "Plus transition",
                    "Random",
                    "Wedge",
                    "Wheel",
                    "Duration (s)",
                    "Advance after (s)",
                ],
            ),
            "Theme" | "Layout" | "Slide checks" => (-1., 135., &[]),
            "Borders" => (
                -1.,
                245.,
                &[
                    "All borders",
                    "Outside borders",
                    "Bottom border",
                    "No borders",
                ],
            ),
            "Conditional formatting" => (
                -1.,
                120.,
                &[
                    "Greater than",
                    "Less than",
                    "Equal to",
                    "Between",
                    "Text contains",
                    "Duplicate values",
                    "Unique values",
                    "Above average",
                    "Below average",
                    "Color scale",
                    "Data bars",
                    "Formula rule",
                ],
            ),
            "Data validation" => (
                -1.,
                180.,
                &[
                    "List of values",
                    "Whole numbers",
                    "Decimal numbers",
                    "Date range",
                    "Text length",
                    "Custom formula",
                    "Clear validation",
                ],
            ),
            "Updates" => (8., 38., &["Download update"]),
            "File" => (
                8.,
                38.,
                &[
                    "New",
                    "Duplicate tab",
                    "Open",
                    "Open folder",
                    "Computers",
                    "Join shared file…",
                    "Close folder",
                    "Save",
                    "Save As",
                    "Convert File…",
                    "Export PDF",
                    "Export text",
                    "Copy as Markdown",
                    "Export Markdown",
                    "Bundle open files to PDF",
                    "Version history",
                    "Reload",
                    "Reveal",
                    "Reopen",
                    "Settings",
                    "Close",
                ],
            ),
            "View" => (
                48.,
                38.,
                &[
                    "Toggle Folder",
                    "Outline",
                    "Inspector",
                    "Check spelling",
                    "Find",
                    "Replace",
                    "Fit",
                    "Full screen",
                ],
            ),
            "Help" => (92., 38., &["About"]),
            "Font" => (
                -1.,
                153.,
                &[
                    "Calibri",
                    "Cambria",
                    "Arial",
                    "Times New Roman",
                    "Courier New",
                    "Georgia",
                    "Verdana",
                    "Custom font",
                ],
            ),
            "Spacing" => (-1., 370., &["1", "1.15", "1.5", "2", "2.5", "3"]),
            "Paper" => (-1., 280., &["A4", "Letter", "A3", "Legal"]),
            "Highlight" => (
                -1.,
                218.,
                &["yellow", "green", "cyan", "magenta", "blue", "red", "none"],
            ),
            "Table" => (-1., 250., &["2 × 2", "3 × 3", "4 × 4", "Custom table"]),
            _ => (-1., 118., &[]),
        };
        let mut list = body
            .absolute()
            .w(px(226.))
            .max_h(relative(0.46))
            .when_else(x < 0., |s| s.right(px(30.)), |s| s.left(px(x)))
            .top(px(y))
            .id("list")
            .overflow_y_scroll();
        if self.menu == "Computers" {
            list = list
                .left(px(12.))
                .top(px(38.))
                .w(px(365.))
                .max_h(relative(0.8));
            for (index, entry) in self.computers.entries.iter().enumerate() {
                list = list.child(
                    button(format!("Computer action {index}"), cx)
                        .px(px(10.))
                        .min_h(px(32.))
                        .child(div().truncate().child(entry.label.clone())),
                );
            }
        }
        if self.menu == "Excel" {
            list=list.child("Link a selection from an open workbook. The document will include the workbook path.").children(self.excel_menu().into_iter().map(|(cmd,label)|button(cmd,cx).min_h(px(34.)).child(label)));
        }
        if self.menu == "Settings" {
            list = list
                .left(px(8.))
                .top(px(38.))
                .child(button("Keyboard shortcuts", cx).child("Keyboard shortcuts…"))
                .child(button("Toggle history", cx).child(if self.prefs.history {
                    "✓ Keep version history"
                } else {
                    "Keep version history"
                }))
                .child(button("Check for updates", cx).child("Check for Updates…"))
                .child(button("Default application", cx).child("Default app for this file type…"))
                .child(button("Clear recent", cx).child("Clear recent files"))
                .children(
                    ["Icon dark", "Icon light", "Icon blue"]
                        .map(|label| button(label, cx).child(label)),
                )
                .when(cfg!(target_os = "macos"), |d| {
                    d.child(button("Install CLI", cx).child("Install Command Line Tool…"))
                });
        }
        if self.menu == "Spelling" {
            list = list
                .left(px(48.))
                .top(px(38.))
                .w(px(260.))
                .child(self.review.word.clone());
            for (i, by) in self.review.suggestions.iter().take(8).enumerate() {
                list = list.child(
                    button(format!("Correct {i}"), cx)
                        .px(px(8.))
                        .child(by.clone()),
                );
            }
            list = list
                .child(button("Ignore word", cx).child("Ignore word"))
                .child(button("Learn word", cx).child("Add to dictionary"));
        }
        if self.menu == "Version history" {
            list = list
                .left(px(8.))
                .top(px(38.))
                .w(px(320.))
                .child("Restore a copy")
                .when(self.versions.is_empty(), |e| {
                    e.child("No saved versions yet")
                });
            for v in &self.versions {
                let date = time::OffsetDateTime::from_unix_timestamp((v.time / 1000) as i64)
                    .map(|dt| format!("{} {:02}:{:02} UTC", dt.date(), dt.hour(), dt.minute()))
                    .unwrap_or_default();
                list = list.child(button(format!("Restore {}", v.id), cx).child(format!(
                    "{date} · {} · {} KB",
                    v.label.as_deref().unwrap_or(&v.source),
                    v.size.div_ceil(1024)
                )));
            }
        }
        if self.menu == "Style"
            && let Some(t) = self.tabs.get(self.active).and_then(File::word)
        {
            for opt in t.doc.style_options() {
                list = list.child(
                    button(format!("Style {}", opt.style_id), cx)
                        .px(px(10.))
                        .child(opt.name),
                )
            }
        }
        if self.menu == "Conditional formatting"
            && let Some(File::Other(n)) = self.tabs.get(self.active)
            && let Model::Sheet(s) = &n.model
        {
            for rule in s.conditional_rules(s.selection().sheet) {
                let text = format!("{} · {}", rule.spec.range, rule.spec.kind);
                list = list
                    .child(div().p(px(6.)).child(text))
                    .child(button(format!("Delete rule {}", rule.id), cx).child("Delete rule"));
            }
        }
        if let Some(File::Other(n)) = self.tabs.get(self.active)
            && let Model::Slides(v) = &n.model
        {
            match self.menu.as_str() {
                "Theme" => {
                    if v.can_apply_theme() {
                        for name in office_slides::view::SlidesView::theme_names() {
                            list = list
                                .child(button(format!("Theme {name}"), cx).px(px(8.)).child(name));
                        }
                    } else {
                        list = list.child("Theme changes are unavailable while sharing.")
                    }
                }
                "Layout" => {
                    for info in v.layout_infos() {
                        list = list.child(
                            button(format!("Layout {}", info.path), cx)
                                .px(px(8.))
                                .child(info.name),
                        );
                    }
                }
                "Slide checks" => {
                    list = list.w(px(325.));
                    if self.slide_checks.is_empty() {
                        list = list.child("No slide layout issues found.")
                    }
                    for (index, (slide, _, description)) in self.slide_checks.iter().enumerate() {
                        list = list.child(
                            button(format!("Show issue {index}"), cx)
                                .min_h(px(46.))
                                .child(format!("Slide {} · {description}", slide + 1)),
                        );
                    }
                }
                _ => {}
            }
        }
        for &name in items {
            let cmd = if matches!(
                self.menu.as_str(),
                "Borders" | "Conditional formatting" | "Data validation" | "Shape" | "Transition"
            ) {
                name.to_owned()
            } else {
                format!("{}:{name}", self.menu)
            };
            list = list.child(button(cmd, cx).px(px(10.)).child(name))
        }
        if matches!(self.menu.as_str(), "Hosting" | "Guest")
            && let Some(tab) = self.tabs.get(self.active)
        {
            list = list.w(px(305.));
            for lost in tab.lost_edits().as_array().into_iter().flatten() {
                let Some(id) = lost["id"].as_u64() else {
                    continue;
                };
                let what = lost["what"].as_str().unwrap_or("edit");
                let text = lost["text"]
                    .as_str()
                    .or_else(|| lost["sheet"].as_str())
                    .unwrap_or_default();
                list = list.child(
                    div()
                        .p(px(6.))
                        .child(format!("Conflicting {what} · {text}")),
                );
                if lost["restore"] == true {
                    list = list
                        .child(button(format!("Restore change {id}"), cx).child("Restore change"));
                }
                list = list.child(button(format!("Dismiss change {id}"), cx).child("Dismiss"));
            }
            for line in tab.share_summary() {
                list = list.child(div().px(px(8.)).py(px(4.)).child(line))
            }
        }
        layer.child(list)
    }
}
impl Render for Workspace {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(file) = self.tabs.get_mut(self.active)
            && let Err(e) = file.flush_share()
        {
            file.detach_share();
            self.status = format!("Sharing stopped. Local edits kept · {e}");
        }
        self.schedule_recovery(cx);
        if let Some(show) = &self.presentation {
            return self.stage(show, w, cx);
        }
        let width = w.viewport_size().width;
        let [l, r] = self.visible(width);
        let mut body = row()
            .flex_1()
            .min_h_0()
            .mx(px(8.))
            .mb(px(8.))
            .rounded(px(14.))
            .bg(rgb(PANEL))
            .overflow_hidden();
        if let Some(folder) = self.folder.as_ref().filter(|f| f.visible) {
            let mut pane = col()
                .w(px(212.))
                .h_full()
                .p(px(8.))
                .id("folder")
                .overflow_y_scroll()
                .child(
                    row()
                        .child(
                            div().flex_1().truncate().child(
                                folder
                                    .path
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .into_owned(),
                            ),
                        )
                        .child(tool("Close folder", "X", cx)),
                );
            for (i, (path, dir)) in folder.entries.iter().enumerate() {
                let label = if Some(path.as_path()) == folder.path.parent() {
                    "..".to_owned()
                } else {
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                };
                let path = path.clone();
                pane = pane.child(
                    row()
                        .id(("folder-entry", i))
                        .h(px(28.))
                        .gap(px(6.))
                        .px(px(6.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|s| s.bg(white()))
                        .child(icon(if *dir { "FolderOpen" } else { "FileText" }))
                        .child(div().truncate().child(label))
                        .on_click(
                            cx.listener(move |app, _, w, cx| app.open(vec![path.clone()], w, cx)),
                        ),
                );
            }
            body = body.child(pane);
        }
        if let Some(File::Other(_)) = self.tabs.get(self.active) {
            body = body.child(self.native_body([l, r], w, cx));
        } else if let Some(t) = self.tabs.get_mut(self.active).and_then(File::word_mut) {
            w.set_window_title(&format!("{} — Writan", t.title()));
            if let Some(bar) = &mut self.find
                && bar.matches.revision != t.doc.revision()
            {
                bar.matches.run(
                    &mut t.doc,
                    &bar.query.read(cx).value(),
                    "",
                    find::Step::Refresh,
                );
            }
            t.doc.layout(&mut Host(w.text_system().clone()));
            if office_math::font_wanted() && !office_math::has_font() {
                office_math::set_font(crate::paint::math_font());
                t.doc.fonts_changed();
                t.doc.layout(&mut Host(w.text_system().clone()));
            }
            if r && t
                .check
                .as_ref()
                .is_some_and(|(rev, _)| *rev != t.doc.revision())
            {
                t.check_layout(w);
            }
            let sizes = t.doc.page_sizes();
            if t.fit {
                let available = f32::from(width) as f64
                    - 64.
                    - if cfg!(windows) { 17. } else { 0. }
                    - if l { 236. } else { 0. }
                    - if r { 272. } else { 0. };
                t.zoom = (available / sizes.iter().map(|s| s.0).fold(1., f64::max)).clamp(0.25, 1.);
                t.left = 0.;
            }
            let mut start = 24. / t.zoom;
            let mut page = 0;
            for (i, (_, h)) in sizes.iter().enumerate() {
                if start + h >= t.scroll + f32::from(self.bounds.size.height) as f64 / 2. / t.zoom {
                    page = i;
                    break;
                }
                start += h + 16. / t.zoom;
            }
            t.page = page;
            let t = self.tabs[self.active].word().unwrap();
            if l {
                body = body.child(self.outline(t, cx))
            }
            body = body.child(
                col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .overflow_hidden()
                            .relative()
                            .child(self.editor(cx))
                            .when_some(self.find.as_ref(), |d, bar| {
                                d.child(self.find_bar(bar, cx))
                            }),
                    )
                    .child(self.footer(t, cx)),
            );
            if r {
                body = body.child(self.inspector(t, cx))
            }
        } else {
            w.set_window_title("Writan");
            body = body.child(self.home(cx).h_full());
        }
        col()
            .size_full()
            .relative()
            .bg(rgb(0xececec))
            .text_color(rgb(INK))
            .font_family("Inter")
            .text_size(px(13.))
            .line_height(px(18.))
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, command: &menus::Command, w, cx| {
                if this.dialog.is_none() {
                    this.action(command.0, w, cx);
                }
            }))
            .capture_key_down(cx.listener(Self::palette_key))
            .on_key_down(cx.listener(Self::key))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|a, _, w, cx| {
                    a.dragging = false;
                    if let Some(t) = a.tabs.get_mut(a.active).and_then(File::word_mut)
                        && t.release()
                    {
                        a.redraw(w, cx)
                    }
                    a.finish_gesture(w, cx)
                }),
            )
            .child(self.header(w, cx))
            .child(body)
            .when(!self.menu.is_empty() || self.dialog.is_some(), |e| {
                e.child(self.popover(cx))
            })
            .when(!self.status.is_empty(), |e| {
                e.child(
                    row()
                        .absolute()
                        .bottom(px(50.))
                        .left(px(32.))
                        .max_w(relative(0.85))
                        .rounded(px(9.))
                        .shadow_lg()
                        .bg(white())
                        .p(px(10.))
                        .child(self.status.clone())
                        .child(tool("Dismiss", "X", cx)),
                )
            })
            .when_some(self.palette.as_ref(), |d, p| {
                d.child(self.palette_layer(p, w, cx))
            })
    }
}
impl Workspace {
    fn find_bar(&self, bar: &find::FindBar, cx: &Context<Self>) -> Div {
        use find::Step;
        let count = if bar.query.read(cx).value().is_empty() {
            String::new()
        } else if bar.matches.count == 0 {
            "No results".into()
        } else {
            format!("{} of {}", bar.matches.index + 1, bar.matches.count)
        };
        let item = |id: &'static str| {
            row()
                .id(id)
                .h(px(24.))
                .justify_center()
                .rounded(px(6.))
                .text_color(rgb(SECONDARY))
        };
        let control =
            |id: &'static str| item(id).cursor_pointer().hover(|s| s.bg(rgba(0x0000000d)));
        let step = |id: &'static str, action: Step| {
            if bar.matches.count == 0 {
                item(id).opacity(0.4)
            } else {
                control(id)
                    .on_click(cx.listener(move |this, _, w, cx| this.find_step(action, w, cx)))
            }
        };
        let arrow = if bar.expanded {
            "ChevronDown"
        } else {
            "ChevronRight"
        };
        col()
            .absolute()
            .top(px(12.))
            .right(px(16.))
            .occlude()
            .rounded(px(12.))
            .shadow_lg()
            .bg(white())
            .p(px(4.))
            .pl(px(6.))
            .gap(px(2.))
            .child(
                row()
                    .gap(px(4.))
                    .child(
                        control("toggle-replace")
                            .w(px(24.))
                            .child(icon(arrow).size(px(14.)))
                            .on_click(cx.listener(|this, _, w, cx| {
                                if let Some(bar) = &mut this.find {
                                    bar.expanded = !bar.expanded;
                                    bar.query.focus_handle(cx).focus(w, cx);
                                    cx.notify()
                                }
                            })),
                    )
                    .child(
                        div()
                            .w(px(200.))
                            .child(Input::new(&bar.query).appearance(false).h(px(24.))),
                    )
                    .child(
                        div()
                            .min_w(px(48.))
                            .pr(px(4.))
                            .text_size(px(12.))
                            .text_right()
                            .text_color(rgb(MUTED))
                            .child(count),
                    )
                    .child(
                        step("previous-match", Step::Previous)
                            .w(px(24.))
                            .child(icon("ChevronUp").size(px(14.))),
                    )
                    .child(
                        step("next-match", Step::Next)
                            .w(px(24.))
                            .child(icon("ChevronDown").size(px(14.))),
                    )
                    .child(
                        control("close-find")
                            .w(px(24.))
                            .child(icon("X").size(px(14.)))
                            .on_click(cx.listener(|this, _, w, cx| this.close_find(w, cx))),
                    ),
            )
            .when(bar.expanded, |d| {
                d.child(
                    row()
                        .gap(px(4.))
                        .pl(px(28.))
                        .text_size(px(12.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&bar.replacement).appearance(false).h(px(24.))),
                        )
                        .child(
                            step("replace-one", Step::Replace)
                                .px(px(8.))
                                .child("Replace"),
                        )
                        .child(step("replace-all", Step::All).px(px(8.)).child("All")),
                )
            })
    }
}
