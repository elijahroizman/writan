// The Word editor's side panels and footer, following main's DocxEditor.tsx:
// the outline on the left and the inspector's sections on the right.
use super::*;
use crate::word_commands::{
    Align, CELL_FILLS, HIGHLIGHTS, LINE_SPACINGS, Paper, TEXT_COLORS, WordCommand,
};
use office_word::{
    ListKind,
    view::{BorderScope, TableOp, Toggle},
};

/// A button that runs a typed Word command.
fn wb(id: impl Into<SharedString>, c: WordCommand, cx: &Context<Workspace>) -> Button {
    let id: SharedString = id.into();
    row()
        .id(id.clone())
        .role(Role::Button)
        .aria_label(super::a11y_name(&id))
        .h(px(28.))
        .rounded(px(7.))
        .cursor_pointer()
        .text_color(tc().fg_muted)
        .hover(|s| s.bg(tc().hover).text_color(tc().fg))
        .on_click(cx.listener(move |a, _, w, cx| a.word_command(c.clone(), w, cx)))
}

/// An icon toggle bound to a command, highlighted while it applies.
fn wtool(icon_name: &'static str, on: bool, c: WordCommand, cx: &Context<Workspace>) -> Button {
    wb(icon_name, c, cx)
        .justify_center()
        .flex_1()
        .child(icon(icon_name).text_color(if on { tc().accent_ink } else { tc().fg_muted }))
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .when(on, |e| e.bg(tc().accent_soft).text_color(tc().accent_ink))
}

fn wtools(items: Vec<(&'static str, bool, WordCommand)>, cx: &Context<Workspace>) -> Div {
    row().gap(px(2.)).children(
        items
            .into_iter()
            .map(|(name, on, c)| wtool(name, on, c, cx)),
    )
}

fn dot(
    id: impl Into<SharedString>,
    color: u32,
    on: bool,
    c: WordCommand,
    cx: &Context<Workspace>,
) -> Button {
    wb(id, c, cx)
        .size(px(16.))
        .rounded_full()
        .bg(rgb(color))
        .border_1()
        .border_color(if on { tc().accent } else { tc().line })
}

fn hex(s: &str) -> u32 {
    u32::from_str_radix(s, 16).unwrap_or(0)
}

/// Main lists its most useful styles first, the rest by name.
fn sorted_styles(
    mut options: Vec<office_word::view::StyleOption>,
) -> Vec<office_word::view::StyleOption> {
    const PREFERRED: [&str; 7] = [
        "Normal",
        "Title",
        "Subtitle",
        "Heading 1",
        "Heading 2",
        "Heading 3",
        "Quote",
    ];
    let rank = |n: &str| PREFERRED.iter().position(|p| *p == n).unwrap_or(99);
    options.sort_by(|a, b| rank(&a.name).cmp(&rank(&b.name)).then(a.name.cmp(&b.name)));
    options
}

/// The style menu's entries, in main's order.
pub fn style_menu(t: &Tab) -> Vec<(String, String)> {
    sorted_styles(t.doc.style_options())
        .into_iter()
        .map(|o| (o.style_id, o.name))
        .collect()
}

/// The font menu's entries: common fonts, then the document's own.
pub fn font_menu(t: &Tab) -> Vec<String> {
    let mut out: Vec<String> = crate::word_commands::COMMON_FONTS
        .iter()
        .map(|s| s.to_string())
        .collect();
    for f in t.doc.document_fonts() {
        if !out.contains(&f) {
            out.push(f)
        }
    }
    out
}

/// Main's inspector blocks for documents, by id and label, in their default order.
pub const BLOCKS: [(&str, &str, Option<&str>); 12] = [
    ("text", "Text", None),
    ("paragraph", "Paragraph", None),
    ("insert", "Insert", None),
    (
        "header-footer",
        "Header & footer",
        Some("In a header or footer"),
    ),
    ("equation", "Equation", Some("With an equation selected")),
    ("image", "Image", Some("With an image selected")),
    ("table", "Table", Some("In a table")),
    ("comments", "Comments", None),
    ("linked-excel", "Linked Excel", None),
    ("page", "Page", None),
    ("check", "Check", None),
    ("file", "File", None),
];

/// Main's inspector blocks for presentations, workbooks, PDFs and Markdown.
pub const SLIDE_BLOCKS: [(&str, &str, Option<&str>); 14] = [
    ("insert", "Insert", None),
    ("equation", "Equation", Some("With an equation selected")),
    ("chart", "Chart", Some("With a chart selected")),
    ("table", "Table", Some("With a table selected")),
    ("text", "Text", Some("With text selected")),
    (
        "fill",
        "Fill & line",
        Some("With a shape or text box selected"),
    ),
    ("object", "Object", Some("With an object selected")),
    ("link", "Link", Some("With one object selected")),
    ("slide", "Slide", Some("With nothing selected")),
    ("transition", "Transition", Some("With nothing selected")),
    ("design", "Design", None),
    ("linked-excel", "Linked Excel", None),
    ("present", "Present", None),
    ("check", "Check", None),
];
pub const SHEET_BLOCKS: [(&str, &str, Option<&str>); 12] = [
    ("cells", "Cells", None),
    ("alignment", "Alignment", None),
    ("chart", "Chart", None),
    ("chart-axes", "Axis titles", Some("With a chart selected")),
    ("chart-series", "Series", Some("With a chart selected")),
    ("table", "Table", None),
    ("conditional", "Conditional formatting", None),
    ("validation", "Data validation", None),
    ("rows-columns", "Rows and columns", None),
    ("sheet", "Sheet", None),
    ("check", "Check", None),
    ("file", "File", None),
];
pub const PDF_BLOCKS: [(&str, &str, Option<&str>); 6] = [
    ("annotate", "Annotate", None),
    ("sign", "Sign", None),
    ("form", "Form", Some("When a PDF has a form")),
    ("page", "Page", None),
    ("edit", "Edit", None),
    ("document", "Document", None),
];
pub const MD_BLOCKS: [(&str, &str, Option<&str>); 1] = [("export", "Export", None)];

/// The blocks of one kind's inspector, by main's kind ids.
pub fn blocks_for(kind: &str) -> &'static [(&'static str, &'static str, Option<&'static str>)] {
    match kind {
        "pptx" => &SLIDE_BLOCKS,
        "xlsx" | "csv" => &SHEET_BLOCKS,
        "pdf" => &PDF_BLOCKS,
        "md" => &MD_BLOCKS,
        _ => &BLOCKS,
    }
}

/// An inspector's blocks by id, before they are laid out.
pub type Parts = Vec<(&'static str, gpui::AnyElement)>;

/// Adds the blocks to the panel in Settings › Sidebars' order, leaving out hidden ones.
/// A block id can hold several cards, which keep their own order.
pub fn lay_out(
    mut panel: gpui::Stateful<gpui::Div>,
    mut parts: Parts,
    kind: &Blocks,
    defs: &'static [(&'static str, &'static str, Option<&'static str>)],
) -> gpui::Stateful<gpui::Div> {
    use gpui::ParentElement;
    for id in kind.shown_for(defs) {
        let mut i = 0;
        while i < parts.len() {
            if parts[i].0 == id {
                panel = panel.child(parts.remove(i).1);
            } else {
                i += 1;
            }
        }
    }
    panel
}

/// The order of the inspector's blocks and the hidden ones, as Settings keeps them on main.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Blocks {
    #[serde(default)]
    pub order: Vec<String>,
    #[serde(default)]
    pub hidden: Vec<String>,
}

