#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod check;
mod commands;
mod document;
mod icons;
mod ime;
mod input;
mod menus;
mod paint;
mod pdf;
mod probe;
mod ui;
use document::Tab;
use gpui::{prelude::*, *};
use gpui_component::{
    Root,
    input::{Input, InputState},
};
use paint::Host;
use std::path::PathBuf;

struct Workspace {
    focus: FocusHandle,
    tabs: Vec<Tab>,
    active: usize,
    status: String,
    bounds: Bounds<Pixels>,
    busy: bool,
    menu: String,
    dialog: Option<(String, Entity<InputState>, Option<Entity<InputState>>)>,
    panels: [bool; 2],
    requested: Option<(usize, Pixels)>,
    page_open: bool,
    file_open: bool,
    excel_open: bool,
    recent: Vec<PathBuf>,
    dragging: bool,
}

impl Workspace {
    fn show(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs.push(tab);
        self.activate(self.tabs.len() - 1, window, cx);
    }
    fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.active = index;
        self.status.clear();
        self.menu.clear();
        self.dialog = None;
        self.focus.focus(window, cx);
        cx.notify()
    }
    fn open(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        for path in paths {
            if let Some(i) = self
                .tabs
                .iter()
                .position(|t| t.path.as_ref() == Some(&path))
            {
                self.activate(i, window, cx);
                continue;
            }
            match Tab::open(&path) {
                Ok(tab) => {
                    self.recent.retain(|p| p != &path);
                    self.recent.insert(0, path);
                    self.recent.truncate(24);
                    self.show(tab, window, cx)
                }
                Err(e) => self.status = format!("Cannot open {} · {e}", path.display()),
            }
        }
        cx.notify()
    }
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
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        if cmd == "Save" && tab.path.is_some() {
            self.status = match self.tabs[index].save() {
                Ok(()) => String::new(),
                Err(e) => e.to_string(),
            };
            cx.notify();
            return;
        }
        let pdf = cmd == "Export PDF";
        let export = cmd == "Export text";
        let mut name = PathBuf::from(&tab.name);
        if pdf {
            name.set_extension("pdf");
        }
        if export {
            name.set_extension("txt");
        }
        let prompt =
            cx.prompt_for_new_path(&std::env::home_dir().unwrap_or_default(), name.to_str());
        self.busy = true;
        cx.spawn_in(window, async move |this, cx| {
            let answer = prompt.await;
            let _ = this.update_in(cx, |this, w, cx| {
                this.busy = false;
                let tab = &mut this.tabs[index];
                this.status = match answer {
                    Ok(Ok(Some(path))) => {
                        let result = if pdf {
                            tab.pdf(&mut Host(w.text_system().clone()))
                                .and_then(|data| document::write_new(&path, &data))
                        } else if export {
                            tab.export(&path)
                        } else if path.extension() != name.extension() {
                            Err(anyhow::anyhow!("Keep the original file extension"))
                        } else {
                            tab.save_copy(&path)
                        };
                        match result {
                            Ok(()) => format!("Saved {}", path.display()),
                            Err(e) => format!("Choose a new file · {e}"),
                        }
                    }
                    Ok(Err(e)) => e.to_string(),
                    _ => String::new(),
                };
                cx.notify()
            });
        })
        .detach()
    }

    fn action(&mut self, cmd: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.menu.clear();
        self.status.clear();
        self.focus.focus(window, cx);
        match cmd {
            "Open" => return self.choose(window, cx),
            "Save" | "Save As" | "Export text" | "Export PDF" => return self.save(cmd, window, cx),
            "Document" => return self.show(Tab::blank(), window, cx),
            "Close" => {
                let Some(tab) = self.tabs.get(self.active) else {
                    return;
                };
                if tab.doc.is_dirty() {
                    let prompt = window.prompt(
                        PromptLevel::Warning,
                        "Discard unsaved changes?",
                        Some(&tab.name),
                        &["Cancel", "Discard"],
                        cx,
                    );
                    self.busy = true;
                    cx.spawn_in(window, async move |this, cx| {
                        let discard = prompt.await == Ok(1);
                        let _ = this.update_in(cx, |this, w, cx| {
                            this.busy = false;
                            if discard {
                                this.action("Discard", w, cx)
                            }
                        });
                    })
                    .detach();
                    return;
                }
                return self.action("Discard", window, cx);
            }
            "Discard" => {
                self.tabs.remove(self.active);
                return self.activate(self.active.saturating_sub(1), window, cx);
            }
            _ => self.command(cmd, window, cx),
        }
        cx.notify()
    }
    fn text_input_changed(&self, window: &Window, cx: &mut Context<Self>) {
        window.notify_text_input_changed(&self.focus);
        cx.notify();

        // GPUI 0.3 on Windows normally queues WM_PAINT on the next vsync.
        // Ask for it as soon as the input queue drains. Windows coalesces
        // invalidations, and GPUI still owns drawing and presenting the frame.
        #[cfg(windows)]
        {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(handle) = HasWindowHandle::window_handle(window)
                && let RawWindowHandle::Win32(win) = handle.as_raw()
            {
                // SAFETY: the borrowed HWND is live for this call. A null rect
                // requests the client area without erasing or drawing inline.
                unsafe {
                    windows_sys::Win32::Graphics::Gdi::InvalidateRect(
                        win.hwnd.get() as *mut _,
                        std::ptr::null(),
                        0,
                    );
                }
            }
        }
    }

    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let key = &e.keystroke;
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
        if key.modifiers.platform || key.modifiers.control {
            let cmd = match key.key.as_str() {
                "o" => "Open",
                "s" if key.modifiers.shift => "Save As",
                "s" => "Save",
                "w" => "Close",
                "n" => "Document",
                "f" => "Find",
                "h" => "Replace",
                "k" => "Link",
                "0" => "Fit",
                "-" => "Minus",
                "=" | "+" => "Plus",
                "enter" => "Page break",
                "e" => "AlignCenter",
                "l" => "AlignLeft",
                "r" => "AlignRight",
                "j" => "AlignJustify",
                _ => "",
            };
            if !cmd.is_empty() {
                self.action(cmd, w, cx);
                cx.stop_propagation();
                return;
            }
        }
        if let Some(tab) = self.tabs.get_mut(self.active) {
            if !key.modifiers.control
                && !key.modifiers.platform
                && !matches!(
                    key.key.as_str(),
                    "escape"
                        | "enter"
                        | "backspace"
                        | "delete"
                        | "tab"
                        | "left"
                        | "right"
                        | "up"
                        | "down"
                        | "home"
                        | "end"
                        | "pageup"
                        | "pagedown"
                )
            {
                return;
            }
            tab.marked = None;
            if key.key == "escape" {
                tab.doc.exit_header_footer()
            } else {
                tab.key(key, w, cx);
                cx.stop_propagation();
            }
            self.status.clear();
            self.text_input_changed(w, cx)
        }
    }
    fn editor(&self, cx: &Context<Self>) -> AnyElement {
        let view = cx.entity();
        div()
            .size_full()
            .overflow_hidden()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, w, cx| {
                    if this.busy {
                        return;
                    }
                    this.dragging = true;
                    this.tabs[this.active].marked = None;
                    this.focus.focus(w, cx);
                    this.tabs[this.active].pointer(
                        e.position,
                        Some(e),
                        this.bounds,
                        &mut Host(w.text_system().clone()),
                    );
                    if (e.modifiers.control || e.modifiers.platform)
                        && let Some(url) = this.tabs[this.active].doc.link()
                        && ["https://", "http://", "mailto:"]
                            .iter()
                            .any(|s| url.starts_with(s))
                        && !url.chars().any(char::is_control)
                    {
                        cx.open_url(&url);
                    }
                    cx.notify()
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, w, cx| {
                if this.dragging && e.dragging() {
                    this.tabs[this.active].pointer(
                        e.position,
                        None,
                        this.bounds,
                        &mut Host(w.text_system().clone()),
                    );
                    if (e.modifiers.control || e.modifiers.platform)
                        && let Some(url) = this.tabs[this.active].doc.link()
                        && ["https://", "http://", "mailto:"]
                            .iter()
                            .any(|s| url.starts_with(s))
                        && !url.chars().any(char::is_control)
                    {
                        cx.open_url(&url);
                    }
                    cx.notify()
                }
            }))
            .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                let delta = e.delta.pixel_delta(px(32.));
                let tab = &mut this.tabs[this.active];
                tab.scroll -= f32::from(delta.y) as f64 / tab.zoom;
                tab.left -= f32::from(delta.x) as f64 / tab.zoom;
                cx.notify()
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
                            if let Some(tab) = this.tabs.get_mut(this.active) {
                                tab.paint(bounds, w, cx)
                            }
                        });
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}
fn main() {
    gpui_platform::application().run(|cx| {
        gpui_component::init(cx);
        paint::add_fonts(cx);
        menus::install(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let bounds = Bounds::centered(None, size(px(1320.), px(860.)), cx);
        let opening = cx.open_window(
            WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("Writan".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(14.), px(14.))),
                }),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |w, cx| {
                let view = cx.new(|cx| {
                    let focus = cx.focus_handle();
                    focus.focus(w, cx);
                    let mut app = Workspace {
                        focus,
                        tabs: vec![],
                        active: 0,
                        status: String::new(),
                        bounds: Bounds::default(),
                        busy: false,
                        menu: String::new(),
                        dialog: None,
                        panels: [true, true],
                        requested: None,
                        page_open: true,
                        file_open: false,
                        excel_open: false,
                        recent: vec![],
                        dragging: false,
                    };
                    if let Some(file) = std::env::var_os("WRITAN_GPUI_PROBE") {
                        probe::start(PathBuf::from(file), w, cx);
                    } else {
                        app.open(
                            std::env::args_os().skip(1).map(PathBuf::from).collect(),
                            w,
                            cx,
                        )
                    }
                    app
                });
                let weak = view.downgrade();
                w.on_window_should_close(cx, move |_, cx| {
                    weak.update(cx, |app, cx| {
                        if let Some(i) = app.tabs.iter().position(|t| t.doc.is_dirty()) {
                            app.active = i;
                            app.status = "Save a copy or use Close to discard changes first".into();
                            cx.notify();
                            false
                        } else {
                            true
                        }
                    })
                    .unwrap_or(true)
                });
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
        cx.activate(true);
    });
}
