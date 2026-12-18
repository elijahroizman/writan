// Settings, as main's src/components/Settings.tsx: a sheet over the app with
// the pages listed on the left under a search, and each page's sections in a
// centred column on the right, each a quiet title over a card of rows. The AI
// agents, Other computers and LaTeX pages are drawn by settings_ai.rs,
// settings_computers.rs and settings_latex.rs.
use super::*;
use crate::theme::{Appearance, Mode, ThemeDef};
use gpui_component::input::{Input, InputState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    General,
    Appearance,
    Shortcuts,
    Autosave,
    History,
    Sidebars,
    Ocr,
    Ai,
    Computers,
    Latex,
    Updates,
    About,
    Licenses,
}

/// Each page: label, icon, group and the words its search finds.
const PAGES: [(Page, &str, &str, Option<&str>, &str); 12] = [
    (
        Page::General,
        "General",
        "SlidersHorizontal",
        None,
        "recent files folders default apps open with command line terminal welcome tour usage data analytics privacy",
    ),
    (
        Page::Appearance,
        "Appearance",
        "Palette",
        None,
        "light dark system theme themes colors app icon dock pages paper white",
    ),
    (
        Page::Shortcuts,
        "Keyboard shortcuts",
        "Keyboard",
        None,
        "keys keyboard shortcuts",
    ),
    (
        Page::Autosave,
        "Autosave",
        "Save",
        Some("Documents"),
        "save automatically delay",
    ),
    (
        Page::History,
        "Version history",
        "History",
        Some("Documents"),
        "versions copies space delete restore",
    ),
    (
        Page::Sidebars,
        "Sidebars",
        "PanelRight",
        Some("Documents"),
        "inspector blocks sections panels order hide show customise customize",
    ),
    (
        Page::Ocr,
        "Scanned PDFs",
        "ScanText",
        Some("Documents"),
        "ocr text recognition languages scans pdf",
    ),
    (
        Page::Latex,
        "LaTeX",
        "Sigma",
        Some("Documents"),
        "latex tex compile pdf engine preview",
    ),
    (
        Page::Ai,
        "AI agents",
        "Bot",
        Some("Collaboration"),
        "ai agents mcp claude code codex address messages background login",
    ),
    (
        Page::Computers,
        "Other computers",
        "Monitor",
        Some("Collaboration"),
        "other computers machines remote server pair pairing code tailscale tailnet folders files serve",
    ),
    (
        Page::Updates,
        "Updates",
        "Download",
        Some("App"),
        "updates stable nightly channel",
    ),
    (
        Page::About,
        "About",
        "Info",
        Some("App"),
        "about version licenses open source privacy",
    ),
];

const PRIVACY_URL: &str = "https://github.com/elijahroizman/writan/blob/main/PRIVACY.md";

/// The kinds of document, as main's catalog: id, short name and extensions.
pub const KINDS: [(&str, &str, &str, &[&str]); 9] = [
    ("docx", "Document", "Word Document", &["docx"]),
    (
        "pptx",
        "Presentation",
        "PowerPoint Presentation",
        &["pptx", "ppt"],
    ),
    ("xlsx", "Workbook", "Excel Workbook", &["xlsx", "xlsm"]),
    ("csv", "CSV", "CSV File", &["csv", "tsv"]),
    ("pdf", "PDF", "PDF Document", &["pdf"]),
    ("md", "Markdown", "Markdown", &["md", "markdown"]),
    ("txt", "Text", "Plain Text", &["txt"]),
    (
        "image",
        "Image",
        "Image",
        &[
            "png", "jpg", "jpeg", "heic", "heif", "webp", "avif", "gif", "bmp", "tif", "tiff",
            "ico", "svg", "emf", "wmf",
        ],
    ),
    ("latex", "LaTeX", "LaTeX Document", &["tex"]),
];

/// The kind of document a file name is, by main's kind ids.
pub fn kind_of(name: &str) -> Option<&'static str> {
    let ext = crate::file::extension(name);
    KINDS
        .iter()
        .find(|k| k.3.contains(&ext.as_str()))
        .map(|k| k.0)
}

/// What Settings remembers while it's open.
pub struct Settings {
    pub page: Page,
    pub search: Entity<InputState>,
    /// Sidebars: the kind of document whose inspector is shown.
    pub sidebar_kind: &'static str,
    /// Sidebars: the block being dragged.
    pub dragging: Option<String>,
    /// Version history: the space every version takes, once counted.
    pub history_usage: Option<u64>,
    /// General: the command line's state, from services' cli_status.
    pub cli: Option<serde_json::Value>,
    /// General: whether each kind opens in Writan, once checked.
    pub defaults: Option<Vec<(String, Option<bool>)>>,
    /// Appearance: the theme whose ⋯ menu is open.
    pub theme_menu: Option<String>,
    /// Appearance: the theme being edited, and whether it's a new one.
    pub editor: Option<ThemeEditor>,
    /// Scanned PDFs: the languages the system reads.
    pub ocr_languages: Option<Vec<String>>,
    /// Licenses: the list, while the page is open, and the package shown.
    pub licenses: Option<crate::licenses::Licenses>,
    pub license_open: Option<usize>,
    pub busy: bool,
}

pub struct ThemeEditor {
    pub theme: ThemeDef,
    pub mode: Appearance,
    pub editing: bool,
    pub name: Entity<InputState>,
    pub fields: Vec<(&'static str, Entity<InputState>)>,
}

impl Settings {
    fn new(page: Page, window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        Self {
            page,
            search: cx.new(|cx| InputState::new(window, cx).placeholder("Search settings")),
            sidebar_kind: "docx",
            dragging: None,
            history_usage: None,
            cli: None,
            defaults: None,
            theme_menu: None,
            editor: None,
            ocr_languages: None,
            licenses: None,
            license_open: None,
            busy: false,
        }
    }
}

fn label_of(page: Page) -> &'static str {
    if page == Page::Licenses {
        return "Open-source licenses";
    }
    PAGES.iter().find(|p| p.0 == page).map_or("", |p| p.1)
}

// ── Controls, as main's ui.tsx

type Handler = Box<dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static>;

fn on(f: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static) -> Handler {
    Box::new(f)
}

#[derive(Clone, Copy, PartialEq)]
enum Variant {
    Plain,
    Primary,
    Quiet,
    Danger,
}

fn btn(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    variant: Variant,
    enabled: bool,
    cx: &Context<Workspace>,
    f: Handler,
) -> Stateful<Div> {
    let c = tc();
    let label = label.into();
    let (bg, fg, hover) = match variant {
        Variant::Plain => (c.field, c.fg, c.field_hover),
        Variant::Primary => (c.accent, c.accent_fg, c.accent),
        Variant::Quiet => (transparent_black(), c.fg_muted, c.hover),
        Variant::Danger => (c.field, c.danger, c.field_hover),
    };
    div()
        .id(id.into())
        .role(Role::Button)
        .aria_label(label.clone())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(7.))
        .h(px(28.))
        .px(px(11.))
        .rounded(px(7.))
        .bg(bg)
        .text_color(fg)
        .whitespace_nowrap()
        .when(variant == Variant::Primary, |d| {
            d.font_weight(FontWeight::MEDIUM)
        })
        .when(!enabled, |d| d.opacity(0.4))
        .when(enabled, |d| {
            d.cursor_pointer()
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(move |this, _, w, cx| f(this, w, cx)))
        })
        .child(label)
}

fn switch(
    id: impl Into<ElementId>,
    checked: bool,
    label: &str,
    enabled: bool,
    cx: &Context<Workspace>,
    f: Handler,
) -> Stateful<Div> {
    let c = tc();
    div()
        .id(id.into())
        .role(Role::Switch)
        .aria_label(SharedString::from(label.to_owned()))
        .aria_toggled(if checked {
            Toggled::True
        } else {
            Toggled::False
        })
        .flex_none()
        .w(px(28.))
        .h(px(16.))
        .rounded_full()
        .p(px(2.))
        .flex()
        .when(checked, |d| d.justify_end())
        .bg(if checked { c.accent } else { c.selected })
        .when(!enabled, |d| d.opacity(0.4))
        .when(enabled, |d| {
            d.cursor_pointer()
                .on_click(cx.listener(move |this, _, w, cx| f(this, w, cx)))
        })
        .child(div().size(px(12.)).rounded_full().bg(if checked {
            c.accent_fg
        } else {
            c.fg_muted
        }))
}

/// Main's Segmented: one choice of a few, side by side.
fn segmented(
    id: &'static str,
    options: &[(&str, Option<&'static str>)],
    selected: usize,
    enabled: bool,
    cx: &Context<Workspace>,
    f: impl Fn(&mut Workspace, usize, &mut Window, &mut Context<Workspace>) + 'static + Clone,
) -> Div {
    let c = tc();
    let mut row = div()
        .flex()
        .flex_none()
        .p(px(2.))
        .gap(px(2.))
        .rounded(px(7.))
        .bg(c.field)
        .when(!enabled, |d| d.opacity(0.4));
    for (i, (label, icon_name)) in options.iter().enumerate() {
        let on = i == selected;
        let f = f.clone();
        row = row.child(
            div()
                .id((id, i))
                .role(Role::RadioButton)
                .aria_label(SharedString::from(label.to_string()))
                .aria_selected(on)
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .h(px(26.))
                .px(px(8.))
                .rounded(px(5.))
                .whitespace_nowrap()
                .text_color(if on { c.accent_ink } else { c.fg_muted })
                .when(on, |d| d.bg(c.accent_soft))
                .when(enabled, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.text_color(c.fg))
                        .on_click(cx.listener(move |this, _, w, cx| f(this, i, w, cx)))
                })
                .children(icon_name.map(|n| icon(n).size(px(14.))))
                .child(label.to_string()),
        );
    }
    row
}

