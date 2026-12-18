#[path = "autosave.rs"]
pub(crate) mod autosave;
#[path = "equation.rs"]
pub(crate) mod equation;
#[path = "native_ui.rs"]
mod native_ui;
#[path = "new_file.rs"]
pub(crate) mod new_file;
#[path = "palette.rs"]
pub mod palette;
#[path = "pdf_nav.rs"]
pub(crate) mod pdf_nav;
#[path = "pdf_ui.rs"]
pub(crate) mod pdf_ui;
#[path = "settings.rs"]
pub(crate) mod settings;
#[path = "settings_ai.rs"]
pub(crate) mod settings_ai;
#[path = "settings_computers.rs"]
pub(crate) mod settings_computers;
#[path = "settings_latex.rs"]
pub(crate) mod settings_latex;
#[path = "setup.rs"]
pub(crate) mod setup;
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
#[path = "word_focus.rs"]
pub mod word_focus;
#[path = "word_history.rs"]
pub(crate) mod word_history;
#[path = "word_inspector.rs"]
pub(crate) mod word_inspector;
// Geometry and colors follow src/styles/app.css and the Word inspector.

/// When a file was opened, as Home says it: "Just now", "5m", "3h", "Tue" or "Dec 4".
pub(crate) fn relative_time(at_ms: i64, now_ms: i64) -> String {
    let diff = now_ms - at_ms;
    let (min, hour, day) = (60_000, 3_600_000, 86_400_000);
    if diff < min {
        return "Just now".into();
    }
    if diff < hour {
        return format!("{}m", diff / min);
    }
    if diff < day {
        return format!("{}h", diff / hour);
    }
    let local = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
    let Ok(date) =
        time::OffsetDateTime::from_unix_timestamp(at_ms / 1000).map(|d| d.to_offset(local))
    else {
        return String::new();
    };
    if diff < 7 * day {
        return date.weekday().to_string()[..3].to_owned();
    }
    let month = &date.month().to_string()[..3];
    if diff > 300 * day {
        format!("{month} {}, {}", date.day(), date.year())
    } else {
        format!("{month} {}", date.day())
    }
}

/// A Recent card's picture: the file's preview when one was drawn, otherwise
/// the shape of what it is (a page, a slide, a sheet, a folder) with its icon.
fn thumb(kind: Option<&str>, shot: Option<PathBuf>, folder: bool) -> Div {
    let c = tc();
    let frame = div()
        .h(px(150.))
        .w_full()
        .flex()
        .justify_center()
        .overflow_hidden()
        .rounded(px(10.))
        .bg(if c.dark { c.block } else { c.field });
    if folder {
        return frame
            .items_center()
            .child(icon("FolderOpen").size(px(34.)).text_color(c.fg_faint));
    }
    let shape = match kind {
        Some("pptx") => "slide",
        Some("xlsx" | "csv") => "sheet",
        Some("image") => "image",
        _ => "page",
    };
    let paper = || {
        div()
            .bg(white())
            .rounded(px(2.))
            .shadow_md()
            .overflow_hidden()
    };
    if let Some(shot) = shot {
        let w = match shape {
            "page" => 118.,
            "image" => 150.,
            _ => 168.,
        };
        let pic = paper().w(px(w)).child(img(shot).w(px(w)));
        return if shape == "page" {
            frame.items_end().child(pic.mb(px(-10.)))
        } else {
            frame.items_center().child(pic)
        };
    }
    let icon_name = settings::kind_icon(kind.unwrap_or(""));
    match shape {
        "page" => frame.items_end().child(
            paper()
                .w(px(92.))
                .h(px(128.))
                .mb(px(-10.))
                .relative()
                .child(
                    col()
                        .gap(px(6.))
                        .pt(px(16.))
                        .px(px(14.))
                        .child(
                            div()
                                .h(px(5.))
                                .w(relative(0.6))
                                .mb(px(3.))
                                .rounded(px(2.))
                                .bg(rgb(0xd4d4d8)),
                        )
                        .child(div().h(px(3.)).rounded(px(2.)).bg(rgb(0xe4e4e7)))
                        .child(
                            div()
                                .h(px(3.))
                                .w(relative(0.85))
                                .rounded(px(2.))
                                .bg(rgb(0xe4e4e7)),
                        )
                        .child(
                            div()
                                .h(px(3.))
                                .w(relative(0.7))
                                .rounded(px(2.))
                                .bg(rgb(0xe4e4e7)),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .bottom(px(26.))
                        .left(px(37.))
                        .child(icon(icon_name).size(px(18.)).text_color(rgb(0x8e8e93))),
                ),
        ),
        other => frame.items_center().child(
            paper()
                .w(px(if other == "image" { 120. } else { 144. }))
                .h(px(match other {
                    "slide" => 81.,
                    "sheet" => 96.,
                    _ => 90.,
                }))
                .flex()
                .items_center()
                .justify_center()
                .when(other == "image", |d| d.bg(rgb(0xf1f1f2)))
                .child(icon(icon_name).size(px(22.)).text_color(rgb(0x8e8e93))),
        ),
    }
}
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
/// What a menu item does when chosen.
type MenuAction = Box<dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>)>;