impl Blocks {
    /// The order with unknown ids left out and missing ones added at the end, as main's validateSidebar.
    pub fn order(&self) -> Vec<&'static str> {
        let mut out: Vec<&'static str> = Vec::new();
        for id in &self.order {
            if let Some((known, _, _)) = BLOCKS.iter().find(|b| b.0 == id)
                && !out.contains(known)
            {
                out.push(known)
            }
        }
        for (id, _, _) in BLOCKS {
            if !out.contains(&id) {
                out.push(id)
            }
        }
        out
    }
    /// The order of one kind's blocks, as main's validateSidebar.
    pub fn order_for(
        &self,
        defs: &'static [(&'static str, &'static str, Option<&'static str>)],
    ) -> Vec<&'static str> {
        let mut out: Vec<&'static str> = Vec::new();
        for id in &self.order {
            if let Some((known, _, _)) = defs.iter().find(|b| b.0 == id)
                && !out.contains(known)
            {
                out.push(known)
            }
        }
        for (id, _, _) in defs {
            if !out.contains(id) {
                out.push(id)
            }
        }
        out
    }
    /// One kind's blocks to show, in order.
    pub fn shown_for(
        &self,
        defs: &'static [(&'static str, &'static str, Option<&'static str>)],
    ) -> Vec<&'static str> {
        self.order_for(defs)
            .into_iter()
            .filter(|id| !self.is_hidden(id))
            .collect()
    }
    pub fn is_hidden(&self, id: &str) -> bool {
        self.hidden.iter().any(|h| h == id)
    }
    /// The blocks to show, in order.
    pub fn shown(&self) -> Vec<&'static str> {
        self.order()
            .into_iter()
            .filter(|id| !self.is_hidden(id))
            .collect()
    }
    /// Moves a block up (`-1`) or down (`1`).
    pub fn shift(&mut self, id: &str, by: isize) {
        let mut order = self.order();
        let Some(i) = order.iter().position(|b| *b == id) else {
            return;
        };
        let j = i as isize + by;
        if j < 0 || j as usize >= order.len() {
            return;
        }
        order.swap(i, j as usize);
        self.order = order.into_iter().map(str::to_owned).collect();
    }
    pub fn toggle(&mut self, id: &str) {
        if self.is_hidden(id) {
            self.hidden.retain(|h| h != id)
        } else if BLOCKS.iter().any(|b| b.0 == id) {
            self.hidden.push(id.to_owned())
        }
    }
}

/// A path with the home folder as `~`, as main shows the File block.
pub fn home_path(path: &std::path::Path) -> String {
    let shown = path.display().to_string();
    match std::env::home_dir().map(|h| h.display().to_string()) {
        Some(home) if !home.is_empty() && shown.starts_with(&home) => {
            format!("~{}", &shown[home.len()..])
        }
        _ => shown,
    }
}

pub const BLOCKS_MENU: &str = "Inspector sections";