fn checkbox(
    id: impl Into<ElementId>,
    checked: bool,
    label: &str,
    cx: &Context<Workspace>,
    f: Handler,
) -> Stateful<Div> {
    let c = tc();
    div()
        .id(id.into())
        .role(Role::CheckBox)
        .aria_label(SharedString::from(label.to_owned()))
        .aria_toggled(if checked {
            Toggled::True
        } else {
            Toggled::False
        })
        .flex()
        .items_center()
        .gap(px(7.))
        .h(px(26.))
        .cursor_pointer()
        .whitespace_nowrap()
        .on_click(cx.listener(move |this, _, w, cx| f(this, w, cx)))
        .child(
            div()
                .size(px(14.))
                .rounded(px(4.))
                .border_1()
                .flex()
                .items_center()
                .justify_center()
                .border_color(if checked { c.accent } else { c.fg_faint })
                .when(checked, |d| {
                    d.bg(c.accent)
                        .child(icon("Check").size(px(11.)).text_color(c.accent_fg))
                }),
        )
        .child(label.to_owned())
}

/// A section: a quiet title, its actions, an optional hint and a card of rows.
fn section(title: &str, hint: Option<String>, actions: Option<Div>, rows: Vec<AnyElement>) -> Div {
    let c = tc();
    let mut card = div().flex().flex_col().rounded(px(10.)).overflow_hidden();
    card = if c.dark {
        card.bg(c.hover)
    } else {
        card.bg(c.raised).border_1().border_color(c.line)
    };
    let n = rows.len();
    for (i, r) in rows.into_iter().enumerate() {
        card = card.child(
            div()
                .when(i > 0 && i < n, |d| d.border_t_1().border_color(c.line))
                .child(r),
        );
    }
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .min_h(px(28.))
                .mb(px(8.))
                .flex()
                .items_center()
                .gap(px(4.))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(15.))
                        .line_height(px(20.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(title.to_owned()),
                )
                .children(actions),
        )
        .children(hint.map(|h| {
            div()
                .mt(px(-4.))
                .mb(px(10.))
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(c.fg_muted)
                .child(h)
        }))
        .child(card)
}

/// A row: label and one short line on the left, the control on the right.
fn row_of(
    label: impl Into<SharedString>,
    hint: Option<String>,
    control: Option<AnyElement>,
) -> AnyElement {
    let c = tc();
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(20.))
        .min_h(px(60.))
        .px(px(16.))
        .py(px(13.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(div().child(label.into()))
                .children(hint.map(|h| {
                    div()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(c.fg_muted)
                        .child(h)
                })),
        )
        .children(control.map(|ctl| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(ctl)
        }))
        .into_any_element()
}

fn size_text(bytes: u64) -> String {
    let mb = bytes as f64 / 1_048_576.;
    if mb >= 1024. {
        format!("{:.1} GB", mb / 1024.)
    } else if mb >= 1. {
        format!("{mb:.0} MB")
    } else {
        format!("{} KB", bytes.div_ceil(1024))
    }
}

impl Workspace {
    /// Opens Settings at `page`, or the last page shown.
    pub fn open_settings(
        &mut self,
        page: Option<Page>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu.clear();
        let page = page
            .or(self.settings.as_ref().map(|s| s.page))
            .unwrap_or(Page::General);
        let mut s = Settings::new(page, window, cx);
        // Sidebars starts on the active document's kind.
        if let Some(kind) = self.tabs.get(self.active).and_then(|t| kind_of(t.name())) {
            s.sidebar_kind = match kind {
                "csv" => "xlsx",
                k @ ("docx" | "pptx" | "xlsx" | "pdf" | "md") => k,
                _ => "docx",
            };
        }
        self.settings = Some(s);
        self.settings_page(page, window, cx);
        cx.notify()
    }

