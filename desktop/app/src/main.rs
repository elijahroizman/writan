#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod analytics;
mod annotation;
mod appearance;
mod check;
mod convert_dialog;
mod file;
mod find;
mod flatten;
mod folders;
mod forms;
mod image_set;
mod licenses;
mod links;
mod markdown;
mod markdown_math;
mod markdown_text;
mod native;
mod outline;
mod pages;
mod picture;
mod prompt;
mod range_history;
mod recovery;
mod render_report;
mod sharing;
mod sheet;
mod sheet_formula;
mod sheet_ime;
mod sheet_pdf;
mod slides;
mod slides_builds;
mod slides_canvas;
mod slides_check;
mod slides_crop;
mod slides_history;
mod slides_keys;
mod slides_spelling;
mod source;
mod source_highlight;
mod spelling;
mod storage;
mod terminal;
mod tex_commands;
mod tex_complete;
mod tex_highlight;
mod tex_log;
mod tex_outline;
mod tex_prose;
mod theme;
mod tools;
mod typeset;
mod updates;
mod version_panel;
mod window_frame;
use file::{File, Model, Native, TabId};
mod commands;
mod computers;
mod convert;
mod document;
#[cfg(windows)]
mod frame_pump;
mod icons;
mod image_edit;
mod ime;
mod input;
mod menus;
mod migrate;
mod paint;
mod paint_transform;
mod pdf;
mod pdf_find;
mod pdf_links;
mod pdf_ocr;
mod pdf_password;
mod pdf_selection;
mod pdf_text;
mod pdf_view;
mod picture_ocr;
mod presentation;
mod previews;
mod probe;
mod probe_pdf;
mod signatures;
mod ui;
mod word_author;
mod word_caret;
mod word_commands;
mod word_comments;
mod word_crop;
mod word_hover;
mod word_keys;
mod word_link;
mod word_picture;
mod word_pointer;
mod word_print;
mod word_spelling;
use document::Tab;
use gpui::{prelude::*, *};
use gpui_component::{
    Root,
    input::{Input, InputState},
};
use paint::Host;
use std::path::PathBuf;
use theme::c as tc;

struct Workspace {
    computers: computers::Browser,
    /// Sharing, agents and their notes (sharing.rs).
    collab: sharing::Collab,
    focus: FocusHandle,
    tabs: Vec<File>,
    folder: Option<folders::Folder>,
    closed: Vec<PathBuf>,
    strip: ScrollHandle,
    #[cfg(windows)]
    paint_queued: std::cell::Cell<bool>,
    presentation: Option<presentation::Presentation>,
    active: usize,
    status: String,
    bounds: Bounds<Pixels>,
    busy: bool,
    menu: String,
    palette: Option<ui::palette::Palette>,
    record_key: Option<usize>,
    find: Option<find::FindBar>,
    dialog: Option<(String, Entity<InputState>, Option<Entity<InputState>>)>,
    prefs: storage::Preferences,
    versions: Vec<writan_history::Version>,
    review: spelling::Review,
    requested: Option<(usize, Pixels)>,
    page_open: bool,
    file_open: bool,
    excel_open: bool,
    /// Quit is closing tabs one by one, asking about each with changes.
    quitting: bool,
    /// The active tab closes once Save As writes it, as main's close prompt does.
    close_after_save: bool,

    dragging: bool,
    checkpoint_pending: bool,
    /// When the next autosave timer fires.
    autosave_at: Option<std::time::Instant>,
    /// Word's focus mode, for this session only, as on main.
    focus_mode: bool,
    /// The system's TeX, for LaTeX tabs.
    tex: typeset::TexHost,
    /// The LaTeX document and \input file a PDF click last opened, which Show in PDF prefers.
    last_input: Option<(String, PathBuf)>,
    /// The themes there are and the system's appearance.
    themes: appearance::Themes,
    /// Update checks, the downloaded update and the update panel.
    update: updates::Update,
    /// Quit installs the downloaded update and opens the new version.
    install_after_quit: bool,
    /// The Settings window, while it's open.
    settings: Option<ui::settings::Settings>,
    /// The tab a right-click opened a menu for, and where; the tab being dragged.
    tab_menu: Option<(usize, Point<Pixels>)>,
    tab_drag: Option<usize>,
    /// Close other tabs is closing them one by one, asking about changes.
    closing_others: bool,
    /// The first-run setup's step, while it shows.
    setup: Option<usize>,
    /// What Setup's last step read from the system.
    setup_details: ui::setup::SetupDetails,
    /// Where the title bar's New menu opens, under its button.
    new_menu_x: f32,
    /// The New file picker, while it shows.
    new_file: Option<ui::new_file::NewFile>,
    /// Usage events waiting to go.
    analytics: analytics::Analytics,
    /// Home: the Recent filter, the card whose menu is open, and the previews there are.
    home_filter: &'static str,
    home_menu: Option<PathBuf>,
    previews: Option<std::collections::HashMap<String, PathBuf>>,
}

/// Sets the window's title when it changed. Render calls this at every
/// frame, and each set is two round trips to the X server on Linux and a
/// window message on Windows.
fn set_title(w: &mut Window, title: String) {
    thread_local!(static TITLE: std::cell::RefCell<String> = Default::default());
    TITLE.with_borrow_mut(|last| {
        if *last != title {
            w.set_window_title(&title);
            *last = title;
        }
    })
}

impl Workspace {
    /// Where tab `id` is now, if it is still open.
    fn tab_index(&self, id: TabId) -> Option<usize> {
        self.tabs.iter().position(|t| t.id() == id)
    }
    fn tab_mut(&mut self, id: TabId) -> Option<&mut File> {
        self.tabs.iter_mut().find(|t| t.id() == id)
    }
    /// Closes the tab at `index` without asking: every way a tab closes ends
    /// here. Its recovery copy goes, Reopen remembers its file, and the
    /// document's own state goes with it. Answers the error that kept it open.
    fn close_tab(&mut self, index: usize, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let tab = self
            .tabs
            .get_mut(index)
            .ok_or_else(|| anyhow::anyhow!("That tab is closed"))?;
        tab.clear_snapshot()?;
        if let Some(path) = tab.path().cloned() {
            if self.closed.len() >= 24 {
                self.closed.remove(0);
            }
            self.closed.push(path);
        }
        let tab = self.tabs.remove(index);
        if index < self.active || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        if self.tab_menu.is_some_and(|(i, _)| i >= index) || self.tab_drag.is_some() {
            self.tab_menu = None;
            self.tab_drag = None;
        }
        Self::release(tab, cx);
        Ok(())
    }
    /// Frees what a closed document kept. Dropping the tab frees its model,
    /// pictures, sharing connection and subscriptions. A cache that keeps a
    /// document's state outside its tab frees it here, by `tab.id()`, with
    /// `cx` for GPU tiles (`cx.drop_image`).
    fn release(tab: File, cx: &mut Context<Self>) {
        drop(tab);
        cx.notify()
    }