impl Workspace {
    /// Settings' list of the document inspector's blocks: move them and hide them.
    pub(super) fn blocks_panel(&self, body: Div, cx: &Context<Self>) -> Div {
        let blocks = &self.prefs.inspector;
        let mut list = col().gap(px(2.));
        let order = blocks.order();
        let n = order.len();
        for (i, id) in order.into_iter().enumerate() {
            let (_, label, when) = BLOCKS
                .iter()
                .find(|b| b.0 == id)
                .copied()
                .unwrap_or((id, id, None));
            let hidden = blocks.is_hidden(id);
            let arrow = |name: &'static str, by: isize, on: bool| {
                div()
                    .id(SharedString::from(format!("{name} {id}")))
                    .size(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .map(|d| {
                        if on {
                            d.cursor_pointer()
                                .hover(|s| s.bg(tc().hover))
                                .on_click(cx.listener(move |a, _, _, cx| {
                                    a.prefs.inspector.shift(id, by);
                                    a.save_preferences();
                                    cx.notify()
                                }))
                        } else {
                            d.opacity(0.3)
                        }
                    })
                    .child(icon(name).size(px(14.)))
            };
            list = list.child(
                row()
                    .h(px(36.))
                    .px(px(8.))
                    .gap(px(6.))
                    .rounded(px(7.))
                    .hover(|s| s.bg(tc().field))
                    .child(
                        col()
                            .flex_1()
                            .child(
                                div()
                                    .when(hidden, |d| d.text_color(tc().fg_faint))
                                    .child(label),
                            )
                            .when_some(when, |c, w| {
                                c.child(div().text_size(px(11.)).text_color(tc().fg_faint).child(w))
                            }),
                    )
                    .child(arrow("ArrowUp", -1, i > 0))
                    .child(arrow("ArrowDown", 1, i + 1 < n))
                    .child(
                        div()
                            .id(SharedString::from(format!("Show {id}")))
                            .size(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(|s| s.bg(tc().hover))
                            .child(icon(if hidden { "EyeOff" } else { "Eye" }).size(px(14.)))
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(if hidden {
                                    "Show"
                                } else {
                                    "Hide"
                                })
                                .build(w, cx)
                            })
                            .on_click(cx.listener(move |a, _, _, cx| {
                                a.prefs.inspector.toggle(id);
                                a.save_preferences();
                                cx.notify()
                            })),
                    ),
            );
        }
        body.w(px(380.))
            .max_h(relative(0.8))
            .p(px(14.))
            .gap(px(8.))
            .child(
                row()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Document inspector"),
                    )
                    .child(spacer())
                    .child(
                        div()
                            .id("Reset inspector")
                            .px(px(8.))
                            .h(px(26.))
                            .flex()
                            .items_center()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(|s| s.bg(tc().hover))
                            .text_color(tc().fg_muted)
                            .child("Reset")
                            .on_click(cx.listener(|a, _, _, cx| {
                                a.prefs.inspector = Blocks::default();
                                a.save_preferences();
                                cx.notify()
                            })),
                    ),
            )
            .child(
                div().text_size(px(12.)).text_color(tc().fg_faint).child(
                    "Choose which sections the inspector shows for documents, and their order.",
                ),
            )
            .child(div().id("block-list").overflow_y_scroll().child(list))
    }

    /// Runs a typed Word command from a button, as `action` does for named ones.
    pub fn word_command(&mut self, c: WordCommand, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.menu.clear();
        self.status.clear();
        self.focus_editor(w, cx);
        let Some(t) = self.tabs.get_mut(self.active).and_then(File::word_mut) else {
            return;
        };
        t.stamp();
        match c.run(&mut t.doc) {
            Ok(true) => t.goto(&mut Host(w.text_system().clone())),
            Ok(false) => {}
            Err(e) => self.status = e.to_string(),
        }
        self.text_input_changed(w, cx)
    }

    fn word_tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active).and_then(File::word_mut)
    }

    /// The entries of the inspector's Style, Font, Line spacing and Paper menus.
    pub(super) fn word_menu_items(
        &self,
        t: &Tab,
        mut list: Stateful<Div>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let entry =
            |id: String, label: String, c: WordCommand| wb(id, c, cx).px(px(10.)).child(label);
        match self.menu.as_str() {
            "Style" => {
                for (id, name) in style_menu(t) {
                    list = list.child(entry(format!("Style {id}"), name, WordCommand::Style(id)))
                }
            }
            "Font" => {
                for f in font_menu(t) {
                    list = list.child(entry(format!("Font {f}"), f.clone(), WordCommand::Font(f)))
                }
                list = list.child(
                    button("Font:Custom font", cx)
                        .px(px(10.))
                        .child("Custom font"),
                )
            }
            "Spacing" => {
                for n in LINE_SPACINGS {
                    list = list.child(entry(
                        format!("Spacing {n}"),
                        n.to_string(),
                        WordCommand::LineSpacing(n),
                    ))
                }
            }
            "Paper" => {
                for p in Paper::ALL {
                    list = list.child(entry(
                        format!("Paper {p:?}"),
                        p.label().into(),
                        WordCommand::Paper(p),
                    ))
                }
            }
            _ => {}
        }
        list
    }

    pub(super) fn outline(&self, t: &Tab, cx: &Context<Self>) -> impl IntoElement {
        let headings = t.doc.outline();
        // The heading the caret is under, as main shows it.
        let sel = t.doc.selection();
        let in_body = t.doc.editing_header_footer().is_none() && t.doc.editing_note().is_none();
        let caret_block = sel.focus.path.0.first().copied();
        let current = in_body
            .then(|| {
                headings
                    .iter()
                    .rposition(|(_, _, p)| caret_block.is_some_and(|b| p.0[0] <= b))
            })
            .flatten();
        let mut body = card("Outline").gap(px(3.)).pb(px(9.));
        if headings.is_empty() {
            body = body.child(
                row()
                    .h(px(28.))
                    .pl(px(8.))
                    .text_size(px(12.))
                    .text_color(tc().fg_faint)
                    .child("No headings"),
            )
        }
        for (i, (label, level, path)) in headings.into_iter().enumerate() {
            let label = if label.is_empty() {
                "Untitled heading".to_string()
            } else {
                label
            };
            body = body.child(
                row()
                    .id(("heading", i))
                    .h(px(28.))
                    .pl(px(8. + level as f32 * 14.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .hover(|s| s.bg(tc().field))
                    .when(current == Some(i), |r| {
                        r.bg(tc().accent_soft).text_color(tc().accent_ink)
                    })
                    .child(div().truncate().child(label))
                    .on_click(cx.listener(move |a, _, w, cx| {
                        let Some(t) = a.word_tab_mut() else {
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

    pub(super) fn footer(&self, t: &Tab, cx: &Context<Self>) -> Div {
        let count = t.doc.page_count();
        let words = t.summary().words;
        let sep = || div().w(px(1.)).h(px(14.)).mx(px(6.)).bg(tc().selected);
        let plural = |n: usize, one: &str| {
            if n == 1 {
                format!("1 {one}")
            } else {
                format!("{} {one}s", group(n))
            }
        };
        row()
            .h(px(32.))
            .pl(px(16.))
            .pr(px(6.))
            .text_size(px(12.))
            .text_color(tc().fg_faint)
            .child(plural(count, "page"))
            .child(div().ml(px(16.)).child(plural(words, "word")))
            .child(spacer())
            // In dark mode, switches the pages between dark and their real
            // colors, to check how the document prints, as on main.
            .when(
                matches!(
                    cx.window_appearance(),
                    WindowAppearance::Dark | WindowAppearance::VibrantDark
                ),
                |r| {
                    let real = self.prefs.real_pages;
                    r.child(
                        tool("Page colors", "Contrast", cx)
                            .when(real, |b| b.bg(tc().hover))
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(if real {
                                    "Dark pages"
                                } else {
                                    "Real page colors"
                                })
                                .build(w, cx)
                            }),
                    )
                    .child(sep())
                },
            )
            .child(
                wb("Undo", WordCommand::Undo, cx)
                    .justify_center()
                    .w(px(24.))
                    .child(icon("Undo2"))
                    .when(!t.doc.can_undo(), |s| s.opacity(0.3)),
            )
            .child(
                wb("Redo", WordCommand::Redo, cx)
                    .justify_center()
                    .w(px(24.))
                    .child(icon("Redo2"))
                    .when(!t.doc.can_redo(), |s| s.opacity(0.3)),
            )
            .child(sep())
            .child(div().px(px(9.)).text_color(tc().fg_muted).child(format!(
                "{} / {}",
                (t.page + 1).min(count.max(1)),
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

    fn header_footer_card(&self, kind: &str, cx: &Context<Self>) -> Div {
        let primary = |b: Button| {
            b.bg(tc().accent)
                .text_color(tc().accent_fg)
                .hover(|s| s.bg(tc().accent))
        };
        card(if kind == "footer" { "Footer" } else { "Header" }).child(
            div()
                .grid()
                .grid_cols(2)
                .gap(px(4.))
                .child(
                    wb("Page number", WordCommand::PageNumber, cx)
                        .bg(tc().field)
                        .justify_center()
                        .child("Page number"),
                )
                .child(
                    wb("1 of N", WordCommand::PageOfPages, cx)
                        .bg(tc().field)
                        .justify_center()
                        .child("1 of N"),
                )
                .child(
                    wb("Remove", WordCommand::RemoveHeaderFooter, cx)
                        .bg(tc().field)
                        .justify_center()
                        .gap(px(4.))
                        .text_color(tc().danger)
                        .child(icon("Trash2"))
                        .child("Remove"),
                )
                .child(primary(
                    wb("Done", WordCommand::ExitHeaderFooter, cx)
                        .justify_center()
                        .child("Done"),
                )),
        )
    }

    fn equation_card(&self, tag: &str, cx: &Context<Self>) -> Option<Div> {
        let spec: serde_json::Value =
            serde_json::from_str(tag.strip_prefix(office_word::view::LATEX_MATH_PREFIX)?).ok()?;
        let latex = spec["latex"].as_str()?;
        let display = spec["display"].as_bool().unwrap_or(false);
        let size = spec["fontSizePt"].as_f64().unwrap_or(11.);
        Some(
            card("LaTeX Equation")
                .child(
                    div()
                        .p(px(6.))
                        .rounded(px(6.))
                        .bg(tc().field)
                        .font_family("monospace")
                        .text_size(px(11.5))
                        .max_h(px(80.))
                        .overflow_hidden()
                        .child(if display {
                            format!("$${latex}$$")
                        } else {
                            format!("${latex}$")
                        }),
                )
                .child(
                    row()
                        .gap(px(4.))
                        .text_size(px(11.))
                        .text_color(tc().fg_faint)
                        .child(icon("Sigma").size(px(12.)))
                        .child(format!(
                            "{} · {size} pt",
                            if display { "Display" } else { "Inline" }
                        )),
                )
                .child(
                    button("Equation", cx)
                        .bg(tc().field)
                        .justify_center()
                        .gap(px(4.))
                        .child(icon("PenLine"))
                        .child("Edit equation"),
                ),
        )
    }

    fn image_card(
        &self,
        img: &office_word::view::ImageState,
        linked: bool,
        cx: &Context<Self>,
    ) -> Div {
        card("Image")
            .child(
                row()
                    .gap(px(6.))
                    .child(
                        field(
                            "Image width",
                            format!("W  {:.2} in", img.width_emu as f64 / 914400.),
                            cx,
                        )
                        .flex_1(),
                    )
                    .child(
                        field(
                            "Image height",
                            format!("H  {:.2} in", img.height_emu as f64 / 914400.),
                            cx,
                        )
                        .flex_1(),
                    ),
            )
            .child(
                row()
                    .gap(px(6.))
                    .child({
                        // As on main: a rotated picture cannot be cropped here.
                        let can = img.can_crop && img.rotation_degrees == 0.;
                        row()
                            .id("Crop image")
                            .h(px(28.))
                            .rounded(px(7.))
                            .flex_1()
                            .bg(tc().field)
                            .justify_center()
                            .gap(px(4.))
                            .text_color(tc().fg_muted)
                            .child(icon("Crop"))
                            .child("Crop")
                            .map(|e| {
                                if can {
                                    e.cursor_pointer()
                                        .hover(|s| s.bg(tc().hover).text_color(tc().fg))
                                        .on_click(cx.listener(|a, _, w, cx| a.begin_crop(w, cx)))
                                } else {
                                    e.opacity(0.4)
                                }
                            })
                            .when(img.rotation_degrees != 0., |e| {
                                e.tooltip(|w, cx| {
                                    gpui_component::tooltip::Tooltip::new(
                                        "A rotated picture can’t be cropped here",
                                    )
                                    .build(w, cx)
                                })
                            })
                    })
                    .child({
                        let can = img.can_resize;
                        row()
                            .id("Original size")
                            .h(px(28.))
                            .rounded(px(7.))
                            .flex_1()
                            .bg(tc().field)
                            .justify_center()
                            .text_color(tc().fg_muted)
                            .child("Original size")
                            .map(|e| {
                                if can {
                                    e.cursor_pointer()
                                        .hover(|s| s.bg(tc().hover).text_color(tc().fg))
                                        .on_click(cx.listener(|a, _, w, cx| {
                                            a.word_command(WordCommand::ResetImageSize, w, cx)
                                        }))
                                } else {
                                    e.opacity(0.4)
                                }
                            })
                    }),
            )
            // As on main: edit in the Images editor, and delete.
            .child(
                row()
                    .gap(px(6.))
                    .child(
                        row()
                            .id("Edit image")
                            .h(px(28.))
                            .rounded(px(7.))
                            .flex_1()
                            .bg(tc().field)
                            .justify_center()
                            .gap(px(4.))
                            .text_color(tc().fg_muted)
                            .child(icon("Pencil"))
                            .child("Edit")
                            .map(|e| {
                                if linked {
                                    // A linked Excel chart is drawn again from its workbook,
                                    // so editing it would be lost.
                                    e.opacity(0.4).tooltip(|w, cx| {
                                        gpui_component::tooltip::Tooltip::new(
                                            "A linked Excel chart is updated from its workbook",
                                        )
                                        .build(w, cx)
                                    })
                                } else {
                                    e.cursor_pointer()
                                        .hover(|s| s.bg(tc().hover).text_color(tc().fg))
                                        .on_click(cx.listener(|a, _, w, cx| a.edit_picture(w, cx)))
                                        .tooltip(|w, cx| {
                                            gpui_component::tooltip::Tooltip::new(
                                                "Edit in the Images editor",
                                            )
                                            .build(w, cx)
                                        })
                                }
                            }),
                    )
                    .child(
                        wb("Delete image", WordCommand::Delete, cx)
                            .flex_1()
                            .bg(tc().field)
                            .justify_center()
                            .gap(px(4.))
                            .text_color(tc().danger)
                            .child(icon("Trash2"))
                            .child("Delete"),
                    ),
            )
    }

    fn table_card(&self, rows: usize, columns: usize, cx: &Context<Self>) -> Div {
        let op = |name: &'static str, op: TableOp| (name, false, WordCommand::Table(op));
        let mut fills = row().h(px(26.)).px(px(6.)).gap(px(8.));
        for c in CELL_FILLS {
            fills = fills.child(dot(
                format!("Shade {c}"),
                hex(c),
                false,
                WordCommand::Table(TableOp::Fill((c != "FFFFFF").then(|| c.to_string()))),
                cx,
            ));
        }
        let border = |label: &'static str, name: &'static str, scope| {
            wb(label, WordCommand::Table(TableOp::Borders(scope)), cx)
                .flex_1()
                .flex_col()
                .h(px(44.))
                .justify_center()
                .gap(px(2.))
                .bg(tc().field)
                .text_size(px(11.))
                .child(icon(name))
                .child(label)
        };
        card("Table")
            .child(
                div()
                    .absolute()
                    .top(px(13.))
                    .right(px(12.))
                    .text_size(px(11.))
                    .text_color(tc().fg_faint)
                    .child(format!("{rows} × {columns}")),
            )
            .relative()
            .child(
                div()
                    .pl(px(6.))
                    .text_size(px(11.))
                    .text_color(tc().fg_faint)
                    .child("Rows"),
            )
            .child(wtools(
                vec![
                    op("ArrowUpToLine", TableOp::InsertRow { below: false }),
                    op("ArrowDownToLine", TableOp::InsertRow { below: true }),
                    op("Minus", TableOp::DeleteRow),
                ],
                cx,
            ))
            .child(
                div()
                    .pl(px(6.))
                    .text_size(px(11.))
                    .text_color(tc().fg_faint)
                    .child("Columns"),
            )
            .child(wtools(
                vec![
                    op("ArrowLeftToLine", TableOp::InsertColumn { right: false }),
                    op("ArrowRightToLine", TableOp::InsertColumn { right: true }),
                    op("Minus", TableOp::DeleteColumn),
                ],
                cx,
            ))
            .child(fills)
            .child(
                row()
                    .gap(px(4.))
                    .child(border("All", "Grid2X2", BorderScope::All))
                    .child(border("Outside", "Square", BorderScope::Outside))
                    .child(border("None", "X", BorderScope::None)),
            )
            .child(
                wb("Delete table", WordCommand::Table(TableOp::Delete), cx)
                    .px(px(7.))
                    .gap(px(8.))
                    .child(icon("Trash2").text_color(tc().fg_faint))
                    .child("Delete table"),
            )
    }

    fn text_card(&self, t: &Tab, s: &office_word::view::WordState, cx: &Context<Self>) -> Div {
        let style = t
            .doc
            .style_options()
            .into_iter()
            .find(|o| Some(&o.style_id) == s.style.as_ref())
            .map(|o| o.name)
            .unwrap_or_else(|| "Style".into());
        let mut colors = row().h(px(30.)).px(px(6.)).gap(px(8.));
        for (c, _) in TEXT_COLORS {
            colors = colors.child(dot(
                format!("Color {c}"),
                hex(c),
                s.color
                    .as_deref()
                    .is_some_and(|v| v.eq_ignore_ascii_case(c)),
                WordCommand::Color(c.into()),
                cx,
            ));
        }
        let highlighted = s.highlight.as_deref().is_some_and(|h| h != "none");
        colors = colors
            .child(
                button("Custom color", cx)
                    .size(px(16.))
                    .rounded_full()
                    .child(color_wheel()),
            )
            .child(spacer())
            .child(
                row()
                    .id("Highlight")
                    .justify_center()
                    .size(px(24.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(tc().hover))
                    .when(t.highlight_open || highlighted, |e| e.bg(tc().accent_soft))
                    .child(icon("Highlighter").text_color(if highlighted {
                        tc().accent_ink
                    } else {
                        tc().fg_muted
                    }))
                    .on_click(cx.listener(|a, _, _, cx| {
                        if let Some(t) = a.word_tab_mut() {
                            t.highlight_open = !t.highlight_open
                        }
                        cx.notify()
                    })),
            );
        let mut card = card("Text")
            .child(field("Style", style, cx))
            .child(
                row()
                    .gap(px(4.))
                    .child(
                        field("Font", s.font.clone().unwrap_or_else(|| "Font".into()), cx).flex_1(),
                    )
                    .child(
                        button("Size", cx)
                            .bg(tc().field)
                            .text_color(tc().fg)
                            .h(px(30.))
                            .w(px(56.))
                            .justify_center()
                            .child(
                                s.size
                                    .map(|n| format!("{}", n as f32 / 2.))
                                    .unwrap_or_default(),
                            ),
                    ),
            )
            .child(wtools(
                vec![
                    ("Bold", s.bold, WordCommand::Toggle(Toggle::Bold)),
                    ("Italic", s.italic, WordCommand::Toggle(Toggle::Italic)),
                    (
                        "Underline",
                        s.underline,
                        WordCommand::Toggle(Toggle::Underline),
                    ),
                    (
                        "Strikethrough",
                        s.strike,
                        WordCommand::Toggle(Toggle::Strike),
                    ),
                    (
                        "Superscript",
                        s.superscript,
                        WordCommand::Toggle(Toggle::Superscript),
                    ),
                    (
                        "Subscript",
                        s.subscript,
                        WordCommand::Toggle(Toggle::Subscript),
                    ),
                    ("RemoveFormatting", false, WordCommand::ClearFormatting),
                ],
                cx,
            ))
            .child(colors);
        if t.highlight_open {
            let mut dots = row().h(px(26.)).px(px(6.)).gap(px(8.));
            for (name, _, color) in HIGHLIGHTS {
                let on = s.highlight.as_deref() == Some(name);
                // Choosing the highlight in use removes it.
                let next = if on { "none" } else { name };
                dots = dots.child(dot(
                    format!("Highlight {name}"),
                    color,
                    on,
                    WordCommand::Highlight(next.into()),
                    cx,
                ));
            }
            card = card.child(dots);
        }
        card
    }

    fn paragraph_card(&self, s: &office_word::view::WordState, cx: &Context<Self>) -> Div {
        let align = s.align.unwrap_or("left");
        let al = |name, a: Align| (name, align == a.name(), WordCommand::Align(a));
        card("Paragraph")
            .child(wtools(
                vec![
                    al("AlignLeft", Align::Left),
                    al("AlignCenter", Align::Center),
                    al("AlignRight", Align::Right),
                    al("AlignJustify", Align::Justify),
                    (
                        "PilcrowRight",
                        !s.rtl,
                        WordCommand::Direction { rtl: false },
                    ),
                    ("PilcrowLeft", s.rtl, WordCommand::Direction { rtl: true }),
                ],
                cx,
            ))
            .child(wtools(
                vec![
                    (
                        "List",
                        s.list.as_deref() == Some("bullet"),
                        WordCommand::List(ListKind::Bullets),
                    ),
                    (
                        "ListOrdered",
                        s.list.as_deref() == Some("numbered"),
                        WordCommand::List(ListKind::Numbers),
                    ),
                    ("IndentDecrease", false, WordCommand::Indent(-1)),
                    ("IndentIncrease", false, WordCommand::Indent(1)),
                ],
                cx,
            ))
            .child(
                button("Spacing", cx)
                    .h(px(30.))
                    .bg(tc().field)
                    .px(px(11.))
                    .gap(px(8.))
                    .text_color(tc().fg_faint)
                    .text_size(px(12.))
                    .child("Line spacing")
                    .child(
                        div().text_color(tc().fg).text_size(px(13.)).child(
                            s.line_spacing
                                .map(|n| n.to_string())
                                .unwrap_or_else(|| "From style".into()),
                        ),
                    )
                    .child(spacer())
                    .child(icon("ChevronDown")),
            )
    }

    fn insert_card(&self, t: &Tab, s: &office_word::view::WordState, cx: &Context<Self>) -> Div {
        let in_body = s.header_footer.is_none() && s.note.is_none();
        let mut insert = card("Insert").pt(px(2.)).gap(px(4.5));
        let table = row()
            .id("Table")
            .flex_1()
            .h(px(28.))
            .px(px(7.))
            .gap(px(8.))
            .rounded(px(7.))
            .cursor_pointer()
            .text_color(tc().fg_muted)
            .hover(|s| s.bg(tc().hover).text_color(tc().fg))
            .when(t.table_picker.is_some(), |e| e.bg(tc().accent_soft))
            .child(icon("Table").text_color(tc().fg_faint))
            .child("Table")
            .on_click(cx.listener(|a, _, _, cx| {
                if let Some(t) = a.word_tab_mut() {
                    t.table_picker = if t.table_picker.is_some() {
                        None
                    } else {
                        Some((0, 0))
                    }
                }
                cx.notify()
            }));
        insert = insert.child(row().child(table).child(item("Image", "Image", cx)));
        for ((a, i), (b, j)) in [
            (("Link", "Link"), ("Equation", "Sigma")),
            (("Header", "PanelTop"), ("Footer", "PanelBottom")),
        ] {
            insert = insert.child(
                row()
                    .child(if a == "Link" && !s.has_selection {
                        // A link needs words to sit on, as on main.
                        row()
                            .id("Link disabled")
                            .h(px(28.))
                            .flex_1()
                            .px(px(7.))
                            .gap(px(8.))
                            .opacity(0.35)
                            .text_color(tc().fg_muted)
                            .child(icon(i).text_color(tc().fg_faint))
                            .child(a)
                            .tooltip(|w, cx| {
                                gpui_component::tooltip::Tooltip::new("Select some text to link")
                                    .build(w, cx)
                            })
                    } else {
                        item(a, i, cx)
                    })
                    .child(item(b, j, cx)),
            );
        }
        insert = insert.child(
            row()
                .child(
                    wb("Page break", WordCommand::PageBreak, cx)
                        .flex_1()
                        .px(px(7.))
                        .gap(px(8.))
                        .when(!in_body, |e| e.opacity(0.35))
                        .child(icon("SeparatorHorizontal").text_color(tc().fg_faint))
                        .child("Page break"),
                )
                .child(item("Excel", "FileSpreadsheet", cx)),
        );
        if let Some(hover) = t.table_picker {
            insert = insert.child(table_picker(hover, cx));
        }
        insert
    }

    fn page_card(&self, t: &Tab, cx: &Context<Self>) -> Div {
        let mut page = section("Page", "Page", self.page_open, cx);
        if !self.page_open {
            return page;
        }
        let setup = t.doc.page_setup_state();
        let m = setup.margins_twips;
        let name = Paper::of(setup.page_width_twips, setup.page_height_twips)
            .map(Paper::label)
            .unwrap_or("Custom");
        page = page
            .gap(px(8.))
            .child(field("Paper", name, cx))
            .child(
                row()
                    .h(px(30.))
                    .rounded(px(7.))
                    .bg(tc().field)
                    .p(px(2.))
                    .children([("Portrait", false), ("Landscape", true)].map(|(n, l)| {
                        wb(n, WordCommand::Landscape(l), cx)
                            .h(px(26.))
                            .justify_center()
                            .flex_1()
                            .when(setup.orientation.eq_ignore_ascii_case(n), |e| {
                                e.bg(tc().accent_soft).text_color(tc().accent_ink)
                            })
                            .child(n)
                    })),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(tc().fg_faint)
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
                    .bg(tc().field)
                    .gap(px(9.))
                    .child(label)
                    .child(
                        div()
                            .text_color(tc().fg)
                            .child(format!("{}", (n as f64 / 14.4).round() / 100.)),
                    )
            })));
        }
        page
    }

    pub(super) fn inspector(&self, t: &Tab, cx: &Context<Self>) -> AnyElement {
        // A paragraph's history takes the inspector's place, as on main.
        if let Some(history) = self.paragraph_history(t, cx) {
            return history.into_any_element();
        }
        let s = t.doc.state();
        let mut stack = col()
            .id("inspector")
            .w(px(272.))
            .h_full()
            .overflow_y_scroll()
            .py(px(8.))
            .pr(px(8.))
            .gap(px(8.));
        // Main's blocks, in the order Settings gives them, without the hidden ones.
        for id in self.prefs.inspector.shown() {
            let block = match id {
                "text" => Some(self.text_card(t, &s, cx)),
                "paragraph" => Some(self.paragraph_card(&s, cx)),
                "insert" => Some(self.insert_card(t, &s, cx)),
                "header-footer" => s.header_footer.map(|h| self.header_footer_card(h, cx)),
                "equation" => s
                    .math_tag
                    .as_deref()
                    .and_then(|tag| self.equation_card(tag, cx)),
                "image" => s
                    .image
                    .as_ref()
                    .map(|img| self.image_card(img, s.link_tag.is_some(), cx)),
                "table" => s
                    .table
                    .as_ref()
                    .map(|table| self.table_card(table.rows, table.columns, cx)),
                "comments" => Some(self.review_card(t, &s, cx)),
                "linked-excel" => Some(self.linked_excel_card(&s, cx)),
                "page" => Some(self.page_card(t, cx)),
                "check" => Some(self.check_card(t, cx)),
                "file" => Some(section("File", "Path", self.file_open, cx).when(
                    self.file_open,
                    |e| {
                        e.child(
                            div().px(px(6.)).text_color(tc().fg_faint).child(
                                t.path
                                    .as_deref()
                                    .map(home_path)
                                    .unwrap_or_else(|| "Not saved yet".into()),
                            ),
                        )
                    },
                )),
                _ => None,
            };
            stack = stack.children(block);
        }
        stack.into_any_element()
    }

    /// Main's Linked Excel section: the selected link with Update, Source and
    /// Unlink, Link from Excel and Update all, and every link in the document.
    fn linked_excel_card(&self, s: &office_word::view::WordState, cx: &Context<Self>) -> Div {
        let links = self.excel_links();
        // Open by default when there are links or one is selected, as on main.
        let open = self.excel_open != (!links.is_empty() || s.link_tag.is_some());
        let mut card = section("Linked Excel", "Links", open, cx);
        if !open {
            return card;
        }
        let small = |id: SharedString, name: &'static str, label: &'static str| {
            div()
                .id(id)
                .h(px(24.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(4.))
                .rounded(px(6.))
                .border_1()
                .border_color(tc().line)
                .bg(tc().field)
                .text_size(px(11.))
                .cursor_pointer()
                .child(icon(name).size(px(11.)))
                .child(label)
        };
        let icon_button = |id: SharedString, name: &'static str, tip: &'static str| {
            div()
                .id(id)
                .size(px(22.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .cursor_pointer()
                .hover(|s| s.bg(tc().hover))
                .child(icon(name).size(px(11.)).text_color(tc().fg_muted))
                .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(tip).build(w, cx))
        };
        let refresh = |i: usize| {
            cx.listener(
                move |a: &mut Self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>| {
                    a.excel_command(&format!("refresh {i}"), w, cx)
                },
            )
        };
        let unlink = |i: usize| {
            cx.listener(
                move |a: &mut Self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>| {
                    a.excel_command(&format!("unlink {i}"), w, cx)
                },
            )
        };
        let source = |i: usize| {
            cx.listener(
                move |a: &mut Self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>| {
                    a.open_excel_source(i, w, cx)
                },
            )
        };
        if let Some(l) = links
            .iter()
            .find(|l| s.link_tag.as_deref() == Some(l.tag.as_str()))
        {
            let i = l.index;
            card = card.child(
                col()
                    .gap(px(6.))
                    .p(px(8.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(tc().accent)
                    .bg(tc().accent_soft)
                    .child(
                        row()
                            .gap(px(5.))
                            .text_color(tc().accent_ink)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(12.))
                            .child(icon("FileSpreadsheet").size(px(13.)))
                            .child(if l.chart {
                                "Selected Linked Chart"
                            } else {
                                "Selected Linked Range"
                            })
                            .child(spacer())
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(tc().fg_faint)
                                    .child(l.status),
                            ),
                    )
                    .child(
                        div()
                            .truncate()
                            .font_family("monospace")
                            .text_size(px(11.))
                            .child(format!("{} · {}", l.workbook, l.label)),
                    )
                    .child(
                        row()
                            .id("Excel auto")
                            .gap(px(6.))
                            .text_size(px(11.))
                            .text_color(tc().fg_faint)
                            .cursor_pointer()
                            .child(
                                div()
                                    .size(px(12.))
                                    .rounded(px(3.))
                                    .border_1()
                                    .border_color(tc().fg_faint)
                                    .when(l.auto, |d| d.bg(tc().accent).border_color(tc().accent)),
                            )
                            .child("Auto-update")
                            .on_click(cx.listener(move |a, _, w, cx| {
                                a.excel_command(&format!("toggle {i}"), w, cx)
                            })),
                    )
                    .child(
                        row()
                            .gap(px(4.))
                            .child(
                                small("Excel update one".into(), "RotateCw", "Update")
                                    .on_click(refresh(i)),
                            )
                            .when(l.source, |r| {
                                r.child(
                                    small("Excel source one".into(), "ExternalLink", "Source")
                                        .on_click(source(i)),
                                )
                            })
                            .child(
                                small("Excel unlink one".into(), "Unlink", "Unlink")
                                    .text_color(tc().danger)
                                    .on_click(unlink(i)),
                            ),
                    ),
            );
        }
        card = card.child(
            row()
                .gap(px(6.))
                .child(
                    small("Link from Excel".into(), "Link", "Link from Excel")
                        .flex_1()
                        .justify_center()
                        .h(px(28.))
                        .on_click(cx.listener(|a, _, w, cx| a.action("Excel", w, cx))),
                )
                .when(!links.is_empty(), |r| {
                    let all: Vec<usize> = links.iter().map(|l| l.index).collect();
                    r.child(
                        small("Excel update all".into(), "RotateCw", "Update all")
                            .h(px(28.))
                            .tooltip(|w, cx| {
                                gpui_component::tooltip::Tooltip::new(
                                    "Update all linked Excel ranges and charts",
                                )
                                .build(w, cx)
                            })
                            .on_click(cx.listener(move |a, _, w, cx| {
                                for i in &all {
                                    a.excel_command(&format!("refresh {i}"), w, cx)
                                }
                            })),
                    )
                }),
        );
        for l in &links {
            let i = l.index;
            card = card.child(
                row()
                    .gap(px(6.))
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(tc().line)
                    .text_size(px(11.))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .child(format!("{} · {}", l.workbook, l.label)),
                            )
                            .child(div().text_size(px(10.)).text_color(tc().fg_faint).child(
                                format!(
                                    "{} · {}",
                                    if l.chart { "Chart" } else { "Range" },
                                    l.status
                                ),
                            )),
                    )
                    .child(
                        icon_button(format!("Excel update {i}").into(), "RotateCw", "Update now")
                            .on_click(refresh(i)),
                    )
                    .when(l.source, |r| {
                        r.child(
                            icon_button(
                                format!("Excel source {i}").into(),
                                "ExternalLink",
                                "Open source workbook",
                            )
                            .on_click(source(i)),
                        )
                    })
                    .child(
                        icon_button(format!("Excel unlink {i}").into(), "Unlink", "Unlink")
                            .on_click(unlink(i)),
                    ),
            );
        }
        card
    }

    /// Runs a Linked Excel action on the active document.
    fn excel_command(&mut self, cmd: &str, w: &mut Window, cx: &mut Context<Self>) {
        self.status.clear();
        if let Err(e) = self.excel_action(cmd, &mut Host(w.text_system().clone())) {
            self.status = e.to_string()
        }
        self.redraw(w, cx)
    }

    fn check_card(&self, t: &Tab, cx: &Context<Self>) -> Div {
        let mut check = card("Check");
        match &t.check {
            None => {
                check = check.child(
                    button("Check layout", cx)
                        .justify_center()
                        .bg(tc().field)
                        .child("Check layout"),
                )
            }
            Some((_, list)) if list.is_empty() => {
                check = check.child(
                    div()
                        .px(px(6.))
                        .text_color(tc().fg_faint)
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
                                .bg(tc().field)
                                .child(label),
                        );
                    }
                }
            }
        }
        check
    }

    fn review_card(&self, t: &Tab, s: &office_word::view::WordState, cx: &Context<Self>) -> Div {
        let v = &t.doc;
        let switch = |on: bool| {
            row()
                .w(px(28.))
                .h(px(16.))
                .px(px(2.))
                .rounded_full()
                .bg(tc().field_hover)
                .when(on, |r| r.justify_end().bg(tc().accent))
                .child(div().size(px(12.)).rounded_full().bg(if on {
                    tc().accent_fg
                } else {
                    tc().fg_muted
                }))
        };
        let summary = t.summary();
        let revisions = &summary.revisions;
        let threads = crate::word_comments::threads(v);
        let open_threads = threads.iter().filter(|t| !t.root.done).count();
        let active = t.active_comment.as_deref();
        let mut comments = col()
            .bg(tc().block)
            .rounded(px(11.))
            .p(px(6.))
            .gap(px(4.))
            .child(
                row()
                    .pl(px(6.))
                    .text_size(px(12.))
                    .text_color(tc().fg_faint)
                    .child("Comments")
                    .when(open_threads > 0, |r| {
                        r.child(
                            div()
                                .ml(px(6.))
                                .text_size(px(11.))
                                .child(open_threads.to_string()),
                        )
                    })
                    .child(spacer())
                    .child(
                        tool("Comment", "MessageSquarePlus", cx)
                            .when(!s.has_selection, |s| s.opacity(0.35)),
                    ),
            );
        comments = comments.children(self.draft_card(t, cx));
        for th in threads {
            // The active open thread has its reply box, as on main.
            let reply = t
                .composer
                .reply
                .as_ref()
                .filter(|r| r.thread == th.root.id && active == Some(th.root.id.as_str()))
                .map(|r| {
                    self.composer_box(
                        crate::ui::word_composer::Which::Reply,
                        &r.text,
                        r.name.as_ref(),
                        cx,
                    )
                });
            comments = comments.child(thread_card(th, active, reply, cx));
        }
        comments =
            comments.child(
                wb("Track", WordCommand::Tracking(!v.tracking()), cx)
                    .px(px(8.))
                    .justify_between()
                    .child(row().gap(px(6.)).child("Track changes").when(
                        !revisions.is_empty(),
                        |r| {
                            r.child(
                                div()
                                    .text_color(tc().fg_faint)
                                    .text_size(px(11.))
                                    .child(revisions.len().to_string()),
                            )
                        },
                    ))
                    .child(switch(v.tracking())),
            );
        if v.tracking() && crate::word_author::author().is_empty() {
            comments = comments.child(
                button("Your name", cx)
                    .px(px(8.))
                    .bg(tc().field)
                    .text_color(tc().fg_faint)
                    .child("Your name for tracked changes"),
            );
        }
        if revisions.is_empty() {
            return comments;
        }
        comments = comments
            .child(
                wb("Show markup", WordCommand::ShowMarkup(!s.markup), cx)
                    .px(px(8.))
                    .justify_between()
                    .child("Show markup")
                    .child(switch(s.markup)),
            )
            .child(row().gap(px(4.)).children([true, false].map(|accept| {
                let name = if accept { "Accept all" } else { "Reject all" };
                wb(name, WordCommand::ResolveAll { accept }, cx)
                    .flex_1()
                    .bg(tc().field)
                    .justify_center()
                    .gap(px(4.))
                    .child(icon(if accept { "Check" } else { "X" }))
                    .child(name)
            })));
        for (i, r) in revisions.iter().enumerate().take(t.revisions_shown) {
            let kind = revision_label(r);
            let color = hex(t.doc.known_author_color(&r.author));
            comments = comments.child(
                row()
                    .gap(px(2.))
                    .child(
                        wb(format!("Revision {i}"), WordCommand::GoToRevision(i), cx)
                            .flex_1()
                            .overflow_hidden()
                            .px(px(6.))
                            .gap(px(6.))
                            .child(div().size(px(8.)).rounded_full().bg(rgb(color)))
                            .child(div().text_color(tc().fg).child(kind))
                            .when(!r.author.is_empty(), |e| {
                                e.child(div().text_color(tc().fg_faint).child(r.author.clone()))
                            })
                            .when(!r.text.is_empty(), |e| {
                                e.child(div().truncate().child(r.text.clone()))
                            }),
                    )
                    .child(
                        wb(
                            format!("Accept {i}"),
                            WordCommand::Resolve {
                                index: i,
                                accept: true,
                            },
                            cx,
                        )
                        .w(px(22.))
                        .justify_center()
                        .child(icon("Check").size(px(12.))),
                    )
                    .child(
                        wb(
                            format!("Reject {i}"),
                            WordCommand::Resolve {
                                index: i,
                                accept: false,
                            },
                            cx,
                        )
                        .w(px(22.))
                        .justify_center()
                        .child(icon("X").size(px(12.))),
                    ),
            );
        }
        if revisions.len() > t.revisions_shown {
            let more = (revisions.len() - t.revisions_shown).min(50);
            comments = comments.child(
                row()
                    .id("More revisions")
                    .h(px(28.))
                    .justify_center()
                    .rounded(px(7.))
                    .bg(tc().field)
                    .cursor_pointer()
                    .child(format!("Show {more} more"))
                    .on_click(cx.listener(|a, _, _, cx| {
                        if let Some(t) = a.word_tab_mut() {
                            t.revisions_shown += 50
                        }
                        cx.notify()
                    })),
            );
        }
        comments
    }
}

/// A W3C date-time such as 2026-12-17T09:30:00Z or 2026-12-17T09:30:00+10:00.
fn parse_date(s: &str) -> Option<time::OffsetDateTime> {
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i32>().ok();
    let date = time::Date::from_calendar_date(
        n(0..4)?,
        time::Month::try_from(n(5..7)? as u8).ok()?,
        n(8..10)? as u8,
    )
    .ok()?;
    let at = time::Time::from_hms(n(11..13)? as u8, n(14..16)? as u8, n(17..19)? as u8).ok()?;
    let rest = s
        .get(19..)?
        .trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let offset = match rest.as_bytes().first() {
        Some(b'+' | b'-') => {
            let sign = if rest.starts_with('-') { -1 } else { 1 };
            let h: i8 = rest.get(1..3)?.parse().ok()?;
            let m: i8 = rest.get(4..6).and_then(|m| m.parse().ok()).unwrap_or(0);
            time::UtcOffset::from_hms(sign * h, sign * m, 0).ok()?
        }
        _ => time::UtcOffset::UTC,
    };
    Some(time::PrimitiveDateTime::new(date, at).assume_offset(offset))
}

/// How long ago a comment was written, as main shows it.
fn when(date: Option<&str>) -> String {
    let Some(d) = date.and_then(parse_date) else {
        return String::new();
    };
    let now = time::OffsetDateTime::now_utc();
    let minutes = (now - d).whole_minutes();
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let month = MONTHS[d.month() as usize - 1];
    match minutes {
        ..1 => "Just now".into(),
        1..60 => format!("{minutes} min ago"),
        _ if d.date() == now.date() => format!("{}:{:02}", d.hour(), d.minute()),
        _ if d.year() == now.year() => format!("{} {month}", d.day()),
        _ => format!("{} {month} {}", d.day(), d.year()),
    }
}

pub fn note_head(c: &office_word::Comment) -> Div {
    row()
        .gap(px(6.))
        .child(
            div()
                .size(px(20.))
                .rounded_full()
                .bg(tc().accent_soft)
                .text_color(tc().accent_ink)
                .text_size(px(9.))
                .flex()
                .items_center()
                .justify_center()
                .child(crate::word_comments::initials(&c.author)),
        )
        .child(div().text_color(tc().fg).truncate().child(c.author.clone()))
        .child(
            div()
                .text_size(px(11.))
                .text_color(tc().fg_faint)
                .child(when(c.date.as_deref())),
        )
        .child(spacer())
}

/// A comment action that runs at once, such as resolving a thread.
fn comment_action(
    id: String,
    name: &'static str,
    cx: &Context<Workspace>,
    f: impl Fn(&mut office_word::view::WordView, &str) -> anyhow::Result<()> + 'static,
) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("{name} {id}")))
        .size(px(22.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|s| s.bg(tc().hover))
        .child(icon(name).size(px(13.)).text_color(tc().fg_muted))
        .on_click(cx.listener(move |a, _, w, cx| {
            cx.stop_propagation();
            let Some(t) = a.word_tab_mut() else { return };
            t.stamp();
            if let Err(e) = f(&mut t.doc, &id) {
                a.status = e.to_string()
            }
            a.text_input_changed(w, cx)
        }))
}

fn thread_card(
    t: crate::word_comments::Thread,
    active: Option<&str>,
    reply: Option<Div>,
    cx: &Context<Workspace>,
) -> Stateful<Div> {
    let id = t.root.id.clone();
    let on = active == Some(id.as_str());
    let done = t.root.done;
    let (resolve, label): (&'static str, &'static str) = if done {
        ("RotateCcw", "Reopen")
    } else {
        ("Check", "Resolve")
    };
    let _ = label;
    let mut card = col()
        .id(SharedString::from(format!("Thread {id}")))
        .p(px(8.))
        .gap(px(4.))
        .rounded(px(9.))
        .border_1()
        .border_color(if on { tc().accent } else { tc().line })
        .cursor_pointer()
        .when(done, |c| c.opacity(0.6))
        .child(
            note_head(&t.root)
                .child(comment_action(id.clone(), resolve, cx, move |v, id| {
                    crate::word_comments::set_done(v, id, !done)
                }))
                .child(comment_action(id.clone(), "Trash2", cx, |v, id| {
                    crate::word_comments::remove(v, id)
                })),
        );
    if !t.quote.is_empty() {
        card = card.child(
            div()
                .pl(px(6.))
                .border_l_2()
                .border_color(rgb(0xffc400))
                .text_size(px(12.))
                .text_color(tc().fg_faint)
                .truncate()
                .child(t.quote.clone()),
        );
    }
    card = card.child(div().text_color(tc().fg).child(t.root.text()));
    for r in &t.replies {
        let mut head = note_head(r);
        if on {
            head = head.child(comment_action(r.id.clone(), "Trash2", cx, |v, id| {
                crate::word_comments::remove(v, id)
            }));
        }
        card = card.child(
            col()
                .pl(px(10.))
                .pt(px(4.))
                .gap(px(2.))
                .child(head)
                .child(div().text_color(tc().fg).child(r.text())),
        );
    }
    if on && !done {
        card = card.children(reply);
    }
    card.on_click(cx.listener(move |a, _, w, cx| {
        if let Some(t) = a.word_tab_mut() {
            t.focus_comment(&id);
            t.goto(&mut Host(w.text_system().clone()));
        }
        // A click in the reply box keeps the keyboard there.
        let typing = a
            .word_tab_mut()
            .is_some_and(|t| t.composer.focused(w, cx).is_some());
        if !typing {
            a.focus.focus(w, cx);
        }
        cx.notify()
    }))
}

/// Main's label for a tracked change.
fn revision_label(r: &office_word::Revision) -> &'static str {
    use office_word::RevisionKind as K;
    match r.kind {
        K::Insertion => "Inserted",
        K::Deletion => "Deleted",
        K::MovedFrom => "Moved from",
        K::MovedTo => "Moved to",
        K::Formatting => "Formatted",
        K::Paragraph => "Paragraph mark",
        K::Row => "Table row",
    }
}

fn group(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',')
        }
        out.push(c)
    }
    out
}

