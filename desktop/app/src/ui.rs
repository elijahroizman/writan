#[path = "autosave.rs"]
pub(crate) mod autosave;
#[path = "native_ui.rs"]
mod native_ui;
#[path = "palette.rs"]
pub mod palette;
#[path = "pdf_nav.rs"]
pub(crate) mod pdf_nav;
#[path = "pdf_ui.rs"]
pub(crate) mod pdf_ui;
#[path = "settings.rs"]
pub(crate) mod settings;
#[path = "settings_ai.rs"]
mod settings_ai;
#[path = "settings_computers.rs"]
mod settings_computers;
#[path = "settings_latex.rs"]
mod settings_latex;
#[path = "setup.rs"]
mod setup;
#[path = "sheet_ui.rs"]
mod sheet_ui;
#[path = "shortcuts.rs"]
mod shortcuts;
#[path = "slides_ui.rs"]
pub(crate) mod slides_ui;
#[path = "tex_ui.rs"]
mod tex_ui;
#[path = "word_composer.rs"]
pub(crate) mod word_composer;
#[path = "word_equation.rs"]
pub(crate) mod word_equation;
#[path = "word_focus.rs"]
pub mod word_focus;
#[path = "word_history.rs"]
pub(crate) mod word_history;
#[path = "word_inspector.rs"]
pub(crate) mod word_inspector;
// Geometry and colors follow src/styles/app.css and the Word inspector.
use super::*;
use icons::icon;
use office_engine::pos::{Pos, Selection};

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
        .bg(tc().block)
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
                .text_color(tc().fg_faint)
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
    // The sheets follow the theme's accent, as main's logo does.
    let [left, front, back, right] = tc().logo;
    for (d, c) in [
        ("M45 56 H67 L93 148 H71 Z", left),
        ("M133 56 H155 L129 148 H107 Z", right),
        (
            "M71 148 L89 88 H111 L129 148 H107 L100 124.7 L93 148 Z",
            tc().panel,
        ),
        ("M71 148 L89 88 H100 V124.7 L93 148 Z", front),
        ("M100 88 H111 L129 148 H107 L100 124.7 Z", back),
    ] {
        mark=mark.child(svg().absolute().inset_0().size_full().data(format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="120" viewBox="40 42 120 120"><path d="{d}" stroke="black" stroke-linejoin="round" stroke-width="4"/></svg>"#).as_bytes()).text_color(c));
    }
    mark
}
type Button = Stateful<Div>;

/// A control's name for screen readers, from its command or icon:
/// "PanelLeft" reads as "Toggle sidebar", "AlignCenter" as "Align center".
pub(crate) fn a11y_name(id: &str) -> SharedString {
    let named = match id {
        "PanelLeft" | "Outline" => "Toggle sidebar",
        "PanelRight" | "Inspector" => "Toggle inspector",
        "Quit" => "Close window",
        "New" => "New tab",
        "Browse" => "Open",
        "Dismiss" => "Dismiss",
        "Plus" => "Zoom in",
        "Minus" => "Zoom out",
        _ => "",
    };
    if !named.is_empty() {
        return named.into();
    }
    let mut out = String::with_capacity(id.len() + 4);
    for (i, c) in id.char_indices() {
        if c.is_uppercase() && i > 0 && !id[..i].ends_with(' ') {
            out.push(' ');
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out.into()
}
fn button(cmd: impl Into<String>, cx: &Context<Workspace>) -> Button {
    let cmd = cmd.into();
    row()
        .id(SharedString::from(cmd.clone()))
        .role(Role::Button)
        .aria_label(a11y_name(&cmd))
        .h(px(28.))
        .rounded(px(7.))
        .cursor_pointer()
        .text_color(tc().fg_muted)
        .hover(|s| s.bg(tc().hover).text_color(tc().fg))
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
        .bg(tc().field)
        .text_color(tc().fg)
        .px(px(11.))
        .justify_between()
        .child(label.into())
        .child(icon("ChevronDown").size(px(14.)).text_color(tc().fg_faint))
}
fn item(cmd: &'static str, name: &'static str, cx: &Context<Workspace>) -> Button {
    button(cmd, cx)
        .flex_1()
        .px(px(7.))
        .gap(px(8.))
        .child(icon(name).text_color(tc().fg_faint))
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
                    s.bg(tc().panel).rounded_t(px(10.)).rounded_b(px(0.))
                })
                .child(logo(16.)),
        );
        let mut tabs = row()
            .id("strip")
            .role(Role::TabList)
            .aria_label("Tabs")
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
                    .role(Role::Tab)
                    .aria_label(SharedString::from(t.title()))
                    .aria_selected(active)
                    .group("tab")
                    .h(px(34.))
                    .rounded_t(px(10.))
                    .pl(px(10.))
                    .pr(px(5.))
                    .gap(px(8.))
                    .cursor_pointer()
                    .when(active, |s| s.bg(tc().panel))
                    .when(!active, |s| {
                        s.text_color(tc().fg_muted).hover(|s| s.bg(tc().hover))
                    })
                    .on_click(cx.listener(move |a, _, w, cx| {
                        if !a.busy {
                            a.activate(i, w, cx)
                        }
                    }))
                    .child(icon(t.icon()).text_color(tc().fg_muted))
                    .child(div().max_w(px(170.)).truncate().child(t.title()))
                    .child(
                        row()
                            .id(("close", i))
                            .role(Role::Button)
                            .aria_label(SharedString::from(format!("Close {}", t.title())))
                            .when(!active && !t.dirty(cx), |e| {
                                e.opacity(0.).group_hover("tab", |s| s.opacity(1.))
                            })
                            .size(px(18.))
                            .justify_center()
                            .text_color(tc().fg_faint)
                            .rounded(px(5.))
                            .hover(|s| s.bg(tc().hover))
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
            .child(
                tool("New", "Plus", cx)
                    .ml(px(10.))
                    .text_color(tc().fg_faint),
            )
            .child(
                spacer()
                    .h_full()
                    .on_mouse_down(MouseButton::Left, |ev, w, _| {
                        // Hyprland tiles the window on Omarchy, so the strip doesn't move it.
                        if crate::window_frame::tiled() {
                            return;
                        }
                        if ev.click_count == 2 {
                            w.titlebar_double_click()
                        } else {
                            w.start_window_move()
                        }
                    }),
            );
        if !home {
            bar = bar
                .children(self.autosave_chip(cx))
                .child(tool("Save", "Save", cx).text_color(tc().fg_faint))
        }
        bar = bar.child(self.update_button(cx).mx(px(4.)));
        if !home {
            if matches!(&self.tabs[self.active], File::Word(_))
                || matches!(&self.tabs[self.active],File::Other(n) if matches!(n.model,Model::Sheet(_)|Model::Slides(_)))
            {
                bar = bar.child(
                    button("Share", cx)
                        .bg(tc().hover)
                        .text_color(tc().fg)
                        .px(px(11.))
                        .mr(px(10.))
                        .child(self.tabs[self.active].sharing_label()),
                );
            }
            for (i, n) in ["PanelLeft", "PanelRight"].into_iter().enumerate() {
                bar = bar.child(
                    tool(n, n, cx).when(self.visible(w.viewport_size().width)[i], |s| {
                        s.text_color(tc().fg)
                    }),
                );
            }
        }
        // Hyprland has no minimize, tiles instead of maximizing, and closes with Super+W.
        if crate::window_frame::window_buttons() {
            for (cmd, n) in [("Minimize", "Minus"), ("Maximize", "Square"), ("Quit", "X")] {
                bar = bar.child(tool(cmd, n, cx).w(px(31.)));
            }
        }
        bar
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
                    .border_color(tc().line)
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
                    .border_color(tc().line)
                    .bg(tc().chrome)
                    .child(
                        button("Command palette", cx)
                            .flex_1()
                            .gap(px(10.))
                            .text_color(tc().fg_faint)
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
                            ("LaTeX", "Sigma"),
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
                    .text_color(tc().fg_faint)
                    .child("Recent")
                    .when(self.prefs.recent.is_empty(), |e| {
                        e.child(
                            row()
                                .justify_center()
                                .h(px(100.))
                                .rounded(px(12.))
                                .border_1()
                                .border_color(tc().line)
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
            .bg(tc().raised)
            .shadow_lg()
            .p(px(8.))
            .gap(px(4.))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        if self.menu == word_inspector::BLOCKS_MENU {
            return layer
                .flex()
                .justify_center()
                .items_center()
                .bg(tc().scrim)
                .child(self.blocks_panel(body, cx));
        }
        if self.menu == tex_ui::INSTALL_MENU || self.menu == tex_ui::REMOVE_MENU {
            let dialog = if self.menu == tex_ui::INSTALL_MENU {
                self.tex_install_dialog(body, cx)
            } else {
                self.tex_remove_dialog(body, cx)
            };
            return layer
                .flex()
                .justify_center()
                .items_start()
                .pt(px(80.))
                .bg(tc().scrim)
                .child(dialog);
        }
        if self.menu == "TeX engine" {
            return layer.child(self.tex_engine_menu(body, cx));
        }
        if self.menu == "Keyboard shortcuts" {
            return layer
                .flex()
                .justify_center()
                .items_center()
                .bg(tc().scrim)
                .child(self.shortcuts(body, cx));
        }
        if let Some((name, input, second)) = &self.dialog {
            let mut dialog = body
                .w(px(320.))
                .gap(px(10.))
                .p(px(14.))
                .child(if name.starts_with("Reply ") {
                    "Reply".into()
                } else {
                    name.clone()
                })
                .child(Input::new(input));
            if let Some(input) = second {
                dialog = dialog.child(Input::new(input))
            }
            return layer
                .flex()
                .justify_center()
                .items_center()
                .bg(tc().scrim)
                .child(
                    dialog.child(
                        row()
                            .justify_end()
                            .gap(px(10.))
                            .child(button("Cancel", cx).px(px(10.)).child("Cancel"))
                            .child(
                                button("Apply", cx)
                                    .px(px(10.))
                                    .bg(tc().accent)
                                    .text_color(tc().accent_fg)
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
                    "LaTeX",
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
            _ if self.slide_menu_open().is_some() => (-1., 118., &[]),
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
            "Font" => (-1., 153., &[]),
            "Spacing" => (-1., 370., &[]),
            "Paper" => (-1., 280., &[]),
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
                .child(
                    button(word_inspector::BLOCKS_MENU, cx).child("Document inspector sections…"),
                )
                .child(button("Toggle autosave", cx).child(if self.prefs.autosave {
                    "✓ Autosave"
                } else {
                    "Autosave"
                }))
                .when(self.prefs.autosave, |d| {
                    d.child(
                        button("Autosave delay", cx)
                            .child(format!("Autosave after {} s", self.prefs.autosave_delay)),
                    )
                })
                .child(
                    button("Toggle dark pages", cx).child(if self.prefs.real_pages {
                        "Dark pages in dark mode"
                    } else {
                        "✓ Dark pages in dark mode"
                    }),
                )
                .child(button("Toggle history", cx).child(if self.prefs.history {
                    "✓ Keep version history"
                } else {
                    "Keep version history"
                }))
                .child(self.tex_settings(cx))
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
        if let Some(t) = self.tabs.get(self.active).and_then(File::word) {
            list = self.word_menu_items(t, list, cx);
        }
        if let Some(menu) = self.slide_menu_open() {
            list = self.slide_menu_items(menu, list, cx);
        }
        for &name in items {
            let cmd = format!("{}:{name}", self.menu);
            list = list.child(
                button(cmd, cx)
                    .role(Role::MenuItem)
                    .aria_label(name)
                    .px(px(10.))
                    .child(name),
            )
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
        self.schedule_autosave(cx);
        if let Some(show) = &self.presentation {
            return self.stage(show, w, cx);
        }
        let width = w.viewport_size().width;
        // Focus mode shows the document and nothing else.
        let focus = self.in_focus_mode();
        let [l, r] = if focus {
            [false, false]
        } else {
            self.visible(width)
        };
        let mut body = row()
            .flex_1()
            .min_h_0()
            .mx(px(8.))
            .mb(px(8.))
            .rounded(px(14.))
            .bg(tc().panel)
            .overflow_hidden();
        if let Some(folder) = self.folder.as_ref().filter(|f| f.visible && !focus) {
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
                        .hover(|s| s.bg(tc().block))
                        .child(icon(if *dir { "FolderOpen" } else { "FileText" }))
                        .child(div().truncate().child(label))
                        .on_click(
                            cx.listener(move |app, _, w, cx| app.open(vec![path.clone()], w, cx)),
                        ),
                );
            }
            body = body.child(pane);
        }
        let view = self.word_view();
        self.sync_composer(w, cx);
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
            if t.lay_out(&mut Host(w.text_system().clone())) {
                Self::complete_soon(self.active, w, cx);
            }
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
            t.focus = view;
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
                            .when_some(self.find.as_ref(), |d, bar| d.child(self.find_bar(bar, cx)))
                            .when(focus, |d| d.child(self.focus_hud(cx))),
                    )
                    // The footer stays out of sight until the pointer goes there.
                    .child(
                        self.footer(t, cx)
                            .when(focus, |f| f.opacity(0.).hover(|s| s.opacity(1.))),
                    ),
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
            .bg(tc().chrome)
            .text_color(tc().fg)
            .font_family("Inter")
            .text_size(px(13.))
            .line_height(px(18.))
            .track_focus(&self.focus)
            // Tab moves between a dialog's buttons, not the grid's cells.
            .when(
                self.sheet_ref().is_some() && !crate::prompt::open(cx),
                |d| d.key_context(sheet::GRID_CONTEXT),
            )
            .on_action(cx.listener(|a, _: &sheet::GridTab, w, cx| a.sheet_grid_tab(false, w, cx)))
            .on_action(
                cx.listener(|a, _: &sheet::GridTabBack, w, cx| a.sheet_grid_tab(true, w, cx)),
            )
            .on_action(cx.listener(|this, command: &menus::Command, w, cx| {
                if this.dialog.is_none() && !crate::prompt::open(cx) {
                    this.action(command.0, w, cx);
                }
            }))
            .capture_key_down(cx.listener(Self::palette_key))
            .on_key_down(cx.listener(Self::key))
            .on_modifiers_changed(cx.listener(|this, e: &ModifiersChangedEvent, _, cx| {
                this.word_modifiers(crate::word_hover::link_modifier(&e.modifiers), cx)
            }))
            // Files dropped on the window open in tabs, as on main.
            .on_drop(
                cx.listener(|a, paths: &ExternalPaths, w, cx| {
                    a.open(paths.paths().to_vec(), w, cx)
                }),
            )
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
            .map(|e| {
                // The tab bar floats over the document in focus mode,
                // hidden until the pointer goes there.
                let header = self.header(w, cx);
                if focus {
                    e.child(body.mt(px(8.))).child(
                        header
                            .absolute()
                            .top(px(0.))
                            .left(px(0.))
                            .right(px(0.))
                            .bg(tc().chrome)
                            .opacity(0.)
                            .hover(|s| s.opacity(1.)),
                    )
                } else {
                    e.child(header).child(body)
                }
            })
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
                        .bg(tc().raised)
                        .p(px(10.))
                        .child(self.status.clone())
                        .child(tool("Dismiss", "X", cx)),
                )
            })
            .when_some(self.palette.as_ref(), |d, p| {
                d.child(self.palette_layer(p, w, cx))
            })
            .children(self.word_layer(cx))
            .children(self.update_panel(cx))
            .children(crate::window_frame::resize_edges(w))
            .children(self.setup_layer(cx))
            .children(self.settings_layer(w, cx))
            .children(crate::prompt::layer(w, cx))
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
                .text_color(tc().fg_muted)
        };
        let control = |id: &'static str| item(id).cursor_pointer().hover(|s| s.bg(tc().hover));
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
            .bg(tc().raised)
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
                                // The Markdown preview can't replace: its source does, as on main.
                                if matches!(this.tabs.get(this.active), Some(File::Other(n)) if matches!(n.model, Model::Source { .. }))
                                {
                                    return this.action("Replace", w, cx);
                                }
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
                            .text_color(tc().fg_faint)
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

#[cfg(test)]
mod a11y_tests {
    #[test]
    fn controls_have_readable_names() {
        assert_eq!(super::a11y_name("AlignCenter"), "Align center");
        assert_eq!(super::a11y_name("PanelLeft"), "Toggle sidebar");
        assert_eq!(super::a11y_name("Save As"), "Save As");
        assert_eq!(super::a11y_name("Bold"), "Bold");
    }
}