/// A control's name for screen readers, from its command or icon:
/// "PanelLeft" reads as "Toggle sidebar", "AlignCenter" as "Align center".
pub(crate) fn a11y_name(id: &str) -> SharedString {
    let named = match id {
        "PanelLeft" | "Outline" => "Toggle sidebar",
        "PanelRight" | "Inspector" => "Toggle inspector",
        "Quit" => "Close window",
        "New menu" => "New",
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
            // Pictures opened together share one tab, as on main.
            let Some(entry) = self.strip_entry(i, cx) else {
                continue;
            };
            let (active, set, dirty) = (entry.active, entry.set, entry.dirty);
            tabs = tabs.child(
                row()
                    .id(("tab", i))
                    .role(Role::Tab)
                    .aria_label(SharedString::from(entry.title.clone()))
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
                    // Dragging a tab over another moves it there, as on main.
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |a, _, _, _| a.tab_drag = Some(i)),
                    )
                    .on_mouse_move(cx.listener(move |a, e: &MouseMoveEvent, w, cx| {
                        if e.pressed_button == Some(MouseButton::Left)
                            && let Some(from) = a.tab_drag
                            && from != i
                            && from < a.tabs.len()
                        {
                            a.move_tab(from, i, w, cx);
                            a.tab_drag = Some(i);
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |a, e: &MouseDownEvent, _, cx| {
                            a.tab_menu = Some((i, e.position));
                            cx.notify()
                        }),
                    )
                    .child(icon(t.icon()).text_color(tc().fg_muted))
                    .child(div().max_w(px(170.)).truncate().child(entry.title.clone()))
                    .child(
                        row()
                            .id(("close", i))
                            .role(Role::Button)
                            .aria_label(SharedString::from(format!("Close {}", entry.title)))
                            .when(!active && !dirty, |e| {
                                e.opacity(0.).group_hover("tab", |s| s.opacity(1.))
                            })
                            .size(px(18.))
                            .justify_center()
                            .text_color(tc().fg_faint)
                            .rounded(px(5.))
                            .hover(|s| s.bg(tc().hover))
                            .on_click(cx.listener(move |a, _, w, cx| {
                                cx.stop_propagation();
                                if a.busy {
                                } else if let Some(set) = set {
                                    a.close_set(set, w, cx)
                                } else {
                                    a.activate(i, w, cx);
                                    a.action("Close", w, cx)
                                }
                            }))
                            .when_else(
                                dirty,
                                |e| e.child("•"),
                                |e| e.child(icon("X").size(px(12.))),
                            ),
                    ),
            );
        }
        bar = bar
            .child(tabs)
            .child(
                tool("New menu", "Plus", cx)
                    // The menu opens under the button, wherever the tabs leave it.
                    .on_click(cx.listener(|a, e: &ClickEvent, _, _| {
                        a.new_menu_x = (f32::from(e.position().x) - 14.).max(8.)
                    }))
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
            bar = bar.children(self.share_buttons(cx));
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
    fn home(&self, cx: &Context<Self>) -> Stateful<Div> {
        let c = tc();
        let now = time::OffsetDateTime::now_utc().unix_timestamp() * 1000;
        let days = i64::from(self.prefs.recent_days.max(1));
        // Main keeps a file on Home for Settings' days after it was last opened.
        let recent: Vec<&PathBuf> = self
            .prefs
            .recent
            .iter()
            .filter(|p| {
                self.prefs
                    .recent_opened
                    .get(*p)
                    .is_none_or(|at| now - at <= days * 86_400_000)
            })
            .collect();
        let group_of = |p: &std::path::Path| {
            let kind = settings::kind_of(&p.to_string_lossy()).unwrap_or("");
            match kind {
                "docx" | "pptx" | "xlsx" | "csv" => "office",
                "md" | "txt" => "notes",
                "pdf" => "pdf",
                "image" => "image",
                "latex" => "latex",
                _ => {
                    if p.is_dir() {
                        "folder"
                    } else {
                        ""
                    }
                }
            }
        };
        let groups: Vec<(&str, &str, &str)> = [
            ("office", "Office", "Office files"),
            ("notes", "Notes", "notes"),
            ("pdf", "PDF", "PDFs"),
            ("image", "Images", "images"),
            ("latex", "LaTeX", "LaTeX files"),
        ]
        .into_iter()
        .filter(|g| g.0 != "latex" || self.prefs.latex_on())
        .collect();
        let filter = groups.iter().find(|g| g.0 == self.home_filter).map(|g| g.0);
        let shown: Vec<&PathBuf> = recent
            .iter()
            .copied()
            .filter(|p| filter.is_none_or(|f| group_of(p) == f))
            .collect();
        let mut new = row().mt(px(16.)).gap(px(4.)).flex_wrap().justify_center();
        for (cmd, label, icon_name) in [
            ("Document", "Document", "FileText"),
            ("Presentation", "Presentation", "Presentation"),
            ("Workbook", "Workbook", "FileSpreadsheet"),
            ("Markdown", "Markdown", "FileCode"),
            ("Plain text", "Text file", "NotepadText"),
            ("LaTeX", "LaTeX", "Sigma"),
        ] {
            if cmd == "LaTeX" && !self.prefs.latex_on() {
                continue;
            }
            new = new.child(
                button(cmd, cx)
                    // "New document", but "New Markdown" and "New LaTeX".
                    .aria_label(SharedString::from(if matches!(cmd, "Markdown" | "LaTeX") {
                        format!("New {label}")
                    } else {
                        format!("New {}", label.to_lowercase())
                    }))
                    .h(px(30.))
                    .px(px(11.))
                    .gap(px(7.))
                    .child(icon(icon_name).size(px(15.)).text_color(c.fg_faint))
                    .child(label),
            );
        }
        let mut tabs = row().gap(px(2.));
        for (id, label) in std::iter::once(("all", "All")).chain(groups.iter().map(|g| (g.0, g.1)))
        {
            let on = filter.unwrap_or("all") == id;
            tabs = tabs.child(
                row()
                    .id(SharedString::from(format!("home-filter-{id}")))
                    .role(Role::Tab)
                    .aria_label(label)
                    .aria_selected(on)
                    .h(px(26.))
                    .px(px(9.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .text_color(if on { c.fg } else { c.fg_muted })
                    .when(on, |d| d.bg(c.selected))
                    .hover(|s| s.bg(c.hover).text_color(c.fg))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.home_filter = id;
                        cx.notify()
                    }))
                    .child(label),
            );
        }
        let previews = self.previews.as_ref();
        let mut grid = div()
            .w_full()
            .flex()
            .flex_wrap()
            .gap_x(px(16.))
            .gap_y(px(20.));
        for (i, p) in shown.iter().enumerate() {
            let path = (*p).clone();
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.display().to_string());
            let kind = settings::kind_of(&name);
            let when = self
                .prefs
                .recent_opened
                .get(*p)
                .map(|at| relative_time(*at, now))
                .unwrap_or_default();
            let shot = previews
                .and_then(|ix| crate::previews::find(ix, p))
                .cloned();
            let open = path.clone();
            let menu_path = path.clone();
            let menu_open = self.home_menu.as_ref() == Some(&path);
            grid = grid.child(
                col()
                    .id(("recent", i))
                    .relative()
                    .w(px(190.))
                    .gap(px(8.))
                    .group("recent")
                    .child(
                        col()
                            .id(("recent-card", i))
                            .role(Role::Button)
                            .aria_label(SharedString::from(format!("{name}, {when}")))
                            .gap(px(8.))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.open(vec![open.clone()], w, cx)
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, _, _, cx| {
                                    this.home_menu = Some(menu_path.clone());
                                    cx.notify()
                                }),
                            )
                            .child(thumb(kind, shot, p.is_dir()))
                            .child(
                                row()
                                    .gap(px(8.))
                                    .px(px(2.))
                                    .min_w_0()
                                    .child(
                                        icon(if p.is_dir() {
                                            "FolderOpen"
                                        } else {
                                            settings::kind_icon(kind.unwrap_or(""))
                                        })
                                        .size(px(13.))
                                        .text_color(c.fg_faint),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(c.fg)
                                            .child(name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(c.fg_faint)
                                            .whitespace_nowrap()
                                            .child(when),
                                    ),
                            ),
                    )
                    .child(
                        row()
                            .id(("recent-more", i))
                            .role(Role::Button)
                            .aria_label(SharedString::from(format!("More for {name}")))
                            .absolute()
                            .top(px(6.))
                            .right(px(6.))
                            .size(px(26.))
                            .justify_center()
                            .rounded(px(7.))
                            .bg(c.raised)
                            .text_color(c.fg_muted)
                            .cursor_pointer()
                            .when(!menu_open, |d| {
                                d.opacity(0.).group_hover("recent", |s| s.opacity(1.))
                            })
                            .hover(|s| s.text_color(c.fg))
                            .on_click({
                                let path = path.clone();
                                cx.listener(move |this, _, _, cx| {
                                    this.home_menu = if this.home_menu.as_ref() == Some(&path) {
                                        None
                                    } else {
                                        Some(path.clone())
                                    };
                                    cx.notify()
                                })
                            })
                            .child(icon("Ellipsis").size(px(15.))),
                    )
                    .when(menu_open, |d| d.child(self.recent_menu(&path, cx))),
            );
        }
        let none = if recent.is_empty() {
            "Files and folders you open show up here.".to_owned()
        } else {
            format!(
                "No recent {}.",
                groups
                    .iter()
                    .find(|g| Some(g.0) == filter)
                    .map_or("files", |g| g.2)
            )
        };
        col()
            .id("home")
            .flex_1()
            .items_center()
            .overflow_y_scroll()
            .pt(px(72.))
            .pb(px(48.))
            .child(
                row()
                    .size(px(44.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(c.line)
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
                    .border_color(c.line)
                    .bg(c.field)
                    .child(
                        button("Command palette", cx)
                            .aria_label("Search files and commands")
                            .flex_1()
                            .gap(px(10.))
                            .text_color(c.fg_faint)
                            .child(icon("Search"))
                            .child("Search files and commands")
                            .child(spacer())
                            .child(
                                shortcuts::hint(&self.prefs.shortcuts, "Command palette")
                                    .unwrap_or_default(),
                            ),
                    )
                    .child(tool("Browse", "FolderOpen", cx).aria_label("Open a file or folder…"))
                    .child(
                        tool("Join shared file…", "Users", cx)
                            .aria_label("Join a shared document…"),
                    ),
            )
            .child(new)
            .child(
                col()
                    .mt(px(56.))
                    .max_w(px(900.))
                    .w(relative(0.8))
                    .gap(px(10.))
                    .child(
                        row()
                            .child(div().flex_1().text_color(c.fg_muted).child("Recent"))
                            .when(!groups.is_empty(), |d| d.child(tabs)),
                    )
                    .when(shown.is_empty(), |e| {
                        e.child(
                            row()
                                .justify_center()
                                .h(px(100.))
                                .rounded(px(12.))
                                .border_1()
                                .border_color(c.line)
                                .text_color(c.fg_muted)
                                .child(none),
                        )
                    })
                    .when(!shown.is_empty(), |e| e.child(grid)),
            )
    }

    /// A Recent card's menu: Open, Reveal and Remove from Recent, as on main.
    fn recent_menu(&self, path: &std::path::Path, cx: &Context<Self>) -> Stateful<Div> {
        let c = tc();
        let item = |id: &'static str, label: &'static str, f: MenuAction| {
            row()
                .id(id)
                .role(Role::MenuItem)
                .aria_label(label)
                .h(px(28.))
                .px(px(10.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(c.hover))
                .on_click(cx.listener(move |this, _, w, cx| {
                    this.home_menu = None;
                    f(this, w, cx);
                    cx.notify()
                }))
                .child(label)
        };
        let (a, b, d) = (path.to_path_buf(), path.to_path_buf(), path.to_path_buf());
        col()
            .id("recent-menu")
            .role(Role::Menu)
            .absolute()
            .top(px(36.))
            .right(px(6.))
            .w(px(200.))
            .p(px(4.))
            .rounded(px(9.))
            .bg(c.raised)
            .border_1()
            .border_color(c.line)
            .shadow_lg()
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.home_menu = None;
                cx.notify()
            }))
            .child(item(
                "recent-open",
                "Open",
                Box::new(move |this, w, cx| this.open(vec![a.clone()], w, cx)),
            ))
            .child(item(
                "recent-reveal",
                if cfg!(target_os = "macos") {
                    "Show in Finder"
                } else if cfg!(windows) {
                    "Show in File Explorer"
                } else {
                    "Show in folder"
                },
                Box::new(move |_, _, cx| cx.reveal_path(&b)),
            ))
            .child(div().h(px(1.)).my(px(4.)).bg(c.line))
            .child(item(
                "recent-remove",
                "Remove from Recent",
                Box::new(move |this, _, _| {
                    this.prefs.recent.retain(|p| *p != d);
                    this.prefs.recent_opened.remove(&d);
                    crate::previews::prune(&this.prefs.recent);
                    this.save_preferences();
                }),
            ))
    }
    pub(crate) fn tex_dialog_open(&self) -> bool {
        self.menu == tex_ui::INSTALL_MENU || self.menu == tex_ui::REMOVE_MENU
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
            "New menu" => (
                self.new_menu_x,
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
            "Computers" => (12., 38., &[]),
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
                    "This document looks wrong…",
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
            if name == "LaTeX" && !self.prefs.latex_on() {
                continue;
            }
            let cmd = format!("{}:{name}", self.menu);
            list = list.child(
                button(cmd, cx)
                    .role(Role::MenuItem)
                    .aria_label(name)
                    .px(px(10.))
                    .child(name),
            )
        }
        layer.child(list)
    }
}
impl Render for Workspace {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(file) = self.tabs.get_mut(self.active)
            && let Err(e) = file.flush_share()
        {
            file.finish_share(
                sharing::Status::Disconnected,
                Some(format!("Sharing stopped: {e}")),
            );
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
        if self.folder.as_ref().is_some_and(|f| f.visible) && !focus {
            body = body.children(self.explorer(cx));
        }
        let view = self.word_view();
        self.sync_composer(w, cx);
        if let Some(File::Other(_)) = self.tabs.get(self.active) {
            let agents = r && self.agents_shown();
            body = body
                .relative()
                .child(
                    self.native_body([l, r && !agents], w, cx)
                        .flex_1()
                        .min_w_0(),
                )
                .children(self.agents_panel(cx).filter(|_| agents))
                .when(focus, |d| d.child(self.focus_hud(cx)));
        } else if let Some(t) = self.tabs.get_mut(self.active).and_then(File::word_mut) {
            crate::set_title(w, format!("{} — Writan", t.title()));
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
                Self::complete_soon(t.id, w, cx);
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
                body = body.child(
                    self.agents_panel(cx)
                        .map(IntoElement::into_any_element)
                        .unwrap_or_else(|| self.inspector(t, cx)),
                )
            }
        } else {
            crate::set_title(w, "Writan".into());
            if self.previews.is_none() {
                self.previews = Some(crate::previews::index());
            }
            body = body.child(self.home(cx).h_full());
        }
        col()
            .size_full()
            .relative()
            .bg(tc().chrome)
            .text_color(tc().fg)
            .font_family(if self.themes.monospace {
                "monospace"
            } else {
                "Inter"
            })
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
                    // A menu command goes to the document, not the New file picker.
                    this.new_file = None;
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
                    a.tab_drag = None;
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
                    e.child(header)
                        .children(self.sharing_ended_bar(cx))
                        .child(body)
                }
            })
            .when(
                (!self.menu.is_empty() || self.dialog.is_some()) && !self.tex_dialog_open(),
                |e| e.child(self.popover(cx)),
            )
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
            .children(self.tab_menu_layer(cx))
            .children(crate::window_frame::resize_edges(w))
            .children(self.setup_layer(cx))
            .children(self.new_file_layer(cx))
            .children(self.settings_layer(w, cx))
            // TeX's install and remove dialogs open from Settings and Setup too.
            .when(self.tex_dialog_open(), |e| e.child(self.popover(cx)))
            .children(self.collab_layer(w, cx))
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

    /// Screen readers read a control's label, not the text inside it, so every control
    /// the chrome gives a role also gets a label within the next few calls.
    #[test]
    fn every_chrome_control_has_a_label() {
        let files = [
            ("ui.rs", include_str!("ui.rs")),
            ("setup.rs", include_str!("setup.rs")),
            ("settings.rs", include_str!("settings.rs")),
            ("new_file.rs", include_str!("new_file.rs")),
            ("updates.rs", include_str!("updates.rs")),
            ("folders.rs", include_str!("folders.rs")),
            ("prompt.rs", include_str!("prompt.rs")),
            ("window_frame.rs", include_str!("window_frame.rs")),
        ];
        let roles = [
            "Button",
            "MenuItem",
            "Tab,",
            "Tab)",
            "ListBoxOption",
            "CheckBox",
            "Switch",
        ];
        for (name, text) in files {
            let lines: Vec<&str> = text.lines().collect();
            for (i, line) in lines.iter().enumerate() {
                let control = line.contains(".role(Role::")
                    && roles.iter().any(|r| line.contains(&format!("Role::{r}")));
                if control {
                    let near = &lines[i.saturating_sub(2)..(i + 4).min(lines.len())];
                    assert!(
                        near.iter().any(|l| l.contains("aria_label")),
                        "{name}:{} has a role but no label",
                        i + 1
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod home_tests {
    #[test]
    fn times_read_as_main_writes_them() {
        let now = 1_766_000_000_000;
        assert_eq!(super::relative_time(now - 10_000, now), "Just now");
        assert_eq!(super::relative_time(now - 5 * 60_000, now), "5m");
        assert_eq!(super::relative_time(now - 3 * 3_600_000, now), "3h");
        assert_eq!(super::relative_time(now - 2 * 86_400_000, now).len(), 3);
    }
}

impl Workspace {
    /// Moves tab `from` to `to`, keeping the one in front in front.
    pub fn move_tab(&mut self, from: usize, to: usize, w: &mut Window, cx: &mut Context<Self>) {
        if from >= self.tabs.len() || to >= self.tabs.len() || from == to {
            return;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = moved_index(self.active, from, to);
        self.redraw(w, cx)
    }

    /// A tab's menu, as main's: what can be done with that document.
    fn tab_menu_layer(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let (i, at) = self.tab_menu?;
        let t = self.tabs.get(i)?;
        let c = tc();
        let mut items: Vec<(&'static str, &'static str)> = vec![("Duplicate tab", "Duplicate tab")];
        if t.word().is_some()
            || matches!(t, File::Other(n) if matches!(n.model, Model::Sheet(_) | Model::Slides(_)))
        {
            items.push(("Share\u{2026}", "Share"));
        }
        items.push(("Convert file\u{2026}", "Convert File\u{2026}"));
        items.push(("Copy as Markdown (LLM)", "Copy as Markdown"));
        if self.tabs.len() > 1 {
            items.push((
                "Bundle open files to PDF\u{2026}",
                "Bundle open files to PDF",
            ));
        }
        if t.path().is_some() && t.remote().is_none() {
            items.push((
                if cfg!(target_os = "macos") {
                    "Show in Finder"
                } else if cfg!(windows) {
                    "Show in File Explorer"
                } else {
                    "Show in folder"
                },
                "Reveal",
            ));
            items.push(("Version history\u{2026}", "Version history"));
        }
        items.push(("Close tab", "Close"));
        if self.tabs.len() > 1 {
            items.push(("Close other tabs", "Close other tabs"));
        }
        let mut menu = col()
            .id("tab-menu")
            .role(Role::Menu)
            .absolute()
            .left(at.x)
            .top(at.y + px(4.))
            .w(px(240.))
            .p(px(4.))
            .rounded(px(9.))
            .bg(c.raised)
            .border_1()
            .border_color(c.line)
            .shadow_lg()
            .occlude()
            .on_mouse_down_out(cx.listener(|a, _, _, cx| {
                a.tab_menu = None;
                cx.notify()
            }));
        for (n, (label, cmd)) in items.into_iter().enumerate() {
            if cmd == "Close" {
                menu = menu.child(div().h(px(1.)).my(px(4.)).bg(c.line));
            }
            menu = menu.child(
                row()
                    .id(("tab-menu-item", n))
                    .role(Role::MenuItem)
                    .aria_label(label)
                    .h(px(28.))
                    .px(px(10.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(c.hover))
                    .on_click(cx.listener(move |a, _, w, cx| {
                        a.tab_menu = None;
                        a.activate(i, w, cx);
                        a.action(cmd, w, cx)
                    }))
                    .child(label),
            );
        }
        Some(menu.into_any_element())
    }
}

/// Where tab `active` is after the tab at `from` moves to `to`.
pub(crate) fn moved_index(active: usize, from: usize, to: usize) -> usize {
    if active == from {
        to
    } else if from < active && to >= active {
        active - 1
    } else if from > active && to <= active {
        active + 1
    } else {
        active
    }
}

#[cfg(test)]
mod tab_tests {
    #[test]
    fn the_tab_in_front_stays_in_front() {
        // Tabs a b c d, c in front.
        assert_eq!(super::moved_index(2, 2, 0), 0); // c moves first
        assert_eq!(super::moved_index(2, 0, 3), 1); // a moves past c
        assert_eq!(super::moved_index(2, 3, 1), 3); // d moves before c
        assert_eq!(super::moved_index(2, 0, 1), 2); // a and b swap
    }
}