fn section(label: &'static str, cmd: &'static str, open: bool, cx: &Context<Workspace>) -> Div {
    col()
        .p(px(6.))
        .bg(tc().block)
        .rounded(px(11.))
        .gap(px(4.))
        .child(
            button(cmd, cx)
                .h(px(26.))
                .pl(px(6.))
                .gap(px(4.))
                .text_color(tc().fg_faint)
                .text_size(px(12.))
                .child(label)
                .child(icon(if open { "ChevronDown" } else { "ChevronRight" }).size(px(12.))),
        )
}

/// Main's table size grid: at least 6 by 6, growing with the pointer to 20 rows and 10 columns.
fn table_picker(hover: (u32, u32), cx: &Context<Workspace>) -> Div {
    let rows = (hover.0 + 1).clamp(6, 20);
    let cols = (hover.1 + 1).clamp(6, 10);
    let mut grid = col().gap(px(2.)).px(px(6.));
    for r in 1..=rows {
        let mut line = row().gap(px(2.));
        for c in 1..=cols {
            let on = r <= hover.0 && c <= hover.1;
            line = line.child(
                div()
                    .id(("table-cell", (r * 100 + c) as usize))
                    .size(px(18.))
                    .rounded(px(3.))
                    .border_1()
                    .border_color(if on { tc().accent } else { tc().line })
                    .when(on, |d| d.bg(tc().accent_soft))
                    .on_hover(cx.listener(move |a, over: &bool, _, cx| {
                        if *over && let Some(t) = a.word_tab_mut() {
                            t.table_picker = Some((r, c));
                            cx.notify()
                        }
                    }))
                    .on_click(cx.listener(move |a, _, w, cx| {
                        if let Some(t) = a.word_tab_mut() {
                            t.table_picker = None
                        }
                        a.word_command(WordCommand::InsertTable { rows: r, cols: c }, w, cx)
                    })),
            );
        }
        grid = grid.child(line);
    }
    let caption = if hover.0 == 0 {
        "Choose a size".to_string()
    } else {
        let p = |n: u32, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
        format!("{} × {}", p(hover.0, "row"), p(hover.1, "column"))
    };
    grid.child(
        div()
            .pt(px(4.))
            .text_size(px(11.))
            .text_color(tc().fg_faint)
            .child(caption),
    )
}