    pub fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.as_ref().is_some_and(|s| s.editor.is_some()) {
            self.themes.preview = None;
            self.apply_theme(window, cx);
        }
        self.settings = None;
        self.record_key = None;
        self.focus_editor(window, cx);
        cx.notify()
    }

    /// Shows `page`, and reads what it shows in the background.
    pub fn settings_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &mut self.settings else { return };
        s.page = page;
        s.theme_menu = None;
        match page {
            Page::General => {
                s.cli = serde_json::to_value(writan_services::cli::cli_status(
                    writan_services::Services::new(|_, _| {}),
                ))
                .ok();
                let exts: Vec<String> = KINDS
                    .iter()
                    .filter(|k| k.0 != "latex" || self.prefs.latex_on())
                    .map(|k| k.3[0].to_owned())
                    .collect();
                cx.spawn_in(window, async move |this, cx| {
                    let found = writan_services::remote::client::run(async move {
                        Ok(writan_services::defaults::default_apps(
                            writan_services::Services::new(|_, _| {}),
                            exts,
                        )
                        .await)
                    })
                    .await;
                    let _ = this.update(cx, |this, cx| {
                        if let (Some(s), Ok(found)) = (&mut this.settings, found) {
                            s.defaults = Some(
                                found
                                    .into_iter()
                                    .filter_map(|d| serde_json::to_value(d).ok())
                                    .map(|d| {
                                        (
                                            d["ext"].as_str().unwrap_or_default().to_owned(),
                                            d["isDefault"].as_bool().or(d["default"].as_bool()),
                                        )
                                    })
                                    .collect(),
                            );
                        }
                        cx.notify()
                    });
                })
                .detach();
            }
            Page::History => {
                let root = crate::storage::history_dir();
                cx.spawn_in(window, async move |this, cx| {
                    let usage = cx
                        .background_executor()
                        .spawn(async move {
                            root.and_then(|r| writan_history::usage(&r).ok())
                                .unwrap_or(0)
                        })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        if let Some(s) = &mut this.settings {
                            s.history_usage = Some(usage)
                        }
                        cx.notify()
                    });
                })
                .detach();
            }
            Page::Licenses if s.licenses.is_none() => s.licenses = Some(crate::licenses::load()),
            Page::Ocr if s.ocr_languages.is_none() => {
                cx.spawn_in(window, async move |this, cx| {
                    let langs = cx
                        .background_executor()
                        .spawn(async { crate::pdf_ocr::system_languages() })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        if let Some(s) = &mut this.settings {
                            s.ocr_languages = Some(langs)
                        }
                        cx.notify()
                    });
                })
                .detach();
            }
            _ => {}
        }
        cx.notify()
    }

    /// Esc closes Settings, or a menu or recording inside it first.
    pub fn settings_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(s) = &mut self.settings else {
            return false;
        };
        if key.key == "escape" {
            if s.theme_menu.take().is_some() || self.record_key.take().is_some() {
                cx.notify();
                return true;
            }
            if s.editor.is_some() {
                s.editor = None;
                self.themes.preview = None;
                self.apply_theme(window, cx);
                return true;
            }
            self.close_settings(window, cx);
            return true;
        }
        if s.page == Page::Shortcuts && self.record_key.is_some() {
            return false;
        }
        // Enter in the search box goes to the first page it finds.
        if key.key == "enter" && s.search.focus_handle(cx).is_focused(window) {
            if let Some(p) = self.matching_pages(cx).first() {
                let p = p.0;
                self.settings_page(p, window, cx);
            }
            return true;
        }
        false
    }

    fn matching_pages(
        &self,
        cx: &App,
    ) -> Vec<&'static (
        Page,
        &'static str,
        &'static str,
        Option<&'static str>,
        &'static str,
    )> {
        let q = self
            .settings
            .as_ref()
            .map(|s| s.search.read(cx).value().trim().to_lowercase())
            .unwrap_or_default();
        PAGES
            .iter()
            .filter(|p| q.is_empty() || p.1.to_lowercase().contains(&q) || p.4.contains(&q))
            .collect()
    }

    /// The Settings sheet over the window.
    pub fn settings_layer(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let s = self.settings.as_ref()?;
        let c = tc();
        let size = window.viewport_size();
        let width = (size.width - px(48.)).min(px(1200.));
        let height = (size.height - px(84.)).min(px(816.));
        let current = if s.page == Page::Licenses {
            Page::About
        } else {
            s.page
        };
        let mut nav = div()
            .id("settings-nav")
            .role(Role::Navigation)
            .aria_label("Settings sections")
            .w(px(252.))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(1.))
            .overflow_y_scroll()
            .px(px(12.))
            .py(px(14.))
            .border_r_1()
            .border_color(c.line)
            .child(
                div()
                    .h(px(32.))
                    .flex_none()
                    .mb(px(10.))
                    .px(px(7.))
                    .rounded(px(8.))
                    .bg(c.hover)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_color(c.fg_faint)
                    .child(icon("Search").size(px(13.)))
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&s.search).appearance(false).h(px(28.))),
                    ),
            );
        let pages = self.matching_pages(cx);
        let mut last: Option<&str> = None;
        for p in &pages {
            if p.3 != last
                && let Some(group) = p.3
            {
                nav = nav.child(
                    div()
                        .pt(px(14.))
                        .pb(px(4.))
                        .px(px(8.))
                        .text_size(px(12.))
                        .text_color(c.fg_faint)
                        .child(group),
                );
            }
            last = p.3;
            let on = p.0 == current;
            let page = p.0;
            nav = nav.child(
                div()
                    .id(("settings-page", page as usize))
                    .role(Role::Tab)
                    .aria_label(p.1)
                    .aria_selected(on)
                    .h(px(30.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(9.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .text_color(if on { c.fg } else { c.fg_muted })
                    .when(on, |d| d.bg(c.selected))
                    .hover(|s| s.bg(c.hover).text_color(c.fg))
                    .on_click(cx.listener(move |this, _, w, cx| this.settings_page(page, w, cx)))
                    .child(
                        icon(p.2)
                            .size(px(15.))
                            .text_color(if on { c.fg } else { c.fg_faint }),
                    )
                    .child(p.1),
            );
        }
        if pages.is_empty() {
            nav = nav.child(
                div()
                    .m(px(8.))
                    .text_size(px(12.))
                    .text_color(c.fg_faint)
                    .child("No settings match."),
            );
        }
        let restore = self.restorable(s.page);
        let header = div()
            .h(px(52.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(2.))
            .pl(px(22.))
            .pr(px(14.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_color(c.fg_muted)
                    .child(icon("Settings").size(px(13.)))
                    .child("Settings")
                    .child(icon("ChevronRight").size(px(13.)).text_color(c.fg_faint))
                    .when(s.page == Page::Licenses, |d| {
                        d.child(
                            div()
                                .id("crumb-about")
                                .cursor_pointer()
                                .hover(|s| s.text_color(c.fg))
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.settings_page(Page::About, w, cx)
                                }))
                                .child("About"),
                        )
                        .child(icon("ChevronRight").size(px(13.)).text_color(c.fg_faint))
                    })
                    .child(
                        div()
                            .text_color(c.fg)
                            .whitespace_nowrap()
                            .child(label_of(s.page)),
                    ),
            )
            .when_some(restore, |d, changed| {
                d.child(
                    div()
                        .id("settings-restore")
                        .role(Role::Button)
                        .aria_label("Restore defaults")
                        .size(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(7.))
                        .text_color(c.fg_muted)
                        .when(!changed, |d| d.opacity(0.4))
                        .when(changed, |d| {
                            d.cursor_pointer()
                                .hover(|s| s.bg(c.hover).text_color(c.fg))
                                .on_click(cx.listener(|this, _, w, cx| this.ask_restore(w, cx)))
                        })
                        .child(icon("RotateCcw").size(px(15.))),
                )
            })
            .child(
                div()
                    .id("settings-close")
                    .role(Role::Button)
                    .aria_label("Close (Esc)")
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.))
                    .cursor_pointer()
                    .text_color(c.fg_muted)
                    .hover(|s| s.bg(c.hover).text_color(c.fg))
                    .on_click(cx.listener(|this, _, w, cx| this.close_settings(w, cx)))
                    .child(icon("X").size(px(16.))),
            );
        let body = match s.page {
            Page::General => self.general_page(cx),
            Page::Appearance => self.appearance_page(cx),
            Page::Shortcuts => vec![self.shortcuts(div(), cx).into_any_element()],
            Page::Autosave => self.autosave_page(cx),
            Page::History => self.history_page(cx),
            Page::Sidebars => self.sidebars_page(cx),
            Page::Ocr => self.ocr_page(cx),
            Page::Ai => vec![self.settings_ai(cx).into_any_element()],
            Page::Computers => vec![self.settings_computers(cx).into_any_element()],
            Page::Latex => vec![self.settings_latex(cx).into_any_element()],
            Page::Updates => self.updates_page(cx),
            Page::About => self.about_page(cx),
            Page::Licenses => self.licenses_page(cx),
        };
        let page = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(header)
            .child(
                div()
                    .id(("settings-scroll", s.page as usize))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pt(px(18.))
                    .px(px(24.))
                    .pb(px(48.))
                    .child(
                        div()
                            .w_full()
                            .max_w(px(640.))
                            .mx_auto()
                            .flex()
                            .flex_col()
                            .gap(px(30.))
                            .children(body),
                    ),
            );
        Some(
            div()
                .id("settings-layer")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(if c.dark {
                    rgba(0x00000099)
                } else {
                    rgba(0x00000059)
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, w, cx| this.close_settings(w, cx)),
                )
                .child(
                    div()
                        .id("settings")
                        .role(Role::Dialog)
                        .aria_label("Settings")
                        .w(width)
                        .h(height)
                        .flex()
                        .rounded(px(14.))
                        .bg(c.panel)
                        .border_1()
                        .border_color(c.line)
                        .shadow_lg()
                        .overflow_hidden()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(nav)
                        .child(page),
                )
                .children(self.theme_editor_layer(cx))
                .into_any_element(),
        )
    }

    /// Whether the page has defaults to restore, and whether it's off them.
    fn restorable(&self, page: Page) -> Option<bool> {
        let p = &self.prefs;
        let d = crate::storage::Preferences::default();
        Some(match page {
            Page::General => p.recent_days != d.recent_days,
            Page::Appearance => {
                p.theme_mode != Mode::System
                    || p.app_icon != d.app_icon
                    || p.theme_light != d.theme_light
                    || p.theme_dark != d.theme_dark
                    || p.real_pages
                    || p.pdf_real_pages
            }
            Page::Shortcuts => !p.shortcuts.is_empty(),
            Page::Autosave => {
                p.autosave != d.autosave
                    || p.autosave_delay != d.autosave_delay
                    || !p.autosave_kinds.is_empty()
            }
            Page::History => p.history != d.history,
            Page::Sidebars => p.inspector != d.inspector || !p.sidebars.is_empty(),
            Page::Latex => p.preview_delay != d.preview_delay,
            _ => return None,
        })
    }

    fn ask_restore(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.settings.as_ref().map(|s| s.page) else {
            return;
        };
        let label = label_of(page);
        let mut ask = crate::prompt::Ask::confirm(
            format!("Restore the defaults for {label}?"),
            Some(&format!(
                "{label} goes back to how it was when Writan was new."
            )),
            "Restore",
            false,
        );
        ask.kind = crate::prompt::Kind::Warning;
        self.ask(ask, w, cx, move |this, answer, w, cx| {
            if answer != 1 {
                return;
            }
            let d = crate::storage::Preferences::default();
            let p = &mut this.prefs;
            match page {
                Page::General => p.recent_days = d.recent_days,
                Page::Appearance => {
                    p.theme_mode = Mode::System;
                    p.theme_light = d.theme_light.clone();
                    p.theme_dark = d.theme_dark.clone();
                    p.real_pages = false;
                    p.pdf_real_pages = false;
                    let icon = d.app_icon.clone();
                    this.set_icon(&icon, w);
                }
                Page::Shortcuts => {
                    p.shortcuts.clear();
                    menus::install(cx, &this.prefs.shortcuts);
                }
                Page::Autosave => {
                    p.autosave = d.autosave;
                    p.autosave_delay = d.autosave_delay;
                    p.autosave_kinds.clear();
                }
                Page::History => p.history = d.history,
                Page::Sidebars => {
                    p.inspector = d.inspector.clone();
                    p.sidebars.clear();
                }
                Page::Latex => p.preview_delay = d.preview_delay,
                _ => {}
            }
            this.save_preferences();
            this.apply_theme(w, cx);
        });
    }

    fn set_icon(&mut self, variant: &str, window: &mut Window) {
        #[cfg(windows)]
        let owner = {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            HasWindowHandle::window_handle(window)
                .ok()
                .and_then(|h| match h.as_raw() {
                    RawWindowHandle::Win32(win) => Some(win.hwnd.get()),
                    _ => None,
                })
        };
        #[cfg(not(windows))]
        let owner = {
            let _ = window;
            None
        };
        self.prefs.app_icon = variant.to_owned();
        self.save_preferences();
        if let Err(e) = writan_services::icon::set_app_icon(owner, variant, None) {
            self.status = e
        }
    }

    // ── General

    fn general_page(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let s = self.settings.as_ref().unwrap();
        let p = &self.prefs;
        let days = [1u32, 3, 7, 30];
        let count = self.prefs.recent.len();
        let mut files = vec![
            row_of(
                "Keep recent files",
                Some("How long Home lists a file or folder after you last open it.".into()),
                Some(
                    segmented(
                        "recent-days",
                        &days.map(|d| {
                            (
                                if d == 1 {
                                    "1 day"
                                } else {
                                    ["", "", "", "3 days", "", "", "", "7 days"]
                                        .get(d as usize)
                                        .copied()
                                        .unwrap_or("30 days")
                                },
                                None,
                            )
                        }),
                        days.iter().position(|d| *d == p.recent_days).unwrap_or(1),
                        true,
                        cx,
                        move |this, i, _, cx| {
                            this.prefs.recent_days = days[i];
                            this.save_preferences();
                            cx.notify()
                        },
                    )
                    .into_any_element(),
                ),
            ),
            row_of(
                "Recent list",
                Some(if count == 0 {
                    "Nothing on Home yet.".into()
                } else {
                    format!(
                        "{} on Home. Clearing leaves the files where they are.",
                        if count == 1 {
                            "1 file".into()
                        } else {
                            format!("{count} files")
                        }
                    )
                }),
                Some(
                    btn(
                        "clear-recent",
                        "Clear file history",
                        Variant::Plain,
                        count > 0,
                        cx,
                        on(|this, _, cx| {
                            this.prefs.recent.clear();
                            this.prefs.recent_opened.clear();
                            crate::previews::prune(&[]);
                            this.save_preferences();
                            cx.notify()
                        }),
                    )
                    .into_any_element(),
                ),
            ),
        ];
        if let Some(cli) = &s.cli
            && (cli["supported"] == true || cli["installed"] == true)
        {
            let path = cli["path"].as_str().unwrap_or_default().to_owned();
            let hint = if cli["taken"] == true {
                format!("Something else is already at {path}.")
            } else if cli["outdated"] == true {
                "This older writan only opens files. Update it for writan status and writan mcp."
                    .into()
            } else if cli["installed"] == true {
                format!(
                    "writan . opens the folder you\u{2019}re in, writan status shows what\u{2019}s running. Installed at {path}."
                )
            } else {
                "Open files and folders from a terminal with writan. Asks for your password.".into()
            };
            let label = if cli["outdated"] == true {
                "Update command"
            } else if cli["installed"] == true {
                "Remove command"
            } else {
                "Install command"
            };
            let control = (cli["supported"] == true && cli["taken"] != true).then(|| {
                let remove = cli["installed"] == true && cli["outdated"] != true;
                btn(
                    "cli",
                    label,
                    Variant::Plain,
                    !s.busy,
                    cx,
                    on(move |this, w, cx| this.cli_change(remove, w, cx)),
                )
                .into_any_element()
            });
            files.push(row_of("Command line", Some(hint), control));
        }
        let mut out = vec![section("Files", None, None, files).into_any_element()];
        // Default apps
        let mut rows: Vec<AnyElement> = vec![];
        let shown: Vec<_> = KINDS
            .iter()
            .filter(|k| k.0 != "latex" || p.latex_on())
            .collect();
        let missing: Vec<String> = s
            .defaults
            .as_ref()
            .map(|d| {
                d.iter()
                    .filter(|(_, on)| *on == Some(false))
                    .map(|(e, _)| e.clone())
                    .collect()
            })
            .unwrap_or_default();
        match &s.defaults {
            None => rows.push(
                div()
                    .px(px(16.))
                    .py(px(13.))
                    .text_size(px(12.))
                    .text_color(tc().fg_muted)
                    .child("Checking default apps…")
                    .into_any_element(),
            ),
            Some(found) => {
                // Linux can't tell which app opens a type.
                let unknown = found.iter().filter(|(_, on)| on.is_none()).count();
                if unknown > 0 {
                    let which = if unknown == found.len() {
                        "these"
                    } else {
                        "some"
                    };
                    rows.push(
                        div()
                            .px(px(16.))
                            .py(px(13.))
                            .text_size(px(12.))
                            .text_color(tc().fg_muted)
                            .child(format!("Couldn\u{2019}t detect the current default app for {which} file types."))
                            .into_any_element(),
                    );
                }
                for k in shown {
                    let state = found
                        .iter()
                        .find(|(e, _)| e == k.3[0])
                        .and_then(|(_, on)| *on);
                    let exts =
                        k.3.iter()
                            .map(|e| format!(".{e}"))
                            .collect::<Vec<_>>()
                            .join(" ");
                    let ext = k.3[0].to_owned();
                    rows.push(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .min_h(px(52.))
                            .px(px(16.))
                            .py(px(10.))
                            .child(
                                div()
                                    .size(px(28.))
                                    .rounded(px(8.))
                                    .bg(tc().hover)
                                    .border_1()
                                    .border_color(tc().line)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(tc().fg_muted)
                                    .child(icon(kind_icon(k.0)).size(px(15.))),
                            )
                            .child(
                                div().flex_1().min_w_0().truncate().child(k.2).child(
                                    div()
                                        .text_color(tc().fg_faint)
                                        .text_size(px(12.))
                                        .child(exts),
                                ),
                            )
                            .child(if state == Some(true) {
                                div()
                                    .text_color(tc().fg_faint)
                                    .child("Opens in Writan")
                                    .into_any_element()
                            } else {
                                btn(
                                    SharedString::from(format!("default-{ext}")),
                                    "Make default",
                                    Variant::Plain,
                                    !s.busy,
                                    cx,
                                    on(move |this, w, cx| {
                                        this.make_default(vec![ext.clone()], w, cx)
                                    }),
                                )
                                .into_any_element()
                            })
                            .into_any_element(),
                    );
                }
            }
        }
        let all = (missing.len() > 1).then(|| {
            div().child(btn(
                "default-all",
                "Make Writan the default for all",
                Variant::Quiet,
                !s.busy,
                cx,
                on(move |this, w, cx| this.make_default(missing.clone(), w, cx)),
            ))
        });
        let hint = if cfg!(target_os = "macos") {
            "Files you double-click in Finder open in Writan."
        } else if cfg!(target_os = "linux") {
            "Files you double-click in your file manager open in Writan."
        } else {
            "Windows asks you to confirm each one in its Settings."
        };
        out.push(section("Default apps", Some(hint.into()), all, rows).into_any_element());
        out.push(
            section(
                "Help",
                None,
                None,
                vec![
                    row_of(
                        "Welcome tour",
                        Some("Show the first-run screen again.".into()),
                        Some(
                            btn(
                                "tour",
                                "Show the tour again",
                                Variant::Plain,
                                true,
                                cx,
                                on(|this, w, cx| {
                                    this.close_settings(w, cx);
                                    this.start_setup(w, cx)
                                }),
                            )
                            .into_any_element(),
                        ),
                    ),
                    row_of(
                        "Help make Writan better",
                        Some(
                            "Send anonymous usage data. Never your documents or their names."
                                .into(),
                        ),
                        Some(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .child(btn(
                                    "privacy-link",
                                    "What Writan collects",
                                    Variant::Quiet,
                                    true,
                                    cx,
                                    on(|_, _, cx| cx.open_url(PRIVACY_URL)),
                                ))
                                .child(switch(
                                    "analytics",
                                    p.analytics.unwrap_or(true),
                                    "Help make Writan better",
                                    true,
                                    cx,
                                    on(|this, _, cx| {
                                        this.prefs.analytics =
                                            Some(!this.prefs.analytics.unwrap_or(true));
                                        this.save_preferences();
                                        cx.notify()
                                    }),
                                ))
                                .into_any_element(),
                        ),
                    ),
                ],
            )
            .into_any_element(),
        );
        out
    }

    fn cli_change(&mut self, remove: bool, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.settings {
            s.busy = true
        }
        cx.spawn_in(w, async move |this, cx| {
            let services = writan_services::Services::new(|_, _| {});
            let done = if remove {
                writan_services::remote::client::run(writan_services::cli::cli_uninstall(services))
                    .await
            } else {
                writan_services::remote::client::run(writan_services::cli::cli_install(services))
                    .await
            };
            let _ = this.update_in(cx, |this, w, cx| {
                if let Some(s) = &mut this.settings {
                    s.busy = false
                }
                if let Err(e) = done {
                    let title = if remove {
                        "Couldn\u{2019}t remove the command"
                    } else {
                        "Couldn\u{2019}t install the command"
                    };
                    let mut ask = crate::prompt::Ask::notice(title, Some(&e));
                    ask.kind = crate::prompt::Kind::Error;
                    drop(crate::prompt::ask(ask, w, cx));
                }
                this.settings_page(Page::General, w, cx)
            });
        })
        .detach()
    }

    fn make_default(&mut self, exts: Vec<String>, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.settings {
            s.busy = true
        }
        cx.spawn_in(w, async move |this, cx| {
            let done =
                writan_services::remote::client::run(writan_services::defaults::set_default_apps(
                    writan_services::Services::new(|_, _| {}),
                    exts,
                ))
                .await;
            let _ = this.update_in(cx, |this, w, cx| {
                if let Some(s) = &mut this.settings {
                    s.busy = false
                }
                if let Err(e) = done {
                    let mut ask = crate::prompt::Ask::notice(e, None);
                    ask.kind = crate::prompt::Kind::Error;
                    drop(crate::prompt::ask(ask, w, cx));
                }
                this.settings_page(Page::General, w, cx)
            });
        })
        .detach()
    }

    // ── Appearance

    fn appearance_page(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let p = &self.prefs;
        let mode = match p.theme_mode {
            Mode::System => 0,
            Mode::Light => 1,
            Mode::Dark => 2,
        };
        let switch_keys = shortcuts::hint(&p.shortcuts, "Switch theme").filter(|k| !k.is_empty());
        let mut rows = vec![
            row_of(
                "Light and dark",
                Some(match switch_keys {
                    Some(k) => format!("System follows your computer. {k} switches."),
                    None => "System follows your computer.".into(),
                }),
                Some(
                    segmented("theme-mode", &[("System", Some("Monitor")), ("Light", Some("Sun")), ("Dark", Some("Moon"))], mode, true, cx, |this, i, w, cx| {
                        this.set_theme_mode([Mode::System, Mode::Light, Mode::Dark][i], w, cx)
                    })
                    .into_any_element(),
                ),
            ),
            row_of(
                "Dark pages in dark mode",
                Some("Word, PowerPoint, Excel and PDF pages turn dark, with their colors worked out to read. Off, they stay white, as they print.".into()),
                Some(switch("dark-pages", !p.real_pages, "Dark pages in dark mode", true, cx, on(|this, w, cx| {
                    this.prefs.real_pages = !this.prefs.real_pages;
                    this.save_preferences();
                    this.sync_pdf_pages();
                    w.refresh();
                    cx.notify()
                })).into_any_element()),
            ),
        ];
        if !p.real_pages {
            rows.push(row_of(
                "Dark PDF pages",
                Some("Off, PDFs stay white while other documents turn dark.".into()),
                Some(
                    switch(
                        "dark-pdf",
                        !p.pdf_real_pages,
                        "Dark PDF pages",
                        true,
                        cx,
                        on(|this, w, cx| {
                            this.prefs.pdf_real_pages = !this.prefs.pdf_real_pages;
                            this.save_preferences();
                            this.sync_pdf_pages();
                            w.refresh();
                            cx.notify()
                        }),
                    )
                    .into_any_element(),
                ),
            ));
        }
        let mut tiles = div().flex().flex_wrap().gap(px(6.));
        for (value, label) in [("dark", "Dark"), ("blue", "Accent"), ("light", "Light")] {
            let on = p.app_icon == value;
            let c = tc();
            tiles = tiles.child(
                div()
                    .id(SharedString::from(format!("icon-{value}")))
                    .role(Role::RadioButton)
                    .aria_label(label)
                    .aria_selected(on)
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(4.))
                    .min_w(px(56.))
                    .pt(px(6.))
                    .px(px(6.))
                    .pb(px(4.))
                    .rounded(px(9.))
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(if on { c.fg } else { c.fg_muted })
                    .when(on, |d| {
                        d.bg(c.accent_soft).border_1().border_color(c.accent)
                    })
                    .hover(|s| s.bg(c.hover))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.set_icon(value, w);
                        cx.notify()
                    }))
                    .child(icon_tile(value, 32.))
                    .child(label),
            );
        }
        rows.push(row_of(
            "App icon",
            Some(
                if cfg!(target_os = "macos") {
                    "Shown in the Dock and Finder."
                } else {
                    "Shown on the window, taskbar and launcher."
                }
                .into(),
            ),
            Some(tiles.into_any_element()),
        ));
        let mut out = vec![section("Appearance", None, None, rows).into_any_element()];
        out.push(self.themes_section(cx));
        out
    }

    fn themes_section(&self, cx: &Context<Self>) -> AnyElement {
        let grid = self.theme_grid(&self.all_themes(), true, cx);
        self.themes_section_with(grid, cx)
    }

    /// A card per theme: its light and dark orbs, and its name, which uses it
    /// for both. With `menus`, each has its ⋯ menu, as in Settings.
    pub fn theme_grid(&self, themes: &[ThemeDef], menus: bool, cx: &Context<Self>) -> Div {
        let c = tc();
        let p = &self.prefs;
        let open_menu = self.settings.as_ref().and_then(|s| s.theme_menu.clone());
        let mut grid = div()
            .flex()
            .flex_wrap()
            .justify_center()
            .gap(px(10.))
            .p(px(12.));
        for t in themes {
            let id = t.id.clone();
            let orb = |mode: Appearance| {
                let (tone, accent) = crate::theme::swatch(t, mode);
                let selected = match mode {
                    Appearance::Light => p.theme_light == t.id,
                    Appearance::Dark => p.theme_dark == t.id,
                };
                let id = id.clone();
                let which = if mode == Appearance::Light {
                    "light"
                } else {
                    "dark"
                };
                div()
                    .id(SharedString::from(format!("orb-{which}-{id}")))
                    .role(Role::Button)
                    .aria_label(SharedString::from(format!(
                        "{}: use for {which} mode only",
                        t.name
                    )))
                    .aria_selected(selected)
                    .size(px(62.))
                    .rounded_full()
                    .border_2()
                    .border_color(if selected {
                        c.accent
                    } else {
                        transparent_black()
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .relative()
                    .on_click(
                        cx.listener(move |this, _, w, cx| this.use_theme(&id, Some(mode), w, cx)),
                    )
                    .child(
                        div()
                            .size(px(50.))
                            .rounded_full()
                            .bg(tone)
                            .border_1()
                            .border_color(c.line)
                            .child(
                                div()
                                    .absolute()
                                    .bottom(px(8.))
                                    .right(px(8.))
                                    .size(px(14.))
                                    .rounded_full()
                                    .bg(accent),
                            ),
                    )
                    .when(selected, |d| {
                        d.child(
                            div()
                                .absolute()
                                .bottom(px(-2.))
                                .right(px(-2.))
                                .size(px(18.))
                                .rounded_full()
                                .bg(c.accent)
                                .text_color(c.accent_fg)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    icon(if mode == Appearance::Light {
                                        "Sun"
                                    } else {
                                        "Moon"
                                    })
                                    .size(px(11.)),
                                ),
                        )
                    })
            };
            let menu_open = open_menu.as_deref() == Some(t.id.as_str());
            let both = t.id.clone();
            let menu_id = t.id.clone();
            let mut card = div()
                .w(px(186.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.))
                .pt(px(16.))
                .px(px(8.))
                .pb(px(6.))
                .rounded(px(10.))
                .bg(c.hover)
                .relative()
                .child(
                    div()
                        .flex()
                        .gap(px(12.))
                        .child(orb(Appearance::Light))
                        .child(orb(Appearance::Dark)),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .child(
                            div()
                                .id(SharedString::from(format!("theme-name-{}", t.id)))
                                .role(Role::Button)
                                .aria_label(SharedString::from(format!(
                                    "Use {} for light and dark",
                                    t.name
                                )))
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .px(px(6.))
                                .h(px(26.))
                                .flex()
                                .items_center()
                                .rounded(px(6.))
                                .cursor_pointer()
                                .hover(|s| s.bg(c.hover))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.use_theme(&both, None, w, cx)
                                }))
                                .child(t.name.clone()),
                        )
                        .when(menus && !t.omarchy, |d| {
                            d.child(
                                div()
                                    .id(SharedString::from(format!("theme-more-{}", t.id)))
                                    .role(Role::Button)
                                    .aria_label(SharedString::from(format!("More for {}", t.name)))
                                    .size(px(24.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .text_color(c.fg_muted)
                                    .when(menu_open, |d| d.bg(c.press))
                                    .hover(|s| s.bg(c.hover))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(s) = &mut this.settings {
                                            s.theme_menu = if s.theme_menu.as_deref()
                                                == Some(menu_id.as_str())
                                            {
                                                None
                                            } else {
                                                Some(menu_id.clone())
                                            };
                                        }
                                        cx.notify()
                                    }))
                                    .child(icon("Ellipsis").size(px(14.))),
                            )
                        }),
                );
            if menu_open {
                card = card.child(self.theme_menu(t, cx));
            }
            grid = grid.child(card);
        }
        grid
    }

    fn themes_section_with(&self, grid: Div, cx: &Context<Self>) -> AnyElement {
        let mut rows = vec![grid.into_any_element()];
        if self.themes.dir.is_some() {
            rows.push(row_of(
                "Themes folder",
                Some("Themes saved here show up as you save them.".into()),
                Some(
                    btn(
                        "themes-folder",
                        if cfg!(target_os = "macos") {
                            "Show in Finder"
                        } else {
                            "Show folder"
                        },
                        Variant::Plain,
                        true,
                        cx,
                        on(|this, _, cx| {
                            if let Some(dir) = &this.themes.dir {
                                cx.reveal_path(dir)
                            }
                        }),
                    )
                    .into_any_element(),
                ),
            ));
        }
        let actions = div()
            .flex()
            .gap(px(4.))
            .child(btn(
                "add-theme",
                "Add theme",
                Variant::Quiet,
                true,
                cx,
                on(|this, w, cx| this.add_theme(w, cx)),
            ))
            .child(btn(
                "create-theme",
                "Create theme",
                Variant::Quiet,
                true,
                cx,
                on(|this, w, cx| {
                    let (current, _) = this.shown_theme();
                    this.edit_theme(copy_of(&current), false, w, cx)
                }),
            ));
        section("Themes", None, Some(actions), rows).into_any_element()
    }

    fn theme_menu(&self, t: &ThemeDef, cx: &Context<Self>) -> Stateful<Div> {
        let c = tc();
        let item = |id: &str, label: &'static str, danger: bool, f: Handler| {
            div()
                .id(SharedString::from(format!("theme-{id}-{label}")))
                .role(Role::MenuItem)
                .h(px(28.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .cursor_pointer()
                .text_color(if danger { c.menu_danger } else { c.fg })
                .hover(|s| s.bg(c.hover))
                .on_click(cx.listener(move |this, _, w, cx| {
                    if let Some(s) = &mut this.settings {
                        s.theme_menu = None
                    }
                    f(this, w, cx)
                }))
                .child(label)
        };
        let mut menu = div()
            .absolute()
            .top(px(130.))
            .right(px(4.))
            .w(px(190.))
            .p(px(4.))
            .flex()
            .flex_col()
            .rounded(px(9.))
            .bg(c.raised)
            .border_1()
            .border_color(c.line)
            .shadow_lg()
            .occlude()
            .id("theme-menu")
            .role(Role::Menu);
        if t.custom {
            let def = t.clone();
            menu = menu.child(item(
                &t.id,
                "Edit…",
                false,
                on(move |this, w, cx| this.edit_theme(def.clone(), true, w, cx)),
            ));
        }
        let def = t.clone();
        menu = menu.child(item(
            &t.id,
            "Duplicate and edit…",
            false,
            on(move |this, w, cx| this.edit_theme(copy_of(&def), false, w, cx)),
        ));
        let def = t.clone();
        menu = menu.child(item(
            &t.id,
            "Export…",
            false,
            on(move |this, w, cx| this.export_theme(&def, w, cx)),
        ));
        if t.custom || t.published {
            let def = t.clone();
            menu = menu.child(item(
                &t.id,
                "Delete",
                true,
                on(move |this, w, cx| this.delete_theme(&def, w, cx)),
            ));
        }
        menu
    }

    fn delete_theme(&mut self, t: &ThemeDef, w: &mut Window, cx: &mut Context<Self>) {
        let detail = if t.published {
            "Its file, and any background picture beside it, is deleted from the themes folder. You can\u{2019}t undo this."
        } else {
            "You can\u{2019}t undo this. If you exported it, you can add it again from its file."
        };
        let id = t.id.clone();
        let ask = crate::prompt::Ask::confirm(
            format!("Delete the theme \u{201c}{}\u{201d}?", t.name),
            Some(detail),
            "Delete",
            true,
        );
        self.ask(ask, w, cx, move |this, answer, w, cx| {
            if answer == 1 {
                this.remove_theme(&id, w, cx)
            }
        })
    }

    fn export_theme(&mut self, t: &ThemeDef, w: &mut Window, cx: &mut Context<Self>) {
        let name: String = t
            .name
            .chars()
            .filter(|c| !"\\/:*?\"<>|".contains(*c))
            .collect();
        let name = format!(
            "{}.json",
            if name.trim().is_empty() {
                "theme"
            } else {
                name.trim()
            }
        );
        let text = format!(
            "{}\n",
            serde_json::to_string_pretty(&crate::theme::theme_file(t)).unwrap_or_default()
        );
        let prompt = cx.prompt_for_new_path(&std::env::home_dir().unwrap_or_default(), Some(&name));
        cx.spawn_in(w, async move |this, cx| {
            if let Ok(Ok(Some(path))) = prompt.await {
                let done = std::fs::write(&path, text);
                let _ = this.update(cx, |this, cx| {
                    if let Err(e) = done {
                        this.status = format!("Couldn\u{2019}t export the theme · {e}")
                    }
                    cx.notify()
                });
            }
        })
        .detach()
    }

    /// Main's Add theme: a theme file from Writan, T3 Code or VS Code.
    fn add_theme(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Add theme".into()),
        });
        cx.spawn_in(w, async move |this, cx| {
            let Ok(Ok(Some(paths))) = prompt.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let read = std::fs::read(&path)
                .map_err(|e| e.to_string())
                .and_then(|b| {
                    let text = String::from_utf8_lossy(&b)
                        .trim_start_matches('\u{feff}')
                        .to_owned();
                    let stem = path
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    crate::theme::parse_theme_file(&text, &stem)
                });
            let _ = this.update_in(cx, |this, w, cx| match read {
                Ok(mut def) => {
                    def.id = new_theme_id();
                    let id = def.id.clone();
                    this.save_theme(def, w, cx);
                    this.use_theme(&id, None, w, cx)
                }
                Err(e) => {
                    let mut ask =
                        crate::prompt::Ask::notice("Couldn\u{2019}t add the theme", Some(&e));
                    ask.kind = crate::prompt::Kind::Error;
                    drop(crate::prompt::ask(ask, w, cx));
                }
            });
        })
        .detach()
    }

    /// Main's theme editor: a name, the accent and the two tones, and any
    /// role set by hand for the appearance being edited. It shows as you edit.
    pub fn edit_theme(
        &mut self,
        theme: ThemeDef,
        editing: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mode = self.appearance();
        let name = cx.new(|cx| InputState::new(w, cx).default_value(theme.name.clone()));
        let mut fields = vec![];
        for key in ["accent", "light", "dark"] {
            let value = match key {
                "accent" => theme.accent.clone(),
                "light" => theme.light.clone(),
                _ => theme.dark.clone(),
            };
            fields.push((
                key,
                cx.new(|cx| InputState::new(w, cx).default_value(value)),
            ));
        }
        for (key, ..) in crate::theme::ROLES {
            if key == "page" && mode == Appearance::Light {
                continue;
            }
            let value = theme
                .variants
                .get(mode)
                .get(key)
                .cloned()
                .unwrap_or_default();
            fields.push((
                key,
                cx.new(|cx| {
                    InputState::new(w, cx)
                        .default_value(value)
                        .placeholder("From the tone")
                }),
            ));
        }
        self.themes.preview = Some((theme.clone(), mode));
        if let Some(s) = &mut self.settings {
            s.editor = Some(ThemeEditor {
                theme,
                mode,
                editing,
                name,
                fields,
            })
        }
        self.apply_theme(w, cx);
    }

    /// The draft as typed, kept to valid colors.
    fn theme_draft(&self, cx: &App) -> Option<ThemeDef> {
        let e = self.settings.as_ref()?.editor.as_ref()?;
        let mut t = e.theme.clone();
        let name = e
            .name
            .read(cx)
            .value()
            .trim()
            .chars()
            .take(48)
            .collect::<String>();
        if !name.is_empty() {
            t.name = name
        }
        let own = t.variants.get_mut(e.mode);
        for (key, input) in &e.fields {
            let v = input.read(cx).value().trim().to_owned();
            match *key {
                "accent" | "light" | "dark" => {
                    if let Some(hex) = crate::theme::to_hex6(&v) {
                        match *key {
                            "accent" => t.accent = hex,
                            "light" => t.light = hex,
                            _ => t.dark = hex,
                        }
                    }
                }
                role if v.is_empty() => {
                    own.remove(role);
                }
                role if crate::theme::is_color(&v) => {
                    own.insert(role.to_owned(), v);
                }
                _ => {}
            }
        }
        Some(t)
    }

    fn theme_editor_layer(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let e = self.settings.as_ref()?.editor.as_ref()?;
        let c = tc();
        let mut rows = div()
            .id("theme-fields")
            .flex()
            .flex_col()
            .gap(px(6.))
            .max_h(px(420.))
            .overflow_y_scroll();
        for (key, input) in &e.fields {
            let label = match *key {
                "accent" => "Accent",
                "light" => "Light tone",
                "dark" => "Dark tone",
                k => crate::theme::ROLES
                    .iter()
                    .find(|r| r.0 == k)
                    .map_or(k, |r| r.1),
            };
            rows = rows.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().w(px(150.)).text_color(c.fg_muted).child(label))
                    .child(
                        div()
                            .flex_1()
                            .h(px(28.))
                            .rounded(px(7.))
                            .bg(c.field)
                            .px(px(8.))
                            .child(Input::new(input).appearance(false).h(px(28.))),
                    ),
            );
        }
        let mode = e.mode;
        Some(
            div()
                .id("theme-editor")
                .role(Role::Dialog)
                .aria_label("Theme editor")
                .absolute()
                .right(px(24.))
                .top(px(60.))
                .w(px(380.))
                .p(px(14.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .rounded(px(12.))
                .bg(c.raised)
                .border_1()
                .border_color(c.line)
                .shadow_lg()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(div().font_weight(FontWeight::MEDIUM).child(if e.editing {
                    "Edit theme"
                } else {
                    "New theme"
                }))
                .child(
                    div()
                        .h(px(30.))
                        .rounded(px(7.))
                        .bg(c.field)
                        .px(px(8.))
                        .child(Input::new(&e.name).appearance(false).h(px(30.))),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(c.fg_muted)
                        .child(format!(
                            "Colors for {} mode. Leave a color empty to work it out from the tone.",
                            if mode == Appearance::Dark {
                                "dark"
                            } else {
                                "light"
                            }
                        )),
                )
                .child(rows)
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(btn(
                            "theme-preview",
                            "Preview",
                            Variant::Quiet,
                            true,
                            cx,
                            on(|this, w, cx| {
                                if let Some(t) = this.theme_draft(cx) {
                                    let mode = this
                                        .settings
                                        .as_ref()
                                        .and_then(|s| s.editor.as_ref())
                                        .map(|e| e.mode)
                                        .unwrap_or(Appearance::Light);
                                    this.themes.preview = Some((t, mode));
                                    this.apply_theme(w, cx)
                                }
                            }),
                        ))
                        .child(btn(
                            "theme-cancel",
                            "Cancel",
                            Variant::Plain,
                            true,
                            cx,
                            on(|this, w, cx| {
                                if let Some(s) = &mut this.settings {
                                    s.editor = None
                                }
                                this.themes.preview = None;
                                this.apply_theme(w, cx)
                            }),
                        ))
                        .child(btn(
                            "theme-save",
                            "Save",
                            Variant::Primary,
                            true,
                            cx,
                            on(|this, w, cx| {
                                let Some(t) = this.theme_draft(cx) else {
                                    return;
                                };
                                if let Some(s) = &mut this.settings {
                                    s.editor = None
                                }
                                this.themes.preview = None;
                                let id = t.id.clone();
                                this.save_theme(t, w, cx);
                                this.use_theme(&id, None, w, cx)
                            }),
                        )),
                )
                .into_any_element(),
        )
    }

    // ── Autosave

    fn autosave_page(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let p = &self.prefs;
        let delays = [1u64, 3, 10, 30];
        let enabled = p.autosave;
        let save_keys = shortcuts::hint(&p.shortcuts, "Save").unwrap_or_else(|| "Save".into());
        let mut checks = div().flex().flex_wrap().gap_x(px(20.)).gap_y(px(4.));
        for k in KINDS.iter().filter(|k| k.0 != "latex" || p.latex_on()) {
            let id = k.0;
            let on_now = p.autosave_kinds.get(id) != Some(&false);
            checks = checks.child(checkbox(
                SharedString::from(format!("autosave-{id}")),
                on_now,
                k.1,
                cx,
                on(move |this, _, cx| {
                    let now = this.prefs.autosave_kinds.get(id) != Some(&false);
                    this.prefs.autosave_kinds.insert(id.to_owned(), !now);
                    this.save_preferences();
                    cx.notify()
                }),
            ));
        }
        vec![
            section(
                "Autosave",
                None,
                None,
                vec![
                    row_of(
                        "Save automatically",
                        Some(format!("Files that already have a place save a few seconds after you stop editing. New ones wait for {save_keys}.")),
                        Some(switch("autosave", enabled, "Autosave", true, cx, on(|this, _, cx| {
                            this.prefs.autosave = !this.prefs.autosave;
                            this.save_preferences();
                            cx.notify()
                        })).into_any_element()),
                    ),
                    row_of(
                        "Save after you stop editing for",
                        Some("If you keep going, it still saves every 30 seconds.".into()),
                        Some(
                            segmented("autosave-delay", &[("1 sec", None), ("3 sec", None), ("10 sec", None), ("30 sec", None)], delays.iter().position(|d| *d == p.autosave_delay).unwrap_or(1), enabled, cx, move |this, i, _, cx| {
                                this.prefs.autosave_delay = delays[i];
                                this.save_preferences();
                                cx.notify()
                            })
                            .into_any_element(),
                        ),
                    ),
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .px(px(16.))
                        .py(px(13.))
                        .when(!enabled, |d| d.opacity(0.45))
                        .child(div().flex().flex_col().gap(px(3.)).child("Autosave these files").child(div().text_size(px(12.)).text_color(tc().fg_muted).child(format!("Files you untick wait for {save_keys}."))))
                        .child(checks)
                        .into_any_element(),
                ],
            )
            .into_any_element(),
        ]
    }

    // ── Version history

    fn history_page(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let usage = self.settings.as_ref().and_then(|s| s.history_usage);
        vec![
            section(
                "Version history",
                None,
                None,
                vec![
                    row_of(
                        "Keep versions",
                        Some("A copy each time a file is saved, kept on this computer. Older ones thin out over time.".into()),
                        Some(switch("history", self.prefs.history, "Version history", true, cx, on(|this, _, cx| {
                            this.prefs.history = !this.prefs.history;
                            this.save_preferences();
                            cx.notify()
                        })).into_any_element()),
                    ),
                    row_of(
                        "Space used",
                        Some(match usage {
                            None => "…".into(),
                            Some(0) => "Nothing yet.".into(),
                            Some(n) => format!("{} for every file\u{2019}s versions.", size_text(n)),
                        }),
                        Some(btn("clear-history", "Delete all versions", Variant::Danger, usage.is_some_and(|u| u > 0), cx, on(|this, w, cx| {
                            let ask = crate::prompt::Ask::confirm("Delete all version history?", Some("Every earlier version of every file is deleted. The files themselves aren\u{2019}t touched."), "Delete", true);
                            this.ask(ask, w, cx, |this, answer, w, cx| {
                                if answer != 1 {
                                    return;
                                }
                                if let Some(root) = crate::storage::history_dir()
                                    && let Err(e) = writan_history::clear_all(&root)
                                {
                                    let mut ask = crate::prompt::Ask::notice(e, None);
                                    ask.kind = crate::prompt::Kind::Error;
                                    drop(crate::prompt::ask(ask, w, cx));
                                }
                                this.settings_page(Page::History, w, cx)
                            })
                        })).into_any_element()),
                    ),
                ],
            )
            .into_any_element(),
        ]
    }

    // ── Sidebars

    fn sidebars_page(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let c = tc();
        let s = self.settings.as_ref().unwrap();
        let kind = s.sidebar_kind;
        let blocks = self.prefs.blocks(kind);
        let defs = crate::ui::word_inspector::blocks_for(kind);
        let order = blocks.order_for(defs);
        let changed = blocks != crate::ui::word_inspector::Blocks::default();
        let mut tabs = div()
            .flex()
            .gap(px(2.))
            .p(px(2.))
            .rounded(px(8.))
            .bg(c.field);
        for k in ["docx", "pptx", "xlsx", "pdf", "md"] {
            let on = k == kind;
            let name = KINDS.iter().find(|x| x.0 == k).map_or(k, |x| match x.0 {
                "docx" => "Word",
                "pptx" => "PowerPoint",
                "xlsx" => "Excel",
                "pdf" => "PDF",
                _ => "Markdown",
            });
            tabs = tabs.child(
                div()
                    .id(SharedString::from(format!("sidebar-kind-{k}")))
                    .role(Role::Tab)
                    .aria_selected(on)
                    .aria_label(name)
                    .h(px(26.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .text_color(if on { c.fg } else { c.fg_muted })
                    .when(on, |d| d.bg(c.block).shadow_sm())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(s) = &mut this.settings {
                            s.sidebar_kind = k;
                            s.dragging = None
                        }
                        cx.notify()
                    }))
                    .child(icon(kind_icon(k)).size(px(14.)))
                    .child(name),
            );
        }
        let mut list = div().id("sidebar-blocks").flex().flex_col();
        let n = order.len();
        for (i, id) in order.iter().enumerate() {
            let Some((_, label, when)) = defs.iter().find(|d| d.0 == *id).copied() else {
                continue;
            };
            let shown = !blocks.hidden.iter().any(|h| h == id);
            let dragging = s.dragging.as_deref() == Some(*id);
            let block = (*id).to_owned();
            let toggle = block.clone();
            let up = block.clone();
            let down = block.clone();
            list = list.child(
                div()
                    .id(SharedString::from(format!("block-{id}")))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .min_h(px(52.))
                    .px(px(12.))
                    .when(i > 0, |d| d.border_t_1().border_color(c.line))
                    .when(dragging, |d| d.bg(c.accent_soft))
                    .when(!shown, |d| d.opacity(0.55))
                    .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                        // Dragging a block over another puts it in that one's place.
                        if !e.dragging() {
                            return;
                        }
                        let Some(s) = &this.settings else { return };
                        let Some(from) = s.dragging.clone() else {
                            return;
                        };
                        if from != up {
                            let kind = s.sidebar_kind;
                            this.move_block(kind, &from, i);
                            cx.notify()
                        }
                    }))
                    .child(
                        div()
                            .id(SharedString::from(format!("grip-{id}")))
                            .role(Role::Button)
                            .aria_label(SharedString::from(format!("Reorder {label}")))
                            .size(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .text_color(c.fg_faint)
                            .cursor(CursorStyle::OpenHand)
                            .hover(|s| s.bg(c.hover))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    if let Some(s) = &mut this.settings {
                                        s.dragging = Some(block.clone())
                                    }
                                    cx.notify()
                                }),
                            )
                            .child(icon("GripVertical").size(px(14.))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(label)
                            .children(
                                when.map(|w| {
                                    div().text_size(px(12.)).text_color(c.fg_faint).child(w)
                                }),
                            ),
                    )
                    .child(btn(
                        SharedString::from(format!("up-{id}")),
                        "\u{2191}",
                        Variant::Quiet,
                        i > 0,
                        cx,
                        on({
                            let id = down.clone();
                            move |this, _, cx| {
                                let kind =
                                    this.settings.as_ref().map_or("docx", |s| s.sidebar_kind);
                                this.move_block(kind, &id, i.saturating_sub(1));
                                cx.notify()
                            }
                        }),
                    ))
                    .child(btn(
                        SharedString::from(format!("down-{id}")),
                        "\u{2193}",
                        Variant::Quiet,
                        i + 1 < n,
                        cx,
                        on({
                            let id = down.clone();
                            move |this, _, cx| {
                                let kind =
                                    this.settings.as_ref().map_or("docx", |s| s.sidebar_kind);
                                this.move_block(kind, &id, i + 1);
                                cx.notify()
                            }
                        }),
                    ))
                    .child(switch(
                        SharedString::from(format!("show-{id}")),
                        shown,
                        &format!("Show {label}"),
                        true,
                        cx,
                        on(move |this, _, cx| {
                            let kind = this.settings.as_ref().map_or("docx", |s| s.sidebar_kind);
                            let mut b = this.prefs.blocks(kind);
                            if b.hidden.contains(&toggle) {
                                b.hidden.retain(|h| *h != toggle)
                            } else {
                                b.hidden.push(toggle.clone())
                            }
                            this.prefs.set_blocks(kind, b);
                            this.save_preferences();
                            cx.notify()
                        }),
                    )),
            );
        }
        vec![
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(tabs)
                .child(btn(
                    "sidebar-reset",
                    "Reset to default",
                    Variant::Quiet,
                    changed,
                    cx,
                    on(|this, _, cx| {
                        let kind = this.settings.as_ref().map_or("docx", |s| s.sidebar_kind);
                        this.prefs.set_blocks(kind, Default::default());
                        this.save_preferences();
                        cx.notify()
                    }),
                ))
                .into_any_element(),
            section(
                "Inspector",
                Some("Drag to reorder, or hide blocks you don\u{2019}t use.".into()),
                None,
                vec![list.into_any_element()],
            )
            .into_any_element(),
        ]
    }

    fn move_block(&mut self, kind: &str, id: &str, to: usize) {
        let defs = crate::ui::word_inspector::blocks_for(kind);
        let mut b = self.prefs.blocks(kind);
        let mut order: Vec<String> = b.order_for(defs).into_iter().map(str::to_owned).collect();
        let Some(from) = order.iter().position(|o| o == id) else {
            return;
        };
        let to = to.min(order.len() - 1);
        if from == to {
            return;
        }
        let item = order.remove(from);
        order.insert(to, item);
        b.order = order;
        self.prefs.set_blocks(kind, b);
        self.save_preferences();
    }

    // ── Scanned PDFs

    fn ocr_page(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let s = self.settings.as_ref().unwrap();
        let hint = if cfg!(target_os = "macos") {
            "Writan reads the text of scanned pages with the text recognition built into macOS."
        } else if cfg!(windows) {
            "Writan reads the text of scanned pages with the text recognition built into Windows."
        } else {
            "Writan reads the text of scanned pages with Tesseract, in the languages it has installed."
        };
        let Some(langs) = &s.ocr_languages else {
            return vec![
                section(
                    "Languages",
                    Some(hint.into()),
                    None,
                    vec![
                        div()
                            .px(px(16.))
                            .py(px(13.))
                            .text_color(tc().fg_muted)
                            .child("Looking for languages…")
                            .into_any_element(),
                    ],
                )
                .into_any_element(),
            ];
        };
        // None chosen yet reads in the first the computer offers.
        let chosen: Vec<String> = if self.prefs.ocr_languages.iter().any(|c| langs.contains(c)) {
            self.prefs
                .ocr_languages
                .iter()
                .filter(|c| langs.contains(c))
                .cloned()
                .collect()
        } else {
            langs.first().cloned().into_iter().collect()
        };
        let mut rows = vec![];
        for code in langs {
            let on_now = chosen.contains(code);
            let only = on_now && chosen.len() == 1;
            let lang = code.clone();
            let start = chosen.clone();
            rows.push(row_of(
                crate::pdf_ocr::language_name(code),
                None,
                Some(
                    div()
                        .when(only, |d| d.opacity(0.5))
                        .child(checkbox(
                            SharedString::from(format!("ocr-{code}")),
                            on_now,
                            "",
                            cx,
                            on(move |this, _, cx| {
                                let mut langs = start.clone();
                                if langs.contains(&lang) {
                                    // At least one language stays.
                                    if langs.len() > 1 {
                                        langs.retain(|l| *l != lang)
                                    }
                                } else {
                                    langs.push(lang.clone())
                                }
                                this.prefs.ocr_languages = langs;
                                crate::pdf_ocr::set_languages(&this.prefs.ocr_languages);
                                this.save_preferences();
                                cx.notify()
                            }),
                        ))
                        .into_any_element(),
                ),
            ));
        }
        if rows.is_empty() {
            rows.push(
                div()
                    .px(px(16.))
                    .py(px(13.))
                    .text_color(tc().fg_muted)
                    .child("This computer reads no languages yet.")
                    .into_any_element(),
            );
        }
        vec![section("Languages", Some(hint.into()), None, rows).into_any_element()]
    }

    // ── Updates

    fn updates_page(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let nightly = self.prefs.update_channel == "nightly";
        let on_nightly = crate::updates::VERSION.contains("-nightly.");
        let mut hint =
            "Stable gets tested releases. Nightly gets new features first, and may break things."
                .to_owned();
        if !nightly && on_nightly {
            hint.push_str(" This nightly moves to the next stable release newer than it.");
        }
        vec![
            section(
                "Updates",
                None,
                None,
                vec![row_of(
                    "Channel",
                    Some(hint),
                    Some(
                        segmented(
                            "channel",
                            &[("Stable", None), ("Nightly", None)],
                            usize::from(nightly),
                            true,
                            cx,
                            |this, i, w, cx| {
                                let channel = if i == 1 { "nightly" } else { "stable" };
                                if this.prefs.update_channel != channel {
                                    this.prefs.update_channel = channel.into();
                                    this.save_preferences();
                                    // A new channel drops what the old one found.
                                    if this.update.phase != crate::updates::Phase::Installing {
                                        this.check_updates(w, cx)
                                    }
                                }
                            },
                        )
                        .into_any_element(),
                    ),
                )],
            )
            .into_any_element(),
        ]
    }

    // ── About

    fn about_page(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        vec![
            section(
                "Writan",
                None,
                None,
                vec![
                    row_of("Version", Some(crate::updates::VERSION.into()), Some(logo(28.).into_any_element())),
                    row_of("Privacy", Some("What Writan sends, and what it never does.".into()), Some(btn("privacy", "Read", Variant::Plain, true, cx, on(|_, _, cx| cx.open_url(PRIVACY_URL))).into_any_element())),
                    row_of(
                        "Open-source licenses",
                        Some("GPUI, hayro, lopdf, the Carlito, Caladea and Liberation fonts, and more.".into()),
                        Some(btn("licenses", "View licenses", Variant::Plain, true, cx, on(|this, w, cx| this.settings_page(Page::Licenses, w, cx))).into_any_element()),
                    ),
                ],
            )
            .into_any_element(),
        ]
    }

    fn licenses_page(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let c = tc();
        let s = self.settings.as_ref().unwrap();
        let Some(l) = &s.licenses else { return vec![] };
        let mut list = div().flex().flex_col();
        for (i, (name, version, license, texts)) in l.packages.iter().enumerate() {
            let open = s.license_open == Some(i);
            list = list.child(
                div()
                    .id(("license", i))
                    .role(Role::Button)
                    .aria_label(SharedString::from(format!("{name} {version}, {license}")))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(c.hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(s) = &mut this.settings {
                            s.license_open = if s.license_open == Some(i) {
                                None
                            } else {
                                Some(i)
                            };
                        }
                        cx.notify()
                    }))
                    .child(
                        icon(if open { "ChevronDown" } else { "ChevronRight" })
                            .size(px(13.))
                            .text_color(c.fg_faint),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(format!("{name} {version}")),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(c.fg_muted)
                            .child(license.clone()),
                    ),
            );
            if open {
                for t in texts {
                    list = list.child(
                        div()
                            .mx(px(8.))
                            .mb(px(8.))
                            .p(px(10.))
                            .rounded(px(8.))
                            .bg(c.field)
                            .text_size(px(11.))
                            .font_family("monospace")
                            .text_color(c.fg_muted)
                            .child(l.texts.get(*t).cloned().unwrap_or_default()),
                    );
                }
            }
        }
        vec![
            div().text_color(c.fg_muted).child("Writan is free to use thanks to these open-source projects. Each is used under its license, shown below.").into_any_element(),
            list.into_any_element(),
        ]
    }
}

