#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod document;
mod input;
mod paint;
mod probe;
use document::{Document, Tab};
use gpui::{prelude::*, *};
use gpui_component::{Root, input::Textarea};
use paint::Host;
use std::path::PathBuf;

struct Workspace {
    focus: FocusHandle,
    tabs: Vec<Tab>,
    active: usize,
    status: String,
    bounds: Bounds<Pixels>,
    busy: bool,
}

impl Workspace {
    fn show(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs.push(tab);
        self.activate(self.tabs.len() - 1, window, cx);
    }
    fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.active = index;
        self.status.clear();
        self.focus.focus(window, cx);
        if let Some(Tab {
            doc: Document::Text(state, _),
            ..
        }) = self.tabs.get(index)
        {
            state.focus_handle(cx).focus(window, cx)
        }
        cx.notify()
    }
    fn open(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        for path in paths {
            match Tab::open(&path, window, cx) {
                Ok(tab) => self.show(tab, window, cx),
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
    fn save(&mut self, export: bool, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.active;
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        if matches!(tab.doc, Document::Pdf(..) | Document::Picture(_)) {
            return;
        }
        let mut name = PathBuf::from(&tab.name);
        if export {
            name.set_extension(if matches!(tab.doc, Document::Sheet(_)) {
                "csv"
            } else {
                "txt"
            });
        }
        let prompt =
            cx.prompt_for_new_path(&std::env::home_dir().unwrap_or_default(), name.to_str());
        self.busy = true;
        cx.spawn_in(window, async move |this, cx| {
            let answer = prompt.await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.busy = false;
                let tab = &mut this.tabs[index];
                this.status = match answer {
                    Ok(Ok(Some(path))) => {
                        let result = if export {
                            tab.doc.export(&path)
                        } else if path.extension() != name.extension() {
                            Err(anyhow::anyhow!("Keep the original file extension"))
                        } else {
                            tab.doc.save_copy(&path, cx)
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
        match cmd {
            "Open" => return self.choose(window, cx),
            "Save copy" | "Export text" | "Export CSV" => {
                return self.save(cmd != "Save copy", window, cx);
            }
            "Word" | "Excel" | "PowerPoint" | "Markdown" => {
                let ext = match cmd {
                    "Word" => "docx",
                    "Excel" => "xlsx",
                    "PowerPoint" => "pptx",
                    _ => "md",
                };
                let tab = Tab::blank(ext, window, cx);
                return self.show(tab, window, cx);
            }
            "Close" => {
                let Some(tab) = self.tabs.get(self.active) else {
                    return;
                };
                if tab.doc.dirty(cx) {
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
            _ => {}
        }
        self.focus.focus(window, cx);
        if let Some(tab) = self.tabs.get_mut(self.active) {
            match cmd {
                "Previous" | "Next" => {
                    if let Err(e) = tab.doc.step(if cmd == "Previous" { -1 } else { 1 }) {
                        self.status = e.to_string()
                    }
                    tab.scroll = 0.;
                    tab.left = 0.;
                }
                "−" => tab.zoom = (tab.zoom - 0.1).max(0.3),
                "+" => tab.zoom = (tab.zoom + 0.1).min(3.),
                "Text box" => {
                    if let Document::Slides(v) = &mut tab.doc {
                        let id = v.insert_text_box();
                        v.begin_edit(&mut Host(window.text_system().clone()), id, None);
                    }
                }
                "Add slide" => {
                    if let Document::Slides(v) = &mut tab.doc {
                        v.add_slide(v.selection().active, None)
                    }
                }
                _ => {
                    let k = match cmd {
                        "Undo" => "ctrl-z",
                        "Redo" => "ctrl-y",
                        "Bold" => "ctrl-b",
                        "Italic" => "ctrl-i",
                        "Underline" => "ctrl-u",
                        _ => return,
                    };
                    tab.key(&Keystroke::parse(k).unwrap(), window, cx)
                }
            }
        }
        cx.notify();
    }
    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let key = &e.keystroke;
        if key.modifiers.platform || key.modifiers.control {
            let cmd = match key.key.as_str() {
                "o" => "Open",
                "s" => "Save copy",
                "w" => "Close",
                "n" => "Word",
                _ => "",
            };
            if !cmd.is_empty() {
                self.action(cmd, w, cx);
                cx.stop_propagation();
                return;
            }
        }
        if let Some(tab) = self.tabs.get_mut(self.active) {
            tab.key(key, w, cx);
            self.status.clear();
            cx.notify()
        }
    }
    fn button(&self, label: &'static str, cx: &Context<Self>) -> impl IntoElement {
        div()
            .id(label)
            .px_3()
            .py_1()
            .rounded_md()
            .cursor_pointer()
            .flex_none()
            .hover(|s| s.bg(rgb(0xe2e8f2)))
            .on_click(cx.listener(move |this, _, w, cx| this.action(label, w, cx)))
            .child(label)
    }

    fn editor(&self, cx: &Context<Self>) -> AnyElement {
        let Some(tab) = self.tabs.get(self.active) else {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_5()
                .child(
                    div()
                        .text_3xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Writan"),
                )
                .child("Open a local file or start a document")
                .child(div().flex().bg(white()).rounded_lg().p_3().children(
                    ["Word", "Excel", "PowerPoint", "Markdown"].map(|s| self.button(s, cx)),
                ))
                .into_any_element();
        };
        let picture = |image: ImageSource| {
            div()
                .size_full()
                .p_4()
                .child(img(image).size_full().object_fit(ObjectFit::Contain))
                .into_any_element()
        };
        match &tab.doc {
            Document::Pdf(_, _, image) => picture(image.clone().into()),
            Document::Picture(path) => picture(path.clone().into()),
            Document::Text(state, _) => div()
                .size_full()
                .bg(white())
                .p_6()
                .child(Textarea::new(state).h(relative(1.)).appearance(false))
                .into_any_element(),
            _ => {
                let view = cx.entity();
                div()
                    .size_full()
                    .overflow_hidden()
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e, w, cx| {
                            this.focus.focus(w, cx);
                            this.tabs[this.active].click(
                                e,
                                this.bounds,
                                &mut Host(w.text_system().clone()),
                            );
                            cx.notify()
                        }),
                    )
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
    }
}
impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let row = || {
            div()
                .flex()
                .flex_none()
                .items_center()
                .px_3()
                .gap_1()
                .h(px(44.))
                .border_b_1()
                .border_color(rgb(0xd9dee6))
        };
        let mut tabs = row()
            .id("tabs")
            .overflow_x_scroll()
            .bg(rgb(0xf1f3f7))
            .child(self.button("Open", cx));
        for (i, t) in self.tabs.iter().enumerate() {
            let active = i == self.active;
            let label = format!("{}{}", if t.doc.dirty(cx) { "•  " } else { "" }, t.name);
            tabs = tabs.child(
                div()
                    .id(("tab", i))
                    .py_1()
                    .px_4()
                    .rounded_md()
                    .cursor_pointer()
                    .flex_none()
                    .when(active, |s| {
                        s.bg(white()).shadow_sm().text_color(rgb(0x1752a5))
                    })
                    .child(label)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if !this.busy {
                            this.activate(i, w, cx)
                        }
                    })),
            );
        }
        let mut tools: Vec<&'static str> = vec![];
        let mut info = String::new();
        if let Some(t) = self.tabs.get(self.active) {
            window.set_window_title(&format!("{} — Writan GPUI", t.name));
            if !matches!(t.doc, Document::Picture(_) | Document::Pdf(..)) {
                tools.push("Save copy")
            }
            match &t.doc {
                Document::Word(v) => {
                    tools.extend([
                        "Export text",
                        "Undo",
                        "Redo",
                        "Bold",
                        "Italic",
                        "Underline",
                        "−",
                        "+",
                    ]);
                    info = format!(
                        "Word   ·   {} pages   ·   {:.0}%",
                        v.page_count(),
                        t.zoom * 100.
                    );
                }
                Document::Slides(v) => {
                    tools.extend([
                        "Export text",
                        "Undo",
                        "Redo",
                        "Previous",
                        "Next",
                        "Add slide",
                        "Text box",
                        "−",
                        "+",
                    ]);
                    info = format!("Slide {} of {}", v.selection().active + 1, v.slides().len())
                }
                Document::Sheet(v) => {
                    tools.extend(["Export CSV", "Undo", "Redo", "Previous", "Next", "−", "+"]);
                    let sel = v.selection();
                    let cell = v.cell_info(sel.sheet, sel.range().start);
                    info = format!(
                        "Sheet {} of {}    ·    {}    {}",
                        sel.sheet + 1,
                        v.sheets().len(),
                        cell.address,
                        cell.input
                    )
                }
                Document::Pdf(pdf, i, _) => {
                    tools.extend(["Previous", "Next"]);
                    info = format!("Page {} of {}   ·   Read only", i + 1, pdf.pages().len());
                }
                Document::Picture(_) => info = "Image   ·   Read only".into(),
                Document::Text(..) => info = "Plain text".into(),
            }
            tools.push("Close");
        } else {
            window.set_window_title("Writan GPUI")
        }
        let bar = row()
            .id("toolbar")
            .overflow_x_scroll()
            .bg(white())
            .children(tools.into_iter().map(|s| self.button(s, cx)));
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(0xe9ecf1))
            .text_color(rgb(0x263247))
            .text_sm()
            .child(tabs)
            .when(!self.tabs.is_empty(), |s| s.child(bar))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.editor(cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .px_4()
                    .h(px(30.))
                    .bg(white())
                    .text_xs()
                    .overflow_hidden()
                    .child(if self.status.is_empty() {
                        info
                    } else {
                        self.status.clone()
                    })
                    .child("Writan   /   GPUI experiment"),
            )
    }
}

fn main() {
    gpui_platform::application().run(|cx| {
        gpui_component::init(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let bounds = Bounds::centered(None, size(px(1140.), px(720.)), cx);
        let opening = cx.open_window(
            WindowOptions {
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
                        if let Some(i) = app.tabs.iter().position(|t| t.doc.dirty(cx)) {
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