#[cfg(test)]
mod tests {
    use super::{Blocks, PDF_BLOCKS, SHEET_BLOCKS, group, home_path, parse_date, sorted_styles};
    use office_word::view::StyleOption;

    #[test]
    fn blocks_keep_main_order_and_settings() {
        let mut b = Blocks::default();
        assert_eq!(b.shown()[..3], ["text", "paragraph", "insert"]);
        assert_eq!(b.shown().len(), 12);
        b.shift("file", -1);
        b.toggle("check");
        assert_eq!(b.shown()[9..], ["page", "file"]);
        b.toggle("check");
        assert!(!b.is_hidden("check"));
        b.shift("text", -1);
        assert_eq!(b.order()[0], "text");
        // Unknown and repeated ids from an older build are dropped, missing ones added.
        let b: Blocks =
            serde_json::from_str(r#"{"order":["page","page","nope"],"hidden":["file","nope"]}"#)
                .unwrap();
        assert_eq!(b.order()[..2], ["page", "text"]);
        assert_eq!(b.order().len(), 12);
        assert!(!b.shown().contains(&"file"));
    }

    #[test]
    fn other_kinds_follow_their_settings() {
        // The sheet, slide, PDF and Markdown inspectors lay out shown_for's ids.
        let b: Blocks =
            serde_json::from_str(r#"{"order":["file","cells"],"hidden":["chart","form"]}"#)
                .unwrap();
        let sheet = b.shown_for(&SHEET_BLOCKS);
        assert_eq!(sheet[..3], ["file", "cells", "alignment"]);
        assert!(!sheet.contains(&"chart"));
        assert_eq!(sheet.len(), SHEET_BLOCKS.len() - 1);
        assert_eq!(
            b.shown_for(&PDF_BLOCKS),
            ["annotate", "sign", "page", "edit", "document"]
        );
    }

    #[test]
    fn the_file_path_shortens_the_home_folder() {
        let home = std::env::home_dir().unwrap();
        assert_eq!(
            home_path(&home.join("a.docx")),
            format!("~{}a.docx", std::path::MAIN_SEPARATOR)
        );
        assert_eq!(
            home_path(std::path::Path::new("/elsewhere/a.docx")),
            "/elsewhere/a.docx"
        );
    }

    #[test]
    fn styles_put_main_favorites_first_and_counts_group_thousands() {
        let opt = |n: &str| StyleOption {
            style_id: n.replace(' ', ""),
            name: n.into(),
        };
        let names: Vec<String> = sorted_styles(vec![
            opt("Zeta"),
            opt("Heading 2"),
            opt("Alpha"),
            opt("Normal"),
            opt("Title"),
        ])
        .into_iter()
        .map(|o| o.name)
        .collect();
        assert_eq!(names, ["Normal", "Title", "Heading 2", "Alpha", "Zeta"]);
        assert_eq!(group(864), "864");
        assert_eq!(group(1234567), "1,234,567");
        let a = parse_date("2026-12-17T09:30:00Z").unwrap();
        let b = parse_date("2026-12-17T19:30:00.123+10:00").unwrap();
        assert_eq!(a, b);
        assert!(parse_date("yesterday").is_none());
    }
}