    fn show(&mut self, tab: File, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs.push(tab);
        self.schedule_preview(self.tabs.len() - 1, window, cx);
        self.activate(self.tabs.len() - 1, window, cx);
    }
    fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_find();
        self.palette = None;
        self.active = index;
        self.set_front(index);
        if index < self.tabs.len() {
            self.strip.scroll_to_item(index)
        }
        self.status.clear();
        self.menu.clear();
        self.dialog = None;
        self.versions.clear();
        self.review = Default::default();
        self.refresh_excel_links(&mut Host(window.text_system().clone()));
        self.dragging = false;
        self.focus_editor(window, cx);
        self.redraw(window, cx)
    }
    fn focus_editor(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = self.tabs.get(self.active).and_then(File::source) {
            input.focus_handle(cx).focus(window, cx)
        } else {
            self.focus.focus(window, cx)
        }
    }
    fn create(&mut self, name: &str, w: &mut Window, cx: &mut Context<Self>) {
        match File::open(None, name, w, cx) {
            Ok(t) => self.show(t, w, cx),
            Err(e) => self.status = e.to_string(),
        }
        cx.notify()
    }
    fn open(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let opened = self.tabs.len();
        for path in paths {
            if path.is_dir() {
                self.folder(path, window, cx);
                continue;
            }
            if let Some(i) = self.tabs.iter().position(|t| t.path() == Some(&path)) {
                self.activate(i, window, cx);
                continue;
            }
            match File::open(
                Some(&path),
                &path.file_name().unwrap_or_default().to_string_lossy(),
                window,
                cx,
            ) {
                Ok(tab) => {
                    let size = std::fs::metadata(&path).map_or(0, |m| m.len());
                    let name = tab.name().to_owned();
                    self.track(
                        "document_opened",
                        serde_json::json!({
                            "kind": analytics::kind(&name),
                            "extension": analytics::extension(&name),
                            "size_bucket": analytics::size_bucket(size),
                            "source": "open",
                        }),
                    );
                    self.prefs.remember(path);
                    self.show(tab, window, cx)
                }
                Err(e) => self.status = format!("Cannot open {} · {e}", path.display()),
            }
        }
        self.group_opened(opened, window, cx);
        self.save_preferences();
        cx.notify()
    }
    #[cfg(windows)]
    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return;
        };
        let owner = handle.hwnd.get();
        let manifest: serde_json::Value =
            serde_json::from_str(include_str!("../../services/desktop.json"))
                .expect("desktop manifest");
        let extensions = manifest["bundle"]["fileAssociations"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|item| item["ext"].as_array().unwrap())
            .filter_map(|ext| ext.as_str().map(str::to_owned))
            .collect::<Vec<_>>();
        self.busy = true;
        cx.spawn_in(window, async move |this, cx| {
            let answer = cx
                .background_executor()
                .spawn(async move {
                    writan_services::open_dialog::windows_dialog::pick(owner, &extensions)
                })
                .await;
            let _ = this.update_in(cx, |this, w, cx| {
                this.busy = false;
                match answer {
                    Ok(paths) => this.open(paths.into_iter().map(PathBuf::from).collect(), w, cx),
                    Err(e) => this.status = e,
                }
                cx.notify()
            });
        })
        .detach()
    }
    #[cfg(not(windows))]
    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        self.busy = true;
        cx.spawn_in(window, async move |this, cx| {
            let answer = prompt.await;
            let _ = this.update_in(cx, |this, w, cx| {
                this.busy = false;
                match answer {
                    Ok(Ok(Some(paths))) => this.open(paths, w, cx),
                    Ok(Err(e)) => this.status = e.to_string(),
                    _ => {}
                }
                cx.notify()
            });
        })
        .detach()
    }
    fn save(&mut self, cmd: &str, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.active;
        // A picture out of a Word document goes back into it.
        if cmd == "Save"
            && let Some(saved) = self.save_picture(index, cx)
        {
            self.status = saved.err().map(|e| e.to_string()).unwrap_or_default();
            return self.redraw(window, cx);
        }
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        let id = tab.id();
        if cmd == "Save" && tab.remote().is_some() {
            return self.save_remote(window, cx);
        }
        if cmd == "Save" && tab.path().is_some() {
            return self.save_in_background(index, window, cx);
        }
        let pdf = cmd == "Export PDF";
        let extract = cmd == "Extract";
        let flatten = cmd == "Save flattened copy";
        let export = cmd == "Export text";
        let markdown = cmd == "Export Markdown";
        let mut name = PathBuf::from(tab.name());
        if markdown {
            name.set_extension("md");
        }
        if extract {
            name = PathBuf::from(format!("{} page.pdf", tab.title()))
        }
        if flatten {
            name = PathBuf::from(format!("{} flattened.pdf", tab.title()));
        }
        if pdf {
            name.set_extension("pdf");
        }
        if export {
            name.set_extension(
                if matches!(tab,File::Other(n) if matches!(n.model,Model::Sheet(_))) {
                    "csv"
                } else {
                    "txt"
                },
            );
        }
        let prompt =
            cx.prompt_for_new_path(&std::env::home_dir().unwrap_or_default(), name.to_str());
        self.busy = true;
        cx.spawn_in(window, async move |this, cx| {
            let answer = prompt.await;
            let _ = this.update_in(cx, |this, w, cx| {
                this.busy = false;
                // Tabs can close or move while the dialog is open.
                let Some(index) = this.tab_index(id) else {
                    this.close_after_save = false;
                    this.quitting = false;
                    return cx.notify();
                };
                let tab = &mut this.tabs[index];
                this.status = match answer {
                    Ok(Ok(Some(path))) => {
                        let result = if extract || flatten {
                            tab.native()
                                .and_then(|n| {
                                    if let Model::Picture(p) = &n.model {
                                        Some(p)
                                    } else {
                                        None
                                    }
                                })
                                .ok_or_else(|| anyhow::anyhow!("Select a PDF"))
                                .and_then(|p| {
                                    if flatten {
                                        p.flattened()
                                    } else {
                                        p.extract(p.page)
                                    }
                                })
                                .and_then(|data| document::write_chosen(&path, &data))
                        } else if pdf {
                            let mut host = Host(w.text_system().clone());
                            if matches!(tab,File::Other(n) if matches!(n.model,Model::Source{..})) {
                                tab.bytes(cx).and_then(|bytes| {
                                    pdf::source_pdf(tab.name(), &bytes, &mut host)
                                })
                            } else {
                                tab.export_pdf(&mut host)
                            }
                            .and_then(|data| document::write_chosen(&path, &data))
                        } else if markdown {
                            tab.markdown(cx)
                                .and_then(|text| document::write_chosen(&path, text.as_bytes()))
                        } else if export {
                            tab.export(&path, cx)
                        } else if path.extension() != name.extension() {
                            Err(anyhow::anyhow!("Keep the original file extension"))
                        } else {
                            tab.save(Some(&path), this.prefs.versions().as_deref(), cx)
                                .map(|warning| {
                                    this.prefs.remember(path.clone());
                                    this.save_preferences();
                                    if let Some(msg) = warning {
                                        this.status = msg
                                    }
                                })
                        };
                        match result {
                            Ok(()) if this.status.is_empty() => format!("Saved {}", path.display()),
                            Ok(()) => std::mem::take(&mut this.status),
                            Err(e) => format!("Choose a new file · {e}"),
                        }
                    }
                    Ok(Err(e)) => e.to_string(),
                    _ => String::new(),
                };
                // Save from the close question: close once the file is written.
                if std::mem::take(&mut this.close_after_save) {
                    if this.tabs.get(index).is_some_and(|t| !t.dirty(cx)) {
                        this.active = index;
                        return this.action("Discard", w, cx);
                    }
                    this.quitting = false;
                }
                cx.notify()
            });
        })
        .detach()
    }

    /// Saves tab `index` in place. The file is serialized here and written on
    /// another thread, so a slow disk never stops the window.
    fn save_in_background(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let versions = self.prefs.versions();
        let write = match self.tabs[index].prepare_save(true, versions.as_deref(), cx) {
            Ok(write) => write,
            Err(e) => {
                self.status = e.to_string();
                return cx.notify();
            }
        };
        let id = write.id;
        self.tabs[index].autosave_mut().saving = true;
        cx.spawn_in(w, async move |this, cx| {
            let (revision, result) = cx
                .background_executor()
                .spawn(async move { write.run() })
                .await;
            let _ = this.update_in(cx, |this, w, cx| {
                let Some(index) = this.tab_index(id) else {
                    return;
                };
                this.tabs[index].autosave_mut().saving = false;
                this.status = match result {
                    Ok(warning) => {
                        let warning = this.tabs[index].finish_save(&revision, warning, cx);
                        let kind = analytics::kind(this.tabs[index].name());
                        this.track(
                            "document_saved",
                            serde_json::json!({ "kind": kind, "autosave": false }),
                        );
                        this.schedule_preview(index, w, cx);
                        warning.unwrap_or_default()
                    }
                    Err(e) => e.to_string(),
                };
                cx.notify()
            });
        })
        .detach();
        cx.notify()
    }

    /// Saves tab `index` in place before it closes, waiting for the write.
    fn save_now(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.tabs[index].remote().is_some() {
            return self.save_remote(w, cx);
        }
        self.status = match self.tabs[index].save(None, self.prefs.versions().as_deref(), cx) {
            Ok(warning) => {
                let kind = analytics::kind(self.tabs[index].name());
                self.track(
                    "document_saved",
                    serde_json::json!({ "kind": kind, "autosave": false }),
                );
                warning.unwrap_or_default()
            }
            Err(e) => e.to_string(),
        };
    }

    /// Save, then close the active tab, from the close question.
    fn save_and_close(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        if tab.path().is_none() && tab.remote().is_none() {
            // Save As asks where; the tab closes when it's written.
            self.close_after_save = true;
            return self.save("Save As", w, cx);
        }
        // A picture out of a document goes back into it.
        if let Some(saved) = self.save_picture(self.active, cx) {
            self.status = saved.err().map(|e| e.to_string()).unwrap_or_default();
        } else {
            self.save_now(self.active, w, cx);
        }
        if self.tabs[self.active].dirty(cx) {
            self.quitting = false;
        } else {
            self.action("Discard", w, cx)
        }
    }

    fn action(&mut self, cmd: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.menu.clear();
        self.status.clear();
        self.track_command(cmd);
        // A cell being typed into is put in first, so Save and the rest see it.
        self.sheet_flush(window, cx);
        self.focus_editor(window, cx);
        // Autosaved tabs just save; only the rest ask about unsaved changes.
        match cmd {
            "Quit" => self.flush_autosave(cx),
            "Close" if self.active < self.tabs.len() => _ = self.autosave(self.active, cx),
            _ => {}
        }
        match cmd {
            "Play from start" | "Play from this slide" => {
                return self.play(cmd == "Play from start", window, cx);
            }
            "Check spelling" | "Ignore word" | "Learn word" => self.spell(cmd, window, cx),
            // A LaTeX tab zooms its PDF, and exports the PDF TeX made.
            "Actual size" | "Fit" if self.tex_active() => _ = self.tex_named(cmd, window, cx),
            "Export PDF" if self.tex_active() => return self.tex_command("TeX save", window, cx),
            "LaTeX" => return self.create("Untitled LaTeX.tex", window, cx),
            _ if cmd.starts_with("TeX ") => return self.tex_command(cmd, window, cx),
            _ if cmd.starts_with("Correct ") => self.spell(cmd, window, cx),
            // Word draws each version, as main does.
            "Version history" if matches!(self.tabs.get(self.active), Some(File::Word(_))) => {
                return self.open_versions(window, cx);
            }
            "Version history" => return self.open_version_panel(window, cx),
            _ if cmd.starts_with("Restore ") => {
                if let Err(e) = self.history(cmd, window, cx) {
                    self.status = e.to_string()
                }
            }
            "Excel" | "Linked Excel" => self.menu = "Excel".into(),
            _ if cmd.starts_with("Excel ") && cmd != "Excel (.xlsx)" => {
                match self.excel_action(&cmd[6..], &mut Host(window.text_system().clone())) {
                    Ok(()) => {
                        if let Some(t) = self.tabs[self.active].word_mut() {
                            t.goto(&mut Host(window.text_system().clone()))
                        }
                    }
                    Err(e) => self.status = e.to_string(),
                }
            }
            "Share"
            | "Share…"
            | "Join shared file…"
            | "Stop sharing"
            | "Copy join code"
            | "Leave session" => {
                if let Err(e) = self.share_action(cmd, window, cx) {
                    self.status = e.to_string()
                }
            }
            _ if cmd.starts_with("Restore change ") || cmd.starts_with("Dismiss change ") => {
                if let Err(e) = self.share_action(cmd, window, cx) {
                    self.status = e.to_string()
                }
            }
            "Command palette" => return self.open_palette(window, cx),
            "Ask an Agent…" => return self.toggle_ask(window, cx),
            "Computers" => self.show_computers(window, cx),
            _ if cmd.starts_with("Computer action ") => self.computer_action(cmd, window, cx),
            "Keyboard shortcuts" | "Reset all shortcuts" => self.shortcut_command(cmd, cx),
            _ if cmd.starts_with("Record shortcut ") || cmd.starts_with("Restore shortcut ") => {
                self.shortcut_command(cmd, cx)
            }
            "Settings" => {
                self.record_key = None;
                self.tex_look(cx);
                return self.open_settings(None, window, cx);
            }
            // Main's Change theme… opens the themes; Switch theme flips light and dark.
            "Change theme" => {
                return self.open_settings(Some(ui::settings::Page::Appearance), window, cx);
            }
            "Switch theme" => return self.toggle_appearance(window, cx),
            _ if cmd == ui::word_inspector::BLOCKS_MENU => self.menu = cmd.into(),
            "Toggle autosave" => {
                self.prefs.autosave = !self.prefs.autosave;
                self.save_preferences();
                self.menu = "Settings".into()
            }
            // Main's choices: 1, 3, 10 or 30 seconds.
            "Autosave delay" => {
                self.prefs.autosave_delay = match self.prefs.autosave_delay {
                    1 => 3,
                    3 => 10,
                    10 => 30,
                    _ => 1,
                };
                self.save_preferences();
                self.menu = "Settings".into()
            }
            "Toggle history" => {
                self.prefs.history = !self.prefs.history;
                self.save_preferences();
                self.menu = "Settings".into()
            }
            "Clear recent" => {
                self.prefs.recent.clear();
                self.prefs.recent_opened.clear();
                previews::prune(&[]);
                self.save_preferences()
            }
            "Open folder" => return self.choose_folder(window, cx),
            "Close folder" => self.close_folder(),
            "Toggle Folder" => {
                if let Some(folder) = &mut self.folder {
                    folder.visible = !folder.visible;
                    self.prefs.folder_visible = folder.visible;
                    self.save_preferences();
                } else {
                    return self.choose_folder(window, cx);
                }
            }
            "Next tab" | "Previous tab" => {
                let count = self.tabs.len();
                if count > 0 {
                    let i = if cmd == "Next tab" {
                        (self.active + 1) % count
                    } else {
                        (self.active + count - 1) % count
                    };
                    return self.activate(i, window, cx);
                }
            }
            "Reopen" => {
                if let Some(path) = self.closed.pop() {
                    return self.open(vec![path], window, cx);
                }
            }
            // The tab in front stays; the rest close in turn, each asking about changes.
            "Close other tabs" => {
                // The kept tab goes first once, then the second closes until none is left.
                if !self.closing_others && self.active < self.tabs.len() {
                    let keep = self.tabs.remove(self.active);
                    self.tabs.insert(0, keep);
                    self.closing_others = true;
                }
                if self.tabs.len() > 1 {
                    self.active = 1;
                    return self.action("Close", window, cx);
                }
                self.closing_others = false;
                return self.activate(0, window, cx);
            }
            "Duplicate tab" => {
                if let Err(e) = self.duplicate_tab(window, cx) {
                    self.status = e.to_string()
                }
            }
            "Reload" => {
                if let Err(e) = self.reload(window, cx) {
                    self.status = e.to_string()
                }
            }
            "Reveal" => {
                if let Some(path) = self.tabs.get(self.active).and_then(File::path) {
                    cx.reveal_path(path);
                }
            }
            "Focus mode" | "Exit focus mode" | "Typewriter" | "Focus dim" => {
                if let Some(c) = ui::word_focus::FocusCommand::parse(cmd) {
                    self.focus_command(c)
                }
            }
            "Actual size" => {
                if let Some(tab) = self.tabs.get_mut(self.active) {
                    match tab {
                        // Main's Ctrl+0 fits a document's page width.
                        File::Word(t) => t.fit = true,
                        File::Other(n) => {
                            n.fit = false;
                            n.zoom = 1.
                        }
                    }
                }
            }
            "Install CLI" => cx
                .spawn_in(window, async move |this, cx| {
                    let result =
                        writan_services::remote::client::run(writan_services::cli::cli_install(
                            writan_services::Services::new(|_, _| {}),
                        ))
                        .await;
                    let _ = this.update(cx, |app, cx| {
                        app.status = result
                            .map(|_| "Command line tool installed".to_owned())
                            .unwrap_or_else(|e| e);
                        cx.notify()
                    });
                })
                .detach(),
            "Icon dark" | "Icon light" | "Icon blue" => {
                self.prefs.app_icon = cmd[5..].to_owned();
                self.save_preferences();
                self.sync_app_icon(window, cx);
            }
            "Copy as Markdown" => {
                if let Some(tab) = self.tabs.get_mut(self.active) {
                    match tab.markdown(cx) {
                        Ok(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                        Err(e) => self.status = e.to_string(),
                    }
                }
            }
            "Bundle open files to PDF" => return self.open_bundle(window, cx),
            "Default application" => return self.set_default(window, cx),
            "Check for updates" => {
                self.update.open = true;
                return self.check_updates(window, cx);
            }
            // Linux asks for a password and reopens Writan itself; elsewhere
            // Quit asks about unsaved work, then the installer takes over.
            "Install update" if cfg!(target_os = "linux") => {
                self.install_update(true, window, cx);
            }
            "Install update" => {
                self.install_after_quit = true;
                return self.command("Quit", window, cx);
            }
            "Convert File…" => return self.open_convert(window, cx),
            "This document looks wrong…" => return self.open_render_report(window, cx),
            "Word (.docx)" | "Excel (.xlsx)" | "PowerPoint (.pptx)" | "CSV (.csv)"
            | "Markdown (.md)" | "Plain text (.txt)" => {
                let ext = cmd.split_once("(.").unwrap().1.trim_end_matches(')');
                if let Err(e) = self.convert_active(ext, window, cx) {
                    self.status = e.to_string();
                }
            }
            "Recognize text" => return self.recognize(window, cx),
            "Print" | "Print…" => return self.print(window, cx),
            "Open" => return self.choose(window, cx),
            "Save"
            | "Save As"
            | "Export text"
            | "Export Markdown"
            | "Export PDF"
            | "Extract"
            | "Save flattened copy" => {
                return self.save(cmd, window, cx);
            }
            "Document" => return self.create("Untitled Document.docx", window, cx),
            "Workbook" => return self.create("Untitled Workbook.xlsx", window, cx),
            "Presentation" => return self.create("Untitled Presentation.pptx", window, cx),
            "Markdown" => return self.create("Untitled Note.md", window, cx),
            "Plain text" => return self.create("Untitled Text.txt", window, cx),
            "Close" => {
                if self.close_pictures(window, cx) {
                    return;
                }
                let Some(tab) = self.tabs.get(self.active) else {
                    self.quitting = false;
                    return;
                };
                if tab.dirty(cx) {
                    let question = prompt::Ask::save_changes(&tab.title());
                    return self.ask(question, window, cx, |this, answer, w, cx| match answer {
                        0 => this.action("Discard", w, cx),
                        2 => this.save_and_close(w, cx),
                        _ => {
                            this.quitting = false;
                            this.install_after_quit = false;
                            this.closing_others = false
                        }
                    });
                }
                return self.action("Discard", window, cx);
            }
            "Discard" => {
                // The next picture in its set takes its place, or the tab to the right, as on main.
                let closing = self.active;
                let in_set = self.set_neighbour(closing);
                if let Err(e) = self.close_tab(closing, cx) {
                    self.status = e.to_string();
                    cx.notify();
                    return;
                }
                let next = in_set.unwrap_or(closing.min(self.tabs.len().saturating_sub(1)));
                self.activate(next, window, cx);
                if self.quitting {
                    self.command("Quit", window, cx)
                } else if self.closing_others {
                    self.action("Close other tabs", window, cx)
                }
                return;
            }
            _ => self.command(cmd, window, cx),
        }
        self.redraw(window, cx)
    }
    fn text_input_changed(&self, window: &Window, cx: &mut Context<Self>) {
        window.notify_text_input_changed(&self.focus);
        self.redraw(window, cx)
    }
    fn scroll_word(&mut self, delta: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(self.active).and_then(File::word_mut) else {
            return;
        };
        tab.scroll -= f32::from(delta.y) as f64 / tab.zoom;
        tab.left -= f32::from(delta.x) as f64 / tab.zoom;
        self.redraw(window, cx);
    }
    fn redraw(&self, window: &Window, cx: &mut Context<Self>) {
        // On macOS, GPUI's frame waker can draw right after input. Forcing
        // displayLayer instead stops the display link and synchronizes Metal
        // submission with the AppKit transaction, including the next scroll.
        cx.notify();
        #[cfg(not(windows))]
        let _ = window;

        // A single key can request paint now instead of at the next vsync,
        // one frame sooner. Sustained input is frame_pump.rs's job. If the
        // window has an update region we may be inside GPUI's WM_PAINT
        // callback, where its trailing ValidateRect would clear a new request.
        #[cfg(windows)]
        if !self.paint_queued.get() && !Self::invalidate(window, false) {
            self.paint_queued.set(true);
            cx.spawn_in(window, async move |weak, cx| {
                let _ = weak.update_in(cx, |app, window, _| {
                    app.paint_queued.set(false);
                    Self::invalidate(window, true);
                });
            })
            .detach()
        }
    }

    #[cfg(windows)]
    fn invalidate(window: &Window, queued: bool) -> bool {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows_sys::Win32::Graphics::Gdi::{GetUpdateRect, InvalidateRect};
        if let Ok(handle) = HasWindowHandle::window_handle(window)
            && let RawWindowHandle::Win32(win) = handle.as_raw()
        {
            let hwnd = win.hwnd.get() as *mut _;
            // SAFETY: the window handle stays borrowed throughout both calls.
            // The null rectangles query and invalidate the entire client area
            // without drawing inline, erasing the background or retaining HWND.
            unsafe {
                if !queued && GetUpdateRect(hwnd, std::ptr::null_mut(), 0) != 0 {
                    return false;
                }
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
        }
        true
    }

    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy
            || self.palette.is_some()
            || crate::prompt::open(cx)
            || self.word_field_open(w, cx)
        {
            return;
        }
        let key = &e.keystroke;
        if self.presentation.is_some() {
            self.navigate_show(key.key.as_str(), w, cx);
            cx.stop_propagation();
            return;
        }
        // TeX's dialogs sit over Setup and Settings: Esc closes them, and
        // nothing behind takes keys.
        if self.tex_dialog_open() {
            if key.key == "escape" {
                self.tex_close_offer();
                self.menu.clear();
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if self.setup_key(key, cx) {
            cx.stop_propagation();
            return;
        }
        // Settings keeps its keys: Esc closes it, and nothing behind it runs.
        if self.settings.is_some() {
            if self.settings_key(key, w, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if key.key == "f5"
            && self.dialog.is_none()
            && matches!(self.tabs.get(self.active), Some(File::Other(n)) if matches!(n.model,Model::Slides(_)))
        {
            self.play(!key.modifiers.shift, w, cx);
            cx.stop_propagation();
            return;
        }
        if key.key == "escape" && (self.dialog.is_some() || !self.menu.is_empty()) {
            self.dialog = None;
            self.menu.clear();
            self.focus.focus(w, cx);
            cx.notify();
            return;
        }
        if self.dialog.is_some() {
            if key.key == "enter" {
                self.apply_dialog(w, cx);
            }
            return;
        }
        if let Some(File::Other(n)) = self.tabs.get(self.active)
            && let Some(notes) = &n.notes.editor
            && notes.state.focus_handle(cx).is_focused(w)
        {
            if key.key == "escape" {
                self.focus.focus(w, cx);
                cx.stop_propagation();
                return;
            }
            if !((key.modifiers.control || key.modifiers.platform)
                && matches!(key.key.as_str(), "s" | "w" | "o" | "n" | "k"))
            {
                return;
            }
        }
        if let Some(bar) = &self.find {
            if key.key == "escape" {
                self.close_find(w, cx);
                cx.stop_propagation();
                return;
            }
            if (bar.query.focus_handle(cx).is_focused(w)
                || bar.replacement.focus_handle(cx).is_focused(w))
                && !((key.modifiers.platform || key.modifiers.control)
                    && matches!(key.key.as_str(), "f" | "h"))
            {
                return;
            }
        }
        // The cell editor keeps its keys; Enter, Tab and Escape finish typing.
        if self.sheet_editing(w, cx)
            && (self.sheet_editor_key(key, w, cx) || self.sheet_editing(w, cx))
        {
            return;
        }
        if self.sheet_field_focused(w, cx) {
            if key.key == "escape" {
                self.sheet_field_escape(w, cx);
            }
            if !((key.modifiers.platform || key.modifiers.control)
                && matches!(key.key.as_str(), "s" | "w" | "o" | "n" | "t" | "k"))
            {
                return;
            }
        }
        // Control+Alt is AltGr on Windows and Linux, which types characters.
        let altgr = !cfg!(target_os = "macos") && key.modifiers.control && key.modifiers.alt;
        if key.modifiers.platform || key.modifiers.control {
            let cmd = match key.key.as_str() {
                _ if altgr && key.key != "o" => "",
                "o" if key.modifiers.alt => "Recognize text",
                "o" => "Open",
                "p" => "Print",
                "t" if key.modifiers.shift => "Reopen",
                "t" => "Home",
                "d" if key.modifiers.shift => "Duplicate tab",
                "e" if key.modifiers.shift => "Toggle Folder",
                "]" if key.modifiers.shift => "Next tab",
                "[" if key.modifiers.shift => "Previous tab",
                "s" if key.modifiers.shift => "Save As",
                "s" => "Save",
                "w" => "Close",
                "n" => "Document",
                "f" => "Find",
                "h" => "Replace",
                "k" if key.modifiers.shift => "Link",
                "k" => "Command palette",
                // Main's Go to tab 1–9 and, off macOS, Ctrl+Tab between tabs.
                d @ ("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9")
                    if !key.modifiers.shift && !key.modifiers.alt =>
                {
                    let i = d.parse::<usize>().unwrap_or(1) - 1;
                    if i < self.tabs.len() {
                        self.activate(i, w, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                "tab" if !cfg!(target_os = "macos") && key.modifiers.shift => "Previous tab",
                "tab" if !cfg!(target_os = "macos") => "Next tab",
                // Main's Reload from disk; Ctrl+R is not Align right there.
                "r" => "Reload",
                "0" => "Actual size",
                "-" => "Minus",
                "=" | "+" => "Plus",
                "enter" => "Page break",
                "e" => "AlignCenter",
                "l" => "AlignLeft",
                "j" => "AlignJustify",
                _ => "",
            };
            if !cmd.is_empty() {
                self.action(cmd, w, cx);
                cx.stop_propagation();
                return;
            }
        }
        if matches!(self.tabs.get(self.active), Some(File::Other(_))) {
            // Esc leaves focus mode, unless the find bar has it.
            if key.key == "escape" && self.focus_mode && self.find.is_none() {
                self.focus_mode = false;
                cx.stop_propagation();
                cx.notify();
                return;
            }
            self.native_key(key, w, cx);
            return;
        }
        if let Some(tab) = self.tabs.get_mut(self.active).and_then(File::word_mut) {
            if !tab.key(key, w, cx) {
                // Esc leaves focus mode when nothing else used it.
                if key.key == "escape" && self.focus_mode {
                    self.focus_mode = false;
                    cx.stop_propagation();
                    self.redraw(w, cx);
                }
                return;
            }
            tab.end_composition();
            cx.stop_propagation();
            self.status.clear();
            self.text_input_changed(w, cx)
        }
    }
    fn editor(&self, cx: &Context<Self>) -> AnyElement {
        let view = cx.entity();
        div()
            .size_full()
            .overflow_hidden()
            .map(|d| {
                if self.word_link_cursor() {
                    d.cursor_pointer()
                } else {
                    d.cursor_text()
                }
            })
            .id("word-pages")
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if !over {
                    this.word_unhover(cx)
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, w, cx| {
                    if this.busy {
                        return;
                    }
                    this.dragging = true;
                    let Some(tab) = this.tabs.get_mut(this.active).and_then(File::word_mut) else {
                        return;
                    };
                    tab.end_composition();
                    tab.menu = None;
                    tab.hover = None;
                    tab.link_preview = None;
                    tab.history.tip = None;
                    tab.history.rest += 1;
                    this.focus.focus(w, cx);
                    let at = e.position - this.bounds.origin;
                    let width = f32::from(this.bounds.size.width).into();
                    let mut host = Host(w.text_system().clone());
                    // Ctrl+Click opens the link drawn under the pointer, as on main.
                    let link = word_hover::link_modifier(&e.modifiers)
                        .then(|| {
                            tab.link_under(
                                &mut host,
                                f32::from(at.x).into(),
                                f32::from(at.y).into(),
                                width,
                            )
                        })
                        .flatten();
                    tab.press(
                        &mut host,
                        word_pointer::Press {
                            x: f32::from(at.x).into(),
                            y: f32::from(at.y).into(),
                            shift: e.modifiers.shift,
                            count: e.click_count as u32,
                        },
                        width,
                    );
                    if let Some(url) = link.filter(|u| word_link::openable(u)) {
                        cx.open_url(&url);
                    }
                    // Double-clicking an equation opens it for editing, as on main.
                    if e.click_count == 2 && tab.doc.state().math_tag.is_some() {
                        return this.open_equation(true, w, cx);
                    }
                    // And a picture in the Images editor, unless it is a linked Excel chart.
                    if e.click_count == 2 && tab.doc.state().image.is_some() {
                        return this.edit_picture(w, cx);
                    }
                    this.redraw(w, cx)
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, w, cx| {
                if !e.dragging() {
                    let at = e.position - this.bounds.origin;
                    let ctrl = word_hover::link_modifier(&e.modifiers);
                    this.rest_pointer(f32::from(at.x).into(), f32::from(at.y).into(), w, cx);
                    return this.word_hover(
                        f32::from(at.x).into(),
                        f32::from(at.y).into(),
                        ctrl,
                        w,
                        cx,
                    );
                }
                if this.dragging && e.dragging() {
                    let Some(tab) = this.tabs.get_mut(this.active).and_then(File::word_mut) else {
                        return;
                    };
                    let at = e.position - this.bounds.origin;
                    let size = this.bounds.size;
                    if tab.drag_to(
                        &mut Host(w.text_system().clone()),
                        f32::from(at.x).into(),
                        f32::from(at.y).into(),
                        f32::from(size.width).into(),
                        f32::from(size.height).into(),
                    ) {
                        this.redraw(w, cx)
                    }
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, e: &MouseDownEvent, w, cx| {
                    let at = e.position - this.bounds.origin;
                    this.word_context(f32::from(at.x).into(), f32::from(at.y).into(), w, cx)
                }),
            )
            .on_scroll(cx.listener(|this, e: &ScrollEvent, w, cx| {
                if let Some(tab) = this.tabs.get_mut(this.active).and_then(File::word_mut) {
                    tab.hover = None;
                    tab.link_preview = None;
                    tab.history.tip = None;
                    tab.history.rest += 1;
                }
                if (e.modifiers.control || e.modifiers.platform)
                    && let Some(tab) = this.tabs.get_mut(this.active).and_then(File::word_mut)
                {
                    let precise = matches!(e.delta, ScrollDelta::Pixels(_));
                    let dy = f32::from(e.delta.pixel_delta(px(32.)).y) as f64;
                    let y = f32::from((e.position - this.bounds.origin).y) as f64;
                    tab.wheel_zoom(dy, precise, y);
                    return this.redraw(w, cx);
                }
                this.scroll_word(e.delta.pixel_delta(px(32.)), w, cx)
            }))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, w, cx| {
                        view.update(cx, |this, cx| {
                            this.bounds = bounds;
                            w.handle_input(
                                &this.focus,
                                ElementInputHandler::new(bounds, cx.entity()),
                                cx,
                            );
                            if let Some(tab) =
                                this.tabs.get_mut(this.active).and_then(File::word_mut)
                            {
                                tab.paint(bounds, this.prefs.real_pages, w, cx);
                                this.spelling_tick(w, cx);
                                this.caret_tick(w, cx)
                            }
                        });
                    },
                )
                .size_full(),
            )
            .children(
                self.tabs
                    .get(self.active)
                    .and_then(File::word)
                    .and_then(|t| self.word_menu(t, cx)),
            )
            .children(
                self.tabs
                    .get(self.active)
                    .and_then(File::word)
                    .and_then(|t| self.crop_bar(t, cx)),
            )
            .children(
                self.tabs
                    .get(self.active)
                    .and_then(File::word)
                    .and_then(|t| self.link_popover(t, cx)),
            )
            .children(
                self.tabs
                    .get(self.active)
                    .and_then(File::word)
                    .and_then(|t| self.word_tooltip(t)),
            )
            .children(
                self.tabs
                    .get(self.active)
                    .and_then(File::word)
                    .and_then(|t| self.last_change_tip(t)),
            )
            .into_any_element()
    }
}
fn main() {
    // glibc gives each thread an arena and raises its mmap threshold after
    // the first large free, so the page bitmaps that background jobs make and
    // free (15 to 20 MB each) stay in the arenas and are never returned. A
    // fixed threshold maps blocks of 256 KB and more on their own, and frees
    // them back to the system.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: called first in main, before any other thread starts or allocates.
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 256 << 10);
    }
    sheet::remember_offset();
    let started = std::time::Instant::now();
    // Before an update can move this bundle aside (services' update.rs).
    #[cfg(target_os = "macos")]
    writan_services::update::remember_bundle();
    if let Some(code) = writan_services::command::run() {
        std::process::exit(code);
    }
    // One app per user, as main's: a second launch hands its files to the running one.
    let measuring = [
        "WRITAN_PERF_STARTUP_FILE",
        "WRITAN_GPUI_PROBE",
        "WRITAN_GPUI_CHECK",
    ]
    .iter()
    .any(|v| std::env::var_os(v).is_some());
    let single = writan_services::headless::job().is_none() && !measuring;
    if single
        && writan_services::instance::hand_off(
            &std::env::args().collect::<Vec<_>>(),
            &std::env::current_dir()
                .unwrap_or_default()
                .to_string_lossy(),
        )
    {
        std::process::exit(0);
    }
    let application = gpui_platform::application();
    let (sender, opened) = async_channel::unbounded::<Vec<writan_services::cli::OpenRequest>>();
    #[cfg(target_os = "macos")]
    {
        let sender = sender.clone();
        application.on_open_urls(move |urls| {
            let files = urls
                .into_iter()
                .filter_map(|s| url::Url::parse(&s).ok()?.to_file_path().ok())
                .map(|path| {
                    writan_services::cli::OpenRequest::plain(path.to_string_lossy().into_owned())
                })
                .collect();
            let _ = sender.try_send(files);
        });
    }
    application.run(move |cx| {
        gpui_component::init(cx);
        // Dialogs are drawn in the window on every system, as on main.
        cx.set_prompt_builder(prompt::render);
        sheet::bind_keys(cx);
        paint::add_fonts(cx);
        let job = writan_services::headless::job();
        let first_launch = storage::profile().is_none_or(|p| {
            !p.join("workspace.json").exists() && !p.join(migrate::EXPORT).exists()
        });
        let prefs=storage::Preferences::read();
        pdf_ocr::set_languages(&prefs.ocr_languages);
        if job.is_none() {
            menus::install(cx,&prefs.shortcuts);
            #[cfg(target_os = "macos")]
            {
                let sender = sender.clone();
                writan_services::services::install(&writan_services::Services::new(move |event,payload| {
                    if event=="open-requested" && let Ok(files) = serde_json::from_value(payload) {
                        let _ = sender.try_send(files);
                    }
                }));
            }
            if single {
                writan_services::command::app_started();
                let sender = sender.clone();
                writan_services::instance::listen(move |files| {
                    let _ = sender.try_send(files);
                });
                cx.on_app_quit(|_| async {
                    writan_services::collab::end_on_exit();
                    writan_services::instance::stop();
                    writan_services::command::app_quit();
                })
                .detach();
            }
        }
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let bounds = Bounds::centered(None, size(px(1320.), px(860.)), cx);
        let opening = cx.open_window(
            WindowOptions {
                show: job.is_none(),
                focus: job.is_none(),
                titlebar: Some(TitlebarOptions {
                    title: Some("Writan".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(14.), px(14.))),
                }),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                // desktop.json's 480 by 360, or Omarchy's tiles, which can be smaller.
                window_decorations: window_frame::decorations(),
                icon: window_frame::icon(),
                window_min_size: Some(if window_frame::tiled() {
                    size(px(360.), px(240.))
                } else {
                    size(px(480.), px(360.))
                }),
                ..Default::default()
            },
            move |w, cx| {
                let view = cx.new(|cx| {
                    if let Some(job) = job {
                        std::process::exit(terminal::run(job, w, cx).unwrap_or_else(|e| {
                            eprintln!("writan: {}: {e:#}", job.file);
                            2
                        }));
                    }
                    let focus = cx.focus_handle();
                    focus.focus(w, cx);
                    let mut app = Workspace {
                        computers:Default::default(),
                        collab:Default::default(),
                        focus,
                        tabs: vec![],
                        folder: None,
                        closed: vec![],
                        strip: ScrollHandle::new(),
                        #[cfg(windows)]
                        paint_queued: Default::default(),
                        presentation: None,
                        active: 0,
                        status: String::new(),
                        bounds: Bounds::default(),
                        busy: false,
                        menu: String::new(),
                        palette: None,
                        record_key:None,
                        find: None,
                        dialog: None,
                        prefs,
                        versions: vec![],
                        review: Default::default(),
                        requested: None,
                        page_open: true,
                        file_open: false,
                        excel_open: false,
                        quitting: false,
                        close_after_save: false,

                        dragging: false,
                        checkpoint_pending: false,
                        autosave_at: None,
                        focus_mode: false,
                        tex: Default::default(),
                        last_input: None,
                        themes: appearance::Themes {
                            system_dark: appearance::system_dark(w.appearance()),
                            ..Default::default()
                        },
                        update: Default::default(),
                        install_after_quit: false,
                        settings: None,
                        setup: None,
                        new_file: None,
                        new_menu_x: 160.,
                        setup_details: Default::default(),
                        tab_menu: None,
                        tab_drag: None,
                        closing_others: false,
                        analytics: Default::default(),
                        home_filter: "all",
                        home_menu: None,
                        previews: None,
                    };
                    if storage::settings_damaged() {
                        app.status = "Some settings couldn’t be read and were reset · The old file is workspace.json.bad".into();
                    }
                    app.apply_theme(w, cx);
                    cx.observe_window_appearance(w, |this, w, cx| {
                        this.themes.system_dark = appearance::system_dark(w.appearance());
                        this.apply_theme(w, cx)
                    })
                    .detach();
                    if let Some(out) = std::env::var_os("WRITAN_PERF_STARTUP_FILE") {
                        cx.on_next_frame(w,move |_,w,cx|{
                            cx.on_next_frame(w,move |_,_,cx|{
                                let json=serde_json::json!({"processToShellMountMs":started.elapsed().as_secs_f64()*1000.});
                                if let Err(e)=document::write_new(&PathBuf::from(out),json.to_string().as_bytes()) {eprintln!("{e:#}");}
                                cx.quit()
                            });
                        });
                    } else if let Some(dir) = std::env::var_os("WRITAN_GPUI_CHECK") {
                        probe::workspace(dir.into(), w, cx)
                    } else if let Some(file) = std::env::var_os("WRITAN_GPUI_PROBE") {
                        probe::start(PathBuf::from(file), w, cx);
                        probe::tick(w, cx);
                    } else {
                        app.open_requests(writan_services::cli::opens_from_args(
                            &std::env::args().collect::<Vec<_>>(),
                            &std::env::current_dir().unwrap_or_default().to_string_lossy(),
                        ),w,cx);
                        // Files from Finder, a later launch or a file manager's menu.
                        cx.spawn_in(w, async move |this,cx| {
                            while let Ok(files) = opened.recv().await {
                                if this.update_in(cx,|this,w,cx| {
                                    this.open_requests(files,w,cx);
                                    w.activate_window();
                                }).is_err(){break}
                            }
                        }).detach();
                        if let Err(e) = app.recover(w, cx) {
                            app.status = e.to_string()
                        }
                        app.follow_ai_settings(w, cx);
                        app.restore_folder(w, cx);
                        // The first start shows the setup, unless the Tauri app's was done.
                        if !app.prefs.setup_done {
                            app.setup = Some(0);
                        }
                        // The themes folder and Omarchy's palette, after the first frame.
                        cx.on_next_frame(w, move |this: &mut Workspace, w, cx| {
                            this.read_themes(w, cx);
                            this.watch_themes(w, cx);
                            this.schedule_update_checks(w, cx);
                            let launch_ms = started.elapsed().as_secs_f64() * 1000.;
                            this.start_analytics(launch_ms, first_launch, w, cx);
                        });
                    }
                    app
                });
                let weak = view.downgrade();
                w.on_window_should_close(cx, move |w, cx| {
                    let dirty = weak.update(cx, |app, cx| {
                        app.flush_autosave(cx);
                        app.tabs.iter().any(|t| t.dirty(cx))
                    });
                    match dirty {
                        // Asks about each document with changes, as Quit does, then closes.
                        Ok(true) => {
                            if !prompt::open(cx) {
                                w.dispatch_action(Box::new(menus::Command("Quit")), cx);
                            }
                            false
                        }
                        Ok(false) => weak.update(cx, |app, cx| app.clear_clean_snapshots(cx)).unwrap_or(true),
                        Err(_) => true,
                    }
                });
                #[cfg(windows)]
                frame_pump::install(w);
                cx.new(|cx| Root::new(view, w, cx))
            },
        );
        cx.spawn(async move |cx| {
            if let Err(e) = opening.await {
                eprintln!("Cannot open GPUI window: {e:#}");
                if let Ok(file) = std::env::var("WRITAN_GPUI_PROBE") {
                    let _ = document::write_new(
                        &PathBuf::from(format!("{file}.json")),
                        serde_json::json!({"error":format!("{e:#}")})
                            .to_string()
                            .as_bytes(),
                    );
                }
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        if job.is_none() {
            cx.activate(true);
        }
    });
}