/// Main's ModePicker: System, Light or Dark.
pub fn mode_picker(selected: usize, cx: &Context<Workspace>) -> Div {
    segmented(
        "theme-mode",
        &[
            ("System", Some("Monitor")),
            ("Light", Some("Sun")),
            ("Dark", Some("Moon")),
        ],
        selected,
        true,
        cx,
        |this, i, w, cx| this.set_theme_mode([Mode::System, Mode::Light, Mode::Dark][i], w, cx),
    )
}

/// Stable or Nightly.
pub fn channel_picker(nightly: bool, cx: &Context<Workspace>) -> Div {
    segmented(
        "channel",
        &[("Stable", None), ("Nightly", None)],
        usize::from(nightly),
        true,
        cx,
        |this, i, w, cx| {
            let channel = if i == 1 { "nightly" } else { "stable" };
            if this.prefs.update_channel != channel {
                this.prefs.update_channel = channel.into();
                this.save_preferences();
                // A new channel drops what the old one found.
                if this.update.phase != crate::updates::Phase::Installing {
                    this.check_updates(w, cx)
                }
            }
        },
    )
}

/// Help make Writan better: anonymous usage data.
pub fn analytics_switch(on_now: bool, cx: &Context<Workspace>) -> Stateful<Div> {
    switch(
        "analytics",
        on_now,
        "Help make Writan better",
        true,
        cx,
        on(|this, _, cx| {
            this.prefs.analytics = Some(!this.prefs.analytics.unwrap_or(true));
            this.save_preferences();
            cx.notify()
        }),
    )
}

pub fn kind_icon(kind: &str) -> &'static str {
    match kind {
        "docx" => "FileText",
        "pptx" => "Presentation",
        "xlsx" | "csv" => "FileSpreadsheet",
        "pdf" => "FileText",
        "md" => "FileCode",
        "txt" => "NotepadText",
        "image" => "Image",
        "latex" => "Sigma",
        _ => "FileText",
    }
}

/// The app icon's tile in one of its variants: dark, accent or light.
fn icon_tile(variant: &str, size: f32) -> Div {
    let c = tc();
    let (bg, border) = match variant {
        "dark" => (rgb(0x1c1c1e).into(), c.line),
        "blue" => (c.accent, c.line),
        _ => (rgb(0xffffff).into(), c.line),
    };
    div()
        .size(px(size))
        .rounded(px(size * 0.22))
        .bg(bg)
        .border_1()
        .border_color(border)
        .flex()
        .items_center()
        .justify_center()
        .child(logo(size * 0.62))
}

fn new_theme_id() -> String {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    format!("custom-{:06x}", (n as u64) & 0xffffff)
}

fn copy_of(theme: &ThemeDef) -> ThemeDef {
    let mut t = theme.clone();
    t.id = new_theme_id();
    t.name = format!("{} copy", theme.name).chars().take(48).collect();
    t.custom = true;
    t.published = false;
    t.omarchy = false;
    t
}

#[cfg(test)]
mod tests {
    use super::{copy_of, kind_of, size_text};

    #[test]
    fn files_have_main_s_kinds() {
        assert_eq!(kind_of("a.docx"), Some("docx"));
        assert_eq!(kind_of("deck.PPT"), Some("pptx"));
        assert_eq!(kind_of("x.tsv"), Some("csv"));
        assert_eq!(kind_of("photo.heic"), Some("image"));
        assert_eq!(kind_of("paper.tex"), Some("latex"));
        assert_eq!(kind_of("archive.zip"), None);
    }

    #[test]
    fn a_copy_is_the_users_own() {
        let t = copy_of(&crate::theme::presets()[1]);
        assert!(t.custom && t.name == "Clay copy" && t.id.starts_with("custom-"));
    }

    #[test]
    fn sizes_read_plainly() {
        assert_eq!(size_text(2048), "2 KB");
        assert_eq!(size_text(5 * 1_048_576), "5 MB");
        assert_eq!(size_text(3 * 1_073_741_824 / 2), "1.5 GB");
    }
}
